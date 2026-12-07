use url::Url;

use super::{SourceError, spotify::SpotifyLink};

const YOUTUBE_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
];
const SPOTIFY_HOST: &str = "open.spotify.com";

/// Untrusted `/play` input, parsed once into something safe to resolve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Query {
    YouTube(Url),
    Spotify(SpotifyLink),
    /// Any other http(s) URL, played as a raw audio stream (e.g. internet radio).
    Direct(Url),
    Search(Box<str>),
}

impl Query {
    pub(crate) fn parse(input: &str) -> Result<Self, SourceError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(SourceError::EmptyQuery);
        }
        let Ok(url) = Url::parse(input) else {
            return Ok(Self::Search(input.into()));
        };
        let host = url.host_str().unwrap_or_default();
        match url.scheme() {
            "http" | "https" if YOUTUBE_HOSTS.contains(&host) => Ok(Self::YouTube(url)),
            "http" | "https" if host == SPOTIFY_HOST => spotify(&url),
            "spotify" => spotify(&url),
            "http" | "https" => Ok(Self::Direct(url)),
            _ => Ok(Self::Search(input.into())),
        }
    }
}

fn spotify(url: &Url) -> Result<Query, SourceError> {
    SpotifyLink::from_url(url)
        .map(Query::Spotify)
        .ok_or(SourceError::UnsupportedUrl)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_input_is_rejected() {
        assert!(matches!(Query::parse("   "), Err(SourceError::EmptyQuery)));
    }

    #[test]
    fn youtube_urls_are_accepted() {
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://music.youtube.com/playlist?list=PL123",
        ] {
            assert!(matches!(Query::parse(url), Ok(Query::YouTube(_))), "{url}");
        }
    }

    #[test]
    fn spotify_links_and_uris_are_accepted() {
        for url in [
            "https://open.spotify.com/album/6DEjYFkNZh67HP7R9PSZvv",
            "spotify:track:4PTG3Z6ehGkBFwjybzWkR8",
        ] {
            assert!(matches!(Query::parse(url), Ok(Query::Spotify(_))), "{url}");
        }
        let podcast = "https://open.spotify.com/episode/512ojhOuo1ktJprKbVcKyQ";
        assert!(matches!(
            Query::parse(podcast),
            Err(SourceError::UnsupportedUrl)
        ));
    }

    #[test]
    fn other_http_urls_play_directly() {
        for url in [
            "https://lyd.nrk.no/icecast/mp3/high/s0w7hwn47m/p1",
            "http://youtube.com.evil.io/watch",
        ] {
            assert!(matches!(Query::parse(url), Ok(Query::Direct(_))), "{url}");
        }
    }

    #[test]
    fn non_http_schemes_are_searched() {
        assert!(matches!(
            Query::parse("file:///etc/passwd"),
            Ok(Query::Search(_))
        ));
    }
}
