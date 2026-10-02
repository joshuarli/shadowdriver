# Development documentation

Use this directory for durable project knowledge. Keep `AGENTS.md` as a short
router for coding agents rather than a second architecture or operations
manual.

## Guides

- `architecture.md` — system boundaries, lifecycle, runtime, CDP transport,
  provenance, extensions, and the current source map.
- `development.md` — build/package commands, dependency constraints, and code
  conventions.
- `testing.md` — test layout, commands, browser prerequisites, isolation, and
  process cleanup.
- `debugging.md` — workflow for hung browser tests and executor stalls.
- `rendering.md` — render phases, readiness, typed policies, diagnostics, and
  consumer responsibilities.
- `cdp-performance.md` — dated performance investigation and outstanding
  measurements, not a general architecture contract.
- `release.md` — Python wheel/sdist release gate and future publishing flow.
- `typescript.md` — the Deno/TypeScript SDK, public API boundary, and its checks.

The Python-facing API remains documented in `py/README.md`.

## Source of truth

When documentation and code disagree, treat the implementation and its tests
as authoritative. Update the nearest guide when a behavior, contract, command,
or ownership boundary changes. Avoid copying the same invariant into multiple
guides; link to the document that owns it instead.
