"""Send one HTTP/1.1 request and response over a synchronous byte stream.

This example keeps a client and a server in one process so the complete flow is
visible in one file. ``socket.socketpair()`` supplies the transport; h11r only
turns send calls into wire bytes and received bytes into HTTP events.

A real client and server would own separate sockets and would also need timeout,
cancellation, logging, and application-specific error handling.
"""

from __future__ import annotations

import socket

import h11r


# --8<-- [start:next_event]
def next_event(
    connection: h11r.Connection, transport: socket.socket
) -> h11r.Event | h11r.ReceiveStatus:
    """Return the next buffered event, reading only when h11r needs data."""
    while True:
        # Always ask h11r first. A previous socket read may have contained
        # several HTTP events, so reading again here could block unnecessarily.
        event = connection.next_event()

        if event is h11r.NEED_DATA:
            # recv() returning b"" means EOF. Passing that empty value to h11r
            # lets the connection produce ConnectionClosed or report a
            # truncated message instead of silently losing the close event.
            connection.receive_data(transport.recv(64 * 1024))
            continue

        return event
    # --8<-- [end:next_event]


# --8<-- [start:receive_request]
def receive_request(
    connection: h11r.Connection, transport: socket.socket
) -> tuple[h11r.Request, bytes]:
    """Receive one complete request and collect its body."""
    request: h11r.Request | None = None
    body = bytearray()

    while True:
        match next_event(connection, transport):
            case h11r.Request() as head:
                request = head
                print(f"server received {head.method.decode()} {head.target.decode()}")
            case h11r.Data(data):
                # A body may arrive as any number of Data events. Applications
                # must not assume one network read maps to one Data event.
                body.extend(data)
            case h11r.EndOfMessage():
                if request is None:
                    raise RuntimeError("request ended before its Request event")
                return request, bytes(body)
            case h11r.ConnectionClosed():
                raise ConnectionError("client closed before finishing the request")
            case other:
                raise RuntimeError(f"unexpected request event: {other!r}")
    # --8<-- [end:receive_request]


def receive_response(
    connection: h11r.Connection, transport: socket.socket
) -> tuple[h11r.Response, bytes]:
    """Receive one complete final response and collect its body."""
    response: h11r.Response | None = None
    body = bytearray()

    while True:
        match next_event(connection, transport):
            case h11r.InformationalResponse(status_code):
                # 1xx responses can precede the final response. This demo does
                # not need to act on them, but a real client should not mistake
                # one for the final response.
                print(f"client received informational response {status_code}")
            case h11r.Response() as head:
                response = head
            case h11r.Data(data):
                body.extend(data)
            case h11r.EndOfMessage():
                if response is None:
                    raise RuntimeError("response ended before its Response event")
                return response, bytes(body)
            case h11r.ConnectionClosed():
                raise ConnectionError("server closed before finishing the response")
            case other:
                raise RuntimeError(f"unexpected response event: {other!r}")


def main() -> None:
    # --8<-- [start:setup]
    client_socket, server_socket = socket.socketpair()
    client_socket.settimeout(2)
    server_socket.settimeout(2)

    # Each object tracks one endpoint's view of the same HTTP connection.
    client = h11r.Connection(h11r.Role.CLIENT)
    server = h11r.Connection(h11r.Role.SERVER)
    # --8<-- [end:setup]

    try:
        # --8<-- [start:request]
        # Sending methods update h11r's state and return wire bytes. The caller
        # must write every returned byte to its transport in the same order.
        client_socket.sendall(
            client.send_request(
                "POST",
                "/echo",
                [("Host", "example.test"), ("Content-Length", "4")],
            )
        )
        client_socket.sendall(client.send_data(b"ping"))
        client_socket.sendall(client.end_of_message())
        # --8<-- [end:request]

        # --8<-- [start:response]
        _request, request_body = receive_request(server, server_socket)

        # Echo the request body. Content-Length tells the peer exactly where
        # this response ends, which makes the connection reusable afterward.
        server_socket.sendall(
            server.send_response(
                200,
                [("Content-Length", str(len(request_body)))],
            )
        )
        server_socket.sendall(server.send_data(request_body))
        server_socket.sendall(server.end_of_message())
        # --8<-- [end:response]

        # --8<-- [start:client]
        response, response_body = receive_response(client, client_socket)
        print(f"client received {response.status_code} with {response_body!r}")
        # --8<-- [end:client]

        # --8<-- [start:reuse]
        # Both messages are complete on each side, so each connection has
        # already started its next cycle. keep_alive is the one thing to check
        # before sending another request on the same transport.
        if not (client.keep_alive and server.keep_alive):
            raise RuntimeError("the exchange asked to close the connection")
        print("connection is ready for another request")
        # --8<-- [end:reuse]
    finally:
        client_socket.close()
        server_socket.close()


if __name__ == "__main__":
    main()
