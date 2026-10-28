# Development setup

The application requires Python 3.15 or newer and uses uv. This workspace resolves runtime shadowdriver from `../py`; development dependencies, including `joshuarli-pytest-parallel`, come from the package index. shadowdriver uses a PyO3 extension, so building the local package requires its Rust toolchain. Chromium is required for browser-marked contracts and real crawls.

## Setup and build

    uv sync
    make build

`make clean` also runs `clean-browser`, which removes grab's managed browser profile. It leaves Shadowdriver's shared cache, profile, and extension data intact.

## Test and check commands

- `make test`: default offline tests; excludes browser, network, and stress markers.
- `make integration`: browser contracts using local fixtures and a real Chromium.
- `make network`: tests that contact public websites.
- `make stress`: long-running operational tests.
- `make profile`: the opt-in browser, network, and stress lanes.
- `make lint`: Ruff checks.
- `make typecheck`: ty checks.
- `make parity`: compares test names with the frozen Rust inventory.
- `make check`: lint, typecheck, default tests, and parity.
- `make compare`: compares crawl-cost measurements with the recorded Rust baseline.

The default test run uses local HTTP fixtures and does not require Chromium or public network access. Browser, network, and stress lanes are separate because they have different prerequisites and run times.
