//! Start-line and field-section parsing and serialization.

use super::*;
use crate::{
    DEFAULT_MAX_HEADER_COUNT, ErrorKind, Headers, RemoteProtocolError, Request, Response, Version,
};
use crate::{Method, StatusCode};
use std::{borrow::Cow, mem::MaybeUninit};

/// The field section being read: a message head, before which empty lines
/// are skipped (RFC 9112 Section 2.2), or the trailers of chunked content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Section {
    Head,
    Trailers,
}

/// Schedules `httparse` runs over an incomplete field section.
///
/// `httparse` remains the sole syntax authority. A section is parsed once its
/// terminating empty line arrives, and its incomplete prefix is re-parsed each
/// time the buffer doubles. Invalid bytes are therefore rejected soon after
/// they arrive, at amortized linear cost under any transport segmentation.
#[derive(Clone, Debug, Default)]
pub(crate) struct SectionProgress {
    at: usize,
    line_start: usize,
    started: bool,
    parsed: usize,
}

impl SectionProgress {
    /// Whether the buffered section prefix should be parsed now.
    pub(crate) fn due(&mut self, data: &[u8], section: Section) -> bool {
        // The cheap size check first: when it holds, the parser scans the
        // bytes anyway, and the line scan resumes from where it stopped.
        let due = data.len() >= self.parsed.saturating_mul(2) || self.poll(data, section).is_some();
        if due {
            self.parsed = data.len();
        }
        due
    }

    /// The end of the section's terminating empty line, once it is buffered.
    pub(crate) fn poll(&mut self, data: &[u8], section: Section) -> Option<usize> {
        while self.at < data.len() {
            self.at += 1;
            if data[self.at - 1] == b'\n' {
                let empty = is_empty_line(&data[self.line_start..self.at]);
                self.line_start = self.at;
                if empty {
                    if self.started || section == Section::Trailers {
                        return Some(self.at);
                    }
                } else {
                    self.started = true;
                }
            }
        }
        None
    }
}

/// Parses a request head from a prefix already capped at the head byte limit.
pub(crate) fn parse_request_head(
    head: &[u8],
    max_headers: usize,
) -> Result<Option<(usize, Request)>, RemoteProtocolError> {
    with_slots(MaybeUninit::uninit(), max_headers, head, |slots| {
        let mut parsed = httparse::Request::new(&mut []);
        let status = httparse::ParserConfig::default()
            .parse_request_with_uninit_headers(&mut parsed, head, slots)
            .map_err(|error| {
                parse_error(
                    error,
                    "HTTP head exceeds max_header_count",
                    StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                    "invalid request head",
                )
            })?;
        let httparse::Status::Complete(end) = status else {
            return Ok(None);
        };
        // A complete httparse request has a method made of token bytes and a target.
        let method = Method::from_bytes(parsed.method.unwrap_or_default().as_bytes())
            .expect("httparse validates the method token");
        Ok(Some((
            end,
            Request {
                method,
                target: parsed.path.unwrap_or_default().as_bytes().to_vec(),
                headers: copy_headers(head, parsed.headers, false),
                http_version: version(parsed.version),
                content_length: None,
            },
        )))
    })
}

/// Maps an `httparse` error: more fields than the slots allow is a limit,
/// anything else malformed syntax. A client's poll drops the status.
fn parse_error(
    error: httparse::Error,
    too_many: &str,
    too_many_status: StatusCode,
    invalid: &str,
) -> RemoteProtocolError {
    if error == httparse::Error::TooManyHeaders {
        remote(ErrorKind::TooLarge, too_many, Some(too_many_status))
    } else {
        remote(
            ErrorKind::Malformed,
            format!("{invalid}: {error}"),
            Some(StatusCode::BAD_REQUEST),
        )
    }
}

/// Runs `parse` over enough header slots for `section` under `max_headers`,
/// on the stack unless more than the default count are needed.
fn with_slots<T: Copy, R>(
    empty: T,
    max_headers: usize,
    section: &[u8],
    parse: impl FnOnce(&mut [T]) -> R,
) -> R {
    // A field line takes at least three bytes (`a:` and a line ending), so
    // the section holds fewer fields than this and the limit still applies.
    let slots = max_headers.min(section.len() / 3 + 1);
    let mut inline = [empty; DEFAULT_MAX_HEADER_COUNT];
    let mut overflow = (slots > inline.len()).then(|| vec![empty; slots]);
    parse(
        overflow
            .as_deref_mut()
            .unwrap_or_else(|| &mut inline[..slots]),
    )
}

pub(crate) fn normalize_obs_fold(data: &[u8]) -> Cow<'_, [u8]> {
    if !data
        .windows(2)
        .any(|bytes| bytes[0] == b'\n' && matches!(bytes[1], b' ' | b'\t'))
    {
        return Cow::Borrowed(data);
    }

    let mut normalized = Vec::with_capacity(data.len());
    let mut at = 0;
    while at < data.len() {
        if data[at] == b'\n'
            && data
                .get(at + 1)
                .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            if normalized.last() == Some(&b'\r') {
                normalized.pop();
            }
            normalized.push(b' ');
            at += 1;
            while data
                .get(at)
                .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
            {
                at += 1;
            }
        } else {
            normalized.push(data[at]);
            at += 1;
        }
    }
    Cow::Owned(normalized)
}

/// Parses a response head from a prefix already capped at the head byte limit.
pub(crate) fn parse_response_head(
    head: &[u8],
    max_headers: usize,
    lenient: bool,
) -> Result<Option<(usize, Response, bool)>, RemoteProtocolError> {
    with_slots(MaybeUninit::uninit(), max_headers, head, |slots| {
        let mut parsed = httparse::Response::new(&mut []);
        let mut config = httparse::ParserConfig::default();
        config
            .allow_obsolete_multiline_headers_in_responses(true)
            .ignore_invalid_headers_in_responses(lenient)
            .allow_spaces_after_header_name_in_responses(lenient)
            .allow_multiple_spaces_in_response_status_delimiters(lenient);
        let status = config
            .parse_response_with_uninit_headers(&mut parsed, head, slots)
            .map_err(|error| {
                parse_error(
                    error,
                    "HTTP head exceeds max_header_count",
                    StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                    "invalid response head",
                )
            })?;
        let httparse::Status::Complete(end) = status else {
            return Ok(None);
        };
        let http_version = version(parsed.version);
        // A complete httparse response has a three-digit code. RFC 9110 Section
        // 15: a client processes a code above 599 as a 5xx response.
        let status = StatusCode::received(parsed.code.unwrap_or_default())
            .ok_or_else(|| remote(ErrorKind::Malformed, "invalid response status", None))?;
        // httparse exposes the reason phrase as UTF-8 and returns an empty value
        // for obs-text, so preserve the bytes from the validated line.
        // https://github.com/seanmonstar/httparse/blob/v1.10.1/src/lib.rs#L1732-L1739
        // httparse skips empty lines before the status line.
        let line = head[..end]
            .split(|byte| *byte == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        let reason = if lenient {
            // httparse's lenient delimiters are runs of SP only.
            let spaces = |at: usize| at + line[at..].iter().take_while(|b| **b == b' ').count();
            line.get(spaces(spaces(8) + 3)..)
        } else {
            line.get(13..)
        };
        // A lenient parse drops invalid field lines, and a whitespace-led line
        // that follows no field is dropped rather than unfolded.
        let dropped = lenient && dropped_lines(head, line, end, parsed.headers);
        Ok(Some((
            end,
            Response {
                status,
                reason: reason.unwrap_or_default().to_vec(),
                headers: copy_headers(head, parsed.headers, true),
                http_version,
                content_length: None,
            },
            dropped,
        )))
    })
}

/// Whether `data` ends inside a start line that follows any empty lines.
pub(crate) fn start_line_unfinished(data: &[u8]) -> bool {
    data.split_inclusive(|byte| *byte == b'\n')
        .find(|line| !is_empty_line(line))
        .is_some_and(|line| !line.ends_with(b"\n"))
}

/// Whether a lenient parse dropped a field line. Each parsed field is a slice
/// of `head`, folded continuation lines included, so only whitespace and
/// line breaks lie between fields unless a line with content was dropped.
fn dropped_lines(head: &[u8], status_line: &[u8], end: usize, fields: &[httparse::Header]) -> bool {
    let at = |part: &[u8]| part.as_ptr().addr() - head.as_ptr().addr();
    let blank = |gap: &[u8]| {
        gap.iter()
            .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
    };
    let mut from = at(status_line) + status_line.len();
    for field in fields {
        if !blank(&head[from..at(field.name.as_bytes())]) {
            return true;
        }
        from = at(field.value) + field.value.len();
    }
    !blank(&head[from..end])
}

/// httparse accepts only minor versions 0 and 1, and RFC 9110 Section 6.2
/// handles any higher minor version as 1.1.
fn version(minor: Option<u8>) -> Version {
    if minor == Some(0) {
        Version::Http10
    } else {
        Version::Http11
    }
}

/// Copies parsed fields, taking the section bytes that hold them in one copy
/// when no obs-fold must be normalized.
pub(crate) fn copy_headers(
    section: &[u8],
    headers: &[httparse::Header<'_>],
    unfold: bool,
) -> Headers {
    if !(unfold && headers.iter().any(|header| header.value.contains(&b'\n'))) {
        return copy_section(section, headers);
    }
    let mut copied = Headers::with_capacity(
        headers.len(),
        headers
            .iter()
            .map(|header| header.name.len() + header.value.len())
            .sum(),
    );
    for header in headers {
        copied.push(header.name, normalize_obs_fold(header.value));
    }
    copied
}

/// Copies the bytes spanning `headers` in one piece. httparse returns every
/// name and value as a slice of `section`.
fn copy_section(section: &[u8], headers: &[httparse::Header<'_>]) -> Headers {
    let offset = |part: &[u8]| part.as_ptr().addr() - section.as_ptr().addr();
    let start = headers
        .first()
        .map_or(0, |first| offset(first.name.as_bytes()));
    let mut fields = Vec::with_capacity(headers.len());
    let mut end = start;
    for header in headers {
        let name = offset(header.name.as_bytes()) - start;
        let value = offset(header.value) - start;
        end = end.max(start + value + header.value.len());
        fields.push((
            name..name + header.name.len(),
            value..value + header.value.len(),
        ));
    }
    Headers::from_section(&section[start..end], fields)
}

/// Serializes a request head with the field at `host_at` written first, as
/// RFC 9110 Section 7.2 asks of a user agent.
pub(crate) fn serialize_request(request: &Request, host_at: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(head_len(
        request.method.as_bytes().len() + request.target.len() + 12,
        &request.headers,
    ));
    out.extend_from_slice(request.method.as_bytes());
    out.push(b' ');
    out.extend_from_slice(&request.target);
    out.extend_from_slice(b" HTTP/");
    out.extend_from_slice(request.http_version.wire());
    out.extend_from_slice(b"\r\n");
    if let Some(host) = request.headers.iter().nth(host_at) {
        write_field(&mut out, host);
    }
    for (at, field) in request.headers.iter().enumerate() {
        if at != host_at {
            write_field(&mut out, field);
        }
    }
    out.extend_from_slice(b"\r\n");
    out
}

pub(crate) fn serialize_response(
    version: Version,
    status: StatusCode,
    reason: &[u8],
    headers: &Headers,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(head_len(15 + reason.len(), headers));
    out.extend_from_slice(b"HTTP/");
    out.extend_from_slice(version.wire());
    out.push(b' ');
    let status = status.as_u16();
    out.extend_from_slice(&[
        b'0' + (status / 100) as u8,
        b'0' + (status / 10 % 10) as u8,
        b'0' + (status % 10) as u8,
    ]);
    out.push(b' ');
    out.extend_from_slice(reason);
    out.extend_from_slice(b"\r\n");
    write_headers(&mut out, headers);
    out.extend_from_slice(b"\r\n");
    out
}

fn head_len(start_line: usize, headers: &Headers) -> usize {
    start_line
        + headers
            .iter()
            .map(|(name, value)| name.len() + value.len() + 4)
            .sum::<usize>()
        + 2
}

pub(crate) fn write_headers(out: &mut Vec<u8>, headers: &Headers) {
    for field in headers {
        write_field(out, field);
    }
}

fn write_field(out: &mut Vec<u8>, (name, value): (&[u8], &[u8])) {
    out.extend_from_slice(name);
    out.extend_from_slice(b": ");
    out.extend_from_slice(value);
    out.extend_from_slice(b"\r\n");
}

/// Parses trailers from a prefix already capped at the head byte limit.
pub(crate) fn parse_trailers(
    data: &[u8],
    max_headers: usize,
    normalize_folding: bool,
) -> Result<Option<(usize, Headers)>, RemoteProtocolError> {
    // Bytes after the terminating empty line belong to whatever follows,
    // so they are neither unfolded into nor parsed with the trailers.
    let original_end = SectionProgress::default().poll(data, Section::Trailers);
    let data = &data[..original_end.unwrap_or(data.len())];
    let normalized = if normalize_folding {
        normalize_obs_fold(data)
    } else {
        Cow::Borrowed(data)
    };
    with_slots(httparse::EMPTY_HEADER, max_headers, &normalized, |slots| {
        match httparse::parse_headers(&normalized, slots).map_err(|error| {
            parse_error(
                error,
                "HTTP trailers exceed max_header_count",
                StatusCode::BAD_REQUEST,
                "invalid trailer field",
            )
        })? {
            httparse::Status::Complete((parsed_end, headers)) => Ok(Some((
                original_end.unwrap_or(parsed_end),
                copy_headers(&normalized, headers, false),
            ))),
            httparse::Status::Partial => Ok(None),
        }
    })
}
