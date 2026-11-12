# Architecture

`src/main.ts` dispatches the CLI commands. `src/cli.ts` parses arguments and
`src/config.ts` holds crawl defaults. `src/coordinator.ts` creates one shared
Chromium pool for the invocation, runs a `Cloner` for each seed, and closes
the pool through Effect's acquire/use/release scope. The coordinator exposes a
Promise API; `src/effect.ts` adapts fallible Promise operations to Effect.

`Cloner` schedules page and asset work. `Downloader` reuses browser-captured
response bodies when available and falls back to HTTP. The HTML and CSS
rewriters in `src/asset/` map resource references into the mirror. Crawl keys
omit URL fragments; rewritten references retain them so in-page destinations
continue to work.

Each site uses `_grab/state.db` for its queues and capture manifest. Opening
state currently reads pending rows into memory and deletes their durable rows
before the Cloner requeues them. An interruption in that interval loses pending
work (SHD-19 in [TODO.md](../../TODO.md); see the proposed
[resume contract](../../docs/rfc/SHD-19-durable-resume.md)). Completion and
manifest publication share a transaction, and opening older state repairs
missing manifest rows for completed resources. Narrow update rejections retain
the prior completed page state so a later wider update can admit it. A
version 1 database upgrades to version 2 in one transaction. Existing browser
sessions receive `identity_mode = 'emulated'`, and all crawl and audit rows are
preserved. A crawl removes and recreates other unsupported versions. The
finalization pass rewrites known references and writes
`_grab/diagnostics/integrity.json`. `status`, `explain`, and `diff` read the
persistent capture state.

`verify` upgrades version 1 state and rejects other unsupported versions
without resetting them. It appends verification runs and page diagnostics
while leaving capture rows intact, links the replay browser generation as
evidence, and serves the mirror on loopback under an egress policy that blocks
requests outside it.

The `shadowdriver` SDK lives in the repository-root `ts/` directory.
`src/mirror_policy.ts` exposes `offline_reveal_source()` and adds that source as
a hook before capture. Robots rules filter pages and direct asset scheduling;
page scripts and browser preloads can still request disallowed URLs. Robots
and sitemap bodies are bounded before parsing. Pages, assets, and reports use
root-confined staged publication.
Rendered HTML is classified before publication: throttles and retryable
challenges enter retry handling, while blocked and not-found pages are recorded
with their corresponding outcome.

Asset size checks apply to browser-cached and direct bodies. Minimum-size
policy rejections are non-retryable, and worker counts must be positive safe
integers before state or queues are opened.

The shared coordinator waits for every site worker to stop before closing its
state or releasing the shared pool, even after one worker fails. Failed-asset
retry admission respects the attempt limit unless `retry_failed` explicitly
requests exhausted failures; prior failure records remain available for
inspection.
