---
title: Handle events
description: What next_event() returns, in which order, and what each event and each wait asks of your program.
---

# Handle events

Pass each received byte string to `receive_data()`, then call `next_event()`
until it returns a wait. This page lists what it can return and what each
result asks of your program.

## Events, waits and the end

`next_event()` returns one of three kinds of result.

An event happened once and carries data. Each is returned exactly once:

| Event | Meaning | What to do |
| --- | --- | --- |
| `Request` | a request head (server) | start handling the request |
| `InformationalResponse` | a 1xx response head (client) | note it; the final response follows |
| `Response` | a final response head (client) | start handling the response |
| `Data` | a piece of the body | process or store `data` |
| `EndOfMessage` | the message is complete, with any `trailers` | finish the message |
| `ConnectionClosed` | the peer closed the connection cleanly | close your side |
| `ProtocolSwitched` | another protocol took the connection | give `trailing_data` and the transport to it |

A wait means there is no event now, and says why. It is returned again until
its reason is gone:

| Wait | Meaning | What to do |
| --- | --- | --- |
| `NEED_DATA` | no complete event is buffered | read the transport, pass the bytes in |
| `NEED_RESPONSE` | the server owes its response; servers only | finish sending the response; do not read |

HTTP is over once `next_event()` has returned `ConnectionClosed` or
`ProtocolSwitched`, or raised `RemoteProtocolError`. From then on both
`next_event()` and `receive_data()` raise `LocalProtocolError`.

A message is always a head, zero or more `Data` events, then `EndOfMessage`.
Only a client sees `InformationalResponse`, and only before the final
`Response`.

`match` reads all three kinds in one place:

```python
match connection.next_event():
    case h11r.Request() as request:
        ...
    case h11r.Data(data):
        ...
    case h11r.EndOfMessage():
        ...
    case h11r.NEED_DATA:
        connection.receive_data(transport.recv(65536))
    case h11r.NEED_RESPONSE:
        ...  # finish sending the response
    case h11r.ConnectionClosed() | h11r.ProtocolSwitched():
        ...  # HTTP is over: stop polling
```

`h11r.NEED_DATA` and `h11r.NEED_RESPONSE` are the two members of
`ReceiveStatus`, under shorter names.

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

## NEED_DATA and NEED_RESPONSE

Reading more bytes satisfies `NEED_DATA`. It cannot satisfy `NEED_RESPONSE`,
so a loop that reads on `NEED_RESPONSE` waits forever. Only a server sees
`NEED_RESPONSE`, and it has one meaning: the request is complete and the
response is not. That happens in two situations:

- a pipelined request is already buffered behind the current one, and is
  delivered once the response has ended
  ([Reuse a connection](connection-reuse.md));
- the request proposed an Upgrade or CONNECT switch, which the server accepts
  with a `101` or `2xx` response or declines with any other final response
  ([Protocol handoff](../advanced/protocol-handoff.md)).

Bytes received meanwhile stay buffered. A server that has read a complete
request and sees `NEED_DATA` instead may read on while it prepares the
response, for example to notice the peer closing.

## After the last event

`ConnectionClosed` and `ProtocolSwitched` are each the last event of a
connection. `ProtocolSwitched` follows a `101` response, or a `2xx` response
to CONNECT, and carries the bytes received after the HTTP boundary. A
`RemoteProtocolError` ends HTTP input in the same way, though a server may
still send an error response after one
([Errors, limits and lenient parsing](errors-and-limits.md)).

Polling or feeding the connection after any of these is a mistake in the
calling program, so it raises `LocalProtocolError` and changes nothing.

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

- [Reuse a connection](connection-reuse.md) uses `NEED_RESPONSE` to keep
  pipelined responses in order.
- The [events reference](../reference/events.md) for every field.
