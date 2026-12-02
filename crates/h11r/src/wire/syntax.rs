//! Byte-level field syntax: list elements, tokens, whitespace and numbers.

use crate::method::is_token_byte;

/// Comma-separated list elements without surrounding whitespace. When the
/// field's grammar has quoted strings (`quoting`), a comma in one does not
/// separate elements; elsewhere a quote is an ordinary byte.
pub(crate) fn elements(value: &[u8], quoting: bool) -> impl Iterator<Item = &[u8]> {
    let (mut quoted, mut escaped) = (false, false);
    value
        .split(move |byte| {
            match *byte {
                _ if escaped => escaped = false,
                b'\\' if quoted => escaped = true,
                b'"' if quoting => quoted = !quoted,
                b',' => return !quoted,
                _ => {}
            }
            false
        })
        .map(trim_ows)
}

/// The token that starts `element`, before any parameters.
pub(crate) fn token_name(element: &[u8]) -> &[u8] {
    &element[..token_end(element, 0)]
}

pub(crate) fn token_end(value: &[u8], start: usize) -> usize {
    value[start.min(value.len())..]
        .iter()
        .position(|byte| !is_token_byte(*byte))
        .map_or(value.len(), |end| start + end)
}

pub(crate) fn parse_quoted_string(value: &[u8], mut at: usize) -> Option<usize> {
    at += 1;
    while let Some(&byte) = value.get(at) {
        match byte {
            b'"' => return Some(at + 1),
            b'\\' => {
                at += 1;
                if !value.get(at).is_some_and(|byte| is_line_value_byte(*byte)) {
                    return None;
                }
            }
            b'\t' | b' ' | b'!' | b'#'..=b'[' | b']'..=b'~' | 0x80..=0xff => {}
            _ => return None,
        }
        at += 1;
    }
    None
}

pub(crate) fn skip_ows(value: &[u8], mut at: usize) -> usize {
    while value
        .get(at)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        at += 1;
    }
    at
}

pub(crate) fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && name.iter().copied().all(is_token_byte)
}

pub(crate) fn valid_value(value: &[u8]) -> bool {
    value.is_empty()
        || (value.first().is_some_and(|byte| is_field_vchar(*byte))
            && value.last().is_some_and(|byte| is_field_vchar(*byte))
            // A non-short-circuiting fold lets the compiler vectorize the scan.
            && value
                .iter()
                .fold(true, |valid, byte| valid & is_line_value_byte(*byte)))
}

pub(crate) fn is_line_value_byte(byte: u8) -> bool {
    matches!(byte, b'\t' | b' '..=b'~' | 0x80..=0xff)
}

fn is_field_vchar(byte: u8) -> bool {
    matches!(byte, b'!'..=b'~' | 0x80..=0xff)
}

pub(crate) fn trim_ows(mut value: &[u8]) -> &[u8] {
    while value
        .first()
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        value = &value[1..];
    }
    trim_ows_end(value)
}

pub(crate) fn trim_ows_end(mut value: &[u8]) -> &[u8] {
    while value
        .last()
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        value = &value[..value.len() - 1];
    }
    value
}

pub(crate) fn parse_number(value: &[u8], radix: u32) -> Option<u64> {
    if value.is_empty() {
        return None;
    }
    value.iter().try_fold(0u64, |number, byte| {
        number
            .checked_mul(u64::from(radix))?
            .checked_add(u64::from((*byte as char).to_digit(radix)?))
    })
}
