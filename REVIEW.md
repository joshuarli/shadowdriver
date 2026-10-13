# Review: shadowdriver

Scope: managed browser ownership, startup and shutdown, Python/CDP event and response-body boundaries, generated bindings, Deno discovery, and build configuration.

Checks run: 19 targeted Rust lifecycle/ownership tests, one CDP allowlist test, and six codegen tests passed; generated bindings are fresh. Deno type checking and all 26 Deno tests passed. The Python extension rebuilt successfully; its response-body test and local Chromium probes verified body capture, rate-limit integration, warm browser reuse, shutdown/reaping, and Unicode diagnostics. Fresh-cache dependency resolution, workflow YAML, Markdown links, and routing were checked.

Not covered: full workspace tests, full release or CI execution, Linux execution, browser stress tests, or performance gates.

## Summary

The reviewed process-ownership, cancellation, shutdown, Unicode, generation, CI, and discovery-deadline defects are resolved. Managed browser roots are identified from kernel executable and argument data, and owned children survive cancellation until cleanup reaps them. Python exposes bounded response-body reads, and tab events are scoped to their CDP session. Generated bindings have canonical output, Deno discovery deadlines cover headers and bodies, and source builds can resolve dependencies from a fresh cache.

## Findings

No open findings.

## Strengths to keep

- Generic browser behavior remains separate from consuming applications' site policy.
- Known CDP commands use generated protocol types.
- Python browser operations remain awaitable on the native runtime.
- Persistent browser reuse preserves explicit ownership and cleanup boundaries.
