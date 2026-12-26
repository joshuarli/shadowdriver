.PHONY: setup lint test test-node build install install-deps install-shims ts-browser-build ts-deps grab-deps py-deps \
	browser-generated-check rust-check rust-test release py-test ci ts-check grab-check

.NOTPARALLEL: ci

PNPM ?= pnpm
TARGET ?= $(shell rustc -vV | awk '/^host:/ {print $$2}')
PREFIX ?= $(HOME)/.local
BIN_DIR ?= $(PREFIX)/bin

setup:
	uv run --no-project --managed-python --python 3.15 python tools/setup.py

lint: ts-deps
	CARGO_BUILD_WARNINGS=deny cargo check --all-targets --all-features
	pnpm --dir ts run lint

ts-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ts install --frozen-lockfile

grab-deps:
	cd grab && uv sync --locked

install-deps: py-deps grab-deps ts-deps

install-shims:
	mkdir -p "$(BIN_DIR)"
	printf '%s\n' '#!/bin/sh' 'exec uv run --project "$(CURDIR)/grab" grab "$$@"' > "$(BIN_DIR)/grab"
	chmod +x "$(BIN_DIR)/grab"
	@printf 'Installed grab (Python) in %s\n' "$(BIN_DIR)"

install: install-deps install-shims

ts-browser-build: ts-deps
	$(PNPM) --dir ts run browser:build

browser-generated-check: ts-browser-build
	@if ! git diff --quiet -- ts/browser/generated; then \
		echo 'generated browser programs are stale; run make ts-browser-build and commit the result'; \
		exit 1; \
	fi

rust-check:
	CARGO_BUILD_WARNINGS=deny cargo check --locked --all-targets --all-features

py-deps:
	cd py && uv sync --locked

rust-test: py-deps
	PATH="$(CURDIR)/py/.venv/bin:$$PATH" cargo test --locked --workspace
	cargo run --locked -p shadowdriver-cdp-codegen -- check

py-test: py-deps grab-deps
	cd py && uv run --locked maturin develop && uv run --locked pytest tests
	cd grab && uv run --locked pytest -q

ts-check: ts-deps
	$(PNPM) --dir ts run browser:check

grab-check: grab-deps
	cd grab && uv run --locked ruff check src tests tools
	cd grab && uv run --locked ty check
	cd grab && uv run --locked pytest -q

ci: browser-generated-check rust-check rust-test py-test

# `test` installs dependencies serially, then fans out to
# tools/test-parallel.sh: rust, py, and node lanes run side by side. The node
# lane only checks the browser programs Rust embeds.
test: py-deps ts-deps grab-deps
	sh tools/test-parallel-test.sh
	sh tools/test-parallel.sh

test-node: ts-check

build:
	cargo build

release: py-deps
	PATH="$(CURDIR)/py/.venv/bin:$$PATH" cargo build --locked --workspace --profile dist \
		-Z build-std=std -Z build-std-features= --target "$(TARGET)"

.PHONY: clean
clean:
	@if test -L ./target || { test -e ./target && ! test -d ./target; }; then \
	  printf '%s\n' 'make clean: ./target must be a local build directory' >&2; exit 1; \
	fi
	rm -rf -- ./target
