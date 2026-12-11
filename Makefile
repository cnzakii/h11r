.DEFAULT_GOAL := check

# shortcut: rustc's bundled llvm-strip leaves __LINKEDIT misaligned, and macOS 27
# dyld refuses to load such a library built with the macOS 27 SDK; local builds
# skip stripping. Remove once stable Rust ships LLVM commit 18c1cbce.
export CARGO_PROFILE_RELEASE_STRIP := false

.PHONY: check lint test-rust develop test-python stubtest fuzz docs docs-serve coverage

check: lint test-rust test-python stubtest docs

# The hooks in .pre-commit-config.yaml are the one definition of lint.
lint:
	uv run --locked pre-commit run --all-files

test-rust:
	cargo test --workspace --all-features --locked

# Both targets below import the extension, so they build it first rather than
# trust whatever build is installed; make runs this once per invocation.
develop:
	uv --directory crates/h11r-python run --locked maturin develop --release

test-python: develop
	uv run --locked pytest

# stubtest checks _core.pyi against the extension's runtime signatures.
stubtest: develop
	uv run --locked python -m mypy.stubtest h11r

# A deterministic pull-request-sized budget; see fuzz/README.md. The explicit
# target stops a prebuilt musl cargo-fuzz from defaulting to its own triple,
# which the address sanitizer cannot build. The fixed seed, the checked-in
# seeds and the dictionary make a failure reproducible; the first corpus
# directory is the untracked one that receives new inputs.
fuzz:
	host="$$(rustc +nightly -vV | sed -n 's/^host: //p')"; \
	for target in h11r_receive h11r_fragmentation h11r_send h11r_exchange; do \
		mkdir -p "fuzz/corpus/$$target"; \
		cargo +nightly fuzz run --target "$$host" "$$target" "fuzz/corpus/$$target" "fuzz/seeds/$$target" -- -seed=1 -runs=100000 -max_len=4096 -dict=fuzz/h11r.dict || exit 1; \
	done

# Builds English into site/ and each translation into site/<lang>/. The API
# reference reads the .pyi stubs, so nothing is compiled.
docs:
	uv run --group docs --locked python docs/griffe_private_aliases.py
	uv run --group docs --locked python docs/build.py --strict

docs-serve: docs
	uv run --group docs --locked python -m http.server --directory site 8000

# Use one LLVM environment for Cargo tests and the PyO3 extension build so the
# Rust report includes both execution paths. The Rust floor is one point below
# the measured line total, rounded down, as CONTRIBUTING.md says: main measured
# 99.03%. Python's floor is fail_under in pyproject.toml.
coverage:
	set -e; \
	eval "$$(cargo llvm-cov show-env --sh)"; \
	cargo llvm-cov clean --workspace; \
	cargo test --workspace --all-features --locked; \
	uv --directory crates/h11r-python run --locked maturin develop; \
	uv run --locked coverage run -m pytest; \
	uv run --locked coverage xml; \
	uv run --locked coverage report; \
	cargo llvm-cov report --fail-under-lines 98; \
	cargo llvm-cov report --lcov --output-path rust.lcov; \
	awk -F'[:,]' -f .github/scripts/drop-pymethods-lines.awk rust.lcov > rust.lcov.tmp; \
	mv rust.lcov.tmp rust.lcov
