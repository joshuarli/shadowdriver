# grab

grab renders websites through shadowdriver, removes executable scripts, and writes self-contained offline mirrors.

## Build, test, and check

Use the workspace setup in [docs/development.md](docs/development.md). Run `make build`, `make test`, `make check`; `make integration`, `make network`, and `make stress` are opt-in.

## Invariants

- `urlx` owns URL normalization and deterministic local paths; it has no network, filesystem, or clock access.
- URL-key deduplication suppresses duplicate discoveries before scheduling; retries can requeue work.
- One invocation owns one Chromium pool; each website owns separate queues, state, downloader, and output.
- Resume trusts `_grab/state.db`; it does not infer prior crawl state by scanning mirror files.
- Finalization considers manifest-backed referenced assets and publishes replacements before rewriting local references.

## Topic map

- [Architecture, ownership, concurrency, and resume](docs/architecture.md)
- [Asset capture, tracking filters, WebP, and integrity](docs/assets.md)
- [CLI options and user-visible semantics](docs/cli.md)
- [Chromium, CDP, and telemetry](docs/chromium.md)
- [Interactive authentication and verification handoff](docs/interactive-auth.md)
- [Browser-side capture scripts](docs/stealth.md)
- [TLS and direct HTTP fallback](docs/tls.md)
- [Static platform policy](docs/site-policy.md)
- [Capture and replay evidence](docs/evidence.md)
- [Troubleshooting](docs/debugging.md)
- [Workspace setup and test lanes](docs/development.md)

Current investigation: [CloudFront](CLOUDFRONT.md). Historical records: [Helium](HELIUM.md), [long-crawl reliability](LONGCRAWL.md), [CDP stress](stress.md).
