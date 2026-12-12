import enum
from collections.abc import Iterable, Iterator, Sequence
from typing import (
    ClassVar,
    Final,
    Literal,
    Protocol,
    SupportsIndex,
    TypeAlias,
    TypeVar,
    final,
    overload,
)

__version__: str

class _ByteSized(Protocol):
    @property
    def nbytes(self) -> int: ...

_Buffer: TypeAlias = bytes | bytearray | memoryview
_DataT = TypeVar("_DataT", bound=_Buffer | _ByteSized)
_HeaderInput: TypeAlias = Headers | Iterable[tuple[_Buffer | str, _Buffer | str]]
_T = TypeVar("_T")
_HttpVersion: TypeAlias = Literal[b"1.0", b"1.1"]

class Role(enum.Enum):
    """An HTTP actor role.

    Attributes:
        CLIENT (Role): The actor that sends requests and receives responses.
        SERVER (Role): The actor that receives requests and sends responses.
    """

    CLIENT = 1
    SERVER = 2

class State(enum.Enum):
    """An observable HTTP/1 actor lifecycle state.

    The states are a diagnostic view, for logs, assertions and tests. Events,
    the two waits and `Connection.keep_alive` are enough to drive a
    connection.

    Attributes:
        IDLE (State): No message has started. Both actors return here as soon
            as an exchange completes on a connection that persists.
        SEND_RESPONSE (State): The server can send informational or final responses.
        SEND_BODY (State): The actor can send or receive body data and message end.
        DONE (State): The actor completed its message while the other has not.
        MIGHT_SWITCH_PROTOCOL (State): The request ended while a switch decision is pending.
        SWITCHED_PROTOCOL (State): HTTP processing ended after a successful switch.
        MUST_CLOSE (State): The actor completed its message but reuse is forbidden.
        CLOSED (State): The actor closed its transport side.
        ERROR (State): A protocol error permanently poisoned the actor.
    """

    IDLE = 1
    SEND_RESPONSE = 2
    SEND_BODY = 3
    DONE = 4
    MIGHT_SWITCH_PROTOCOL = 5
    SWITCHED_PROTOCOL = 6
    MUST_CLOSE = 7
    CLOSED = 8
    ERROR = 9

class ReceiveStatus(enum.Enum):
    """A wait returned by `Connection.next_event()`: there is no event yet,
    and the member says why. A wait may be returned any number of times.

    The members are also exported as `h11r.NEED_DATA` and
    `h11r.NEED_RESPONSE`.

    Attributes:
        NEED_DATA (ReceiveStatus): More peer bytes are needed. Read the
            transport, pass the bytes to `Connection.receive_data()`, and
            poll again.
        NEED_RESPONSE (ReceiveStatus): The request is complete and the server
            still owes its response. Finish sending it before polling again,
            without reading the transport. Either a pipelined request is
            already buffered, which is delivered once the response has ended,
            or the request proposed an Upgrade or CONNECT switch, which the
            response accepts or declines. A client never receives this.
    """

    NEED_DATA = 1
    NEED_RESPONSE = 2

class ErrorKind(enum.Enum):
    """The class of a `RemoteProtocolError`, for a caller that acts on the
    failure rather than reports it.

    A server's `suggested_status_code` follows the kind: 400 for most, 414
    or 431 for an oversized head, and 501 for `UNSUPPORTED`. A client gets
    none. More members may be added.

    Attributes:
        MALFORMED (ErrorKind): Invalid syntax: a start line, field, request
            target or Host field that breaks the HTTP grammar.
        FRAMING (ErrorKind): The message length cannot be determined safely:
            invalid or conflicting `Content-Length` and `Transfer-Encoding`,
            content on a request that cannot carry it, or invalid chunked
            framing (RFC 9112 Sections 6 and 7).
        UNSUPPORTED (ErrorKind): A request uses a transfer coding other than
            chunked, which h11r does not decode (RFC 9112 Section 6.1).
        TOO_LARGE (ErrorKind): A head, its field count, a trailer section, a
            chunk-size line or the chunk extensions of one message exceed the
            connection's `max_head_bytes` or `max_header_count`.
        TRUNCATED (ErrorKind): The peer closed the connection in the middle
            of a message, or after a `1xx` response without the final one.
        NO_RESPONSE (ErrorKind): The peer closed the connection after the
            client's request and before any byte of a response; empty lines,
            which precede a message harmlessly, do not count. The request may
            be retried on a new connection when it is idempotent (RFC 9110
            Section 9.2.2), as on a pooled connection that the server closed
            while idle.
        UNEXPECTED (ErrorKind): A message the protocol state does not allow:
            bytes that answer no request, a `101` response that selects no
            offered protocol, or an event out of order.
    """

    MALFORMED = 1
    FRAMING = 2
    UNSUPPORTED = 3
    TOO_LARGE = 4
    TRUNCATED = 5
    NO_RESPONSE = 6
    UNEXPECTED = 7

NEED_DATA: Final[ReceiveStatus]
"""`ReceiveStatus.NEED_DATA`, the same object: more peer bytes are needed."""

NEED_RESPONSE: Final[ReceiveStatus]
"""`ReceiveStatus.NEED_RESPONSE`, the same object: the server still owes its
response."""

class ProtocolError(Exception):
    """Base HTTP/1 protocol error."""

class LocalProtocolError(ProtocolError):
    """The caller attempted an invalid local HTTP operation."""

class RemoteProtocolError(ProtocolError):
    """The peer sent invalid HTTP or exceeded an inbound limit.

    Attributes:
        kind (ErrorKind | None): The class of failure. It is `None` only on
            an instance that the caller constructs.
        suggested_status_code (int | None): A suitable HTTP response status
            for a server to send, when one is known. A client gets `None`.
    """

    kind: ErrorKind | None
    suggested_status_code: int | None

@final
class Headers(Sequence[tuple[bytes, bytes]]):
    """Ordered header or trailer fields that behave like a tuple of
    `(name, value)` byte pairs.

    Parsed fields stay in one Rust buffer until Python reads them: `get()` and
    `get_all()` look up names without building the pairs, and iteration,
    indexing, and comparison build them once. Construct one as
    `Headers(fields=None)` from `(name, value)` pairs to reuse fields across
    sends without converting or checking them again; it compares equal to a
    tuple of the same byte pairs.
    """
    def __new__(cls, fields: _HeaderInput | None = None) -> Headers: ...
    @overload
    def get(self, name: _Buffer | str) -> bytes | None:
        """Return the first value of the field named `name`, or `default`.

        Field names match case-insensitively.

        Args:
            name (str | bytes | bytearray | memoryview): The field name.
            default (object): The result when no field matches.

        Returns:
            value (bytes | object): The first matching value, or `default`.
        """
    @overload
    def get(self, name: _Buffer | str, default: _T) -> bytes | _T: ...
    def get_all(self, name: _Buffer | str) -> tuple[bytes, ...]:
        """Return the values of every field named `name`, in order.

        Field names match case-insensitively.

        Args:
            name (str | bytes | bytearray | memoryview): The field name.

        Returns:
            values (tuple[bytes, ...]): The matching values.
        """
    def __len__(self) -> int: ...
    def index(
        self, pair: object, start: SupportsIndex = 0, stop: SupportsIndex = ..., /
    ) -> int:
        """Return the index of the first `(name, value)` pair equal to `pair`,
        searching `[start:stop]` as `tuple.index()` does.

        Raises:
            ValueError: If no pair is equal to `pair`.
        """
    def count(self, pair: object, /) -> int:
        """Return how many `(name, value)` pairs are equal to `pair`."""
    @overload
    def __getitem__(self, index: SupportsIndex, /) -> tuple[bytes, bytes]: ...
    @overload
    def __getitem__(self, index: slice, /) -> tuple[tuple[bytes, bytes], ...]: ...
    def __iter__(self) -> Iterator[tuple[bytes, bytes]]: ...
    def __eq__(self, other: object, /) -> bool: ...
    def __hash__(self) -> int: ...

@final
class Request:
    """A request head.

    `Connection.next_event()` returns parsed requests. Construct one directly,
    for example to compare it with a received event, as
    `Request(method, target, headers, *, http_version=None)`.

    Attributes:
        method (bytes): Case-sensitive method bytes.
        target (bytes): Request-target bytes from the HTTP request line. See RFC 9112
            Section 3.2.
        headers (Headers): Ordered header fields.
        http_version (bytes): The HTTP version, `b"1.1"` or `b"1.0"`.
        content_length (int | None): The length in bytes of the body that
            follows a received request, known before it is read: its
            `Content-Length`, or 0 when it has neither `Content-Length` nor
            `Transfer-Encoding` (RFC 9112 Section 6.3). `None` when the body
            is chunked, and on a request constructed by the caller. Equality
            does not compare it, since it follows from the other fields.
    """

    __match_args__: ClassVar[tuple[str, str, str]] = ("method", "target", "headers")
    def __new__(
        cls,
        method: _Buffer | str,
        target: _Buffer | str,
        headers: _HeaderInput,
        *,
        http_version: _Buffer | str | None = None,
    ) -> Request: ...
    @property
    def method(self) -> bytes:
        """The case-sensitive request method as bytes."""
    @property
    def target(self) -> bytes:
        """The request target as bytes."""
    @property
    def headers(self) -> Headers:
        """Ordered header fields."""
    @property
    def http_version(self) -> _HttpVersion:
        """The HTTP version, `b"1.1"` or `b"1.0"`."""
    @property
    def content_length(self) -> int | None:
        """The length of the body that follows, when known before it is read."""

@final
class InformationalResponse:
    """A non-final `1xx` response head.

    Construct one as
    `InformationalResponse(status_code, headers=None, *, reason=None, http_version=None)`.
    A `reason` of `None` selects the registered phrase of the status, as
    `send_informational_response()` does.

    Attributes:
        status_code (int): Informational status code.
        reason (bytes): Reason-phrase bytes.
        headers (Headers): Ordered header fields.
        http_version (bytes): The HTTP version, `b"1.1"` or `b"1.0"`.
        content_length (int | None): 0 on a received response, which has no
            body; `None` on one constructed by the caller.
    """

    __match_args__: ClassVar[tuple[str, str]] = ("status_code", "headers")
    def __new__(
        cls,
        status_code: int,
        headers: _HeaderInput | None = None,
        *,
        reason: _Buffer | str | None = None,
        http_version: _Buffer | str | None = None,
    ) -> InformationalResponse: ...
    @property
    def status_code(self) -> int:
        """The status code."""
    @property
    def reason(self) -> bytes:
        """The reason phrase as bytes."""
    @property
    def headers(self) -> Headers:
        """Ordered header fields."""
    @property
    def http_version(self) -> _HttpVersion:
        """The HTTP version, `b"1.1"` or `b"1.0"`."""
    @property
    def content_length(self) -> int | None:
        """The length of the body that follows, when known before it is read."""

@final
class Response:
    """A final response head.

    Construct one as
    `Response(status_code, headers=None, *, reason=None, http_version=None)`.
    A `reason` of `None` selects the registered phrase of the status, as
    `send_response()` does.

    Attributes:
        status_code (int): Final status code. A received response may carry
            600 through 999, which RFC 9110 Section 15 says to process as a
            server error; a constructed or sent one is 200 through 599.
        reason (bytes): Reason-phrase bytes.
        headers (Headers): Ordered header fields.
        http_version (bytes): The HTTP version, `b"1.1"` or `b"1.0"`.
        content_length (int | None): The length in bytes of the body that
            follows a received response, known before it is read: its
            `Content-Length`, or 0 when it has no body, as for a 204 or 304
            response, a response to HEAD and a 2xx response to CONNECT (RFC
            9112 Section 6.3). `None` when the body is chunked or ends when
            the connection closes, and on a response constructed by the
            caller. Equality does not compare it, since it follows from the
            other fields and the request.
    """

    __match_args__: ClassVar[tuple[str, str]] = ("status_code", "headers")
    def __new__(
        cls,
        status_code: int,
        headers: _HeaderInput | None = None,
        *,
        reason: _Buffer | str | None = None,
        http_version: _Buffer | str | None = None,
    ) -> Response: ...
    @property
    def status_code(self) -> int:
        """The status code."""
    @property
    def reason(self) -> bytes:
        """The reason phrase as bytes."""
    @property
    def headers(self) -> Headers:
        """Ordered header fields."""
    @property
    def http_version(self) -> _HttpVersion:
        """The HTTP version, `b"1.1"` or `b"1.0"`."""
    @property
    def content_length(self) -> int | None:
        """The length of the body that follows, when known before it is read."""

@final
class Data:
    """A decoded piece of message body.

    `chunk_start` and `chunk_end` preserve HTTP chunk boundaries when the peer
    used chunked transfer coding. Construct one as
    `Data(data, *, chunk_start=False, chunk_end=False)`.

    Attributes:
        data (bytes): Decoded body bytes.
        chunk_start (bool): Whether this data begins an HTTP chunk.
        chunk_end (bool): Whether this data ends an HTTP chunk.
    """

    __match_args__: ClassVar[tuple[str]] = ("data",)
    def __new__(
        cls, data: _Buffer, *, chunk_start: bool = False, chunk_end: bool = False
    ) -> Data: ...
    @property
    def data(self) -> bytes:
        """The decoded body bytes."""
    @property
    def chunk_start(self) -> bool:
        """Whether this data begins an HTTP chunk."""
    @property
    def chunk_end(self) -> bool:
        """Whether this data ends an HTTP chunk."""

@final
class EndOfMessage:
    """The end of one HTTP message, optionally carrying trailer fields.

    `EndOfMessage()` creates an event without trailers. Pass an iterable of
    `(name, value)` pairs to construct one with trailers.

    Attributes:
        trailers (Headers): Ordered trailer fields.
    """

    __match_args__: ClassVar[tuple[str]] = ("trailers",)
    def __new__(cls, trailers: _HeaderInput | None = None) -> EndOfMessage: ...
    @property
    def trailers(self) -> Headers:
        """Ordered trailer fields."""

@final
class ConnectionClosed:
    """Clean transport EOF from the peer. HTTP input is over."""
    def __init__(self) -> None: ...

@final
class ProtocolSwitched:
    """The point where HTTP ended and another protocol took the connection.

    A client receives it after a `101` response, or after a `2xx` response to
    CONNECT. A server receives it on the first poll after it sent one and the
    request is complete. A CONNECT tunnel replaces the response content (RFC
    9110 Section 9.3.6) and a `101` is not a final response, so no
    `EndOfMessage` precedes it for the response.

    HTTP input is over: the connection keeps none of these bytes and accepts
    no more, and the caller owns the transport from here. Construct one as
    `ProtocolSwitched(trailing_data, *, eof=False)`.

    Attributes:
        trailing_data (bytes): Bytes received after the HTTP boundary, which
            belong to the next protocol.
        eof (bool): Whether transport EOF was already received.
    """

    __match_args__: ClassVar[tuple[str, str]] = ("trailing_data", "eof")
    def __new__(
        cls, trailing_data: _Buffer, *, eof: bool = False
    ) -> ProtocolSwitched: ...
    @property
    def trailing_data(self) -> bytes:
        """The bytes that belong to the next protocol."""
    @property
    def eof(self) -> bool:
        """Whether transport EOF was already received."""

Event: TypeAlias = (
    Request
    | InformationalResponse
    | Response
    | Data
    | EndOfMessage
    | ConnectionClosed
    | ProtocolSwitched
)
"""Any event that `Connection.next_event()` returns, as opposed to a wait.

A union of the event classes, usable in annotations and with `isinstance()`:
`isinstance(event, h11r.Event)` is false for `NEED_DATA` and `NEED_RESPONSE`.
"""

@final
class Connection:
    """A Sans-I/O HTTP/1 connection.

    Supply transport bytes with `receive_data()`, poll semantic events with
    `next_event()`, and write bytes returned by the send methods. Client and
    server state are tracked together regardless of the local role.

    `next_event()` returns one of three things. An event happened once and
    carries data; each is returned once. A wait, `NEED_DATA` or
    `NEED_RESPONSE`, says why there is no event yet and may repeat. And HTTP
    input ends: after `ConnectionClosed` or `ProtocolSwitched` has been
    returned, or `next_event()` has raised `RemoteProtocolError`, both
    `next_event()` and `receive_data()` raise `LocalProtocolError`.

    A completed exchange needs no reset. When the second of the two messages
    ends and `keep_alive` is true, the next cycle has already started: a
    client may send its next request, and a server reads the next one.

    Construct a connection as:

    ```text
    Connection(
        role,
        *,
        max_head_bytes=65536,
        max_header_count=100,
        lenient=False,
        transfer_encoding_overrides_content_length=False,
    )
    ```

    `role` selects the local client or server endpoint. `max_head_bytes`
    defaults to 65,536 and limits each inbound head or trailer section, each
    chunk-size line, and the total chunk-extension bytes of one message.
    `max_header_count` defaults to 100 and limits each inbound head or trailer
    section's field count.

    Attributes:
        local_state (State): The local protocol actor's lifecycle state, a
            diagnostic view: events, the two waits and `keep_alive` drive a
            connection. Both states are `State.IDLE` again as soon as an
            exchange completes on a connection that persists.
        peer_state (State): The peer protocol actor's lifecycle state, a
            diagnostic view like `local_state`.
        peer_http_version (bytes | None): The most recently parsed peer HTTP
            version, if any.
        keep_alive (bool): Whether HTTP may continue on this connection after the
            current exchange. It becomes false once either actor requires
            closure, closes, fails, or switches protocols, once the peer's
            EOF leaves no further message to read, and once a client receives
            bytes that answer no request. It never becomes true again. A
            final response carries `Connection: close` exactly when it is
            false; close the transport after an exchange that ends with it
            false.
        client_is_waiting_for_100_continue (bool): Whether the client is waiting
            for `100 Continue`.
        buffered_nbytes (int): How many received bytes are held but not yet
            returned in events.

    By default the connection is as strict as RFC 9110 and RFC 9112 allow.
    `lenient=True` changes only how a `Role.CLIENT` connection parses the
    responses it receives; a server connection behaves the same either way,
    because requests are never parsed leniently. A lenient client accepts
    what mainstream clients tolerate where it cannot change framing: invalid
    field lines are dropped, whitespace before a field's colon or between
    status-line elements is accepted, and so are spaces and tabs ending a
    chunk-size line, such as `5 \r\n`. A connection that drops a field line
    is not reused, since the line may have framed the message.

    `transfer_encoding_overrides_content_length=True`, independent of
    `lenient`, accepts a response with both `Transfer-Encoding` and
    `Content-Length`, which RFC 9112 Section 6.3 says "ought to be handled as
    an error" and which fails by default. `Transfer-Encoding` frames the
    message and `Content-Length` is ignored, whatever its value, so
    `content_length` is `None` for chunked content; the field stays in
    `headers`. `keep_alive` becomes false: the message may be an attempt at
    response splitting, so the connection is not reused. An HTTP/1.0 response
    with `Transfer-Encoding` still fails, and a server connection behaves the
    same either way, because requests with both fields are always rejected.

    Raises:
        ValueError: If any inbound limit is zero.
    """
    def __new__(
        cls,
        role: Role,
        *,
        max_head_bytes: int = 65536,
        max_header_count: int = 100,
        lenient: bool = False,
        transfer_encoding_overrides_content_length: bool = False,
    ) -> Connection: ...
    def receive_data(self, data: _Buffer) -> None:
        """Append bytes received from the peer; empty bytes mark EOF.

        A `bytes` object that falls wholly within a message body is not
        copied: it becomes the `data` of its own `Data` event. Other buffers
        are copied once into such a `bytes` object.

        A server discards bytes that follow a request ending the connection,
        such as one with `Connection: close` (RFC 9112 Section 9.6). A client
        discards empty lines received while no response is due; any other
        bytes received then make `keep_alive` false at once, and the next
        `next_event()` raises `RemoteProtocolError` (RFC 9112 Section 9.2).

        Args:
            data (bytes | bytearray | memoryview): Bytes read from the transport.

        Raises:
            TypeError: If `data` does not implement the buffer protocol.
            LocalProtocolError: If non-empty data follows EOF, or if HTTP
                input is over: `next_event()` has returned `ConnectionClosed`
                or `ProtocolSwitched`, or raised `RemoteProtocolError`. The
                connection is unchanged after this error.
        """
    def next_event(self) -> Event | ReceiveStatus:
        """Return the next peer event, or the reason there is none yet.

        Each event is returned once. When the event is the `EndOfMessage`
        that completes an exchange whose local message is already complete,
        and `keep_alive` is true, the next cycle has started by the time this
        returns.

        Returns:
            event_or_wait (Request | InformationalResponse | Response | Data | EndOfMessage | ConnectionClosed | ProtocolSwitched | ReceiveStatus):
                A protocol event, `NEED_DATA` when more transport bytes are
                required, or `NEED_RESPONSE` when the server must finish its
                response first.

        Raises:
            RemoteProtocolError: If peer bytes violate HTTP syntax, framing,
                configured limits, or protocol state, including bytes other
                than empty lines that reach a client with no response due,
                or if the peer closed mid-message or before answering; its
                `kind` says which. The connection has failed.
            LocalProtocolError: If HTTP input is over: this method has
                returned `ConnectionClosed` or `ProtocolSwitched`, or raised
                `RemoteProtocolError`. The connection is unchanged after this
                error.
        """
    def send_request(
        self,
        method: _Buffer | str,
        target: _Buffer | str,
        headers: _HeaderInput,
        *,
        http_version: _Buffer | str | None = None,
    ) -> bytes:
        """Serialize a request head.

        Args:
            method (str | bytes | bytearray | memoryview): Case-sensitive ASCII
                HTTP method.
            target (str | bytes | bytearray | memoryview): ASCII request target.
                See RFC 9112 Section 3.2.
            headers (Iterable): `(name, value)` pairs. Each item accepts ASCII
                `str`, `bytes`, `bytearray`, or `memoryview`.
            http_version (str | bytes | bytearray | memoryview | None): `b"1.1"`
                (default) or `b"1.0"`.

        Returns:
            wire_bytes (bytes): Bytes for the caller to write to the transport.

        Raises:
            TypeError: If a header is not a two-item tuple or an input is not
                text or a buffer.
            ValueError: If text is non-ASCII, the method is invalid, or the HTTP
                version is unsupported.
            LocalProtocolError: If the head, body framing, or current state is
                invalid, or if EOF was received: a server that closed answers
                no request. The connection is unchanged after this error.
        """
    def send_informational_response(
        self,
        status_code: int,
        headers: _HeaderInput | None = None,
        *,
        reason: _Buffer | str | None = None,
        http_version: _Buffer | str | None = None,
    ) -> bytes:
        """Serialize an informational response head.

        Args:
            status_code (int): A status in the range 100 through 199.
            headers (Iterable | None): Optional `(name, value)` pairs. Each item
                accepts ASCII `str`, `bytes`, `bytearray`, or `memoryview`.
            reason (str | bytes | bytearray | memoryview | None): The ASCII
                reason phrase. `None` (default) sends the phrase registered
                for the status, such as `Continue` for 100, or none for an
                unregistered status; an explicit empty value sends none.
            http_version (str | bytes | bytearray | memoryview | None): `b"1.1"`
                (default) or `b"1.0"`.

        Returns:
            wire_bytes (bytes): Bytes for the caller to write to the transport.

        Raises:
            TypeError: If a header is not a two-item tuple or an input is not
                text or a buffer.
            ValueError: If the status, text, or HTTP version is invalid.
            LocalProtocolError: If the response or current state is invalid.
        """
    def send_response(
        self,
        status_code: int,
        headers: _HeaderInput | None = None,
        *,
        reason: _Buffer | str | None = None,
        http_version: _Buffer | str | None = None,
    ) -> bytes:
        """Serialize a final response head.

        Args:
            status_code (int): A status in the range 200 through 599.
            headers (Iterable | None): Optional `(name, value)` pairs. Each item
                accepts ASCII `str`, `bytes`, `bytearray`, or `memoryview`.
            reason (str | bytes | bytearray | memoryview | None): The ASCII
                reason phrase. `None` (default) sends the phrase registered
                for the status, such as `OK` for 200, or none for an
                unregistered status; an explicit empty value sends none.
            http_version (str | bytes | bytearray | memoryview | None): `b"1.1"`
                (default) or `b"1.0"`.

        Returns:
            wire_bytes (bytes): Bytes for the caller to write to the transport.

        Raises:
            TypeError: If a header is not a two-item tuple or an input is not
                text or a buffer.
            ValueError: If the status, text, or HTTP version is invalid.
            LocalProtocolError: If the response, body framing, or current state
                is invalid. The connection is unchanged after this error.
        """
    def send_data(self, data: _Buffer) -> bytes:
        """Serialize body data into one bytes object.

        Args:
            data (bytes | bytearray | memoryview): Body bytes.

        Returns:
            wire_bytes (bytes): Framed bytes for the caller to write to the
                transport.

        Raises:
            TypeError: If `data` does not implement the buffer protocol.
            LocalProtocolError: If body data is forbidden or violates framing.
        """
    def send_data_parts(self, data: _DataT) -> tuple[bytes, _DataT, bytes]:
        """Return `(prefix, original_object, suffix)` without copying body bytes.

        Contiguous buffers use their byte length. Other objects must expose
        `nbytes` as the exact number of body bytes represented by the object.

        Write the prefix, exactly the determined number of body bytes, and the
        suffix in order. After a partial body write, resume until the body and
        suffix are complete or discard the connection.

        Args:
            data (object): A contiguous buffer or an object with an integer
                `nbytes` property.

        Returns:
            parts (tuple[bytes, object, bytes]): Framing prefix, the identical
                input object, and framing suffix.

        Raises:
            TypeError: If `data` is neither a buffer nor byte-sized, or if
                `nbytes` is not an integer.
            ValueError: If the buffer is not contiguous.
            OverflowError: If `nbytes` is negative or does not fit in the
                platform's address size.
            LocalProtocolError: If body data is forbidden or violates framing.
        """
    def end_of_message(self, trailers: _HeaderInput | None = None) -> bytes:
        """Finish the current message and return its terminating framing.

        When this completes an exchange whose peer message is already
        complete, and `keep_alive` is true, the next cycle has started by the
        time this returns: a server's next `next_event()` reads a request
        that was pipelined.

        Core fields that require header-time processing are rejected in
        trailers. Extension trailer fields remain the caller's responsibility.

        Args:
            trailers (Iterable | None): Optional `(name, value)` pairs. Each item
                accepts ASCII `str`, `bytes`, `bytearray`, or `memoryview`.

        Returns:
            wire_bytes (bytes): Message terminator bytes for the caller to write
                to the transport.

        Raises:
            TypeError: If a trailer is not a two-item tuple or an input is not
                text or a buffer.
            ValueError: If trailer text is non-ASCII.
            LocalProtocolError: If framing is incomplete or forbids trailers.
        """
    def close(self) -> None:
        """Mark the local protocol actor as closed.

        Raises:
            LocalProtocolError: If closing is invalid in the current local state.
        """
    @property
    def local_state(self) -> State:
        """The local protocol actor's lifecycle state, a diagnostic view."""
    @property
    def peer_state(self) -> State:
        """The peer protocol actor's lifecycle state, a diagnostic view."""
    @property
    def peer_http_version(self) -> _HttpVersion | None:
        """The most recently parsed peer HTTP version, if any."""
    @property
    def keep_alive(self) -> bool:
        """Whether HTTP may continue on this connection after the current exchange."""
    @property
    def client_is_waiting_for_100_continue(self) -> bool:
        """Whether the client is waiting for `100 Continue`."""
    @property
    def buffered_nbytes(self) -> int:
        """How many received bytes are held but not yet returned in events."""

__all__ = [
    "NEED_DATA",
    "NEED_RESPONSE",
    "Connection",
    "ConnectionClosed",
    "Data",
    "EndOfMessage",
    "ErrorKind",
    "Event",
    "Headers",
    "InformationalResponse",
    "LocalProtocolError",
    "ProtocolError",
    "ProtocolSwitched",
    "ReceiveStatus",
    "RemoteProtocolError",
    "Request",
    "Response",
    "Role",
    "State",
    "__version__",
]
