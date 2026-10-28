PYTEST_JOBS ?= 4

.PHONY: test lint check typecheck integration network stress compare parity build clean clean-browser

test:
	uv run pytest -j $(PYTEST_JOBS)

lint:
	uv run ruff check src tests tools

check: lint typecheck test parity

typecheck:
	uv run ty check

# Opt-in browser contracts. These need a real Chromium and are excluded from
# the default selection by the `browser` marker.
integration:
	uv run pytest --serial -m browser -x -q

# Contracts that reach a public website. Separate from `integration` so the
# offline browser contracts can run without network access.
network:
	uv run pytest --serial -m network -x -q

stress:
	uv run pytest --serial -m stress -q

# Runs the whole compatibility profile, including the opt-in lanes.
profile:
	uv run pytest --serial -m "browser or network or stress" -q

# Compares Python crawl cost against the recorded Rust measurements; see
# the measurement that replaces the original one-sample benchmark.
compare:
	uv run python tools/stress_compare.py --fixture tests/fixtures/capture-concurrency

# Verifies every test in the frozen Rust inventory still has a Python
# counterpart. See tools/rust_test_inventory.json.
parity:
	uv run python tools/check_test_parity.py

build:
	uv build

clean: clean-browser
	rm -rf .pytest_cache .ruff_cache dist

# Grab owns the managed Chromium profile under its cache root. The Shadowdriver
# cache is shared with sibling applications and can hold their persistent state.
clean-browser:
	test -n "$(HOME)"
	rm -rf -- "$(HOME)/.cache/grab/profile-chromium"
