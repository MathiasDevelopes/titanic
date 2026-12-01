//! Spotify links → track metadata, read from Spotify's public embed pages (no API key needed).
//! Spotify audio itself is never played; each track is matched on `YouTube` right before it plays.

use std::{num::NonZeroU32, time::Duration};

use reqwest::Client;
use serde::Deserialize;
use url::Url;

use super::{Origin, Resolved, SourceError, TrackMeta};
use crate::config::Config;

const EMBED_BASE: &str = "https://open.spotify.com/embed";
const TRACK_BASE: &str = "https://open.spotify.com/track";
const NEXT_DATA_OPEN: &str = r#"<script id="__NEXT_DATA__" type="application/json">"#;
const NEXT_DATA_CLOSE: &str = "</script>";
const ID_LEN: usize = 22;
// why: Spotify's embed page lists at most this many tracks of an album or playlist
const EMBED_TRACK_LIMIT: usize = 100;
/// `YouTube` results fetched per Spotify track to pick the best duration match from.
pub(super) const MATCH_CANDIDATES: usize = 5;
// why: "Topic"/official audio uploads land within a second or two; music videos with intros don't
const MATCH_TOLERANCE_SECS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpotifyKind {
    Track,
    Album,
    Playlist,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpotifyLink {
    kind: SpotifyKind,
    id: Box<str>,
}

impl SpotifyLink {
    /// Accepts `open.spotify.com/[intl-xx/]{track|album|playlist}/{id}` and `spotify:{kind}:{id}`.
    pub(super) fn from_url(url: &Url) -> Option<Self> {
        let mut parts: Vec<&str> = if url.scheme() == "spotify" {
            url.path().split(':').collect()
        } else {
            url.path_segments()?.filter(|s| !s.is_empty()).collect()
        };
        if parts.first().is_some_and(|s| s.starts_with("intl-")) {
            parts.remove(0);
        }
        let [kind, id] = parts.as_slice() else {
            return None;
        };
        let kind = match *kind {
            "track" => SpotifyKind::Track,
            "album" => SpotifyKind::Album,
            "playlist" => SpotifyKind::Playlist,
            _ => return None,
        };
        is_spotify_id(id).then(|| Self {
            kind,
            id: (*id).into(),
        })
    }

    fn embed_url(&self) -> String {
        let kind = match self.kind {
            SpotifyKind::Track => "track",
            SpotifyKind::Album => "album",
            SpotifyKind::Playlist => "playlist",
        };
        format!("{EMBED_BASE}/{kind}/{}", self.id)
    }
}

#[derive(Debug)]
pub(super) struct Spotify {
    http: Client,
    timeout: Duration,
    max_page_bytes: usize,
    max_tracks: usize,
}

impl Spotify {
    pub(super) fn new(http: Client, config: &Config) -> Self {
        Self {
            http,
            timeout: config.http_timeout,
            max_page_bytes: config.max_page_bytes.get(),
            max_tracks: config.max_playlist_import.get(),
        }
    }

    pub(super) async fn resolve(&self, link: &SpotifyLink) -> Result<Resolved, SourceError> {
        let page = self.fetch_page(&link.embed_url()).await?;
        let json = next_data(&page).ok_or(SourceError::Malformed("spotify page without data"))?;
        parse_tracks(json, self.max_tracks)
    }

    // why: streamed with a hard cap so an unexpectedly large page can't balloon memory
    async fn fetch_page(&self, url: &str) -> Result<String, SourceError> {
        let mut response = self
            .http
            .get(url)
            .timeout(self.timeout)
            .send()
            .await?
            .error_for_status()?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if body.len() + chunk.len() > self.max_page_bytes {
                return Err(SourceError::Malformed("spotify page too large"));
            }
            body.extend_from_slice(&chunk);
        }
        String::from_utf8(body).map_err(|_| SourceError::Malformed("non-utf8 spotify page"))
    }
}

/// The candidate closest to Spotify's duration (ties go to the higher-ranked result), if any
/// is within tolerance; otherwise the top search result.
pub(super) fn pick_match(
    candidates: &[TrackMeta],
    expected: Option<NonZeroU32>,
) -> Option<&TrackMeta> {
    let distance = |candidate: &TrackMeta| {
        Some(expected?.get().abs_diff(candidate.duration_secs?.get()))
            .filter(|diff| *diff <= MATCH_TOLERANCE_SECS)
    };
    candidates
        .iter()
        .filter_map(|candidate| Some((distance(candidate)?, candidate)))
        .min_by_key(|(diff, _)| *diff)
        .map(|(_, candidate)| candidate)
        .or_else(|| candidates.first())
}

fn is_spotify_id(id: &str) -> bool {
    id.len() == ID_LEN && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn next_data(html: &str) -> Option<&str> {
    let start = html.find(NEXT_DATA_OPEN)? + NEXT_DATA_OPEN.len();
    let len = html[start..].find(NEXT_DATA_CLOSE)?;
    Some(&html[start..start + len])
}

#[derive(Deserialize)]
struct NextData {
    props: Props,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Props {
    page_props: PageProps,
}

#[derive(Deserialize)]
struct PageProps {
    state: Option<State>,
}

#[derive(Deserialize)]
struct State {
    data: StateData,
}

#[derive(Deserialize)]
struct StateData {
    entity: Entity,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entity {
    uri: String,
    title: String,
    #[serde(default)]
    artists: Vec<Artist>,
    #[serde(default)]
    duration: u64,
    #[serde(default)]
    track_list: Vec<ListItem>,
}

#[derive(Deserialize)]
struct Artist {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListItem {
    uri: String,
    title: String,
    subtitle: String,
    duration: u64,
    entity_type: String,
}

fn parse_tracks(json: &str, max_tracks: usize) -> Result<Resolved, SourceError> {
    let data: NextData =
        serde_json::from_str(json).map_err(|_| SourceError::Malformed("spotify data"))?;
    // why: unknown or private links still return 200, just without an entity
    let entity = data
        .props
        .page_props
        .state
        .ok_or(SourceError::NoResults)?
        .data
        .entity;

    let listed = entity.track_list.len();
    let collection = (listed > 0).then(|| entity.title.as_str().into());
    let tracks: Vec<TrackMeta> = if entity.track_list.is_empty() {
        let artists: Vec<&str> = entity.artists.iter().map(|a| a.name.as_str()).collect();
        track(
            &entity.uri,
            &artists.join(", "),
            &entity.title,
            entity.duration,
        )
        .into_iter()
        .collect()
    } else {
        entity
            .track_list
            .iter()
            .filter(|item| item.entity_type == "track")
            .filter_map(|item| {
                track(
                    &item.uri,
                    &item.subtitle.replace('\u{a0}', " "),
                    &item.title,
                    item.duration,
                )
            })
            .take(max_tracks)
            .collect()
    };
    if tracks.is_empty() {
        return Err(SourceError::NoResults);
    }
    let limited = tracks.len() >= max_tracks || listed >= EMBED_TRACK_LIMIT;
    Ok(Resolved {
        collection,
        tracks,
        limited,
    })
}

fn track(uri: &str, artists: &str, title: &str, duration_ms: u64) -> Option<TrackMeta> {
    let id = uri
        .strip_prefix("spotify:track:")
        .filter(|id| is_spotify_id(id))?;
    let title = if artists.is_empty() {
        title.to_owned()
    } else {
        format!("{artists} - {title}")
    };
    Some(TrackMeta {
        url: format!("{TRACK_BASE}/{id}").into(),
        title: title.into(),
        duration_secs: u32::try_from((duration_ms + 500) / 1000)
            .ok()
            .and_then(NonZeroU32::new),
        origin: Origin::Spotify,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "4PTG3Z6ehGkBFwjybzWkR8";

    fn link(url: &str) -> Option<SpotifyLink> {
        SpotifyLink::from_url(&Url::parse(url).unwrap())
    }

    fn page(entity: &str) -> String {
        format!(
            r#"<html>{NEXT_DATA_OPEN}{{"props":{{"pageProps":{{"state":{{"data":{{"entity":{entity}}}}}}}}}}}{NEXT_DATA_CLOSE}</html>"#
        )
    }

    fn candidate(n: u32, secs: u32) -> TrackMeta {
        TrackMeta {
            url: format!("u{n}").into(),
            title: "t".into(),
            duration_secs: NonZeroU32::new(secs),
            origin: Origin::YouTube,
        }
    }

    #[test]
    fn links_in_every_supported_form_parse() {
        let expected = Some(SpotifyLink {
            kind: SpotifyKind::Track,
            id: ID.into(),
        });
        assert_eq!(
            link(&format!("https://open.spotify.com/track/{ID}?si=abc")),
            expected
        );
        assert_eq!(
            link(&format!("https://open.spotify.com/intl-de/track/{ID}")),
            expected
        );
        assert_eq!(link(&format!("spotify:track:{ID}")), expected);
        assert_eq!(
            link(&format!("https://open.spotify.com/playlist/{ID}"))
                .unwrap()
                .kind,
            SpotifyKind::Playlist
        );
    }

    #[test]
    fn podcasts_artists_and_bad_ids_are_rejected() {
        assert_eq!(
            link(&format!("https://open.spotify.com/episode/{ID}")),
            None
        );
        assert_eq!(link(&format!("https://open.spotify.com/artist/{ID}")), None);
        assert_eq!(link("https://open.spotify.com/track/short"), None);
        assert_eq!(
            link(&format!("https://open.spotify.com/track/{ID}/extra")),
            None
        );
    }

    #[test]
    fn single_track_page_joins_artists_and_rounds_duration() {
        let entity = format!(
            r#"{{"uri":"spotify:track:{ID}","title":"Song","artists":[{{"name":"A"}},{{"name":"B"}}],"duration":213573}}"#
        );
        let resolved = parse_tracks(next_data(&page(&entity)).unwrap(), 10).unwrap();
        assert_eq!(resolved.collection, None);
        let tracks = resolved.tracks;
        assert_eq!(&*tracks[0].title, "A, B - Song");
        assert_eq!(&*tracks[0].url, format!("{TRACK_BASE}/{ID}"));
        assert_eq!(tracks[0].duration_secs.map(NonZeroU32::get), Some(214));
    }

    #[test]
    fn track_lists_skip_non_tracks_and_respect_the_limit() {
        let item = |kind: &str| {
            format!(
                r#"{{"uri":"spotify:{kind}:{ID}","title":"T","subtitle":"X, Y","duration":1000,"entityType":"{kind}"}}"#
            )
        };
        let entity = format!(
            r#"{{"uri":"spotify:album:{ID}","title":"Album","trackList":[{},{},{}]}}"#,
            item("episode"),
            item("track"),
            item("track")
        );
        let resolved = parse_tracks(next_data(&page(&entity)).unwrap(), 1).unwrap();
        assert_eq!(resolved.collection.as_deref(), Some("Album"));
        assert!(resolved.limited);
        assert_eq!(resolved.tracks.len(), 1);
        assert_eq!(&*resolved.tracks[0].title, "X, Y - T");
    }

    #[test]
    fn missing_entity_means_no_results() {
        let json = r#"{"props":{"pageProps":{"status":404}}}"#;
        assert!(matches!(
            parse_tracks(json, 10),
            Err(SourceError::NoResults)
        ));
    }

    #[test]
    fn match_prefers_closest_duration_within_tolerance() {
        let candidates = [candidate(1, 240), candidate(2, 216), candidate(3, 214)];
        assert_eq!(
            &*pick_match(&candidates, NonZeroU32::new(214)).unwrap().url,
            "u3"
        );
    }

    #[test]
    fn equally_close_matches_keep_search_ranking() {
        let candidates = [candidate(1, 215), candidate(2, 213)];
        assert_eq!(
            &*pick_match(&candidates, NonZeroU32::new(214)).unwrap().url,
            "u1"
        );
    }

    #[test]
    fn match_falls_back_to_top_result() {
        let candidates = [candidate(1, 300), candidate(2, 400)];
        assert_eq!(
            &*pick_match(&candidates, NonZeroU32::new(200)).unwrap().url,
            "u1"
        );
        assert_eq!(&*pick_match(&candidates, None).unwrap().url, "u1");
        assert!(pick_match(&[], None).is_none());
    }
}
