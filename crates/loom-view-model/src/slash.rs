use loom_proto::{PolicyAction, ReasoningEffort};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlashCommand {
    Compact,
    Clear,
    Continue,
    Model,
    Effort,
    Policy,
    CommentGuard,
    Rename,
    New,
    Cd,
    Resume,
    Archive,
    Unarchive,
    SystemPrompt,
    Help,
}

pub const COMMANDS: [SlashCommand; 15] = [
    SlashCommand::Compact,
    SlashCommand::Clear,
    SlashCommand::Continue,
    SlashCommand::Model,
    SlashCommand::Effort,
    SlashCommand::Policy,
    SlashCommand::CommentGuard,
    SlashCommand::Rename,
    SlashCommand::New,
    SlashCommand::Cd,
    SlashCommand::Resume,
    SlashCommand::Archive,
    SlashCommand::Unarchive,
    SlashCommand::SystemPrompt,
    SlashCommand::Help,
];

const EFFORT_VALUES: [(&str, ReasoningEffort); 6] = [
    ("none", ReasoningEffort::None),
    ("minimal", ReasoningEffort::Minimal),
    ("low", ReasoningEffort::Low),
    ("medium", ReasoningEffort::Medium),
    ("high", ReasoningEffort::High),
    ("xhigh", ReasoningEffort::Xhigh),
];

const POLICY_VALUES: [(&str, PolicyAction); 4] = [
    ("ask", PolicyAction::Ask),
    ("allow", PolicyAction::Allow),
    ("allow-harmful", PolicyAction::AllowHarmful),
    ("deny", PolicyAction::Deny),
];

const COMMENT_GUARD_VALUES: [(&str, bool); 2] = [("on", true), ("off", false)];

pub const BUSY: &str = "Not available during a turn";
pub const EMPTY: &str = "The conversation is empty";
pub const NOTHING_TO_CONTINUE: &str = "The last turn was not interrupted and did not fail";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionStatus {
    pub busy: bool,
    pub empty: bool,
    pub can_continue: bool,
    pub archived: bool,
}

impl SlashCommand {
    pub fn name(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Clear => "clear",
            Self::Continue => "continue",
            Self::Model => "model",
            Self::Effort => "effort",
            Self::Policy => "policy",
            Self::CommentGuard => "comment-guard",
            Self::Rename => "rename",
            Self::New => "new",
            Self::Cd => "cd",
            Self::Resume => "resume",
            Self::Archive => "archive",
            Self::Unarchive => "unarchive",
            Self::SystemPrompt => "system-prompt",
            Self::Help => "help",
        }
    }

    pub fn argument(self) -> Option<&'static str> {
        match self {
            Self::Compact => Some("[focus]"),
            Self::Effort => Some("[none|minimal|low|medium|high|xhigh]"),
            Self::Policy => Some("[ask|allow|allow-harmful|deny]"),
            Self::CommentGuard => Some("[on|off]"),
            Self::Rename => Some("[title]"),
            Self::New => Some("[directory]"),
            Self::Cd => Some("[directory]"),
            _ => None,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Compact => "Summarize the earlier turns to free context",
            Self::Clear => "Start the conversation again",
            Self::Continue => "Continue the last turn after an interrupt or a failure",
            Self::Model => "Choose the model of this session",
            Self::Effort => "Set the reasoning effort of this session",
            Self::Policy => "Set what occurs with tool calls that no rule matches",
            Self::CommentGuard => "Turn the comment guard of this session on or off",
            Self::Rename => "Rename this session",
            Self::New => "Start a new session in this codespace",
            Self::Cd => "Change the working directory of this session",
            Self::Resume => "Open an archived session",
            Self::Archive => "Archive this session and close its tab",
            Self::Unarchive => "Restore this archived session to the list",
            Self::SystemPrompt => "Show the system prompt and the tools",
            Self::Help => "Show the commands",
        }
    }

    pub fn usage(self) -> String {
        match self.argument() {
            Some(argument) => format!("/{} {argument}", self.name()),
            None => format!("/{}", self.name()),
        }
    }

    pub fn completion(self) -> String {
        match self.argument() {
            Some(_) => format!("/{} ", self.name()),
            None => format!("/{}", self.name()),
        }
    }

    pub fn listed(self, status: &SessionStatus) -> bool {
        match self {
            Self::Archive => !status.archived,
            Self::Unarchive => status.archived,
            _ => true,
        }
    }

    pub fn unavailable(self, status: &SessionStatus) -> Option<&'static str> {
        match self {
            Self::Compact | Self::Clear | Self::Continue | Self::Cd if status.busy => Some(BUSY),
            Self::Compact | Self::Clear if status.empty => Some(EMPTY),
            Self::Continue if !status.can_continue => Some(NOTHING_TO_CONTINUE),
            _ => None,
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        COMMANDS.into_iter().find(|command| command.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    Compact { focus: Option<String> },
    Clear,
    Continue,
    Model,
    Effort(Option<ReasoningEffort>),
    Policy(Option<PolicyAction>),
    CommentGuard(Option<bool>),
    Rename(Option<String>),
    New(Option<String>),
    Cd(Option<String>),
    Resume,
    Archive,
    Unarchive,
    SystemPrompt,
    Help,
}

impl Invocation {
    pub fn command(&self) -> SlashCommand {
        match self {
            Self::Compact { .. } => SlashCommand::Compact,
            Self::Clear => SlashCommand::Clear,
            Self::Continue => SlashCommand::Continue,
            Self::Model => SlashCommand::Model,
            Self::Effort(_) => SlashCommand::Effort,
            Self::Policy(_) => SlashCommand::Policy,
            Self::CommentGuard(_) => SlashCommand::CommentGuard,
            Self::Rename(_) => SlashCommand::Rename,
            Self::New(_) => SlashCommand::New,
            Self::Cd(_) => SlashCommand::Cd,
            Self::Resume => SlashCommand::Resume,
            Self::Archive => SlashCommand::Archive,
            Self::Unarchive => SlashCommand::Unarchive,
            Self::SystemPrompt => SlashCommand::SystemPrompt,
            Self::Help => SlashCommand::Help,
        }
    }
}

fn value<T: Copy>(
    command: SlashCommand,
    values: &[(&str, T)],
    argument: Option<&str>,
) -> Result<Option<T>, String> {
    let Some(argument) = argument else {
        return Ok(None);
    };
    let wanted = argument.to_lowercase();
    values
        .iter()
        .find(|(name, _)| *name == wanted)
        .map(|(_, value)| Some(*value))
        .ok_or_else(|| {
            format!(
                "Unknown value \"{argument}\" for /{}. Use {}.",
                command.name(),
                command.argument().unwrap_or_default()
            )
        })
}

pub fn parse(text: &str) -> Result<Option<Invocation>, String> {
    let Some(rest) = text.trim().strip_prefix('/') else {
        return Ok(None);
    };
    let (name, argument) = match rest.split_once(char::is_whitespace) {
        Some((name, argument)) => (name, Some(argument.trim()).filter(|a| !a.is_empty())),
        None => (rest, None),
    };
    let Some(command) = SlashCommand::from_name(name) else {
        return Ok(None);
    };
    if command.argument().is_none()
        && let Some(argument) = argument
    {
        return Err(format!(
            "/{} does not take an argument, but got \"{argument}\".",
            command.name()
        ));
    }
    let owned = argument.map(str::to_owned);
    Ok(Some(match command {
        SlashCommand::Compact => Invocation::Compact { focus: owned },
        SlashCommand::Clear => Invocation::Clear,
        SlashCommand::Continue => Invocation::Continue,
        SlashCommand::Model => Invocation::Model,
        SlashCommand::Effort => Invocation::Effort(value(command, &EFFORT_VALUES, argument)?),
        SlashCommand::Policy => Invocation::Policy(value(command, &POLICY_VALUES, argument)?),
        SlashCommand::CommentGuard => {
            Invocation::CommentGuard(value(command, &COMMENT_GUARD_VALUES, argument)?)
        }
        SlashCommand::Rename => Invocation::Rename(owned),
        SlashCommand::New => Invocation::New(owned),
        SlashCommand::Cd => Invocation::Cd(owned),
        SlashCommand::Resume => Invocation::Resume,
        SlashCommand::Archive => Invocation::Archive,
        SlashCommand::Unarchive => Invocation::Unarchive,
        SlashCommand::SystemPrompt => Invocation::SystemPrompt,
        SlashCommand::Help => Invocation::Help,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suggestion {
    pub command: SlashCommand,
    pub unavailable: Option<&'static str>,
}

pub fn suggestions(text: &str, status: &SessionStatus) -> Vec<Suggestion> {
    let Some(query) = text.strip_prefix('/') else {
        return Vec::new();
    };
    if query.contains(char::is_whitespace) {
        return Vec::new();
    }
    let query = query.to_lowercase();
    let listed = || COMMANDS.into_iter().filter(|c| c.listed(status));
    let prefixed = listed().filter(|c| c.name().starts_with(&query));
    let containing = listed().filter(|c| {
        query.chars().count() > 1 && !c.name().starts_with(&query) && c.name().contains(&query)
    });
    prefixed
        .chain(containing)
        .map(|command| Suggestion {
            command,
            unavailable: command.unavailable(status),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[Suggestion]) -> Vec<&'static str> {
        list.iter().map(|s| s.command.name()).collect()
    }

    #[test]
    fn text_without_a_known_command_is_a_message() {
        for text in [
            "hello",
            "/etc/hosts is wrong",
            "/clearly not",
            "/",
            "",
            "path /clear",
            "/rewind",
        ] {
            assert_eq!(parse(text), Ok(None), "{text}");
        }
    }

    #[test]
    fn parses_commands_and_their_arguments() {
        assert_eq!(parse("/clear"), Ok(Some(Invocation::Clear)));
        assert_eq!(parse("  /clear \n"), Ok(Some(Invocation::Clear)));
        assert_eq!(
            parse("/compact"),
            Ok(Some(Invocation::Compact { focus: None }))
        );
        assert_eq!(
            parse("/compact  the API\nand tests "),
            Ok(Some(Invocation::Compact {
                focus: Some("the API\nand tests".into())
            }))
        );
        assert_eq!(parse("/model"), Ok(Some(Invocation::Model)));
        assert_eq!(
            parse("/effort HIGH"),
            Ok(Some(Invocation::Effort(Some(ReasoningEffort::High))))
        );
        assert_eq!(parse("/effort"), Ok(Some(Invocation::Effort(None))));
        assert_eq!(
            parse("/policy allow-harmful"),
            Ok(Some(Invocation::Policy(Some(PolicyAction::AllowHarmful))))
        );
        assert_eq!(
            parse("/comment-guard off"),
            Ok(Some(Invocation::CommentGuard(Some(false))))
        );
        assert_eq!(
            parse("/rename New title"),
            Ok(Some(Invocation::Rename(Some("New title".into()))))
        );
        assert_eq!(parse("/rename"), Ok(Some(Invocation::Rename(None))));
        assert_eq!(
            parse("/cd  /workspaces/app "),
            Ok(Some(Invocation::Cd(Some("/workspaces/app".into()))))
        );
        assert_eq!(
            parse("/new app"),
            Ok(Some(Invocation::New(Some("app".into()))))
        );
        assert_eq!(parse("/new"), Ok(Some(Invocation::New(None))));
        for command in COMMANDS {
            assert_eq!(
                parse(&format!("/{}", command.name())).map(|i| i.map(|i| i.command())),
                Ok(Some(command))
            );
        }
    }

    #[test]
    fn rejects_wrong_arguments() {
        let err = parse("/effort extreme").unwrap_err();
        assert!(err.contains("\"extreme\""), "{err}");
        assert!(
            err.contains("[none|minimal|low|medium|high|xhigh]"),
            "{err}"
        );
        assert!(parse("/comment-guard maybe").is_err());
        let err = parse("/model gpt-5").unwrap_err();
        assert!(err.contains("/model does not take an argument"), "{err}");
        assert!(parse("/clear all").is_err());
    }

    #[test]
    fn some_commands_wait_for_an_idle_session() {
        let busy = SessionStatus {
            busy: true,
            can_continue: true,
            ..Default::default()
        };
        for command in [
            SlashCommand::Compact,
            SlashCommand::Clear,
            SlashCommand::Continue,
            SlashCommand::Cd,
        ] {
            assert_eq!(command.unavailable(&busy), Some(BUSY));
        }
        for command in [
            SlashCommand::Model,
            SlashCommand::Effort,
            SlashCommand::Policy,
            SlashCommand::CommentGuard,
        ] {
            assert_eq!(command.unavailable(&busy), None);
        }
        let empty = SessionStatus {
            empty: true,
            ..Default::default()
        };
        assert_eq!(SlashCommand::Clear.unavailable(&empty), Some(EMPTY));
        assert_eq!(
            SlashCommand::Continue.unavailable(&empty),
            Some(NOTHING_TO_CONTINUE)
        );
        let stopped = SessionStatus {
            can_continue: true,
            ..Default::default()
        };
        assert_eq!(SlashCommand::Continue.unavailable(&stopped), None);
    }

    #[test]
    fn suggests_the_commands_that_match_the_name() {
        let status = SessionStatus::default();
        let all = suggestions("/", &status);
        assert_eq!(all.len(), COMMANDS.len() - 1);
        assert!(!names(&all).contains(&"unarchive"));
        assert_eq!(
            names(&suggestions("/c", &status)),
            ["compact", "clear", "continue", "comment-guard", "cd"]
        );
        assert_eq!(names(&suggestions("/RE", &status)), ["rename", "resume"]);
        assert_eq!(names(&suggestions("/arch", &status)), ["archive"]);
        let archived = SessionStatus {
            archived: true,
            ..Default::default()
        };
        assert_eq!(names(&suggestions("/arch", &archived)), ["unarchive"]);
        assert_eq!(names(&suggestions("/prompt", &status)), ["system-prompt"]);
        assert!(suggestions("/clear ", &status).is_empty());
        assert!(suggestions("hi /c", &status).is_empty());
        assert!(suggestions("/zzz", &status).is_empty());
        let busy = SessionStatus {
            busy: true,
            ..Default::default()
        };
        let clear = suggestions("/clear", &busy);
        assert_eq!(clear[0].unavailable, Some(BUSY));
    }

    #[test]
    fn completions_leave_room_for_an_argument() {
        assert_eq!(SlashCommand::Compact.completion(), "/compact ");
        assert_eq!(SlashCommand::Clear.completion(), "/clear");
        assert_eq!(
            SlashCommand::Effort.usage(),
            "/effort [none|minimal|low|medium|high|xhigh]"
        );
    }
}
