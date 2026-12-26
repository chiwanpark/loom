use loom_crypto::pairing_id;
use loom_oracle_proto::Role;
use rusqlite::{OptionalExtension, params};

use super::{
    PAIRING_COLUMNS, PEER_COLUMNS, PeerRow, Store, StoreError, StoreResult, now_unix, pairing_row,
    peer_row, secret_context, to_i64, to_u64,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBrowser {
    pub peer: PeerRow,
    pub pairing: String,
    pub replaced: Option<u64>,
}

impl Store {
    pub fn add_browser(
        &self,
        secret: &[u8; 32],
        label: &str,
        token: &[u8; 32],
    ) -> StoreResult<Option<NewBrowser>> {
        let sealer = self.sealer()?;
        let id = pairing_id(secret);
        let now = now_unix();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let pairing = tx
            .query_row(
                &format!("SELECT {PAIRING_COLUMNS}, secret FROM pairings WHERE id = ?1"),
                [&id],
                |row| Ok((pairing_row(row)?, row.get::<_, Vec<u8>>(6)?)),
            )
            .optional()?;
        let Some((pairing, sealed)) = pairing else {
            return Ok(None);
        };
        let stored = sealer.open(&secret_context(&id), &sealed)?;
        if pairing.expires_at <= now || stored.as_slice() != secret {
            return Ok(None);
        }
        if pairing.role != Role::Device {
            return Err(StoreError::Conflict(format!(
                "this link pairs a {}, not a device",
                pairing.role
            )));
        }
        let taken = tx
            .query_row(
                &format!("SELECT {PEER_COLUMNS} FROM peers WHERE role = ?1 AND label = ?2"),
                params![Role::Device.as_str(), label],
                peer_row,
            )
            .optional()?;
        if taken.as_ref().is_some_and(|peer| !peer.browser) {
            return Err(StoreError::Conflict(format!(
                "a device has the name {label}; use a different name"
            )));
        }
        if let Some(old) = &taken {
            tx.execute("DELETE FROM peers WHERE id = ?1", [to_i64(old.id)])?;
        }
        tx.execute("DELETE FROM pairings WHERE id = ?1", [&id])?;
        tx.execute(
            "INSERT INTO peers (role, label, pubkey, pairing, added_at, last_seen, browser)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, 1)",
            params![
                Role::Device.as_str(),
                label,
                token.as_slice(),
                id,
                to_i64(now)
            ],
        )?;
        let peer = PeerRow {
            id: to_u64(tx.last_insert_rowid()),
            role: Role::Device,
            label: label.to_owned(),
            pubkey: *token,
            push_token: None,
            pairing: Some(id.clone()),
            added_at: now,
            last_seen: Some(now),
            browser: true,
        };
        tx.commit()?;
        Ok(Some(NewBrowser {
            peer,
            pairing: id,
            replaced: taken.map(|old| old.id),
        }))
    }

    pub fn browser(&self, token: &[u8; 32]) -> StoreResult<Option<PeerRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {PEER_COLUMNS} FROM peers WHERE pubkey = ?1 AND browser = 1"),
                [token.as_slice()],
                peer_row,
            )
            .optional()?)
    }

    pub fn remove_browsers_before(&self, before: u64) -> StoreResult<Vec<PeerRow>> {
        let conn = self.conn();
        let rows = conn
            .prepare(&format!(
                "DELETE FROM peers WHERE browser = 1 AND added_at <= ?1 RETURNING {PEER_COLUMNS}"
            ))?
            .query_map([to_i64(before)], peer_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::seal::MasterKey;

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store.unlock(&MasterKey::generate()).unwrap();
        store
    }

    #[test]
    fn a_browser_uses_a_device_pairing_once() {
        let store = store();
        let ttl = Duration::from_secs(60);
        store
            .add_peer(Role::Device, "laptop", &[1; 32], None)
            .unwrap();
        let (_, host) = store.create_pairing(Role::Host, ttl, None).unwrap();
        assert!(matches!(
            store.add_browser(&host, "web", &[2; 32]),
            Err(StoreError::Conflict(_))
        ));
        let (row, secret) = store.create_pairing(Role::Device, ttl, None).unwrap();
        assert!(matches!(
            store.add_browser(&secret, "laptop", &[2; 32]),
            Err(StoreError::Conflict(_))
        ));
        assert!(store.is_pending(&row.id).unwrap());
        let first = store
            .add_browser(&secret, "web", &[2; 32])
            .unwrap()
            .unwrap();
        assert_eq!((first.replaced, &first.pairing), (None, &row.id));
        assert!(!store.is_pending(&row.id).unwrap());
        assert_eq!(store.add_browser(&secret, "web", &[3; 32]).unwrap(), None);

        assert_eq!(store.browser(&[2; 32]).unwrap().as_ref(), Some(&first.peer));
        assert_eq!(store.browser(&[1; 32]).unwrap(), None);
        assert_eq!(store.peer_by_key(&[2; 32]).unwrap(), None);

        let (_, secret) = store.create_pairing(Role::Device, ttl, None).unwrap();
        let again = store
            .add_browser(&secret, "web", &[4; 32])
            .unwrap()
            .unwrap();
        assert_eq!(again.replaced, Some(first.peer.id));
        assert_eq!(store.browser(&[2; 32]).unwrap(), None);

        let added = again.peer.added_at;
        assert!(store.remove_browsers_before(added - 1).unwrap().is_empty());
        assert_eq!(
            store.remove_browsers_before(added).unwrap(),
            vec![again.peer]
        );
        assert_eq!(store.peers(Some(Role::Device)).unwrap().len(), 1);
    }
}
