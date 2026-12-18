# h11r Agent Guide

This file is an entry point. [CONTRIBUTING.md](CONTRIBUTING.md) is the guide
for every change: read its Design, Protocol behavior, Tests, and Pull
requests sections before editing, and its Benchmarks section before
optimizing. [RELEASING.md](RELEASING.md) covers releases.

`h11r` is a Sans-I/O HTTP/1.1 library (RFC 9110, 9112) whose product is the
Python package: `crates/h11r` is the Rust core (state, framing, parsing
through httparse), `crates/h11r-python` the PyO3 binding with the package
in `python/h11r`, its `_core.pyi` stub and the Python tests. `fuzz` holds the
cargo-fuzz targets, `docs/en` is the documentation source and
`examples/python` its included code.

## Rules for agents

- Ask before adding or changing public API in either language, adding a
  dependency, lifting the `unsafe` ban, or making a design change (a module
  boundary, the state model, a new abstraction), and before changing
  protocol behavior; bring the RFC text and what hyper, Go `net/http`,
  llhttp and actix-http do.
- Never loosen an assertion, widen the llhttp comparison, delete a test, or
  lower a coverage floor to make a check pass.
- Iterate with `cargo test -p h11r --test conformance <filter>` (or
  `--test protocol`, `--lib`), and with `make develop` followed by
  `uv run --locked pytest crates/h11r-python/tests/<file> -k <expr>` after
  any Rust change; then run `make check`.
