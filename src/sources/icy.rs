//! The Shoutcast/Icecast "ICY" protocol: station headers and in-band song titles.
//!
//! When asked with `Icy-MetaData: 1`, a server inserts a metadata block after every
//! `icy-metaint` bytes of audio: one length byte (times 16), then text such as
//! `StreamTitle='Artist - Title';`, padded with NULs.

use std::{borrow::Cow, num::NonZeroUsize};

pub(super) const REQUEST_METADATA: &str = "icy-metadata";
pub(super) const METADATA_INTERVAL: &str = "icy-metaint";
pub(super) const NAME: &str = "icy-name";
pub(super) const DESCRIPTION: &str = "icy-description";

const BLOCK_UNIT: usize = 16;
const TITLE_KEY: &[u8] = b"StreamTitle='";
const TITLE_END: &[u8] = b"';";
// why: YouTube's title limit; keeps text picked by any server from bloating embeds
const MAX_TEXT_CHARS: usize = 100;

/// Removes metadata blocks from an ICY stream, leaving only audio.
#[derive(Debug)]
pub(super) struct Demuxer {
    interval: NonZeroUsize,
    state: State,
    // why: reused for every block; at most 255 * 16 = 4080 bytes
    block: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Audio { left: usize },
    Length,
    Metadata { left: usize },
}

impl Demuxer {
    pub(super) fn new(interval: NonZeroUsize) -> Self {
        Self {
            interval,
            state: State::Audio {
                left: interval.get(),
            },
            block: Vec::new(),
        }
    }

    /// Moves the audio in `bytes` to its front and returns its length. Calls `on_title` with
    /// each `StreamTitle` that ends in `bytes`; `None` means the station cleared it.
    pub(super) fn strip(
        &mut self,
        bytes: &mut [u8],
        mut on_title: impl FnMut(Option<Box<str>>),
    ) -> usize {
        let (mut read, mut audio) = (0, 0);
        while read < bytes.len() {
            let available = bytes.len() - read;
            self.state = match self.state {
                State::Audio { left } => {
                    let taken = left.min(available);
                    bytes.copy_within(read..read + taken, audio);
                    read += taken;
                    audio += taken;
                    match left - taken {
                        0 => State::Length,
                        left => State::Audio { left },
                    }
                }
                State::Length => {
                    let length = usize::from(bytes[read]) * BLOCK_UNIT;
                    read += 1;
                    self.block.clear();
                    if length == 0 {
                        self.next_audio()
                    } else {
                        State::Metadata { left: length }
                    }
                }
                State::Metadata { left } => {
                    let taken = left.min(available);
                    self.block.extend_from_slice(&bytes[read..read + taken]);
                    read += taken;
                    if taken == left {
                        if let Some(title) = stream_title(&self.block) {
                            on_title(clean_text(title));
                        }
                        self.next_audio()
                    } else {
                        State::Metadata { left: left - taken }
                    }
                }
            };
        }
        audio
    }

    fn next_audio(&self) -> State {
        State::Audio {
            left: self.interval.get(),
        }
    }
}

fn stream_title(block: &[u8]) -> Option<&[u8]> {
    let start = find(block, TITLE_KEY)? + TITLE_KEY.len();
    let rest = &block[start..];
    // why: titles like "Guns N' Roses" hold quotes, so the end is the `';` that closes the value
    let end = find(rest, TITLE_END).or_else(|| rest.iter().rposition(|&byte| byte == b'\''))?;
    Some(&rest[..end])
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Station-supplied text, trimmed and capped; `None` when blank.
pub(super) fn clean_text(raw: &[u8]) -> Option<Box<str>> {
    let text = decode(raw);
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(MAX_TEXT_CHARS).collect())
}

// why: ICY has no charset; most stations send UTF-8, older ones Latin-1
fn decode(raw: &[u8]) -> Cow<'_, str> {
    std::str::from_utf8(raw).map_or_else(
        |_| raw.iter().copied().map(char::from).collect(),
        Cow::Borrowed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: usize = 4;

    fn block(text: &str) -> Vec<u8> {
        let units = text.len().div_ceil(BLOCK_UNIT);
        let mut block = vec![u8::try_from(units).unwrap()];
        block.extend_from_slice(text.as_bytes());
        block.resize(1 + units * BLOCK_UNIT, 0);
        block
    }

    fn stream(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    /// Feeds `bytes` in chunks of `chunk` and collects the audio and titles.
    fn demux(bytes: &[u8], chunk: usize) -> (Vec<u8>, Vec<Option<Box<str>>>) {
        let mut demuxer = Demuxer::new(NonZeroUsize::new(INTERVAL).unwrap());
        let (mut audio, mut titles) = (Vec::new(), Vec::new());
        for piece in bytes.chunks(chunk) {
            let mut piece = piece.to_vec();
            let len = demuxer.strip(&mut piece, |title| titles.push(title));
            audio.extend_from_slice(&piece[..len]);
        }
        (audio, titles)
    }

    #[test]
    fn metadata_is_removed_and_titles_reported_at_any_chunk_size() {
        let bytes = stream(&[
            b"abcd",
            &block("StreamTitle='Artist - Song';StreamUrl='';"),
            b"efgh",
            &[0],
            b"ijkl",
            &block("StreamTitle='';"),
            b"mn",
        ]);
        for chunk in 1..=bytes.len() {
            let (audio, titles) = demux(&bytes, chunk);
            assert_eq!(audio, b"abcdefghijklmn", "chunk {chunk}");
            assert_eq!(
                titles,
                [Some("Artist - Song".into()), None],
                "chunk {chunk}"
            );
        }
    }

    #[test]
    fn quotes_inside_a_title_are_kept() {
        let bytes = stream(&[b"abcd", &block("StreamTitle='Guns N' Roses - Patience';")]);
        assert_eq!(
            demux(&bytes, 64).1,
            [Some("Guns N' Roses - Patience".into())]
        );
    }

    #[test]
    fn blocks_without_a_title_change_nothing() {
        let bytes = stream(&[b"abcd", &block("StreamUrl='https://example.com';")]);
        assert_eq!(demux(&bytes, 64), (b"abcd".to_vec(), vec![]));
    }

    #[test]
    fn utf8_and_latin1_text_are_decoded() {
        assert_eq!(
            clean_text("Østlandet".as_bytes()).as_deref(),
            Some("Østlandet")
        );
        assert_eq!(clean_text(b"\xd8stlandet").as_deref(), Some("Østlandet"));
    }

    #[test]
    fn text_is_trimmed_capped_and_blank_is_none() {
        assert_eq!(clean_text(b"  NRK P1 ").as_deref(), Some("NRK P1"));
        assert_eq!(clean_text(b" \t "), None);
        let long = "x".repeat(MAX_TEXT_CHARS * 2);
        assert_eq!(
            clean_text(long.as_bytes()).map(|text| text.chars().count()),
            Some(MAX_TEXT_CHARS)
        );
    }
}
