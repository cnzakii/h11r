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
  limit allows. The peer's side of the connection cannot continue.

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
program, as do bytes received while `next_event()` returns `PAUSED`.

## Strict by default, lenient on request

By default h11r is exactly as strict as RFC 9110 and RFC 9112: it rejects what
they forbid, and accepts what they require recipients to accept, such as
empty list elements
([RFC 9110 §5.6.1](https://www.rfc-editor.org/rfc/rfc9110#section-5.6.1)).

Some servers send response heads that break the syntax in ways browsers and
mainstream clients tolerate. A client can accept them:

```python
connection = h11r.Connection(h11r.Role.CLIENT, lenient=True)
```

For received responses only, a lenient connection:

- drops field lines that are not valid fields, such as a name containing `/`;
- accepts whitespace between a field name and its colon;
- accepts more than one space between the parts of the status line.

A connection that drops a field line is not reused, since the dropped line
may have been a framing field. Requests are never parsed leniently: a server
that accepts a malformed request may find a different end for it than another
server on the path, which is how request smuggling works
([RFC 9112 §11.2](https://www.rfc-editor.org/rfc/rfc9112#section-11.2)).

## Next steps

- The [errors reference](../reference/errors.md).
- The [`Connection` reference](../reference/connection.md) for the
  constructor's limits.
