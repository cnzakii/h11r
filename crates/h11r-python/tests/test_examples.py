from __future__ import annotations

import asyncio
import contextlib
import re
import runpy
from pathlib import Path

import h11r
import pytest

ROOT = Path(__file__).parents[3]
EXAMPLES = [
    (
        "first_client.py",
        "client would send:\n"
        "GET /hello HTTP/1.1\r\n"
        "Host: example.test\r\n"
        "\r\n"
        "client received 200 with b'Hello from h11r!\\n'\n",
    ),
    (
        "round_trip.py",
        "server received POST /echo\n"
        "client received 200 with b'ping'\n"
        "connection is ready for another request\n",
    ),
    (
        "streaming_body.py",
        "server started streaming /upload\n"
        "server processed 12 body bytes\n"
        "server processed 13 body bytes\n"
        "server processed 11 body bytes\n"
        "server validated Example-Checksum at EndOfMessage\n"
        "client received upload response 204\n"
        "streamed 36 bytes without collecting the body\n",
    ),
    (
        "pipelining.py",
        "server is handling /one\n"
        "server is now handling /two\n"
        "both pipelined responses were sent in request order\n",
    ),
    (
        "zero_copy_body.py",
        "server received POST /upload\n"
        "server received 55 exact file-region bytes\n"
        "h11r added chunk framing b'37\\r\\n' ... b'\\r\\n'\n"
        "client received upload response 204\n"
        "upload exchange is complete and the connection is reusable\n",
    ),
    (
        "websocket_upgrade.py",
        "server accepted Upgrade request for /chat\n"
        "client received WebSocket text: 'welcome'\n",
    ),
]


@pytest.mark.parametrize(
    ("filename", "expected_output"),
    EXAMPLES,
    ids=[
        "first-client",
        "round-trip",
        "streaming-body",
        "pipelining",
        "zero-copy",
        "websocket-upgrade",
    ],
)
def test_python_example_runs(
    filename: str,
    expected_output: str,
    capsys: pytest.CaptureFixture[str],
) -> None:
    example = ROOT / "examples" / "python" / filename

    runpy.run_path(str(example), run_name="__main__")

    assert capsys.readouterr().out == expected_output


async def next_async_event(
    connection: h11r.Connection,
    reader: asyncio.StreamReader,
) -> object:
    while True:
        event = connection.next_event()
        if event is h11r.NEED_DATA:
            connection.receive_data(await reader.read(64 * 1024))
            continue
        return event


async def receive_final_response(
    connection: h11r.Connection,
    reader: asyncio.StreamReader,
) -> tuple[h11r.Response, bytes]:
    response: h11r.Response | None = None
    body = bytearray()

    while True:
        event = await next_async_event(connection, reader)
        if isinstance(event, h11r.InformationalResponse):
            continue
        if isinstance(event, h11r.Response):
            response = event
        elif isinstance(event, h11r.Data):
            body.extend(event.data)
        elif isinstance(event, h11r.EndOfMessage):
            if response is None:
                raise RuntimeError("response ended before its Response event")
            return response, bytes(body)
        elif isinstance(event, h11r.ConnectionClosed):
            raise ConnectionError("server closed before finishing the response")
        else:
            raise RuntimeError(f"unexpected response event: {event!r}")


def test_asyncio_server_runs_complete_connection_flow() -> None:
    example = ROOT / "examples" / "python" / "asyncio_server.py"
    namespace = runpy.run_path(str(example))
    handle_connection = namespace["handle_connection"]

    async def exercise_server() -> None:
        server = await asyncio.start_server(handle_connection, "127.0.0.1", 0)
        if not server.sockets:
            raise RuntimeError("asyncio did not create a listening socket")
        port = server.sockets[0].getsockname()[1]

        try:
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
            client = h11r.Connection(h11r.Role.CLIENT)

            request = client.send_request(
                "POST",
                "/echo",
                [
                    ("Host", "example.test"),
                    ("Content-Length", "5"),
                    ("Expect", "100-continue"),
                ],
            )
            writer.write(request)
            await writer.drain()

            informational = await next_async_event(client, reader)
            assert isinstance(informational, h11r.InformationalResponse)
            assert informational.status_code == 100

            writer.write(client.send_data(b"hello") + client.end_of_message())
            await writer.drain()
            response, body = await receive_final_response(client, reader)
            assert response.status_code == 200
            assert body == b"hello"

            writer.write(
                client.send_request("GET", "/missing", [("Host", "example.test")])
                + client.end_of_message()
            )
            await writer.drain()
            response, body = await receive_final_response(client, reader)
            assert response.status_code == 404
            assert body == b"not found\n"

            writer.write(
                client.send_request("HEAD", "/", [("Host", "example.test")])
                + client.end_of_message()
            )
            await writer.drain()
            response, body = await receive_final_response(client, reader)
            assert response.status_code == 200
            assert body == b""
            assert (b"Content-Length", b"42") in response.headers

            writer.write(
                client.send_request("PUT", "/", [("Host", "example.test")])
                + client.end_of_message()
            )
            await writer.drain()
            response, body = await receive_final_response(client, reader)
            assert response.status_code == 405
            assert body == b"method not allowed\n"
            assert (b"Allow", b"GET, HEAD") in response.headers

            writer.close()
            await writer.wait_closed()

            bad_reader, bad_writer = await asyncio.open_connection("127.0.0.1", port)
            bad_writer.write(b"NOT HTTP\r\n\r\n")
            await bad_writer.drain()
            error_response = await bad_reader.read()
            assert error_response.startswith(b"HTTP/1.1 400 Bad Request\r\n")
            assert b"\r\nConnection: close\r\n" in error_response
            assert error_response.endswith(b"invalid HTTP request\n")
            bad_writer.close()
            await bad_writer.wait_closed()

            # RFC 9110 Section 8.6: a list of identical Content-Length values
            # is one length, which the server reads from content_length.
            dup_reader, dup_writer = await asyncio.open_connection("127.0.0.1", port)
            dup_writer.write(
                b"POST /echo HTTP/1.1\r\nHost: example.test\r\n"
                b"Content-Length: 5, 5\r\nConnection: close\r\n\r\nhello"
            )
            await dup_writer.drain()
            echoed = await dup_reader.read()
            assert echoed.startswith(b"HTTP/1.1 200 OK\r\n")
            assert echoed.endswith(b"\r\n\r\nhello")
            dup_writer.close()
            await dup_writer.wait_closed()

            # An oversized declared length is refused before 100 Continue, and
            # an oversized chunked upload once its data passes the limit.
            limit = namespace["MAX_REQUEST_BODY"]
            uploads = [
                b"POST /echo HTTP/1.1\r\nHost: example.test\r\nExpect: 100-continue\r\n"
                + f"Content-Length: {limit + 1}\r\n\r\n".encode(),
                b"POST /echo HTTP/1.1\r\nHost: example.test\r\n"
                + b"Transfer-Encoding: chunked\r\n\r\n"
                + f"{limit + 1:x}\r\n".encode()
                + b"x" * (limit + 1)
                + b"\r\n0\r\n\r\n",
            ]
            for upload in uploads:
                big_reader, big_writer = await asyncio.open_connection(
                    "127.0.0.1", port
                )
                big_writer.write(upload)
                # The server may close before it has read the whole upload.
                with contextlib.suppress(ConnectionError):
                    await big_writer.drain()
                too_large = await big_reader.read()
                # The reason phrase comes from HTTPStatus, which renamed 413 in 3.13.
                assert too_large.startswith(b"HTTP/1.1 413 ")
                assert b"\r\nConnection: close\r\n" in too_large
                big_writer.close()
                with contextlib.suppress(ConnectionError):
                    await big_writer.wait_closed()
        finally:
            server.close()
            await server.wait_closed()

    asyncio.run(asyncio.wait_for(exercise_server(), timeout=2))


def test_websocket_upgrade_accepts_recombined_list_fields() -> None:
    example = ROOT / "examples" / "python" / "websocket_upgrade.py"
    websocket_accept = runpy.run_path(str(example))["websocket_accept"]
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(
        b"GET /chat HTTP/1.1\r\n"
        b"Host: example.test\r\n"
        b"Connection: keep-alive\r\n"
        b"Connection: Upgrade\r\n"
        b"Upgrade: example-protocol, websocket\r\n"
        b"Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
        b"Sec-WebSocket-Version: 13\r\n"
        b"\r\n"
    )

    request = server.next_event()
    assert isinstance(request, h11r.Request)
    assert websocket_accept(request) == b"s3pPLMBiTxaQ9kYGzzhZRbK+xOo="


def test_readme_quick_look_prints_its_documented_output(
    capsys: pytest.CaptureFixture[str],
) -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    match = re.search(r"```python\n(.*?)```\n\n```text\n(.*?)```", readme, re.S)
    assert match is not None
    source, expected_output = match.groups()

    exec(compile(source, "README.md", "exec"), {})

    assert capsys.readouterr().out == expected_output
