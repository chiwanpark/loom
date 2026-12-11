use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use loom_config::HarmfulConfig;
use loom_tools::env::CommandEnv;
use loom_tools::harmful::CommandAnalyzer;
use loom_tools::{ToolContext, Workspace, canonical_dir, patch_paths};
use serde_json::Value;

pub const POSSIBLY_HARMFUL: &str = "this tool call may be harmful";

fn analyzer(
    config: &HarmfulConfig,
    allowed: &[PathBuf],
    workspace: &Workspace,
    env: &CommandEnv,
) -> CommandAnalyzer {
    let vars: HashMap<String, String> = env
        .vars
        .iter()
        .filter_map(|(name, value)| Some((name.to_str()?.to_owned(), value.to_str()?.to_owned())))
        .collect();
    let home = vars
        .get("HOME")
        .map(PathBuf::from)
        .or_else(std::env::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"));
    let allowed: Vec<String> = allowed
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    CommandAnalyzer::new(workspace.root(), home, &allowed, &config.deny_paths, vars)
        .in_dir(workspace.dir())
}

/// Whether a call may harm data outside the workspace, the `.env` files or
/// the `.git` directory of a repository, or the git history; `Err` gives the reason.
/// Changes in `config.allow_paths` are not harmful.
/// A read outside the workspace may harm privacy, unless it is in
/// `config.allow_paths` or `skill_dirs`.
pub(crate) fn check(
    config: &HarmfulConfig,
    skill_dirs: &[PathBuf],
    workspace: Arc<Workspace>,
    env: &CommandEnv,
    tool: &str,
    args: &Value,
) -> Result<(), String> {
    let text = |name: &str| args.get(name).and_then(Value::as_str);
    if tool == "shell" {
        return match text("command") {
            Some(command) => {
                analyzer(config, &config.allow_paths, &workspace, env).analyze(command)
            }
            None => Ok(()),
        };
    }
    if !matches!(tool, "read" | "write" | "edit") {
        return Ok(());
    }
    let ctx = ToolContext::new(workspace.clone());
    let paths: Vec<PathBuf> = if tool != "edit" {
        text("path")
            .and_then(|path| ctx.resolve(path).ok())
            .into_iter()
            .collect()
    } else {
        text("patch")
            .and_then(|patch| patch_paths(&ctx, patch).ok())
            .unwrap_or_default()
    };
    if paths.is_empty() {
        return Ok(());
    }
    let readable: &[PathBuf] = if tool == "read" { skill_dirs } else { &[] };
    let allowed: Vec<PathBuf> = config
        .allow_paths
        .iter()
        .cloned()
        .chain(readable.iter().map(|dir| canonical_dir(dir)))
        .collect();
    let analyzer = analyzer(config, &allowed, &workspace, env);
    paths.iter().try_for_each(|path| {
        let path = path.to_string_lossy();
        match tool {
            "read" => analyzer.validate_read(&path),
            _ => analyzer.validate_path(&path),
        }
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn checks_commands_and_file_paths() {
        let target = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target");
        let dir = tempfile::tempdir_in(target).unwrap();
        std::fs::create_dir_all(dir.path().join("ws")).unwrap();
        let workspace = Arc::new(Workspace::new(dir.path().join("ws")).unwrap());
        let outside = dir.path().canonicalize().unwrap();
        let cache = outside.join("cache");
        let skill = outside.join("skill");
        let env = CommandEnv::default();
        let run_with = |writable: &[PathBuf], skills: &[PathBuf], tool: &str, args: Value| {
            let config = HarmfulConfig {
                allow_paths: writable.to_vec(),
                ..HarmfulConfig::default()
            };
            check(&config, skills, workspace.clone(), &env, tool, &args)
        };
        let run =
            |writable: &[PathBuf], tool: &str, args: Value| run_with(writable, &[], tool, args);
        let check = |tool: &str, args: Value| run(&[], tool, args);
        assert!(check("shell", json!({"command": "git reset --hard"})).is_err());
        assert!(check("shell", json!({"command": "ls"})).is_ok());
        assert!(check("write", json!({"path": ".git/config", "content": ""})).is_err());
        assert!(check("write", json!({"path": "src/a.rs", "content": ""})).is_ok());
        let patch = "--- a/a.txt\n+++ b/.env.local\n@@\n-x\n+y\n";
        assert!(check("edit", json!({ "patch": patch })).is_err());
        assert!(check("read", json!({"path": ".git/config"})).is_ok());

        let command = json!({"command": format!("rm -rf {}/old", cache.display())});
        assert!(check("shell", command.clone()).is_err());
        assert!(run(&[cache], "shell", command).is_ok());

        let other = outside.join("other/a.txt").display().to_string();
        let write = json!({"path": other, "content": "x"});
        assert!(check("write", write.clone()).is_err());
        assert!(run(&[outside.join("other")], "write", write).is_ok());
        let patch = format!("--- /dev/null\n+++ {other}\n@@\n+x\n");
        assert!(check("edit", json!({ "patch": patch.clone() })).is_err());
        assert!(run(&[outside.join("other")], "edit", json!({ "patch": patch })).is_ok());
        assert!(
            check(
                "write",
                json!({"path": "/tmp/pod/train.sh", "content": "x"})
            )
            .is_ok()
        );
        assert!(check("write", json!({"path": "../escape.txt", "content": "x"})).is_err());

        let read = json!({"path": other});
        assert!(check("read", read.clone()).is_err());
        assert!(run(&[outside.join("other")], "read", read).is_ok());
        assert!(check("read", json!({"path": "/tmp/pod/train.sh"})).is_ok());
        let reference = json!({"path": skill.join("REFERENCE.md")});
        assert!(check("read", reference.clone()).is_err());
        let skills = [skill.clone()];
        assert!(run_with(&[], &skills, "read", reference).is_ok());
        let write = json!({"path": skill.join("REFERENCE.md"), "content": "x"});
        assert!(run_with(&[], &skills, "write", write).is_err());
    }
}
