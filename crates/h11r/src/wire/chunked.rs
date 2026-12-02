//! Chunked transfer coding: chunk-size lines.

use super::*;

pub(crate) fn parse_chunk_header(line: &[u8]) -> Option<u64> {
    let digits = line
        .iter()
        .take_while(|byte| byte.is_ascii_hexdigit())
        .count();
    let size = parse_number(&line[..digits], 16)?;
    let mut at = digits;
    while at < line.len() {
        at = skip_ows(line, at);
        if line.get(at) != Some(&b';') {
            return None;
        }
        at = skip_ows(line, at + 1);
        let name = at;
        at = token_end(line, at);
        if at == name {
            return None;
        }
        let after_name = at;
        at = skip_ows(line, at);
        if line.get(at) == Some(&b'=') {
            at = skip_ows(line, at + 1);
            if line.get(at) == Some(&b'"') {
                at = parse_quoted_string(line, at)?;
            } else {
                let value = at;
                at = token_end(line, at);
                if at == value {
                    return None;
                }
            }
        } else if at != after_name && line.get(at) != Some(&b';') {
            // BWS after a name is allowed only before the next extension.
            return None;
        }
    }
    Some(size)
}

/// Finds the end of the CRLF at or after `start`, a position already scanned
/// in `data`.
pub(crate) fn find_crlf(data: &[u8], start: usize) -> Option<usize> {
    data[start..]
        .windows(2)
        .position(|pair| pair == b"\r\n")
        .map(|at| start + at + 2)
}

/// The length of an unterminated line, not counting a final CR that may
/// begin its CRLF.
pub(crate) fn incomplete_line_len(data: &[u8]) -> usize {
    data.len() - usize::from(data.last() == Some(&b'\r'))
}
