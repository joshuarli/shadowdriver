# TypeScript SDK

The SDK in `ts/` implements browser, tab, and pooled-render APIs in Node.js.
It speaks CDP over WebSockets. Chromium is the only engine; `Browser.connect`, `ensure_browser`, `browser_session`, and `Pool.create` start a bctl session by default and use host Chromium when given a `binary`, `startup_environment`, `SHADOWDRIVER_CHROMIUM_BINARY`, or `backend: "native"`. See [browser backends](architecture.md#browser-backends). The `grab-ts/` and
`ig-ts/` packages are explicit TypeScript prototypes in the same repository;
the default `grab/` and `ig/` applications are Python. The prototypes are
frozen unless a concrete consumer needs work. Install them explicitly with
`make install-prototypes`.
TypeScript 7 checks the SDK and its generated-file validation; Vitest 5 runs
the Node test suite.

## API and capture

Import browser APIs from `shadowdriver` and generated CDP commands, events,
types, and schemas from `shadowdriver/protocol`. Calls that perform I/O return
promises. Effect 4 scopes browser and tab lifetimes internally. The API shares browser
capture programs with the Rust implementation, including form values, shadow
DOM, canvas data, stylesheet reconstruction, and readiness checks.
`sleep()` and `think()` accept an optional final `AbortSignal` to cancel a
pending delay.
`Tab.ready()` rejects with `BrowserError` kind `timeout` when readiness misses
its deadline. `Tab.navigate()` does the same when its requested load or
readiness condition misses the timeout; `wait: "complete"` uses one deadline
for both the load event and readiness checks.

## Browser identity mode

`BrowserCommonOptions.identity_mode` and `Browser.connect`'s
`identity_mode` default to `BrowserIdentityMode.EMULATED`. Emulated mode keeps
the configured user agent, locale, timezone, and stealth script on page and
attached targets.

Set `BrowserIdentityMode.BROWSER_NATIVE` when Chromium owns browser identity.
Shadowdriver then skips UA and platform, locale, timezone, and stealth-script
overrides. The mode takes precedence over `user_agent`, `locale`,
`timezone_id`, and `stealth`. Capture viewport and document-start scripts still
run.

If you create a `ChromiumStartupEnvironment`, pass the same mode to
`chromium_startup_environment` and the pool's `BrowserCommonOptions`.
`Browser.connect` rejects a startup environment built with a different mode.
On macOS, BrowserNative launches keep `--use-mock-keychain` and omit
`--disable-gpu`, `--disable-blink-features=AutomationControlled`, and
`--allow-running-insecure-content`. Other platforms keep the current flags.

`BrowserProvenance.identity_mode` reports the selected mode. BrowserNative
provenance leaves `locale` and `timezone` undefined because Shadowdriver does
not send those overrides. `user_agent` reports Chromium's observed value.

```ts
const identity_mode = BrowserIdentityMode.BROWSER_NATIVE;
const startup_environment = await chromium_startup_environment({ identity_mode });
const pool = await Pool.create(new BrowserOptions(
  new BrowserCommonOptions({ identity_mode }),
  new ChromiumBackendOptions({ startup_environment }),
));
```

For passive automation, pass `instrumentation: BrowserInstrumentation.PASSIVE`
to `Browser.connect`. The default is `INSTRUMENTED_CAPTURE`. Passive tabs omit
library capture globals and prototype wrappers. `ready()` rejects unavailable
activity observations. Use `document_ready()` for DOM readiness. `Pool.create`
rejects passive capture before launch.

`native_compatibility: NativeCompatibilityMode.ENABLED` separately requests the
macOS browser overlay. Match this setting in startup environments and connection
or pool options. The SDK checks the native UA and webdriver behavior under a
CDP automation override. A browser that ignores the switch is rejected.
`BrowserProvenance.launch_policy_verified` remains false for explicit external
attachment. Managed reuse checks the live process and its requested launch
arguments. Warm reuse with unverifiable whitespace in process arguments is
rejected because the current process inspection cannot recover those boundaries.

The implementation supports typed render policies and policy hashes, strict
screenshot stability, and page/frame/worker network controls. A render
deadline cancels slot acquisition and outstanding CDP commands, then awaits
tab cleanup. `ReadinessReason.parse()` maps unrecognized values to
`ReadinessReason.UNKNOWN`. `body_concurrency_per_tab` bounds response-body
reads. Asset bodies remain best effort: Chromium body eviction, CDP retrieval
errors, and decoding failures omit the body and set the affected network
observation's optional `body_collection_error` message. This field describes
collection failure. `failed` and `failure_reason` still describe network loading.
Successful or unattempted collection has no `body_collection_error` field.
Cancellation rejects the render rather than returning partial assets.
The drain waits for finite requests and queued reads; open streams and
ignored URL prefixes do not hold it open. Newly attached targets pause before
execution when `load_deferred_before_frames` is enabled or network policy needs
setup.

`NetworkAccessPolicy.allowed_http_origins` accepts HTTP(S) origins such as
`https://example.com` or `http://localhost:8080/`. A trailing root slash is
optional. Entries with credentials, a non-root path, a query, or a fragment
raise `TypeError` during construction or assignment, before rendering. Failed
assignments preserve the previous allowed origins. Allowed origins grant access
to every path on that origin. Use `blocked_http_url_prefixes` to block paths.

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

Pool recovers a dead CDP connection by reconnecting to its control URL. A new
browser endpoint or replacement owned process advances `browser_generation`.
If reconnect fails for an explicit `control_url`, the pool returns
`browser_crashed` and retains external ownership. Managed pools may acquire a
replacement browser.
Pool uses a browser-control WebSocket for target creation and one dedicated
WebSocket per tab for attachment and capture. Statistics aggregate CDP
commands, socket counts, process data, tab state, and startup timing.
Pool limits simultaneous tab startup to `min(workers, 8)` by default.
`SHADOWDRIVER_TAB_STARTUP_CONCURRENCY` sets a positive override capped at
`workers`. `queue_wait_ns`, `queue_wait_max_ns`, and `queue_wait_count` measure
time spent waiting for startup capacity. `started`, `completed`, `failed`,
`in_flight`, and `in_flight_high_water` count startup attempts from target
creation through tab preparation, before page capture.
Document-start hook results only confirm installation. Set
`ChromiumBackendOptions.debug_trace_dir` to write a Chromium trace JSON file
when a render fails. `Tab.response_body(request_id, max_bytes)` reads a CDP
response body and rejects bodies larger than the supplied byte limit.
`max_bytes` must be a positive safe integer; invalid values raise `RangeError`.
Owned Chromium process exits are reported as browser crashes.

DevTools HTTP discovery uses one absolute deadline for both request headers
and JSON response-body reading.

## Generated boundaries

Known CDP commands and events use `ts/src/protocol.generated.ts`, generated
from the pinned protocol snapshots with Effect Schema decoders. The transport
validates integer identities and finite measurements. Dynamic `Tab.command()`
and event handlers remain available for caller-defined operations.

Browser programs come from `ts/browser/src/` and checked-in `ts/browser/generated/`; the SDK
embed at `ts/src/browser_scripts.generated.ts` is generated from that output.
Browser entries remain classic scripts. CDP's `Runtime.evaluate` awaits a
top-level promise when `awaitPromise` is enabled, so wrapping such an entry
must not change the expression result to `undefined`. The `dom_settle`, page
fingerprint, and fetch-bytes programs take parameters through isolated
evaluation wrappers; their narrow Promise-IIFE lint exception exists because
CDP consumes those promises. Browser provenance hashes the launch policy,
configured extension trees, and capture scripts with the Rust schema.

After changing browser source, run from the repository root:

```sh
make ts-browser-build
pnpm --dir ts run scripts:generate
```

After changing a pinned protocol snapshot, run
`pnpm --dir ts run protocol:generate`. Do not edit generated TypeScript files
by hand.
