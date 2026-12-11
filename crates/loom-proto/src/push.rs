//! What a push notification tells a client. An agent encodes it with
//! [`crate::encode`] and seals it for the client (`loom_crypto::seal_push`);
//! the relay hands it to the client's push service.

use serde::{Deserialize, Serialize};

use crate::api::InstanceId;
use crate::codec::CodecError;
use crate::session::{SessionId, ToolCallId};

/// The version of [`PushNotice`] agents send.
pub const PUSH_NOTICE_VERSION: u16 = 2;
/// The most characters of each text a notice carries; push services limit
/// the size of a message to a few kilobytes.
pub const MAX_PUSH_TEXT: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PushKind {
    /// A tool call waits for the user's approval.
    Approval,
    /// A turn completed.
    Finished,
    /// A turn failed.
    Failed,
    Seen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushNotice {
    pub version: u16,
    pub instance: InstanceId,
    pub workspace: String,
    pub session: SessionId,
    pub title: Option<String>,
    pub kind: PushKind,
    /// The tool call that waits, the start of the answer, or the error.
    pub detail: Option<String>,
    /// Seconds since the Unix epoch.
    /// A [`PushKind::Seen`] notice, sent when a person saw the session or the
    /// approval was decided, has the time of the last notice of the session:
    /// the client takes down the notification when it is from then or earlier.
    pub at: u64,
    pub call: Option<ToolCallId>,
}

#[derive(Deserialize)]
struct PushNoticeV1 {
    version: u16,
    instance: InstanceId,
    workspace: String,
    session: SessionId,
    title: Option<String>,
    kind: PushKind,
    detail: Option<String>,
    at: u64,
}

pub fn decode_push(bytes: &[u8]) -> Result<PushNotice, CodecError> {
    crate::decode(bytes).or_else(|error| {
        let old: PushNoticeV1 = crate::decode(bytes).map_err(|_| error)?;
        Ok(PushNotice {
            version: old.version,
            instance: old.instance,
            workspace: old.workspace,
            session: old.session,
            title: old.title,
            kind: old.kind,
            detail: old.detail,
            at: old.at,
            call: None,
        })
    })
}

/// `text` cut to [`MAX_PUSH_TEXT`] characters, with an ellipsis when cut.
pub fn push_text(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(MAX_PUSH_TEXT) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode, encode};

    #[test]
    fn notices_round_trip_and_stay_small() {
        let notice = PushNotice {
            version: PUSH_NOTICE_VERSION,
            instance: InstanceId("i".repeat(32)),
            workspace: push_text(&"/w".repeat(400)),
            session: SessionId("s".repeat(32)),
            title: Some(push_text(&"t".repeat(400))),
            kind: PushKind::Approval,
            detail: Some(push_text(&"한".repeat(400))),
            at: 1,
            call: Some("c".repeat(64)),
        };
        let bytes = encode(&notice).unwrap();
        assert!(bytes.len() < 2048, "{} bytes", bytes.len());
        assert_eq!(decode::<PushNotice>(&bytes).unwrap(), notice);
        assert_eq!(decode_push(&bytes).unwrap(), notice);
    }

    #[derive(Serialize)]
    struct OldNotice {
        version: u16,
        instance: InstanceId,
        workspace: String,
        session: SessionId,
        title: Option<String>,
        kind: PushKind,
        detail: Option<String>,
        at: u64,
    }

    #[test]
    fn notices_of_version_1_still_decode() {
        let bytes = encode(&OldNotice {
            version: 1,
            instance: InstanceId("i".into()),
            workspace: "/w".into(),
            session: SessionId("s".into()),
            title: None,
            kind: PushKind::Approval,
            detail: Some("shell: ls".into()),
            at: 7,
        })
        .unwrap();
        let notice = decode_push(&bytes).unwrap();
        assert_eq!((notice.version, notice.at, notice.call), (1, 7, None));
        assert_eq!(notice.detail.as_deref(), Some("shell: ls"));
    }

    #[test]
    fn long_texts_are_cut() {
        assert_eq!(push_text("  short  "), "short");
        let cut = push_text(&"한".repeat(MAX_PUSH_TEXT + 1));
        assert_eq!(cut.chars().count(), MAX_PUSH_TEXT + 1);
        assert!(cut.ends_with('…'));
    }
}
