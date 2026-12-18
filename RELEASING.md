# Releasing

This applies only to maintainers preparing and publishing a release.

## Versions

Releases are `X.Y.Z`: `X` for incompatible changes after 1.0, `Y` for new
functionality (and, before 1.0, intentional incompatible changes), `Z` for
fixes to bugs, security issues, packaging or published artifacts.
Documentation, tests, CI and tooling changes do not by themselves trigger a
release.

The Rust crate and the Python package share the version in `Cargo.toml` under
`[workspace.package]`. The minimum Rust version is `rust-version` there; the
`rust` job in `.github/workflows/ci.yml` tests it and CONTRIBUTING.md names
it, so change all three together.

## Prepare

Release from `main`. A release pull request does the following, then waits
for the **Release** workflow, which builds and tests every wheel and the sdist
without publishing:

1. Set the version, and update `Cargo.lock` and `fuzz/Cargo.lock` with
   `cargo update -w` and `cargo update -p h11r --manifest-path fuzz/Cargo.toml`.
2. Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`, dated in UTC, and
   check that every entry is user-facing and short.
   `python3 .github/scripts/release_notes.py X.Y.Z` prints the GitHub release
   notes it becomes.
3. Refresh the README benchmark as
   [CONTRIBUTING.md](CONTRIBUTING.md#benchmarks) describes, and compare it
   with the previous release in the pull request.
4. Review the translated pages that changed since the previous release
   against English, as the translation guide asks.

## Publish

Once the required checks pass and no release-blocking issue is known, tag the
merge commit on `main`:

```console
git tag -a vX.Y.Z -m "vX.Y.Z"
git push origin vX.Y.Z
```

The tag run of `.github/workflows/release.yml` stops unless the tag matches
the version, is on `main` and has a CHANGELOG section. It runs `make check`,
builds and tests every wheel, then, after approval of the `release`
environment, publishes to PyPI and crates.io through Trusted Publishing and
creates the GitHub release. Afterwards, verify the PyPI files and
installation, the crate on crates.io and docs.rs, the GitHub release, and the
`stable` documentation on Read the Docs.

Wheels are built for 64-bit CPython on Linux (manylinux and musllinux), macOS
and Windows, each on x86_64 and Arm64: an abi3 wheel for CPython 3.11 and
later, a free-threaded 3.14t wheel, and an abi3t wheel for 3.15 and later.
32-bit wheels are not built.

## Recovering a partial release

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
