"""Serialize one client request and parse one complete response."""

from __future__ import annotations

import h11r


def main() -> None:
    # --8<-- [start:request]
    client = h11r.Connection(h11r.Role.CLIENT)

    # h11r updates the client state and returns bytes for a transport to write.
    request_bytes = client.send_request(
        "GET",
        "/hello",
        [("Host", "example.test")],
    )
    request_bytes += client.end_of_message()

    print("client would send:")
    print(request_bytes.decode("ascii"), end="")
    # --8<-- [end:request]

    # --8<-- [start:response]
    # A real client would read these bytes from its socket or async stream,
    # possibly in several pieces. Here the "transport" yields them once.
    incoming = iter(
        [
            b"HTTP/1.1 200 OK\r\n"
            b"Content-Type: text/plain; charset=utf-8\r\n"
            b"Content-Length: 17\r\n"
            b"\r\n"
            b"Hello from h11r!\n"
        ]
    )
    # --8<-- [end:response]

    # --8<-- [start:events]
    status_code = None
    response_body = bytearray()

    while True:
        event = client.next_event()

        match event:
            case h11r.Response(status_code=code):
                status_code = code
            case h11r.Data(data=chunk):
                response_body.extend(chunk)
            case h11r.EndOfMessage():
                break
            case h11r.NEED_DATA:
                # Read only when h11r has no complete event. An exhausted
                # transport gives empty bytes, which marks end of file.
                client.receive_data(next(incoming, b""))
            case h11r.ConnectionClosed():
                raise ConnectionError("server closed before finishing the response")

    print(f"client received {status_code} with {bytes(response_body)!r}")
    # --8<-- [end:events]


if __name__ == "__main__":
    main()
