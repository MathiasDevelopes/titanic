//! Reframes an ADTS AAC radio stream into the one shape symphonia 0.5 reads.
//!
//! symphonia 0.5 only finds frames whose header starts `FF F1` (MPEG-4, no CRC, one raw block).
//! Many stations send `FF F9` (MPEG-2) or CRC-protected frames. symphonia then skips every real
//! frame and locks onto `FF F1` inside the audio data, failing with "only 1 aac frame per adts
//! packet". Joining a stream mid-frame causes the same false lock.

const SYNC_MASK: u8 = 0xF6;
const SYNC_BITS: u8 = 0xF0;
const MPEG2_ID: u8 = 0x08;
const PROTECTION_ABSENT: u8 = 0x01;
const HEADER_LEN: usize = 7;
const CRC_LEN: usize = 2;
// why: sample rate indexes 13 to 15 are reserved or forbidden
const SAMPLE_RATE_INDEXES: u8 = 13;
// why: the 13-bit length field caps one frame at 8191 bytes; never buffer more than two
const MAX_PENDING: usize = 2 * 8191;

/// Turns raw ADTS bytes into whole frames with plain MPEG-4 headers, dropping what can't play.
#[derive(Debug, Default)]
pub(super) struct Framer {
    input: Vec<u8>,
    output: Vec<u8>,
    sent: usize,
    synced: bool,
}

#[derive(Debug, Clone, Copy)]
enum Header {
    NeedMore,
    Invalid,
    Frame { len: usize, crc: bool, blocks: u8 },
}

impl Framer {
    pub(super) fn push(&mut self, bytes: &[u8]) {
        self.input.extend_from_slice(bytes);
        let used = self.reframe();
        self.input.drain(..used);
        if self.input.len() > MAX_PENDING {
            let excess = self.input.len() - MAX_PENDING;
            self.input.drain(..excess);
            self.synced = false;
        }
    }

    /// Moves reframed bytes into `out`, returning how many.
    pub(super) fn pull(&mut self, out: &mut [u8]) -> usize {
        let ready = &self.output[self.sent..];
        let taken = ready.len().min(out.len());
        out[..taken].copy_from_slice(&ready[..taken]);
        self.sent += taken;
        if self.sent == self.output.len() {
            self.output.clear();
            self.sent = 0;
        }
        taken
    }

    fn reframe(&mut self) -> usize {
        let mut pos = 0;
        loop {
            let rest = &self.input[pos..];
            if !self.synced {
                match find_sync(rest) {
                    Sync::Found(start) => {
                        pos += start;
                        self.synced = true;
                    }
                    Sync::Wait(start) => return pos + start,
                }
                continue;
            }
            match header(rest) {
                Header::NeedMore => return pos,
                Header::Invalid => self.synced = false,
                Header::Frame { len, .. } if rest.len() < len => return pos,
                Header::Frame { len, crc, blocks } => {
                    // why: symphonia 0.5 can't split several raw blocks; dropping is a short gap
                    if blocks == 1 {
                        write_frame(&rest[..len], crc, &mut self.output);
                    }
                    pos += len;
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sync {
    Found(usize),
    /// Everything before this can't start a frame; more bytes decide the rest.
    Wait(usize),
}

// why: a candidate counts only when another header follows it, so a sync word inside audio
// data (or a partial frame from joining mid-stream) is skipped
fn find_sync(bytes: &[u8]) -> Sync {
    for start in 0..bytes.len() {
        let Header::Frame { len, .. } = (match header(&bytes[start..]) {
            Header::NeedMore => return Sync::Wait(start),
            other => other,
        }) else {
            continue;
        };
        match bytes.get(start + len..).map_or(Header::NeedMore, header) {
            Header::Frame { .. } => return Sync::Found(start),
            Header::NeedMore => return Sync::Wait(start),
            Header::Invalid => {}
        }
    }
    Sync::Wait(bytes.len())
}

fn header(bytes: &[u8]) -> Header {
    let Some(head) = bytes.get(..HEADER_LEN) else {
        return match bytes {
            [] | [0xFF] => Header::NeedMore,
            [0xFF, second, ..] if second & SYNC_MASK == SYNC_BITS => Header::NeedMore,
            _ => Header::Invalid,
        };
    };
    if head[0] != 0xFF || head[1] & SYNC_MASK != SYNC_BITS {
        return Header::Invalid;
    }
    if (head[2] >> 2) & 0x0F >= SAMPLE_RATE_INDEXES {
        return Header::Invalid;
    }
    let crc = head[1] & PROTECTION_ABSENT == 0;
    let len = (usize::from(head[3] & 0x03) << 11)
        | (usize::from(head[4]) << 3)
        | usize::from(head[5] >> 5);
    if len <= HEADER_LEN + if crc { CRC_LEN } else { 0 } {
        return Header::Invalid;
    }
    Header::Frame {
        len,
        crc,
        blocks: (head[6] & 0x03) + 1,
    }
}

fn write_frame(frame: &[u8], crc: bool, out: &mut Vec<u8>) {
    let payload = &frame[HEADER_LEN + if crc { CRC_LEN } else { 0 }..];
    let len = HEADER_LEN + payload.len();
    let mut head = [0; HEADER_LEN];
    head.copy_from_slice(&frame[..HEADER_LEN]);
    head[1] = (head[1] & !MPEG2_ID) | PROTECTION_ABSENT;
    // why: lengths are at most 13 bits, so each shifted part fits its byte
    #[expect(
        clippy::cast_possible_truncation,
        reason = "masked to the field's bits"
    )]
    {
        head[3] = (head[3] & !0x03) | ((len >> 11) & 0x03) as u8;
        head[4] = ((len >> 3) & 0xFF) as u8;
        head[5] = (head[5] & 0x1F) | ((len & 0x07) as u8) << 5;
    }
    out.extend_from_slice(&head);
    out.extend_from_slice(payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(second: u8, payload: &[u8], blocks: u8) -> Vec<u8> {
        let crc = second & PROTECTION_ABSENT == 0;
        let len = HEADER_LEN + if crc { CRC_LEN } else { 0 } + payload.len();
        let len = u16::try_from(len).unwrap();
        let mut bytes = vec![
            0xFF,
            second,
            0x5C, // AAC LC, 22050 Hz
            0x80 | u8::try_from(len >> 11).unwrap(),
            u8::try_from((len >> 3) & 0xFF).unwrap(),
            (u8::try_from(len & 0x07).unwrap() << 5) | 0x1F,
            0xFC | (blocks - 1),
        ];
        if crc {
            bytes.extend_from_slice(&[0xAB, 0xCD]);
        }
        bytes.extend_from_slice(payload);
        bytes
    }

    fn reframe(chunks: &[&[u8]]) -> Vec<u8> {
        let mut framer = Framer::default();
        let mut out = Vec::new();
        for chunk in chunks {
            framer.push(chunk);
            let mut buf = [0; 64];
            loop {
                let pulled = framer.pull(&mut buf);
                if pulled == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..pulled]);
            }
        }
        out
    }

    #[test]
    fn mpeg2_frames_get_mpeg4_headers_and_a_false_sync_in_a_partial_frame_is_skipped() {
        // why: a station joined mid-frame starts with payload that happens to hold FF F1
        let mut stream = vec![0x12, 0xFF, 0xF1, 0x5C, 0x80, 0x02, 0x5F, 0xFD, 0x34];
        for payload in [[1; 20], [2; 20], [3; 20]] {
            stream.extend(frame(0xF9, &payload, 1));
        }

        let out = reframe(&[&stream]);

        let expected: Vec<u8> = [[1; 20], [2; 20], [3; 20]]
            .iter()
            .flat_map(|payload| frame(0xF1, payload, 1))
            .collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn crc_is_removed_and_multi_block_frames_are_dropped() {
        let stream = [
            frame(0xF0, &[1; 10], 1),
            frame(0xF1, &[2; 10], 3),
            frame(0xF8, &[3; 10], 1),
            frame(0xF1, &[4; 10], 1),
        ]
        .concat();

        let out = reframe(&[&stream]);

        let expected = [
            frame(0xF1, &[1; 10], 1),
            frame(0xF1, &[3; 10], 1),
            frame(0xF1, &[4; 10], 1),
        ]
        .concat();
        assert_eq!(out, expected);
    }

    #[test]
    fn frames_split_across_reads_come_out_whole() {
        let stream: Vec<u8> = (1..=4).flat_map(|n| frame(0xF9, &[n; 30], 1)).collect();
        let bytes: Vec<&[u8]> = stream.chunks(1).collect();

        assert_eq!(reframe(&bytes), reframe(&[&stream]));
        assert_eq!(reframe(&bytes).len(), stream.len());
    }

    #[test]
    fn garbage_never_grows_the_buffer_past_two_frames() {
        let mut framer = Framer::default();
        for _ in 0..100 {
            framer.push(&[0xFF; 1000]);
        }
        assert!(framer.input.len() <= MAX_PENDING);
        assert!(framer.output.is_empty());
    }
}
