.PHONY: lint test build pnpm-bootstrap js-check js-build js-deps \
	js-generated-check rust-check rust-test ci ts-check grab-check ig-check

.NOTPARALLEL: ci test

PNPM := .work/pnpm/bin/pnpm

pnpm-bootstrap:
	mkdir -p .work/tmp
	TMPDIR="$(CURDIR)/.work/tmp" deno install --global --root "$(CURDIR)/.work/pnpm" --force --allow-all --unsafe-proto --name pnpm npm:pnpm@11.0.2

lint: js-deps
	cargo clippy --all-targets --all-features -- --deny warnings
	$(PNPM) --dir js run lint

js-deps: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir js install --frozen-lockfile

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

ts-check: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ts install --frozen-lockfile
	$(PNPM) --dir ts run typecheck
	$(PNPM) --dir ts run test

grab-check: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir grab install --frozen-lockfile
	$(PNPM) --dir grab run typecheck
	$(PNPM) --dir grab run test

ig-check: pnpm-bootstrap
	TMPDIR="$(CURDIR)/.work/tmp" $(PNPM) --dir ig install --frozen-lockfile
	$(PNPM) --dir ig run typecheck
	$(PNPM) --dir ig run test

ci: js-generated-check rust-check rust-test

test: rust-test ts-check grab-check ig-check

build:
	cargo build
