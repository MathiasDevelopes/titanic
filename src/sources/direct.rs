//! Raw audio stream URLs, such as internet radio, played without yt-dlp.

use std::{
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, ready},
    time::Duration,
};

use async_trait::async_trait;
use futures_util::TryStreamExt;
use reqwest::{
    Client, Response,
    header::{CONTENT_TYPE, HeaderMap},
};
use songbird::input::{
    AsyncAdapterStream, AsyncMediaSource, AudioStream, AudioStreamError, Compose,
    core::io::MediaSource,
};
use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};
use tokio_util::io::StreamReader;
use url::Url;

use super::{Origin, SourceError, TrackMeta, adts, icy, net_guard};
use crate::sync::lock;

// why: what songbird's own HttpRequest buffers between the network and the decoder
const ADAPTER_BUFFER: usize = 64 * 1024;
// why: only what this build decodes (MP3, AAC: ~96% of internet radio). Anything else, such as
// Ogg, FLAC, or .m3u/.pls playlists, never starts: songbird keeps probing the endless stream
const PLAYABLE_TYPES: &[&str] = &[
    "audio/mpeg",
    "audio/mp3",
    AAC_TYPES[0],
    AAC_TYPES[1],
    AAC_TYPES[2],
];
const AAC_TYPES: [&str; 3] = ["audio/aac", "audio/aacp", "audio/x-aac"];

/// Checks that `url` serves audio and names the track, reading only the response headers.
pub(super) async fn probe(
    http: &Client,
    url: &Url,
    timeout: Duration,
) -> Result<TrackMeta, SourceError> {
    if !net_guard::host_allowed(url) {
        return Err(SourceError::PrivateHost);
    }
    let response = http
        .get(url.as_str())
        .timeout(timeout)
        .send()
        .await?
        .error_for_status()?;
    let headers = response.headers();
    let playable = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(is_playable);
    if !playable {
        return Err(SourceError::UnsupportedStream);
    }
    Ok(TrackMeta {
        url: url.as_str().into(),
        title: header_text(headers, icy::NAME).unwrap_or_else(|| url.as_str().into()),
        duration_secs: None,
        origin: Origin::Direct,
    })
}

fn is_playable(content_type: &str) -> bool {
    is_any_of(content_type, PLAYABLE_TYPES)
}

fn is_aac(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|content_type| is_any_of(content_type, &AAC_TYPES))
}

fn is_any_of(content_type: &str, kinds: &[&str]) -> bool {
    let essence = content_type
        .split_once(';')
        .map_or(content_type, |(essence, _)| essence)
        .trim();
    kinds.iter().any(|kind| essence.eq_ignore_ascii_case(kind))
}

fn header_text(headers: &HeaderMap, name: &str) -> Option<Box<str>> {
    icy::clean_text(headers.get(name)?.as_bytes())
}

/// What a radio station says about itself while it plays, updated live.
#[derive(Debug, Default)]
pub(crate) struct StationInfo(Mutex<Station>);

#[derive(Debug, Default, Clone)]
pub(crate) struct Station {
    pub(crate) description: Option<Box<str>>,
    pub(crate) song: Option<Box<str>>,
}

impl StationInfo {
    pub(crate) fn get(&self) -> Station {
        lock(&self.0).clone()
    }
}

/// A radio stream, connected when songbird starts it, asking the station for song titles.
#[derive(Debug)]
pub(super) struct StationRequest {
    pub(super) http: Client,
    pub(super) url: Box<str>,
    pub(super) station: Arc<StationInfo>,
}

#[async_trait]
impl Compose for StationRequest {
    fn create(&mut self) -> Result<AudioStream<Box<dyn MediaSource>>, AudioStreamError> {
        Err(AudioStreamError::Unsupported)
    }

    async fn create_async(
        &mut self,
    ) -> Result<AudioStream<Box<dyn MediaSource>>, AudioStreamError> {
        let response = self
            .http
            .get(&*self.url)
            .header(icy::REQUEST_METADATA, "1")
            .send()
            .await
            .and_then(Response::error_for_status)
            .map_err(|error| AudioStreamError::Fail(Box::new(error)))?;
        let headers = response.headers();
        lock(&self.station.0).description = header_text(headers, icy::DESCRIPTION);
        // why: a server that ignores the request sends plain audio and no interval
        let demuxer = headers
            .get(icy::METADATA_INTERVAL)
            .and_then(|value| value.to_str().ok()?.trim().parse().ok())
            .map(icy::Demuxer::new);
        let framer = is_aac(headers).then(adts::Framer::default);
        let stream = StationStream {
            audio: StreamReader::new(response.bytes_stream().map_err(io::Error::other)),
            demuxer,
            framer,
            station: Arc::clone(&self.station),
        };
        Ok(AudioStream {
            input: Box::new(AsyncAdapterStream::new(Box::new(stream), ADAPTER_BUFFER)),
        })
    }

    fn should_create_async(&self) -> bool {
        true
    }
}

/// The station's bytes with metadata blocks taken out, reporting each new song title.
struct StationStream<R> {
    audio: R,
    demuxer: Option<icy::Demuxer>,
    framer: Option<adts::Framer>,
    station: Arc<StationInfo>,
}

impl<R: AsyncRead + Unpin> AsyncRead for StationStream<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let Self {
            audio,
            demuxer,
            framer,
            station,
        } = self.get_mut();
        loop {
            let start = buf.filled().len();
            if let Some(framer) = framer {
                let pulled = framer.pull(buf.initialize_unfilled());
                if pulled > 0 {
                    buf.advance(pulled);
                    return Poll::Ready(Ok(()));
                }
            }
            ready!(Pin::new(&mut *audio).poll_read(cx, buf))?;
            if buf.filled().len() == start {
                return Poll::Ready(Ok(()));
            }
            let read = &mut buf.filled_mut()[start..];
            let kept = match demuxer {
                Some(demuxer) => demuxer.strip(read, |song| lock(&station.0).song = song),
                None => read.len(),
            };
            if let Some(framer) = framer {
                framer.push(&read[..kept]);
                buf.set_filled(start);
                continue;
            }
            buf.set_filled(start + kept);
            // why: a read that held only metadata must not look like the end of the stream
            if kept > 0 {
                return Poll::Ready(Ok(()));
            }
        }
    }
}

impl<R> AsyncSeek for StationStream<R> {
    fn start_seek(self: Pin<&mut Self>, _position: io::SeekFrom) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn poll_complete(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<u64>> {
        Poll::Ready(Err(io::ErrorKind::Unsupported.into()))
    }
}

#[async_trait]
impl<R: AsyncRead + Send + Sync + Unpin> AsyncMediaSource for StationStream<R> {
    fn is_seekable(&self) -> bool {
        false
    }

    async fn byte_len(&self) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp3_and_aac_streams_are_playable() {
        for kind in [
            "audio/mpeg",
            "Audio/MPEG; charset=binary",
            "audio/aac",
            "audio/aacp",
        ] {
            assert!(is_playable(kind), "{kind}");
        }
    }

    #[test]
    fn ogg_playlists_and_non_audio_are_not_playable() {
        for kind in [
            "application/ogg",
            "audio/ogg",
            "audio/flac",
            "audio/x-mpegurl",
            "audio/x-scpls",
            "text/html; charset=utf-8",
            "",
        ] {
            assert!(!is_playable(kind), "{kind}");
        }
    }
}
