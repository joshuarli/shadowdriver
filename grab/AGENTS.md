# grab-ts

Deno and TypeScript website mirror CLI; browser capture is provided by the sibling `shadowdriver/ts` SDK.

- Check: `deno check src/main.ts`; full graph: `pnpm run typecheck`; there is no separate build script.
- Tests: `pnpm run test`; Chromium integration: `pnpm run test:browser`.
- Invariant: strict type checking stays enabled for Deno and TypeScript.
- Invariant: `Effect.acquireUseRelease` owns the shared Chromium pool lifetime; `run` remains Promise based.
- Invariant: crawl keys omit URL fragments, while rewritten resource references retain fragment destinations.
- Invariant: each site's durable queues and capture manifest share `_grab/state.db`.
- Architecture and state: [docs/architecture.md](docs/architecture.md).
- Test commands and coverage: [docs/testing.md](docs/testing.md).
