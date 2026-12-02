---
title: Serve with asyncio
description: Join a server Connection to asyncio streams, with backpressure, 100 Continue, a body limit, timeouts, protocol errors and keep-alive.
---

# Serve with asyncio

This guide joins a server `Connection` to asyncio streams. The same rules
apply to any transport: read only when h11r asks, pass end of file in, write
every returned byte in order, and keep timeouts and limits in your code.

## Run the server

Save this program as `asyncio_server.py`:

```python title="asyncio_server.py"
--8<-- "examples/python/asyncio_server.py"
```

Start it, and leave it running:

```console
python asyncio_server.py
```

From another terminal, request a page, echo a body, and send `HEAD`:

```console
curl -v http://127.0.0.1:8080/
curl -v --data-binary 'hello' http://127.0.0.1:8080/echo
curl -I http://127.0.0.1:8080/
```

[`asyncio.start_server()`](https://docs.python.org/3/library/asyncio-stream.html#asyncio.start_server) runs `handle_connection()` in a new task for each
accepted connection, and each task creates its own `Connection`. Press
Ctrl+C to stop the server.

## Read only when h11r needs data

```python
--8<-- "examples/python/asyncio_server.py:next_event"
```

The loop asks `next_event()` first and awaits a read only on `NEED_DATA`: one
read can hold several events, or several pipelined requests. At end of file
`StreamReader.read()` returns `b""`, which goes to `receive_data()` like any
other read. h11r has no clock, so the idle timeout is `asyncio.wait_for()`
around the read.

## Write in order, and wait for the transport

```python
--8<-- "examples/python/asyncio_server.py:write"
```

`StreamWriter.write()` only buffers the bytes; `drain()` waits while the
transport's buffer is above its high-water mark, so a slow client slows its
own task down instead of filling memory
([asyncio streams](https://docs.python.org/3/library/asyncio-stream.html#asyncio.StreamWriter.drain)).
Every protocol call in a task happens in order, and no other task touches the
same `Connection`.

## Read one request

```python
--8<-- "examples/python/asyncio_server.py:read_request"
```

A client that sends `Expect: 100-continue` waits for an interim response
before it sends the body
([RFC 9110 §10.1.1](https://www.rfc-editor.org/rfc/rfc9110#section-10.1.1)).
`client_is_waiting_for_100_continue` says when to send `100 Continue`.

The body limit is the application's, not h11r's. A request whose
`content_length`, the length its `Content-Length` declares, is over
`MAX_REQUEST_BODY` is refused before the server sends `100 Continue`, so the
client does not send a body that will be rejected. Reading the length from
`content_length` rather than parsing the field also covers a valid list such
as `Content-Length: 5, 5`. For a chunked body, whose `content_length` is
`None`, the server counts the bytes of each `Data` event and stops once they
pass the limit.
`ConnectionClosed` before any `Request` is a client that closed an idle
connection, which ends the loop normally.

## Answer errors and timeouts

```python
--8<-- "examples/python/asyncio_server.py:errors"
```

Each failure gets one final response, and then the connection closes.

- For a body over the limit, the server stops reading and sends
  `Connection: close`, because the rest of the body is still on its way.
- For a read timeout, it sends `408`. h11r closes the connection after any
  `408` response.
- `RemoteProtocolError` means the client sent invalid HTTP. Its
  `suggested_status_code` is the status to answer with, when one fits, and
  h11r marks that response with `Connection: close`.

[Errors, limits and lenient parsing](errors-and-limits.md) covers which
errors leave the connection usable.

## Decide whether to reuse the connection

```python
--8<-- "examples/python/asyncio_server.py:reuse"
```

After each exchange, `keep_alive` says whether HTTP may continue on this
connection. When it is false, close the transport; otherwise loop and read
the next request, including one that arrived in the same read. The connection
started its next cycle when the response ended.
[Reuse a connection](connection-reuse.md) explains both.

## Push-style transports

The server above pulls: it reads only on `NEED_DATA`. A protocol-based
transport, such as an `asyncio.Protocol`, pushes bytes as they arrive instead.
When the application handles the body more slowly than the peer sends it,
the received bytes pile up inside h11r. `buffered_nbytes` gives their length,
so an adapter can check it after every `receive_data()`:

- Above a high mark, pause reading (`transport.pause_reading()`).
- Resume once `next_event()` has brought it under a low mark.
- Resume on `NEED_DATA` even above the mark: a head, chunk-size line or
  trailer section that is not complete yet cannot be consumed. Set
  `max_head_bytes` to bound how large those can grow.
- Keep reading paused on `NEED_RESPONSE`: more bytes cannot help until the
  response has been sent.

Body bytes leave the buffer as `Data` events take them, so the adapter needs
no accounting of its own.

## Adapter checklist

An adapter is complete when it:

- creates one `Connection` per transport connection;
- drains buffered events before reading again;
- passes `b""` to `receive_data()` at end of file;
- handles every event and wait its role can see;
- writes every send result, in order;
- applies its own body, timeout and concurrency limits;
- closes the transport when `keep_alive` is false after an exchange;
- stops polling after `ConnectionClosed`, `ProtocolSwitched` or a
  `RemoteProtocolError`;
- hands `ProtocolSwitched.trailing_data` to the next protocol after a
  protocol switch;
- catches `RemoteProtocolError` apart from `LocalProtocolError`.

## Next steps

- [Handle events](events.md) lists every event and wait.
- [Reuse a connection](connection-reuse.md) covers keep-alive and pipelining.
