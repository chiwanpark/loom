use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::codespace_agent::{remove_file, write_private};

const DIR: &str = ".gemini/antigravity-cli";
const TOKEN_FILE: &str = "antigravity-oauth-token";
const UNIFIED_TOKEN_FILE: &str = "antigravity-oauth-token-unified";
const UNIFIED_SESSION_FILE: &str = "antigravity-oauth-token-unified-session";
pub const INSTALLED_FILE: &str = "antigravity-credential";

#[derive(Debug, Clone)]
pub struct AntigravityFiles {
    dir: PathBuf,
    installed: PathBuf,
}

impl AntigravityFiles {
    pub fn new(home: &Path, data_dir: &Path) -> Self {
        Self {
            dir: home.join(DIR),
            installed: data_dir.join(INSTALLED_FILE),
        }
    }

    fn signed_in(&self) -> bool {
        if self.dir.join(UNIFIED_SESSION_FILE).exists() {
            self.dir.join(UNIFIED_TOKEN_FILE).is_file()
        } else {
            self.dir.join(TOKEN_FILE).is_file()
        }
    }

    fn remove_unified(&self) -> anyhow::Result<()> {
        remove_file(&self.dir.join(UNIFIED_TOKEN_FILE))?;
        remove_file(&self.dir.join(UNIFIED_SESSION_FILE))
    }

    pub fn apply(&self, credential: Option<&Value>) -> anyhow::Result<bool> {
        let installed = std::fs::read_to_string(&self.installed).ok();
        let Some(credential) = credential else {
            if installed.is_none() {
                return Ok(false);
            }
            remove_file(&self.dir.join(TOKEN_FILE))?;
            self.remove_unified()?;
            remove_file(&self.installed)?;
            return Ok(true);
        };
        let fingerprint = fingerprint(credential);
        if installed.as_deref() == Some(fingerprint.as_str()) && self.signed_in() {
            return Ok(false);
        }
        let bytes =
            serde_json::to_vec(credential).context("cannot write the Antigravity credential")?;
        write_private(&self.dir.join(TOKEN_FILE), &bytes)?;
        self.remove_unified()?;
        write_private(&self.installed, fingerprint.as_bytes())?;
        Ok(true)
    }
}

fn fingerprint(credential: &Value) -> String {
    let digest = match credential
        .pointer("/token/refresh_token")
        .and_then(Value::as_str)
    {
        Some(refresh) => Sha256::digest(refresh.as_bytes()),
        None => Sha256::digest(credential.to_string().as_bytes()),
    };
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn credential(refresh: &str) -> Value {
        json!({
            "token": {"access_token": "ya29.a", "refresh_token": refresh},
            "auth_method": "consumer",
        })
    }

    fn read(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn agy_gets_the_credential_and_keeps_its_own_refreshes() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let files = AntigravityFiles::new(&home, &dir.path().join("data"));
        let agy = home.join(DIR);
        let token = agy.join(TOKEN_FILE);

        assert!(!files.apply(None).unwrap());
        assert!(files.apply(Some(&credential("one"))).unwrap());
        assert_eq!(read(&token), credential("one"));
        let mode = std::fs::metadata(&token).unwrap().permissions();
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
            0o600
        );

        let refreshed = json!({
            "token": {"access_token": "ya29.b", "refresh_token": "one"},
            "unified": true,
        });
        std::fs::remove_file(&token).unwrap();
        std::fs::write(agy.join(UNIFIED_TOKEN_FILE), refreshed.to_string()).unwrap();
        std::fs::write(agy.join(UNIFIED_SESSION_FILE), "").unwrap();
        assert!(!files.apply(Some(&credential("one"))).unwrap());
        assert_eq!(read(&agy.join(UNIFIED_TOKEN_FILE)), refreshed);

        assert!(files.apply(Some(&credential("two"))).unwrap());
        assert_eq!(read(&token), credential("two"));
        assert!(!agy.join(UNIFIED_TOKEN_FILE).exists());
        assert!(!agy.join(UNIFIED_SESSION_FILE).exists());

        std::fs::remove_file(&token).unwrap();
        assert!(files.apply(Some(&credential("two"))).unwrap());
        assert!(token.is_file());

        assert!(files.apply(None).unwrap());
        assert!(!token.exists());
        assert!(!files.apply(None).unwrap());
    }

    #[test]
    fn a_sign_in_of_the_user_stays_without_an_account() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let files = AntigravityFiles::new(&home, &dir.path().join("data"));
        let token = home.join(DIR).join(TOKEN_FILE);
        std::fs::create_dir_all(token.parent().unwrap()).unwrap();
        std::fs::write(&token, credential("mine").to_string()).unwrap();
        assert!(!files.apply(None).unwrap());
        assert_eq!(read(&token), credential("mine"));
    }
}
