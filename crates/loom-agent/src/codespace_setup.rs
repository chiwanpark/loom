use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(45 * 60);
const STARTUP_DIR: &str = "startup";
const STATE_FILE: &str = "state.json";
const SCRIPT_FILE: &str = "startup.sh";
const LOG_FILE: &str = "startup.log";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct StartupState {
    #[serde(default)]
    ran: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

struct Runner {
    log: PathBuf,
    env: BTreeMap<String, String>,
    timeout: Duration,
}

impl Runner {
    fn log_line(&self, line: &str) {
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .and_then(|mut file| writeln!(file, "{line}"));
        if let Err(err) = written {
            tracing::warn!(error = %err, path = %self.log.display(), "cannot write the startup log");
        }
    }

    async fn run(&self, cwd: &Path, script: &Path) -> anyhow::Result<()> {
        self.log_line(&format!("$ bash {}", script.display()));
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .with_context(|| format!("cannot open {}", self.log.display()))?;
        let mut command = tokio::process::Command::new("/bin/bash");
        command
            .arg(script)
            .current_dir(cwd)
            .env_clear()
            .envs(&self.env)
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .kill_on_drop(true);
        let mut child = command.spawn().context("cannot run bash")?;
        let status = tokio::time::timeout(self.timeout, child.wait())
            .await
            .map_err(|_| anyhow::anyhow!("the script took longer than {:?}", self.timeout))?
            .context("cannot wait for bash")?;
        if !status.success() {
            bail!(
                "the script ended with {}",
                status
                    .code()
                    .map_or("a signal".to_owned(), |code| format!("exit code {code}"))
            );
        }
        Ok(())
    }
}

fn load_state(path: &Path) -> Option<StartupState> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn save_state(path: &Path, state: &StartupState) {
    let result = serde_json::to_vec_pretty(state)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| {
            let partial = path.with_extension("partial");
            std::fs::write(&partial, bytes)?;
            std::fs::rename(&partial, path)?;
            Ok(())
        });
    if let Err(err) = result {
        tracing::warn!(error = %format!("{err:#}"), "cannot keep the startup state");
    }
}

fn write_script(path: &Path, script: &str) -> anyhow::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o700)
        .open(path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    file.write_all(script.as_bytes())
        .with_context(|| format!("cannot write {}", path.display()))
}

pub fn plan_startup(data_dir: &Path) -> anyhow::Result<()> {
    let dir = data_dir.join(STARTUP_DIR);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot make {}", dir.display()))?;
    let path = dir.join(STATE_FILE);
    let bytes = serde_json::to_vec_pretty(&StartupState::default())?;
    let partial = path.with_extension("partial");
    std::fs::write(&partial, bytes).with_context(|| format!("cannot write {}", path.display()))?;
    std::fs::rename(&partial, &path).with_context(|| format!("cannot write {}", path.display()))
}

#[async_trait::async_trait]
pub trait SetupProgress: Send {
    async fn step(&mut self, step: &str);
}

pub struct StartupContext<'a> {
    pub data_dir: &'a Path,
    pub cwd: &'a Path,
    pub env: BTreeMap<String, String>,
    pub timeout: Duration,
}

pub async fn run_startup(
    script: Option<&str>,
    context: StartupContext<'_>,
    progress: &mut dyn SetupProgress,
) -> anyhow::Result<Option<String>> {
    let dir = context.data_dir.join(STARTUP_DIR);
    let state_path = dir.join(STATE_FILE);
    if load_state(&state_path).is_none_or(|state| state.ran) {
        return Ok(None);
    }
    let Some(script) = script.filter(|script| !script.trim().is_empty()) else {
        save_state(
            &state_path,
            &StartupState {
                ran: true,
                error: None,
            },
        );
        return Ok(None);
    };
    let path = dir.join(SCRIPT_FILE);
    write_script(&path, script)?;
    let runner = Runner {
        log: dir.join(LOG_FILE),
        env: context.env,
        timeout: context.timeout,
    };
    progress.step("startup").await;
    let error = match runner.run(context.cwd, &path).await {
        Ok(()) => None,
        Err(err) => {
            let message = format!(
                "the startup script failed: {err:#}; see {}",
                runner.log.display()
            );
            runner.log_line(&format!("# {message}"));
            tracing::warn!(error = %message, "the startup script failed");
            Some(message)
        }
    };
    save_state(
        &state_path,
        &StartupState {
            ran: true,
            error: error.clone(),
        },
    );
    if let Some(message) = &error {
        progress.step(message).await;
    }
    Ok(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Steps(Vec<String>);

    #[async_trait::async_trait]
    impl SetupProgress for Steps {
        async fn step(&mut self, step: &str) {
            self.0.push(step.to_owned());
        }
    }

    fn context<'a>(data: &'a Path, cwd: &'a Path) -> StartupContext<'a> {
        StartupContext {
            data_dir: data,
            cwd,
            env: BTreeMap::from([
                ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
                ("SECRET".to_owned(), "s3".to_owned()),
            ]),
            timeout: Duration::from_secs(30),
        }
    }

    #[tokio::test]
    async fn the_startup_script_runs_once_in_the_workspaces() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let cwd = dir.path().join("workspaces");
        std::fs::create_dir_all(&cwd).unwrap();
        plan_startup(&data).unwrap();
        let script = "echo \"$SECRET $(basename \"$PWD\")\" >> ran\n";
        let mut steps = Steps::default();
        let error = run_startup(Some(script), context(&data, &cwd), &mut steps)
            .await
            .unwrap();
        assert_eq!(error, None);
        assert_eq!(steps.0, ["startup"]);
        assert_eq!(
            std::fs::read_to_string(cwd.join("ran")).unwrap(),
            "s3 workspaces\n"
        );

        let mut steps = Steps::default();
        let error = run_startup(Some(script), context(&data, &cwd), &mut steps)
            .await
            .unwrap();
        assert_eq!(error, None);
        assert!(steps.0.is_empty(), "{:?}", steps.0);
        assert_eq!(
            std::fs::read_to_string(cwd.join("ran")).unwrap(),
            "s3 workspaces\n"
        );
    }

    #[tokio::test]
    async fn a_failed_startup_script_is_a_warning_and_does_not_run_again() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let cwd = dir.path().to_path_buf();
        plan_startup(&data).unwrap();
        let script = "echo failed >> ran\nexit 3\n";
        let mut steps = Steps::default();
        let error = run_startup(Some(script), context(&data, &cwd), &mut steps)
            .await
            .unwrap()
            .unwrap();
        assert!(error.contains("exit code 3"), "{error}");
        assert_eq!(steps.0, ["startup".to_owned(), error]);
        let log = std::fs::read_to_string(data.join("startup/startup.log")).unwrap();
        assert!(log.contains("exit code 3"), "{log}");
        let mut steps = Steps::default();
        let again = run_startup(Some(script), context(&data, &cwd), &mut steps)
            .await
            .unwrap();
        assert_eq!(again, None);
        assert_eq!(
            std::fs::read_to_string(cwd.join("ran")).unwrap(),
            "failed\n"
        );
    }

    #[tokio::test]
    async fn the_startup_script_runs_only_in_a_new_codespace() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let cwd = dir.path().to_path_buf();
        let mut steps = Steps::default();
        run_startup(Some("touch old"), context(&data, &cwd), &mut steps)
            .await
            .unwrap();
        assert!(!cwd.join("old").exists());

        let data = dir.path().join("new");
        plan_startup(&data).unwrap();
        assert_eq!(
            run_startup(None, context(&data, &cwd), &mut steps)
                .await
                .unwrap(),
            None
        );
        run_startup(Some("touch ran"), context(&data, &cwd), &mut steps)
            .await
            .unwrap();
        assert!(!cwd.join("ran").exists());
        assert!(steps.0.is_empty());
    }
}
