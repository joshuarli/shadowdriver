.PHONY: lint test test-py build js-format js-check js-build js-deps \
	js-generated-check rust-check rust-test py-sync py-check py-test ci \
	clean-py-release build-py verify-py smoke-py native-check release-py

.NOTPARALLEL: ci release-py build-py verify-py smoke-py native-check

PYTHON ?= python3

lint:
	cargo fmt --all
	cargo clippy --fix --allow-dirty --all-targets --all-features -- --deny warnings
	npm --prefix js run format
	uv --directory py run ruff format
	uv --directory py run ruff check --fix
	uv --directory py run ty check --fix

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

py-sync:
	uv --directory py sync --locked

py-check: py-sync
	uv --directory py run --locked ruff format --check .
	uv --directory py run --locked ruff check .
	uv --directory py run --locked ty check

py-test: py-sync
	uv --directory py run --locked pytest

ci: js-generated-check rust-check rust-test py-check py-test

clean-py-release:
	rm -rf dist py/dist
	find py/python/shadowdriver -maxdepth 1 -type f \( \
		-name '_native*.so' -o -name '_native*.dylib' -o -name '_native*.pyd' \
	\) -delete

build-py: clean-py-release
	uv --directory py sync --locked --reinstall-package shadowdriver
	# The wheel is built from the generated sdist, not this checkout. Maturin
	# trims the sdist's workspace to `py`'s actual path-dependency closure
	# (dropping the maintainer-only shadowdriver-cdp-codegen member, which the
	# runtime crate does not depend on), but ships this checkout's untrimmed
	# Cargo.lock alongside it. `--locked` demands the lock file exactly match
	# a fresh resolve of the *trimmed* manifest, which it structurally cannot
	# once codegen's own dependencies (fs2, tempfile, ...) drop out — so this
	# step uses `--offline` instead: no network access, but cargo may repin
	# the lock file to match the trimmed member set using the local registry
	# cache already populated by `cargo build`/`cargo test` in this checkout.
	uv --directory py run --locked maturin build \
		--profile dist --offline --compatibility pypi --out ../dist --sdist

verify-py: build-py
	@set -eu; \
	version=$$(awk '/^\[workspace\.package\]/{seen=1; next} seen && /^version = /{gsub(/[" ]/, "", $$3); print $$3; exit}' Cargo.toml); \
	root=$$(pwd); \
	uv --directory py run --locked python tools/verify_wheel.py \
		--expected-version "$$version" "$$root"/dist/*.whl; \
	set -- dist/*.tar.gz; test "$$#" -eq 1; \
	tar -tzf "$$1" | grep -q 'js/generated/'; \
	tar -tzf "$$1" | grep -q 'Cargo.lock'; \
	tar -tzf "$$1" | grep -q '/LICENSE$$'

smoke-py: verify-py
	@set -eu; \
	set -- dist/*.whl; test "$$#" -eq 1; wheel=$$1; \
	tmp=$$(mktemp -d "$${TMPDIR:-/tmp}/shadowdriver-wheel-smoke.XXXXXX"); \
	trap 'rm -rf "$$tmp"' EXIT INT TERM; \
	$(PYTHON) -m venv "$$tmp/venv"; \
	"$$tmp/venv/bin/python" -m pip install --no-index --no-deps "$$wheel"; \
	cp py/tools/smoke_installed.py "$$tmp/smoke_installed.py"; \
	(cd "$$tmp" && env -u PYTHONPATH "$$tmp/venv/bin/python" -I \
		"$$tmp/smoke_installed.py" --repo-root "$(CURDIR)")

native-check: verify-py
	@set -eu; \
	set -- dist/*.whl; test "$$#" -eq 1; wheel=$$1; \
	tmp=$$(mktemp -d "$${TMPDIR:-/tmp}/shadowdriver-native-check.XXXXXX"); \
	trap 'rm -rf "$$tmp"' EXIT INT TERM; \
	python3 -c 'from pathlib import Path; from zipfile import ZipFile; import sys; w=Path(sys.argv[1]); d=Path(sys.argv[2]); ZipFile(w).extractall(d)' "$$wheel" "$$tmp/unpacked"; \
	ext=$$(find "$$tmp/unpacked/shadowdriver" -maxdepth 1 -type f \( -name '_native*.so' -o -name '_native*.dylib' -o -name '_native*.pyd' \)); \
	test -n "$$ext"; \
	case "$$(uname -s)" in \
		Darwin) otool -L "$$ext"; if otool -L "$$ext" | grep -E '/(opt/homebrew|usr/local|opt/local)/|libpython|/target/|py/\.venv/'; then echo 'unwanted local native dependency'; exit 1; fi ;; \
		Linux) ldd "$$ext"; if ldd "$$ext" | grep -E 'not found|libpython|/target/|py/\.venv/'; then echo 'unwanted native dependency'; exit 1; fi ;; \
		*) echo "native dependency inspection skipped on $$(uname -s)" ;; \
	esac

release-py: ci smoke-py native-check
	@echo "release artifacts are in dist/"

test:
	@cargo test
	@uv --directory py run pytest

test-py:
	@uv --directory py run pytest

build:
	cargo build
