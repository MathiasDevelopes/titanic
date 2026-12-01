//! Turns user queries into queue metadata and, right before playback, into a playable stream.

mod query;
mod spotify;
mod ytdlp;

use std::{
    net::{IpAddr, Ipv4Addr},
    num::NonZeroU32,
    time::{SystemTime, UNIX_EPOCH},
};

use reqwest::Client;
use songbird::input::{HttpRequest, Input};

use crate::config::Config;

pub(crate) use query::Query;
use spotify::Spotify;
use ytdlp::YtDlp;

/// Lightweight queue entry. The stream URL is only extracted when the track is about to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackMeta {
    pub(crate) url: Box<str>,
    pub(crate) title: Box<str>,
    pub(crate) duration_secs: Option<NonZeroU32>,
    pub(crate) origin: Origin,
}

/// Everything one `/play` query resolved to.
#[derive(Debug)]
pub(crate) struct Resolved {
    /// Album or playlist name, when the query was one.
    pub(crate) collection: Option<Box<str>>,
    pub(crate) tracks: Vec<TrackMeta>,
    /// The import stopped at a size limit, so the source may have more tracks.
    pub(crate) limited: bool,
}

/// Where a track's metadata came from, which decides how it is turned into audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// `url` is a `YouTube` video, streamed directly.
    YouTube,
    /// `url` is a Spotify page; `title` ("artists - title") is searched on `YouTube`.
    Spotify,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SourceError {
    #[error("empty query")]
    EmptyQuery,
    #[error("unsupported url host")]
    UnsupportedUrl,
    #[error("no results")]
    NoResults,
    #[error("timed out")]
    Timeout,
    #[error("http: {0}")]
    Http(reqwest::Error),
    #[error("failed to run yt-dlp: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("yt-dlp exited with {status}: {stderr}")]
    Failed {
        status: std::process::ExitStatus,
        stderr: Box<str>,
    },
    #[error("unexpected source output: {0}")]
    Malformed(&'static str),
}

#[derive(Debug)]
pub(crate) struct Sources {
    ytdlp: YtDlp,
    spotify: Spotify,
    http: Client,
}

impl Sources {
    pub(crate) fn new(config: &Config) -> Result<Self, SourceError> {
        // why: must match yt-dlp's `--force-ipv4`, or YouTube rejects the stream URL with 403
        let http = Client::builder()
            .local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
            .build()?;
        Ok(Self {
            ytdlp: YtDlp::new(config),
            spotify: Spotify::new(http.clone(), config),
            http,
        })
    }

    pub(crate) async fn resolve(&self, query: &Query) -> Result<Resolved, SourceError> {
        match query {
            Query::YouTube(url) => self.ytdlp.resolve(url.as_str()).await,
            Query::Spotify(link) => self.spotify.resolve(link).await,
            Query::Search(terms) => Ok(Resolved {
                collection: None,
                tracks: self.ytdlp.search(terms, 1).await?,
                limited: false,
            }),
        }
    }

    pub(crate) async fn open(&self, track: &TrackMeta) -> Result<Input, SourceError> {
        let matched;
        let url = match track.origin {
            Origin::YouTube => &track.url,
            Origin::Spotify => {
                matched = self.find_on_youtube(track).await?;
                &matched.url
            }
        };
        let stream = self.ytdlp.stream(url).await?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        if let Some(wait) = stream.wait_before_fetch(now) {
            tracing::debug!(%url, ?wait, "waiting for YouTube to release the stream");
            tokio::time::sleep(wait).await;
        }
        Ok(HttpRequest {
            client: self.http.clone(),
            request: stream.url,
            headers: stream.headers,
            content_length: stream.content_length,
        }
        .into())
    }

    async fn find_on_youtube(&self, track: &TrackMeta) -> Result<TrackMeta, SourceError> {
        let candidates = self
            .ytdlp
            .search(&track.title, spotify::MATCH_CANDIDATES)
            .await?;
        spotify::pick_match(&candidates, track.duration_secs)
            .cloned()
            .ok_or(SourceError::NoResults)
    }
}

impl From<reqwest::Error> for SourceError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else {
            Self::Http(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use songbird::input::codecs::{get_codec_registry, get_probe};

    use super::*;

    /// Needs network access and yt-dlp (set `YTDLP_PATH` if it is not on `PATH`).
    #[tokio::test]
    #[ignore = "network: runs yt-dlp against YouTube"]
    async fn youtube_search_resolves_to_a_playable_stream() {
        let config = Config::from_lookup(|key| {
            std::env::var(key)
                .ok()
                .or_else(|| (key == "DISCORD_TOKEN").then(|| "unused".to_owned()))
        })
        .unwrap();
        let sources = Sources::new(&config).unwrap();

        let tracks = sources
            .resolve(&Query::parse("rick astley never gonna give you up").unwrap())
            .await
            .unwrap()
            .tracks;
        let input = sources.open(&tracks[0]).await.unwrap();
        let input = input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .unwrap();

        assert!(input.is_playable());
    }

    /// Needs network access and yt-dlp (set `YTDLP_PATH` if it is not on `PATH`).
    #[tokio::test]
    #[ignore = "network: reads Spotify embed pages and searches YouTube"]
    async fn spotify_links_resolve_and_a_track_plays_from_youtube() {
        let config = Config::from_lookup(|key| {
            std::env::var(key)
                .ok()
                .or_else(|| (key == "DISCORD_TOKEN").then(|| "unused".to_owned()))
        })
        .unwrap();
        let sources = Sources::new(&config).unwrap();
        let album = Query::parse("https://open.spotify.com/album/6DEjYFkNZh67HP7R9PSZvv").unwrap();
        assert_eq!(sources.resolve(&album).await.unwrap().tracks.len(), 15);

        let track = Query::parse("spotify:track:4PTG3Z6ehGkBFwjybzWkR8").unwrap();
        let tracks = sources.resolve(&track).await.unwrap().tracks;
        assert_eq!(&*tracks[0].title, "Rick Astley - Never Gonna Give You Up");
        let input = sources.open(&tracks[0]).await.unwrap();
        let input = input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .unwrap();

        assert!(input.is_playable());
    }
}
