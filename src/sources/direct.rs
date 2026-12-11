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

use super::{Origin, SourceError, TrackMeta, icy, net_guard};
use crate::sync::lock;

// why: what songbird's own HttpRequest buffers between the network and the decoder
const ADAPTER_BUFFER: usize = 64 * 1024;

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
    let is_audio = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(is_audio);
    if !is_audio {
        return Err(SourceError::NotAudio);
    }
    Ok(TrackMeta {
        url: url.as_str().into(),
        title: header_text(headers, icy::NAME).unwrap_or_else(|| url.as_str().into()),
        duration_secs: None,
        origin: Origin::Direct,
    })
}

fn is_audio(content_type: &str) -> bool {
    let essence = content_type
        .split_once(';')
        .map_or(content_type, |(essence, _)| essence)
        .trim();
    essence
        .get(.."audio/".len())
        .is_some_and(|kind| kind.eq_ignore_ascii_case("audio/"))
        || essence.eq_ignore_ascii_case("application/ogg")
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
        let stream = StationStream {
            audio: StreamReader::new(response.bytes_stream().map_err(io::Error::other)),
            demuxer,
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
            station,
        } = self.get_mut();
        let Some(demuxer) = demuxer else {
            return Pin::new(audio).poll_read(cx, buf);
        };
        loop {
            let start = buf.filled().len();
            ready!(Pin::new(&mut *audio).poll_read(cx, buf))?;
            if buf.filled().len() == start {
                return Poll::Ready(Ok(()));
            }
            let read = &mut buf.filled_mut()[start..];
            let kept = demuxer.strip(read, |song| lock(&station.0).song = song);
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
    fn audio_content_types_are_accepted() {
        for kind in [
            "audio/mpeg",
            "audio/aacp",
            "Audio/MPEG; charset=binary",
            "application/ogg",
        ] {
            assert!(is_audio(kind), "{kind}");
        }
    }

    #[test]
    fn other_content_types_are_rejected() {
        for kind in [
            "text/html; charset=utf-8",
            "application/zip",
            "image/png",
            "video/mp4",
            "",
        ] {
            assert!(!is_audio(kind), "{kind}");
        }
    }
}
