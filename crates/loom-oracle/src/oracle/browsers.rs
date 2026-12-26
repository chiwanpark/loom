use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use loom_config::OracleConfig;
use loom_crypto::{PairingUri, validate_label};
use loom_oracle_proto::{Event, ORACLE_INSTANCE, OracleError};

use super::{Oracle, bad_request, not_found};
use crate::store::{PeerRow, now_unix};

pub fn web_link(config: &OracleConfig, link: &str) -> String {
    format!("{}#{}", config.web_url(), link.replace('#', "%23"))
}

fn token_key(token: &[u8]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"loom-oracle-browser/1");
    hasher.update(token);
    *hasher.finalize().as_bytes()
}

impl Oracle {
    pub fn sign_in_browser(&self, link: &str, label: &str) -> Result<String, OracleError> {
        validate_label(label).map_err(|err| bad_request(err.to_string()))?;
        let link: PairingUri = link
            .parse()
            .map_err(|_| bad_request("this is not a pairing link; it starts with loom://"))?;
        if link.host != self.identity.host_id() || link.instance.0 != ORACLE_INSTANCE {
            return Err(bad_request("this link is for a different oracle"));
        }
        let mut token = [0u8; 32];
        rand::fill(&mut token);
        let added = self
            .store
            .add_browser(&link.secret, label, &token_key(&token))?
            .ok_or_else(|| not_found("the pairing link was used already, or it expired"))?;
        self.emit(Event::PairingRemoved {
            id: added.pairing.clone(),
            used: true,
        });
        if let Some(old) = added.replaced {
            self.close_sessions(old);
            self.emit(Event::DeviceRemoved { id: old });
        }
        self.audit(
            Some(added.peer.id),
            "browser_signed_in",
            &format!("browser {label} with pairing {}", added.pairing),
        );
        tracing::info!(%label, "signed in a browser");
        self.device_changed(added.peer.id);
        Ok(URL_SAFE_NO_PAD.encode(token))
    }

    pub fn browser(&self, token: &str) -> Result<Option<PeerRow>, OracleError> {
        let Ok(token) = URL_SAFE_NO_PAD.decode(token) else {
            return Ok(None);
        };
        let oldest = now_unix().saturating_sub(self.web.session.as_duration().as_secs());
        Ok(self
            .store
            .browser(&token_key(&token))?
            .filter(|row| row.added_at > oldest))
    }

    pub fn sign_out_browser(&self, row: &PeerRow) -> Result<(), OracleError> {
        self.revoke_device(row.id, Some(row.id))
    }

    pub(super) fn expire_browsers(&self, now: u64) {
        let before = now.saturating_sub(self.web.session.as_duration().as_secs());
        match self.store.remove_browsers_before(before) {
            Ok(rows) => {
                for row in rows {
                    self.close_sessions(row.id);
                    self.audit(
                        None,
                        "browser_expired",
                        &format!("browser {} ({})", row.id, row.label),
                    );
                    self.emit(Event::DeviceRemoved { id: row.id });
                }
            }
            Err(err) => tracing::error!(error = %err, "cannot remove expired browsers"),
        }
    }
}
