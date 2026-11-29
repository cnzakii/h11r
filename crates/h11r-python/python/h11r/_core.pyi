from collections.abc import Iterable, Iterator, Sequence
from typing import (
    ClassVar,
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

@final
class Role:
    """An HTTP actor role.

    Attributes:
        CLIENT (Role): The actor that sends requests and receives responses.
        SERVER (Role): The actor that receives requests and sends responses.
    """

    CLIENT: ClassVar[Role]
    SERVER: ClassVar[Role]
    @property
    def name(self) -> str:
        """The member name, such as `"SERVER"`."""

@final
class State:
    """An observable HTTP/1 actor lifecycle state.

    Attributes:
        IDLE (State): No message has started.
        SEND_RESPONSE (State): The server can send informational or final responses.
        SEND_BODY (State): The actor can send or receive body data and message end.
        DONE (State): The actor completed its message for the current cycle.
        MIGHT_SWITCH_PROTOCOL (State): The request ended while a switch decision is pending.
        SWITCHED_PROTOCOL (State): HTTP processing ended after a successful switch.
        MUST_CLOSE (State): The actor completed its message but reuse is forbidden.
        CLOSED (State): The actor closed its transport side.
        ERROR (State): A protocol error permanently poisoned the actor.
    """

    IDLE: ClassVar[State]
    SEND_RESPONSE: ClassVar[State]
    SEND_BODY: ClassVar[State]
    DONE: ClassVar[State]
    MIGHT_SWITCH_PROTOCOL: ClassVar[State]
    SWITCHED_PROTOCOL: ClassVar[State]
    MUST_CLOSE: ClassVar[State]
    CLOSED: ClassVar[State]
    ERROR: ClassVar[State]
    @property
    def name(self) -> str:
        """The member name, such as `"DONE"`."""

@final
class ReceiveStatus:
    """A non-event result returned by `Connection.next_event()`.

    Attributes:
        NEED_DATA (ReceiveStatus): Supply more peer bytes before polling again.
        PAUSED (ReceiveStatus): Complete the active cycle or hand off a switched protocol before
            polling HTTP again.
    """

    NEED_DATA: ClassVar[ReceiveStatus]
    PAUSED: ClassVar[ReceiveStatus]
    @property
    def name(self) -> str:
        """The member name, such as `"NEED_DATA"`."""

class ProtocolError(Exception):
    """Base HTTP/1 protocol error."""

class LocalProtocolError(ProtocolError):
    """The caller attempted an invalid local HTTP operation."""

class RemoteProtocolError(ProtocolError):
    """The peer sent invalid HTTP or exceeded an inbound limit.

    Attributes:
        suggested_status_code (int | None): A suitable HTTP response status, when one is known.
    """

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
    def __getitem__(self, index: SupportsIndex) -> tuple[bytes, bytes]: ...
    @overload
    def __getitem__(self, index: slice) -> tuple[tuple[bytes, bytes], ...]: ...
    def __iter__(self) -> Iterator[tuple[bytes, bytes]]: ...
    def __eq__(self, other: object) -> bool: ...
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
        http_version (bytes): Peer HTTP version bytes.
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
    def http_version(self) -> bytes:
        """The peer HTTP version as bytes."""

@final
class InformationalResponse:
    """A non-final `1xx` response head.

    Construct one as
    `InformationalResponse(status_code, headers=None, *, reason=None, http_version=None)`.

    Attributes:
        status_code (int): Informational status code.
        reason (bytes): Reason-phrase bytes.
        headers (Headers): Ordered header fields.
        http_version (bytes): Peer HTTP version bytes.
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
    def http_version(self) -> bytes:
        """The peer HTTP version as bytes."""

@final
class Response:
    """A final response head.

    Construct one as
    `Response(status_code, headers=None, *, reason=None, http_version=None)`.

    Attributes:
        status_code (int): Final status code.
        reason (bytes): Reason-phrase bytes.
        headers (Headers): Ordered header fields.
        http_version (bytes): Peer HTTP version bytes.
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
    def http_version(self) -> bytes:
        """The peer HTTP version as bytes."""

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
    """Clean transport EOF from the peer."""
    def __init__(self) -> None: ...

_Event: TypeAlias = (
    Request | InformationalResponse | Response | Data | EndOfMessage | ConnectionClosed
)

@final
class Connection:
    """A Sans-I/O HTTP/1 connection.

    Supply transport bytes with `receive_data()`, poll semantic events with
    `next_event()`, and write bytes returned by the send methods. Client and
    server state are tracked together regardless of the local role.

    Construct a connection as:

    ```text
    Connection(
        role,
        *,
        max_head_bytes=65536,
        max_header_count=100,
        lenient=False,
    )
    ```

    `role` selects the local client or server endpoint. `max_head_bytes`
    defaults to 65,536 and limits each inbound head or trailer section, each
    chunk-size line, and the total chunk-extension bytes of one message.
    `max_header_count` defaults to 100 and limits each inbound head or trailer
    section's field count.

    Attributes:
        local_state (State): The local protocol actor's lifecycle state.
        peer_state (State): The peer protocol actor's lifecycle state.
        peer_http_version (bytes | None): The most recently parsed peer HTTP
            version, if any.
        keep_alive (bool): Whether HTTP may continue on this connection after the
            current exchange. It becomes false once either actor requires
            closure, closes, fails, or switches protocols.
        client_is_waiting_for_100_continue (bool): Whether the client is waiting
            for `100 Continue`.
        trailing_data (tuple[bytes, bool]): Bytes retained beyond the HTTP
            boundary and whether transport EOF was received.
        buffered_nbytes (int): How many received bytes are held but not yet
            parsed.

    By default the connection is as strict as RFC 9110 and RFC 9112 allow.
    `lenient=True` changes only how a `Role.CLIENT` connection parses the
    response heads it receives; a server connection behaves the same either
    way, because requests are never parsed leniently. A lenient client accepts
    what mainstream clients tolerate: invalid field lines are dropped, and
    whitespace before a field's colon or between status-line elements is
    accepted. A connection that drops a field line is not reused, since the
    line may have framed the message.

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
    ) -> Connection: ...
    def receive_data(self, data: _Buffer) -> None:
        """Append bytes received from the peer; empty bytes mark EOF.

        A `bytes` object that falls wholly within a message body is not
        copied: it becomes the `data` of its own `Data` event. Other buffers
        are copied once into such a `bytes` object.

        Args:
            data (bytes | bytearray | memoryview): Bytes read from the transport.

        Raises:
            TypeError: If `data` does not implement the buffer protocol.
            LocalProtocolError: If non-empty data follows EOF.
        """
    def next_event(self) -> _Event | ReceiveStatus:
        """Return the next peer event or a receive status.

        Returns:
            event_or_status (Request | InformationalResponse | Response | Data | EndOfMessage | ConnectionClosed | ReceiveStatus):
                A protocol event, `ReceiveStatus.NEED_DATA` when more transport
                bytes are required, or `ReceiveStatus.PAUSED` at a cycle or
                switch boundary.

        Raises:
            RemoteProtocolError: If peer bytes violate HTTP syntax, framing,
                configured limits, or protocol state.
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
                invalid. The connection is unchanged after this error.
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
            reason (str | bytes | bytearray | memoryview | None): Optional ASCII
                reason phrase.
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
            reason (str | bytes | bytearray | memoryview | None): Optional ASCII
                reason phrase.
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
    def start_next_cycle(self) -> None:
        """Reset a completed reusable exchange.

        Raises:
            LocalProtocolError: If either actor is incomplete, reuse is disabled,
                or a protocol switch is pending.
        """
    def close(self) -> None:
        """Mark the local protocol actor as closed.

        Raises:
            LocalProtocolError: If closing is invalid in the current local state.
        """
    @property
    def local_state(self) -> State:
        """The local protocol actor's lifecycle state."""
    @property
    def peer_state(self) -> State:
        """The peer protocol actor's lifecycle state."""
    @property
    def peer_http_version(self) -> bytes | None:
        """The most recently parsed peer HTTP version, if any."""
    @property
    def keep_alive(self) -> bool:
        """Whether HTTP may continue on this connection after the current exchange."""
    @property
    def client_is_waiting_for_100_continue(self) -> bool:
        """Whether the client is waiting for `100 Continue`."""
    @property
    def trailing_data(self) -> tuple[bytes, bool]:
        """Buffered bytes beyond HTTP plus whether EOF was received."""
    @property
    def buffered_nbytes(self) -> int:
        """How many received bytes are held but not yet parsed."""

__all__ = [
    "Connection",
    "ConnectionClosed",
    "Data",
    "EndOfMessage",
    "Headers",
    "InformationalResponse",
    "LocalProtocolError",
    "ProtocolError",
    "ReceiveStatus",
    "RemoteProtocolError",
    "Request",
    "Response",
    "Role",
    "State",
    "__version__",
]
