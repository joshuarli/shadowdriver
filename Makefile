.PHONY: lint test test-py build

lint:
	cargo fmt --all
	cargo clippy --fix --allow-dirty --all-targets --all-features -- --deny warnings
	uv --directory py run ruff format
	uv --directory py run ruff check --fix
	uv --directory py run ty check --fix

test:
	@cargo test
	@uv --directory py run pytest

test-py:
	@uv --directory py run pytest

build:
	cargo build
