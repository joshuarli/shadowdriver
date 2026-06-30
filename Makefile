.PHONY: lint test build

SHADOWDRIVER_CACHE_DIR ?= $(shell mktemp -d /tmp/shadowdriver-test-XXXXXX)

lint:
	cargo fmt --all
	cargo clippy --fix --allow-dirty --all-targets --all-features -- --deny warnings
	uv --directory py run ruff format
	uv --directory py run ruff check --fix
	uv --directory py run ty check --fix

test:
	@mkdir -p $(SHADOWDRIVER_CACHE_DIR)
	@SHADOWDRIVER_CACHE_DIR=$(SHADOWDRIVER_CACHE_DIR) cargo test
	@SHADOWDRIVER_CACHE_DIR=$(SHADOWDRIVER_CACHE_DIR) uv --directory py run pytest
	@rm -rf $(SHADOWDRIVER_CACHE_DIR)
	@echo "  cleanup: removed $(SHADOWDRIVER_CACHE_DIR)"

build:
	cargo build
