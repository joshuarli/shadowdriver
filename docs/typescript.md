# TypeScript SDK

The SDK in `ts/` is a direct Deno implementation of the browser, tab, and
pooled-render APIs. It speaks CDP over Deno WebSockets and does not load the
Python native extension. Chromium is the only backend.

## API and capture

Import the public API from `ts/mod.ts`. Calls that perform I/O return promises;
Effect 4 scopes browser and tab lifetimes internally. The API shares browser
capture programs with the Rust implementation, including form values, shadow
DOM, canvas data, stylesheet reconstruction, and readiness checks.

The implementation supports typed render policies and policy hashes, strict
screenshot stability, and page/frame/worker network controls. A render
deadline cancels slot acquisition and outstanding CDP commands, then awaits
tab cleanup. `body_concurrency_per_tab` bounds response-body reads. The drain
waits for finite requests and queued reads; open streams and ignored URL
prefixes do not hold it open. Newly attached targets pause before execution
when `load_deferred_before_frames` is enabled or network policy needs setup.

`Tab.add_handler()` maps `network.responseStarted` and
`network.responseCompleted` to the same response metadata shape:
`context`, `request` (`request`, `destination`), and `response` (`url`,
`status`, `mimeType`, and `{name, value}` headers). Both aliases are scoped to
the tab's CDP session. Subscribe to raw `Network.loadingFinished` for body
completion; its callback receives the original CDP payload.

Terminating a pool attached through `control_url` disconnects it and leaves
external Chromium running. Owned browser processes are awaited during
termination. Implicit profiles for nonpersistent sessions are removed after
exit; explicit profiles are retained. Process cleanup matches the exact
`--user-data-dir` argument rather than trusting a saved PID.

The SDK does not implement browser recovery or native render retries. Target
evidence and CDP/process statistics are partial, document-start hook results
only confirm installation, and debug traces are rejected before launch.

DevTools HTTP discovery uses one absolute deadline for both request headers
and JSON response-body reading. Rust/Python crawler tabs additionally expose
`response_body(request_id, max_bytes)`; that convenience method is not currently
part of the Deno SDK.

## Generated boundaries

Known CDP commands and events use `ts/src/protocol.generated.ts`, generated
from the pinned protocol snapshots with Effect Schema decoders. The transport
validates integer identities and finite measurements. Dynamic `Tab.command()`
and event handlers remain available for caller-defined operations.

Browser programs come from `js/src/` and checked-in `js/generated/`; the SDK
embed at `ts/src/browser_scripts.generated.ts` is generated from that output.
Browser entries remain classic scripts. CDP's `Runtime.evaluate` awaits a
top-level promise when `awaitPromise` is enabled, so wrapping such an entry
must not change the expression result to `undefined`. The `dom_settle`, page
fingerprint, and fetch-bytes programs take parameters through isolated Rust
evaluation wrappers; their narrow Promise-IIFE lint exception exists because
CDP consumes those promises.

After changing browser source, run from the repository root:

```sh
npm --prefix js run build
cd ts
pnpm run scripts:generate
```

After changing a pinned protocol snapshot, run `pnpm run protocol:generate`
from `ts/`. Do not edit generated TypeScript files by hand.

## Checks

From `ts/`, install dependencies and run the local checks:

```sh
pnpm install --frozen-lockfile
pnpm run typecheck
pnpm run test
```

`typecheck` checks generated protocol and browser-program freshness, Deno
imports, and TypeScript sources. `test` exercises local WebSocket peers without
Chromium. `pnpm run test:browser` runs the browser tests and requires local
Chromium; set `SHADOWDRIVER_CHROMIUM_BINARY` when it is outside discovery
paths. Browser tests use disposable profiles and local HTTP servers. uBlock
setup requires outbound network access.
