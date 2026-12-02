---
title: Errors, limits and lenient parsing
description: Tell local mistakes from peer errors, answer a bad request, bound what a peer can make h11r buffer, and accept malformed responses on a client.
---

# Errors, limits and lenient parsing

h11r raises two kinds of protocol error. This guide shows what each means,
what remains usable afterwards, and which limits protect a connection from
its peer.

## Two kinds of error

Both derive from `ProtocolError`.

- `LocalProtocolError`: your program asked for something the current state or
  framing forbids, such as a second response head, or more body bytes than
  `Content-Length` declared. The call changes nothing, so the connection is
  as it was before the call.
- `RemoteProtocolError`: the peer sent invalid HTTP, or more than an inbound
  limit allows. The peer's side of the connection cannot continue, so calling
  `next_event()` or `receive_data()` again raises `LocalProtocolError`.

## Tell peer failures apart

`kind` on a `RemoteProtocolError` is an `ErrorKind` member that classifies
the failure, so a program can act on it without reading the message:

| Kind | The peer… | A server suggests |
| --- | --- | --- |
| `MALFORMED` | broke the syntax of a start line, field, target or `Host` | 400 |
| `FRAMING` | sent a length that cannot be trusted: bad or conflicting `Content-Length` and `Transfer-Encoding`, or broken chunks | 400 |
| `UNSUPPORTED` | applied a transfer coding other than `chunked` to a request | 501 |
| `TOO_LARGE` | exceeded `max_head_bytes` or `max_header_count` | 414 for a request line, 431 for a head, 400 otherwise |
| `TRUNCATED` | closed the connection in the middle of a message | 400 |
| `NO_RESPONSE` | closed the connection after a request, before any byte of a response (client) | |
| `UNEXPECTED` | sent a message its state does not allow, such as bytes that answer no request or a `101` that selects no offered protocol | 400 |

`NO_RESPONSE` is what a pooled connection gives when the server closed it
while idle: the request was never answered, so a client may send it again on
a new connection when it is idempotent
([RFC 9110 §9.2.2](https://www.rfc-editor.org/rfc/rfc9110#section-9.2.2)).
`TRUNCATED` means part of a response arrived, so the server may have acted on
the request.

## Answer a bad request

After a `RemoteProtocolError`, a server can still send one final response.
Use `suggested_status_code`, when it is not `None`, as the status, then close
the transport. h11r marks that response with `Connection: close`.
[Serve with asyncio](asyncio-server.md#answer-errors-and-timeouts) shows this
in a server loop.

## Inbound limits

Each connection limits what the peer can make it buffer:

```python
connection = h11r.Connection(
    h11r.Role.SERVER,
    max_head_bytes=64 * 1024,
    max_header_count=100,
)
```

`max_head_bytes` bounds each request or response head, each trailer section,
each chunk-size line, and the chunk extensions of one message together.
`max_header_count` bounds the fields of each head or trailer section. The
values shown are the defaults. A section that breaks a limit fails with the
same error however the transport splits it.

Body size, timeouts, concurrency and transport backpressure stay with your
program, as do bytes received while `next_event()` returns `NEED_RESPONSE`.
To refuse a large body before reading it, check `content_length` on the
`Request` event and answer 413.

## Strict by default, lenient on request

By default h11r is exactly as strict as RFC 9110 and RFC 9112: it rejects what
they forbid, and accepts what they require recipients to accept, such as
empty list elements
([RFC 9110 §5.6.1](https://www.rfc-editor.org/rfc/rfc9110#section-5.6.1)).

Some servers send responses that break the syntax in ways browsers and
mainstream clients tolerate. A client can accept them:

```python
connection = h11r.Connection(h11r.Role.CLIENT, lenient=True)
```

For received responses only, a lenient connection:

- drops field lines that are not valid fields, such as a name containing `/`;
- accepts whitespace between a field name and its colon;
- accepts more than one space between the parts of the status line;
- accepts spaces and tabs at the end of a chunk-size line, such as `5 \r\n`.

None of these can move the end of a message. A connection that drops a field
line is not reused, since the dropped line may have been a framing field.
Requests are never parsed leniently: a server that accepts a malformed request
may find a different end for it than another server on the path, which is how
request smuggling works
([RFC 9112 §11.2](https://www.rfc-editor.org/rfc/rfc9112#section-11.2)).

### Transfer-Encoding with Content-Length

A response that carries both `Transfer-Encoding` and `Content-Length` fails by
default. RFC 9112 lets `Transfer-Encoding` win, but says such a message "might
indicate an attempt to perform request smuggling … or response splitting … and
ought to be handled as an error"
([RFC 9112 §6.3](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)). Because
accepting it changes how the message is framed, it has its own option,
independent of `lenient`:

```python
connection = h11r.Connection(
    h11r.Role.CLIENT, transfer_encoding_overrides_content_length=True
)
```

`Transfer-Encoding` then frames the response and `Content-Length` is ignored,
whatever its value, so the `Response` event's `content_length` is `None` for
chunked content. The field stays in `headers`, so a proxy must remove it
before forwarding the response. The connection is not reused
afterwards: `keep_alive` becomes false. Closing costs only reuse, never
interoperability, and it matches Go, while curl and hyper reuse the
connection. An HTTP/1.0 response with `Transfer-Encoding` still fails
([RFC 9112 §6.1](https://www.rfc-editor.org/rfc/rfc9112#section-6.1)), and
requests carrying both fields are always rejected, so the option changes
nothing on a server connection.

## Next steps

- The [errors reference](../reference/errors.md).
- The [`Connection` reference](../reference/connection.md) for the
  constructor's limits.
