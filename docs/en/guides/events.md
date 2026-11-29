---
title: Handle events
description: What next_event() returns, in which order, and what each event and receive status asks of your program.
---

# Handle events

Pass each received byte string to `receive_data()`, then call `next_event()`
until it returns a `ReceiveStatus`. This page lists what it can return and
what each result asks of your program.

## Events and statuses

| `next_event()` returns | Meaning | What to do |
| --- | --- | --- |
| `Request` | a request head (server) | start handling the request |
| `InformationalResponse` | a 1xx response head (client) | note it; the final response follows |
| `Response` | a final response head (client) | start handling the response |
| `Data` | a piece of the body | process or store `data` |
| `EndOfMessage` | the message is complete, with any `trailers` | finish the message |
| `ConnectionClosed` | the peer closed the connection cleanly | close your side |
| `ReceiveStatus.NEED_DATA` | no complete event is buffered | read the transport, pass the bytes in |
| `ReceiveStatus.PAUSED` | HTTP stopped at a boundary | finish the cycle, or hand off the connection |

A message is always a head, zero or more `Data` events, then `EndOfMessage`.
Only a client sees `InformationalResponse`, and only before the final
`Response`.

## Reads and events do not line up

One read can hold part of an event, or several complete messages. One body
can arrive as any number of `Data` events, whatever its framing. Recognize
the end of a message by `EndOfMessage`, never by the length of a read.

`Data.chunk_start` and `Data.chunk_end` say whether a piece begins or ends a
chunk, when the peer used chunked transfer coding. Most programs ignore them.

## End of file

When a read returns `b""`, pass it to `receive_data()`. If the peer closed
between messages, the next event is `ConnectionClosed`. If it closed in the
middle of a message whose length was declared, `next_event()` raises
`RemoteProtocolError`, so a truncated body is never taken for a complete one
([RFC 9112 §8](https://www.rfc-editor.org/rfc/rfc9112#section-8)).

## NEED_DATA and PAUSED

Reading more bytes satisfies `NEED_DATA`. It cannot move `PAUSED` on, so a
loop that reads on `PAUSED` waits forever. `PAUSED` appears:

- after a complete request on a server, while its response is unfinished; a
  pipelined request may already be buffered behind it
  ([Reuse a connection](connection-reuse.md));
- after a successful Upgrade or CONNECT, where the next bytes belong to
  another protocol ([Protocol handoff](../advanced/protocol-handoff.md)).

Bytes received while `PAUSED` stay buffered until the program acts.

## Header and trailer fields

Heads and trailers carry `Headers`: a sequence of `(name, value)` byte pairs
in the order they arrived, with repeated fields kept.

- `headers.get("content-type")` returns the first value, or `None`.
- `headers.get_all("vary")` returns every value, in order.

Both match the name case-insensitively, as field names are
([RFC 9110 §5.1](https://www.rfc-editor.org/rfc/rfc9110#section-5.1)).
A `Headers` object compares equal to a tuple of the same pairs.

## Transfer codings

h11r removes only the framing RFC 9112 defines. It decodes `chunked`, and
leaves any other transfer coding in the `Data` bytes for the application:
with `Transfer-Encoding: gzip, chunked`, the body is still gzip-compressed.

A response whose last transfer coding is not `chunked` has no declared length,
so its body ends when the server closes the connection. A request in that
form is rejected, because its end cannot be found
([RFC 9112 §6.3](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)).

## Next steps

- [Reuse a connection](connection-reuse.md) uses `PAUSED` to keep pipelined
  responses in order.
- The [events reference](../reference/events.md) for every field.
