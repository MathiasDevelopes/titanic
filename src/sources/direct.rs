//! Raw audio stream URLs, such as internet radio, played without yt-dlp.

use std::time::Duration;

use reqwest::{
    Client,
    header::{CONTENT_TYPE, HeaderMap},
};
use url::Url;

use super::{Origin, SourceError, TrackMeta, net_guard};

const STATION_NAME: &str = "icy-name";
// why: YouTube's title limit; keeps a name picked by any server from bloating queue embeds
const MAX_NAME_CHARS: usize = 100;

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
        title: station_name(headers).unwrap_or_else(|| url.as_str().into()),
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

fn station_name(headers: &HeaderMap) -> Option<Box<str>> {
    let name = String::from_utf8_lossy(headers.get(STATION_NAME)?.as_bytes());
    let name = name.trim();
    (!name.is_empty()).then(|| name.chars().take(MAX_NAME_CHARS).collect())
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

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

    #[test]
    fn station_name_is_trimmed_and_capped() {
        let mut headers = HeaderMap::new();
        assert_eq!(station_name(&headers), None);

        headers.insert(
            STATION_NAME,
            HeaderValue::from_static("  NRK P1 Stor-Oslo "),
        );
        assert_eq!(station_name(&headers).as_deref(), Some("NRK P1 Stor-Oslo"));

        headers.insert(STATION_NAME, HeaderValue::from_static("   "));
        assert_eq!(station_name(&headers), None);

        let long = "x".repeat(MAX_NAME_CHARS * 2);
        headers.insert(STATION_NAME, HeaderValue::from_str(&long).unwrap());
        assert_eq!(
            station_name(&headers).map(|name| name.chars().count()),
            Some(MAX_NAME_CHARS)
        );
    }

    #[test]
    fn utf8_station_names_are_decoded() {
        let mut headers = HeaderMap::new();
        let name = "NRK P1 Østlandssendingen";
        headers.insert(
            STATION_NAME,
            HeaderValue::from_bytes(name.as_bytes()).unwrap(),
        );
        assert_eq!(station_name(&headers).as_deref(), Some(name));
    }
}
