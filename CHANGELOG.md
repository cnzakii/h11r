# Changelog

User-visible changes to h11r are recorded here.

## [Unreleased]

### Added

- Python: `h11r.Event`, the union of the event classes, names what
  `next_event()` returns other than a wait, for annotations such as
  `-> h11r.Event | h11r.ReceiveStatus` and for
  `isinstance(event, h11r.Event)`, which is false for `NEED_DATA` and
  `NEED_RESPONSE`.

### Changed

- Python: the type stubs give `http_version` on `Request`,
  `InformationalResponse` and `Response`, and `Connection.peer_http_version`,
  as `Literal[b"1.0", b"1.1"]` instead of `bytes`, so a type checker knows a
  `match` on both values is exhaustive.

- **Breaking:** Python: `Headers.index()` and `Headers.count()` take the
  pair positionally only, as `tuple.index()` and `tuple.count()` do and as
  the type stub already said; the runtime had also accepted `pair=`.
- **Breaking:** Rust: `Connection::new(role)` takes only the role and uses
  the default limits; `.limits(limits)` sets others, chained like
  `.lenient()`. `Limits::new(head, headers)` is replaced by named setters,
  `Limits::default().with_max_head_bytes(n)?` and
  `.with_max_header_count(n)?`, which change one limit and keep the other,
  so the two can no longer be swapped. Each still rejects zero with
  `InvalidLimits`. Python's `Connection(role, max_head_bytes=...,
  max_header_count=...)` is unchanged.
- **Breaking:** Rust: `Connection::send_data_framing(length)` is the one
  zero-copy send: it records `length` body bytes as sent and returns a
  `DataFraming` whose `prefix` and `suffix` the caller writes around them,
  so the body may be any bytes the caller writes itself, such as a file.
  `send_data_parts` and `DataParts`, which required the body as one
  in-memory value and handed it back, are removed. `DataFraming` is
  `#[must_use]`, since dropping it leaves a body recorded as sent without its
  framing. Python's `send_data` and `send_data_parts` are unchanged.
- **Breaking:** Rust: `suggested_status_code()` on `ProtocolError` and
  `RemoteProtocolError` returns `Option<StatusCode>` instead of
  `Option<u16>`, so a server passes it to `Response::new` without a
  conversion. Python's `suggested_status_code` is still an `int` or `None`.
- Rust: `Debug` output shows bytes as byte strings escaped once, such as
  `Method(b"GET")`, `target: b"/items?q=1"` and
  `[(b"Host", b"example.test")]`, instead of lists of numbers for `Method`,
  the request target, the reason phrase, `Data`, `ProtocolSwitched` and the
  receive buffer, and instead of escaping twice for `Headers` and
  `DataPrefix`.
- Rust: `Headers::get_all` takes a name of any `impl AsRef<[u8]>` type, as
  `push` does, so `get_all("accept")` compiles, and the values it yields
  borrow only from the headers, so a function can return a value found by
  a temporary name.

### Fixed

- Python: on free-threaded CPython, threads that free h11r events at the same
  time no longer contend on the reference count of the event's type, which
  had made a server loop slower on 8 threads than on 4. The extension's types
  are made immortal when h11r is imported, so they are never freed.
- A large `max_header_count` no longer makes parsing allocate a slot for
  every allowed field: a limit such as `usize::MAX` (Python: `2**63`)
  panicked with a capacity overflow (Python: `PanicException`), and a limit
  in the millions allocated hundreds of megabytes per parse. Slots are now
  sized by the section, and the limit fails at the same field count.
- A server frames a response with `Transfer-Encoding: chunked` only when the
  current exchange's request parsed as HTTP/1.1 (RFC 9112 Section 6.1),
  instead of whenever an earlier request on the connection had: a response to
  a request rejected as HTTP/1.0, to a request whose head failed to parse, or
  sent before the next request arrived, such as a `408`, now ends by closing
  the connection. `peer_http_version` likewise reports the version of a
  request rejected after its head parsed.
- A server connection treats a buffered CR after a request the same way
  whether or not the LF that ends the empty line has arrived, so polling
  reports `NEED_DATA` either way. A client that reaches EOF holding a CR
  after a complete response reports `ErrorKind.UNEXPECTED`, bytes that
  answer no request, rather than a truncated head.
- A client that sent `Expect: 100-continue` with `Upgrade` accepts a `101`
  that no `100 Continue` preceded, whether or not it has started its
  content, then sends the rest of its request before switching, and
  `client_is_waiting_for_100_continue` turns false once the `101` arrives. RFC 9110
  Section 7.8 obliges the server to send the `100`, but asks nothing of the
  client, and Go and h11 accept such a `101`. A server still refuses to send
  that `101` before a `100 Continue`, even after the content arrived, and
  the error now says so instead of reporting an invalid `101`.
- Sending empty body data no longer ends `client_is_waiting_for_100_continue`,
  since it sends nothing.
- Rust: `next_event()` while body bytes held with the hidden zero-copy API
  are still unhanded returns `ProtocolError::Local` instead of returning
  later bytes as the start of the body in release builds.

## [0.5.0] - 2026-12-02

The receive API is redesigned: what `next_event()` returns is either an event
that happened once, a wait that says why there is none yet, or the end of
HTTP on the connection.

### Migrating from 0.4

| 0.4 | Now |
| --- | --- |
| `ReceiveStatus.PAUSED` (Rust: `NextEvent::Paused`) | `ReceiveStatus.NEED_RESPONSE` (Rust: `NextEvent::NeedResponse`), returned only to a server that still owes its response |
| `start_next_cycle()` after each exchange | Remove the call. Check `keep_alive`, then send or read the next request |
| `PAUSED`, then `local_state is State.SWITCHED_PROTOCOL`, then `trailing_data` | The `ProtocolSwitched(trailing_data, eof)` event |
| `PAUSED` on a client when bytes follow a response | `RemoteProtocolError` from `next_event()`, with `keep_alive` already false |
| `ConnectionClosed` returned by every later poll | Returned once; later `next_event()` and `receive_data()` calls raise `LocalProtocolError` |
| `State.DONE` on both sides after an exchange | `State.IDLE` on both sides, when the connection persists |
| Rust: `next_event()` returns `Result<_, RemoteProtocolError>` | `Result<_, ProtocolError>`, an enum of `Local` and `Remote` |
| Matching the message of a `RemoteProtocolError` | Its `kind`, an `ErrorKind` member (Rust: `kind()`) |
| `send_response(200)` sends `HTTP/1.1 200 \r\n` | It sends `HTTP/1.1 200 OK\r\n`; pass `reason=b""` for an empty reason |
| Rust: `Request { method, target, headers, http_version }` | `Request::new(method, target, headers)`, then assign `http_version` |
| Rust: `Response { status, reason, headers, http_version }` | `Response::new(status, headers)`, then assign `reason` or `http_version` |
| Rust: `StatusCode::from_u16(200).unwrap()` | `StatusCode::OK` |

A server loop:

```python
# 0.4
event = connection.next_event()
if event is h11r.ReceiveStatus.NEED_DATA:
    connection.receive_data(transport.recv(65536))
elif event is h11r.ReceiveStatus.PAUSED:
    ...  # finish the response, call start_next_cycle(), or read trailing_data
...
transport.sendall(connection.end_of_message())
if connection.keep_alive:
    connection.start_next_cycle()

# Now
match connection.next_event():
    case h11r.NEED_DATA:
        connection.receive_data(transport.recv(65536))
    case h11r.NEED_RESPONSE:
        ...  # finish the response
    case h11r.ProtocolSwitched(trailing_data, eof):
        ...  # HTTP is over: hand trailing_data and the transport on
...
transport.sendall(connection.end_of_message())
# Nothing to reset: when keep_alive is true, poll for the next request.
```

### Added

- The `ProtocolSwitched` event (Rust: `Event::ProtocolSwitched`) marks the
  point where HTTP ends and another protocol takes the connection. Its
  `trailing_data` holds the bytes received after the HTTP boundary and `eof`
  says whether the transport already closed. A client receives it after a
  `101` response or a `2xx` response to CONNECT; a server on the first poll
  after it sent one and the request is complete. No `EndOfMessage` precedes
  it for a CONNECT `2xx` response, whose content the tunnel replaces
  (RFC 9110 Section 9.3.6).
- Python: `h11r.NEED_DATA` and `h11r.NEED_RESPONSE` are the members of
  `ReceiveStatus` under their own names, so a `match` can use
  `case h11r.NEED_DATA:`.
- Rust: `ProtocolError`, the error of `Connection::next_event`, holds either
  a `LocalProtocolError` or a `RemoteProtocolError`.
- `RemoteProtocolError.kind` (Rust: `RemoteProtocolError::kind()` and
  `ProtocolError::kind()`) classifies a peer failure as an `ErrorKind`:
  `MALFORMED`, `FRAMING`, `UNSUPPORTED`, `TOO_LARGE`, `TRUNCATED`,
  `NO_RESPONSE` or `UNEXPECTED`. `NO_RESPONSE` tells a client that the server
  closed the connection after its request and before any byte of a response,
  as on a stale pooled connection, apart from `TRUNCATED`, a response cut
  short. Rust's `ErrorKind` is `#[non_exhaustive]`.
- `content_length` on received `Request`, `InformationalResponse` and
  `Response` events (Rust: `content_length()`) is the length of the body that
  follows, known before it is read: the `Content-Length`, or 0 for a message
  without a body, such as a request without framing fields or a response to
  HEAD. It is `None` for a chunked or close-delimited body and on a head the
  caller builds, and equality does not compare it. A server can answer 413
  before reading the body.
- Rust: `Request::new(method, target, headers)` and
  `Response::new(status, headers)` build HTTP/1.1 heads; the head structs
  can no longer be built with struct literals.
- Rust: `StatusCode` constants for every code in the IANA registry, such as
  `StatusCode::OK` and `StatusCode::CONTENT_TOO_LARGE`.
- Rust: `Connection::buffered_len()` is public, the counterpart of Python's
  `buffered_nbytes`.
- `Connection(role, transfer_encoding_overrides_content_length=True)` (Rust:
  `Connection::transfer_encoding_overrides_content_length()`) accepts a
  received response with both `Transfer-Encoding` and `Content-Length`, which
  RFC 9112 Section 6.3 says "ought to be handled as an error" and which still
  fails by default. `Transfer-Encoding` frames it and `Content-Length` is
  ignored, whatever its value (Section 6.3 item 3), so `content_length` is
  `None` for chunked content. `keep_alive` becomes false: the message may be
  an attempt at response splitting, and closing costs only reuse. Go closes
  the connection too; curl and hyper reuse it. The option is independent of
  `lenient`, has no effect on a server connection, and an HTTP/1.0 response
  with `Transfer-Encoding` still fails (Section 6.1).

### Changed

- **Breaking:** `ReceiveStatus.PAUSED` is now `ReceiveStatus.NEED_RESPONSE`
  (Rust: `NextEvent::Paused` is now `NextEvent::NeedResponse`), and it has one
  meaning: the request is complete and the server still owes its response,
  because a pipelined request is already buffered or because the request
  proposed an Upgrade or CONNECT switch. A client never receives it, and it
  is no longer returned after a protocol switch. Empty lines after a request
  are not a pipelined request, so a server polls `NEED_DATA` there.
- **Breaking:** a completed exchange starts the next cycle by itself. When
  the second of the two messages ends and `keep_alive` is true, both states
  are `State.IDLE` again when that call returns: the `end_of_message()` that
  ends the local message, or the `next_event()` that returns the peer's
  `EndOfMessage`. A pipelined request is still delivered only after the
  response before it has ended, and a response sent before the request body
  was read still waits for that body.
- **Breaking:** a client that receives bytes other than empty lines while no
  response is due, after a complete response or before any request, raises
  `RemoteProtocolError` from `next_event()`, and `keep_alive` is false as soon
  as the bytes are received (RFC 9112 Sections 6.3 and 9.2). Before, such
  bytes after a response reported `PAUSED` and kept `keep_alive` true until
  `start_next_cycle()` failed.
- **Breaking:** HTTP input ends once `next_event()` has returned
  `ConnectionClosed` or `ProtocolSwitched`, or raised `RemoteProtocolError`.
  Later `next_event()` and `receive_data()` calls raise `LocalProtocolError`
  and leave the connection unchanged. Before, `ConnectionClosed` was returned
  again by every poll, a poll after an error raised `RemoteProtocolError`
  again, and `receive_data()` kept buffering after a switch or an error.
- **Breaking:** Rust: `Connection::next_event` returns
  `Result<NextEvent, ProtocolError>` instead of
  `Result<NextEvent, RemoteProtocolError>`. `ProtocolError` also offers
  `suggested_status_code()`.
- **Breaking:** a response head without a reason of its own carries the
  phrase registered for its status, such as `HTTP/1.1 200 OK` and
  `HTTP/1.1 100 Continue`, and an unregistered status keeps an empty reason.
  Python's `reason=None`, the default of `send_response()`,
  `send_informational_response()` and the `Response` and
  `InformationalResponse` constructors, selects that phrase, and an explicit
  `reason=b""` sends none. Rust's `Response::new` fills `reason` the same way.
  Before, an empty reason was sent.
- **Breaking:** Python: `Role`, `State`, `ReceiveStatus` and the new
  `ErrorKind` are `enum.Enum` classes, so they can be iterated, looked up by
  name and pickled. Members are still compared with `is`, and their `name`
  is unchanged. `Connection()` raises `TypeError` for a `role` that is not a
  `Role` member.
- **Breaking:** a request or response with more fields than
  `max_header_count` fails with the message `HTTP head exceeds
  max_header_count` (`HTTP trailers exceed max_header_count` for trailers)
  instead of `invalid request head: too many headers`.
- A client whose server has failed is in `State.MUST_CLOSE` whether or not it
  had a request outstanding, instead of staying in `State.IDLE`.
- `local_state` and `peer_state` are documented as diagnostic views. Events,
  the two waits and `keep_alive` are enough to drive a connection.
- Python: docstrings now live in the type stubs, so editors such as Pyright
  and Pylance show them on hover and completion. `help()` on the compiled
  classes and methods shows their signatures only.
- A client accepts a received response status from 600 through 999 and
  processes it as a server error (RFC 9110 Section 15), as curl, hyper, Go,
  llhttp and nginx do, instead of raising `RemoteProtocolError`. Sending still
  requires 100 through 599; Rust's `send_response` rejects a received status
  above 599.
- A client that receives a rejection of its CONNECT request follows that
  response's framing and `Connection` field, and can reuse the connection.
  RFC 9931 Section 8 requires only the server to close, so a server's
  rejection of CONNECT still carries `Connection: close`.
- A client discards empty lines (CRLF) received after a complete response or
  before its next request, instead of refusing to reuse the connection
  (RFC 9112 Section 9.2).
- A lenient client also accepts spaces and tabs at the end of a chunk-size
  line in a response, such as `5 \r\n`, as curl, hyper and Go do. RFC 9112
  Section 7.1 allows whitespace in that line only around a chunk extension's
  `;` and `=`, which was already accepted. Requests stay strict.
- A server discards bytes that follow a request ending the connection, such
  as one with `Connection: close` or an HTTP/1.0 request without keep-alive,
  instead of reporting `PAUSED` and buffering them without limit
  (RFC 9112 Section 9.6).
- Rust: `Content-Length` values and chunk sizes are parsed as `u64`, so 32-bit
  targets accept lengths of 4 GiB and above.
- The receive buffer releases its memory once a read larger than 1 MiB (or
  than `max_head_bytes`, if that is larger) has been consumed, and reuses one
  allocation across smaller reads.
- `send_request()` raises `LocalProtocolError` once EOF has been received,
  before `next_event()` reports `ConnectionClosed`, instead of sending a
  request no response can answer. A request sent while another is in flight
  is refused for the connection state, whatever bytes are buffered.

### Removed

- **Breaking:** `Connection.start_next_cycle()` (Rust:
  `Connection::start_next_cycle`). The connection starts the next cycle
  itself.
- **Breaking:** the `Connection.trailing_data` property (Rust:
  `Connection::trailing_data`). `ProtocolSwitched.trailing_data` hands over
  the bytes of the next protocol; `buffered_nbytes` still reports how many
  received bytes are buffered.

### Fixed

- A server response sent after the client's EOF now carries
  `Connection: close`, and `keep_alive` is false as soon as the EOF leaves no
  further request to read. This holds whatever the request's framing, also
  when the response is sent before the request's `EndOfMessage` is polled.
  Before, the response promised persistence while the connection could only
  close.
- A client that sent `Expect: 100-continue` with `Upgrade`, then sent its
  content without waiting, accepts a `101` response that no `100 Continue`
  preceded.
- Python: `Headers(iterable)` no longer sizes its allocation from the
  iterable's `__len__`. An object claiming a huge length aborted the
  interpreter or raised `PanicException`; it now raises the usual `TypeError`
  or `ValueError`, or builds normally.

### Documentation

- The guides and examples recommend passing `recv()` bytes to
  `receive_data()`: `bytes` stays copy-free, while a `bytearray` or
  `memoryview` from a reused buffer is copied once.
- The first-client example reads more data on `NEED_DATA` instead of looping
  forever on an incomplete response, and the asyncio server example rejects a
  `content_length` above its limit before it sends `100 Continue`, so a valid
  `Content-Length: 5, 5` no longer drops its connection.

## [0.4.0] - 2026-11-23

### Changed

- A final response sent before the request content has been read no longer
  forces `Connection: close`. The caller decides: read the rest of the content
  and reuse the connection, as `start_next_cycle()` still requires, or send
  `Connection: close` itself. Closure is forced only when the rest of the
  content cannot arrive: the peer has already closed, or the client is still
  waiting for `100 Continue` and has sent none. A 408 response always carries
  `Connection: close` (RFC 9110 Section 15.5.9).
- Sending content where none is allowed names the reason instead of reporting
  `body exceeds Content-Length`: a request without `Content-Length` or
  `Transfer-Encoding`, a response to `HEAD`, or a 204, 205, or 304 response.
- The `lenient` documentation states that it affects only client connections.
- Python: `receive_data()` copies a `memoryview`, `bytearray`, or other
  buffer once into a `bytes` object and treats it like received `bytes`,
  instead of copying it into the parser and again into the `Data` event. A
  64 KiB body read from a reused receive buffer takes about a third of the
  time it did. As with `bytes`, consecutive such reads within a body each
  produce their own `Data` event.

### Removed

- `send_request(body=...)` and `send_response(body=...)` (Rust:
  `send_request_with_body` and `send_response_with_body`). Send the head, then
  `send_data()` and `end_of_message()`, with an explicit `Content-Length` where
  wanted; this was a second way to send a body that also added
  `Content-Length` implicitly.

### Added

- Python: `Role`, `State`, and `ReceiveStatus` members have a `name`, such as
  `State.DONE.name == "DONE"`.

## [0.3.1] - 2026-11-01

### Changed

- Python: `receive_data()` keeps a `bytes` object that lies wholly within a
  message body instead of copying it, and the next `Data` event's `data` is
  that same object. Consecutive such reads each produce their own `Data`
  event rather than one combined event. A large body received in `bytes`
  reads takes about half the CPU time it did; `bytearray` and `memoryview`
  input is copied as before.
- Header fields are checked once, as they are added, instead of on every
  send, so a `Headers` reused across responses is not scanned again.

## [0.3.0] - 2026-10-31

### Added

- Lenient parsing: `Connection(role, lenient=True)` (Rust:
  `Connection::new(role, limits).lenient()`) accepts received response heads
  that break HTTP syntax in ways mainstream clients tolerate. Invalid field
  lines, such as a name containing `/`, are dropped; whitespace before a
  field's colon and between status-line elements is accepted. A connection
  that drops a field line is not reused. Requests are never parsed leniently,
  and the default stays exactly as strict as RFC 9110 and RFC 9112.
- `Connection.keep_alive` (Rust `Connection::keep_alive()`) reports whether
  HTTP may continue on the connection after the current exchange, so an adapter
  no longer reconstructs that rule from both actor states.
- Python events can be constructed directly, have a readable `repr()`, and
  support positional `match` patterns such as `case h11r.Response(404)`.
- `h11r.Headers` holds header and trailer fields. It behaves like a tuple of
  `(name, value)` byte pairs and adds `get(name)` and `get_all(name)`, which
  match names case-insensitively. It is a `collections.abc.Sequence` with
  `index()` and `count()`. Received fields are converted to Python objects
  only when read, and a `Headers` passed to a sending method is used without
  converting its fields again.
- `send_request()` and `send_response()` accept `body=` to send a complete
  message in one call (Rust: `send_request_with_body()` and
  `send_response_with_body()`). When no framing field is present,
  `Content-Length` is added for a body the message may carry, and a rejected
  body leaves the connection unchanged. A successful `CONNECT` response with
  an empty body returns only its head, since the tunnel starts there.
- Rust `Method` constants for registered methods, such as `Method::GET`.
  Parsing a registered method no longer allocates.
- The Rust crate has its own README with a tested client/server example, used
  as the docs.rs crate documentation.

### Changed

- Rust: header and trailer fields use the new `Headers` type instead of
  `Vec<(Vec<u8>, Vec<u8>)>`. All fields of a section share one buffer, so a
  section costs two allocations regardless of its size. Build one from pairs,
  such as `Headers::from([("Host", "example.test")])`, and pass
  `Headers::new()` to `end_of_message()` when there are no trailers. The
  `Header` alias for `(Vec<u8>, Vec<u8>)` is removed.
- Rust: the send methods take their message by value, as
  `send_request(Request)`, `send_informational_response(InformationalResponse)`,
  `send_response(Response)`, and `end_of_message(Headers)`, matching the
  complete-message methods. Fields added to a head, such as
  `Transfer-Encoding: chunked`, no longer copy the caller's fields.
- Python: event `headers` and `trailers` are `h11r.Headers` instead of tuples.
  Iteration, indexing, `len()`, and comparison with a tuple of byte pairs work
  as before; use `tuple(event.headers)` where a real tuple is required.
- Python: `State`, `Role`, and `ReceiveStatus` members are hashable, so they
  work in sets and as dictionary keys, and no longer compare equal to
  integers.
- Python: a status code outside 100–599 raises `ValueError` however large the
  integer; very large values previously raised `OverflowError`.
  `RemoteProtocolError.suggested_status_code` is `None` on an instance raised
  outside the connection.
- A client-role `start_next_cycle()` now fails, and the connection must close,
  when peer bytes follow a complete response. RFC 9112 Section 6.3 forbids
  processing such bytes as a separate response; previously they became the
  response to the next request.
- Request targets must use the form their method allows: authority-form with
  a port from 1 to 65535 only for `CONNECT`, `*` only for `OPTIONS`, and
  origin-form or absolute-form otherwise, never with a fragment. Senders raise `LocalProtocolError` and
  receivers reject the request with status 400.
- `max_head_bytes` also bounds the total chunk-extension bytes of one message.
  Exceeding it raises `RemoteProtocolError` with status 400.
- A final response sent while request content remains unread now carries
  `Connection: close`, and the connection closes after the exchange. A
  response sent once the remaining `Content-Length` content has arrived, even
  if not yet polled, keeps the connection.
- HTTP/1.0 connections persist when the message carries
  `Connection: keep-alive`, as RFC 9112 Section 9.3 allows and mainstream
  servers do. A response to such a client gets `Connection: keep-alive` when
  it has a known length, and `Connection: close` otherwise. A proxy, which
  must not honor the option on requests, sends `Connection: close` itself.
- A received response whose final transfer coding is not chunked, such as
  `Transfer-Encoding: gzip`, is read until the server closes, as RFC 9112
  Section 6.3 requires, instead of raising `RemoteProtocolError`. Codings
  before a final `chunked` are left in the body for the caller to decode.
- A request whose final transfer coding is not chunked suggests status 400,
  as RFC 9112 Section 6.3 requires, instead of 501; 501 remains for an
  unsupported coding before a final `chunked`. A request line longer than
  `max_head_bytes` suggests 414 instead of 431.
- A response sent after a peer protocol error also carries
  `Connection: close`.
- Rust: `DataParts.prefix` is a `DataPrefix`, which dereferences to the
  chunk-size line, and `DataParts.suffix` is `&'static [u8]`, so framing a
  chunk no longer allocates. Python `send_data()` and `body=` sends copy the
  body once instead of twice.
- `Transfer-Encoding` is parsed as RFC 9110 Section 10.1.4 defines it, so a
  comma inside a quoted parameter no longer splits a coding, and empty list
  elements are ignored as Section 5.6.1.2 requires. A malformed coding, or a
  registered coding such as `chunked` or `gzip` with parameters, is rejected
  with status 400.
- Senders enforce the field rules of RFC 9110 and RFC 9112 for the fields
  `h11r` interprets, raising `LocalProtocolError` for: a request without Host,
  including HTTP/1.0; more than one `Content-Length` value; an empty element
  in `Connection`, `Upgrade`, `Expect`, `TE`, or `Transfer-Encoding`;
  `Upgrade` without `Connection: upgrade`; a `426` without `Upgrade`; `TE`
  naming `chunked` or without `Connection: TE`; and invalid framing fields on
  a `HEAD` or `304` response. A request's Host field is written first.
- A client that receives a response with no request outstanding raises
  `RemoteProtocolError`, as RFC 9112 Section 9.2 requires, instead of
  accepting it. `send_request()` raises `LocalProtocolError` when peer bytes
  arrived before it, so they can never become its response.
- A client stops reporting `keep_alive` once it receives EOF, and
  `start_next_cycle()` fails, since the server has closed. A server still
  drains requests buffered before the client's EOF.
- A chunk extension may have whitespace after a valueless name, as the RFC
  9112 Section 7.1.1 grammar allows.
- Faster protocol processing throughout parsing, framing, and the Python
  binding. The README benchmark now models a browser calling a JSON API and
  shows the recorded result.

### Fixed

- A head or trailer section that is invalid within `max_head_bytes` now fails
  with the same error under every transport segmentation. Previously, a
  segmented section could report 431 where the whole section reported 400.
  Invalid bytes are also rejected soon after they arrive instead of after
  `max_head_bytes` bytes have been buffered.
- Servers no longer send `1xx` responses to HTTP/1.0 clients, as RFC 9110
  Section 15.2 requires.
- Sending content in a `CONNECT` or `TRACE` request, or in a `205` response,
  raises `LocalProtocolError`, as RFC 9110 Sections 9.3.6, 9.3.8, and 15.3.6
  require. A `205` response without framing fields now carries
  `Content-Length: 0` instead of chunked framing. A server receiving such a
  request rejects it with status 400.
- A response that itself ends keep-alive now carries `Connection: close`:
  one sent before a request arrives, such as a `408` on an idle reused
  connection, and one that rejects `CONNECT`. Previously the peer could not
  tell that the connection would close.
- A response without content, such as one to `HEAD` or a `304`, that carries
  faulty framing fields (`Transfer-Encoding` in HTTP/1.0, or with
  `Content-Length`) now ends the connection, as RFC 9112 Sections 6.1 and 6.3
  require. Previously an HTTP/1.0 `Connection: keep-alive` response could
  keep it open.
- Empty lines followed by EOF between messages, such as a stray CRLF after a
  request body, are a clean close instead of a truncated-head error, as
  RFC 9112 Section 2.2 allows.
- Trailer parsing stops at the end of the message, so a whitespace-led line
  that follows it is no longer read as a folded trailer, which made the
  result depend on transport segmentation.
- A response to an HTTP/1.0 client that carries both `Transfer-Encoding` and
  `Content-Length` raises `LocalProtocolError`, as it does for an HTTP/1.1
  client, instead of being sent with both removed.

## [0.2.2] - 2026-10-15

### Added

- Support for CPython 3.15 and free-threaded 3.15t.
- Wheels for musl-based Linux distributions such as Alpine (`musllinux_1_2`
  on x86_64 and aarch64), which previously built from the source distribution.
- `abi3t` stable-ABI wheels for CPython 3.15 and later, which install on both
  GIL-enabled and free-threaded builds without compiling from source.

## [0.2.1] - 2026-08-22

### Added

- Python's `Connection.buffered_nbytes` reports how many received bytes are held
  but not yet parsed. `trailing_data` already exposed those bytes, but copied
  them on every access. Their byte length lets an adapter that pushes bytes in
  as they arrive apply read back-pressure without materializing the backlog.

## [0.2.0] - 2026-08-02

### Added

- A searchable Zensical documentation site with a guided learning path,
  task-oriented integration and advanced guides, generated Python API
  reference with typed stub signatures and PyO3 docstrings, and versioned
  Read the Docs deployment.
- Allow Python transport adapters to pass byte-sized body proxies through
  `Connection.send_data_parts(body)`. A proxy declares its exact byte length
  with `nbytes`, and h11r returns the identical object for the transport to
  write.

### Changed

- Python 3.11 is the minimum supported version; wheels now target the
  `abi3-py311` stable ABI.
- `receive_data()` and `send_data()` read C-contiguous, unsigned-byte
  `bytearray` and `memoryview` arguments through safe per-byte buffer reads
  directly into the Rust input or output allocation, so `socket.recv_into()`
  loops with a reused buffer avoid a `bytes` allocation per read. Other buffer
  layouts and formats retain the previous copying behavior. Immutable `bytes`
  are borrowed directly.
- Back-to-back `pyperf` runs of release builds measured 3.5%–14.7% higher
  throughput than 0.1.0 across five protocol-layer workloads. These results
  exclude socket, TLS, async runtime, and application overhead.
- Rust core: `Event::Data` borrows the connection's input buffer instead of
  owning a copy, so an event must be dropped before the connection is used
  again. The Python `Data` event still owns its `bytes`.

## [0.1.1] - 2026-07-21

### Added

- Support for free-threaded CPython 3.14t, including version-specific wheels,
  with preview CI coverage for GIL-enabled and free-threaded CPython 3.15.
- Parallel operation across independent Python `Connection` instances;
  operations on one connection remain caller-serialized in protocol order.

## [0.1.0] - 2026-07-17

### Added

- Initial Rust core and Python package for Sans-I/O HTTP/1.1.
