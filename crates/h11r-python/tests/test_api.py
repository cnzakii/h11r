from __future__ import annotations

import copy
import enum
import pickle
import typing
from collections.abc import Sequence

import h11r
import pytest


@pytest.mark.parametrize(
    ("method", "target"),
    [
        pytest.param("GET", "/items?q=1", id="origin-form"),
        pytest.param("GET", "https://example.test/items", id="absolute-form"),
        pytest.param("CONNECT", "example.test:443", id="authority-form"),
        pytest.param("OPTIONS", "*", id="asterisk-form"),
    ],
)
def test_request_target_forms_cross_the_python_boundary(
    method: str, target: str
) -> None:
    # RFC 9112 Section 3.2 defines the four request-target forms. This verifies
    # that the Python/Rust boundary preserves each form as bytes.
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-3.2
    connection = h11r.Connection(h11r.Role.CLIENT)
    wire = connection.send_request(method, target, [("Host", "example.test")])
    assert wire.startswith(f"{method} {target} HTTP/1.1\r\n".encode())

    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(wire)
    request = server.next_event()
    assert isinstance(request, h11r.Request)
    assert request.target == target.encode()


@pytest.mark.parametrize("target", ["", "/bad target", b"/bad\x7f", b"/bad\xff"])
def test_request_target_rejects_bytes_outside_its_field_boundary(
    target: bytes | str,
) -> None:
    connection = h11r.Connection(h11r.Role.CLIENT)
    with pytest.raises(h11r.LocalProtocolError):
        connection.send_request("GET", target, [("Host", "example.test")])


def test_response_octets_and_folded_fields_cross_the_python_boundary() -> None:
    # RFC 9112 Sections 4 and 5.2 permit obs-text in reason-phrase and require
    # a user agent to replace response obs-fold with SP.
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-4
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-5.2
    connection = h11r.Connection(h11r.Role.CLIENT)
    connection.send_request("GET", "/", [("Host", "example.test")])
    connection.end_of_message()
    connection.receive_data(b"HTTP/1.1 200 OK\xff\r\nX-Test: one\r\n two\r\n\r\n")

    response = connection.next_event()
    assert isinstance(response, h11r.Response)
    assert response.reason == b"OK\xff"
    assert response.headers == ((b"X-Test", b"one two"),)


def test_request_framing_errors_keep_the_rfc_status_across_python() -> None:
    # RFC 9112 Section 6.1 recommends 501 for an unsupported request transfer
    # coding. The Python exception must retain that Rust protocol diagnosis.
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-6.1
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(
        b"POST / HTTP/1.1\r\nHost: example.test\r\n"
        b"Transfer-Encoding: gzip, chunked\r\n\r\n"
    )
    with pytest.raises(h11r.RemoteProtocolError) as raised:
        connection.next_event()
    assert (raised.value.kind, raised.value.suggested_status_code) == (
        h11r.ErrorKind.UNSUPPORTED,
        501,
    )


def test_python_text_and_buffer_inputs_preserve_http_octets() -> None:
    # RFC 9110 Section 5.5 permits obs-text in a field value. Python str is an
    # ASCII convenience input; bytes remain the lossless protocol form.
    # https://www.rfc-editor.org/rfc/rfc9110.html#section-5.5
    connection = h11r.Connection(h11r.Role.CLIENT)
    wire = connection.send_request(
        b"GET",
        memoryview(b"/"),
        (("Host", "example.test"), (b"X-Octet", b"\xff")),
    )
    assert b"X-Octet: \xff\r\n" in wire

    invalid_text = h11r.Connection(h11r.Role.CLIENT)
    with pytest.raises(ValueError, match="ASCII"):
        invalid_text.send_request("GET", "/", (("Host", "é.example"),))

    invalid_pair = h11r.Connection(h11r.Role.CLIENT)
    with pytest.raises(TypeError, match="2-tuple"):
        invalid_pair.send_request("GET", "/", [["Host", "example.test"]])
    with pytest.raises(TypeError, match="name and value"):
        invalid_pair.send_request("GET", "/", [("Host", "example.test", "extra")])


def test_receive_data_accepts_reused_receive_buffer() -> None:
    # The socket.recv_into() pattern reads into one reused bytearray and hands
    # the filled prefix over as a memoryview, without a bytes object per read.
    request = b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n"
    buffer = bytearray(16)
    connection = h11r.Connection(h11r.Role.SERVER)
    for start in range(0, len(request), len(buffer)):
        chunk = request[start : start + len(buffer)]
        buffer[: len(chunk)] = chunk
        connection.receive_data(memoryview(buffer)[: len(chunk)])

    request_event = connection.next_event()
    assert isinstance(request_event, h11r.Request)
    assert request_event.headers == ((b"Host", b"example.test"),)


def test_body_from_a_reused_receive_buffer_survives_the_next_read() -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 8\r\n\r\n")
    assert isinstance(connection.next_event(), h11r.Request)
    buffer = bytearray(b"abcd")

    connection.receive_data(memoryview(buffer))
    buffer[:] = b"efgh"
    connection.receive_data(memoryview(buffer))

    assert connection.next_event() == h11r.Data(b"abcd")
    assert connection.next_event() == h11r.Data(b"efgh")
    assert isinstance(connection.next_event(), h11r.EndOfMessage)


LENGTH_UPLOAD = (
    b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\n0123456789"
    b"GET /next HTTP/1.1\r\nHost: x\r\n\r\n"
)
CHUNKED_UPLOAD = (
    b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n"
    b"6;x=y\r\nabcdef\r\n4\r\nghij\r\n0\r\nDigest: ok\r\n\r\n"
)


def _summarize(event: object) -> object:
    if isinstance(event, h11r.Data):
        return ("data", event.data, event.chunk_start, event.chunk_end)
    if isinstance(event, h11r.EndOfMessage):
        return ("end", tuple(event.trailers))
    return type(event).__name__


def _drain(connection: h11r.Connection) -> list[object]:
    events = []
    while (event := connection.next_event()) not in (
        h11r.NEED_DATA,
        h11r.NEED_RESPONSE,
    ):
        events.append(event)
    return events


def _merge_data(events: list[object]) -> list[object]:
    """Joins adjacent Data within one chunk; their split is not meaningful."""
    merged: list[object] = []
    for event in events:
        last = merged[-1] if merged else None
        if (
            isinstance(event, tuple)
            and event[0] == "data"
            and isinstance(last, tuple)
            and last[0] == "data"
            and not last[3]
            and not event[2]
        ):
            merged[-1] = ("data", last[1] + event[1], last[2], event[3])
        else:
            merged.append(event)
    return merged


def _receive(parts: Sequence[bytes | bytearray], *, poll_each: bool) -> list[object]:
    """Feeds `parts`, polling after each one, or only until the head parses
    so that later body parts queue up before the final drain."""
    connection = h11r.Connection(h11r.Role.SERVER)
    events: list[object] = []
    for part in parts:
        connection.receive_data(part)
        if poll_each or not events:
            events += _drain(connection)
    summaries = [_summarize(event) for event in events + _drain(connection)]
    return _merge_data(summaries)


@pytest.mark.parametrize(
    "wire", [LENGTH_UPLOAD, CHUNKED_UPLOAD], ids=["length", "chunked"]
)
@pytest.mark.parametrize("poll_each", [True, False], ids=["poll-each", "poll-late"])
def test_held_body_bytes_match_copied_input_under_any_segmentation(
    wire: bytes, poll_each: bool
) -> None:
    # bytes may be held and handed back as Data.data; bytearray is always
    # copied. Both must yield the same events, in the same order.
    for size in range(1, len(wire) + 1):
        parts = [wire[start : start + size] for start in range(0, len(wire), size)]
        copied = _receive([bytearray(part) for part in parts], poll_each=poll_each)
        assert _receive(parts, poll_each=poll_each) == copied, size


def test_body_bytes_are_returned_without_copying() -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 8\r\n\r\n")
    assert isinstance(connection.next_event(), h11r.Request)

    first, second = b"abcd", b"efgh"
    connection.receive_data(first)
    connection.receive_data(second)
    assert connection.buffered_nbytes == 8
    events = _drain(connection)
    assert [type(event) for event in events] == [
        h11r.Data,
        h11r.Data,
        h11r.EndOfMessage,
    ]
    assert events[0].data is first
    assert events[1].data is second
    assert connection.buffered_nbytes == 0


def test_mutable_or_overlong_body_input_is_copied() -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\n")
    assert isinstance(connection.next_event(), h11r.Request)

    mutable = bytearray(b"ab")
    connection.receive_data(mutable)
    mutable[:] = b"zz"
    overlong = b"cdGET / HTTP/1.1\r\nHost: x\r\n\r\n"
    connection.receive_data(overlong)

    events = _drain(connection)
    # Neither input is observed after the call, so the later mutation does
    # not reach the body.
    assert _merge_data([_summarize(event) for event in events]) == [
        ("data", b"abcd", False, False),
        ("end", ()),
    ]
    assert connection.peer_state is h11r.State.DONE


def test_held_body_bytes_precede_bytes_buffered_after_them() -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\n")
    assert isinstance(connection.next_event(), h11r.Request)

    held = b"ab"
    connection.receive_data(held)
    connection.receive_data(b"cdGET /next HTTP/1.1\r\nHost: x\r\n\r\n")
    events = _drain(connection)
    assert [_summarize(event) for event in events] == [
        ("data", b"ab", False, False),
        ("data", b"cd", False, False),
        ("end", ()),
    ]
    assert events[0].data is held


def test_bytes_subclass_body_input_is_copied() -> None:
    class Tagged(bytes):
        pass

    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\n")
    assert isinstance(connection.next_event(), h11r.Request)
    connection.receive_data(Tagged(b"ab"))
    data = connection.next_event()
    assert isinstance(data, h11r.Data)
    assert type(data.data) is bytes


def test_held_body_bytes_precede_eof() -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\n")
    assert isinstance(connection.next_event(), h11r.Request)

    connection.receive_data(b"ab")
    connection.receive_data(b"")
    with pytest.raises(h11r.LocalProtocolError):
        connection.receive_data(b"cd")
    data = connection.next_event()
    assert isinstance(data, h11r.Data)
    assert data.data == b"ab"
    with pytest.raises(h11r.RemoteProtocolError, match="EOF"):
        connection.next_event()


@pytest.mark.parametrize("body", [b"abc", bytearray(b"abc")])
def test_received_body_keeps_the_connection_reusable_whether_held_or_copied(
    body: bytes | bytearray,
) -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\n")
    assert isinstance(connection.next_event(), h11r.Request)

    connection.receive_data(body)
    assert connection.buffered_nbytes == 3
    head = connection.send_response(204, ())
    assert b"close" not in head.lower()
    connection.end_of_message()
    assert connection.next_event() == h11r.Data(b"abc")
    assert isinstance(connection.next_event(), h11r.EndOfMessage)
    assert connection.local_state is connection.peer_state is h11r.State.IDLE


def test_strided_memoryview_inputs_keep_copying_compatibility() -> None:
    client = h11r.Connection(h11r.Role.CLIENT)
    wire = client.send_request(
        b"GET",
        memoryview(b"/_i_t_e_m_s")[::2],
        [(memoryview(b"H_o_s_t")[::2], b"example.test")],
    )

    interleaved = bytearray(len(wire) * 2)
    interleaved[::2] = wire
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(memoryview(interleaved)[::2])

    request = server.next_event()
    assert isinstance(request, h11r.Request)
    assert request.target == b"/items"
    assert request.headers == ((b"Host", b"example.test"),)


def test_signed_byte_memoryview_inputs_keep_copying_compatibility() -> None:
    client = h11r.Connection(h11r.Role.CLIENT)
    wire = client.send_request(
        memoryview(b"POST").cast("b"),
        b"/",
        [(b"Host", b"example.test"), (b"Content-Length", b"4")],
    )
    wire += client.send_data(memoryview(b"body").cast("b"))
    wire += client.end_of_message()

    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(wire)
    assert isinstance(server.next_event(), h11r.Request)
    body = server.next_event()
    assert isinstance(body, h11r.Data)
    assert body.data == b"body"
    assert isinstance(server.next_event(), h11r.EndOfMessage)


def test_direct_api_and_receive_events() -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n")

    request = connection.next_event()
    assert isinstance(request, h11r.Request)
    assert request.method == b"GET"
    assert request.target == b"/"
    assert request.headers == ((b"Host", b"example.test"),)
    assert connection.next_event() == h11r.EndOfMessage()
    assert connection.next_event() is h11r.ReceiveStatus.NEED_DATA

    assert connection.send_response(204, reason=b"No Content") == (
        b"HTTP/1.1 204 No Content\r\n\r\n"
    )
    assert connection.end_of_message() == b""
    assert connection.local_state is h11r.State.IDLE
    assert connection.peer_state is h11r.State.IDLE


def test_continue_body_trailers_and_reuse_cross_the_python_boundary() -> None:
    # RFC 9110 Section 10.1.1 defines 100-continue, while RFC 9112 Section
    # 7.1.2 carries trailer fields at the end of a chunked message.
    # https://www.rfc-editor.org/rfc/rfc9110.html#section-10.1.1
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1.2
    client = h11r.Connection(h11r.Role.CLIENT)
    server = h11r.Connection(h11r.Role.SERVER)
    request_wire = client.send_request(
        "POST",
        "/upload",
        [
            ("Host", "example.test"),
            ("Transfer-Encoding", "chunked"),
            ("Expect", "100-continue"),
        ],
    )
    assert client.client_is_waiting_for_100_continue

    server.receive_data(request_wire)
    assert isinstance(server.next_event(), h11r.Request)
    assert server.peer_http_version == b"1.1"
    assert server.client_is_waiting_for_100_continue

    client.receive_data(server.send_informational_response(100, reason="Continue"))
    informational = client.next_event()
    assert isinstance(informational, h11r.InformationalResponse)
    assert informational.status_code == 100
    assert not client.client_is_waiting_for_100_continue
    assert not server.client_is_waiting_for_100_continue

    body_wire = client.send_data(bytearray(b"body"))
    body_wire += client.end_of_message([("Digest", "ok")])
    server.receive_data(body_wire)
    body = server.next_event()
    end = server.next_event()
    assert isinstance(body, h11r.Data) and body.data == b"body"
    assert isinstance(end, h11r.EndOfMessage)
    assert end.trailers == ((b"Digest", b"ok"),)

    client.receive_data(server.send_response(204) + server.end_of_message())
    assert isinstance(client.next_event(), h11r.Response)
    assert isinstance(client.next_event(), h11r.EndOfMessage)
    # Each side started its next cycle in the call that completed the
    # exchange: the server's end_of_message(), the client's next_event().
    assert client.keep_alive and server.keep_alive
    assert client.local_state is client.peer_state is h11r.State.IDLE
    assert server.local_state is server.peer_state is h11r.State.IDLE


def test_a_pipelined_request_waits_for_the_response_to_end() -> None:
    # RFC 9112 Section 9.3.2: responses are sent in the order of their
    # requests, so the second request is not delivered early.
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3.2
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(
        b"GET /1 HTTP/1.1\r\nHost: x\r\n\r\nGET /2 HTTP/1.1\r\nHost: x\r\n\r\n"
    )
    assert isinstance(server.next_event(), h11r.Request)
    assert isinstance(server.next_event(), h11r.EndOfMessage)
    assert server.next_event() is h11r.NEED_RESPONSE
    server.send_response(204)
    assert server.next_event() is h11r.NEED_RESPONSE
    server.end_of_message()

    second = server.next_event()
    assert isinstance(second, h11r.Request)
    assert second.target == b"/2"


def test_event_tells_every_event_from_a_wait() -> None:
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n")
    received = [server.next_event(), server.next_event()]
    server.send_response(200, [("Content-Length", "0")])
    server.end_of_message()
    server.receive_data(b"")
    received.append(server.next_event())

    assert [isinstance(event, h11r.Event) for event in received] == [True] * 3
    assert not isinstance(h11r.NEED_DATA, h11r.Event)
    assert not isinstance(h11r.NEED_RESPONSE, h11r.Event)
    assert set(typing.get_args(h11r.Event)) == {
        h11r.Request,
        h11r.InformationalResponse,
        h11r.Response,
        h11r.Data,
        h11r.EndOfMessage,
        h11r.ConnectionClosed,
        h11r.ProtocolSwitched,
    }


def test_the_waits_are_exported_under_their_own_names() -> None:
    assert h11r.NEED_DATA is h11r.ReceiveStatus.NEED_DATA
    assert h11r.NEED_RESPONSE is h11r.ReceiveStatus.NEED_RESPONSE

    server = h11r.Connection(h11r.Role.SERVER)
    match server.next_event():
        case h11r.NEED_DATA:
            pass
        case other:
            pytest.fail(f"unexpected {other!r}")


def test_protocol_switched_hands_over_the_bytes_of_the_next_protocol() -> None:
    # RFC 9110 Section 7.8 leaves bytes after a successful 101 to the selected
    # protocol rather than the HTTP parser.
    # https://www.rfc-editor.org/rfc/rfc9110.html#section-7.8
    client = h11r.Connection(h11r.Role.CLIENT)
    server = h11r.Connection(h11r.Role.SERVER)
    request_wire = client.send_request(
        "GET",
        "/chat",
        [
            ("Host", "example.test"),
            ("Connection", "upgrade"),
            ("Upgrade", "next-protocol"),
        ],
    )
    request_wire += client.end_of_message()
    server.receive_data(request_wire + b"client-protocol-data")
    assert isinstance(server.next_event(), h11r.Request)
    assert isinstance(server.next_event(), h11r.EndOfMessage)
    # The proposal waits for the server's answer; reading more cannot help.
    assert server.next_event() is h11r.NEED_RESPONSE

    switch = server.send_informational_response(
        101,
        [("Connection", "upgrade"), ("Upgrade", "next-protocol")],
        reason="Switching Protocols",
    )
    assert server.next_event() == h11r.ProtocolSwitched(b"client-protocol-data")
    assert server.buffered_nbytes == 0

    client.receive_data(switch + b"server-protocol-data")
    informational = client.next_event()
    assert isinstance(informational, h11r.InformationalResponse)
    assert informational.status_code == 101
    assert client.local_state is client.peer_state is h11r.State.SWITCHED_PROTOCOL
    assert server.local_state is server.peer_state is h11r.State.SWITCHED_PROTOCOL
    client.receive_data(b"")
    match client.next_event():
        case h11r.ProtocolSwitched(trailing_data, eof):
            assert (trailing_data, eof) == (b"server-protocol-data", True)
        case other:
            pytest.fail(f"unexpected {other!r}")

    for connection in (client, server):
        _assert_http_input_is_over(connection)


def test_a_connect_tunnel_switches_right_after_the_response_head() -> None:
    # RFC 9110 Section 9.3.6: the tunnel replaces the response content, so
    # the switch follows the head with no EndOfMessage between them.
    # https://www.rfc-editor.org/rfc/rfc9110.html#section-9.3.6
    client = h11r.Connection(h11r.Role.CLIENT)
    client.send_request("CONNECT", "example.test:443", [("Host", "example.test:443")])
    client.end_of_message()
    client.receive_data(b"HTTP/1.1 200 Connection Established\r\n\r\ntunnel")
    response = client.next_event()
    assert isinstance(response, h11r.Response)
    assert client.next_event() == h11r.ProtocolSwitched(b"tunnel", eof=False)


def _assert_http_input_is_over(connection: h11r.Connection) -> None:
    before = (
        connection.local_state,
        connection.peer_state,
        connection.keep_alive,
        connection.buffered_nbytes,
    )
    for _ in range(2):
        with pytest.raises(h11r.LocalProtocolError):
            connection.next_event()
        for data in (b"more", bytearray(b"more"), b""):
            with pytest.raises(h11r.LocalProtocolError):
                connection.receive_data(data)
    assert before == (
        connection.local_state,
        connection.peer_state,
        connection.keep_alive,
        connection.buffered_nbytes,
    )


def test_http_input_is_over_after_a_close_or_an_error() -> None:
    closed = h11r.Connection(h11r.Role.SERVER)
    closed.receive_data(b"")
    assert isinstance(closed.next_event(), h11r.ConnectionClosed)
    _assert_http_input_is_over(closed)

    broken = h11r.Connection(h11r.Role.SERVER)
    broken.receive_data(b"NOT HTTP\r\n\r\n")
    with pytest.raises(h11r.RemoteProtocolError):
        broken.next_event()
    _assert_http_input_is_over(broken)
    # The server can still say what was wrong.
    assert broken.send_response(400, [("Content-Length", "0")])


def test_buffered_nbytes_crosses_the_python_boundary() -> None:
    # The backlog length rather than the bytes, so a caller applying
    # transport backpressure can consult it after every receive without
    # copying what it is measuring.
    server = h11r.Connection(h11r.Role.SERVER)
    assert server.buffered_nbytes == 0

    head = b"POST / HTTP/1.1\r\nHost: example.test\r\nContent-Length: 6\r\n\r\n"
    server.receive_data(head)
    assert server.buffered_nbytes == len(head)

    # Parsing the head consumes it; body that arrived with it stays buffered,
    # and more of it accumulates while the reader is elsewhere.
    server.receive_data(b"abc")
    assert isinstance(server.next_event(), h11r.Request)
    assert server.buffered_nbytes == 3
    server.receive_data(b"def")
    assert server.buffered_nbytes == 6

    body = server.next_event()
    assert isinstance(body, h11r.Data)
    assert bytes(body.data) == b"abcdef"
    assert server.buffered_nbytes == 0
    assert isinstance(server.next_event(), h11r.EndOfMessage)

    # A pipelined successor is backlog too.
    server.receive_data(b"GET /next HTTP/1.1\r\n")
    assert server.buffered_nbytes == 20


def test_connection_close_event_crosses_the_python_boundary() -> None:
    # RFC 9112 Section 9.6 makes transport closure terminal.
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-9.6
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(b"")
    assert isinstance(connection.next_event(), h11r.ConnectionClosed)
    assert connection.local_state is h11r.State.MUST_CLOSE
    assert connection.peer_state is h11r.State.CLOSED
    connection.close()
    assert connection.local_state is connection.peer_state is h11r.State.CLOSED


def test_parser_accepted_line_endings_cross_the_python_boundary() -> None:
    # RFC 9112 Section 2.2 permits recipients to recognize LF and requires a
    # server to ignore at least one leading empty request line. The binding must
    # preserve the core parser's decision for every transport split.
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2
    wire = b"\n\nGET / HTTP/1.1\nHost: example.test\n\n"
    for split in range(len(wire) + 1):
        connection = h11r.Connection(h11r.Role.SERVER)
        if split:
            connection.receive_data(wire[:split])
        if split < len(wire):
            connection.receive_data(wire[split:])
        request = connection.next_event()
        assert isinstance(request, h11r.Request)
        assert request.headers == ((b"Host", b"example.test"),)

    client = h11r.Connection(h11r.Role.CLIENT)
    client.send_request("GET", "/", [("Host", "example.test")])
    client.end_of_message()
    client.receive_data(b"HTTP/1.1 204 All Good\nX-Test: one\n two\t\n\n")
    response = client.next_event()
    assert isinstance(response, h11r.Response)
    assert response.reason == b"All Good"
    assert response.headers == ((b"X-Test", b"one two"),)


def test_data_parts_preserve_python_buffer_identity_and_use_nbytes() -> None:
    connection = h11r.Connection(h11r.Role.CLIENT)
    connection.send_request(
        b"POST",
        b"/",
        [(b"Host", b"x"), (b"Transfer-Encoding", b"chunked")],
    )
    body = memoryview(b"12345678").cast("B", shape=[2, 4])
    prefix, original, suffix = connection.send_data_parts(body)
    assert len(body) == 2
    assert body.nbytes == 8
    assert prefix == b"8\r\n"
    assert original is body
    assert suffix == b"\r\n"


def test_data_parts_use_non_buffer_nbytes_and_preserve_identity() -> None:
    class FileRegion:
        @property
        def nbytes(self) -> int:
            return 12

    connection = h11r.Connection(h11r.Role.CLIENT)
    connection.send_request(
        b"POST",
        b"/",
        [(b"Host", b"x"), (b"Transfer-Encoding", b"chunked")],
    )
    region = FileRegion()
    prefix, original, suffix = connection.send_data_parts(region)
    assert prefix == b"c\r\n"
    assert original is region
    assert suffix == b"\r\n"


def test_data_parts_propagate_nbytes_lookup_errors_without_changing_state() -> None:
    class UnavailableRegion:
        @property
        def nbytes(self) -> int:
            raise RuntimeError("byte size unavailable")

    connection = h11r.Connection(h11r.Role.CLIENT)
    connection.send_request(
        b"POST",
        b"/",
        [(b"Host", b"x"), (b"Content-Length", b"1")],
    )

    with pytest.raises(RuntimeError, match="byte size unavailable"):
        connection.send_data_parts(UnavailableRegion())

    assert connection.send_data_parts(b"x") == (b"", b"x", b"")
    assert connection.end_of_message() == b""


@pytest.mark.parametrize(
    ("body", "error_type"),
    [
        pytest.param(object(), TypeError, id="missing"),
        pytest.param("héllo", TypeError, id="text"),
        pytest.param([b"aa", b"bb"], TypeError, id="list"),
        pytest.param({"a": 1}, TypeError, id="dict"),
        pytest.param(
            type("NonIntegerByteSize", (), {"nbytes": 1.5})(),
            TypeError,
            id="non-integer",
        ),
        pytest.param(
            type("NegativeByteSize", (), {"nbytes": -1})(),
            OverflowError,
            id="negative",
        ),
        pytest.param(
            type("OverflowingByteSize", (), {"nbytes": 1 << 128})(),
            OverflowError,
            id="platform-overflow",
        ),
    ],
)
def test_data_parts_reject_invalid_byte_sizes_without_changing_state(
    body: object, error_type: type[Exception]
) -> None:
    connection = h11r.Connection(h11r.Role.CLIENT)
    connection.send_request(
        b"POST",
        b"/",
        [(b"Host", b"x"), (b"Content-Length", b"1")],
    )

    with pytest.raises(error_type):
        connection.send_data_parts(body)  # type: ignore[arg-type]

    proxy = type("OneByteRegion", (), {"nbytes": 1})()
    prefix, unchanged_proxy, suffix = connection.send_data_parts(proxy)
    assert prefix == suffix == b""
    assert unchanged_proxy is proxy
    assert connection.end_of_message() == b""


def test_limits_and_remote_error_status() -> None:
    connection = h11r.Connection(h11r.Role.SERVER, max_header_count=1)
    connection.receive_data(b"GET / HTTP/1.1\r\nHost: x\r\nX: y\r\n\r\n")
    with pytest.raises(h11r.RemoteProtocolError) as raised:
        connection.next_event()
    assert (raised.value.kind, raised.value.suggested_status_code) == (
        h11r.ErrorKind.TOO_LARGE,
        431,
    )
    constructed = h11r.RemoteProtocolError("raised by a caller")
    assert (constructed.kind, constructed.suggested_status_code) == (None, None)


@pytest.mark.parametrize(
    ("wire", "kind"),
    [
        pytest.param(b"", h11r.ErrorKind.NO_RESPONSE, id="nothing"),
        pytest.param(b"\r\n", h11r.ErrorKind.NO_RESPONSE, id="empty-line"),
        pytest.param(b"HTTP/1.1 200 OK\r\n", h11r.ErrorKind.TRUNCATED, id="head"),
        pytest.param(
            b"HTTP/1.1 100 Continue\r\n\r\n", h11r.ErrorKind.TRUNCATED, id="1xx"
        ),
    ],
)
def test_a_close_before_any_response_byte_is_told_apart_from_a_cut_response(
    wire: bytes, kind: h11r.ErrorKind
) -> None:
    client = h11r.Connection(h11r.Role.CLIENT)
    client.send_request("GET", "/", [("Host", "x")])
    client.end_of_message()
    client.receive_data(wire)
    client.receive_data(b"")

    with pytest.raises(h11r.RemoteProtocolError) as raised:
        while True:
            client.next_event()

    assert (raised.value.kind, raised.value.suggested_status_code) == (kind, None)


@pytest.mark.parametrize(
    ("role", "wire", "kind"),
    [
        pytest.param(
            h11r.Role.SERVER,
            b"NOT HTTP\r\n\r\n",
            h11r.ErrorKind.MALFORMED,
            id="malformed",
        ),
        pytest.param(
            h11r.Role.SERVER,
            b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            h11r.ErrorKind.FRAMING,
            id="framing",
        ),
        pytest.param(
            h11r.Role.SERVER,
            b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: gzip, chunked\r\n\r\n",
            h11r.ErrorKind.UNSUPPORTED,
            id="unsupported",
        ),
        pytest.param(
            h11r.Role.SERVER,
            b"GET / HTTP/1.1\r\nHost: x\r\n" + b"X: y\r\n" * 100 + b"\r\n",
            h11r.ErrorKind.TOO_LARGE,
            id="too-large",
        ),
        pytest.param(
            h11r.Role.SERVER,
            b"GET / HTTP/1.1\r\nHo",
            h11r.ErrorKind.TRUNCATED,
            id="truncated",
        ),
        pytest.param(
            h11r.Role.CLIENT, b"", h11r.ErrorKind.NO_RESPONSE, id="no-response"
        ),
        pytest.param(
            h11r.Role.CLIENT,
            b"HTTP/1.1 204 No Content\r\n\r\nx",
            h11r.ErrorKind.UNEXPECTED,
            id="unexpected",
        ),
    ],
)
def test_every_error_kind_crosses_the_python_boundary(
    role: h11r.Role, wire: bytes, kind: h11r.ErrorKind
) -> None:
    connection = h11r.Connection(role)
    if role is h11r.Role.CLIENT:
        connection.send_request("GET", "/", [("Host", "x")])
        connection.end_of_message()
    connection.receive_data(wire)
    connection.receive_data(b"")

    with pytest.raises(h11r.RemoteProtocolError) as raised:
        for _ in range(4):
            connection.next_event()

    assert raised.value.kind is kind


def test_a_client_cannot_send_a_request_after_a_recorded_eof() -> None:
    client = h11r.Connection(h11r.Role.CLIENT)
    client.receive_data(b"")

    with pytest.raises(h11r.LocalProtocolError, match="the peer closed the connection"):
        client.send_request("GET", "/", [("Host", "x")])

    assert client.local_state is client.peer_state is h11r.State.IDLE
    assert isinstance(client.next_event(), h11r.ConnectionClosed)


def test_every_state_crosses_the_python_boundary() -> None:
    def server(wire: bytes, polls: int) -> h11r.Connection:
        connection = h11r.Connection(h11r.Role.SERVER)
        connection.receive_data(wire)
        for _ in range(polls):
            connection.next_event()
        return connection

    upgrade = (
        b"GET / HTTP/1.1\r\nHost: x\r\nConnection: upgrade\r\nUpgrade: next\r\n\r\n"
    )
    switched = server(upgrade, 2)
    switched.send_informational_response(
        101, [("Connection", "upgrade"), ("Upgrade", "next")]
    )
    failed = server(b"NOT HTTP\r\n\r\n", 0)
    with pytest.raises(h11r.RemoteProtocolError):
        failed.next_event()

    assert [
        h11r.Connection(h11r.Role.SERVER).local_state,
        server(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n", 1).local_state,
        server(
            b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\n", 1
        ).peer_state,
        server(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n", 2).peer_state,
        server(upgrade, 2).peer_state,
        switched.local_state,
        server(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n", 2).peer_state,
        server(b"", 1).peer_state,
        failed.peer_state,
    ] == list(h11r.State)


@pytest.mark.parametrize(
    ("status_code", "reason", "status_line"),
    [
        pytest.param(200, None, b"HTTP/1.1 200 OK", id="registered"),
        pytest.param(413, None, b"HTTP/1.1 413 Content Too Large", id="rfc-9110"),
        pytest.param(299, None, b"HTTP/1.1 299 ", id="unregistered"),
        pytest.param(200, b"", b"HTTP/1.1 200 ", id="explicit-empty"),
        pytest.param(200, "Fine", b"HTTP/1.1 200 Fine", id="explicit"),
    ],
)
def test_a_response_without_a_reason_sends_the_registered_phrase(
    status_code: int, reason: bytes | str | None, status_line: bytes
) -> None:
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
    server.next_event()

    wire = server.send_response(status_code, [("Content-Length", "0")], reason=reason)

    assert wire == status_line + b"\r\nContent-Length: 0\r\n\r\n"
    expected = status_line.split(b" ", 2)[2]
    assert h11r.Response(status_code, reason=reason).reason == expected


def test_received_heads_carry_the_body_length_known_before_the_body() -> None:
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 413\r\n\r\n")
    request = server.next_event()
    assert isinstance(request, h11r.Request)
    assert request.content_length == 413
    assert request == h11r.Request("POST", "/", request.headers)
    assert h11r.Request("POST", "/", request.headers).content_length is None

    client = h11r.Connection(h11r.Role.CLIENT)
    client.send_request("GET", "/", [("Host", "x")])
    client.end_of_message()
    client.receive_data(
        b"HTTP/1.1 103 Early Hints\r\n\r\n"
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"
    )
    early, final = client.next_event(), client.next_event()
    assert isinstance(early, h11r.InformationalResponse)
    assert isinstance(final, h11r.Response)
    assert (early.content_length, final.content_length) == (0, None)


def test_events_have_value_equality_and_parts_require_contiguous_data() -> None:
    wire = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"
    first = h11r.Connection(h11r.Role.SERVER)
    second = h11r.Connection(h11r.Role.SERVER)
    first.receive_data(wire)
    second.receive_data(wire)
    assert first.next_event() == second.next_event()

    client = h11r.Connection(h11r.Role.CLIENT)
    client.send_request(
        b"POST",
        b"/",
        [(b"Host", b"x"), (b"Transfer-Encoding", b"chunked")],
    )
    try:
        client.send_data_parts(memoryview(b"abcdef")[::2])
    except ValueError:
        pass
    else:
        raise AssertionError("non-contiguous buffers cannot pass through")
    assert client.send_data_parts(b"ok") == (b"2\r\n", b"ok", b"\r\n")


def test_event_properties_reuse_their_immutable_python_values() -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(
        b"POST /items HTTP/1.1\r\nHost: example.test\r\nContent-Length: 4\r\n\r\nbody"
    )

    request = connection.next_event()
    assert isinstance(request, h11r.Request)
    assert request.method is request.method
    assert request.target is request.target
    assert request.headers is request.headers

    body = connection.next_event()
    assert isinstance(body, h11r.Data)
    assert body.data is body.data


def test_events_can_be_constructed_and_compared_with_received_events() -> None:
    connection = h11r.Connection(h11r.Role.SERVER)
    connection.receive_data(
        b"POST /items HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n"
        b"3\r\nabc\r\n0\r\nDigest: ok\r\n\r\n"
    )
    assert connection.next_event() == h11r.Request(
        "POST", "/items", [("Host", "x"), ("Transfer-Encoding", "chunked")]
    )
    assert connection.next_event() == h11r.Data(
        b"abc", chunk_start=True, chunk_end=True
    )
    assert connection.next_event() == h11r.EndOfMessage([("Digest", "ok")])

    response = h11r.Response(204, reason="No Content")
    assert (response.status_code, response.reason, response.headers) == (
        204,
        b"No Content",
        (),
    )
    assert response.http_version == b"1.1"
    assert h11r.InformationalResponse(103).status_code == 103
    with pytest.raises(ValueError, match="1xx"):
        h11r.InformationalResponse(200)
    with pytest.raises(ValueError, match="non-1xx"):
        h11r.Response(100)
    with pytest.raises(ValueError):
        h11r.Request("BAD METHOD", "/", [])


def test_events_support_repr_and_positional_patterns() -> None:
    request = h11r.Request("GET", "/", [("Host", "x")])
    assert repr(request) == (
        "Request(method=b'GET', target=b'/', headers=Headers([(b'Host', b'x')]), "
        "http_version=b'1.1')"
    )
    assert repr(h11r.Response(200)) == (
        "Response(status_code=200, reason=b'OK', headers=Headers([]), http_version=b'1.1')"
    )
    assert repr(h11r.InformationalResponse(100)) == (
        "InformationalResponse(status_code=100, reason=b'Continue', headers=Headers([]), "
        "http_version=b'1.1')"
    )
    assert h11r.InformationalResponse(100) == h11r.InformationalResponse(100)
    assert repr(h11r.Data(bytearray(b"x"))) == (
        "Data(data=b'x', chunk_start=False, chunk_end=False)"
    )
    assert repr(h11r.EndOfMessage()) == "EndOfMessage(trailers=Headers([]))"
    assert repr(h11r.ConnectionClosed()) == "ConnectionClosed()"
    switched = h11r.ProtocolSwitched(bytearray(b"next"), eof=True)
    assert repr(switched) == "ProtocolSwitched(trailing_data=b'next', eof=True)"
    assert switched == h11r.ProtocolSwitched(b"next", eof=True)
    assert switched != h11r.ProtocolSwitched(b"next")
    assert type(switched.trailing_data) is bytes
    with pytest.raises(AttributeError):
        switched.eof = False  # type: ignore[misc]

    match request:
        case h11r.Request(b"GET", target):
            assert target == b"/"
        case _:
            raise AssertionError("positional pattern did not match")
    match h11r.Response(404):
        case h11r.Response(404):
            pass
        case _:
            raise AssertionError("positional pattern did not match")


def test_headers_look_up_names_case_insensitively() -> None:
    request = h11r.Request(
        "GET", "/", [("Host", "x"), ("X-Tag", "one"), ("x-tag", "two")]
    )
    assert request.headers.get_all("x-TAG") == (b"one", b"two")
    assert request.headers.get(b"X-TAG") == b"one"
    assert request.headers.get("missing") is None
    assert request.headers.get("missing", b"") == b""
    assert request.headers.get_all("missing") == ()
    assert request.headers.get("é", b"") == b""
    assert request.headers.get_all("é") == ()
    assert request.headers.get("\udcff", b"") == b""
    assert h11r.Response(200, [("Etag", "v")]).headers.get("ETAG") == b"v"
    end = h11r.EndOfMessage([("Digest", "ok")])
    assert end.trailers.get_all("digest") == (b"ok",)


def test_headers_behave_like_a_tuple_of_byte_pairs() -> None:
    pairs = ((b"Host", b"x"), (b"Accept", b"*/*"))
    headers = h11r.Headers([("Host", "x"), (memoryview(b"Accept"), b"*/*")])

    assert headers == pairs and pairs == headers and headers != list(pairs)
    assert hash(headers) == hash(pairs)
    assert headers == h11r.Headers(pairs)
    assert (len(headers), headers[0], headers[-1], headers[1:]) == (
        2,
        pairs[0],
        pairs[1],
        pairs[1:],
    )
    assert list(headers) == list(pairs)
    assert (b"Host", b"x") in headers
    assert isinstance(headers, Sequence)
    assert (headers.index(pairs[1]), headers.count(pairs[0])) == (1, 1)
    assert headers.index(pairs[1], -(2**100), 2**100) == 1
    with pytest.raises(ValueError):
        headers.index((b"Host", b"y"))
    with pytest.raises(ValueError):
        headers.index(pairs[0], 1)
    # Positional-only, as tuple.index() and tuple.count() are.
    with pytest.raises(TypeError, match="positional-only arguments passed as keyword"):
        headers.index(pair=pairs[0])  # type: ignore[call-arg]
    with pytest.raises(TypeError, match="positional-only arguments passed as keyword"):
        headers.count(pair=pairs[0])  # type: ignore[call-arg]
    assert not h11r.Headers()
    assert repr(headers) == "Headers([(b'Host', b'x'), (b'Accept', b'*/*')])"
    assert copy.deepcopy(headers) == pickle.loads(pickle.dumps(headers)) == pairs


def test_headers_can_be_reused_across_sends() -> None:
    fields = h11r.Headers([("Server", "example")])
    for _ in range(2):
        server = h11r.Connection(h11r.Role.SERVER)
        server.receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        server.next_event()
        server.next_event()
        assert (
            server.send_response(200, fields)
            == b"HTTP/1.1 200 OK\r\nServer: example\r\nTransfer-Encoding: chunked\r\n\r\n"
        )
    assert fields == ((b"Server", b"example"),)


def test_keep_alive_reports_whether_reuse_remains_possible() -> None:
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
    assert isinstance(server.next_event(), h11r.Request)
    assert server.keep_alive

    closing = h11r.Connection(h11r.Role.SERVER)
    closing.receive_data(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
    assert isinstance(closing.next_event(), h11r.Request)
    assert not closing.keep_alive


@pytest.mark.parametrize("together", [True, False])
def test_bytes_that_answer_no_request_fail_a_client(together: bool) -> None:
    # RFC 9112 Sections 6.3 and 9.2: a client must not process extra data
    # after a complete response as a separate response.
    # https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    response, extra = b"HTTP/1.1 204 No Content\r\n\r\n", b"HTTP/1.1 200 OK\r\n\r\n"
    client = h11r.Connection(h11r.Role.CLIENT)
    client.send_request("GET", "/", [("Host", "x")])
    client.end_of_message()
    client.receive_data(response + extra if together else response)
    assert isinstance(client.next_event(), h11r.Response)
    assert isinstance(client.next_event(), h11r.EndOfMessage)
    if not together:
        assert client.keep_alive
        client.receive_data(b"\r\n")
        assert client.next_event() is h11r.NEED_DATA
        assert client.keep_alive
        client.receive_data(extra)
    # Reuse ends when the bytes are known, before any call fails.
    assert not client.keep_alive
    with pytest.raises(h11r.LocalProtocolError):
        client.send_request("GET", "/", [("Host", "x")])

    with pytest.raises(h11r.RemoteProtocolError, match="answer no request") as error:
        client.next_event()
    assert error.value.suggested_status_code is None
    assert client.peer_state is h11r.State.ERROR


def test_received_registered_methods_and_versions_are_exact_bytes() -> None:
    for method in ("TRACE", "PATCH", "PURGE"):
        server = h11r.Connection(h11r.Role.SERVER)
        server.receive_data(f"{method} / HTTP/1.0\r\n\r\n".encode())
        request = server.next_event()
        assert isinstance(request, h11r.Request)
        assert (request.method, request.http_version) == (method.encode(), b"1.0")


def test_a_successful_connect_response_opens_the_tunnel() -> None:
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(
        b"CONNECT example.test:443 HTTP/1.1\r\nHost: example.test:443\r\n\r\n"
    )
    assert isinstance(server.next_event(), h11r.Request)
    assert server.send_response(200) == b"HTTP/1.1 200 OK\r\n\r\n"
    assert server.local_state is h11r.State.SWITCHED_PROTOCOL


def test_states_and_roles_are_hashable_constants() -> None:
    finished = {h11r.State.DONE, h11r.State.MUST_CLOSE}
    assert h11r.State.MUST_CLOSE in finished
    assert h11r.State.IDLE not in finished
    assert {h11r.Role.CLIENT: 1}[h11r.Role.CLIENT] == 1
    assert hash(h11r.ReceiveStatus.NEED_DATA) == hash(h11r.ReceiveStatus.NEED_DATA)
    assert h11r.State.IDLE != 0
    assert not hasattr(h11r, "Sequence")


def test_constants_are_enum_members() -> None:
    for kind in (h11r.Role, h11r.State, h11r.ReceiveStatus, h11r.ErrorKind):
        assert issubclass(kind, enum.Enum)
        assert kind.__module__ == "h11r"
        for member in kind:
            assert kind[member.name] is member
            assert pickle.loads(pickle.dumps(member)) is member
    assert list(h11r.ReceiveStatus) == [h11r.NEED_DATA, h11r.NEED_RESPONSE]


def test_a_role_must_be_a_role_member() -> None:
    with pytest.raises(TypeError, match="Role member"):
        h11r.Connection("client")  # type: ignore[arg-type]


@pytest.mark.parametrize("limit", ["max_head_bytes", "max_header_count"])
def test_a_zero_limit_raises_value_error(limit: str) -> None:
    with pytest.raises(ValueError, match="non-zero"):
        h11r.Connection(h11r.Role.SERVER, **{limit: 0})


def test_a_header_count_limit_beyond_any_head_parses_the_head() -> None:
    connection = h11r.Connection(h11r.Role.SERVER, max_header_count=2**63)
    connection.receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
    request = connection.next_event()
    assert isinstance(request, h11r.Request)
    assert list(request.headers) == [(b"Host", b"x")]


@pytest.mark.parametrize("status_code", [-1, 99, 600, 70000, 2**70])
def test_out_of_range_status_codes_raise_value_error(status_code: int) -> None:
    with pytest.raises(ValueError, match="between 100 and 599"):
        h11r.Response(status_code)
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
    server.next_event()
    with pytest.raises(ValueError, match="between 100 and 599"):
        server.send_response(status_code)


def test_lenient_clients_drop_invalid_response_field_lines() -> None:
    wire = b"HTTP/1.1 200 OK\r\nget-ban/portal.php: x\r\nContent-Length: 0\r\n\r\n"
    for lenient in (False, True):
        client = h11r.Connection(h11r.Role.CLIENT, lenient=lenient)
        client.send_request("GET", "/", [("Host", "example.test")])
        client.end_of_message()
        client.receive_data(wire)
        if not lenient:
            with pytest.raises(h11r.RemoteProtocolError):
                client.next_event()
            continue
        response = client.next_event()
        assert isinstance(response, h11r.Response)
        assert response.headers == ((b"Content-Length", b"0"),)
        assert isinstance(client.next_event(), h11r.EndOfMessage)
        assert not client.keep_alive


def test_lenient_clients_accept_whitespace_ending_a_chunk_size_line() -> None:
    wire = (
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5 \r\nhello\r\n0\r\n\r\n"
    )
    for lenient in (False, True):
        client = h11r.Connection(h11r.Role.CLIENT, lenient=lenient)
        client.send_request("GET", "/", [("Host", "example.test")])
        client.end_of_message()
        client.receive_data(wire)
        assert isinstance(client.next_event(), h11r.Response)
        if not lenient:
            with pytest.raises(h11r.RemoteProtocolError, match="invalid chunk size"):
                client.next_event()
            continue
        assert client.next_event() == h11r.Data(
            b"hello", chunk_start=True, chunk_end=True
        )
        assert isinstance(client.next_event(), h11r.EndOfMessage)
        assert client.keep_alive


def test_transfer_encoding_overrides_content_length_on_request() -> None:
    wire = (
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 3\r\n\r\n"
        b"5\r\nhello\r\n0\r\n\r\n"
    )
    for overrides in (False, True):
        client = h11r.Connection(
            h11r.Role.CLIENT, transfer_encoding_overrides_content_length=overrides
        )
        client.send_request("GET", "/", [("Host", "example.test")])
        client.end_of_message()
        client.receive_data(wire)
        if not overrides:
            with pytest.raises(h11r.RemoteProtocolError, match="cannot be combined"):
                client.next_event()
            continue
        response = client.next_event()
        assert isinstance(response, h11r.Response)
        assert response.content_length is None
        assert client.next_event() == h11r.Data(
            b"hello", chunk_start=True, chunk_end=True
        )
        assert isinstance(client.next_event(), h11r.EndOfMessage)
        assert not client.keep_alive


def test_every_state_version_and_status_input_crosses_the_python_boundary() -> None:
    client = h11r.Connection(h11r.Role.CLIENT)
    client.send_request(
        "GET",
        "/",
        [("Host", "x"), ("Connection", "upgrade"), ("Upgrade", "demo")],
        http_version="1.1",
    )
    assert client.local_state is h11r.State.SEND_BODY
    client.end_of_message()
    assert client.local_state is h11r.State.MIGHT_SWITCH_PROTOCOL

    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(b"GET / HTTP/1.0\r\n\r\n")
    request = server.next_event()
    assert isinstance(request, h11r.Request)
    assert request.http_version == b"1.0"
    with pytest.raises(h11r.LocalProtocolError):
        server.send_response(200, http_version=b"1.0", reason=b"\r")
    assert server.send_response(200, http_version=b"1.0").startswith(b"HTTP/1.0 200 ")

    with pytest.raises(ValueError, match="http_version"):
        h11r.Response(200, http_version=b"2.0")
    with pytest.raises(TypeError):
        h11r.Response("200")  # type: ignore[arg-type]

    broken = h11r.Connection(h11r.Role.SERVER)
    broken.receive_data(b"NOT HTTP\r\n\r\n")
    with pytest.raises(h11r.RemoteProtocolError):
        broken.next_event()
    assert broken.peer_state is h11r.State.ERROR
