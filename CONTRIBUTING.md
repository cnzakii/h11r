# Contributing to h11r

Bug reports, fixes, tests, documentation, API feedback and performance
improvements are welcome. h11r is a Sans-I/O HTTP/1.1 protocol library; work
outside that scope is not accepted. Participation is governed by the
[Code of Conduct ↗](https://github.com/cnzakii/h11r/blob/main/CODE_OF_CONDUCT.md);
report vulnerabilities as
[the security policy ↗](https://github.com/cnzakii/h11r/blob/main/SECURITY.md)
describes, not in a public issue.

## Reporting a bug

Open an issue with:

- the h11r version (`h11r.__version__`, or the crate version for Rust), the
  Python version and whether it is free-threaded, the operating system and
  architecture, and whether h11r came from a PyPI wheel or was built from
  source (then the commit and `rustc --version`);
- the smallest reproduction: the bytes passed to `receive_data()` as a Python
  `bytes` literal and the calls made, the events or statuses `next_event()`
  returned, and what you expected instead, with the RFC section if you rely
  on one;
- the complete traceback or error, and for an interoperability problem the
  peer and its version.

## Proposing a change

Open an issue before a pull request, for a fix as for a feature, so that the
problem and the approach are agreed before the code. A pull request without an
agreed issue may be closed. Public API in either language, protocol behavior,
a new dependency and a design change (a module boundary, the state model, a
new abstraction) need that agreement most. For protocol behavior, quote the
RFC text and show how the implementations under
[Protocol behavior](#protocol-behavior) behave.

## Development setup

Install Git, [uv](https://docs.astral.sh/uv/), Make, Rust 1.88 or newer with
rustup, and a C compiler and linker supported by Rust, then run:

```console
git clone https://github.com/cnzakii/h11r.git
cd h11r
rustup component add rustfmt clippy
uv sync --locked
uv run --locked pre-commit install
```

`.python-version` sets the development interpreter. Run the checks that CI
runs before you push:

```console
uv run --locked pre-commit run --all-files
make test-rust test-python stubtest
uv build --package h11r
```

Python tests import the installed extension: `make test-python` and
`make stubtest` rebuild it in release mode first, and `make develop` rebuilds
it alone before a focused `uv run --locked pytest`. `make check` runs the
hooks (Ruff, ty, rustfmt, Clippy), both test suites, stubtest and the strict
documentation build. `make fuzz` also needs a nightly toolchain and
`cargo-fuzz`, and `make coverage` needs `cargo-llvm-cov`. To test
free-threaded support, select the interpreter explicitly (`3.15t` likewise):

```console
uv sync --locked --python 3.14t
UV_PYTHON=3.14t make test-python
```

CI adds the tests on every supported Python (CPython 3.11 through 3.15,
free-threaded 3.14t and 3.15t) on Linux x86_64, and on the development Python
on Linux, macOS and Windows on x86_64 and Arm64 and in Alpine for musllinux;
Rust on stable and the minimum supported version; a fuzzing smoke run
(`make fuzz`, see
[fuzz/README.md ↗](https://github.com/cnzakii/h11r/blob/main/fuzz/README.md));
and a wheel rebuilt from the sdist. A change to the build or the version also
builds and tests every release wheel. Actions are pinned to commit SHAs, which
Dependabot updates, except `dtolnay/rust-toolchain`: it has no release tags,
so its pin is refreshed by hand to a current `master` commit.

CI enforces coverage floors: `fail_under` in `pyproject.toml` for Python and
`--fail-under-lines` in the Makefile's `coverage` target for Rust. Each is the
measured total rounded down, minus one point, and never below 90; the pull
request that raises the total raises the floor, and a floor is never lowered.
Codecov fails a pull request that lowers the total by more than one point.

## Design

- HTTP/1.1 is the whole product: no other protocols, no umbrella project.
  Sockets, TLS, async runtimes, timeouts, clients, servers and connection
  pools stay outside: callers pass received bytes in and send what comes out.
  Lending internal buffers to the caller's socket reads is I/O too. Upgrade
  and handoff belong here only where HTTP/1.1 requires the connection
  boundary; the next protocol belongs to the caller.
- The Python package is the product and the Rust crate serves it: a Rust API
  change must still let the binding express `_core.pyi`.
- The Rust core owns connection state, framing, parsing (heads through
  httparse) and validation, without PyO3 or I/O. The binding owns the Python
  objects, event and error translation, buffer handling, stubs and packaging;
  it adds no protocol rules, and no modes or flags to the core, so both
  languages behave the same.
- Validate once, where data enters, and trust it inside. Offer one way to do
  each thing; add a dependency only for a current need. Share a conversion or
  helper rather than copying it; two copies of one rule drift apart.
- `LocalProtocolError` means the caller asked for something the state or
  framing forbids, `RemoteProtocolError` that the peer sent invalid input; the
  message names the broken rule, and a rejected call leaves the connection
  unchanged. The binding raises them only through its shared conversions in
  `crates/h11r-python/src/api/mod.rs`, never ad hoc exceptions.
- Both crates forbid `unsafe`, so a bug in h11r panics instead of corrupting
  memory. Lifting it for one module takes a measured gain safe code cannot
  reach, a `// SAFETY:` comment on each block and fuzz coverage.
- On free-threaded CPython the extension runs without the GIL. Immutable
  `bytes` may be borrowed or held; any other buffer is copied once before it
  is read, since another thread may mutate it. Event and value classes are
  `frozen`.
- Python docstrings live in `crates/h11r-python/python/h11r/_core.pyi` and
  state what a method returns, raises and owns; stubtest checks the stub
  against the built extension. A `///` comment on a `#[pyclass]`,
  `#[pymethods]` item or exception becomes the runtime `__doc__`, so the
  binding keeps Rust-only notes in `//` comments.
- Platform-specific code builds and runs only where it is implemented, is
  verified on that platform, and its tests skip elsewhere with a reason.
- Decide whether a defect is a local slip or a symptom of a structural
  problem (a duplicated rule, state spread across flags, a value stored at the
  wrong scope); fix a structural one once at its root.
- Before 1.0, make a breaking change in either language when it buys
  correctness, speed or a cleaner API, and record it in CHANGELOG.md; a wrong
  design is replaced, not kept beside its replacement.

## Protocol behavior

Protocol behavior follows RFC 9110 and RFC 9112 with their updates, errata
and the IANA registries. The default is exactly as strict as the RFCs, never
stricter; where strictness hurts interoperability, or the RFC leaves a choice
open, follow what hyper, Go `net/http`, llhttp and actix-http do (h11 is one
data point), with a documented rule or an option where they disagree. A
difference caused by httparse is documented as a known deviation, not worked
around. Cite the RFC section beside the code or test, and name the
implementations compared in the pull request.

## Tests

- A test states one claim about a contract (a docstring, an RFC requirement,
  a lifecycle promise or an actionable error), is named as that claim, and
  fails on a plausible wrong implementation. Assert the whole observable
  result, such as the complete wire bytes, with `pytest.raises(...,
  match=...)` on the part of an error the caller relies on. For a fix, break
  the code once by hand and confirm a test fails.
- Extend the module that holds a test's neighbors before adding one:
  `crates/h11r/tests/conformance.rs` for an RFC requirement, citing the
  section; `crates/h11r/tests/protocol.rs` for engine behavior;
  `crates/h11r-python/tests` for the Python API, with `test_interop*.py` for
  h11, wsproto, the standard library, llhttp, curl and Node.js; `fuzz` for
  hostile input. Tests never import from each other; shared fixtures go in a
  `conftest.py`.
- A legitimate difference from llhttp is a row, with its RFC section, in the
  `DIFFERENCES` table of `test_interop_llhttp.py`, never a looser comparison,
  which would also hide the next difference.
- Feed received bytes both whole and one byte at a time when framing is
  involved. Warnings are errors. Never add guards or fallbacks to the
  implementation so that a test can pass an impossible input.

## Documentation

The site is built with Zensical from `zensical.toml`. English pages in
`docs/en` are the source; each other language mirrors them page for page under
`docs/<lang>`, as
[docs/translating/README.md ↗](https://github.com/cnzakii/h11r/blob/main/docs/translating/README.md)
describes. The API reference is generated from the type stubs, so the docs
build never compiles Rust. `make docs-serve` builds every language into
`site/` and serves it at `http://localhost:8000`.

Code on the pages is included from `examples/python` with `--8<--` snippets;
edit the example, never a copy. `crates/h11r-python/tests/test_examples.py`
runs each example and compares its output exactly, so printed output never
contains timing values. The Rust API is documented by rustdoc on docs.rs, with
`crates/h11r/README.md` as its front page and doctest. Read the Docs builds
pull request previews with strict validation, `latest` from `main` and
`stable` from the newest release.

## Benchmarks

CodSpeed measures `crates/h11r-python/benchmarks/test_codspeed.py` on every
pull request against `main`; run it locally with `uv run --locked --group
benchmark pytest crates/h11r-python/benchmarks/test_codspeed.py --codspeed`.
The Rust core has Criterion benchmarks: `cargo bench -p h11r`.

The README's comparison with h11, `crates/h11r-python/benchmarks/compare.py`,
joins a client and a server of one library in memory and times them with
pyperf; its module docstring lists the scenarios and the terms both libraries
are held to. `--readme` writes the tables between `<!-- benchmark:start -->`
and `<!-- benchmark:end -->`, which are never edited by hand. Measure a
committed checkout on an idle machine, with the extension built in release
mode:

```console
uv sync --locked --group benchmark
make develop
uv run --no-sync python crates/h11r-python/benchmarks/compare.py --readme
```

On Linux, run `uv run --no-sync python -m pyperf system tune` first, and read
pyperf's warnings before publishing. `--quick`, `--stack` and `--only` give
fast, partial runs; `--readme` refuses a partial run. `receive_buffer.py`
isolates one 64 KiB `receive_data()` call for changes at the Python/Rust
boundary. The recorded environment never includes host or user names or
paths. A pull request that claims a performance change includes before and
after measurements.

## Pull requests

A pull request does one thing and fills in the pull request template. A
contract changes in one pull request: for Python, its runtime code, the
exports in `__init__.py`, `_core.pyi`, tests and documentation, with
translations updated or marked as lagging as the translation guide asks; for
Rust, its code, rustdoc and tests. Pull requests are squash-merged: keep one
commit on the branch, amended rather than followed by fix-ups, and keep the
title and description current, since they become the commit on `main`.

Add an entry under `## [Unreleased]` in CHANGELOG.md (add the heading if it is
missing) for anything a user would notice. Entries are written for users, a
line or two each: what changed and, for a `**Breaking:**` change, what to do
instead. Prefix a change to one language's API with `Python:` or `Rust:`, list
breaking entries first in each section, and leave reasoning, comparisons and
implementation details to the pull request. Released sections keep their
facts; only their wording may be tidied.

It is merged once CI passes and a maintainer approves it. Releases are
described in
[RELEASING.md ↗](https://github.com/cnzakii/h11r/blob/main/RELEASING.md). By
contributing, you agree that your contribution is licensed under the project's
[MIT License ↗](https://github.com/cnzakii/h11r/blob/main/LICENSE).
