<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://github.com/cnzakii/h11r/raw/refs/heads/main/docs/overrides/assets/brand/h11r-lockup-dark.svg">
    <img src="https://github.com/cnzakii/h11r/raw/refs/heads/main/docs/overrides/assets/brand/h11r-lockup-light.svg" height="56" alt="h11r">
  </picture>
</h1>

<p align="center">
  <strong>A fast, typed <a href="https://sans-io.readthedocs.io/">Sans-I/O</a> HTTP/1.1 engine with a Rust core and Python API.</strong>
</p>

<p align="center">
  <a href="https://github.com/cnzakii/h11r/actions/workflows/ci.yml"><img src="https://github.com/cnzakii/h11r/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://codecov.io/gh/cnzakii/h11r"><img src="https://codecov.io/gh/cnzakii/h11r/graph/badge.svg" alt="codecov"></a>
  <a href="https://pypi.org/project/h11r/"><img src="https://img.shields.io/pypi/v/h11r.svg" alt="PyPI"></a>
  <a href="https://crates.io/crates/h11r"><img src="https://img.shields.io/crates/v/h11r.svg" alt="Crates.io"></a>
  <a href="https://docs.rs/h11r"><img src="https://docs.rs/h11r/badge.svg" alt="docs.rs"></a>
  <a href="https://github.com/cnzakii/h11r/blob/main/crates/h11r-python/pyproject.toml"><img src="https://img.shields.io/badge/Python-3.11%20to%203.15-3776AB?logo=python&amp;logoColor=white" alt="Python 3.11–3.15"></a>
  <a href="https://github.com/cnzakii/h11r/blob/main/Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.88%2B-000000?logo=rust&amp;logoColor=white" alt="Rust 1.88+"></a>
  <a href="https://github.com/cnzakii/h11r/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
</p>

Build HTTP/1.1 clients, servers, proxies, and protocol tools on the transport
and runtime you already use. `h11r` turns received bytes into typed events and
your calls into bytes to send; your code decides how and when those bytes move.

> `h11r` is currently alpha software. Its public API may change before the first
> stable release.

## Why h11r

- **Fast.** On requests and 1 MiB transfers, `h11r` completes
  HTTP/1.1 exchanges 4–20× faster than the pure-Python [h11][h11] in every
  [measured scenario](#performance).
- **Strict about message boundaries.** Ambiguous framing such as
  `Transfer-Encoding` with `Content-Length` is rejected, request targets must
  match their method, and a client never treats unsolicited bytes as a
  response, so peers cannot be led to disagree about where a message ends.
- **Python-native and typed.** Immutable events with readable `repr()`,
  `match` support, Python exceptions, and precise stubs for editors and type
  checkers.
- **Fits any runtime.** `h11r` never opens sockets or starts an event loop, so
  the same code works with `asyncio`, threads, Trio, or in-memory tests.

## Installation

```console
python -m pip install h11r
```

Or add it to a [uv](https://docs.astral.sh/uv/) project:

```console
uv add h11r
```

`h11r` supports CPython 3.11 through 3.15, including free-threaded 3.14t and
3.15t. Wheels are published for Linux (glibc and musl), macOS, and Windows.

The protocol core is also a Rust crate with its own [API docs][rust-api]:

```console
cargo add h11r
```

## Example

A client and a server exchange one request in memory. A real program writes
each returned `bytes` object to its socket and passes the bytes it reads to
`receive_data()`.

```python
import h11r

client = h11r.Connection(h11r.Role.CLIENT)
server = h11r.Connection(h11r.Role.SERVER)

server.receive_data(
    client.send_request("GET", "/hello", [("Host", "example.test")])
    + client.end_of_message()
)
print(server.next_event())
print(server.next_event())

client.receive_data(
    server.send_response(200, [("Content-Type", "text/plain"), ("Content-Length", "7")])
    + server.send_data(b"Hello!\n")
    + server.end_of_message()
)
while not isinstance(event := client.next_event(), h11r.EndOfMessage):
    print(event)
print(client.keep_alive)
```

```text
Request(method=b'GET', target=b'/hello', headers=Headers([(b'Host', b'example.test')]), http_version=b'1.1')
EndOfMessage(trailers=Headers([]))
Response(status_code=200, reason=b'OK', headers=Headers([(b'Content-Type', b'text/plain'), (b'Content-Length', b'7')]), http_version=b'1.1')
Data(data=b'Hello!\n', chunk_start=False, chunk_end=False)
True
```

Each message is a head, any number of `send_data()` calls, and
`end_of_message()`. A request with content declares `Content-Length` or
`Transfer-Encoding: chunked`; an HTTP/1.1 response without either is sent
chunked.

## What h11r handles

Each `Connection` is one endpoint of an HTTP/1.1 connection, in the client or
server role: `Content-Length` and chunked bodies, keep-alive, pipelining,
informational responses, trailers, HTTP/1.0 peers, and protocol handoff after
Upgrade or CONNECT. Header sections have byte and field-count limits, and
local API misuse is reported separately from remote protocol errors.

Your application owns sockets, TLS, buffering, connection pooling, routing,
retries, timeouts, and body size limits. Calls are synchronous and never block
on I/O. Drive each `Connection` from one thread or task at a time; separate
connections can run in parallel, including on free-threaded CPython.

## Documentation

- [Your first request][first-request]: start here. The tutorials go on to a
  client/server round trip over a real stream and a streamed body.
- [Guides][guides]: serve with asyncio, handle events, reuse connections, and
  handle errors and limits.
- [Advanced][advanced]: passthrough writes and protocol handoff after Upgrade
  or CONNECT.
- [API reference][python-api]: methods, events, header fields, and
  exceptions.
- [Runnable examples][examples]: complete programs used throughout the
  documentation.

## Performance

[`crates/h11r-python/benchmarks/compare.py`][benchmark-script] runs a client
and a server of the same library in memory on one core, so the numbers are
what the protocol work costs, without sockets, TLS, or an event loop. Request
rates and latency follow gRPC's benchmarking guide: one request in flight,
then 16 pipelined as in TechEmpower's Plaintext test. Timing follows pyperf's
guidance. Each table compares one dimension; the last column is how many
times better h11r does, or h11 where it names h11.

<!-- benchmark:start -->

**Requests per second** (higher is better)

|  | h11r | h11 | h11r advantage |
|---|---:|---:|---:|
| 1 in flight | 315,114 | 21,396 | 14.7× |
| 1 in flight, browser headers | 245,630 | 15,452 | 15.9× |
| 16 pipelined | 993,672 | 50,739 | 19.6× |
| new connection each | 277,473 | 17,836 | 15.6× |

**Bulk transfer, Gbit/s** (higher is better)

|  | h11r | h11 | h11r advantage |
|---|---:|---:|---:|
| download, 1 MiB in 64 KiB writes | 283 | 51.6 | 5.5× |
| upload, 1 MiB in 64 KiB writes | 286 | 50.6 | 5.7× |
| upload, chunked, 100 writes of 10 KiB | 75.1 | 16.2 | 4.6× |

<details>
<summary>Request latency and memory</summary>

**Request latency, µs** (lower is better)

|  | h11r | h11 | h11r advantage |
|---|---:|---:|---:|
| P50, 1 in flight | 3.17 | 45.3 | 14.3× |
| P99, 1 in flight | 4.04 | 54.4 | 13.5× |
| P50, 1 in flight, browser headers | 4.04 | 63.0 | 15.6× |
| P99, 1 in flight, browser headers | 5.29 | 76.5 | 14.5× |

**Memory per idle connection, KiB** (lower is better)

|  | h11r | h11 | h11r advantage |
|---|---:|---:|---:|
| HTTP/1.1 | 0.458 | 0.938 | 2.0× |

</details>

_Environment: h11r 0.6.0 · h11 0.16.0 · CPython 3.13.12 · Apple M4 · Darwin arm64 · 2026-12-12_

<!-- benchmark:end -->

These are protocol-layer measurements. End-to-end gains depend on how much of
your program's time goes to HTTP/1.1 processing rather than sockets, TLS, and
application work.

## Related projects

[ngh2](https://github.com/cnzakii/ngh2) (HTTP/2) and [ngquic](https://github.com/cnzakii/ngquic) (QUIC and HTTP/3)
are the other Sans-I/O protocol libraries for Python in this family.

## Contributing

See [CONTRIBUTING.md][contributing-guide] for development and testing, and
[RELEASING.md][releasing-guide] for releases.

## License

MIT

[benchmark-script]: https://github.com/cnzakii/h11r/blob/main/crates/h11r-python/benchmarks/compare.py
[examples]: https://github.com/cnzakii/h11r/tree/main/examples/python
[first-request]: https://h11r.readthedocs.io/learn/first-request/
[guides]: https://h11r.readthedocs.io/guides/asyncio-server/
[advanced]: https://h11r.readthedocs.io/advanced/passthrough-writes/
[python-api]: https://h11r.readthedocs.io/reference/
[h11]: https://h11.readthedocs.io/
[contributing-guide]: https://github.com/cnzakii/h11r/blob/main/CONTRIBUTING.md
[releasing-guide]: https://github.com/cnzakii/h11r/blob/main/RELEASING.md
[rust-api]: https://docs.rs/h11r
