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
agreed issue may be closed. For a change to protocol behavior, quote the RFC
text and show how the implementations listed under
[Code and tests](#code-and-tests) behave.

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

`make test-python` and `make stubtest` build the extension in release mode
with maturin first. `make check` runs the hooks, both test suites, stubtest
and the strict documentation build. To test free-threaded support, select the interpreter explicitly, and
use `3.15t` the same way:

```console
uv sync --locked --python 3.14t
UV_PYTHON=3.14t make test-python
```

CI adds the tests on every supported Python (CPython 3.11 through 3.15,
free-threaded 3.14t and 3.15t) and on Linux, macOS and Windows, each on x86_64
and Arm64, in Alpine for musllinux, Rust on stable and the minimum supported
version, a fuzzing smoke run (`make fuzz`, see
[fuzz/README.md ↗](https://github.com/cnzakii/h11r/blob/main/fuzz/README.md)),
and a wheel rebuilt from the sdist. A change to the build or the version also
builds and tests every release wheel.

CI also enforces coverage floors: `fail_under` in `pyproject.toml` for Python
and `--fail-under-lines` in the Makefile's `coverage` target for Rust. Each is
the measured total rounded down, minus one point, and never below 90; the pull
request that raises the total raises the floor to match, and a floor is never
lowered. Codecov fails a pull request that lowers the total by more than one
point.

## Code and tests

- Protocol behavior follows RFC 9110 and RFC 9112 with their updates, errata
  and the IANA registries. The default is exactly as strict as the RFCs, never
  stricter; where strictness hurts interoperability, or the RFC leaves a choice
  open, follow what hyper, Go `net/http`, llhttp and actix-http do (h11 is one
  data point), with a documented rule or an option where they disagree. A
  difference caused by httparse is documented as a known deviation, not worked
  around. Cite the RFC section beside the code or test, and name the
  implementations compared in the pull request.
- Protocol state and framing live in the Rust core, which neither depends on
  PyO3 nor performs I/O; the Python layer only converts inputs, outputs and
  errors. Validate once, where data enters, and trust it inside. Offer one way
  to do each thing, and add a dependency only for a current need.
- `LocalProtocolError` means the caller asked for something the state or
  framing forbids, `RemoteProtocolError` that the peer sent invalid input; the
  message names the broken rule, and a rejected call leaves the connection
  unchanged.
- Ruff, ty, rustfmt and Clippy check the code through the pre-commit hooks,
  and mypy's stubtest (`make stubtest`) checks `_core.pyi` against the built
  extension; ty remains the type checker, mypy is installed only for
  stubtest. Docstrings state the contract: what a method returns, raises and owns. Keep
  public exports, type stubs, documentation and native behavior in step.
- A test states one claim about a contract (a docstring, an RFC requirement,
  a lifecycle promise or an actionable error) and fails on a plausible wrong
  implementation. Feed received bytes both whole and one byte at a time when
  framing is involved. Warnings are errors. Never add guards or fallbacks to
  the implementation so that a test can pass an impossible input.
- Before 1.0, a wrong design is replaced, not kept beside its replacement.

## Documentation

The site is built with Zensical from `zensical.toml`. English pages in
`docs/en` are the source; each other language mirrors them page for page under
`docs/<lang>`, as
[docs/translating/README.md ↗](https://github.com/cnzakii/h11r/blob/main/docs/translating/README.md)
describes. The API reference is generated from the type stubs, so the docs
build never compiles Rust. Build every language into `site/` and preview them
at `http://localhost:8000`:

```console
make docs-serve
```

Code on the pages is included from `examples/python` with `--8<--` snippets;
do not keep copies. `crates/h11r-python/tests/test_examples.py` runs each
example and compares its output exactly, so printed output never contains
timing values. The Rust API is documented by rustdoc on docs.rs, with
`crates/h11r/README.md` as its front page and doctest. Read the Docs builds
pull request previews with strict validation, `latest` from `main` and
`stable` from the newest release.

## Benchmarks

CodSpeed measures `crates/h11r-python/benchmarks/test_codspeed.py` on every
pull request against `main`. Run it locally with:

```console
uv run --locked --group benchmark pytest crates/h11r-python/benchmarks/test_codspeed.py --codspeed
```

The Rust core has Criterion benchmarks; run them with `cargo bench -p h11r`.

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
paths.

Refresh the results for each release, and include before and after
measurements in a pull request that claims a performance change.

## Pull requests

A pull request does one thing, fills in the pull request template, and
includes:

- tests for the change;
- updated docstrings, type stubs and documentation, with translations updated
  or marked as lagging as the translation guide asks;
- an entry under `## [Unreleased]` in CHANGELOG.md (add the heading if it is
  missing) for anything a user would notice.

CHANGELOG.md is written for users. An entry is a line or two: what changed
and, for a `**Breaking:**` change, what to do instead. Prefix a change to one
language's API with `Python:` or `Rust:`, list breaking entries first in each
section, and leave the reasoning, comparisons and implementation details to
the pull request. Released sections keep their facts; only their wording may
be tidied.

It is merged once CI passes and a maintainer approves it. By contributing, you
agree that your contribution is licensed under the project's
[MIT License ↗](https://github.com/cnzakii/h11r/blob/main/LICENSE).

## Releases

Maintainers release from `main` as `X.Y.Z`: `X` for incompatible changes
after 1.0, `Y` for new functionality (and, before 1.0, intentional
incompatible changes), `Z` for fixes to bugs, security issues, packaging or
published artifacts. Documentation, tests, CI and tooling changes do not by
themselves trigger a release.

The Rust crate and the Python package share the version in `Cargo.toml` under
`[workspace.package]`. A release pull request does the following, then waits
for the release workflow, which builds and tests every wheel and the sdist
without publishing:

1. Set the version, and update `Cargo.lock` and `fuzz/Cargo.lock` with
   `cargo update -w` and `cargo update -p h11r --manifest-path fuzz/Cargo.toml`.
2. Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`, dated in UTC, and
   check that every entry is user-facing and short.
   `python3 .github/scripts/release_notes.py X.Y.Z` prints the GitHub release
   notes it becomes.
3. Refresh the README benchmark as [Benchmarks](#benchmarks) describes, and
   compare it with the previous release in the pull request.
4. Review the translated pages that changed since the previous release
   against English, as the translation guide asks.

Once the required checks pass and no release-blocking issue is known, tag the
merge commit on `main`:

```console
git tag -a vX.Y.Z -m "vX.Y.Z"
git push origin vX.Y.Z
```

The tag runs `make check`, builds and tests every wheel, then, after approval
of the `release` environment, publishes to PyPI and crates.io through Trusted
Publishing and creates the GitHub release; it stops if the tag is not on
`main` or the CHANGELOG section is missing. Afterwards, verify the PyPI files
and installation, the crate on crates.io and docs.rs, the GitHub release, and
the `stable` documentation on Read the Docs.

Wheels are built for 64-bit CPython on Linux (manylinux and musllinux), macOS
and Windows, each on x86_64 and Arm64: an abi3 wheel for CPython 3.11 and
later, a free-threaded 3.14t wheel, and an abi3t wheel for 3.15 and later.
32-bit wheels are not built.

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
