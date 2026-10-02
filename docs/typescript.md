# TypeScript SDK

The TypeScript SDK lives in `ts/` and runs on Deno. It drives Chromium directly
through CDP and does not load the private `shadowdriver._native` Python
extension. Chromium is the only browser backend.

## Public API and capture

Import the public surface from `ts/mod.ts`. It mirrors the Python names for
browser startup, sessions, tabs, pooled rendering, errors, policies, capture
results, provenance, and statistics. I/O returns promises; Effect 4 scopes
browser and tab resources without changing the public error values.

Capture uses the shared document-start, lazy-load, scroll, preload, readiness,
fingerprint, and serialization programs. This preserves live form values,
shadow DOM, canvas artifacts, stylesheet reconstruction, and browser-side
readiness measurements. Strict visual stability compares two encoded PNG
captures and their layout dimensions. Render-policy hashes and text simhashes
follow the native contracts.

A render deadline cancels slot acquisition and outstanding CDP commands;
tab cleanup is awaited afterward. `body_concurrency_per_tab` bounds response
body reads, and capture waits for finite requests and queued body reads to
become quiet. Ignored URL prefixes and open streams do not prevent that drain.
Network access policies are installed before navigation and in attached frame
sessions. Dedicated worker requests are intercepted by their owning page.

Terminating a pool attached through `control_url` disconnects it while leaving
external Chromium running. Owned browser processes are awaited on termination.
Profiles created implicitly for nonpersistent sessions are removed after exit;
explicit profiles are retained. Profile cleanup requires an exact Chromium
profile argument and does not trust saved PIDs as process identity.

## Parity limits

Public names and result shapes do not establish complete behavioral parity.
The following differences remain:

- Browser generation stays at one; automatic browser recovery and native
  render retry behavior are not implemented.
- Readiness target counts and some network counters remain defaults. Child
  request inventories can report an unknown target type.
- CDP telemetry counters are placeholders. Process CPU/RSS, file descriptors,
  and per-tab DOM/heap statistics are unavailable. Startup statistics cover
  render counts, concurrency, and target creation, with other fields defaulted.
- Document-start hook diagnostics confirm installation; they do not attribute
  later JavaScript execution failures to a hook.
- Debug traces are unsupported; `debug_trace_dir` is rejected before launch.

## Generated boundaries

Known internal CDP commands and events use `src/protocol.generated.ts`. The
contracts and Effect Schema decoders are generated from the same pinned JSON
snapshots as the Rust bindings. Integer identities and finite measurements
are validated when responses and events cross the transport boundary. Dynamic
`Tab.command` and event-handler APIs remain available for caller-defined CDP
operations.

Browser source remains in `js/src/`; committed `js/generated/` is compiler
output. `tools/generate_scripts.ts` embeds that output into
`src/browser_scripts.generated.ts`, including capture component hashes. SDK
users need neither the browser source files nor Node at runtime.

After changing browser source, rebuild its output and refresh the SDK embed:

```sh
npm --prefix js run build
cd ts
deno task scripts:generate
```

After changing a pinned protocol snapshot, run `deno task protocol:generate`
from `ts/`. Never edit either generated TypeScript file by hand.

## Validation

The SDK needs Deno process, filesystem, environment, network, and WebSocket
permissions. Browser tests use localhost servers and disposable profiles;
uBlock setup separately requires outbound network access.

```sh
cd ts
deno install
deno task typecheck
deno task test
deno task test:browser
```

`typecheck` verifies both generators, the Deno module graph, and TypeScript 7,
including test sources. `test` exercises local WebSocket peers and isolated
state without Chromium. `test:browser` requires a local Chromium binary and
accepts `SHADOWDRIVER_CHROMIUM_BINARY`. CI installs from the committed Deno lock
before checking types and running the unit suite. These commands do not run
formatters, linters, or stress gates.
