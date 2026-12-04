use loom_view_model::slash::{self, Invocation};

use crate::records::{Policy, Reasoning};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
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
    Resume,
    Archive,
    Unarchive,
    SystemPrompt,
    Help,
}

impl SlashCommand {
    fn of(command: slash::SlashCommand) -> Option<Self> {
        Some(match command {
            slash::SlashCommand::Compact => Self::Compact,
            slash::SlashCommand::Clear => Self::Clear,
            slash::SlashCommand::Rewind => return None,
            slash::SlashCommand::Continue => Self::Continue,
            slash::SlashCommand::Model => Self::Model,
            slash::SlashCommand::Effort => Self::Effort,
            slash::SlashCommand::Policy => Self::Policy,
            slash::SlashCommand::CommentGuard => Self::CommentGuard,
            slash::SlashCommand::Rename => Self::Rename,
            slash::SlashCommand::New => Self::New,
            slash::SlashCommand::Resume => Self::Resume,
            slash::SlashCommand::Archive => Self::Archive,
            slash::SlashCommand::Unarchive => Self::Unarchive,
            slash::SlashCommand::SystemPrompt => Self::SystemPrompt,
            slash::SlashCommand::Help => Self::Help,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct SlashStatus {
    pub busy: bool,
    pub empty: bool,
    pub can_continue: bool,
    pub archived: bool,
}

impl From<SlashStatus> for slash::SessionStatus {
    fn from(status: SlashStatus) -> Self {
        Self {
            busy: status.busy,
            empty: status.empty,
            can_continue: status.can_continue,
            archived: status.archived,
        }
    }
}

impl From<slash::SessionStatus> for SlashStatus {
    fn from(status: slash::SessionStatus) -> Self {
        Self {
            busy: status.busy,
            empty: status.empty,
            can_continue: status.can_continue,
            archived: status.archived,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SlashSuggestion {
    pub command: SlashCommand,
    pub usage: String,
    pub description: String,
    pub completion: String,
    pub takes_argument: bool,
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SlashInvocation {
    Compact { focus: Option<String> },
    Clear,
    Continue,
    Model,
    Effort { effort: Option<Reasoning> },
    Policy { policy: Option<Policy> },
    CommentGuard { enabled: Option<bool> },
    Rename { title: Option<String> },
    New,
    Resume,
    Archive,
    Unarchive,
    SystemPrompt,
    Help,
}

impl SlashInvocation {
    fn of(invocation: Invocation) -> Option<Self> {
        Some(match invocation {
            Invocation::Compact { focus } => Self::Compact { focus },
            Invocation::Clear => Self::Clear,
            Invocation::Rewind => return None,
            Invocation::Continue => Self::Continue,
            Invocation::Model => Self::Model,
            Invocation::Effort(effort) => Self::Effort {
                effort: effort.map(Reasoning::from),
            },
            Invocation::Policy(policy) => Self::Policy {
                policy: policy.map(Policy::from),
            },
            Invocation::CommentGuard(enabled) => Self::CommentGuard { enabled },
            Invocation::Rename(title) => Self::Rename { title },
            Invocation::New => Self::New,
            Invocation::Resume => Self::Resume,
            Invocation::Archive => Self::Archive,
            Invocation::Unarchive => Self::Unarchive,
            Invocation::SystemPrompt => Self::SystemPrompt,
            Invocation::Help => Self::Help,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SlashParse {
    Message,
    Command {
        invocation: SlashInvocation,
        unavailable: Option<String>,
    },
    Invalid {
        message: String,
    },
}

#[uniffi::export]
pub fn slash_suggestions(text: String, status: SlashStatus) -> Vec<SlashSuggestion> {
    slash::suggestions(&text, &status.into())
        .into_iter()
        .filter_map(|suggestion| {
            Some(SlashSuggestion {
                command: SlashCommand::of(suggestion.command)?,
                usage: suggestion.command.usage(),
                description: suggestion.command.description().to_owned(),
                completion: suggestion.command.completion(),
                takes_argument: suggestion.command.argument().is_some(),
                unavailable: suggestion.unavailable.map(str::to_owned),
            })
        })
        .collect()
}

fn left_out(text: &str) -> bool {
    text.trim()
        .strip_prefix('/')
        .and_then(|rest| rest.split_whitespace().next())
        .is_some_and(|name| name == slash::SlashCommand::Rewind.name())
}

#[uniffi::export]
pub fn parse_slash(text: String, status: SlashStatus) -> SlashParse {
    if left_out(&text) {
        return SlashParse::Message;
    }
    match slash::parse(&text) {
        Ok(None) => SlashParse::Message,
        Ok(Some(invocation)) => {
            let unavailable = invocation
                .command()
                .unavailable(&status.into())
                .map(str::to_owned);
            match SlashInvocation::of(invocation) {
                Some(invocation) => SlashParse::Command {
                    invocation,
                    unavailable,
                },
                None => SlashParse::Message,
            }
        }
        Err(message) => SlashParse::Invalid { message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_for_the_app() {
        let idle = SlashStatus::default();
        assert_eq!(parse_slash("hello".into(), idle), SlashParse::Message);
        assert_eq!(
            parse_slash("/effort high".into(), idle),
            SlashParse::Command {
                invocation: SlashInvocation::Effort {
                    effort: Some(Reasoning::High)
                },
                unavailable: None,
            }
        );
        let busy = SlashStatus { busy: true, ..idle };
        assert_eq!(
            parse_slash("/compact".into(), busy),
            SlashParse::Command {
                invocation: SlashInvocation::Compact { focus: None },
                unavailable: Some(slash::BUSY.into()),
            }
        );
        assert!(matches!(
            parse_slash("/clear now".into(), idle),
            SlashParse::Invalid { .. }
        ));
    }

    #[test]
    fn suggests_for_the_app() {
        let list = slash_suggestions("/comp".into(), SlashStatus::default());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].command, SlashCommand::Compact);
        assert_eq!(list[0].usage, "/compact [focus]");
        assert_eq!(list[0].completion, "/compact ");
        assert!(list[0].takes_argument);
    }

    #[test]
    fn leaves_out_rewind() {
        let list = slash_suggestions("/re".into(), SlashStatus::default());
        assert!(list.iter().all(|s| s.usage != "/rewind"));
        assert_eq!(
            parse_slash("/rewind".into(), SlashStatus::default()),
            SlashParse::Message
        );
        assert_eq!(
            parse_slash("/rewind now".into(), SlashStatus::default()),
            SlashParse::Message
        );
    }
}
