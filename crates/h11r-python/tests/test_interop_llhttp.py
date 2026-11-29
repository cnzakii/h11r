"""Differential parsing against llhttp, Node.js's parser, through httptools.

uvicorn and aiohttp parse HTTP/1.1 with llhttp, so a message that h11r and
llhttp read differently is one where h11r would disagree with a large part of
the deployed ecosystem. Both parsers read the same bytes, whole and one byte at
a time, and must agree on whether the bytes are accepted and on every parsed
field. httptools enables none of llhttp's leniency flags, so this is llhttp's
strict default.

Each case where the two legitimately disagree is listed in ``DIFFERENCES``
with the RFC 9110 or RFC 9112 rule that permits or requires h11r's choice, so a
change on either side fails a test.
"""

from __future__ import annotations

import h11r
import pytest

httptools = pytest.importorskip(
    "httptools", reason="httptools (llhttp) is in the test dependency group"
)

Message = tuple[object, ...]
Parse = tuple[tuple[Message, ...], bool]
OWS = b" \t"
CHUNKED = b"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n"


def pieces(wire: bytes, bytewise: bool) -> list[bytes]:
    if not bytewise:
        return [wire]
    return [wire[index : index + 1] for index in range(len(wire))]


def parse_llhttp(wire: bytes, *, response: bool, bytewise: bool = False) -> Parse:
    """Return llhttp's complete messages and whether it accepted the bytes."""
    messages: list[Message] = []

    class Protocol:
        start = b""
        fields: list[tuple[bytes, bytes]] = []
        body = b""
        head: tuple[object, ...] = ()
        field_count = 0

        def on_message_begin(self) -> None:
            self.start, self.fields, self.body = b"", [], b""

        def on_url(self, url: bytes) -> None:
            self.start += url

        def on_status(self, reason: bytes) -> None:
            self.start += reason

        def on_header(self, name: bytes, value: bytes) -> None:
            # llhttp leaves trailing OWS in the value; see
            # test_only_h11r_strips_trailing_whitespace_from_field_values.
            self.fields.append((name, value.rstrip(OWS)))

        def on_headers_complete(self) -> None:
            code = parser.get_status_code() if response else parser.get_method()
            version = parser.get_http_version().encode()
            self.head = ((code, self.start), version, tuple(self.fields))
            self.field_count = len(self.fields)

        def on_body(self, body: bytes) -> None:
            self.body += body

        def on_message_complete(self) -> None:
            trailers = tuple(self.fields[self.field_count :])
            informational = response and parser.get_status_code() < 200
            keep_alive = None if informational else parser.should_keep_alive()
            messages.append((*self.head, self.body, trailers, keep_alive))

    parser_type = (
        httptools.HttpResponseParser if response else httptools.HttpRequestParser
    )
    parser = parser_type(Protocol())
    try:
        for piece in pieces(wire, bytewise):
            parser.feed_data(piece)
    except httptools.HttpParserError:
        return tuple(messages), False
    return tuple(messages), True


def parse_h11r(wire: bytes, *, response: bool, bytewise: bool = False) -> Parse:
    """Return h11r's complete messages and whether it accepted the bytes.

    A server answers each request so that the next pipelined one is read; a
    client reads the responses to one GET request.
    """
    connection = h11r.Connection(h11r.Role.CLIENT if response else h11r.Role.SERVER)
    if response:
        connection.send_request("GET", "/", [("Host", "a")])
        connection.end_of_message()
    messages: list[Message] = []
    head: tuple[object, ...] = ()
    body = b""
    try:
        for piece in pieces(wire, bytewise):
            connection.receive_data(piece)
            while True:
                event = connection.next_event()
                if isinstance(event, h11r.Request):
                    head = ((event.method, event.target), event.http_version)
                    head += (tuple(event.headers),)
                    body = b""
                elif isinstance(event, h11r.Response):
                    head = ((event.status_code, event.reason), event.http_version)
                    head += (tuple(event.headers),)
                    body = b""
                elif isinstance(event, h11r.InformationalResponse):
                    start = (event.status_code, event.reason)
                    messages.append(
                        (start, event.http_version, tuple(event.headers), b"", (), None)
                    )
                elif isinstance(event, h11r.Data):
                    body += event.data
                elif isinstance(event, h11r.EndOfMessage):
                    messages.append(
                        (*head, body, tuple(event.trailers), connection.keep_alive)
                    )
                    if not response:
                        connection.send_response(204)
                        connection.end_of_message()
                    if not connection.keep_alive:
                        return tuple(messages), True
                    connection.start_next_cycle()
                else:
                    break
    except h11r.RemoteProtocolError:
        return tuple(messages), False
    return tuple(messages), True


def agreed_parse(wire: bytes, *, response: bool) -> Parse:
    """Parse with both, whole and bytewise, and require one shared result."""
    results = {
        (name, bytewise): parse(wire, response=response, bytewise=bytewise)
        for name, parse in (("llhttp", parse_llhttp), ("h11r", parse_h11r))
        for bytewise in (False, True)
    }
    assert len(set(results.values())) == 1, results
    return results["h11r", False]


# (wire, complete messages, or None if rejected): both parsers must produce
# identical messages.
REQUESTS = {
    "origin-form": (b"GET /x?y=1 HTTP/1.1\r\nHost: a\r\n\r\n", 1),
    "absolute-form": (b"GET http://a/x HTTP/1.1\r\nHost: a\r\n\r\n", 1),
    "asterisk-form": (b"OPTIONS * HTTP/1.1\r\nHost: a\r\n\r\n", 1),
    "registered-methods": (b"PROPFIND / HTTP/1.1\r\nHost: a\r\n\r\n", 1),
    "http-1.0-closes": (b"GET / HTTP/1.0\r\nHost: a\r\n\r\n", 1),
    "http-1.0-keep-alive": (
        b"GET / HTTP/1.0\r\nHost: a\r\nConnection: keep-alive\r\n\r\n",
        1,
    ),
    "connection-close": (
        b"GET / HTTP/1.1\r\nHost: a\r\nConnection: keep-alive, Close\r\n\r\n",
        1,
    ),
    "leading-empty-line": (b"\r\nGET / HTTP/1.1\r\nHost: a\r\n\r\n", 1),
    "obs-text-value": (b"GET / HTTP/1.1\r\nHost: a\r\nX: \xff\r\n\r\n", 1),
    "empty-value": (b"GET / HTTP/1.1\r\nHost: a\r\nX:\r\n\r\n", 1),
    "content-length": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 03\r\n\r\nabc",
        1,
    ),
    "chunked": (CHUNKED + b"A\r\n0123456789\r\n003\r\nabc\r\n0\r\n\r\n", 1),
    "chunked-case-insensitive": (
        b"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: Chunked\r\n\r\n0\r\n\r\n",
        1,
    ),
    "chunk-extensions": (
        CHUNKED + b'3;a=1;b="q s"\r\nabc\r\n0;c=d\r\n\r\n',
        1,
    ),
    "trailers": (CHUNKED + b"3\r\nabc\r\n0\r\nX-T: v\r\nY: w\r\n\r\n", 1),
    "incomplete-chunked": (CHUNKED + b"3\r\nabc\r\n0\r\n\r", 0),
    "pipelined": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\n\r\na"
        b"GET /2 HTTP/1.1\r\nHost: a\r\n\r\n"
        b"GET /3 HTTP/1.1\r\nHost: a\r\n\r\n",
        3,
    ),
    "content-length-with-chunked": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\n"
        b"Transfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n",
        None,
    ),
    "conflicting-content-lengths": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\n"
        b"Content-Length: 4\r\n\r\nabcd",
        None,
    ),
    "signed-content-length": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: +3\r\n\r\nabc",
        None,
    ),
    "content-length-overflow": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 99999999999999999999\r\n\r\n",
        None,
    ),
    "empty-content-length": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length:\r\n\r\n",
        None,
    ),
    "unchunked-request-coding": (
        b"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip\r\n\r\nabc",
        None,
    ),
    "chunked-not-final": (
        b"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked, gzip\r\n\r\n",
        None,
    ),
    "chunked-twice": (
        b"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n"
        b"Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        None,
    ),
    "obs-fold": (b"GET / HTTP/1.1\r\nHost: a\r\nX: a\r\n b\r\n\r\n", None),
    "space-before-colon": (b"GET / HTTP/1.1\r\nHost : a\r\n\r\n", None),
    "invalid-field-name": (b"GET / HTTP/1.1\r\nHo(st: a\r\n\r\n", None),
    "empty-field-name": (b"GET / HTTP/1.1\r\nHost: a\r\n: v\r\n\r\n", None),
    "leading-space-field": (b"GET / HTTP/1.1\r\n Host: a\r\n\r\n", None),
    "control-in-value": (b"GET / HTTP/1.1\r\nHost: a\r\nX: \x01\r\n\r\n", None),
    "nul-in-value": (b"GET / HTTP/1.1\r\nHost: a\r\nX: a\x00b\r\n\r\n", None),
    "bare-cr-in-value": (b"GET / HTTP/1.1\r\nHost: a\r\nX: a\rb\r\n\r\n", None),
    "invalid-method": (b"G(T / HTTP/1.1\r\nHost: a\r\n\r\n", None),
    "leading-space-line": (b" GET / HTTP/1.1\r\nHost: a\r\n\r\n", None),
    "space-in-target": (b"GET /a b HTTP/1.1\r\nHost: a\r\n\r\n", None),
    "control-in-target": (b"GET /\x7f HTTP/1.1\r\nHost: a\r\n\r\n", None),
    "lowercase-version": (b"GET / http/1.1\r\nHost: a\r\n\r\n", None),
    "space-after-version": (b"GET / HTTP/1.1 \r\nHost: a\r\n\r\n", None),
    # Both reject a higher minor version, which RFC 9110 Section 2.5 says a
    # recipient SHOULD process as HTTP/1.1 (httparse knows 1.0 and 1.1 only).
    "higher-minor-version": (b"GET / HTTP/1.2\r\nHost: a\r\n\r\n", None),
    "chunk-size-space": (CHUNKED + b"3 \r\nabc\r\n0\r\n\r\n", None),
    "chunk-size-bare-lf": (CHUNKED + b"3\nabc\r\n0\r\n\r\n", None),
    "chunk-size-not-hex": (CHUNKED + b"G\r\nabc\r\n0\r\n\r\n", None),
    "chunk-size-prefix": (CHUNKED + b"0x3\r\nabc\r\n0\r\n\r\n", None),
    "chunk-size-overflow": (
        CHUNKED + b"ffffffffffffffffff\r\nabc\r\n0\r\n\r\n",
        None,
    ),
    "chunk-overrun": (CHUNKED + b"3\r\nabcX\r\n0\r\n\r\n", None),
    "empty-chunk-extension": (CHUNKED + b"3;\r\nabc\r\n0\r\n\r\n", None),
    "invalid-chunk-extension": (CHUNKED + b"3;a=b c\r\nabc\r\n0\r\n\r\n", None),
    "invalid-trailer-name": (CHUNKED + b"0\r\nBad Name: v\r\n\r\n", None),
}

RESPONSES = {
    "content-length": (b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", 1),
    "chunked-with-trailers": (
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"
        b"2\r\nok\r\n0\r\nX: y\r\n\r\n",
        1,
    ),
    "no-content": (b"HTTP/1.1 204 No Content\r\n\r\n", 1),
    "not-modified": (
        b"HTTP/1.1 304 Not Modified\r\nContent-Length: 5\r\n\r\n",
        1,
    ),
    "continue-then-final": (
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
        2,
    ),
    "empty-reason": (b"HTTP/1.1 200 \r\nContent-Length: 0\r\n\r\n", 1),
    "missing-reason": (b"HTTP/1.1 200\r\nContent-Length: 0\r\n\r\n", 1),
    "obs-text-reason": (b"HTTP/1.1 200 OK\xff\r\nContent-Length: 0\r\n\r\n", 1),
    "http-1.0": (b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n", 1),
    "four-digit-status": (b"HTTP/1.1 2000 OK\r\nContent-Length: 0\r\n\r\n", None),
    "content-length-with-chunked": (
        b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n"
        b"Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        None,
    ),
}


@pytest.mark.parametrize(("wire", "complete"), REQUESTS.values(), ids=REQUESTS)
def test_requests_parse_as_llhttp_parses_them(
    wire: bytes, complete: int | None
) -> None:
    messages, accepted = agreed_parse(wire, response=False)

    assert (len(messages) if accepted else None) == complete


@pytest.mark.parametrize(("wire", "complete"), RESPONSES.values(), ids=RESPONSES)
def test_responses_parse_as_llhttp_parses_them(
    wire: bytes, complete: int | None
) -> None:
    messages, accepted = agreed_parse(wire, response=True)

    assert (len(messages) if accepted else None) == complete


# (wire, response, h11r accepts, reason): llhttp makes the opposite choice.
DIFFERENCES = {
    "duplicate-equal-content-length": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\n"
        b"Content-Length: 3\r\n\r\nabc",
        False,
        True,
        "RFC 9110 Section 8.6: a recipient MAY replace duplicated equal values "
        "with one; llhttp rejects any duplicate",
    ),
    "content-length-list": (
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3, 3\r\n\r\nabc",
        False,
        True,
        "RFC 9110 Section 8.6: a list of identical values MAY be accepted",
    ),
    "duplicate-equal-response-content-length": (
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\nok",
        True,
        True,
        "RFC 9110 Section 8.6, as for requests",
    ),
    "bare-lf-lines": (
        b"GET / HTTP/1.1\nHost: a\n\n",
        False,
        True,
        "RFC 9112 Section 2.2: a recipient MAY recognize a single LF as a line "
        "terminator; llhttp requires CRLF",
    ),
    "bare-lf-head-end": (
        b"GET / HTTP/1.1\r\nHost: a\r\nX: v\r\n\n",
        False,
        True,
        "RFC 9112 Section 2.2, as above",
    ),
    "bare-lf-response": (
        b"HTTP/1.1 200 OK\nContent-Length: 0\n\n",
        True,
        True,
        "RFC 9112 Section 2.2, as above",
    ),
    "unregistered-method": (
        b"FOO / HTTP/1.1\r\nHost: a\r\n\r\n",
        False,
        True,
        "RFC 9110 Section 9.1: a method is any token; llhttp knows a fixed list",
    ),
    "lowercase-method": (
        b"get / HTTP/1.1\r\nHost: a\r\n\r\n",
        False,
        True,
        "RFC 9110 Section 9.1: methods are case-sensitive tokens, so this is "
        "another unregistered method",
    ),
    "chunk-extension-bws": (
        CHUNKED + b"3 ;a=1\r\nabc\r\n0\r\n\r\n",
        False,
        True,
        "RFC 9112 Section 7.1.1: chunk-ext allows BWS before ';', which RFC "
        "9110 Section 5.6.3 says recipients MUST parse; llhttp rejects it "
        "unless lenient_spaces_after_chunk_size is set",
    ),
    "response-obs-fold": (
        b"HTTP/1.1 200 OK\r\nX: a\r\n b\r\nContent-Length: 0\r\n\r\n",
        True,
        True,
        "RFC 9112 Section 5.2: a user agent MUST replace a response obs-fold "
        "with SP; llhttp rejects it unless lenient_headers is set",
    ),
    "unknown-transfer-coding": (
        b"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip, chunked\r\n"
        b"\r\n0\r\n\r\n",
        False,
        False,
        "RFC 9112 Section 6.1: a server that does not understand a transfer "
        "coding SHOULD respond 501; llhttp passes the gzip-coded content on",
    ),
    "http-1.0-transfer-encoding": (
        b"POST / HTTP/1.0\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        False,
        False,
        "RFC 9112 Section 6.1: an HTTP/1.0 message with Transfer-Encoding MUST "
        "be treated as having faulty framing",
    ),
    "response-chunked-twice": (
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n"
        b"Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        True,
        False,
        "RFC 9112 Section 6.1: a sender MUST NOT apply chunked more than once; "
        "llhttp rejects this in requests only",
    ),
    "double-space-request-line": (
        b"GET  / HTTP/1.1\r\nHost: a\r\n\r\n",
        False,
        False,
        "RFC 9112 Section 3: the grammar requires single SP; parsing on "
        "whitespace boundaries is only a MAY",
    ),
    "http-2.0-request-line": (
        b"GET / HTTP/2.0\r\nHost: a\r\n\r\n",
        False,
        False,
        "RFC 9112 Section 2.3: HTTP/1.1 messaging carries major version 1; a "
        "server MAY refuse another major version with 505",
    ),
    "missing-host": (
        b"GET / HTTP/1.1\r\n\r\n",
        False,
        False,
        "RFC 9112 Section 3.2: a server MUST reject an HTTP/1.1 request without Host",
    ),
    "duplicate-host": (
        b"GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n",
        False,
        False,
        "RFC 9112 Section 3.2: a server MUST reject more than one Host",
    ),
    "invalid-host": (
        b"GET / HTTP/1.1\r\nHost: a b\r\n\r\n",
        False,
        False,
        "RFC 9112 Section 3.2: a server MUST reject an invalid Host value",
    ),
    "asterisk-form-not-options": (
        b"M-SEARCH * HTTP/1.1\r\nHost: a\r\n\r\n",
        False,
        False,
        "RFC 9112 Section 3.2.4: asterisk-form is only for OPTIONS (llhttp "
        "allows it for SSDP)",
    ),
    "status-below-100": (
        b"HTTP/1.1 099 OK\r\nContent-Length: 0\r\n\r\n",
        True,
        False,
        "RFC 9110 Section 15: valid status codes are 100 through 599",
    ),
    "status-above-599": (
        b"HTTP/1.1 600 X\r\nContent-Length: 0\r\n\r\n",
        True,
        False,
        "RFC 9110 Section 15, as above",
    ),
    "control-in-reason": (
        b"HTTP/1.1 200 O\x01K\r\nContent-Length: 0\r\n\r\n",
        True,
        False,
        "RFC 9112 Section 4: reason-phrase is HTAB, SP, VCHAR and obs-text",
    ),
}


@pytest.mark.parametrize(
    ("wire", "response", "h11r_accepts", "reason"),
    DIFFERENCES.values(),
    ids=DIFFERENCES,
)
def test_known_differences_from_llhttp(
    wire: bytes, response: bool, h11r_accepts: bool, reason: str
) -> None:
    accepted = {
        "h11r": parse_h11r(wire, response=response)[1],
        "llhttp": parse_llhttp(wire, response=response)[1],
    }

    assert accepted == {"h11r": h11r_accepts, "llhttp": not h11r_accepts}, reason


def test_only_h11r_strips_trailing_whitespace_from_field_values() -> None:
    # RFC 9112 Section 5.1: OWS around a field value is excluded by parsers.
    # llhttp reports it and leaves stripping to its caller.
    wire = b"GET / HTTP/1.1\r\nHost: a\r\nX:\t padded \t\r\n\r\n"
    llhttp_values: list[bytes] = []

    class Protocol:
        def on_header(self, name: bytes, value: bytes) -> None:
            llhttp_values.append(value)

    httptools.HttpRequestParser(Protocol()).feed_data(wire)
    messages, _ = parse_h11r(wire, response=False)

    assert llhttp_values == [b"a", b"padded \t"]
    assert messages[0][2] == ((b"Host", b"a"), (b"X", b"padded"))


def test_neither_reads_a_request_after_connection_close() -> None:
    # RFC 9112 Section 9.6: a server MUST NOT process requests received after
    # one with "close". llhttp reports the extra bytes as an error; h11r leaves
    # them unread.
    first = b"GET / HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"
    wire = first + b"GET /2 HTTP/1.1\r\nHost: a\r\n\r\n"

    llhttp_messages, llhttp_accepted = parse_llhttp(wire, response=False)
    h11r_messages, _ = parse_h11r(wire, response=False)

    assert llhttp_messages == h11r_messages == parse_h11r(first, response=False)[0]
    assert llhttp_accepted is False


@pytest.mark.parametrize(
    ("request_wire", "switch"),
    [
        pytest.param(
            b"GET /chat HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\n"
            b"Connection: Upgrade\r\n\r\n",
            (101, [("Upgrade", "websocket"), ("Connection", "Upgrade")]),
            id="upgrade",
        ),
        pytest.param(
            b"CONNECT a:443 HTTP/1.1\r\nHost: a:443\r\n\r\n", (200, []), id="connect"
        ),
    ],
)
def test_both_hand_off_the_same_bytes_after_a_protocol_switch(
    request_wire: bytes, switch: tuple[int, list[tuple[str, str]]]
) -> None:
    wire = request_wire + b"\x00tunnel"
    with pytest.raises(httptools.HttpParserUpgrade) as upgrade:
        httptools.HttpRequestParser(object()).feed_data(wire)
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(wire)

    events = [server.next_event() for _ in range(3)]
    status, headers = switch
    if status == 101:
        server.send_informational_response(status, headers)
    else:
        server.send_response(status, headers)

    assert events[2] is h11r.ReceiveStatus.PAUSED
    assert server.trailing_data == (wire[upgrade.value.args[0] :], False)
    assert server.trailing_data[0] == b"\x00tunnel"


def test_both_hand_off_the_same_bytes_after_a_101_response() -> None:
    wire = (
        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: x\r\n"
        b"Connection: Upgrade\r\n\r\n\x00tunnel"
    )
    with pytest.raises(httptools.HttpParserUpgrade) as upgrade:
        httptools.HttpResponseParser(object()).feed_data(wire)
    client = h11r.Connection(h11r.Role.CLIENT)
    client.send_request(
        "GET", "/", [("Host", "a"), ("Upgrade", "x"), ("Connection", "Upgrade")]
    )
    client.end_of_message()
    client.receive_data(wire)

    events = [client.next_event() for _ in range(2)]

    assert isinstance(events[0], h11r.InformationalResponse)
    assert events[1] is h11r.ReceiveStatus.PAUSED
    assert client.trailing_data == (wire[upgrade.value.args[0] :], False)
