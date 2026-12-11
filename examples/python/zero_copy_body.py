"""Move HTTP bodies while avoiding copies at the h11r boundary.

Sending: ``send_data()`` returns one convenient ``bytes`` object containing
framing and body data. ``send_data_parts(proxy)`` instead reads the proxy's
declared byte size and returns framing around the identical object so the
transport can write the three pieces in order and use ``socket.sendfile()`` for
the body.

Receiving: pass the ``bytes`` that ``socket.recv()`` returns straight to
``receive_data()``. Body bytes that arrive whole are not copied: the ``Data``
event holds the same object. A ``bytearray`` or ``memoryview``, as filled by
``socket.recv_into()``, is copied once before it is read.

Actual kernel zero-copy depends on the transport and operating system. h11r is
Sans-I/O: it never opens the file, owns its descriptor, or calls ``sendfile()``.
"""

from __future__ import annotations

import socket
import tempfile
from dataclasses import dataclass
from typing import BinaryIO

import h11r

READ_SIZE = 64 * 1024


# --8<-- [start:region]
@dataclass(frozen=True)
class FileRegion:
    """A transport-owned file and the byte range to send from it."""

    file: BinaryIO
    offset: int
    nbytes: int
    # --8<-- [end:region]


def send_file_region(transport: socket.socket, region: FileRegion) -> None:
    """Send the whole region, accounting for partial transport writes."""
    offset = region.offset
    remaining = region.nbytes
    while remaining:
        sent = transport.sendfile(region.file, offset=offset, count=remaining)
        if sent == 0:
            raise ConnectionError("file ended before the declared region length")
        offset += sent
        remaining -= sent


# --8<-- [start:recv]
def next_event(
    connection: h11r.Connection, transport: socket.socket
) -> h11r.Event | h11r.ReceiveStatus:
    while True:
        event = connection.next_event()
        if event is h11r.NEED_DATA:
            # recv() returns empty bytes on a closed transport, which marks EOF.
            connection.receive_data(transport.recv(READ_SIZE))
            continue
        return event
    # --8<-- [end:recv]


def receive_body(connection: h11r.Connection, transport: socket.socket) -> bytes:
    """Consume one request and return all of its body fragments."""
    body = bytearray()
    request_received = False

    while True:
        event = next_event(connection, transport)

        if isinstance(event, h11r.Request):
            request_received = True
            print(f"server received {event.method.decode()} {event.target.decode()}")
        elif isinstance(event, h11r.Data):
            body.extend(event.data)
        elif isinstance(event, h11r.EndOfMessage):
            if not request_received:
                raise RuntimeError("request ended before its Request event")
            return bytes(body)
        elif isinstance(event, h11r.ConnectionClosed):
            raise ConnectionError("client closed before finishing the upload")
        else:
            raise RuntimeError(f"unexpected upload event: {event!r}")


def receive_response(connection: h11r.Connection, transport: socket.socket) -> None:
    """Consume the final response so the HTTP exchange is actually complete."""
    response_received = False

    while True:
        event = next_event(connection, transport)

        if isinstance(event, h11r.InformationalResponse):
            print(f"client received informational response {event.status_code}")
        elif isinstance(event, h11r.Response):
            response_received = True
            print(f"client received upload response {event.status_code}")
        elif isinstance(event, h11r.Data):
            print(f"client received {len(event.data)} response body bytes")
        elif isinstance(event, h11r.EndOfMessage):
            if not response_received:
                raise RuntimeError("response ended before its Response event")
            return
        elif isinstance(event, h11r.ConnectionClosed):
            raise ConnectionError("server closed before finishing the response")
        else:
            raise RuntimeError(f"unexpected response event: {event!r}")


def main() -> None:
    client_socket, server_socket = socket.socketpair()
    client_socket.settimeout(2)
    server_socket.settimeout(2)
    client = h11r.Connection(h11r.Role.CLIENT)
    server = h11r.Connection(h11r.Role.SERVER)

    try:
        # Chunked encoding makes the framing bytes visible: h11r will produce a
        # hexadecimal chunk length before the body and CRLF after it.
        client_socket.sendall(
            client.send_request(
                "POST",
                "/upload",
                [("Host", "example.test"), ("Transfer-Encoding", "chunked")],
            )
        )

        body = b"a body read directly from a transport-owned file region"
        with tempfile.TemporaryFile() as body_file:
            body_file.write(b"ignored prefix:" + body + b":ignored suffix")
            body_file.flush()
            region = FileRegion(
                body_file, offset=len(b"ignored prefix:"), nbytes=len(body)
            )
            # --8<-- [start:parts]
            prefix, unchanged_region, suffix = client.send_data_parts(region)

            # The middle object is the identical proxy. Preserve this order and
            # finish a partial file send before writing the suffix. If that is
            # impossible, discard the connection because h11r already accounted
            # for exactly region.nbytes body bytes.
            client_socket.sendall(prefix)
            send_file_region(client_socket, unchanged_region)
            client_socket.sendall(suffix)
            client_socket.sendall(client.end_of_message())
            # --8<-- [end:parts]

            received_body = receive_body(server, server_socket)
            if received_body != body:
                raise RuntimeError("the server received different body bytes")
            print(f"server received {len(received_body)} exact file-region bytes")
            print(f"h11r added chunk framing {prefix!r} ... {suffix!r}")

        # Finish both sides of the HTTP exchange. Closing immediately after the
        # upload would leave the client unaware of whether the server accepted it.
        server_socket.sendall(server.send_response(204))
        server_socket.sendall(server.end_of_message())
        receive_response(client, client_socket)

        if not (client.keep_alive and server.keep_alive):
            raise RuntimeError("the exchange asked to close the connection")
        print("upload exchange is complete and the connection is reusable")
    finally:
        client_socket.close()
        server_socket.close()


if __name__ == "__main__":
    main()
