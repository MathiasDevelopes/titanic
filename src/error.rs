use crate::{sources::SourceError, ui::text};

/// Crate-wide error. Logged once by the command dispatcher.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BotError {
    #[error(transparent)]
    User(#[from] UserError),
    #[error("source: {0}")]
    Source(#[from] SourceError),
    #[error("discord http: {0}")]
    Discord(#[from] twilight_http::Error),
    #[error("voice: {0}")]
    Voice(#[from] songbird::error::JoinError),
    #[error("command parse: {0}")]
    CommandParse(#[from] twilight_interactions::error::ParseError),
    #[error("unknown command {0:?}")]
    UnknownCommand(Box<str>),
}

/// Mistakes the caller can fix themselves; never worth more than a debug log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum UserError {
    #[error("caller is not in a voice channel")]
    NotInVoice,
    #[error("caller is in a different voice channel")]
    NotSameVoice,
    #[error("nothing is playing")]
    NothingPlaying,
    #[error("queue is full")]
    QueueFull,
    #[error("command used outside a guild")]
    GuildOnly,
}

impl BotError {
    pub(crate) fn user_message(&self) -> &'static str {
        match self {
            Self::User(error) => match error {
                UserError::NotInVoice => text::NOT_IN_VOICE,
                UserError::NotSameVoice => text::NOT_SAME_VOICE,
                UserError::NothingPlaying => text::NOTHING_PLAYING,
                UserError::QueueFull => text::QUEUE_FULL,
                UserError::GuildOnly => text::GUILD_ONLY,
            },
            Self::Source(error) => match error {
                SourceError::EmptyQuery => text::EMPTY_QUERY,
                SourceError::UnsupportedUrl => text::UNSUPPORTED_URL,
                SourceError::NoResults => text::NO_RESULTS,
                SourceError::Timeout => text::SOURCE_TIMEOUT,
                SourceError::Spawn(_)
                | SourceError::Http(_)
                | SourceError::Failed { .. }
                | SourceError::Malformed(_) => text::SOURCE_FAILED,
            },
            Self::Discord(_) | Self::Voice(_) | Self::CommandParse(_) | Self::UnknownCommand(_) => {
                text::INTERNAL
            }
        }
    }

    pub(crate) fn is_user_caused(&self) -> bool {
        matches!(
            self,
            Self::User(_)
                | Self::Source(
                    SourceError::EmptyQuery | SourceError::UnsupportedUrl | SourceError::NoResults
                )
        )
    }
}
