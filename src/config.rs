use std::{fmt, num::NonZeroUsize, path::PathBuf, time::Duration};

/// Runtime configuration, parsed once from environment variables at startup.
pub(crate) struct Config {
    pub(crate) discord_token: String,
    pub(crate) worker_threads: NonZeroUsize,
    pub(crate) ytdlp_path: PathBuf,
    pub(crate) ytdlp_concurrency: NonZeroUsize,
    pub(crate) ytdlp_timeout: Duration,
    pub(crate) idle_timeout: Duration,
    pub(crate) max_queue_len: NonZeroUsize,
    pub(crate) max_playlist_import: NonZeroUsize,
    pub(crate) http_timeout: Duration,
    pub(crate) max_page_bytes: NonZeroUsize,
    pub(crate) stream_cache_size: NonZeroUsize,
    pub(crate) match_cache_size: NonZeroUsize,
}

// why: hand-written so the token can never end up in a log line
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("discord_token", &"<redacted>")
            .field("worker_threads", &self.worker_threads)
            .field("ytdlp_path", &self.ytdlp_path)
            .field("ytdlp_concurrency", &self.ytdlp_concurrency)
            .field("ytdlp_timeout", &self.ytdlp_timeout)
            .field("idle_timeout", &self.idle_timeout)
            .field("max_queue_len", &self.max_queue_len)
            .field("max_playlist_import", &self.max_playlist_import)
            .field("http_timeout", &self.http_timeout)
            .field("max_page_bytes", &self.max_page_bytes)
            .field("stream_cache_size", &self.stream_cache_size)
            .field("match_cache_size", &self.match_cache_size)
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ConfigError {
    #[error("{0} is required")]
    Missing(&'static str),
    #[error("{0} must be a positive integer")]
    Invalid(&'static str),
}

impl Config {
    pub(crate) fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    pub(crate) fn from_lookup(
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, ConfigError> {
        let parsed = |key: &'static str, default: usize| -> Result<NonZeroUsize, ConfigError> {
            lookup(key)
                .map_or(Ok(default), |raw| {
                    raw.trim().parse().map_err(|_| ConfigError::Invalid(key))
                })
                .and_then(|value| NonZeroUsize::new(value).ok_or(ConfigError::Invalid(key)))
        };
        let seconds =
            |key, default| parsed(key, default).map(|n| Duration::from_secs(n.get() as u64));

        Ok(Self {
            discord_token: lookup("DISCORD_TOKEN")
                .filter(|token| !token.trim().is_empty())
                .ok_or(ConfigError::Missing("DISCORD_TOKEN"))?,
            worker_threads: parsed("WORKER_THREADS", 2)?,
            ytdlp_path: lookup("YTDLP_PATH").map_or_else(|| PathBuf::from("yt-dlp"), PathBuf::from),
            ytdlp_concurrency: parsed("YTDLP_CONCURRENCY", 2)?,
            ytdlp_timeout: seconds("YTDLP_TIMEOUT_SECS", 30)?,
            idle_timeout: seconds("IDLE_TIMEOUT_SECS", 300)?,
            max_queue_len: parsed("MAX_QUEUE_LEN", 500)?,
            max_playlist_import: parsed("MAX_PLAYLIST_IMPORT", 200)?,
            http_timeout: seconds("HTTP_TIMEOUT_SECS", 10)?,
            max_page_bytes: parsed("MAX_PAGE_BYTES", 1024 * 1024)?,
            stream_cache_size: parsed("STREAM_CACHE_SIZE", 64)?,
            match_cache_size: parsed("MATCH_CACHE_SIZE", 1024)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config_from(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let env: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Config::from_lookup(|key| env.get(key).cloned())
    }

    #[test]
    fn missing_token_is_rejected() {
        assert!(matches!(
            config_from(&[]),
            Err(ConfigError::Missing("DISCORD_TOKEN"))
        ));
    }

    #[test]
    fn defaults_apply_when_only_token_is_set() {
        let config = config_from(&[("DISCORD_TOKEN", "t")]).unwrap();
        assert_eq!(config.worker_threads.get(), 2);
        assert_eq!(config.ytdlp_concurrency.get(), 2);
        assert_eq!(config.max_queue_len.get(), 500);
        assert_eq!(config.max_playlist_import.get(), 200);
        assert_eq!(config.idle_timeout, Duration::from_mins(5));
    }

    #[test]
    fn zero_and_garbage_numbers_are_rejected() {
        for value in ["0", "-1", "abc"] {
            let result = config_from(&[("DISCORD_TOKEN", "t"), ("WORKER_THREADS", value)]);
            assert!(
                matches!(result, Err(ConfigError::Invalid("WORKER_THREADS"))),
                "{value}"
            );
        }
    }

    #[test]
    fn debug_output_redacts_token() {
        let config = config_from(&[("DISCORD_TOKEN", "secret-token")]).unwrap();
        assert!(!format!("{config:?}").contains("secret-token"));
    }
}
