# Contributing to h11r

Bug fixes, tests, documentation, API feedback, performance improvements, and
changes that simplify the implementation are welcome. h11r is a Sans-I/O
HTTP/1.1 protocol library; work outside that scope is not accepted. Please
open an issue before adding public API, changing protocol behavior, or making
a substantial design change. Report vulnerabilities through
[the security policy ↗](https://github.com/cnzakii/h11r/blob/main/SECURITY.md),
not a public issue. Participation is governed by the
[Code of Conduct ↗](https://github.com/cnzakii/h11r/blob/main/CODE_OF_CONDUCT.md).

## Development Setup

You need Git, uv, Make, Rust 1.88 or newer installed with rustup, with its
`rustfmt` and `clippy` components, and a C compiler and linker supported by
Rust:

```console
git clone https://github.com/cnzakii/h11r.git
cd h11r
rustup component add rustfmt clippy
uv sync --locked
uv run --locked pre-commit install
```

`.python-version` sets the development interpreter. `make test-python` builds
the extension in release mode with maturin before it runs the Python tests.

## Checks

Run the same static checks as the pre-commit hook, then the tests and both
distribution formats:

```console
uv run --locked pre-commit run --all-files
make test-rust test-python
uv build --package h11r
```

`make check` runs the hooks (`make lint`), both test suites and the strict
documentation build. To check free-threaded support locally, select the
interpreter explicitly, and use `3.15t` the same way:

```console
uv sync --locked --python 3.14t
UV_PYTHON=3.14t make test-python
```

CI runs the same checks and adds what a laptop cannot: the tests on every
supported Python (CPython 3.11 through 3.15, free-threaded 3.14t and 3.15t)
on Linux x86_64, and on the development interpreter on Linux, macOS and
Windows, each on x86_64 and Arm64, in Alpine for the musllinux wheels, the
Rust tests on stable and on the minimum supported Rust version, a fuzzing
smoke run (`make fuzz`, see
[fuzz/README.md ↗](https://github.com/cnzakii/h11r/blob/main/fuzz/README.md)),
coverage floors for Rust and Python, and a wheel rebuilt from the sdist.
Changes to the build or the version also build and test every release wheel.

The coverage floors, `fail_under` in `pyproject.toml` for the Python package
and `--fail-under-lines` in the Makefile's `coverage` target for Rust, are
each the measured total rounded down, minus one point, and never below 90.
The pull request that raises the total raises the floor to match; the floor
is never lowered. Codecov likewise fails a pull request that lowers the total
by more than one point from its base.

Add or update tests for observable behavior changes. Keep public exports,
type stubs, documentation and native behavior synchronized.

## Documentation

The site is built with Zensical from `zensical.toml`. English pages live in
`docs/en` and are the source; every other language mirrors them page for page
under `docs/<lang>`, as [docs/translating/README.md ↗](https://github.com/cnzakii/h11r/blob/main/docs/translating/README.md)
describes. The API reference is generated from the type stubs, which hold the
public docstrings of the compiled extension, so the docs build never compiles
Rust. `docs/griffe_stub_overloads.py` documents overloads that have no
implementation, and `docs/griffe_private_aliases.py` shows what the stubs'
private type aliases stand for. Build every language into `site/` and preview
them together at `http://localhost:8000`:

```console
make docs-serve
```

Theme colors, fonts and the logo live in `docs/overrides/assets`. The Rust
API is documented by the crate's rustdoc on docs.rs, with
`crates/h11r/README.md` as its front page and doctest.

Code on the pages is included from `examples/python` with `--8<--` snippets,
using named sections for parts of a program; do not keep copies.
`crates/h11r-python/tests/test_examples.py` runs each example and compares its
output exactly, so printed output never contains timing values.

Read the Docs builds pull request previews with strict validation, `latest`
from `main`, and `stable` from the newest release, using `.readthedocs.yaml`.

## Code Conventions

### Protocol Decisions

Decide protocol behavior from the current specifications: RFC 9110 for
semantics and RFC 9112 for messaging, with their formal updates (such as
RFC 9931) and errata, and the IANA registries for names and codepoints.
Implementations are evidence about interoperability, never authority.

- Where following an RFC strictly does not hurt interoperability, follow it.
- Where it does, add a documented compatibility rule or an option.
- Where an RFC leaves behavior open or optional, follow mainstream
  implementations. Compare hyper, Go `net/http`, llhttp (Node.js), and
  actix-http, with h11 as one data point, not the reference.
- Where those implementations disagree, add a parameter; where they nearly
  all agree and the RFC is firm, follow them without one.
- The default stays exactly as strict as the RFCs, never stricter. Lenient
  behavior relaxes only what mainstream implementations tolerate without
  changing message framing, and is documented.
- A difference caused by httparse that h11r cannot align is documented as a
  known deviation rather than worked around. A difference caused by h11r's
  own code is fixed there.

Cite the RFC section beside the code or test that implements a rule, and name
the implementations compared in the pull request.

### Boundaries

- Protocol state and framing live in the Rust core, which does not depend on
  PyO3 or perform I/O. The Python layer converts inputs, outputs, and errors
  into natural Python and adds no protocol rules of its own.
- Validate once, where data enters: arguments of public methods and bytes
  received from the peer. Inside, trust validated values; do not add checks
  that restate types.
- Offer one way to do each thing. Before 1.0, an incorrect design is replaced
  directly, without compatibility aliases or shims.
- Prefer the standard library and existing dependencies. Add a dependency
  only for a current need.
- Avoid copies and repeated conversions on per-message and per-byte paths,
  and measure a change that claims to.

### Naming and Errors

- Public names follow each language's conventions and describe HTTP
  behavior, not implementation mechanics.
- `LocalProtocolError` means the caller asked for something the current state
  or framing forbids; `RemoteProtocolError` means the peer sent invalid input.
  A message names the rule that was broken, so the caller can act on it.
- A rejected call leaves the connection unchanged.

### Style

- Ruff formats and lints Python, ty checks types, and rustfmt and Clippy
  check Rust; the pre-commit hooks run them all.
- Separate the logical steps of a function with a single blank line.
- Comments state what the code does, or why when the code cannot show it.
  They do not discuss alternatives or history. Docstrings state the
  contract: what a method returns, raises and owns.

## Tests

A test states one claim about a contract and fails when that claim breaks.

### What to Test

- Start from a contract the code owns: a public docstring, an RFC
  requirement the library is responsible for, a lifecycle promise, or an
  error the caller can act on.
- Name the plausible wrong implementation the test would catch; if no
  realistic bug fails it, do not write it.
- Do not test httparse internals, private helpers, or annotation spelling.
  Do test that h11r wires them correctly.
- Take edge cases from the input domain and the defined states: length and
  limit boundaries, every lifecycle state, arbitrary transport segmentation,
  and messages that real peers send.
- Match the evidence to the claim: focused tests for behavior, interoperability
  tests for real peers, fuzzing for hostile input and state exploration, and
  benchmarks for performance.

### Tests Never Justify Defensive Code

Do not add guards, `isinstance` checks or fallback branches to the
implementation so that a test passes with an impossible input.

### How to Write a Test

- Name the test as its claim, such as
  `a_held_body_counts_as_received_when_the_response_is_sent`.
- Separate arrange, act and assert with single blank lines, and assert the
  whole observable result with equality where possible, such as the complete
  wire bytes of a message.
- Use `pytest.raises` with the specific exception and a `match` on the part
  the caller relies on, and `pytest.mark.parametrize` with readable ids for
  one rule over many inputs.
- Put a test where its claim comes from:
  - `crates/h11r/tests/conformance.rs` for an RFC requirement, with a
    comment citing the section;
  - `crates/h11r/tests/protocol.rs` for engine behavior;
  - `crates/h11r-python/tests` for the Python API and its conversions;
  - `crates/h11r-python/tests/test_interop.py` for exchanges with h11,
    wsproto and the standard library, `test_interop_llhttp.py` for parsing
    compared with llhttp, and `test_interop_peers.py` for curl and Node.js
    over sockets;
  - `fuzz` for parsing and state exploration.
- Feed received bytes both whole and one byte at a time when framing is
  involved; transport boundaries carry no protocol meaning.
- `test_interop_llhttp.py` feeds the same bytes to h11r and llhttp (through
  httptools) and requires them to agree; every legitimate difference is
  listed in its `DIFFERENCES` table with the RFC section, so add a row, never
  loosen the comparison. `test_interop_peers.py` skips when curl or Node.js
  is not on `PATH`.
- Warnings are errors. For a contract whose failure is costly, such as
  framing or reuse, break the code once by hand and confirm that a test fails.

## Benchmarks

CodSpeed measures the benchmarks in
`crates/h11r-python/benchmarks/test_codspeed.py`, the h11r side of the
published scenarios, on every pull request and reports changes against
`main`. Run them locally with:

```console
uv run --locked --group benchmark pytest crates/h11r-python/benchmarks/test_codspeed.py --codspeed
```

The Rust core has Criterion benchmarks in `crates/h11r/benches`; run them
with `cargo bench -p h11r`.

The comparison the README publishes,
`crates/h11r-python/benchmarks/compare.py`, runs h11r against h11: a client
and a server of one library joined in memory, so the numbers are protocol
work on one core, without sockets or an event loop. It measures requests per
second with their latency, pipelined requests, a new connection per request,
bulk transfer and memory per idle connection, timed with pyperf; its module
docstring lists the terms both libraries are held to and the sources the
scenarios follow.

`compare.py --readme` writes the README's tables and environment line
between `<!-- benchmark:start -->` and `<!-- benchmark:end -->`; never edit
them by hand. Measure a committed checkout on an otherwise idle machine, with
the extension built in release mode:

```console
uv sync --locked --group benchmark
uv --directory crates/h11r-python run --no-sync maturin develop --release
uv run --no-sync python crates/h11r-python/benchmarks/compare.py --readme
```

`crates/h11r-python/benchmarks/environment.py` records the environment with
the results: the CPU model, the operating system and architecture, the Python
version and implementation and whether it is free-threaded, the measured
libraries' versions and the date. It never records host or user names, paths,
the interpreter's location or the kernel release, and `--readme` refuses a
partial run.

pyperf's own metadata stays out of the results. On Linux, run
`uv run --no-sync python -m pyperf system tune` first, and read pyperf's
warnings before publishing. `--quick`, `--stack` and `--only` give fast,
partial runs while iterating. `receive_buffer.py` isolates one 64 KiB
`receive_data()` call for changes at the Python/Rust boundary; compare two
saved runs with `python -m pyperf compare_to`.

Refresh the results for each release, and include before and after
measurements in a pull request that claims a performance change.

## Releases

h11r publishes final releases as `X.Y.Z`: increment `X` for incompatible
public changes after 1.0, `Y` for backward-compatible functionality (and,
before 1.0, intentional incompatible changes), and `Z` for fixes for bugs,
security issues, installation and packaging failures, or faults in published
artifacts. Documentation, tests, CI, and internal tooling changes do not by
themselves trigger a release.

The Rust crate and the Python package share the version in `Cargo.toml`
under `[workspace.package]`; every release updates it and `Cargo.lock`. Its
CHANGELOG section, dated, opens the GitHub release notes, above the list of
pull requests, so write it for users;
`python3 .github/scripts/release_notes.py X.Y.Z` prints the notes as they
will appear, and the release stops before publishing if the section is
missing. Release pull requests build and test every wheel and the source
distribution without publishing. Tag the merge commit on `main` only after
the required checks have passed and no release-blocking issue is known; the
release stops if the tag is not on `main`:

```console
git tag -a vX.Y.Z -m "vX.Y.Z"
git push origin vX.Y.Z
```

The tag runs `make check`, builds and tests every wheel, then, after approval
of the `release` environment, publishes the wheels and source distribution to
PyPI and the crate to crates.io through Trusted Publishing, and creates the
GitHub release. Afterwards, verify the PyPI files and installation, the crate
on crates.io and docs.rs, the GitHub release, and the `stable` documentation
build on Read the Docs.

Wheels are built for 64-bit CPython on Linux (manylinux and musllinux),
macOS and Windows, each on x86_64 and Arm64: an abi3 wheel for CPython 3.11
and later, a free-threaded 3.14t wheel, and an abi3t wheel for 3.15 and later
on both builds. 32-bit (i686, win32) wheels are not built; no release has
shipped one.

### Recovering a Partial Release

Registry files are immutable. If a release fails after either PyPI or
crates.io accepts the version:

1. Keep the original tag and artifacts. Do not rebuild or replace files under
   the same version.
2. Use **Re-run failed jobs** on the original GitHub Actions run, not **Re-run
   all jobs**, so a successful publish job is not repeated. The CLI equivalent
   is `gh run rerun RUN_ID --failed`.
3. If both registries contain the version but the GitHub release is missing,
   re-run the `github-release` job, which writes its notes from the
   changelog.
4. If a registry contains an incomplete or incorrect release, yank it where
   supported and publish a new version. Never reuse an uploaded filename.

By contributing, you agree that your contribution is licensed under the
project's
[MIT License ↗](https://github.com/cnzakii/h11r/blob/main/LICENSE).
