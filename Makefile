.PHONY: lint test test-py build js-format js-check js-build

lint:
	cargo fmt --all
	cargo clippy --fix --allow-dirty --all-targets --all-features -- --deny warnings
	npm --prefix js run format
	uv --directory py run ruff format
	uv --directory py run ruff check --fix
	uv --directory py run ty check --fix

js-format:
	npm --prefix js run format

js-check:
	npm --prefix js run check

js-build:
	npm --prefix js run build

test:
	@cargo test
	@uv --directory py run pytest

test-py:
	@uv --directory py run pytest

build:
	cargo build
