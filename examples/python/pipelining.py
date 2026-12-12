"""Handle pipelined HTTP/1.1 requests without reordering responses.

HTTP pipelining lets a client send another request before receiving the first
response. This example focuses on the server side, so the client is represented
by two complete requests written together to a socket.

HTTP requires pipelined responses to stay in request order. One h11r connection
enforces that order by returning ``NEED_RESPONSE`` until response one is
complete, at which point request two is delivered.
"""

from __future__ import annotations

import socket

import h11r


def next_event(
    connection: h11r.Connection, transport: socket.socket
) -> h11r.Event | h11r.ReceiveStatus:
    while True:
        event = connection.next_event()
        if event is h11r.NEED_DATA:
            connection.receive_data(transport.recv(64 * 1024))
            continue
        return event


def receive_request(
    connection: h11r.Connection, transport: socket.socket
) -> h11r.Request:
    """Read one complete request while handling every possible body fragment."""
    request: h11r.Request | None = None

    while True:
        match next_event(connection, transport):
            case h11r.Request() as head:
                request = head
            case h11r.Data(data):
                # These GET requests have no body. A general server would stream
                # or collect every Data event here instead of ignoring it.
                print(f"server discarded {len(data)} unexpected body bytes")
            case h11r.EndOfMessage():
                if request is None:
                    raise RuntimeError("request ended before its Request event")
                return request
            case h11r.ConnectionClosed():
                raise ConnectionError("client closed before finishing the request")
            case other:
                raise RuntimeError(f"unexpected request event: {other!r}")


def send_text_response(
    connection: h11r.Connection, transport: socket.socket, text: str
) -> None:
    body = text.encode("utf-8")
    transport.sendall(
        connection.send_response(
            200,
            [("Content-Type", "text/plain"), ("Content-Length", str(len(body)))],
        )
        + connection.send_data(body)
        + connection.end_of_message()
    )


def main() -> None:
    client_socket, server_socket = socket.socketpair()
    client_socket.settimeout(2)
    server_socket.settimeout(2)
    server = h11r.Connection(h11r.Role.SERVER)

    try:
        # --8<-- [start:pipeline]
        # One transport write can contain multiple HTTP messages. A server must
        # therefore treat socket reads and protocol events as separate concepts.
        client_socket.sendall(
            b"GET /one HTTP/1.1\r\nHost: example.test\r\n\r\n"
            b"GET /two HTTP/1.1\r\nHost: example.test\r\n\r\n"
        )

        first = receive_request(server, server_socket)
        print(f"server is handling {first.target.decode()}")
        # --8<-- [end:pipeline]

        # --8<-- [start:need_response]
        # Request two is already inside h11r's receive buffer. h11r returns
        # NEED_RESPONSE instead of delivering it early: reading the socket
        # cannot help, because response one has to be finished first.
        wait = server.next_event()
        if wait is not h11r.NEED_RESPONSE:
            raise RuntimeError(f"expected to owe response one, got {wait!r}")

        send_text_response(server, server_socket, "response one")
        # --8<-- [end:need_response]

        # --8<-- [start:second]
        # The end_of_message() of response one completed the first exchange,
        # so the connection has started its next cycle and delivers request two.
        second = receive_request(server, server_socket)
        print(f"server is now handling {second.target.decode()}")
        send_text_response(server, server_socket, "response two")
        print("both pipelined responses were sent in request order")
        # --8<-- [end:second]
    finally:
        client_socket.close()
        server_socket.close()


if __name__ == "__main__":
    main()
