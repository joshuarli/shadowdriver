.PHONY: setup lint test test-node build install ts-browser-build ts-deps py-deps \
	browser-generated-check rust-check rust-test release py-test ci ts-check grab-browser-test clean-browser

.NOTPARALLEL: ci

PNPM ?= pnpm
TARGET ?= $(shell rustc -vV | awk '/^host:/ {print $$2}')
PREFIX ?= $(HOME)/.local
BIN_DIR ?= $(PREFIX)/bin

setup:
	sh tools/xsh tools/setup_main.xsh

lint: ts-deps
	CARGO_BUILD_WARNINGS=deny cargo check --all-targets --all-features
	pnpm --dir ts run lint

ts-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ts install --frozen-lockfile

install:
	cargo build --locked --release -p grab --target-dir ./target
	mkdir -p "$(BIN_DIR)"
	rm -f "$(BIN_DIR)/grab"
	cp ./target/release/grab "$(BIN_DIR)/grab"
	@printf 'Installed grab in %s\n' "$(BIN_DIR)"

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

py-test: py-deps
	cd py && uv run --locked maturin develop && uv run --locked pytest tests

ts-check: ts-deps
	$(PNPM) --dir ts run browser:check

grab-browser-test:
	@test -n "$(SHADOWDRIVER_CHROMIUM_BINARY)" || { printf '%s\n' 'set SHADOWDRIVER_CHROMIUM_BINARY to a Chromium executable' >&2; exit 1; }
	@mkdir -p .work/tmp
	@scratch=$$(mktemp -d "$(CURDIR)/.work/tmp/grab-home.XXXXXX") && trap 'rm -rf -- "$$scratch"' EXIT && trap 'exit 130' INT && trap 'exit 143' TERM && \
		CARGO_HOME="$${CARGO_HOME:-$$HOME/.cargo}" RUSTUP_HOME="$${RUSTUP_HOME:-$$HOME/.rustup}" HOME="$$scratch" \
		cargo test --locked -p grab --no-fail-fast -- --ignored --test-threads=1 --skip stress --skip adblock

ci: browser-generated-check rust-check rust-test py-test

# `test` installs dependencies serially, then fans out to
# tools/test-parallel.sh: rust, py, and node lanes run side by side. The node
# lane only checks the browser programs Rust embeds.
test: py-deps ts-deps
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

# Grab owns the managed Chromium profile under its cache root. The Shadowdriver
# cache is shared with sibling applications and can hold their persistent state.
clean-browser:
	test -n "$(HOME)"
	rm -rf -- "$(HOME)/.cache/grab/profile-chromium"
