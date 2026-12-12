use std::{
    ffi::OsStr,
    num::{NonZeroU32, NonZeroUsize},
    path::PathBuf,
    process::Stdio,
    time::Duration,
};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use tokio::{process::Command, sync::Semaphore};
use url::Url;

use super::{Origin, Resolved, SourceError, TrackMeta};
use crate::config::Config;

// why: Opus in WebM lets songbird forward packets without decoding or re-encoding
const AUDIO_FORMAT: &str = "bestaudio[acodec=opus]";
const TRACK_LINE: &str = "%(id)s\t%(duration)s\t%(title)s";
// why: `playlist:` prints once after the entries; the tag can't collide with an 11-char video id
const PLAYLIST_TAG: &str = "PLAYLIST\t";
const PLAYLIST_LINE: &str = "playlist:PLAYLIST\t%(title)s";
const MISSING: &str = "NA";
// why: stream URLs are locked to the requesting IP; the HTTP client is IPv4-only too
const STREAM_ARGS: &[&str] = &[
    "--force-ipv4",
    "--format",
    AUDIO_FORMAT,
    "--print",
    "%(url)s",
    "--print",
    "%(filesize)s",
    "--print",
    "%(available_at)s",
    "--print",
    "%(http_headers)j",
];
// why: headroom for pauses and reconnects within one play of a reused stream URL
const REUSE_MARGIN_SECS: u64 = 15 * 60;

#[derive(Debug, Clone)]
pub(super) struct StreamInfo {
    pub(super) url: String,
    pub(super) headers: HeaderMap,
    pub(super) content_length: Option<u64>,
    available_at: Option<u64>,
    expires_at: Option<u64>,
}

impl StreamInfo {
    /// How long until `YouTube` accepts the URL; requests before then get "403 Forbidden".
    // why: videos with a pre-roll ad only unlock their stream once the ad would have ended
    pub(super) fn wait_before_fetch(&self, now_unix_secs: u64) -> Option<Duration> {
        let wait = self.available_at?.checked_sub(now_unix_secs)?;
        (wait > 0).then(|| Duration::from_secs(wait))
    }

    /// Whether the URL stays valid for a whole play of a track lasting `duration_secs`.
    // why: unknown lengths (live streams) are never reused, since they could outlast the URL
    pub(super) fn reusable_for(
        &self,
        now_unix_secs: u64,
        duration_secs: Option<NonZeroU32>,
    ) -> bool {
        let (Some(expires_at), Some(duration)) = (self.expires_at, duration_secs) else {
            return false;
        };
        expires_at.saturating_sub(now_unix_secs) > u64::from(duration.get()) + REUSE_MARGIN_SECS
    }
}

#[derive(Debug)]
pub(super) struct YtDlp {
    program: PathBuf,
    permits: Semaphore,
    timeout: Duration,
    playlist_limit: NonZeroUsize,
}

impl YtDlp {
    pub(super) fn new(config: &Config) -> Self {
        Self {
            program: config.ytdlp_path.clone(),
            permits: Semaphore::new(config.ytdlp_concurrency.get()),
            timeout: config.ytdlp_timeout,
            playlist_limit: config.max_playlist_import,
        }
    }

    /// Lightweight metadata for a `YouTube` URL (video or playlist) or a `ytsearchN:` target.
    pub(super) async fn resolve(&self, target: &str) -> Result<Resolved, SourceError> {
        let limit = self.playlist_limit.to_string();
        let stdout = self
            .run(&[
                "--flat-playlist",
                "--playlist-end",
                &limit,
                "--print",
                TRACK_LINE,
                "--print",
                PLAYLIST_LINE,
                "--",
                target,
            ])
            .await?;
        parse_listing(&stdout, self.playlist_limit.get())
    }

    pub(super) async fn search(
        &self,
        terms: &str,
        results: usize,
    ) -> Result<Vec<TrackMeta>, SourceError> {
        Ok(self.resolve(&search_target(terms, results)).await?.tracks)
    }

    pub(super) async fn stream(&self, url: &str) -> Result<StreamInfo, SourceError> {
        let stdout = self
            .run(&[STREAM_ARGS, &["--no-playlist", "--", url]].concat())
            .await?;
        parse_stream_output(&stdout)
    }

    /// The top search result together with its stream, from a single yt-dlp run.
    // why: one process and one page load instead of a flat search now and an extraction later
    pub(super) async fn search_playable(
        &self,
        terms: &str,
    ) -> Result<(TrackMeta, StreamInfo), SourceError> {
        let target = search_target(terms, 1);
        let stdout = self
            .run(&[&["--print", TRACK_LINE], STREAM_ARGS, &["--", &target]].concat())
            .await?;
        parse_playable_output(&stdout)
    }

    async fn run(&self, args: &[&str]) -> Result<String, SourceError> {
        #[expect(
            clippy::expect_used,
            reason = "the semaphore is owned here and never closed"
        )]
        let _permit = self
            .permits
            .acquire()
            .await
            .expect("yt-dlp semaphore is never closed");

        let child = Command::new(&self.program)
            .arg("--ignore-config")
            // why: never download; `--print playlist:` alone would otherwise switch downloading on
            .arg("--simulate")
            .args(args.iter().map(OsStr::new))
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(self.timeout, child)
            .await
            .map_err(|_| SourceError::Timeout)??;

        if !output.status.success() {
            return Err(SourceError::Failed {
                status: output.status,
                stderr: last_line(&output.stderr).into(),
            });
        }
        String::from_utf8(output.stdout).map_err(|_| SourceError::Malformed("non-utf8 output"))
    }
}

// why: the `ytsearchN:` prefix also guarantees user text can never start with `-`
fn search_target(terms: &str, results: usize) -> String {
    format!("ytsearch{results}:{terms}")
}

fn parse_listing(stdout: &str, limit: usize) -> Result<Resolved, SourceError> {
    let mut collection = None;
    let mut tracks = Vec::new();
    for line in stdout.lines() {
        match line.strip_prefix(PLAYLIST_TAG) {
            Some(title) => collection = Some(title.into()),
            None => tracks.extend(parse_track_line(line)),
        }
    }
    if tracks.is_empty() {
        return Err(SourceError::NoResults);
    }
    let limited = tracks.len() >= limit;
    Ok(Resolved {
        collection,
        tracks,
        limited,
    })
}

fn parse_track_line(line: &str) -> Option<TrackMeta> {
    let mut fields = line.splitn(3, '\t');
    let id = fields.next()?;
    let duration = fields.next()?;
    let title = fields.next()?;
    if !is_video_id(id) {
        return None;
    }
    Some(TrackMeta {
        url: format!("https://www.youtube.com/watch?v={id}").into(),
        title: title.into(),
        duration_secs: parse_duration(duration),
        origin: Origin::YouTube,
    })
}

fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse_duration(raw: &str) -> Option<NonZeroU32> {
    let seconds = raw
        .parse::<f64>()
        .ok()
        .filter(|s| s.is_finite() && *s >= 0.0)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked non-negative; saturates"
    )]
    NonZeroU32::new(seconds.round() as u32)
}

fn parse_stream_output(stdout: &str) -> Result<StreamInfo, SourceError> {
    let mut lines = stdout.lines();
    let url = lines
        .next()
        .filter(|u| u.starts_with("https://"))
        .ok_or(SourceError::Malformed("stream url"))?;
    let mut number = || {
        lines
            .next()
            .filter(|s| *s != MISSING)
            .and_then(|s| s.parse().ok())
    };
    let content_length = number();
    let available_at = number();
    let headers = lines.next().map(parse_headers).unwrap_or_default();
    Ok(StreamInfo {
        url: url.to_owned(),
        headers,
        content_length,
        available_at,
        expires_at: url_expiry(url),
    })
}

fn parse_playable_output(stdout: &str) -> Result<(TrackMeta, StreamInfo), SourceError> {
    let (track, stream) = stdout.split_once('\n').ok_or(SourceError::NoResults)?;
    let track = parse_track_line(track).ok_or(SourceError::NoResults)?;
    Ok((track, parse_stream_output(stream)?))
}

/// `YouTube` stream URLs carry their expiry as a unix timestamp in `expire=`.
fn url_expiry(url: &str) -> Option<u64> {
    Url::parse(url)
        .ok()?
        .query_pairs()
        .find(|(key, _)| key == "expire")?
        .1
        .parse()
        .ok()
}

fn parse_headers(json: &str) -> HeaderMap {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str(json) else {
        return HeaderMap::new();
    };
    map.iter()
        .filter_map(|(name, value)| {
            Some((
                HeaderName::from_bytes(name.as_bytes()).ok()?,
                HeaderValue::from_str(value.as_str()?).ok()?,
            ))
        })
        .collect()
}

fn last_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_line_with_tab_in_title_keeps_full_title() {
        let track = parse_track_line("dQw4w9WgXcQ\t212.0\tNever\tGonna").unwrap();
        assert_eq!(&*track.url, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(&*track.title, "Never\tGonna");
        assert_eq!(track.duration_secs.map(NonZeroU32::get), Some(212));
    }

    #[test]
    fn leading_dash_search_cannot_become_a_flag() {
        assert_eq!(search_target("--exec rm", 1), "ytsearch1:--exec rm");
    }

    #[test]
    fn listing_picks_up_the_playlist_title_and_the_import_limit() {
        let out = "dQw4w9WgXcQ\t214\tSong\nyPYZpwSpKmA\t204\tOther\nPLAYLIST\tMy Mix\n";
        let listing = parse_listing(out, 2).unwrap();
        assert_eq!(listing.collection.as_deref(), Some("My Mix"));
        assert_eq!(listing.tracks.len(), 2);
        assert!(listing.limited);
        assert!(!parse_listing(out, 3).unwrap().limited);
    }

    #[test]
    fn single_video_listing_has_no_collection() {
        let listing = parse_listing("dQw4w9WgXcQ\t214\tSong\n", 200).unwrap();
        assert_eq!(listing.collection, None);
    }

    #[test]
    fn missing_duration_is_none() {
        assert_eq!(
            parse_track_line("dQw4w9WgXcQ\tNA\tLive")
                .unwrap()
                .duration_secs,
            None
        );
    }

    #[test]
    fn non_video_ids_are_skipped() {
        assert!(parse_track_line("UCabcdefghijklmnopqrstuv\tNA\tA channel").is_none());
        assert!(parse_track_line("garbage").is_none());
    }

    #[test]
    fn stream_output_parses_url_size_availability_and_headers() {
        let out = "https://rr1.googlevideo.com/x\n3500000\n1796152100\n{\"User-Agent\": \"ua\", \"Bad Header\": \"x\"}\n";
        let info = parse_stream_output(out).unwrap();
        assert_eq!(info.url, "https://rr1.googlevideo.com/x");
        assert_eq!(info.content_length, Some(3_500_000));
        assert_eq!(info.available_at, Some(1_796_152_100));
        assert_eq!(info.headers.len(), 1);
        assert_eq!(info.headers["user-agent"], "ua");
    }

    #[test]
    fn stream_behind_a_preroll_ad_waits_until_available() {
        let info = parse_stream_output("https://x\nNA\n1000\n{}").unwrap();
        assert_eq!(info.wait_before_fetch(996), Some(Duration::from_secs(4)));
        assert_eq!(info.wait_before_fetch(1000), None);
        assert_eq!(info.wait_before_fetch(1005), None);
    }

    #[test]
    fn stream_url_is_reused_only_while_it_outlives_the_track() {
        let out = "https://rr1.googlevideo.com/videoplayback?expire=10000&ip=1\nNA\nNA\n{}";
        let info = parse_stream_output(out).unwrap();
        let three_minutes = NonZeroU32::new(180);
        assert!(info.reusable_for(10_000 - 180 - REUSE_MARGIN_SECS - 1, three_minutes));
        assert!(!info.reusable_for(10_000 - 180 - REUSE_MARGIN_SECS, three_minutes));
        assert!(!info.reusable_for(0, None));
    }

    #[test]
    fn stream_url_without_expiry_is_never_reused() {
        let info = parse_stream_output("https://x/videoplayback\nNA\nNA\n{}").unwrap();
        assert!(!info.reusable_for(0, NonZeroU32::new(1)));
    }

    #[test]
    fn playable_search_output_parses_the_track_and_its_stream() {
        let out = "dQw4w9WgXcQ\t213\tSong\nhttps://rr1.googlevideo.com/x\nNA\nNA\n{}\n";
        let (track, stream) = parse_playable_output(out).unwrap();
        assert_eq!(&*track.url, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(track.duration_secs.map(NonZeroU32::get), Some(213));
        assert_eq!(stream.url, "https://rr1.googlevideo.com/x");
    }

    #[test]
    fn playable_search_without_a_result_finds_nothing() {
        assert!(matches!(
            parse_playable_output(""),
            Err(SourceError::NoResults)
        ));
    }

    #[test]
    fn stream_without_availability_needs_no_wait() {
        let info = parse_stream_output("https://x\nNA\nNA\n{}").unwrap();
        assert_eq!(info.wait_before_fetch(0), None);
    }

    #[test]
    fn stream_output_without_url_is_malformed() {
        assert!(matches!(
            parse_stream_output("NA\nNA\nNA\n{}"),
            Err(SourceError::Malformed(_))
        ));
    }

    #[test]
    fn last_line_skips_trailing_blank_lines() {
        assert_eq!(last_line(b"WARNING: a\nERROR: b\n\n"), "ERROR: b");
    }
}
