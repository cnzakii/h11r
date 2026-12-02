---
title: Stream a message body
description: Send a request body in pieces with chunked transfer coding, process it piece by piece, and check a trailer field at the end.
---

# Stream a message body

By the end of this tutorial you will have a client that uploads a body in
three pieces it produces one at a time, and a server that checks the body
against a checksum sent after it, without ever holding the whole body. Along
the way you will see chunked transfer coding and trailer fields.

## Before you start

- Complete [A client/server round trip](round-trip.md). This tutorial works
  in the same `h11r-tour` directory.

## Run the upload

Save this program as `streaming_body.py` in `h11r-tour`:

```python title="streaming_body.py"
--8<-- "examples/python/streaming_body.py"
```

Run it:

```console
python streaming_body.py
```

It prints:

```text
server started streaming /upload
server processed 12 body bytes
server processed 13 body bytes
server processed 11 body bytes
server validated Example-Checksum at EndOfMessage
client received upload response 204
streamed 36 bytes without collecting the body
```

To keep the focus on the body, the program hands each value the client
returns straight to the server instead of using a socket. The next sections
explain it part by part, with code copied from `streaming_body.py`, so there
is nothing more to type.

## Send the body in pieces

```python
--8<-- "examples/python/streaming_body.py:upload_wire"
```

A client that does not know the body's length in advance sends it with
`Transfer-Encoding: chunked`: each piece goes out as a chunk with its own
length, and a zero-length chunk ends the body
([RFC 9112 §7.1](https://www.rfc-editor.org/rfc/rfc9112#section-7.1)).
Each `send_data()` call returns one framed chunk at once, so the client can
write it before it produces the next piece.

Fields known only after the body, such as this checksum, travel as trailer
fields after the last chunk
([RFC 9112 §7.1.2](https://www.rfc-editor.org/rfc/rfc9112#section-7.1.2)).
`end_of_message()` takes them as its argument. The `Trailer` header field
announces which fields will follow
([RFC 9110 §6.6.2](https://www.rfc-editor.org/rfc/rfc9110#section-6.6.2)).

## Take the events that are ready

```python
--8<-- "examples/python/streaming_body.py:available_events"
```

This helper does no I/O. It returns the events the received bytes already
complete and stops at a wait such as `NEED_DATA`, leaving the next read to
the caller.

## Process each piece as it arrives

```python
--8<-- "examples/python/streaming_body.py:server"
```

The server updates its checksum for each `Data` event and keeps only the
running count. The trailer fields arrive on `EndOfMessage`, after the last
`Data` event, so that is where the checksum is compared. `Headers.get_all()`
returns every value of a field, matching its name case-insensitively.

Here the three pieces happen to arrive as three events, but a transport can
split or join them on the way; a program must accept any number of `Data`
events.

## Finish the exchange

```python
--8<-- "examples/python/streaming_body.py:response"
```

A `204` response has no body
([RFC 9110 §15.3.5](https://www.rfc-editor.org/rfc/rfc9110#section-15.3.5)),
so the server sends only the head and the end. Once both messages are
complete, both sides have started the next cycle.

## Recap

- `send_data()` returns each piece framed and ready to write; with
  `Transfer-Encoding: chunked`, the body's length need not be known first.
- `end_of_message()` sends trailer fields, and `EndOfMessage.trailers`
  receives them.
- Handle any number of `Data` events and finish at `EndOfMessage`.

## Next steps

- [Serve with asyncio](../guides/asyncio-server.md) runs a server on asyncio
  streams.
- [Handle events](../guides/events.md) lists every event and wait.
