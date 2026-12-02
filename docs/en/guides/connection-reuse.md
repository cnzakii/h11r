---
title: Reuse a connection
description: Carry several exchanges on one connection, decide when reuse is allowed, and answer pipelined requests in order.
---

# Reuse a connection

An HTTP/1.1 connection carries one exchange after another
([RFC 9112 §9.3](https://www.rfc-editor.org/rfc/rfc9112#section-9.3)). h11r
calls each exchange a cycle. This guide shows when a cycle may be followed by
another, and how a server answers requests that a client sent without waiting
for the responses.

## Run the pipelining example

Save this program as `pipelining.py`:

```python title="pipelining.py"
--8<-- "examples/python/pipelining.py"
```

Run it:

```console
python pipelining.py
```

It prints:

```text
server is handling /one
server is now handling /two
both pipelined responses were sent in request order
```

## The next cycle starts by itself

After each exchange, check `keep_alive`:

- if it is false, close the transport;
- otherwise carry on: a client sends its next request, and a server calls
  `next_event()` for the next one.

There is nothing to reset. The call that completes the exchange starts the
next cycle when `keep_alive` is true: `end_of_message()` if your message ends
second, or the `next_event()` that returns the peer's `EndOfMessage` if theirs
does. Both `local_state` and `peer_state` are `State.IDLE` again when that
call returns.

`keep_alive` becomes false when either message carries `Connection: close`,
an HTTP/1.0 message lacks `Connection: keep-alive`, a response body ends at
close, a client receives end of file, a protocol error occurs, or the
connection switches to another protocol. These follow the persistence rules
of [RFC 9112 §9.3](https://www.rfc-editor.org/rfc/rfc9112#section-9.3). Once
false, it stays false.

`local_state` and `peer_state` show where each side stands, which helps in
logs and tests. A program does not need them to drive a connection: events,
the two waits and `keep_alive` are enough.

## Answer pipelined requests in order

A client may send several requests without waiting for each response, but the
server must send the responses in the order the requests arrived
([RFC 9112 §9.3.2](https://www.rfc-editor.org/rfc/rfc9112#section-9.3.2)).
Here both requests arrive in one write:

```python
--8<-- "examples/python/pipelining.py:pipeline"
```

The second request is already in h11r's buffer, but `next_event()` does not
return it. It returns `NEED_RESPONSE` until the first response is complete:

```python
--8<-- "examples/python/pipelining.py:need_response"
```

The `end_of_message()` of the first response completes the first exchange.
Only then does `next_event()` return the second request:

```python
--8<-- "examples/python/pipelining.py:second"
```

So a server that handles one request at a time cannot reorder its responses.

## Clients do not pipeline

A client connection waits for each response before the next request. Bytes
that arrive after a complete response answer no request, so the client can no
longer tell where a message starts
([RFC 9112 §9.2](https://www.rfc-editor.org/rfc/rfc9112#section-9.2)). As
soon as a client connection receives such bytes, `keep_alive` becomes false,
and the next `next_event()` raises `RemoteProtocolError`. The response before
them was already delivered whole. Bytes that are only empty lines (CRLF) are discarded.

## Respond before the request body has arrived

A server may send its response before it has read the whole request body,
for example to reject an upload early. It must then read the rest of the body
or close the connection after the response
([RFC 9112 §9.3](https://www.rfc-editor.org/rfc/rfc9112#section-9.3)):

- To reuse the connection, keep reading until `EndOfMessage`; the next
  cycle starts only when the body has been read.
- To close it, send `Connection: close` with the response and close the
  transport afterwards.

h11r adds `Connection: close` itself only when the rest of the body cannot
arrive: the client has already closed, or it is waiting for `100 Continue`
and none was sent.

## Next steps

- [Errors, limits and lenient parsing](errors-and-limits.md) covers the
  failures that end a connection.
- [Serve with asyncio](asyncio-server.md) puts the reuse decision in a server
  loop.
