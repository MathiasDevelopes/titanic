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
        "Only Spotify track, album, and playlist links are supported.";
    pub(crate) const PRIVATE_HOST: &str = "I can't play links to local or private addresses.";
    pub(crate) const UNSUPPORTED_STREAM: &str =
        "I can only play MP3 and AAC streams from links like that.";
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
    pub(crate) const NO_SUCH_POSITION: &str =
        "There's no track at that position. `/queue` shows the numbers.";
    pub(crate) const INVALID_VOLUME: &str = "Pick a volume from 0 to 200 percent.";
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

    fn ok(description: String) -> Self {
        Self::new(COLOR_OK, description)
    }

    pub(crate) fn into_embed(self) -> Embed {
        self.0
    }
}

/// How a track is shown: a linked title and, when known, its length.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TrackView<'a> {
    pub(crate) title: &'a str,
    pub(crate) url: &'a str,
    pub(crate) duration_secs: Option<NonZeroU32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repeat {
    Off,
    Track,
    Queue,
}

/// The result of one `/play`.
#[derive(Debug)]
pub(crate) struct QueuedView<'a> {
    pub(crate) first: TrackView<'a>,
    pub(crate) collection: Option<&'a str>,
    pub(crate) count: usize,
    pub(crate) dropped: usize,
    pub(crate) limited: bool,
    pub(crate) starts_now: bool,
    pub(crate) first_position: Option<usize>,
}

/// What a radio station reports about itself while it plays.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StationView<'a> {
    pub(crate) song: Option<&'a str>,
    pub(crate) description: Option<&'a str>,
}

#[derive(Debug)]
pub(crate) struct NowPlayingView<'a> {
    pub(crate) track: TrackView<'a>,
    pub(crate) station: Option<StationView<'a>>,
    pub(crate) position_secs: u32,
    pub(crate) paused: bool,
    /// Album/playlist title, track number, and album/playlist size.
    pub(crate) group: Option<(&'a str, u32, u32)>,
    pub(crate) next: Option<TrackView<'a>>,
    pub(crate) repeat: Repeat,
    pub(crate) volume_percent: u8,
}

#[derive(Debug)]
pub(crate) struct QueueLine<'a> {
    pub(crate) position: usize,
    pub(crate) track: TrackView<'a>,
    pub(crate) group: Option<&'a str>,
}

#[derive(Debug)]
pub(crate) struct QueuePageView<'a> {
    pub(crate) now: Option<TrackView<'a>>,
    pub(crate) lines: Vec<QueueLine<'a>>,
    pub(crate) page: usize,
    pub(crate) pages: usize,
    pub(crate) total: usize,
    pub(crate) total_secs: u64,
    pub(crate) repeat: Repeat,
}

/// Tracks shown per `/queue` page.
pub(crate) const QUEUE_PAGE_SIZE: usize = 10;
const PROGRESS_CELLS: usize = 14;

pub(crate) fn error(message: &str) -> Reply {
    Reply::new(COLOR_ERROR, message.to_owned())
}

pub(crate) fn queued(view: &QueuedView<'_>) -> Reply {
    let mut text = String::new();
    match view.collection.filter(|_| view.count > 1) {
        None if view.starts_now => {
            let _ = write!(text, "▶️ Now playing {}", track_link(&view.first));
        }
        None => {
            let position = view.first_position.unwrap_or(1);
            let _ = write!(
                text,
                "Queued {} at **#{position}**",
                track_link(&view.first)
            );
        }
        Some(collection) => {
            let _ = writeln!(
                text,
                "📀 Queued **{}** · {} tracks",
                escape_markdown(collection),
                view.count
            );
            if view.starts_now {
                let _ = write!(text, "▶️ Starting with {}", track_link(&view.first));
            } else if let Some(position) = view.first_position {
                let _ = write!(text, "Starts at **#{position}** in the queue");
            }
        }
    }
    if view.dropped > 0 {
        let _ = write!(
            text,
            "\n⚠️ The queue is full, so {} tracks were left out.",
            view.dropped
        );
    }
    if view.limited {
        let imported = view.count + view.dropped;
        let _ = write!(text, "\nℹ️ Only the first {imported} tracks were imported.");
    }
    Reply::ok(text)
}

pub(crate) fn skipped(title: &str, count: usize) -> Reply {
    Reply::ok(if count > 1 {
        format!(
            "⏭️ Skipped the rest of **{}** ({count} tracks).",
            escape_markdown(title)
        )
    } else {
        format!("⏭️ Skipped **{}**.", escape_markdown(title))
    })
}

pub(crate) fn stopped() -> Reply {
    Reply::ok("⏹️ Stopped, cleared the queue, and left the channel.".to_owned())
}

pub(crate) fn paused(paused: bool) -> Reply {
    Reply::ok(
        if paused {
            "⏸️ Paused."
        } else {
            "▶️ Resumed."
        }
        .to_owned(),
    )
}

pub(crate) fn removed(position: usize, title: &str) -> Reply {
    Reply::ok(format!(
        "🗑️ Removed **#{position}** {}.",
        escape_markdown(title)
    ))
}

pub(crate) fn cleared(count: usize) -> Reply {
    Reply::ok(match count {
        0 => "The queue was already empty.".to_owned(),
        1 => "🧹 Removed 1 track from the queue.".to_owned(),
        _ => format!("🧹 Removed {count} tracks from the queue."),
    })
}

pub(crate) fn shuffled(count: usize) -> Reply {
    Reply::ok(if count < 2 {
        "There's nothing to shuffle.".to_owned()
    } else {
        format!("🔀 Shuffled {count} tracks.")
    })
}

pub(crate) fn repeat_set(repeat: Repeat) -> Reply {
    Reply::ok(
        match repeat {
            Repeat::Off => "➡️ Looping is off.",
            Repeat::Track => "🔂 Looping the current track.",
            Repeat::Queue => "🔁 Looping the whole queue.",
        }
        .to_owned(),
    )
}

pub(crate) fn volume_set(percent: u8) -> Reply {
    let mut text = format!("🔊 Volume set to **{percent}%**.");
    if percent != 100 {
        text.push_str(
            "\nAny volume other than 100% makes me re-encode the audio, which uses more CPU.",
        );
    }
    Reply::ok(text)
}

pub(crate) fn now_playing(view: &NowPlayingView<'_>) -> Reply {
    let icon = if view.paused { "⏸️" } else { "▶️" };
    let mut text = format!("{icon} {}\n", track_link(&view.track));
    if let Some(station) = view.station {
        push_station(&mut text, station);
    }
    if let Some(total) = view.track.duration_secs {
        let _ = writeln!(
            text,
            "`{} / {}` {}",
            fmt_duration(view.position_secs.into()),
            fmt_duration(total.get().into()),
            progress_bar(view.position_secs, total.get())
        );
    }
    if let Some((title, number, size)) = view.group {
        let _ = writeln!(
            text,
            "📀 **{}** · track {number} of {size}",
            escape_markdown(title)
        );
    }
    match &view.next {
        Some(next) => {
            let _ = write!(text, "\nUp next: {}", track_link(next));
        }
        None => text.push_str("\nNothing queued after this."),
    }
    push_status(&mut text, view.repeat, view.volume_percent);
    Reply::ok(text)
}

pub(crate) fn queue_page(view: &QueuePageView<'_>) -> Reply {
    let mut text = String::new();
    if let Some(now) = &view.now {
        let _ = writeln!(text, "**Now playing:** {}\n", track_link(now));
    }
    if view.total == 0 {
        text.push_str("Nothing queued after this.");
    } else {
        let _ = writeln!(
            text,
            "**Up next** · {} tracks · {}",
            view.total,
            fmt_duration(view.total_secs)
        );
        let mut heading = None;
        for line in &view.lines {
            if line.group.is_some() && line.group != heading {
                let _ = writeln!(
                    text,
                    "📀 **{}**",
                    escape_markdown(line.group.unwrap_or_default())
                );
            }
            heading = line.group;
            let _ = writeln!(text, "`{}.` {}", line.position, track_link(&line.track));
        }
        if view.pages > 1 {
            let _ = write!(text, "\nPage {}/{}", view.page, view.pages);
            if view.page < view.pages {
                let _ = write!(text, " · `/queue page:{}` for more", view.page + 1);
            }
        }
    }
    push_status(&mut text, view.repeat, 100);
    Reply::ok(text)
}

/// Which slice of a list to show for a requested 1-based page, clamped to what exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Page {
    pub(crate) number: usize,
    pub(crate) count: usize,
    pub(crate) first_index: usize,
}

pub(crate) fn paginate(total: usize, requested: usize) -> Page {
    let count = total.div_ceil(QUEUE_PAGE_SIZE).max(1);
    let number = requested.clamp(1, count);
    Page {
        number,
        count,
        first_index: (number - 1) * QUEUE_PAGE_SIZE,
    }
}

fn push_station(text: &mut String, station: StationView<'_>) {
    if let Some(song) = station.song {
        let _ = writeln!(text, "🎵 {}", escape_markdown(song));
    }
    if let Some(description) = station.description {
        let _ = writeln!(text, "-# {}", escape_markdown(description));
    }
}

fn push_status(text: &mut String, repeat: Repeat, volume_percent: u8) {
    match repeat {
        Repeat::Off => {}
        Repeat::Track => text.push_str("\n🔂 Looping this track"),
        Repeat::Queue => text.push_str("\n🔁 Looping the queue"),
    }
    if volume_percent != 100 {
        let _ = write!(text, "\n🔊 Volume {volume_percent}%");
    }
}

fn track_link(track: &TrackView<'_>) -> String {
    let mut link = format!("[{}]({})", escape_markdown(track.title), track.url);
    if let Some(secs) = track.duration_secs {
        let _ = write!(link, " `{}`", fmt_duration(secs.get().into()));
    }
    link
}

fn progress_bar(position_secs: u32, total_secs: u32) -> String {
    let filled = (u64::from(position_secs.min(total_secs)) * PROGRESS_CELLS as u64)
        .checked_div(u64::from(total_secs))
        .unwrap_or(0);
    let filled = usize::try_from(filled)
        .unwrap_or(PROGRESS_CELLS)
        .min(PROGRESS_CELLS - 1);
    format!(
        "{}🔘{}",
        "▬".repeat(filled),
        "▬".repeat(PROGRESS_CELLS - 1 - filled)
    )
}

/// `m:ss`, or `h:mm:ss` from one hour up.
pub(crate) fn fmt_duration(total_secs: u64) -> String {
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
    fn progress_bar_moves_with_position_and_stays_in_bounds() {
        assert!(progress_bar(0, 100).starts_with("🔘"));
        assert!(progress_bar(100, 100).ends_with("🔘"));
        assert!(progress_bar(500, 100).ends_with("🔘"));
        assert_eq!(progress_bar(50, 100).chars().count(), PROGRESS_CELLS);
    }

    #[test]
    fn pages_are_clamped_to_what_exists() {
        assert_eq!(
            paginate(0, 1),
            Page {
                number: 1,
                count: 1,
                first_index: 0
            }
        );
        assert_eq!(
            paginate(25, 2),
            Page {
                number: 2,
                count: 3,
                first_index: 10
            }
        );
        assert_eq!(
            paginate(25, 9),
            Page {
                number: 3,
                count: 3,
                first_index: 20
            }
        );
        assert_eq!(paginate(25, 0).number, 1);
    }

    #[test]
    fn titles_cannot_break_link_markdown() {
        assert_eq!(escape_markdown("a]b*c"), "a\\]b\\*c");
    }

    #[test]
    fn station_shows_only_what_it_reported() {
        let mut text = String::new();
        push_station(
            &mut text,
            StationView {
                song: Some("Artist - *Song*"),
                description: None,
            },
        );
        assert_eq!(text, "🎵 Artist - \\*Song\\*\n");

        text.clear();
        push_station(
            &mut text,
            StationView {
                song: None,
                description: Some("Talk radio"),
            },
        );
        assert_eq!(text, "-# Talk radio\n");
    }
}
