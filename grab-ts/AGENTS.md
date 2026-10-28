# grab-ts (TypeScript prototype)

> Prototype: the default `grab` command is the Python implementation in `../grab/`.
> This TypeScript package remains for experiments only; do not extend it.

Node.js and TypeScript website mirror CLI; browser capture is provided by the sibling `shadowdriver/ts` SDK.

- Check: `pnpm run typecheck`; `pnpm run build` emits the Node.js CLI.
- Tests: `pnpm run test`; Chromium integration: `pnpm run test:browser`.
- Invariant: strict TypeScript checking stays enabled.
- Invariant: `Effect.acquireUseRelease` owns the shared Chromium pool lifetime; `run` remains Promise based.
- Invariant: crawl keys omit URL fragments, while rewritten resource references retain fragment destinations.
- Invariant: each site's durable queues and capture manifest share `_grab/state.db`.
- Architecture and state: [docs/architecture.md](docs/architecture.md).
- Test commands and coverage: [docs/testing.md](docs/testing.md).
