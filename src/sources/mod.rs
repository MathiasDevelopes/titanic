//! Turns user queries into queue metadata and, right before playback, into a playable stream.

mod query;
mod ytdlp;

use std::num::NonZeroU32;

use reqwest::Client;
use songbird::input::{HttpRequest, Input};

use crate::config::Config;

pub(crate) use query::Query;
use ytdlp::YtDlp;

/// Lightweight queue entry. The stream URL is only extracted when the track is about to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackMeta {
    pub(crate) url: Box<str>,
    pub(crate) title: Box<str>,
    pub(crate) duration_secs: Option<NonZeroU32>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SourceError {
    #[error("empty query")]
    EmptyQuery,
    #[error("unsupported url host")]
    UnsupportedUrl,
    #[error("no results")]
    NoResults,
    #[error("yt-dlp timed out")]
    Timeout,
    #[error("failed to run yt-dlp: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("yt-dlp exited with {status}: {stderr}")]
    Failed {
        status: std::process::ExitStatus,
        stderr: Box<str>,
    },
    #[error("unexpected yt-dlp output: {0}")]
    Malformed(&'static str),
}

#[derive(Debug)]
pub(crate) struct Sources {
    ytdlp: YtDlp,
    http: Client,
}

impl Sources {
    pub(crate) fn new(config: &Config) -> Self {
        Self {
            ytdlp: YtDlp::new(config),
            http: Client::new(),
        }
    }

    pub(crate) async fn resolve(&self, query: &Query) -> Result<Vec<TrackMeta>, SourceError> {
        self.ytdlp.resolve(query).await
    }

    pub(crate) async fn open(&self, track: &TrackMeta) -> Result<Input, SourceError> {
        let stream = self.ytdlp.stream(&track.url).await?;
        Ok(HttpRequest {
            client: self.http.clone(),
            request: stream.url,
            headers: stream.headers,
            content_length: stream.content_length,
        }
        .into())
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
        let sources = Sources::new(&config);

        let tracks = sources
            .resolve(&Query::parse("rick astley never gonna give you up").unwrap())
            .await
            .unwrap();
        let input = sources.open(&tracks[0]).await.unwrap();
        let input = input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .unwrap();

        assert!(input.is_playable());
    }
}
