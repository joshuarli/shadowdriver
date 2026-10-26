.PHONY: lint test test-node build install install-deps install-shims ts-browser-build ts-deps grab-deps ig-deps py-deps \
	browser-generated-check rust-check rust-test py-test ci ts-check grab-check ig-check ig-site

.NOTPARALLEL: ci

PNPM ?= pnpm
PREFIX ?= $(HOME)/.local
BIN_DIR ?= $(PREFIX)/bin

lint: ts-deps grab-deps ig-deps
	cargo clippy --fix --allow-dirty --allow-staged --all-targets --all-features
	cargo clippy --all-targets --all-features -- --deny warnings
	$(PNPM) --dir ts run lint
	$(PNPM) --dir grab run lint
	$(PNPM) --dir ig run lint

ts-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ts install --frozen-lockfile

grab-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir grab install --frozen-lockfile

ig-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ig install --frozen-lockfile

install-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ts install --frozen-lockfile
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir grab install --frozen-lockfile
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ig install --frozen-lockfile

install-shims:
	mkdir -p "$(BIN_DIR)"
	printf '%s\n' '#!/bin/sh' 'case "$$1" in' '  serve) shift; exec $(PNPM) --dir "$(CURDIR)/ig" run serve "$$@" ;;' '  *) exec $(PNPM) --dir "$(CURDIR)/ig" run start "$$@" ;;' 'esac' > "$(BIN_DIR)/ig"
	chmod +x "$(BIN_DIR)/ig"
	printf '%s\n' '#!/bin/sh' 'exec $(PNPM) --dir "$(CURDIR)/grab" run start "$$@"' > "$(BIN_DIR)/grab"
	chmod +x "$(BIN_DIR)/grab"
	@printf 'Installed ig and grab in %s\n' "$(BIN_DIR)"

install: install-deps install-shims

ts-browser-build: ts-deps
	$(PNPM) --dir ts run browser:build

browser-generated-check: ts-browser-build
	$(PNPM) --dir ts run scripts:generate
	@if ! git diff --quiet -- ts/browser/generated ts/src/browser_scripts.generated.ts; then \
		echo 'generated browser programs are stale; run make ts-browser-build, pnpm --dir ts run scripts:generate, and commit the result'; \
		exit 1; \
	fi

rust-check:
	cargo clippy --locked --all-targets --all-features -- --deny warnings

py-deps:
	cd py && uv sync --locked

rust-test: py-deps
	PATH="$(CURDIR)/py/.venv/bin:$$PATH" cargo test --locked --workspace
	cargo run --locked -p shadowdriver-cdp-codegen -- check

py-test: py-deps
	cd py && uv run --locked maturin develop && uv run --locked pytest tests

ts-check: ts-deps
	$(PNPM) --dir ts run typecheck
	$(PNPM) --dir ts run test

grab-check: grab-deps
	$(PNPM) --dir grab run typecheck
	$(PNPM) --dir grab run test

ig-check: ig-deps
	$(PNPM) --dir ig run typecheck
	$(PNPM) --dir ig run test

ig-site:
	$(MAKE) -C ig build-site

ci: browser-generated-check rust-check rust-test

# `test` installs dependencies serially, then fans out to
# tools/test-parallel.sh: rust, py, and node lanes run side by side with
# per-lane logs. The node lane stays sequential because grab and ig rebuild
# the shared ts/dist.
test: py-deps ts-deps grab-deps ig-deps
	sh tools/test-parallel.sh

test-node: ts-check grab-check ig-check

build:
	cargo build
