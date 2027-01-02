.PHONY: setup lint test build install ts-browser-build \
	browser-generated-check cdp-generated-check cdp-xsh-check rust-check rust-test release ci ts-check grab-browser-test clean-browser

.NOTPARALLEL: ci

TARGET ?= $(shell rustc -vV | awk '/^host:/ {print $$2}')
PREFIX ?= $(HOME)/.local
BIN_DIR ?= $(PREFIX)/bin

setup:
	sh tools/xsh tools/setup_main.xsh

lint: rust-check ts-check

install:
	cargo build --locked --release -p grab --target-dir ./target
	mkdir -p "$(BIN_DIR)"
	rm -f "$(BIN_DIR)/grab"
	cp ./target/release/grab "$(BIN_DIR)/grab"
	@printf 'Installed grab in %s\n' "$(BIN_DIR)"

ts-browser-build:
	sh tools/xsh tools/tsc.xsh -- build

browser-generated-check: ts-browser-build
	git diff --exit-code -- ts/browser/generated

rust-check:
	CARGO_BUILD_WARNINGS=deny cargo check --locked --all-targets --all-features

cdp-xsh-check:
	sh tools/xsh tools/cdp.xsh -- check
	sh tools/xsht test

cdp-generated-check: cdp-xsh-check
	cargo run --locked -p shadowdriver-cdp-codegen -- check

rust-test: cdp-generated-check
	cargo test --locked --workspace

ts-check:
	sh tools/xsh tools/tsc.xsh -- check

grab-browser-test:
	@test -n "$(SHADOWDRIVER_CHROMIUM_BINARY)" || { printf '%s\n' 'set SHADOWDRIVER_CHROMIUM_BINARY to a Chromium executable' >&2; exit 1; }
	@mkdir -p .work/tmp
	@scratch=$$(mktemp -d "$(CURDIR)/.work/tmp/grab-home.XXXXXX") && trap 'rm -rf -- "$$scratch"' EXIT && trap 'exit 130' INT && trap 'exit 143' TERM && \
		CARGO_HOME="$${CARGO_HOME:-$$HOME/.cargo}" RUSTUP_HOME="$${RUSTUP_HOME:-$$HOME/.rustup}" HOME="$$scratch" \
		cargo test --locked -p grab --no-fail-fast -- --ignored --test-threads=1 --skip stress --skip adblock

ci: browser-generated-check rust-check rust-test

# tools/test-parallel.sh runs the rust lane beside the types lane, which checks
# the browser programs Rust embeds.
test:
	sh tools/test-parallel-test.sh
	sh tools/test-parallel.sh

build:
	cargo build

release:
	cargo build --locked --workspace --profile dist \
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
