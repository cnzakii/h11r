# Changelog

User-visible changes to h11r are recorded here.

## [0.6.0] - 2026-12-12

### Added

- Python: `h11r.Event`, the union of the event classes, for annotations such
  as `-> h11r.Event | h11r.ReceiveStatus` and for `isinstance()` checks.

### Changed

- **Breaking:** Python: `Headers.index()` and `Headers.count()` take the pair
  positionally only, as `tuple` does; `pair=` raises `TypeError`.
- **Breaking:** Rust: `Connection::new(role)` takes only the role; set limits
  with `.limits(...)`. `Limits::new` is replaced by `with_max_head_bytes(n)`
  and `with_max_header_count(n)`.
- **Breaking:** Rust: `send_data_framing(length)` is the one zero-copy send and
  returns a `#[must_use]` `DataFraming`; `send_data_parts` and `DataParts` are
  removed.
- **Breaking:** Rust: `suggested_status_code()` returns `Option<StatusCode>`
  instead of `Option<u16>`.
- Python: the type stubs give `http_version` and `peer_http_version` as
  `Literal[b"1.0", b"1.1"]` instead of `bytes`.
- Rust: `Debug` output shows bytes as escaped byte strings, such as
  `Method(b"GET")`, instead of lists of numbers.
- Rust: `Headers::get_all` takes any `impl AsRef<[u8]>` name, such as
  `"accept"`, and its values borrow only from the headers.

### Fixed

- Python: on free-threaded CPython, threads freeing events no longer contend
  on their type's reference count, which made 8 threads slower than 4.
- A very large `max_header_count`, such as `2**63`, no longer panics or
  allocates a slot for every allowed field on each parse.
- A server uses `Transfer-Encoding: chunked` only when the current request
  parsed as HTTP/1.1 (RFC 9112 Section 6.1). After a reused exchange, a
  response to a rejected or unparsable request, or to none yet such as a
  `408`, ends by closing the connection.
- `peer_http_version` reports the version of a request rejected after its
  head parsed.
- A buffered CR after a request reports `NEED_DATA` whether or not its LF has
  arrived; a client at EOF holding a CR after a response raises
  `ErrorKind.UNEXPECTED`.
- A client that sent `Expect: 100-continue` with `Upgrade` accepts a `101`
  without `100 Continue` and stops waiting for it; a server must still send
  the `100` first (RFC 9110 Section 7.8).
- An empty `send_data()` no longer ends `client_is_waiting_for_100_continue`.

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

- The `ProtocolSwitched` event (Rust: `Event::ProtocolSwitched`) marks where
  HTTP ends: `trailing_data` holds the bytes received after it, and `eof`
  says whether the transport already closed.
- A client receives `ProtocolSwitched` after a `101` response, or after a
  `2xx` response to CONNECT with no `EndOfMessage` first (RFC 9110 Section
  9.3.6); a server, on its first poll after sending one once the request is
  complete.
- Python: `h11r.NEED_DATA` and `h11r.NEED_RESPONSE` alias the `ReceiveStatus`
  members, so a `match` can use `case h11r.NEED_DATA:`.
- Rust: `ProtocolError`, the error of `Connection::next_event`, holds either
  a `LocalProtocolError` or a `RemoteProtocolError`.
- `RemoteProtocolError.kind` (Rust: `RemoteProtocolError::kind()` and
  `ProtocolError::kind()`) classifies a peer failure as an `ErrorKind`:
  `MALFORMED`, `FRAMING`, `UNSUPPORTED`, `TOO_LARGE`, `TRUNCATED`,
  `NO_RESPONSE` or `UNEXPECTED`. Rust's `ErrorKind` is `#[non_exhaustive]`.
- `NO_RESPONSE` means the server closed the connection after the client's
  request and before any byte of a response, as on a stale pooled
  connection; `TRUNCATED` is a response cut short.
- `content_length` on received `Request`, `InformationalResponse` and
  `Response` events (Rust: `content_length()`) is the body length known
  before it is read: the `Content-Length`, or 0 for a message without a body
  (a request without framing fields, a response to HEAD).
- `content_length` is `None` for a chunked or close-delimited body and on a
  head the caller builds, and equality does not compare it.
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
  still fails by default.
- With that option, `Transfer-Encoding` frames the response and
  `Content-Length` is ignored whatever its value (RFC 9112 Section 6.3), so
  `content_length` is `None` for chunked content; `keep_alive` becomes false.
- The option is independent of `lenient` and has no effect on a server
  connection; an HTTP/1.0 response with `Transfer-Encoding` still fails
  (RFC 9112 Section 6.1).

### Changed

- **Breaking:** `ReceiveStatus.PAUSED` is now `ReceiveStatus.NEED_RESPONSE`
  (Rust: `NextEvent::Paused` is now `NextEvent::NeedResponse`): the request
  is complete and the server still owes its response, because a pipelined
  request is buffered or the request proposed an Upgrade or CONNECT switch.
- **Breaking:** a client never receives `NEED_RESPONSE`, and it is no longer
  returned after a protocol switch. Empty lines after a request are not a
  pipelined request, so a server polls `NEED_DATA` there.
- **Breaking:** a completed exchange starts the next cycle by itself: when
  the second message ends and `keep_alive` is true, both states are
  `State.IDLE` once that `end_of_message()` or `next_event()` call returns.
  A pipelined request still waits for the response before it to end, and a
  response sent before the request body was read still waits for that body.
- **Breaking:** a client that receives bytes other than empty lines while no
  response is due, after a complete response or before any request, raises
  `RemoteProtocolError` from `next_event()`, and `keep_alive` is false as
  soon as they arrive (RFC 9112 Sections 6.3 and 9.2).
- **Breaking:** once `next_event()` has returned `ConnectionClosed` or
  `ProtocolSwitched`, or raised `RemoteProtocolError`, later `next_event()`
  and `receive_data()` calls raise `LocalProtocolError` and leave the
  connection unchanged.
- **Breaking:** Rust: `Connection::next_event` returns
  `Result<NextEvent, ProtocolError>` instead of
  `Result<NextEvent, RemoteProtocolError>`. `ProtocolError` also offers
  `suggested_status_code()`.
- **Breaking:** a response head without a reason of its own carries the
  phrase registered for its status, such as `HTTP/1.1 200 OK` and
  `HTTP/1.1 100 Continue`; an unregistered status keeps an empty reason.
- **Breaking:** Python's `reason=None`, the default of `send_response()`,
  `send_informational_response()`, `Response` and `InformationalResponse`,
  selects that phrase, and `reason=b""` sends none. Rust's `Response::new`
  fills `reason` the same way.
- **Breaking:** Python: `Role`, `State`, `ReceiveStatus` and the new
  `ErrorKind` are `enum.Enum` classes: iterable, picklable and looked up by
  name, still compared with `is`, with unchanged `name`s. `Connection()`
  raises `TypeError` for a `role` that is not a `Role` member.
- **Breaking:** a head with more fields than `max_header_count` fails with
  `HTTP head exceeds max_header_count` (for trailers, `HTTP trailers exceed
  max_header_count`) instead of `invalid request head: too many headers`.
- A client whose server has failed is in `State.MUST_CLOSE` whether or not it
  had a request outstanding, instead of staying in `State.IDLE`.
- `local_state` and `peer_state` are documented as diagnostic views. Events,
  the two waits and `keep_alive` are enough to drive a connection.
- Python: docstrings live in the type stubs, where editors such as Pyright
  and Pylance show them; `help()` on the compiled classes and methods shows
  their signatures only.
- A client accepts a received response status from 600 through 999 as a
  server error (RFC 9110 Section 15) instead of raising `RemoteProtocolError`.
  Sending still requires 100 through 599; Rust's `send_response` rejects a
  received status above 599.
- A client that receives a rejection of its CONNECT request follows that
  response's framing and `Connection` field, and can reuse the connection. A
  server's rejection still carries `Connection: close` (RFC 9931 Section 8).
- A client discards empty lines (CRLF) received after a complete response or
  before its next request, instead of refusing to reuse the connection
  (RFC 9112 Section 9.2).
- A lenient client also accepts spaces and tabs at the end of a response's
  chunk-size line, such as `5 \r\n`, besides those already accepted around a
  chunk extension's `;` and `=` (RFC 9112 Section 7.1). Requests stay strict.
- A server discards bytes after a request that ends the connection, such as
  `Connection: close` or HTTP/1.0 without keep-alive, instead of reporting
  `PAUSED` and buffering them without limit (RFC 9112 Section 9.6).
- Rust: `Content-Length` values and chunk sizes are parsed as `u64`, so 32-bit
  targets accept lengths of 4 GiB and above.
- The receive buffer releases its memory once a read larger than 1 MiB (or
  than `max_head_bytes`, if that is larger) has been consumed, and reuses one
  allocation across smaller reads.
- `send_request()` raises `LocalProtocolError` once EOF has been received,
  even before `next_event()` reports `ConnectionClosed`.
- A request sent while another is in flight is refused for the connection
  state, whatever bytes are buffered.

### Removed

- **Breaking:** `Connection.start_next_cycle()` (Rust:
  `Connection::start_next_cycle`). The connection starts the next cycle
  itself.
- **Breaking:** the `Connection.trailing_data` property (Rust:
  `Connection::trailing_data`). Use `ProtocolSwitched.trailing_data`;
  `buffered_nbytes` still reports how many received bytes are buffered.

### Fixed

- A server response sent after the client's EOF now carries
  `Connection: close`, and `keep_alive` is false as soon as the EOF leaves no
  further request to read, whatever the request's framing, also when the
  response is sent before the request's `EndOfMessage` is polled.
- A client that sent `Expect: 100-continue` with `Upgrade`, then sent its
  content without waiting, accepts a `101` response that no `100 Continue`
  preceded.
- Python: `Headers(iterable)` no longer sizes its allocation from the
  iterable's `__len__`: a huge claimed length aborted the interpreter or
  raised `PanicException`, and now raises the usual `TypeError` or
  `ValueError`, or builds normally.

### Documentation

- The guides and examples recommend passing `recv()` bytes to
  `receive_data()`: `bytes` stays copy-free, while a `bytearray` or
  `memoryview` from a reused buffer is copied once.
- The first-client example reads more data on `NEED_DATA` instead of looping
  forever on an incomplete response.
- The asyncio server example rejects a `content_length` above its limit
  before it sends `100 Continue`, so a valid `Content-Length: 5, 5` no longer
  drops its connection.

## [0.4.0] - 2026-11-23

### Changed

- A final response sent before the request content has been read no longer
  forces `Connection: close`: the caller reads the rest of the content and
  reuses the connection, as `start_next_cycle()` still requires, or sends
  `Connection: close` itself.
- Closure is forced only when the rest of the content cannot arrive: the peer
  has already closed, or the client is still waiting for `100 Continue` and
  has sent none. A 408 response always carries `Connection: close`
  (RFC 9110 Section 15.5.9).
- Sending content where none is allowed names the reason instead of reporting
  `body exceeds Content-Length`: a request without `Content-Length` or
  `Transfer-Encoding`, a response to `HEAD`, or a 204, 205, or 304 response.
- The `lenient` documentation states that it affects only client connections.
- Python: `receive_data()` copies a `memoryview`, `bytearray`, or other
  buffer once into a `bytes` object and treats it like received `bytes`, so a
  64 KiB body read from a reused receive buffer takes about a third of the
  time. As with `bytes`, consecutive such reads within a body each produce
  their own `Data` event.

### Removed

- `send_request(body=...)` and `send_response(body=...)` (Rust:
  `send_request_with_body` and `send_response_with_body`). Send the head, then
  `send_data()` and `end_of_message()`, with an explicit `Content-Length`
  where wanted.

### Added

- Python: `Role`, `State`, and `ReceiveStatus` members have a `name`, such as
  `State.DONE.name == "DONE"`.

## [0.3.1] - 2026-11-01

### Changed

- Python: `receive_data()` keeps a `bytes` object that lies wholly within a
  message body instead of copying it, and the next `Data` event's `data` is
  that same object, so a large body takes about half the CPU time.
- Python: consecutive such `bytes` reads each produce their own `Data` event
  rather than one combined event; `bytearray` and `memoryview` input is
  copied as before.
- Header fields are checked once, as they are added, instead of on every
  send, so a `Headers` reused across responses is not scanned again.

## [0.3.0] - 2026-10-31

### Added

- Lenient parsing: `Connection(role, lenient=True)` (Rust:
  `Connection::new(role, limits).lenient()`) accepts received response heads
  that break HTTP syntax in ways mainstream clients tolerate. Requests are
  never parsed leniently, and the default stays exactly as strict as RFC 9110
  and RFC 9112.
- A lenient connection drops invalid field lines, such as a name containing
  `/`, and is then not reused; it accepts whitespace before a field's colon
  and between status-line elements.
- `Connection.keep_alive` (Rust: `Connection::keep_alive()`) reports whether
  HTTP may continue on the connection after the current exchange.
- Python events can be constructed directly, have a readable `repr()`, and
  support positional `match` patterns such as `case h11r.Response(404)`.
- `h11r.Headers` holds header and trailer fields: a
  `collections.abc.Sequence` of `(name, value)` byte pairs that behaves like a
  tuple, with `index()`, `count()`, and case-insensitive `get(name)` and
  `get_all(name)`.
- `h11r.Headers` converts received fields to Python objects only when read,
  and a `Headers` passed to a sending method is not converted again.
- `send_request()` and `send_response()` accept `body=` to send a complete
  message in one call (Rust: `send_request_with_body()` and
  `send_response_with_body()`), adding `Content-Length` for a body the
  message may carry when no framing field is present.
- A rejected `body=` leaves the connection unchanged, and a successful
  `CONNECT` response with an empty body returns only its head.
- Rust `Method` constants for registered methods, such as `Method::GET`.
  Parsing a registered method no longer allocates.
- The Rust crate has its own README with a tested client/server example, used
  as the docs.rs crate documentation.

### Changed

- Rust: header and trailer fields use the new `Headers` type instead of
  `Vec<(Vec<u8>, Vec<u8>)>`, and the `Header` alias for
  `(Vec<u8>, Vec<u8>)` is removed. All fields of a section share one buffer,
  so a section costs two allocations regardless of its size.
- Rust: build `Headers` from pairs, such as
  `Headers::from([("Host", "example.test")])`, and pass `Headers::new()` to
  `end_of_message()` when there are no trailers.
- Rust: the send methods take their message by value, as
  `send_request(Request)`,
  `send_informational_response(InformationalResponse)`,
  `send_response(Response)`, and `end_of_message(Headers)`, so fields added
  to a head, such as `Transfer-Encoding: chunked`, no longer copy the
  caller's fields.
- Python: event `headers` and `trailers` are `h11r.Headers` instead of tuples.
  Iteration, indexing, `len()`, and comparison with a tuple of byte pairs work
  as before; use `tuple(event.headers)` where a real tuple is required.
- Python: `State`, `Role`, and `ReceiveStatus` members are hashable, so they
  work in sets and as dictionary keys, and no longer compare equal to
  integers.
- Python: a status code outside 100–599 raises `ValueError` however large the
  integer; very large values previously raised `OverflowError`.
- Python: `RemoteProtocolError.suggested_status_code` is `None` on an
  instance raised outside the connection.
- A client-role `start_next_cycle()` now fails, and the connection must close,
  when peer bytes follow a complete response (RFC 9112 Section 6.3).
- Request targets must use the form their method allows: authority-form with
  a port from 1 to 65535 only for `CONNECT`, `*` only for `OPTIONS`, and
  origin-form or absolute-form otherwise, never with a fragment. Senders raise
  `LocalProtocolError` and receivers reject the request with status 400.
- `max_head_bytes` also bounds the total chunk-extension bytes of one message.
  Exceeding it raises `RemoteProtocolError` with status 400.
- A final response sent while request content remains unread now carries
  `Connection: close`, and the connection closes after the exchange, unless
  the remaining `Content-Length` content has arrived, even if not yet polled.
- HTTP/1.0 connections persist when the message carries
  `Connection: keep-alive` (RFC 9112 Section 9.3). A response to such a
  client gets `Connection: keep-alive` with a known length and
  `Connection: close` otherwise; a proxy sends `Connection: close` itself.
- A received response whose final transfer coding is not chunked, such as
  `Transfer-Encoding: gzip`, is read until the server closes instead of
  raising `RemoteProtocolError` (RFC 9112 Section 6.3). Codings before a
  final `chunked` are left in the body for the caller to decode.
- A request whose final transfer coding is not chunked suggests status 400
  instead of 501 (RFC 9112 Section 6.3); 501 remains for an unsupported
  coding before a final `chunked`.
- A request line longer than `max_head_bytes` suggests 414 instead of 431.
- A response sent after a peer protocol error also carries
  `Connection: close`.
- Rust: `DataParts.prefix` is a `DataPrefix`, which dereferences to the
  chunk-size line, and `DataParts.suffix` is `&'static [u8]`, so framing a
  chunk no longer allocates.
- Python: `send_data()` and `body=` sends copy the body once instead of
  twice.
- `Transfer-Encoding` is parsed as RFC 9110 Section 10.1.4 defines it: a
  comma inside a quoted parameter no longer splits a coding, and empty list
  elements are ignored (Section 5.6.1.2).
- A malformed transfer coding, or a registered coding such as `chunked` or
  `gzip` with parameters, is rejected with status 400.
- Senders raise `LocalProtocolError` under the field rules of RFC 9110 and
  RFC 9112 for the fields `h11r` interprets: a request without Host,
  including HTTP/1.0; more than one `Content-Length` value; an empty element
  in `Connection`, `Upgrade`, `Expect`, `TE`, or `Transfer-Encoding`;
  `Upgrade` without `Connection: upgrade`; a `426` without `Upgrade`; `TE`
  naming `chunked` or without `Connection: TE`; and invalid framing fields on
  a `HEAD` or `304` response.
- A request's Host field is written first.
- A client that receives a response with no request outstanding raises
  `RemoteProtocolError` instead of accepting it (RFC 9112 Section 9.2).
- `send_request()` raises `LocalProtocolError` when peer bytes arrived before
  it.
- A client stops reporting `keep_alive` once it receives EOF, and
  `start_next_cycle()` fails. A server still drains requests buffered before
  the client's EOF.
- A chunk extension may have whitespace after a valueless name, as the RFC
  9112 Section 7.1.1 grammar allows.
- Faster protocol processing throughout parsing, framing, and the Python
  binding. The README benchmark now models a browser calling a JSON API and
  shows the recorded result.

### Fixed

- A head or trailer section that is invalid within `max_head_bytes` now fails
  with the same error under every transport segmentation, where a segmented
  section could report 431 and the whole section 400.
- Invalid head or trailer bytes are rejected soon after they arrive instead
  of after `max_head_bytes` bytes have been buffered.
- Servers no longer send `1xx` responses to HTTP/1.0 clients (RFC 9110
  Section 15.2).
- Sending content in a `CONNECT` or `TRACE` request, or in a `205` response,
  raises `LocalProtocolError` (RFC 9110 Sections 9.3.6, 9.3.8, and 15.3.6),
  and a server receiving such a request rejects it with status 400.
- A `205` response without framing fields now carries `Content-Length: 0`
  instead of chunked framing.
- A response that itself ends keep-alive now carries `Connection: close`:
  one sent before a request arrives, such as a `408` on an idle reused
  connection, and one that rejects `CONNECT`.
- A response without content, such as one to `HEAD` or a `304`, that carries
  faulty framing fields (`Transfer-Encoding` in HTTP/1.0, or with
  `Content-Length`) now ends the connection, even with HTTP/1.0
  `Connection: keep-alive` (RFC 9112 Sections 6.1 and 6.3).
- Empty lines followed by EOF between messages, such as a stray CRLF after a
  request body, are a clean close instead of a truncated-head error
  (RFC 9112 Section 2.2).
- Trailer parsing stops at the end of the message, so a whitespace-led line
  that follows it is no longer read as a folded trailer.
- A response to an HTTP/1.0 client that carries both `Transfer-Encoding` and
  `Content-Length` raises `LocalProtocolError`, as it does for an HTTP/1.1
  client, instead of being sent with both removed.

## [0.2.2] - 2026-10-15

### Added

- Support for CPython 3.15 and free-threaded 3.15t.
- Wheels for musl-based Linux distributions such as Alpine (`musllinux_1_2`
  on x86_64 and aarch64), which previously built from the source
  distribution.
- `abi3t` stable-ABI wheels for CPython 3.15 and later, which install on both
  GIL-enabled and free-threaded builds without compiling from source.

## [0.2.1] - 2026-08-22

### Added

- Python's `Connection.buffered_nbytes` reports how many received bytes are
  held but not yet parsed, so an adapter can apply read back-pressure without
  materializing the backlog that `trailing_data` copies on every access.

## [0.2.0] - 2026-08-02

### Added

- A searchable Zensical documentation site with a guided learning path,
  task-oriented integration and advanced guides, generated Python API
  reference with typed stub signatures and PyO3 docstrings, and versioned
  Read the Docs deployment.
- Python transport adapters can pass byte-sized body proxies through
  `Connection.send_data_parts(body)`: a proxy declares its exact byte length
  with `nbytes`, and h11r returns the identical object for the transport to
  write.

### Changed

- Python 3.11 is the minimum supported version; wheels now target the
  `abi3-py311` stable ABI.
- `receive_data()` and `send_data()` read C-contiguous, unsigned-byte
  `bytearray` and `memoryview` arguments through safe per-byte buffer reads
  directly into the Rust input or output allocation, so `socket.recv_into()`
  loops with a reused buffer avoid a `bytes` allocation per read.
- Other buffer layouts and formats retain the previous copying behavior.
  Immutable `bytes` are borrowed directly.
- Back-to-back `pyperf` runs of release builds measured 3.5%–14.7% higher
  throughput than 0.1.0 across five protocol-layer workloads. These results
  exclude socket, TLS, async runtime, and application overhead.
- Rust core: `Event::Data` borrows the connection's input buffer instead of
  owning a copy, so an event must be dropped before the connection is used
  again. The Python `Data` event still owns its `bytes`.

## [0.1.1] - 2026-07-20

### Added

- Support for free-threaded CPython 3.14t, including version-specific wheels,
  with preview CI coverage for GIL-enabled and free-threaded CPython 3.15.
- Parallel operation across independent Python `Connection` instances;
  operations on one connection remain caller-serialized in protocol order.

## [0.1.0] - 2026-07-17

### Added

- Initial Rust core and Python package for Sans-I/O HTTP/1.1.
