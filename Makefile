.PHONY: lint test build

lint:
	cargo fmt --all
	cargo clippy --fix --allow-dirty --all-targets --all-features -- --deny warnings

test:
	cargo test

build:
	cargo build
