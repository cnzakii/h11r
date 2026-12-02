---
title: A client/server round trip
description: Run a client and a server over a real byte stream, echo a request body, and prepare the connection for the next request.
---

# Run a client/server round trip

By the end of this tutorial you will have a client that sends `POST /echo`
with a body, a server that sends the body back, and two endpoints ready for
another request on the same connection. The bytes move through a real socket
pair, so a read can return part of a message or several messages at once.

## Before you start

- Complete [Your first request](first-request.md). This tutorial works in the
  same `h11r-tour` directory.

## Run the round trip

Save this program as `round_trip.py` in `h11r-tour`:

```python title="round_trip.py"
--8<-- "examples/python/round_trip.py"
```

Run it:

```console
python round_trip.py
```

It prints:

```text
server received POST /echo
client received 200 with b'ping'
connection is ready for another request
```

`socket.socketpair()` returns two connected sockets in one process, so no
port is opened and no server is contacted. The next sections explain the
program in the order it runs, with code copied from `round_trip.py`, so there
is nothing more to type.

## Create the transport and both endpoints

```python
--8<-- "examples/python/round_trip.py:setup"
```

Bytes written to `client_socket` are read from `server_socket`, and the other
way round. Each side gets its own `Connection`: the two objects share no
state, and each tracks the same exchange from its own side.

## Send the request

```python
--8<-- "examples/python/round_trip.py:request"
```

The request is a head, its body and its end, and each call returns the bytes
for its part. `Content-Length: 4` tells the server where the body ends
([RFC 9112 §6.3](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)).

Write every returned value, in the order it was returned. Each call has
already updated the client's state, so bytes that are dropped or reordered
leave the client describing a message the server never received.

## Read only when h11r needs data

```python
--8<-- "examples/python/round_trip.py:next_event"
```

Ask h11r for an event before reading the socket. One `recv()` may have
delivered several events, and reading again while they wait could block.
`h11r.NEED_DATA` says no complete event is buffered, so only then does the
helper read.

When the peer closes, `recv()` returns `b""`. Passing it to `receive_data()`
lets h11r tell a clean close from a truncated message.

## Receive the request on the server

```python
--8<-- "examples/python/round_trip.py:receive_request"
```

The server sees `Request`, any number of `Data` events, then `EndOfMessage`.
How the transport splits the bytes decides how many `Data` events arrive, so
the server collects the body until `EndOfMessage`. `ConnectionClosed` means
the client closed before the request ended.

`NEED_DATA` is one of two waits. The other, `NEED_RESPONSE`, tells a server
to finish its response before anything else can be delivered;
[Reuse a connection](../guides/connection-reuse.md) shows where it appears.

## Send the response

```python
--8<-- "examples/python/round_trip.py:response"
```

The server echoes the body it collected. `Content-Length` again marks the end
of the body, which keeps the connection reusable after the response.

## Receive the response on the client

```python
--8<-- "examples/python/round_trip.py:client"
```

`receive_response()` follows the same pattern on the client. It also accepts
`InformationalResponse`: 1xx responses can come before the final one
([RFC 9110 §15.2](https://www.rfc-editor.org/rfc/rfc9110#section-15.2)), and
a client must not mistake one for it.

## Prepare for the next request

```python
--8<-- "examples/python/round_trip.py:reuse"
```

An HTTP/1.1 connection carries one request and response after another
([RFC 9112 §9.3](https://www.rfc-editor.org/rfc/rfc9112#section-9.3)).
Once the request and the response are both complete, each endpoint is ready
for the next exchange by itself; the sockets stay open. `keep_alive` says
whether the exchange allows that, so check it before sending another
request.

To see the body travel, change the highlighted lines of the request to send
`b"hello"` with a `Content-Length` of `5`:

```python hl_lines="7 10"
--8<-- "examples/python/round_trip.py:request"
```

Run the program again; the second line now ends with `b'hello'`.

## Recap

- Ask `next_event()` first, and read the transport only on `NEED_DATA`.
- Pass `b""` to `receive_data()` when the transport reaches end of file.
- A body arrives as any number of `Data` events; `EndOfMessage` ends the
  message.
- Once both messages are complete and `keep_alive` is true, the connection is
  ready for the next request.

## Next steps

- [Stream a message body](streaming-body.md) sends and receives a body in
  pieces, with trailer fields.
- [Serve with asyncio](../guides/asyncio-server.md) puts the same loop on
  asyncio streams.
