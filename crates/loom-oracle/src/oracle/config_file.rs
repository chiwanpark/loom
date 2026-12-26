use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use loom_config::{Dirs, OracleConfig};
use loom_oracle_proto::{ErrorCode, OracleConfigFile, OracleError};

use super::codespaces::conflict;
use super::{Oracle, bad_request};

const MAX_CONFIG: usize = 256 * 1024;

#[derive(Clone)]
pub(super) struct ConfigFile {
    path: PathBuf,
    dirs: Dirs,
    running: OracleConfig,
}

fn failed(what: &str, err: std::io::Error) -> OracleError {
    OracleError::new(ErrorCode::Internal, format!("{what}: {err}"))
}

fn revision(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn read(path: &Path) -> Result<String, OracleError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(failed("cannot read oracle.yaml", err)),
    }
}

fn writable(path: &Path) -> bool {
    match OpenOptions::new().append(true).open(path) {
        Ok(_) => true,
        Err(err) => err.kind() == ErrorKind::NotFound,
    }
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut temp = path.clone().into_os_string();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    let replaced = (|| {
        let mut file = std::fs::File::create(&temp)?;
        if let Ok(old) = std::fs::metadata(&path) {
            file.set_permissions(old.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temp, &path)
    })();
    match replaced {
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::PermissionDenied
                    | ErrorKind::ReadOnlyFilesystem
                    | ErrorKind::ResourceBusy
            ) =>
        {
            let _ = std::fs::remove_file(&temp);
            std::fs::write(&path, text)
        }
        other => other,
    }
}

fn check_address(field: &str, new: &str, running: Option<&str>) -> Result<(), OracleError> {
    if running == Some(new) {
        return Ok(());
    }
    match std::net::TcpListener::bind(new) {
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::AddrNotAvailable | ErrorKind::PermissionDenied
            ) =>
        {
            Err(bad_request(format!(
                "{field}: the oracle cannot listen on {new}: {err}"
            )))
        }
        _ => Ok(()),
    }
}

fn check_change(file: &ConfigFile, new: &OracleConfig) -> Result<(), OracleError> {
    let (old, dirs) = (&file.running, &file.dirs);
    if new.data_dir(dirs) != old.data_dir(dirs) {
        return Err(bad_request(
            "data_dir: move the data on the oracle machine, and change the path there",
        ));
    }
    if new.master_key != old.master_key {
        return Err(bad_request(
            "master_key: move the key on the oracle machine, and change the path there",
        ));
    }
    if let Some(tls) = &new.tls {
        loom_relay::load_tls(&tls.cert, &tls.key)
            .map_err(|err| bad_request(format!("tls: {err:#}")))?;
    }
    check_address("listen", &new.listen, Some(&old.listen))?;
    if let Some(metrics) = &new.metrics_listen {
        check_address("metrics_listen", metrics, old.metrics_listen.as_deref())?;
    }
    Ok(())
}

impl Oracle {
    pub fn set_config_file(&self, path: PathBuf, dirs: Dirs, running: OracleConfig) {
        *self.config_file.lock().unwrap_or_else(|e| e.into_inner()) = Some(ConfigFile {
            path,
            dirs,
            running,
        });
    }

    fn known_config_file(&self) -> Result<ConfigFile, OracleError> {
        self.config_file
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| {
                OracleError::new(
                    ErrorCode::Unavailable,
                    "this oracle runs without oracle.yaml",
                )
            })
    }

    pub fn config_file(&self) -> Result<OracleConfigFile, OracleError> {
        let file = self.known_config_file()?;
        let origin = file.path.display().to_string();
        let text = read(&file.path)?;
        let parsed = OracleConfig::parse(&text, &origin, &file.dirs);
        Ok(OracleConfigFile {
            revision: revision(&text),
            writable: writable(&file.path),
            restart_needed: parsed.as_ref().is_ok_and(|new| *new != file.running),
            error: parsed.err().map(|err| err.to_string()),
            path: origin,
            text,
        })
    }

    pub fn write_config_file(
        &self,
        text: &str,
        base: Option<&str>,
        by: Option<u64>,
    ) -> Result<OracleConfigFile, OracleError> {
        let file = self.known_config_file()?;
        if text.len() > MAX_CONFIG {
            return Err(bad_request(format!(
                "oracle.yaml has up to {MAX_CONFIG} bytes"
            )));
        }
        let origin = file.path.display().to_string();
        let new = OracleConfig::parse(text, &origin, &file.dirs)
            .map_err(|err| bad_request(err.to_string()))?;
        check_change(&file, &new)?;
        if base.is_some_and(|base| base != revision(&read(&file.path).unwrap_or_default())) {
            return Err(conflict(
                "oracle.yaml changed since you opened it; load it again",
            ));
        }
        write(&file.path, text).map_err(|err| failed("cannot write oracle.yaml", err))?;
        self.audit(by, "oracle_config_set", &origin);
        tracing::info!(path = %origin, "changed oracle.yaml");
        self.config_file()
    }

    pub fn restart_oracle(&self, by: Option<u64>) -> Result<(), OracleError> {
        let file = self.known_config_file()?;
        OracleConfig::load(&file.path, &file.dirs).map_err(|err| bad_request(err.to_string()))?;
        self.begin_restart()?;
        self.audit(by, "oracle_restarted", &file.path.display().to_string());
        tracing::info!("restarting the oracle");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn writes_keep_the_mode_and_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("real.yaml");
        std::fs::write(&path, "a: 1\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.path().join("oracle.yaml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        write(&link, "a: 2\n").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a: 2\n");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn addresses_of_other_machines_are_refused() {
        assert!(check_address("listen", "127.0.0.1:0", None).is_ok());
        assert!(check_address("listen", "192.0.2.1:9", Some("192.0.2.1:9")).is_ok());
        let err = check_address("listen", "192.0.2.1:9", None).unwrap_err();
        assert!(err.message.contains("listen"), "{err}");
    }
}
