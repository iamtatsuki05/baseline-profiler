PYTHON ?= python3
RUFF = uvx --from ruff==0.17.8 ruff
DOCS_PYTHON ?= .venv-docs/bin/python

.PHONY: build build-web web-deps docs-install docs docs-serve
.PHONY: check check-web check-rust check-sdk check-python
.PHONY: lint lint-ci lint-web lint-rust lint-sdk lint-python
.PHONY: format format-web format-rust format-python

check: check-web check-rust check-python docs

lint: lint-python lint-web lint-rust

format: format-python format-web format-rust

# Keep the Apple SDK linker ahead of Nix cc, as in serve.sh.
ifeq ($(shell uname -s),Darwin)
BUILD_ENV = PATH="/usr/bin:/bin:$$PATH"
endif

build: build-web
	$(BUILD_ENV) cargo build --release --locked

web-deps:
	cd web && bun install --frozen-lockfile

build-web: web-deps
	cd web && bun run build

lint-ci:
	actionlint
	git ls-files -z '*.sh' | xargs -0 shellcheck

lint-web: web-deps
	cd web && bun run lint
	cd web && bun run typecheck
	cd web && bun run format:check

format-web: web-deps
	cd web && bun run format

check-web: lint-web build-web
	cd web && bun run test
	cd web && bun run offline

SDK_MANIFEST = crates/baseline-profiler/Cargo.toml
MACRO_MANIFEST = crates/baseline-profiler-macros/Cargo.toml
TASKS_MANIFEST = examples/rust-tasks/Cargo.toml

format-rust:
	rustfmt --edition 2024 src/python_trace/lib.rs
	$(BUILD_ENV) cargo fmt --all
	$(BUILD_ENV) cargo fmt --manifest-path $(MACRO_MANIFEST)
	$(BUILD_ENV) cargo fmt --manifest-path $(TASKS_MANIFEST)
	$(BUILD_ENV) cargo fmt --manifest-path $(SDK_MANIFEST)
	find research -name target -prune -o -name '*.rs' -exec rustfmt --edition 2024 {} +

lint-sdk:
	$(BUILD_ENV) cargo fmt --manifest-path $(MACRO_MANIFEST) --check
	$(BUILD_ENV) cargo fmt --manifest-path $(TASKS_MANIFEST) --check
	$(BUILD_ENV) cargo fmt --manifest-path $(SDK_MANIFEST) --check
	$(BUILD_ENV) cargo clippy --locked --manifest-path $(MACRO_MANIFEST) --all-targets -- -D warnings
	$(BUILD_ENV) cargo clippy --locked --manifest-path $(TASKS_MANIFEST) --all-targets -- -D warnings
	$(BUILD_ENV) cargo clippy --locked --manifest-path $(SDK_MANIFEST) --all-targets -- -D warnings
	$(BUILD_ENV) cargo clippy --locked --manifest-path $(SDK_MANIFEST) --all-features --all-targets -- -D warnings

check-sdk: lint-sdk
	$(BUILD_ENV) cargo test --locked --manifest-path $(MACRO_MANIFEST)
	$(BUILD_ENV) cargo test --locked --manifest-path $(TASKS_MANIFEST)
	$(BUILD_ENV) cargo test --locked --manifest-path $(SDK_MANIFEST)
	$(BUILD_ENV) cargo test --locked --manifest-path $(SDK_MANIFEST) --all-features

lint-rust: build-web lint-sdk
	rustfmt --edition 2024 --check src/python_trace/lib.rs
	clippy-driver --edition=2024 --crate-type=cdylib --emit=metadata -o - -Dwarnings src/python_trace/lib.rs > /dev/null
	$(BUILD_ENV) cargo fmt --all --check
	find research -name target -prune -o -name '*.rs' -exec rustfmt --edition 2024 --check {} +
	$(BUILD_ENV) cargo clippy --locked --all-targets -- -D warnings

check-rust: lint-rust check-sdk
	$(BUILD_ENV) cargo test --locked

lint-python:
	$(RUFF) check
	$(RUFF) format --check

format-python:
	$(RUFF) check --select I --fix
	$(RUFF) format

check-python: lint-python
	PYTHONPATH=python $(PYTHON) -m unittest discover -s python/tests -v
	$(PYTHON) -m unittest discover -s integrations -v

# Installs only into the repository-local virtual environment.
docs-install:
	$(PYTHON) -m venv .venv-docs
	$(DOCS_PYTHON) -m pip install --require-hashes -r docs/requirements.txt

docs:
	$(DOCS_PYTHON) -m mkdocs build --strict
	$(DOCS_PYTHON) scripts/check-docs.py site --source-root .
	$(DOCS_PYTHON) scripts/check-docs-test.py

docs-serve:
	$(DOCS_PYTHON) -m mkdocs serve --dev-addr 127.0.0.1:8000

.PHONY: pages dist

pages: docs web-deps
	cd web && bun run offline && bun run pages
	$(PYTHON) scripts/check-docs.py pages --base-path /baseline-profiler/

dist: build-web
	RUSTFLAGS="--remap-path-prefix=$$HOME=/build/home --remap-path-prefix=$$PWD=/build/source" uv build --no-sources --python 3.13
	uvx --from twine==6.2.0 twine check --strict dist/*
	uv run --no-project --python 3.13 scripts/check-package.py --dist dist --python 3.13
	uv run --no-project --python 3.13 scripts/check-package.py --dist dist --python 3.9
