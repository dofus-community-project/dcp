//! One direction of a TCP connection: segments are put back in order and cut into frames.
//!
//! Every game message is preceded by its length as a varint.

use crate::wire::varint;

/// Beyond this size a length is not a real one: the stream is resynchronised.
pub const MAX_FRAME: usize = 4_000_000;

#[derive(Debug, Default)]
pub struct Stream {
    expected: Option<u32>,
    buffer: Vec<u8>,
}

impl Stream {
    /// Feeds one segment and returns the frames it completes.
    pub fn feed(&mut self, sequence: u32, payload: &[u8]) -> Vec<Vec<u8>> {
        let mut sequence = sequence;
        let mut payload = payload;
        if let Some(expected) = self.expected {
            let behind = expected.wrapping_sub(sequence);
            if behind > 0 && behind < 0x4000_0000 {
                // Retransmission: keep only what is new.
                if behind as usize >= payload.len() {
                    return Vec::new();
                }
                payload = &payload[behind as usize..];
                sequence = expected;
            } else if sequence != expected {
                // A segment was missed by the capture: start again from here.
                self.buffer.clear();
            }
        }
        self.expected = Some(sequence.wrapping_add(payload.len() as u32));
        self.buffer.extend_from_slice(payload);

        let mut frames = Vec::new();
        let mut at = 0;
        while at < self.buffer.len() {
            let Some((size, start)) = varint(&self.buffer, at) else {
                if self.buffer.len() - at > 10 {
                    at = self.buffer.len();
                }
                break;
            };
            let size = size as usize;
            if size == 0 || size > MAX_FRAME {
                at = self.buffer.len();
                break;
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn restarts_after_a_missed_segment() {
        let mut stream = Stream::default();
        assert!(stream.feed(0, &[4, 1, 2]).is_empty());
        assert_eq!(stream.feed(50, &[1, 8]), vec![vec![8]]);
    }

    #[test]
    fn survives_sequence_wrap_around() {
        let mut stream = Stream::default();
        assert!(stream.feed(u32::MAX - 1, &[3, 1]).is_empty());
        assert_eq!(stream.feed(0, &[2, 3]), vec![vec![1, 2, 3]]);
    }
}
