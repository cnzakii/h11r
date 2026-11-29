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

## Start the next cycle

After each exchange, check `keep_alive`:

- if it is false, close the transport;
- otherwise call `start_next_cycle()`, which returns both sides to
  `State.IDLE` for the next request.

`keep_alive` becomes false when either message carries `Connection: close`,
an HTTP/1.0 message lacks `Connection: keep-alive`, a response body ends at
close, a client receives end of file, a protocol error occurs, or the
connection switches to another protocol. These follow the persistence rules
of [RFC 9112 §9.3](https://www.rfc-editor.org/rfc/rfc9112#section-9.3).

`start_next_cycle()` raises `LocalProtocolError` while the request or response
of the current cycle is unfinished.

## Answer pipelined requests in order

A client may send several requests without waiting for each response, but the
server must send the responses in the order the requests arrived
([RFC 9112 §9.3.2](https://www.rfc-editor.org/rfc/rfc9112#section-9.3.2)).
Here both requests arrive in one write:

```python
--8<-- "examples/python/pipelining.py:pipeline"
```

The second request is already in h11r's buffer, but `next_event()` does not
return it. It returns `PAUSED` until the first response is complete:

```python
--8<-- "examples/python/pipelining.py:paused"
```

`start_next_cycle()` is where the server says the first response is done.
Only then does the second request become visible:

```python
--8<-- "examples/python/pipelining.py:next_cycle"
```

So a server that handles one request at a time, finishing each response
before calling `start_next_cycle()`, cannot reorder its responses.

## Clients do not pipeline

A client connection waits for each response before the next request. Bytes
that arrive after a complete response belong to no request: once a client connection has received them,
`start_next_cycle()` raises `LocalProtocolError` and `keep_alive` becomes
false.

## Respond before the request body has arrived

A server may send its response before it has read the whole request body,
for example to reject an upload early. It must then read the rest of the body
or close the connection after the response
([RFC 9112 §9.3](https://www.rfc-editor.org/rfc/rfc9112#section-9.3)):

- To reuse the connection, keep reading until `EndOfMessage`;
  `start_next_cycle()` refuses until the body has been read.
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
