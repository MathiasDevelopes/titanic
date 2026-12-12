//! Turns user queries into queue metadata and, right before playback, into a playable stream.

mod adts;
mod cache;
mod direct;
mod icy;
mod net_guard;
mod query;
mod spotify;
mod ytdlp;

use std::{
    net::{IpAddr, Ipv4Addr},
    num::NonZeroU32,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use reqwest::Client;
use songbird::input::{HttpRequest, Input};

use crate::{config::Config, sync::lock};

use cache::Lru;
use direct::StationRequest;
pub(crate) use direct::{Station, StationInfo};
pub(crate) use query::Query;
use spotify::Spotify;
use ytdlp::{StreamInfo, YtDlp};

/// Lightweight queue entry. The stream URL is only extracted when the track is about to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackMeta {
    pub(crate) url: Box<str>,
    pub(crate) title: Box<str>,
    pub(crate) duration_secs: Option<NonZeroU32>,
    pub(crate) origin: Origin,
}

/// A stream ready for songbird, with what the station reports while it plays, if it is radio.
pub(crate) struct Opened {
    pub(crate) input: Input,
    pub(crate) station: Option<Arc<StationInfo>>,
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

/// Whether a query's first track plays right away, which makes fetching its stream early pay off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Starts {
    Now,
    Later,
}

/// Where a track's metadata came from, which decides how it is turned into audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// `url` is a `YouTube` video, streamed directly.
    YouTube,
    /// `url` is a Spotify page; `title` ("artists - title") is searched on `YouTube`.
    Spotify,
    /// `url` is a raw audio stream (e.g. internet radio), fetched as-is.
    Direct,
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
    #[error("url points at a non-public address")]
    PrivateHost,
    #[error("url does not serve an mp3 or aac stream")]
    UnsupportedStream,
    #[error("unexpected source output: {0}")]
    Malformed(&'static str),
}

#[derive(Debug)]
pub(crate) struct Sources {
    ytdlp: YtDlp,
    spotify: Spotify,
    http: Client,
    http_timeout: Duration,
    /// `YouTube` video URL → its extracted stream, shared by every guild.
    streams: Mutex<Lru<StreamInfo>>,
    /// Spotify track URL → the `YouTube` video it was matched to.
    matches: Mutex<Lru<Box<str>>>,
}

impl Sources {
    pub(crate) fn new(config: &Config) -> Result<Self, SourceError> {
        // why: must match yt-dlp's `--force-ipv4`, or YouTube rejects the stream URL with 403
        let http =
            net_guard::guarded(Client::builder().local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED)))
                .build()?;
        Ok(Self {
            ytdlp: YtDlp::new(config),
            spotify: Spotify::new(http.clone(), config),
            http,
            http_timeout: config.http_timeout,
            streams: Mutex::new(Lru::new(config.stream_cache_size)),
            matches: Mutex::new(Lru::new(config.match_cache_size)),
        })
    }

    pub(crate) async fn resolve(
        &self,
        query: &Query,
        starts: Starts,
    ) -> Result<Resolved, SourceError> {
        match query {
            Query::YouTube(url) => self.ytdlp.resolve(url.as_str()).await,
            Query::Spotify(link) => self.spotify.resolve(link).await,
            Query::Direct(url) => Ok(Resolved {
                collection: None,
                tracks: vec![direct::probe(&self.http, url, self.http_timeout).await?],
                limited: false,
            }),
            Query::Search(terms) => Ok(Resolved {
                collection: None,
                tracks: match starts {
                    Starts::Now => vec![self.search_playable(terms).await?],
                    Starts::Later => self.ytdlp.search(terms, 1).await?,
                },
                limited: false,
            }),
        }
    }

    pub(crate) async fn open(&self, track: &TrackMeta) -> Result<Opened, SourceError> {
        let matched;
        let url = match track.origin {
            Origin::Direct => return Ok(self.open_station(track)),
            Origin::YouTube => &track.url,
            Origin::Spotify => {
                matched = self.youtube_match(track).await?;
                &matched
            }
        };
        let stream = self.stream(url, track.duration_secs).await?;
        if let Some(wait) = stream.wait_before_fetch(unix_now()) {
            tracing::debug!(%url, ?wait, "waiting for YouTube to release the stream");
            tokio::time::sleep(wait).await;
        }
        let input = HttpRequest {
            client: self.http.clone(),
            request: stream.url,
            headers: stream.headers,
            content_length: stream.content_length,
        };
        Ok(Opened {
            input: input.into(),
            station: None,
        })
    }

    fn open_station(&self, track: &TrackMeta) -> Opened {
        let station = Arc::new(StationInfo::default());
        let request = StationRequest {
            http: self.http.clone(),
            url: track.url.clone(),
            station: Arc::clone(&station),
        };
        Opened {
            input: Input::Lazy(Box::new(request)),
            station: Some(station),
        }
    }

    /// Drops what is cached for `track`, e.g. after its stream failed to play.
    pub(crate) fn forget(&self, track: &TrackMeta) {
        let youtube = match track.origin {
            Origin::YouTube => Some(track.url.clone()),
            Origin::Spotify => lock(&self.matches).remove(&track.url),
            Origin::Direct => None,
        };
        if let Some(url) = youtube {
            lock(&self.streams).remove(&url);
        }
    }

    async fn stream(
        &self,
        url: &str,
        duration_secs: Option<NonZeroU32>,
    ) -> Result<StreamInfo, SourceError> {
        let now = unix_now();
        let cached = lock(&self.streams).get(url);
        if let Some(stream) = cached.filter(|stream| stream.reusable_for(now, duration_secs)) {
            tracing::debug!(%url, "stream cache hit");
            return Ok(stream);
        }
        let stream = self.ytdlp.stream(url).await?;
        self.remember_stream(url, &stream, now, duration_secs);
        Ok(stream)
    }

    // why: lets the track start from the cache instead of running yt-dlp a second time
    async fn search_playable(&self, terms: &str) -> Result<TrackMeta, SourceError> {
        let now = unix_now();
        let (track, stream) = self.ytdlp.search_playable(terms).await?;
        self.remember_stream(&track.url, &stream, now, track.duration_secs);
        Ok(track)
    }

    fn remember_stream(
        &self,
        url: &str,
        stream: &StreamInfo,
        now: u64,
        duration_secs: Option<NonZeroU32>,
    ) {
        if stream.reusable_for(now, duration_secs) {
            lock(&self.streams).insert(url.into(), stream.clone());
        }
    }

    async fn youtube_match(&self, track: &TrackMeta) -> Result<Box<str>, SourceError> {
        if let Some(url) = lock(&self.matches).get(&track.url) {
            return Ok(url);
        }
        let candidates = self
            .ytdlp
            .search(&track.title, spotify::MATCH_CANDIDATES)
            .await?;
        let url = spotify::pick_match(&candidates, track.duration_secs)
            .map(|candidate| candidate.url.clone())
            .ok_or(SourceError::NoResults)?;
        lock(&self.matches).insert(track.url.clone(), url.clone());
        Ok(url)
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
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
    use songbird::input::LiveInput;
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
            .resolve(
                &Query::parse("rick astley never gonna give you up").unwrap(),
                Starts::Now,
            )
            .await
            .unwrap()
            .tracks;
        let input = sources.open(&tracks[0]).await.unwrap().input;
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
        assert_eq!(
            sources
                .resolve(&album, Starts::Later)
                .await
                .unwrap()
                .tracks
                .len(),
            15
        );

        let track = Query::parse("spotify:track:4PTG3Z6ehGkBFwjybzWkR8").unwrap();
        let tracks = sources.resolve(&track, Starts::Later).await.unwrap().tracks;
        assert_eq!(&*tracks[0].title, "Rick Astley - Never Gonna Give You Up");
        let input = sources.open(&tracks[0]).await.unwrap().input;
        let input = input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .unwrap();

        assert!(input.is_playable());
    }

    #[tokio::test]
    #[ignore = "network: streams NRK P1 internet radio"]
    async fn radio_urls_play_as_raw_streams() {
        let config =
            Config::from_lookup(|key| (key == "DISCORD_TOKEN").then(|| "unused".to_owned()))
                .unwrap();
        let sources = Sources::new(&config).unwrap();
        let radio = Query::parse("https://lyd.nrk.no/icecast/mp3/high/s0w7hwn47m/p1").unwrap();
        let tracks = sources.resolve(&radio, Starts::Later).await.unwrap().tracks;
        assert!(tracks[0].title.starts_with("NRK P1"), "{}", tracks[0].title);
        let opened = sources.open(&tracks[0]).await.unwrap();
        let input = opened
            .input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .unwrap();
        assert!(input.is_playable());

        let station = opened.station.unwrap();
        let song = async {
            loop {
                if let Some(song) = station.get().song {
                    return song;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let song = tokio::time::timeout(Duration::from_secs(10), song).await;
        assert!(song.is_ok_and(|song| !song.is_empty()));
    }

    #[tokio::test]
    #[ignore = "network: streams Sky Radio JA, AAC with MPEG-2 ADTS headers"]
    async fn aac_radio_with_mpeg2_headers_decodes() {
        let config =
            Config::from_lookup(|key| (key == "DISCORD_TOKEN").then(|| "unused".to_owned()))
                .unwrap();
        let sources = Sources::new(&config).unwrap();
        let radio = Query::parse("https://streamz.anytek.co.uk/proxy/skyradioja/stream").unwrap();
        let track = sources
            .resolve(&radio, Starts::Later)
            .await
            .unwrap()
            .tracks
            .remove(0);
        let input = sources
            .open(&track)
            .await
            .unwrap()
            .input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .unwrap();
        let Input::Live(LiveInput::Parsed(mut parsed), _) = input else {
            unreachable!("make_playable parses live input");
        };

        let decoded = tokio::task::spawn_blocking(move || {
            (0..200).all(|_| {
                let packet = parsed.format.next_packet().unwrap();
                parsed.decoder.decode(&packet).is_ok()
            })
        });

        assert!(decoded.await.unwrap());
    }

    #[tokio::test]
    #[ignore = "network: fetches example.com and an Ogg radio stream, resolves localhost"]
    async fn unplayable_and_local_urls_are_refused() {
        let config =
            Config::from_lookup(|key| (key == "DISCORD_TOKEN").then(|| "unused".to_owned()))
                .unwrap();
        let sources = Sources::new(&config).unwrap();
        let resolve = async |url: &str| {
            sources
                .resolve(&Query::parse(url).unwrap(), Starts::Later)
                .await
        };

        for url in ["https://example.com/", "https://radio.plaza.one/opus"] {
            assert!(
                matches!(resolve(url).await, Err(SourceError::UnsupportedStream)),
                "{url}"
            );
        }
        assert!(matches!(
            resolve("http://127.0.0.1/stream.mp3").await,
            Err(SourceError::PrivateHost)
        ));
        assert!(matches!(
            resolve("http://localhost/stream.mp3").await,
            Err(SourceError::Http(_))
        ));
    }

    /// Needs network access and yt-dlp (set `YTDLP_PATH` if it is not on `PATH`).
    #[tokio::test]
    #[ignore = "network: runs yt-dlp against YouTube"]
    async fn reopening_a_track_reuses_its_cached_stream() {
        let config = Config::from_lookup(|key| {
            std::env::var(key)
                .ok()
                .or_else(|| (key == "DISCORD_TOKEN").then(|| "unused".to_owned()))
        })
        .unwrap();
        let sources = Sources::new(&config).unwrap();
        let track = sources
            .resolve(
                &Query::parse("https://www.youtube.com/watch?v=dQw4w9WgXcQ").unwrap(),
                Starts::Later,
            )
            .await
            .unwrap()
            .tracks
            .remove(0);

        sources.open(&track).await.unwrap();
        let started = std::time::Instant::now();
        sources.open(&track).await.unwrap();

        assert!(started.elapsed() < Duration::from_millis(500));
    }
}
