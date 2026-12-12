//! Receive buffering.

/// Capacity a drained buffer keeps, so reads of any usual size reuse one
/// allocation instead of allocating and freeing one each.
const RETAINED_BYTES: usize = 1 << 20;

#[derive(Default)]
pub(crate) struct Buffer {
    bytes: Vec<u8>,
    start: usize,
}

/// Shows the unread bytes.
impl std::fmt::Debug for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Buffer")
            .field(&crate::Escaped(self.as_slice()))
            .finish()
    }
}

impl Buffer {
    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.bytes[self.start..]
    }
    pub(crate) fn extend(&mut self, data: &[u8]) {
        self.compact();
        self.bytes.extend_from_slice(data);
    }
    fn compact(&mut self) {
        // Moving no more live bytes than were discarded keeps compaction
        // amortized linear across adversarial receive boundaries.
        let live = self.bytes.len() - self.start;
        if self.start > 0 && self.start >= live {
            self.bytes.copy_within(self.start.., 0);
            self.bytes.truncate(live);
            self.start = 0;
        }
    }
    /// Empties a fully read buffer and drops an allocation larger than both
    /// `head_limit` and [`RETAINED_BYTES`], so one large read does not pin
    /// its memory for the life of the connection.
    pub(crate) fn release_if_empty(&mut self, head_limit: usize) {
        // Only a buffer drained since its last release has work to do.
        if self.start != 0 && self.start == self.bytes.len() {
            self.start = 0;
            if self.bytes.capacity() > head_limit.max(RETAINED_BYTES) {
                self.bytes = Vec::new();
            } else {
                self.bytes.clear();
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        self.bytes.capacity()
    }
    pub(crate) fn consume(&mut self, count: usize) {
        self.start += count;
    }
    pub(crate) fn take(&mut self, count: usize) -> &[u8] {
        let start = self.start;
        self.consume(count);
        &self.bytes[start..start + count]
    }
}

/// Whether `data` holds only complete empty lines, which the head parser
/// skips before a start line.
pub(crate) fn only_empty_lines(data: &[u8]) -> bool {
    data.split_inclusive(|byte| *byte == b'\n')
        .all(is_empty_line)
}

/// The part of `data` that must already be whole lines: before EOF, a final
/// CR may still begin another empty line.
pub(crate) fn lines_so_far(data: &[u8], eof: bool) -> &[u8] {
    if eof {
        data
    } else {
        data.strip_suffix(b"\r").unwrap_or(data)
    }
}

/// Whether `line`, up to and including its LF, is empty: CRLF or bare LF.
pub(crate) fn is_empty_line(line: &[u8]) -> bool {
    matches!(line, b"\n" | b"\r\n")
}

#[cfg(test)]
mod tests {
    use super::{Buffer, RETAINED_BYTES};

    fn read_through(buffer: &mut Buffer, data: &[u8]) {
        buffer.extend(data);
        buffer.consume(data.len());
        buffer.release_if_empty(64 * 1024);
    }

    #[test]
    fn reads_larger_than_the_head_limit_reuse_one_allocation() {
        let read = vec![b'a'; 128 * 1024];
        let mut buffer = Buffer::default();
        read_through(&mut buffer, &read);
        let allocation = buffer.bytes.as_ptr();

        for _ in 0..8 {
            read_through(&mut buffer, &read);
        }

        assert_eq!(buffer.bytes.as_ptr(), allocation);
        assert!(buffer.capacity() >= read.len());
    }

    #[test]
    fn a_drained_read_above_the_retained_size_releases_its_allocation() {
        let mut buffer = Buffer::default();

        read_through(&mut buffer, &vec![b'a'; RETAINED_BYTES + 1]);

        assert_eq!(buffer.capacity(), 0);
    }

    #[test]
    fn buffer_compaction_never_moves_more_live_bytes_than_it_discards() {
        let mut buffer = Buffer {
            bytes: vec![b'a'; 12 * 1024],
            start: 0,
        };

        buffer.consume(4 * 1024 + 1);
        buffer.extend(b"b");
        assert_eq!(buffer.start, 4 * 1024 + 1);

        buffer.consume(4 * 1024);
        let expected = buffer.as_slice().to_vec();
        buffer.extend(b"c");
        assert_eq!(buffer.start, 0);
        assert_eq!(buffer.as_slice(), [expected.as_slice(), b"c"].concat());
    }
}
