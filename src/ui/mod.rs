//! Every string, embed, and color shown to Discord users.

use std::{fmt::Write as _, num::NonZeroU32};

use twilight_model::channel::message::Embed;
use twilight_util::builder::embed::EmbedBuilder;

const COLOR_OK: u32 = 0x2b_8a_3e;
const COLOR_ERROR: u32 = 0xc9_2a_2a;

pub(crate) mod text {
    pub(crate) const NOT_IN_VOICE: &str = "Join a voice channel first.";
    pub(crate) const NOT_SAME_VOICE: &str = "You need to be in the same voice channel as me.";
    pub(crate) const NOTHING_PLAYING: &str = "Nothing is playing right now.";
    pub(crate) const QUEUE_FULL: &str = "The queue is full.";
    pub(crate) const GUILD_ONLY: &str = "This command only works in a server.";
    pub(crate) const EMPTY_QUERY: &str = "Tell me what to play.";
    pub(crate) const UNSUPPORTED_URL: &str =
        "Only YouTube and Spotify track, album, and playlist links are supported.";
    pub(crate) const NO_RESULTS: &str = "I couldn't find anything for that.";
    pub(crate) const SOURCE_TIMEOUT: &str = "Looking that up took too long. Try again.";
    pub(crate) const SOURCE_FAILED: &str = "I couldn't load that track.";
    pub(crate) const INTERNAL: &str = "Something went wrong on my side.";
    pub(crate) const CANNOT_SEE_CHANNEL: &str =
        "I can't see your voice channel. Give me the **View Channel** permission there.";
    pub(crate) const CANNOT_CONNECT: &str =
        "I'm not allowed to join your voice channel. Give me the **Connect** permission there.";
    pub(crate) const CANNOT_SPEAK: &str =
        "I'm not allowed to talk in your voice channel. Give me the **Speak** permission there.";
    pub(crate) const CHANNEL_FULL: &str =
        "Your voice channel is full. Make room, or give me the **Move Members** permission.";
    pub(crate) const STAGE_CHANNEL: &str =
        "I can't play in stage channels yet. Join a normal voice channel.";
    pub(crate) const JOIN_TIMED_OUT: &str =
        "Discord didn't let me into the voice channel in time. Try again in a moment.";
}

/// A finished response to a slash command.
#[derive(Debug)]
pub(crate) struct Reply(Embed);

impl Reply {
    fn new(color: u32, description: String) -> Self {
        Self(
            EmbedBuilder::new()
                .color(color)
                .description(description)
                .build(),
        )
    }

    pub(crate) fn into_embed(self) -> Embed {
        self.0
    }
}

pub(crate) fn error(message: &str) -> Reply {
    Reply::new(COLOR_ERROR, message.to_owned())
}

pub(crate) fn queued(
    title: &str,
    url: &str,
    duration_secs: Option<NonZeroU32>,
    position: usize,
) -> Reply {
    let mut text = format!("Queued [{}]({url})", escape_markdown(title));
    if let Some(secs) = duration_secs {
        let _ = write!(text, " `{}`", fmt_duration(secs.get()));
    }
    let _ = write!(text, " at position {position}.");
    Reply::new(COLOR_OK, text)
}

pub(crate) fn queued_many(count: usize, first_position: usize) -> Reply {
    Reply::new(
        COLOR_OK,
        format!("Queued {count} tracks starting at position {first_position}."),
    )
}

pub(crate) fn skipped() -> Reply {
    Reply::new(COLOR_OK, "Skipped.".to_owned())
}

pub(crate) fn stopped() -> Reply {
    Reply::new(COLOR_OK, "Stopped and left the channel.".to_owned())
}

pub(crate) fn paused(paused: bool) -> Reply {
    Reply::new(
        COLOR_OK,
        if paused { "Paused." } else { "Resumed." }.to_owned(),
    )
}

/// `m:ss`, or `h:mm:ss` from one hour up.
pub(crate) fn fmt_duration(total_secs: u32) -> String {
    let (hours, minutes, seconds) = (total_secs / 3600, total_secs / 60 % 60, total_secs % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn escape_markdown(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '_' | '`' | '~' | '|' | '[' | ']' | '\\' | '>') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_under_an_hour_omit_hours() {
        assert_eq!(fmt_duration(0), "0:00");
        assert_eq!(fmt_duration(65), "1:05");
        assert_eq!(fmt_duration(3599), "59:59");
    }

    #[test]
    fn durations_from_an_hour_include_padded_minutes() {
        assert_eq!(fmt_duration(3600), "1:00:00");
        assert_eq!(fmt_duration(3725), "1:02:05");
    }

    #[test]
    fn titles_cannot_break_link_markdown() {
        assert_eq!(escape_markdown("a]b*c"), "a\\]b\\*c");
    }
}
