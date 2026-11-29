# h11r Repository Guidance

Read [CONTRIBUTING.md](CONTRIBUTING.md) first: its setup, checks, protocol
decision rules, code conventions and test rules apply to every change. This
file adds what an agent needs beyond them.

## Product Boundary

- `h11r` is a Sans-I/O HTTP/1.1 protocol library (RFC 9110, 9112) with a
  Rust core, the `h11r` crate on crates.io, and a Python package, a PyO3
  binding over that crate.
- HTTP/1.1 is the whole product, not one module in a larger protocol suite. Do
  not add other protocol implementations or an umbrella-project hierarchy.
- The Rust core owns connection state, framing, parsing and validation; it
  parses heads through httparse. The binding owns the Python objects, event
  and error translation, buffer handling, type stubs and packaging, and adds
  no protocol rules of its own.
- Upgrade and handoff behavior belongs here only where HTTP/1.1 requires the
  connection boundary; ownership of the next protocol stays with the caller.
- Sockets, TLS, async runtimes, timeouts, clients, servers and connection
  pools stay outside: callers pass received bytes in, and send what comes
  out.
- RFCs and their errata are authority. hyper, Go `net/http`, llhttp,
  actix-http and h11 are observed practice, evidence about interoperability
  rather than specification.

## Design Rules

- Dependencies point one way: the binding builds on the core, which depends
  neither on PyO3 nor on I/O, and the binding adds no modes or flags to it.
- Share a conversion or helper rather than copying it; two copies of one
  rule drift apart.
- An error surfaces on the object the caller holds, so the caller knows
  what failed. A rejected call leaves the connection unchanged.
- Public API grows only for a caller who needs it, in both languages.
- Platform-specific code builds and runs only where it is implemented, and
  its tests skip elsewhere with a stated reason.

## Native Code Rules

- Both crates forbid `unsafe` code; keep it that way.
- Python docstrings live in `crates/h11r-python/python/h11r/_core.pyi`. A
  `///` comment on a `#[pyclass]`, `#[pymethods]` item or exception becomes
  the runtime `__doc__`, so the binding keeps Rust-only notes in `//`
  comments; the core crate's rustdoc is its docs.rs API.
- The extension runs without the GIL on free-threaded CPython. Immutable
  `bytes` may be borrowed or held; any other buffer is copied once before it
  is read, since another thread may mutate it. Event and value classes are
  `frozen`.
- Core errors become `LocalProtocolError` or `RemoteProtocolError` through
  the binding's shared conversions, never ad hoc exceptions.
- Ruff and ty do not check Rust: binding changes must also pass rustfmt and
  Clippy, compile, and run the relevant Rust and Python tests.

## Working Rules

- Read the affected implementation, its callers, tests, exports, stubs and
  configuration before editing. Establish the requested outcome and its
  non-goals before adding files or abstractions.
- Open an issue or ask before adding public API, changing protocol behavior
  or making a substantial design change, as CONTRIBUTING.md asks. For a
  protocol choice, present the RFC text and implementation comparison behind
  it.
- A Python contract changes in its runtime code, exports, stub, tests and
  changelog together; a Rust contract in its code, rustdoc, tests and
  changelog.
- Tests never import from each other; shared fixtures live in `conftest.py`.
- Verify platform-specific behavior on that platform. For a fix, break the
  code once by hand and confirm a test fails.
- Run the checks of CONTRIBUTING.md on what you touch, and report exactly
  which ran and their results. Never claim that a check passed without
  running it.
- Actions are pinned to commit SHAs, which Dependabot updates, except
  `dtolnay/rust-toolchain`: it has no release tags, so its pin is refreshed
  by hand to a current `master` commit.
- Keep generated output, local environments, editor state, temporary
  reports and personal instructions out of version control.
