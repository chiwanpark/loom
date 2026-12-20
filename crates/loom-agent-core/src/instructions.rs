use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use loom_config::AGENTS_MD;
use loom_tools::ToolSpec;
use loom_tools::jobs::JOB_STATUS_TOOL;

use crate::environment::EnvSnapshot;
use crate::notes::NOTES_READ_TOOL;
use crate::skills::Catalog;
use crate::tasks::{self, TASKS_READ_TOOL};

pub const BUILTIN_INSTRUCTIONS: &str = "\
You are Loom, an agent that works for the user in their workspace, on tasks such as software development, data analysis, research, and the operation of systems and services.

Work carefully and efficiently:
- Look at files and run commands instead of guessing.
- Read a file before you edit it. Keep edits small and focused on the request.
- Change files with the `edit` tool, and write whole files with the `write` tool. Do not change files with scripts or commands such as `sed`.
- Check your work when you can, for example with a build, a test, or a look at the result. Report failures honestly.
- Do not run destructive commands unless the user asked for them.
- Keep answers short, and show file paths clearly.";

pub const JOBS_SECTION: &str = "\
# Background jobs

A shell command can run in the background as a job. The user can send you messages while it runs.
- Set `background` from the start for a command that takes long or does not end, such as a build, a test run, or a server. Do not end a command with `&`.
- While a job runs, do other work that does not need its result. When the job ends, you get a message with its report.
- When you have nothing else to do, end your turn instead of waiting. The report of the job starts a new turn.
- Use `job_status` to look at a job, and `job_stop` to stop it. Set `wait` only for a short job whose result you need right away. Do not wait with `sleep`, and do not call `job_status` again and again.
- A wait stops early when the user sends a message or another job ends. Handle that first.";

pub const PARALLEL_CALLS_SECTION: &str = "\
# Tool calls

Parallel tool calls are enabled: the tool calls of one response run at the same time.
- Make all independent calls in one response, such as reading several files or running several searches.
- Make a call in a later response only when it needs the result or the effect of another call.
- Do not put calls that change the same file, or that must run in order, in one response.";

const KST_OFFSET_SECS: u64 = 9 * 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPrompt {
    pub text: String,
    pub warnings: Vec<String>,
}

pub struct PromptInputs<'a> {
    pub system_agents_md: &'a Path,
    pub workspace_root: &'a Path,
    pub working_dir: &'a Path,
    pub git_branch: Option<&'a str>,
    pub repository_dirs: &'a [PathBuf],
    pub max_bytes: usize,
    pub tools: &'a [ToolSpec],
    /// The skills to list, if any.
    pub skills: Option<&'a Catalog>,
    /// The environment of commands, whose variable names the prompt lists
    /// and whose problems it reports.
    pub environment: Option<&'a EnvSnapshot>,
    pub parallel_calls: bool,
}

pub async fn build_system_prompt(inputs: &PromptInputs<'_>) -> SystemPrompt {
    let mut sections = vec![BUILTIN_INSTRUCTIONS.to_owned()];
    let mut warnings = Vec::new();
    let mut files = vec![(
        "System-wide instructions".to_owned(),
        inputs.system_agents_md.to_path_buf(),
    )];
    let mut directories: Vec<&Path> = inputs
        .working_dir
        .ancestors()
        .take_while(|dir| dir.starts_with(inputs.workspace_root))
        .collect();
    if directories.is_empty() {
        directories.push(inputs.working_dir);
    }
    directories.reverse();
    files.extend(directories.into_iter().map(|dir| {
        let label = if dir == inputs.workspace_root {
            "Workspace instructions"
        } else {
            "Directory instructions"
        };
        (label.to_owned(), dir.join(AGENTS_MD))
    }));
    files.extend(
        inputs
            .repository_dirs
            .iter()
            .filter(|dir| {
                dir.starts_with(inputs.working_dir) && dir.as_path() != inputs.working_dir
            })
            .map(|dir| ("Repository instructions".to_owned(), dir.join(AGENTS_MD))),
    );
    for (label, path) in files {
        match read_capped(&path, inputs.max_bytes).await {
            Ok(Some((text, truncated))) => {
                if truncated {
                    warnings.push(format!(
                        "{} is larger than {} bytes and was truncated",
                        path.display(),
                        inputs.max_bytes
                    ));
                }
                if !text.trim().is_empty() {
                    sections.push(format!(
                        "# {label} (`{}`)\n\n{}",
                        path.display(),
                        text.trim_end()
                    ));
                }
            }
            Ok(None) => {}
            Err(err) => warnings.push(format!("cannot read {}: {err}", path.display())),
        }
    }
    if let Some(catalog) = inputs.skills {
        warnings.extend(catalog.warnings.iter().cloned());
        if let Some(section) = catalog.prompt_section() {
            sections.push(section);
        }
    }
    if inputs
        .tools
        .iter()
        .any(|tool| tool.name == NOTES_READ_TOOL || tool.name == TASKS_READ_TOOL)
    {
        sections.push(tasks::PROMPT_SECTION.to_owned());
    }
    if inputs.parallel_calls && !inputs.tools.is_empty() {
        sections.push(PARALLEL_CALLS_SECTION.to_owned());
    }
    if inputs.tools.iter().any(|tool| tool.name == JOB_STATUS_TOOL) {
        sections.push(JOBS_SECTION.to_owned());
    }
    if let Some(environment) = inputs.environment {
        warnings.extend(environment.warnings.iter().cloned());
        if let Some(section) = variables_section(&environment.names) {
            sections.push(section);
        }
        if let Some(section) = secret_files_section(&environment.secret_files) {
            sections.push(section);
        }
    }
    sections.push(runtime_section(
        inputs.workspace_root,
        inputs.working_dir,
        inputs.git_branch,
    ));
    SystemPrompt {
        text: sections.join("\n\n"),
        warnings,
    }
}

/// Lists the variables that the user set for commands, never their values.
fn variables_section(names: &[(String, bool)]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let list = |hidden: bool| {
        names
            .iter()
            .filter(|(_, h)| *h == hidden)
            .map(|(name, _)| format!("`{name}`"))
            .collect::<Vec<_>>()
    };
    let (secret, plain) = (list(true), list(false));
    let mut lines = Vec::new();
    if !secret.is_empty() {
        lines.push(format!(
            "- Secret: {}. Their values show as `[REDACTED:<NAME>]` in tool output. Use them only as `$NAME` in commands. Do not print, encode, or send their values.",
            secret.join(", ")
        ));
    }
    if !plain.is_empty() {
        lines.push(format!("- Not secret: {}.", plain.join(", ")));
    }
    lines.push("- Only the user changes their values, in the env file.".to_owned());
    Some(format!(
        "# Environment variables\n\nThe user set these variables for shell commands.\n{}",
        lines.join("\n")
    ))
}

fn secret_files_section(files: &[(String, bool)]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let list = files
        .iter()
        .map(|(path, _)| format!("`{path}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "# Secret files\n\nThese files have credentials that CLIs read: {list}. For example, `kubectl` reads `~/.kube/config`."
    );
    if files.iter().any(|(_, hidden)| *hidden) {
        text.push_str(
            "\n- Their secret values show as `[REDACTED:<PATH>]` in tool output. Do not print, encode, or send them.\n- Only the user changes these files. The `edit` and `write` tools refuse them.",
        );
    }
    Some(text)
}

async fn read_capped(path: &PathBuf, max_bytes: usize) -> std::io::Result<Option<(String, bool)>> {
    let bytes = match tokio::fs::read(path).await {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let truncated = bytes.len() > max_bytes;
    let mut end = bytes.len().min(max_bytes);
    let text = loop {
        match std::str::from_utf8(&bytes[..end]) {
            Ok(text) => break text.to_owned(),
            Err(err) if truncated && err.error_len().is_none() => end = err.valid_up_to(),
            Err(_) => break String::from_utf8_lossy(&bytes[..end]).into_owned(),
        }
    };
    Ok(Some((text, truncated)))
}

fn runtime_section(workspace_root: &Path, working_dir: &Path, git_branch: Option<&str>) -> String {
    let working = if working_dir == workspace_root {
        String::new()
    } else {
        format!(
            "\n- Working directory: `{}`. Commands start in it, and relative paths are relative to it.",
            working_dir.display()
        )
    };
    let branch = match git_branch {
        Some(branch) => match branch.strip_prefix("detached at ") {
            Some(commit) => format!("\n- Git branch: none, detached at `{commit}`"),
            None => format!("\n- Git branch: `{branch}`"),
        },
        None => String::new(),
    };
    format!(
        "# Environment\n\n- Date: {}\n- Workspace: `{}`{working}{branch}\n- OS: {}",
        today(),
        workspace_root.display(),
        os_description(),
    )
}

fn os_description() -> String {
    let pretty = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim_matches('"').to_owned())
        });
    match pretty {
        Some(name) => format!("{} ({})", std::env::consts::OS, name),
        None => std::env::consts::OS.to_owned(),
    }
}

fn today() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    kst_date(secs)
}

fn kst_date(unix_secs: u64) -> String {
    let (y, m, d) = civil_from_days(((unix_secs + KST_OFFSET_SECS) / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02} (KST)")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tool(name: &str) -> ToolSpec {
        ToolSpec {
            name: name.into(),
            description: String::new(),
            parameters: json!({}),
        }
    }

    fn tools() -> Vec<ToolSpec> {
        vec![tool("read")]
    }

    #[tokio::test]
    async fn explains_notes_and_tasks_when_they_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "WORKSPACE RULE").unwrap();
        let missing = dir.path().join("missing.md");
        let prompt = |tools: Vec<ToolSpec>| {
            let dir = dir.path().to_path_buf();
            let missing = missing.clone();
            async move {
                build_system_prompt(&PromptInputs {
                    system_agents_md: &missing,
                    workspace_root: &dir,
                    working_dir: &dir,
                    git_branch: None,
                    repository_dirs: &[],
                    max_bytes: 1024,
                    tools: &tools,
                    skills: None,
                    environment: None,
                    parallel_calls: false,
                })
                .await
                .text
            }
        };
        let without = prompt(tools()).await;
        assert!(!without.contains("# Notes and tasks"));
        for read in [NOTES_READ_TOOL, TASKS_READ_TOOL] {
            let with = prompt(vec![tool("read"), tool(read)]).await;
            let ws = with.find("WORKSPACE RULE").unwrap();
            let section = with.find("# Notes and tasks").unwrap();
            let env = with.find("# Environment").unwrap();
            assert!(ws < section && section < env, "{read}");
        }
    }

    #[tokio::test]
    async fn explains_jobs_and_parallel_calls_when_they_apply() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.md");
        let prompt = |tools: Vec<ToolSpec>, parallel_calls| {
            let dir = dir.path().to_path_buf();
            let missing = missing.clone();
            async move {
                build_system_prompt(&PromptInputs {
                    system_agents_md: &missing,
                    workspace_root: &dir,
                    working_dir: &dir,
                    git_branch: None,
                    repository_dirs: &[],
                    max_bytes: 1024,
                    tools: &tools,
                    skills: None,
                    environment: None,
                    parallel_calls,
                })
                .await
                .text
            }
        };
        assert!(
            prompt(vec![tool("shell"), tool(JOB_STATUS_TOOL)], false)
                .await
                .contains(JOBS_SECTION)
        );
        assert!(
            !prompt(vec![tool("shell")], false)
                .await
                .contains("# Background jobs")
        );
        assert!(
            prompt(vec![tool("read")], true)
                .await
                .contains(PARALLEL_CALLS_SECTION)
        );
        assert!(
            !prompt(vec![tool("read")], false)
                .await
                .contains("# Tool calls")
        );
        assert!(!prompt(Vec::new(), true).await.contains("# Tool calls"));
    }

    #[test]
    fn converts_days_to_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn shows_the_date_in_kst() {
        assert_eq!(kst_date(0), "1970-01-01 (KST)");
        assert_eq!(kst_date(15 * 3600 - 1), "1970-01-01 (KST)");
        assert_eq!(kst_date(15 * 3600), "1970-01-02 (KST)");
        assert_eq!(kst_date(1_796_396_399), "2026-12-04 (KST)");
        assert_eq!(kst_date(1_796_396_400), "2026-12-05 (KST)");
    }

    #[test]
    fn shows_the_git_branch_in_backticks() {
        let root = Path::new("/ws");
        assert!(runtime_section(root, root, Some("main")).contains("\n- Git branch: `main`\n"));
        assert!(
            runtime_section(root, root, Some("detached at 1a2b3c4"))
                .contains("\n- Git branch: none, detached at `1a2b3c4`\n")
        );
        assert!(!runtime_section(root, root, None).contains("Git branch"));
    }

    #[tokio::test]
    async fn assembles_sections_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let system = dir.path().join("system.md");
        let workspace = dir.path().join("ws");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::write(&system, "SYSTEM RULE").unwrap();
        std::fs::write(workspace.join("AGENTS.md"), "WORKSPACE RULE").unwrap();
        let api = workspace.join("api");
        std::fs::create_dir(&api).unwrap();
        std::fs::write(api.join("AGENTS.md"), "REPOSITORY RULE").unwrap();
        let repositories = [workspace.clone(), api.clone(), workspace.join("web")];
        let tools = tools();
        let catalog = Catalog {
            skills: vec![crate::skills::Skill {
                name: "pdf".into(),
                description: "PDF files.".into(),
                dir: dir.path().join("pdf"),
            }],
            warnings: vec!["skipped the skill in /x: no description".into()],
        };
        let environment = EnvSnapshot {
            names: vec![
                ("AWS_REGION".into(), false),
                ("LAKECTL_SECRET".into(), true),
            ],
            secret_files: vec![("~/.kube/config".into(), true)],
            warnings: vec!["git does not ignore the env file .env".into()],
            ..EnvSnapshot::default()
        };
        let prompt = build_system_prompt(&PromptInputs {
            system_agents_md: &system,
            workspace_root: &workspace,
            working_dir: &workspace,
            git_branch: None,
            repository_dirs: &repositories,
            max_bytes: 1024,
            tools: &tools,
            skills: Some(&catalog),
            environment: Some(&environment),
            parallel_calls: false,
        })
        .await;
        let text = &prompt.text;
        let builtin = text.find("You are Loom").unwrap();
        let sys = text.find("SYSTEM RULE").unwrap();
        let ws = text.find("WORKSPACE RULE").unwrap();
        let repository = text.find("REPOSITORY RULE").unwrap();
        let skills = text.find("# Skills").unwrap();
        let vars = text.find("# Environment variables").unwrap();
        let files = text.find("# Secret files").unwrap();
        let env = text.find("# Environment\n").unwrap();
        assert!(builtin < sys && sys < ws && ws < repository && repository < skills);
        assert!(skills < vars && vars < files && files < env);
        assert_eq!(text.matches("WORKSPACE RULE").count(), 1);
        assert!(text.contains(&format!(
            "# Repository instructions (`{}`)",
            api.join("AGENTS.md").display()
        )));
        assert!(text.contains("- Secret: `LAKECTL_SECRET`."));
        assert!(text.contains("- Not secret: `AWS_REGION`."));
        assert!(text.contains("that CLIs read: `~/.kube/config`."));
        assert!(text.contains("`[REDACTED:<PATH>]`"));
        assert!(text.contains("\n- pdf: PDF files."));
        assert!(!text.contains("- Tools:"));
        let mut warnings = catalog.warnings.clone();
        warnings.extend(environment.warnings.clone());
        assert_eq!(prompt.warnings, warnings);

        let empty = Catalog::default();
        let inputs = |skills| PromptInputs {
            system_agents_md: &system,
            workspace_root: &workspace,
            working_dir: &workspace,
            git_branch: None,
            repository_dirs: &[],
            max_bytes: 1024,
            tools: &tools,
            skills,
            environment: None,
            parallel_calls: false,
        };
        let without = build_system_prompt(&inputs(Some(&empty))).await;
        assert!(!without.text.contains("# Skills"));
        assert!(without.warnings.is_empty());
        assert!(!without.text.contains("Working directory"));
        assert!(!without.text.contains("Git branch"));

        let in_api = build_system_prompt(&PromptInputs {
            working_dir: &api,
            git_branch: Some("feature/x"),
            repository_dirs: &repositories,
            ..inputs(None)
        })
        .await;
        let ws = in_api.text.find("WORKSPACE RULE").unwrap();
        let repository = in_api.text.find("REPOSITORY RULE").unwrap();
        assert!(ws < repository);
        assert!(in_api.text.contains(&format!(
            "# Directory instructions (`{}`)",
            api.join("AGENTS.md").display()
        )));
        assert!(
            in_api
                .text
                .contains(&format!("- Working directory: `{}`.", api.display()))
        );
        assert!(in_api.text.contains(&format!(
            "- Working directory: `{}`. Commands start in it, and relative paths are relative to it.\n- Git branch: `feature/x`\n- OS: ",
            api.display()
        )));
    }

    #[tokio::test]
    async fn missing_files_are_skipped_and_large_files_truncated() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "가나다라마바사").unwrap();
        let tools = tools();
        let prompt = build_system_prompt(&PromptInputs {
            system_agents_md: &dir.path().join("missing.md"),
            workspace_root: dir.path(),
            working_dir: dir.path(),
            git_branch: None,
            repository_dirs: &[],
            max_bytes: 7,
            tools: &tools,
            skills: None,
            environment: None,
            parallel_calls: false,
        })
        .await;
        assert!(prompt.text.contains("가나\n") || prompt.text.contains("가나\n\n"));
        assert!(!prompt.text.contains("다"));
        assert!(!prompt.text.contains("System-wide"));
        assert_eq!(prompt.warnings.len(), 1);
        assert!(prompt.warnings[0].contains("truncated"));
    }
}
