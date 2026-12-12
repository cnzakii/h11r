#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![deny(missing_debug_implementations)]

mod connection;
mod headers;
mod method;
mod state;
mod status;
mod wire;

pub use connection::Connection;
pub use headers::{Headers, HeadersIter};
pub use method::{InvalidMethod, Method};
pub use state::{Role, State};
pub use status::{InvalidStatusCode, StatusCode};

use std::{error::Error as StdError, fmt};

const DEFAULT_MAX_HEAD_BYTES: usize = 64 * 1024;
const DEFAULT_MAX_HEADER_COUNT: usize = 100;

/// Formats bytes for `Debug` as a byte string literal, `b"..."`, escaping
/// each byte once.
struct Escaped<'a>(&'a [u8]);

impl fmt::Debug for Escaped<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "b\"{}\"", self.0.escape_ascii())
    }
}

/// HTTP protocol version carried by a request or response head.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Version {
    /// HTTP/1.0.
    Http10,
    /// HTTP/1.1.
    Http11,
}

impl Version {
    pub(crate) const fn wire(self) -> &'static [u8] {
        match self {
            Self::Http10 => b"1.0",
            Self::Http11 => b"1.1",
        }
    }
}

/// A request head.
///
/// Build one with [`Request::new`]; its fields are public to read and change.
/// Equality compares the fields, not [`Request::content_length`], which
/// follows from them.
#[derive(Clone)]
pub struct Request {
    /// Case-sensitive request method.
    pub method: Method,
    /// Request-target bytes from the HTTP request line.
    ///
    /// See [RFC 9112 Section 3.2](https://www.rfc-editor.org/rfc/rfc9112.html#section-3.2).
    pub target: Vec<u8>,
    /// Ordered header fields.
    pub headers: Headers,
    /// HTTP version.
    pub http_version: Version,
    pub(crate) content_length: Option<u64>,
}

impl Request {
    /// Creates an HTTP/1.1 request head.
    #[must_use]
    pub fn new(method: Method, target: impl Into<Vec<u8>>, headers: Headers) -> Self {
        Self {
            method,
            target: target.into(),
            headers,
            http_version: Version::Http11,
            content_length: None,
        }
    }

    /// Length in bytes of the body that follows a received request, known
    /// before it is read: its `Content-Length`, or `0` when it has neither
    /// `Content-Length` nor `Transfer-Encoding` (RFC 9112 Section 6.3).
    /// `None` when the body is chunked, and on a head built by the caller.
    #[must_use]
    pub const fn content_length(&self) -> Option<u64> {
        self.content_length
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("target", &Escaped(&self.target))
            .field("headers", &self.headers)
            .field("http_version", &self.http_version)
            .field("content_length", &self.content_length)
            .finish()
    }
}

impl PartialEq for Request {
    fn eq(&self, other: &Self) -> bool {
        (&self.method, &self.target, &self.headers, self.http_version)
            == (
                &other.method,
                &other.target,
                &other.headers,
                other.http_version,
            )
    }
}

impl Eq for Request {}

/// A response head, final or `1xx`.
///
/// Build one with [`Response::new`]; its fields are public to read and
/// change. Equality compares the fields, not [`Response::content_length`],
/// which follows from them and the request.
#[derive(Clone)]
pub struct Response {
    /// Status code, `1xx` or final.
    pub status: StatusCode,
    /// Raw reason-phrase bytes, including any legal SP, HTAB, or obs-text.
    pub reason: Vec<u8>,
    /// Ordered header fields.
    pub headers: Headers,
    /// HTTP version.
    pub http_version: Version,
    pub(crate) content_length: Option<u64>,
}

impl Response {
    /// Creates an HTTP/1.1 response head with the standard reason phrase of
    /// `status`, or an empty one when `status` has none registered with
    /// IANA. Assign [`Response::reason`] to send another, including an empty
    /// one.
    #[must_use]
    pub fn new(status: StatusCode, headers: Headers) -> Self {
        Self::with_reason(
            status,
            status.canonical_reason().as_bytes().to_vec(),
            headers,
        )
    }

    #[doc(hidden)]
    /// Creates an HTTP/1.1 response head with `reason`, without first
    /// allocating the standard phrase as [`Response::new`] does.
    #[must_use]
    pub const fn with_reason(status: StatusCode, reason: Vec<u8>, headers: Headers) -> Self {
        Self {
            status,
            reason,
            headers,
            http_version: Version::Http11,
            content_length: None,
        }
    }

    /// Length in bytes of the body that follows a received response, known
    /// before it is read: its `Content-Length`, or `0` when it has no body,
    /// as for a `1xx`, `204` or `304` response, a response to HEAD, and a
    /// `2xx` response to CONNECT (RFC 9112 Section 6.3). `None` when the
    /// body is chunked or ends when the connection closes, and on a head
    /// built by the caller.
    #[must_use]
    pub const fn content_length(&self) -> Option<u64> {
        self.content_length
    }
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("reason", &Escaped(&self.reason))
            .field("headers", &self.headers)
            .field("http_version", &self.http_version)
            .field("content_length", &self.content_length)
            .finish()
    }
}

impl PartialEq for Response {
    fn eq(&self, other: &Self) -> bool {
        (&self.status, &self.reason, &self.headers, self.http_version)
            == (
                &other.status,
                &other.reason,
                &other.headers,
                other.http_version,
            )
    }
}

impl Eq for Response {}

/// A non-final `1xx` response head.
pub type InformationalResponse = Response;

/// A piece of message body.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Data<'a> {
    /// Decoded body bytes, borrowed from the connection's input buffer.
    pub data: &'a [u8],
    /// Whether these bytes begin an HTTP chunk.
    pub chunk_start: bool,
    /// Whether these bytes end an HTTP chunk.
    pub chunk_end: bool,
}

impl fmt::Debug for Data<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Data")
            .field("data", &Escaped(self.data))
            .field("chunk_start", &self.chunk_start)
            .field("chunk_end", &self.chunk_end)
            .finish()
    }
}

/// The framing around body bytes that the caller writes itself, returned by
/// [`Connection::send_data_framing`].
///
/// Write [`prefix`](Self::prefix), then exactly the body bytes it was asked
/// for, then [`suffix`](Self::suffix), before the next send.
#[derive(Clone, Copy, Eq, PartialEq)]
#[must_use = "the body is recorded as sent; write the prefix and suffix around it"]
pub struct DataFraming {
    /// Bytes to write before the body: a chunk-size line, or nothing.
    pub prefix: DataPrefix,
    /// Bytes to write after the body: the CRLF that ends a chunk, or nothing.
    pub suffix: &'static [u8],
}

impl fmt::Debug for DataFraming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataFraming")
            .field("prefix", &self.prefix)
            .field("suffix", &Escaped(self.suffix))
            .finish()
    }
}

/// Framing written before body data: a chunk-size line, or nothing.
///
/// It dereferences to its bytes and lives on the stack, so framing a chunk
/// does not allocate.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub struct DataPrefix {
    // Sixteen hex digits for any `u64` length plus CRLF.
    bytes: [u8; 18],
    len: u8,
}

impl DataPrefix {
    pub(crate) fn chunk_size(length: usize) -> Self {
        let digits = (usize::BITS - length.leading_zeros()).div_ceil(4).max(1) as usize;
        let mut bytes = [0; 18];
        for (at, byte) in bytes[..digits].iter_mut().enumerate() {
            *byte = b"0123456789abcdef"[(length >> (4 * (digits - 1 - at))) & 0xf];
        }
        bytes[digits..digits + 2].copy_from_slice(b"\r\n");
        Self {
            bytes,
            len: (digits + 2) as u8,
        }
    }
}

impl std::ops::Deref for DataPrefix {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

impl AsRef<[u8]> for DataPrefix {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl fmt::Debug for DataPrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DataPrefix").field(&Escaped(self)).finish()
    }
}

/// The end of one HTTP message, optionally carrying trailer fields.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EndOfMessage {
    /// Ordered trailer fields.
    pub trailers: Headers,
}

/// The point where HTTP ended and another protocol took the connection.
///
/// A client receives it after a `101` response, or after a `2xx` response to
/// CONNECT; a server on the first poll after it sent one and the request is
/// complete. A CONNECT tunnel replaces the response content (RFC 9110
/// Section 9.3.6), and a `101` is not a final response, so no
/// [`Event::EndOfMessage`] precedes it for the response.
///
/// The connection keeps none of these bytes and takes no more: the caller
/// owns the transport from here.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct ProtocolSwitched<'a> {
    /// Bytes received after the HTTP boundary, which belong to the next
    /// protocol, borrowed from the connection's input buffer.
    pub trailing_data: &'a [u8],
    /// Whether transport EOF was already received.
    pub eof: bool,
}

impl fmt::Debug for ProtocolSwitched<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtocolSwitched")
            .field("trailing_data", &Escaped(self.trailing_data))
            .field("eof", &self.eof)
            .finish()
    }
}

/// A semantic event decoded from peer bytes. Each is delivered once.
///
/// [`Event::Data`] and [`Event::ProtocolSwitched`] borrow the connection's
/// input buffer, so an event must be dropped before the connection is used
/// again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event<'a> {
    /// A request head.
    Request(Request),
    /// A non-final response head.
    InformationalResponse(InformationalResponse),
    /// A final response head.
    Response(Response),
    /// Decoded body data.
    Data(Data<'a>),
    /// Message completion and optional trailers.
    EndOfMessage(EndOfMessage),
    /// Clean transport EOF. HTTP input is over.
    ConnectionClosed,
    /// Another protocol took the connection. HTTP input is over.
    ProtocolSwitched(ProtocolSwitched<'a>),
}

/// Result of polling [`Connection::next_event`]: an event, or one of two
/// waits that say why there is none yet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NextEvent<'a> {
    /// One decoded protocol event.
    Event(Event<'a>),
    /// More peer bytes are needed: read the transport, pass the bytes to
    /// [`Connection::receive_data`], and poll again.
    NeedData,
    /// The request is complete and the local server still owes its response:
    /// finish sending it before polling again, without reading the
    /// transport. Either a pipelined request is already buffered, which is
    /// delivered once the response has ended, or the request proposed an
    /// Upgrade or CONNECT switch, which the response accepts or declines. A
    /// client never receives this.
    NeedResponse,
}

/// Independent resource limits applied to inbound field sections, set on a
/// connection with [`Connection::limits`].
///
/// Start from [`Limits::default`], 65,536 head bytes and 100 fields, and
/// change either limit by name:
///
/// ```
/// use h11r::{Connection, Limits, Role};
///
/// # fn main() -> Result<(), h11r::InvalidLimits> {
/// let server = Connection::new(Role::Server).limits(Limits::default().with_max_header_count(50)?);
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// Maximum bytes through the terminating empty line of a head or trailers.
    /// This also bounds each chunk-size line and the total chunk-extension
    /// bytes of one message.
    max_head_bytes: usize,
    /// Maximum number of header or trailer fields.
    max_header_count: usize,
}

impl Limits {
    /// Sets the maximum bytes of a head or trailer section, through its
    /// terminating empty line. This also bounds each chunk-size line and the
    /// total chunk-extension bytes of one message.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidLimits`] if `bytes` is zero.
    pub const fn with_max_head_bytes(mut self, bytes: usize) -> Result<Self, InvalidLimits> {
        if bytes == 0 {
            return Err(InvalidLimits);
        }
        self.max_head_bytes = bytes;
        Ok(self)
    }

    /// Sets the maximum number of fields in a head or trailer section.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidLimits`] if `count` is zero.
    pub const fn with_max_header_count(mut self, count: usize) -> Result<Self, InvalidLimits> {
        if count == 0 {
            return Err(InvalidLimits);
        }
        self.max_header_count = count;
        Ok(self)
    }
}

impl Default for Limits {
    /// 65,536 head bytes and 100 fields.
    fn default() -> Self {
        Self {
            max_head_bytes: DEFAULT_MAX_HEAD_BYTES,
            max_header_count: DEFAULT_MAX_HEADER_COUNT,
        }
    }
}

/// A zero inbound limit is invalid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidLimits;

impl fmt::Display for InvalidLimits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HTTP limits must be non-zero")
    }
}

impl StdError for InvalidLimits {}

/// The caller attempted an operation forbidden by the local state or framing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalProtocolError(pub(crate) String);

impl fmt::Display for LocalProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl StdError for LocalProtocolError {}

/// Why [`Connection::next_event`] returned neither an event nor a wait.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProtocolError {
    /// The caller polled a connection whose HTTP input is over. The
    /// connection is unchanged.
    Local(LocalProtocolError),
    /// The peer sent invalid input. The connection has failed.
    Remote(RemoteProtocolError),
}

impl ProtocolError {
    /// Status a server can use when rejecting the peer's input, when the
    /// peer caused the error and one is known.
    #[must_use]
    pub const fn suggested_status_code(&self) -> Option<StatusCode> {
        match self {
            Self::Local(_) => None,
            Self::Remote(error) => error.suggested_status_code(),
        }
    }

    /// The class of the peer's failure, or `None` for a local error.
    #[must_use]
    pub const fn kind(&self) -> Option<ErrorKind> {
        match self {
            Self::Local(_) => None,
            Self::Remote(error) => Some(error.kind()),
        }
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(error) => error.fmt(f),
            Self::Remote(error) => error.fmt(f),
        }
    }
}

impl StdError for ProtocolError {}

impl From<LocalProtocolError> for ProtocolError {
    fn from(error: LocalProtocolError) -> Self {
        Self::Local(error)
    }
}

impl From<RemoteProtocolError> for ProtocolError {
    fn from(error: RemoteProtocolError) -> Self {
        Self::Remote(error)
    }
}

/// The peer sent malformed HTTP or exceeded an inbound limit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteProtocolError {
    pub(crate) kind: ErrorKind,
    pub(crate) message: String,
    pub(crate) suggested_status_code: Option<StatusCode>,
}

/// The class of a [`RemoteProtocolError`], for a caller that acts on the
/// failure rather than reports it.
///
/// A server's [`RemoteProtocolError::suggested_status_code`] follows the
/// kind: `400` for most, `414` or `431` for an oversized head, and `501`
/// for [`ErrorKind::Unsupported`]. A client gets none.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// Invalid syntax: a start line, field, request target or Host field
    /// that breaks the HTTP grammar.
    Malformed,
    /// The message length cannot be determined safely: invalid or
    /// conflicting `Content-Length` and `Transfer-Encoding`, content on a
    /// request that cannot carry it, or invalid chunked framing (RFC 9112
    /// Sections 6 and 7).
    Framing,
    /// A request uses a transfer coding other than chunked, which this
    /// library does not decode (RFC 9112 Section 6.1).
    Unsupported,
    /// A head, its field count, a trailer section, a chunk-size line or the
    /// chunk extensions of one message exceed the connection's
    /// [`Limits`].
    TooLarge,
    /// The peer closed the connection in the middle of a message, or after
    /// a `1xx` response without the final one.
    Truncated,
    /// The peer closed the connection after the client's request and before
    /// any byte of a response; empty lines, which precede a message
    /// harmlessly, do not count. The request may be retried on a new
    /// connection when it is idempotent (RFC 9110 Section 9.2.2), as on a
    /// pooled connection that the server closed while idle.
    NoResponse,
    /// A message the protocol state does not allow: bytes that answer no
    /// request, a `101` response that selects no offered protocol, or an
    /// event out of order.
    Unexpected,
}

impl RemoteProtocolError {
    /// The class of failure.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Status a server can use when rejecting this input, ready for
    /// [`Response::new`].
    #[must_use]
    pub const fn suggested_status_code(&self) -> Option<StatusCode> {
        self.suggested_status_code
    }
}

impl fmt::Display for RemoteProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl StdError for RemoteProtocolError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_shows_bytes_as_byte_strings_escaped_once() {
        let mut request = Request::new(
            Method::GET,
            "/a b\"\\",
            Headers::from([("X-Quote", "say \"hi\"\tnow")]),
        );
        request.method = Method::from_bytes(b"M-SEARCH").unwrap();
        let data = Data {
            data: b"\xff\r\n",
            chunk_start: true,
            chunk_end: false,
        };

        assert_eq!(
            format!("{request:?}"),
            r#"Request { method: Method(b"M-SEARCH"), target: b"/a b\"\\", headers: [(b"X-Quote", b"say \"hi\"\tnow")], http_version: Http11, content_length: None }"#
        );
        assert_eq!(
            format!("{data:?}"),
            r#"Data { data: b"\xff\r\n", chunk_start: true, chunk_end: false }"#
        );
        assert_eq!(
            format!("{:?}", DataPrefix::chunk_size(300)),
            r#"DataPrefix(b"12c\r\n")"#
        );
    }

    #[test]
    fn debug_shows_response_and_switch_bytes_as_byte_strings() {
        let mut response = Response::new(StatusCode::OK, Headers::new());
        response.reason = b"Fine \"\xff\"".to_vec();
        let switched = ProtocolSwitched {
            trailing_data: b"\x00next",
            eof: true,
        };

        assert_eq!(
            format!("{response:?}"),
            r#"Response { status: StatusCode(200), reason: b"Fine \"\xff\"", headers: [], http_version: Http11, content_length: None }"#
        );
        assert_eq!(
            format!("{switched:?}"),
            r#"ProtocolSwitched { trailing_data: b"\x00next", eof: true }"#
        );
    }
}
