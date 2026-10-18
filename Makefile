.PHONY: lint test build js-format js-check js-build js-deps \
	js-generated-check rust-check rust-test ci ts-check grab-check ig-check

.NOTPARALLEL: ci test

lint:
	cargo fmt --all
	cargo clippy --fix --allow-dirty --all-targets --all-features -- --deny warnings
	npm --prefix js run format

js-format:
	npm --prefix js run format

js-deps:
	npm --prefix js ci

js-check: js-deps
	npm --prefix js run check

js-build:
	npm --prefix js run build

js-generated-check: js-check
	npm --prefix js run build
	@if ! git diff --quiet -- js/generated; then \
		echo 'generated browser JavaScript is stale; run npm --prefix js run build and commit js/generated'; \
		exit 1; \
	fi

rust-check:
	cargo fmt --all --check
	cargo clippy --locked --all-targets --all-features -- --deny warnings

rust-test:
	cargo test --locked --workspace
	cargo run --locked -p shadowdriver-cdp-codegen -- check

ts-check:
	pnpm --dir ts install --frozen-lockfile
	pnpm --dir ts run typecheck
	pnpm --dir ts run test

grab-check:
	pnpm --dir grab install --frozen-lockfile
	pnpm --dir grab run typecheck
	pnpm --dir grab run test

ig-check:
	pnpm --dir ig install --frozen-lockfile
	pnpm --dir ig run typecheck
	pnpm --dir ig run test

ci: js-generated-check rust-check rust-test

test: rust-test ts-check grab-check ig-check

build:
	cargo build
