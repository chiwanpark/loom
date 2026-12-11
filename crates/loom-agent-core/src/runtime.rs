use std::sync::{Arc, RwLock};
use std::time::Duration;

use loom_config::{AgentConfig, CommentGuardMode, Dirs};
use loom_llm::{Auth, LlmError, LlmProvider, ModelRef, ProviderSet};
use loom_tools::comments::{self, CommentGuard};
use loom_tools::{BackgroundConfig, BuiltinConfig, Limits, ShellConfig, ToolRegistry};

use crate::models::ModelCatalog;
use crate::notes::{NotesEditTool, NotesReadTool, NotesWriteTool};
use crate::skills::{SkillSources, SkillTool};
use crate::tasks::{TasksReadTool, TasksUpdateTool};
use crate::web_search::SearchWebTool;

const DEFAULT_FOREGROUND_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Runtime {
    pub config: Arc<AgentConfig>,
    pub providers: ProviderSet,
    pub tools: ToolRegistry,
    /// Where the sessions find their skills.
    pub skills: Arc<SkillSources>,
    /// Rebuilt with the runtime, since the providers may have changed.
    pub models: Arc<ModelCatalog>,
}

impl Runtime {
    pub fn build(
        config: AgentConfig,
        auth: &Auth,
        dirs: &Dirs,
        overrides: &[Arc<dyn LlmProvider>],
    ) -> Result<Self, LlmError> {
        if config.legacy_sandbox {
            tracing::warn!(
                "the sandbox section of the configuration is removed; the agent ignores sandbox.backend and sandbox.network, and uses sandbox.max_output as tools.shell.max_saved_output and sandbox.writable as policy.harmful.allow_paths"
            );
        }
        if config.legacy_system_prompt {
            tracing::warn!(
                "instructions.system_prompt is removed; the agent ignores it and uses the built-in instructions. Put more instructions in AGENTS.md"
            );
        }
        if config.legacy_allowed_dirs {
            tracing::warn!(
                "tools.allowed_dirs is removed; the agent ignores it, and the read, edit, and write tools follow the policy outside the workspace. Put the directories in policy.harmful.allow_paths to make calls there not harmful"
            );
        }
        let mut providers = ProviderSet::from_config(&config.llm, auth)?;
        for provider in overrides {
            providers.insert(provider.clone());
        }
        if let Some(model) = &config.llm.default_model {
            let model = ModelRef::parse(model)?;
            if !providers.contains(&model.provider) {
                return Err(LlmError::Config {
                    field: "llm.default_model".into(),
                    message: format!("provider {} is unknown or disabled", model.provider),
                });
            }
        }
        let mut tools = ToolRegistry::builtin(builtin_tools(&config)?);
        tools.register(Arc::new(SearchWebTool::new(&config.tools.web_search, auth)));
        tools.register(Arc::new(NotesReadTool));
        tools.register(Arc::new(NotesEditTool));
        tools.register(Arc::new(NotesWriteTool));
        tools.register(Arc::new(TasksReadTool));
        tools.register(Arc::new(TasksUpdateTool));
        let skills = Arc::new(SkillSources::new(&config.skills, dirs));
        tools.register(Arc::new(SkillTool::new(
            skills.clone(),
            config.tools.read.max_bytes.as_usize(),
        )));
        providers.activate(auth);
        Ok(Self {
            config: Arc::new(config),
            providers,
            tools,
            skills,
            models: Arc::default(),
        })
    }

    pub fn parse_model(&self, model: &str) -> Result<ModelRef, LlmError> {
        let model = ModelRef::parse(model)?;
        self.providers.get(&model.provider)?;
        Ok(model)
    }
}

pub fn builtin_tools(config: &AgentConfig) -> Result<BuiltinConfig, LlmError> {
    let shell = &config.tools.shell;
    let guard = &config.tools.comment_guard;
    let comments = CommentGuard::new(
        match guard.mode {
            CommentGuardMode::Off => comments::CommentGuardMode::Off,
            CommentGuardMode::Warn => comments::CommentGuardMode::Warn,
            CommentGuardMode::Block => comments::CommentGuardMode::Block,
        },
        guard.allow_directives,
        &guard.allow_patterns,
        guard.ignore_paths.clone(),
    )
    .map_err(|err| LlmError::Config {
        field: "tools.comment_guard.allow_patterns".into(),
        message: err.to_string(),
    })?;
    Ok(BuiltinConfig {
        read_limits: Limits {
            max_lines: config.tools.read.max_lines,
            max_bytes: config.tools.read.max_bytes.as_usize(),
        },
        shell: ShellConfig {
            shell: shell.program.clone(),
            foreground_limit: shell
                .timeout
                .map(|t| t.as_duration())
                .or(shell.background.enabled.then_some(DEFAULT_FOREGROUND_LIMIT)),
            limits: Limits {
                max_lines: shell.max_lines,
                max_bytes: shell.max_bytes.as_usize(),
            },
            pty: shell.pty,
            max_saved_output: Some(shell.max_saved_output.as_u64()),
            background: shell.background.enabled.then(|| BackgroundConfig {
                max_jobs: shell.background.max_jobs as usize,
                max_duration: shell.background.max_duration.map(|d| d.as_duration()),
                ..BackgroundConfig::default()
            }),
            ..ShellConfig::default()
        },
        comments,
    })
}

#[derive(Clone)]
pub struct RuntimeCell(Arc<RwLock<Arc<Runtime>>>);

impl RuntimeCell {
    pub fn new(runtime: Runtime) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(runtime))))
    }

    pub fn current(&self) -> Arc<Runtime> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn replace(&self, runtime: Runtime) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(runtime);
    }
}
