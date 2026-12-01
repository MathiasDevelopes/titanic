use std::borrow::Cow;

use url::Url;

use super::SourceError;

const YOUTUBE_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
];

/// Untrusted `/play` input, parsed once into something safe to hand to yt-dlp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Query {
    Url(Url),
    Search(Box<str>),
}

impl Query {
    pub(crate) fn parse(input: &str) -> Result<Self, SourceError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(SourceError::EmptyQuery);
        }
        match Url::parse(input) {
            Ok(url) if matches!(url.scheme(), "http" | "https") => {
                if url
                    .host_str()
                    .is_some_and(|host| YOUTUBE_HOSTS.contains(&host))
                {
                    Ok(Self::Url(url))
                } else {
                    Err(SourceError::UnsupportedUrl)
                }
            }
            _ => Ok(Self::Search(input.into())),
        }
    }

    // why: the `ytsearch1:` prefix also guarantees a search can never start with `-`
    pub(crate) fn ytdlp_target(&self) -> Cow<'_, str> {
        match self {
            Self::Url(url) => Cow::Borrowed(url.as_str()),
            Self::Search(text) => Cow::Owned(format!("ytsearch1:{text}")),
        }
    }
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
            assert!(matches!(Query::parse(url), Ok(Query::Url(_))), "{url}");
        }
    }

    #[test]
    fn other_hosts_and_schemes_are_rejected() {
        for url in [
            "https://example.com/a.mp3",
            "http://youtube.com.evil.io/watch",
        ] {
            assert!(
                matches!(Query::parse(url), Err(SourceError::UnsupportedUrl)),
                "{url}"
            );
        }
        assert!(matches!(
            Query::parse("file:///etc/passwd"),
            Ok(Query::Search(_))
        ));
    }

    #[test]
    fn leading_dash_search_cannot_become_a_flag() {
        let query = Query::parse("--exec rm").unwrap();
        assert_eq!(query.ytdlp_target(), "ytsearch1:--exec rm");
    }
}
