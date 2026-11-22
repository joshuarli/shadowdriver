.PHONY: setup lint test test-node build install install-deps install-shims install-prototypes install-prototype-shims ts-browser-build ts-deps grab-deps ig-deps grab-ts-deps ig-ts-deps py-deps \
	browser-generated-check rust-check rust-test release py-test ci ts-check grab-check ig-check grab-ts-check ig-ts-check ig-site ig-ts-site

.NOTPARALLEL: ci

PNPM ?= pnpm
TARGET ?= $(shell rustc -vV | awk '/^host:/ {print $$2}')
PREFIX ?= $(HOME)/.local
BIN_DIR ?= $(PREFIX)/bin

setup:
	uv run --no-project --managed-python --python 3.15 python tools/setup.py

lint: ts-deps grab-ts-deps ig-ts-deps
	cargo clippy --all-targets --all-features -- --deny warnings
	pnpm --dir ts run lint
	pnpm --dir grab-ts run lint
	pnpm --dir ig-ts run lint

ts-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ts install --frozen-lockfile

grab-ts-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir grab-ts install --frozen-lockfile

ig-ts-deps:
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ig-ts install --frozen-lockfile

grab-deps:
	cd grab && uv sync --locked

ig-deps:
	cd ig && uv sync --locked

install-deps: py-deps grab-deps ig-deps ts-deps

install-shims:
	mkdir -p "$(BIN_DIR)"
	printf '%s\n' '#!/bin/sh' 'exec uv run --project "$(CURDIR)/ig" ig "$$@"' > "$(BIN_DIR)/ig"
	chmod +x "$(BIN_DIR)/ig"
	printf '%s\n' '#!/bin/sh' 'exec uv run --project "$(CURDIR)/grab" grab "$$@"' > "$(BIN_DIR)/grab"
	chmod +x "$(BIN_DIR)/grab"
	@printf 'Installed ig and grab (Python) in %s\n' "$(BIN_DIR)"

install-prototype-shims:
	mkdir -p "$(BIN_DIR)"
	printf '%s\n' '#!/bin/sh' 'case "$$1" in' '  serve) shift; exec $(PNPM) --dir "$(CURDIR)/ig-ts" run serve "$$@" ;;' '  *) exec $(PNPM) --dir "$(CURDIR)/ig-ts" run start "$$@" ;;' 'esac' > "$(BIN_DIR)/ig-ts"
	chmod +x "$(BIN_DIR)/ig-ts"
	printf '%s\n' '#!/bin/sh' 'exec $(PNPM) --dir "$(CURDIR)/grab-ts" run start "$$@"' > "$(BIN_DIR)/grab-ts"
	chmod +x "$(BIN_DIR)/grab-ts"
	@printf 'Installed ig-ts and grab-ts (TypeScript prototypes) in %s\n' "$(BIN_DIR)"

install: install-deps install-shims

install-prototypes: ts-deps grab-ts-deps ig-ts-deps install-prototype-shims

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

py-test: py-deps grab-deps ig-deps
	cd py && uv run --locked maturin develop && uv run --locked pytest tests
	cd grab && uv run --locked pytest -q
	cd ig && uv run --locked pytest -q

ts-check: ts-deps
	$(PNPM) --dir ts run typecheck
	$(PNPM) --dir ts run test

grab-ts-check: grab-ts-deps
	$(PNPM) --dir grab-ts run typecheck
	$(PNPM) --dir grab-ts run test

ig-ts-check: ig-ts-deps
	$(PNPM) --dir ig-ts run typecheck
	$(PNPM) --dir ig-ts run test

grab-check: grab-deps
	cd grab && uv run --locked ruff check src tests tools
	cd grab && uv run --locked ty check
	cd grab && uv run --locked pytest -q

ig-check: ig-deps
	cd ig && uv run --locked ruff check src tests
	cd ig && uv run --locked ty check
	cd ig && uv run --locked pytest -q

ig-site:
	$(MAKE) -C ig build-site

ig-ts-site:
	$(MAKE) -C ig-ts build-site

ci: browser-generated-check rust-check rust-test py-test

# `test` installs dependencies serially, then fans out to
# tools/test-parallel.sh: rust, py, and node lanes run side by side with
# per-lane logs. The node lane stays sequential because grab-ts and ig-ts rebuild
# the shared ts/dist. The py lane runs the Python SDK plus the Python grab and
# ig suites.
test: py-deps ts-deps grab-deps ig-deps grab-ts-deps ig-ts-deps
	sh tools/test-parallel-test.sh
	sh tools/test-parallel.sh

test-node: ts-check grab-ts-check ig-ts-check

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
