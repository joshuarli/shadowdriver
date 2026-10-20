.PHONY: lint test build install install-deps install-shims pnpm-bootstrap js-check js-build js-deps ts-deps grab-deps ig-deps \
	js-generated-check rust-check rust-test ci ts-check grab-check ig-check ig-site

.NOTPARALLEL: ci test

PNPM := .work/pnpm/bin/pnpm
PREFIX ?= $(HOME)/.local
BIN_DIR ?= $(PREFIX)/bin

pnpm-bootstrap:
	mkdir -p .work/tmp
	TMPDIR="$(CURDIR)/.work/tmp" deno install --global --root "$(CURDIR)/.work/pnpm" --force --allow-all --unsafe-proto --name pnpm npm:pnpm@11.0.2

lint: js-deps
	cargo clippy --all-targets --all-features -- --deny warnings
	$(PNPM) --dir js run lint

js-deps: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir js install --frozen-lockfile

ts-deps: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ts install --frozen-lockfile

grab-deps: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir grab install --frozen-lockfile

ig-deps: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ig install --frozen-lockfile

install-deps: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir js install --frozen-lockfile
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ts install --frozen-lockfile
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir grab install --frozen-lockfile
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ig install --frozen-lockfile

install-shims:
	mkdir -p "$(BIN_DIR)"
	printf '%s\n' '#!/bin/sh' 'case "$$1" in' '  serve) shift; exec "$(CURDIR)/.work/pnpm/bin/pnpm" --dir "$(CURDIR)/ig" run serve "$$@" ;;' '  *) exec "$(CURDIR)/.work/pnpm/bin/pnpm" --dir "$(CURDIR)/ig" run start "$$@" ;;' 'esac' > "$(BIN_DIR)/ig"
	chmod +x "$(BIN_DIR)/ig"
	printf '%s\n' '#!/bin/sh' 'exec "$(CURDIR)/.work/pnpm/bin/pnpm" --dir "$(CURDIR)/grab" run start "$$@"' > "$(BIN_DIR)/grab"
	chmod +x "$(BIN_DIR)/grab"
	@printf 'Installed ig and grab in %s\n' "$(BIN_DIR)"

install: install-deps install-shims

js-check: js-deps
	$(PNPM) --dir js run check

js-build: js-deps
	$(PNPM) --dir js run build

js-generated-check: js-check
	$(PNPM) --dir js run build
	@if ! git diff --quiet -- js/generated; then \
		echo 'generated browser JavaScript is stale; run make js-build and commit js/generated'; \
		exit 1; \
	fi

rust-check:
	cargo fmt --all --check
	cargo clippy --locked --all-targets --all-features -- --deny warnings

rust-test:
	cargo test --locked --workspace
	cargo run --locked -p shadowdriver-cdp-codegen -- check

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

ci: js-generated-check rust-check rust-test

test: rust-test ts-check grab-check ig-check

build:
	cargo build
