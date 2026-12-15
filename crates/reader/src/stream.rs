//! One direction of a TCP connection: segments are put back in order and cut into frames.
//!
//! Every game message is preceded by its length as a varint.
//!
//! A segment may come after the one that follows it (lost then sent again, or seen out of
//! order by the capture): those that come early wait for it, within `AHEAD_AT_MOST` segments
//! and `AHEAD_BYTES`. Should it never come, what it held is lost and the cutting starts again
//! at the first frame that can be recognised: a length, then an envelope that carries a type
//! address and fills exactly that length. Starting again from the segment that came early, as
//! was done before, read a length in the middle of a message and cut everything wrong until
//! the end of the connection.

use std::collections::HashMap;

use crate::wire::{fields, typed_payload, varint, TYPE_PREFIX};

/// Beyond this size a length is not a real one: the stream is resynchronised.
pub const MAX_FRAME: usize = 4_000_000;
/// Segments that came early, kept while the one before them is waited for.
pub const AHEAD_AT_MOST: usize = 64;
pub const AHEAD_BYTES: usize = 4 * 1024 * 1024;
/// TCP sequence numbers are 32 bits and wrap around: a distance beyond this is behind.
const HALF: u32 = 0x4000_0000;
/// How far before a type address the length of its frame may start.
const HEAD_BEFORE: usize = 16;

#[derive(Debug, Default)]
pub struct Stream {
    expected: Option<u32>,
    buffer: Vec<u8>,
    /// Segments that came early, by sequence number.
    ahead: HashMap<u32, Vec<u8>>,
    ahead_bytes: usize,
    /// The cutting lost its place: the start of a frame is looked for.
    lost: bool,
}

/// What a search for the start of a frame found in what was received.
enum Found {
    /// A whole frame that checks out starts here.
    At(usize),
    /// What looks like one starts here, and the rest of it is still to come.
    Waiting(usize),
    /// Nothing yet.
    Nothing,
}

impl Stream {
    /// Feeds one segment and returns the frames it completes.
    pub fn feed(&mut self, sequence: u32, payload: &[u8]) -> Vec<Vec<u8>> {
        let expected = *self.expected.get_or_insert(sequence);
        let behind = expected.wrapping_sub(sequence);
        let (sequence, payload) = if behind > 0 && behind < HALF {
            // Retransmission: keep only what is new.
            if behind as usize >= payload.len() {
                return Vec::new();
            }
            (expected, payload[behind as usize..].to_vec())
        } else if sequence != expected {
            // Early: a segment is missing, and will most likely come.
            if self.ahead.get(&sequence).is_none_or(|kept| payload.len() > kept.len()) {
                let before = self.ahead.insert(sequence, payload.to_vec()).map_or(0, |kept| kept.len());
                self.ahead_bytes = self.ahead_bytes - before + payload.len();
            }
            if self.ahead.len() <= AHEAD_AT_MOST && self.ahead_bytes <= AHEAD_BYTES {
                return Vec::new();
            }
            // It did not come: start again from the nearest segment kept, what is missing is lost.
            let Some(nearest) = self.ahead.keys().copied().min_by_key(|one| one.wrapping_sub(expected)) else {
                return Vec::new();
            };
            let data = self.take_ahead(nearest);
            self.buffer.clear();
            self.lost = true;
            (nearest, data)
        } else {
            (sequence, payload.to_vec())
        };
        self.expected = Some(sequence.wrapping_add(payload.len() as u32));
        self.buffer.extend_from_slice(&payload);
        self.join();
        self.frames()
    }

    fn take_ahead(&mut self, sequence: u32) -> Vec<u8> {
        let data = self.ahead.remove(&sequence).unwrap_or_default();
        self.ahead_bytes -= data.len();
        data
    }

    /// Adds the segments kept that the stream now reaches.
    fn join(&mut self) {
        while let Some(expected) = self.expected {
            let Some(next) = self.ahead.keys().copied().find(|one| expected.wrapping_sub(*one) < HALF) else {
                return;
            };
            // It starts here, or before: only what goes beyond is new.
            let behind = expected.wrapping_sub(next) as usize;
            let data = self.take_ahead(next);
            if behind < data.len() {
                self.buffer.extend_from_slice(&data[behind..]);
                self.expected = Some(next.wrapping_add(data.len() as u32));
            }
        }
    }

    fn frames(&mut self) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        let mut at = 0;
        while at < self.buffer.len() {
            if self.lost {
                match resync(&self.buffer[at..]) {
                    Found::At(start) => {
                        at += start;
                        self.lost = false;
                    }
                    Found::Waiting(start) => {
                        at += start;
                        break;
                    }
                    Found::Nothing => {
                        // Keep the end, where a type address may begin.
                        at = self.buffer.len().saturating_sub(TYPE_PREFIX.len() + HEAD_BEFORE + 8).max(at);
                        break;
                    }
                }
            }
            let Some((size, start)) = varint(&self.buffer, at) else {
                if self.buffer.len() - at > 10 {
                    self.lost = true;
                    at += 1;
                    continue;
                }
                break;
            };
            let size = size as usize;
            if size == 0 || size > MAX_FRAME {
                self.lost = true;
                at += 1;
                continue;
            }
            if start + size > self.buffer.len() {
                break;
            }
            frames.push(self.buffer[start..start + size].to_vec());
            at = start + size;
        }
        self.buffer.drain(..at);
        frames
    }
}

/// Looks for the start of a frame: a length, then an envelope whose first field covers the
/// whole frame (seen in both directions) and carries a type address.
fn resync(data: &[u8]) -> Found {
    let mut from = 0;
    while let Some(found) = data[from..].windows(TYPE_PREFIX.len()).position(|window| window == TYPE_PREFIX) {
        let address = from + found;
        for start in address.saturating_sub(HEAD_BEFORE)..address {
            let Some((size, begin)) = varint(data, start) else {
                continue;
            };
            let size = size as usize;
            if size == 0 || size > MAX_FRAME || begin > address {
                continue;
            }
            let covers = varint(data, begin)
                .filter(|(key, _)| key & 7 == 2)
                .and_then(|(_, after)| varint(data, after))
                .is_some_and(|(length, inner)| inner as u64 + length == (begin + size) as u64);
            if !covers {
                continue;
            }
            let Some(frame) = data.get(begin..begin + size) else {
                return Found::Waiting(start);
            };
            if fields(frame).is_some() && typed_payload(frame).is_some() {
                return Found::At(start);
            }
        }
        from = address + 1;
    }
    Found::Nothing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(mut value: usize) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return out;
            }
            out.push(byte | 0x80);
        }
    }

    fn chunk(number: u8, body: &[u8]) -> Vec<u8> {
        [vec![number << 3 | 2], encoded(body.len()), body.to_vec()].concat()
    }

    /// A message as the game server sends it: the typed payload inside its envelope.
    fn message(at: usize) -> Vec<u8> {
        let body: Vec<u8> = (0..20 + at % 30).map(|byte| (byte * 7 + at) as u8).collect();
        let typed = [chunk(1, b"type.ankama.com/abc"), chunk(2, &body)].concat();
        chunk(3, &chunk(1, &typed))
    }

    /// Messages as TCP carries them: each after its length, the whole cut into segments.
    fn segments(frames: &[Vec<u8>], first: u32) -> Vec<(u32, Vec<u8>)> {
        let data: Vec<u8> = frames.iter().flat_map(|frame| [encoded(frame.len()), frame.clone()].concat()).collect();
        data.chunks(50).enumerate().map(|(at, part)| (first.wrapping_add(at as u32 * 50), part.to_vec())).collect()
    }

    fn fed(stream: &mut Stream, parts: &[(u32, Vec<u8>)]) -> Vec<Vec<u8>> {
        parts.iter().flat_map(|(sequence, payload)| stream.feed(*sequence, payload)).collect()
    }

    #[test]
    fn cuts_frames_across_segments() {
        let mut stream = Stream::default();
        assert!(stream.feed(100, &[3, 1, 2]).is_empty());
        assert_eq!(stream.feed(103, &[3, 2, 9, 9]), vec![vec![1, 2, 3], vec![9, 9]]);
    }

    #[test]
    fn ignores_retransmitted_bytes() {
        let mut stream = Stream::default();
        assert_eq!(stream.feed(10, &[2, 7, 7]), vec![vec![7, 7]]);
        assert!(stream.feed(10, &[2, 7, 7]).is_empty());
        assert_eq!(stream.feed(11, &[7, 7, 1, 5]), vec![vec![5]]);
    }

    #[test]
    fn a_segment_that_comes_late_is_put_back_in_its_place() {
        let frames: Vec<Vec<u8>> = (0..12).map(message).collect();
        let mut parts = segments(&frames, 1000);
        parts.swap(3, 4);
        // And a segment sent twice, the second time once everything has been read.
        parts.push(parts[2].clone());
        let mut stream = Stream::default();
        assert_eq!(fed(&mut stream, &parts), frames);
        assert!(stream.ahead.is_empty() && stream.ahead_bytes == 0);
    }

    #[test]
    fn a_retransmission_that_overlaps_what_was_read_gives_only_what_is_new() {
        let frames: Vec<Vec<u8>> = (0..6).map(message).collect();
        let parts = segments(&frames, 5000);
        let mut stream = Stream::default();
        let mut got = fed(&mut stream, &parts[..2]);
        // The second and third segments sent again as one, then the third alone, then the rest.
        got.extend(stream.feed(parts[1].0, &[parts[1].1.clone(), parts[2].1.clone()].concat()));
        got.extend(fed(&mut stream, &parts[2..]));
        assert_eq!(got, frames);
    }

    #[test]
    fn after_a_segment_lost_for_good_the_next_frame_is_found_again() {
        let frames: Vec<Vec<u8>> = (0..AHEAD_AT_MOST + 40).map(message).collect();
        let parts = segments(&frames, 1000);
        let mut stream = Stream::default();
        let got = fed(&mut stream, &[&parts[..5], &parts[6..]].concat());
        // What touched the lost segment is lost; everything else comes back as it was, and
        // nothing is cut wrong.
        assert!(got.iter().all(|frame| frames.contains(frame)));
        assert_eq!(got[got.len() - 30..], frames[frames.len() - 30..]);
        assert!(got.len() >= frames.len() - 3);
    }

    #[test]
    fn sequence_numbers_that_wrap_around_keep_their_order() {
        let mut stream = Stream::default();
        assert!(stream.feed(u32::MAX - 1, &[3, 1]).is_empty());
        assert_eq!(stream.feed(0, &[2, 3]), vec![vec![1, 2, 3]]);
        // Out of order across the wrap.
        let frames: Vec<Vec<u8>> = (0..10).map(message).collect();
        let mut parts = segments(&frames, u32::MAX - 120);
        parts.swap(2, 3);
        parts.swap(5, 6);
        let mut stream = Stream::default();
        assert_eq!(fed(&mut stream, &parts), frames);
    }

    #[test]
    fn what_waits_for_a_missing_segment_stays_bounded() {
        let mut stream = Stream::default();
        stream.feed(0, &[1, 1]);
        // Segments far ahead, never joined, many of them and large.
        for at in 0..500u32 {
            stream.feed(1_000 + at * 70_000, &vec![0x55; 65_000]);
            assert!(stream.ahead.len() <= AHEAD_AT_MOST + 1 && stream.ahead_bytes <= AHEAD_BYTES + 65_000);
            assert!(stream.buffer.len() <= MAX_FRAME + 65_000);
        }
        // Garbage with no frame in it is not kept whole.
        assert!(stream.buffer.len() < 100);
    }
}
