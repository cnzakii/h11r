"""Exchanges with real HTTP/1.1 peers over localhost sockets.

curl is the client most HTTP servers are checked against, and Node.js's
``http`` module a widely deployed server; both ship on GitHub's hosted runners.
Each test skips when its peer is not on ``PATH``.
"""

from __future__ import annotations

import shutil
import socket
import subprocess
from concurrent.futures import ThreadPoolExecutor

import h11r
import pytest

CURL = shutil.which("curl")
NODE = shutil.which("node")
TIMEOUT = 10

NODE_SERVER = """
const http = require("http");
const server = http.createServer((req, res) => {
  const chunks = [Buffer.from(`${req.method} ${req.url} `)];
  req.on("data", (chunk) => chunks.push(chunk));
  req.on("end", () => {
    const body = Buffer.concat(chunks);
    if (req.url === "/chunked") {
      res.writeHead(200, { Trailer: "X-Echo" });
      res.write(body.subarray(0, 4));
      res.write(body.subarray(4));
      res.addTrailers({ "X-Echo": req.trailers["x-checksum"] ?? "" });
      res.end();
    } else {
      res.writeHead(200, { "Content-Length": body.length });
      res.end(body);
    }
  });
});
server.listen(0, "127.0.0.1", () => console.log(server.address().port));
"""


def next_event(connection: h11r.Connection, transport: socket.socket) -> object:
    while True:
        event = connection.next_event()
        if event is not h11r.ReceiveStatus.NEED_DATA:
            return event
        connection.receive_data(transport.recv(65536))


def serve_echo(listener: socket.socket) -> int:
    """Answer each request on one connection with its method, target and body.

    Returns the number of requests served before the client closed.
    """
    transport, _ = listener.accept()
    with transport:
        transport.settimeout(TIMEOUT)
        connection = h11r.Connection(h11r.Role.SERVER)
        served = 0
        while True:
            event = next_event(connection, transport)
            if isinstance(event, h11r.ConnectionClosed):
                return served
            assert isinstance(event, h11r.Request), event
            if connection.client_is_waiting_for_100_continue:
                transport.sendall(connection.send_informational_response(100))
            body = b"%s %s " % (event.method, event.target)
            while not isinstance(
                event := next_event(connection, transport), h11r.EndOfMessage
            ):
                assert isinstance(event, h11r.Data), event
                body += event.data
            # Alternate the two framings so curl reads both.
            if served % 2:
                head = connection.send_response(200, [("Transfer-Encoding", "chunked")])
                wire = (
                    head
                    + connection.send_data(body[:4])
                    + connection.send_data(body[4:])
                )
            else:
                head = connection.send_response(
                    200, [("Content-Length", str(len(body)))]
                )
                wire = head + connection.send_data(body)
            transport.sendall(wire + connection.end_of_message())
            served += 1
            connection.start_next_cycle()


@pytest.mark.skipif(CURL is None, reason="curl is not on PATH")
def test_curl_reuses_one_connection_to_an_h11r_server() -> None:
    assert CURL is not None
    with (
        socket.create_server(("127.0.0.1", 0)) as listener,
        ThreadPoolExecutor() as pool,
    ):
        listener.settimeout(TIMEOUT)
        url = f"http://127.0.0.1:{listener.getsockname()[1]}"
        server = pool.submit(serve_echo, listener)

        # The server accepts one connection, so curl must keep it alive. Without
        # a 100 (Continue), curl would wait out its expect timeout and time out.
        curl = subprocess.run(
            [CURL, "--silent", "--show-error", f"{url}/one", "--next"]
            + ["--header", "Transfer-Encoding: chunked"]
            + ["--data-binary", "chunked body", f"{url}/two", "--next"]
            + ["--header", "Expect: 100-continue"]
            + ["--expect100-timeout", str(2 * TIMEOUT)]
            + ["--data-binary", "waited", f"{url}/three"],
            capture_output=True,
            timeout=TIMEOUT,
            check=False,
        )

        assert (curl.returncode, curl.stderr) == (0, b"")
        assert curl.stdout == b"GET /one POST /two chunked bodyPOST /three waited"
        assert server.result(timeout=TIMEOUT) == 3


@pytest.mark.skipif(NODE is None, reason="Node.js is not on PATH")
def test_h11r_client_exchanges_with_a_node_server() -> None:
    assert NODE is not None
    node = subprocess.Popen(
        [NODE, "-e", NODE_SERVER], stdout=subprocess.PIPE, text=True
    )
    try:
        assert node.stdout is not None
        port = int(node.stdout.readline())
        with socket.create_connection(
            ("127.0.0.1", port), timeout=TIMEOUT
        ) as transport:
            client = h11r.Connection(h11r.Role.CLIENT)

            def exchange(
                target: str,
                headers: list[tuple[str, str]],
                body: bytes,
                trailers: list[tuple[str, str]] | None = None,
            ) -> list[object]:
                wire = client.send_request(
                    "POST", target, [("Host", "node.test"), *headers]
                )
                transport.sendall(
                    wire + client.send_data(body) + client.end_of_message(trailers)
                )
                events = [next_event(client, transport)]
                while not isinstance(events[-1], h11r.EndOfMessage):
                    events.append(next_event(client, transport))
                return events

            chunked = exchange(
                "/chunked",
                [("Transfer-Encoding", "chunked"), ("Trailer", "X-Checksum")],
                b"streamed",
                [("X-Checksum", "abc")],
            )
            client.start_next_cycle()
            fixed = exchange("/fixed", [("Content-Length", "5")], b"fixed")
            client.start_next_cycle()
            closing = exchange(
                "/last", [("Content-Length", "0"), ("Connection", "close")], b""
            )
            closed = next_event(client, transport)

        assert isinstance(chunked[0], h11r.Response)
        assert chunked[0].headers.get("Transfer-Encoding") == b"chunked"
        assert b"".join(e.data for e in chunked if isinstance(e, h11r.Data)) == (
            b"POST /chunked streamed"
        )
        assert chunked[-1] == h11r.EndOfMessage([("X-Echo", "abc")])
        assert isinstance(fixed[0], h11r.Response)
        assert b"".join(e.data for e in fixed if isinstance(e, h11r.Data)) == (
            b"POST /fixed fixed"
        )
        assert isinstance(closing[0], h11r.Response) and not client.keep_alive
        assert isinstance(closed, h11r.ConnectionClosed)
    finally:
        node.kill()
        node.wait()
        if node.stdout is not None:
            node.stdout.close()
