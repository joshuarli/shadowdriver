# shadowdriver

Python API for headless Chromium automation over CDP.

## Installation

```bash
pip install shadowdriver
# or
uv add shadowdriver
```

Python 3.15 or newer is required. Wheels support GIL-enabled CPython on macOS
11 or newer, arm64 and x86_64.

## Browser backend

By default, `ensure_browser()`, `browser_session()`, and `Pool.create()` start
Hydrogen in a bctl Reactor VM and stop and remove that session when the
browser closes. The `bctl` executable must be on `PATH`; run `make setup` in
the repository. Native Chromium on the host stays supported and is selected
when you pass a `binary`, set `SHADOWDRIVER_CHROMIUM_BINARY`, or pass
`backend="native"`, which keeps native binary discovery and needs no path.
`backend="bctl"` selects bctl even when `SHADOWDRIVER_CHROMIUM_BINARY` is set, and
`ChromiumBackendOptions(..., backend=...)` does the same for pools.

```python
browser, tab = await shadowdriver.ensure_browser()  # bctl
browser, tab = await shadowdriver.ensure_browser(backend="native")
```

Bctl owns its profile, extensions, and launch flags. These requests raise
`BackendError` before any session starts, naming the option and the way out
(set `SHADOWDRIVER_CHROMIUM_BINARY` or use `backend="native"`): `binary`,
`profile_dir`, `extensions`, `native_compatibility`, pool `http_only`, and
`SHADOWDRIVER_RENDERER_PROCESS_LIMIT`. Host `file:` URLs
raise the same error on navigation. Pass `backend="native"` for any of
these. An unusable native executable raises `BackendError` when a browser
operation starts.

## Quick start

```python
import asyncio

import shadowdriver


async def main():
    browser, tab = await shadowdriver.ensure_browser(
        headless=True,  # omit for headed debugging
        persistent=True,  # reuse profile across restarts
        stealth=True,  # apply stealth in Emulated mode
        identity_mode=shadowdriver.BrowserIdentityMode.EMULATED,
    )
    try:
        await tab.navigate("https://example.com")
        title = await tab.evaluate("document.title")
        print(title)
    finally:
        await tab.close()
        await browser.close()


asyncio.run(main())
```

## Browser lifecycle

### `connect_browser()`

Attach to an externally owned browser using an HTTP CDP discovery endpoint or
browser WebSocket endpoint:

```python
browser, tab = await shadowdriver.connect_browser(control_url, stealth=True)
try:
    await tab.navigate("about:blank")
finally:
    await browser.close()
```

This creates its own tab and does not discover or launch a local browser.
Closing the attachment closes its tabs and connection, even when
`terminate=True`, without terminating the external browser. `browser.profile_dir`
raises `RuntimeError`: an external browser's profile is not a local filesystem path. Treat
the endpoint as a secret capability. Attachment errors do not include it.

Pass `instrumentation=shadowdriver.BrowserInstrumentation.PASSIVE` with
`stealth=False` to omit the document-start capture instrumentation on attached
tabs. `await tab.clear_viewport()` restores the browser's own device metrics.


### `ensure_browser()`

Returns a `(Browser, Tab)` pair. On first call it launches the browser and
creates a fresh tab. Native sessions with `persistent=True` can reconnect to an existing browser. Each SDK-owned bctl session stops on close.

```python
browser, tab = await shadowdriver.ensure_browser(
    backend=None,  # "bctl" or "native"; None follows binary and the environment
    binary=None,  # a binary selects native Chromium
    profile_dir=None,  # native only: Chromium profile directory
    headless=True,
    persistent=True,
    stealth=True,
    extensions=None,  # optional list of unpacked extension dirs
)
```

`identity_mode` defaults to `BrowserIdentityMode.EMULATED`, which preserves
Shadowdriver's UA, platform, locale, timezone, and stealth settings. Set it to
`BrowserIdentityMode.BROWSER_NATIVE` to let Chromium supply its own identity
and omit those overrides and stealth scripts. This policy is also available
through `browser_session()`, `BrowserCommonOptions`, and
`chromium_startup_environment()`.

```python
browser, tab = await shadowdriver.ensure_browser(
    identity_mode=shadowdriver.BrowserIdentityMode.BROWSER_NATIVE,
)
```

Use `instrumentation=BrowserInstrumentation.PASSIVE` for direct automation
without the library's capture globals or prototype wrappers. The default is
`INSTRUMENTED_CAPTURE`. Passive `ready()` rejects unavailable activity
observations. `document_ready()` and complete navigation wait for document readiness. Pool capture
requires instrumented mode.

`native_compatibility=NativeCompatibilityMode.ENABLED` requests the opt-in
macOS Chromium overlay and verifies its behavior before returning the session.
The default is `DISABLED`. BrowserNative alone does not enable native signal
normalization. Match native compatibility settings in startup environments and
pool options. Provenance distinguishes requested policy from verified managed
launches with `launch_policy_verified`.

### `browser_session()`

Context manager that handles setup and teardown automatically:

```python
async with shadowdriver.browser_session() as (browser, tab):
    await tab.navigate("https://example.com")
    # ...scrape...
# tab is closed, browser is terminated on exit
```

The context manager `terminate` flag (default `True`) controls whether the
browser process is killed on exit. Set `terminate=False` to leave it running
for the next `browser_session()` call with `persistent=True`.

### Manual close

```python
await tab.close()  # close one tab
await browser.close()  # close browser session (non-destructive)
await browser.close(terminate=True)  # kill browser process
```

## Tabs

### Navigation

```python
await tab.navigate(url, wait="none", timeout=15.0)
```

`wait` can be `"none"` (return immediately), `"interactive"` (DOM ready), or
`"complete"` (the same bounded readiness check exposed by `tab.ready()`).
Default `"none"` is usually sufficient for scripted navigation.

```python
await tab.navigate("https://example.com")
await tab.ready(timeout=20.0)
```

Readiness includes document completion and finite activity observed by
shadowdriver's document-start instrumentation. `ready()` and complete
navigation raise `ProtocolError` when their readiness deadline expires.

For external screenshot or debugging tools, `chromium_startup_environment()`
returns a `ChromiumStartupEnvironment` holding shadowdriver's resolved
Chromium binary, isolated `profile_dir`, DevTools port, uBlock/extension
paths, and exact argument list. Its default includes the cached uBlock Origin
extension; macOS launches also use `--use-mock-keychain`. The same object is accepted by
`ChromiumBackendOptions.startup_environment`; see
[Pooled rendering with typed capture](#pooled-rendering-with-typed-capture).

### Evaluating JavaScript

```python
title = await tab.evaluate("document.title")
scroll_y = await tab.evaluate("window.scrollY")
hrefs = await tab.evaluate("Array.from(document.querySelectorAll('a')).map(a => a.href)")
```

Returns deserialized JSON values (strings, numbers, booleans, lists, dicts).

### Fetching binary content

```python
body = await tab.fetch_bytes("https://example.com/image.png")
```

To read a response already received by the tab, wait for its raw
`Network.loadingFinished` event, then use its `requestId`:

```python
body = await tab.response_body(request_id, max_bytes=64 * 1024 * 1024)
```

The limit is required, keyword-only, and positive. Oversized responses fail
before base64 decoding; Chromium/CDP errors propagate without replaying the
request. CDP still delivers the complete encoded response string before this
limit can be checked. Tab handlers receive only their tab's session events;
browser-level handlers remain broadcast.

### Cookies

```python
cookies = await tab.get_cookies()
```

### Multiple tabs

```python
tab2 = await browser.new_tab()
tab3 = await browser.new_tab(preload_script="window.__custom = 1")
```

Each call creates an independent page target.

## Raw commands

Send arbitrary CDP commands. This is the escape hatch for protocol operations
not yet wrapped by higher-level methods.

```python
result = await tab.command(
    "Page.navigate",
    {"url": "https://example.com"},
)
```

`Browser.command()` and `Tab.command()` pass the validated `timeout` argument
to the CDP transport budget. The Python default is 30 seconds.

## Event handlers

Subscribe to browser events and run Python callbacks:

```python
def on_navigation(params):
    response = params.get("response") or {}
    print(f"response started: {response.get('url')}")


tab.add_handler("network.responseStarted", on_navigation)
```

Handlers can be async — the callback's return value is inspected and awaited
if it is a coroutine.

To unsubscribe, call `tab.clear_handlers()` or close the tab.

### Common events

| Event | Description |
|---|---|
| `network.beforeRequestSent` | Fires before each network request |
| `network.responseStarted` | Response headers received |
| `network.responseCompleted` | Response metadata alias of `network.responseStarted` |
| `network.fetchError` | Network-level error (DNS, TCP, TLS) |

Event names follow the WebDriver BiDi vocabulary; payloads are mapped from
CDP internally. For body completion, subscribe to raw `Network.loadingFinished`
and read the response with `tab.response_body()`; the metadata alias does not
prove that its body is available.

### Network observation pattern

```python
def capture(params):
    response = params.get("response") or {}
    request = params.get("request") or {}
    url = response.get("url") or request.get("url") or ""
    status = response.get("status")
    if status and status >= 400:
        print(f"HTTP {status} {url}")


tab.add_handler("network.responseStarted", capture)
```

## Request blocking

Block requests matching URL patterns before they leave the browser:

```python
patterns = [
    {
        "protocol": "https",
        "hostname": "analytics.example.com",
        "pathname": "/collect",
    },
    {
        "protocol": "https",
        "hostname": "ads.example.com",
        "pathname": "/",
    },
]
await tab.block_requests(patterns)
```

Each pattern must provide `protocol`, `hostname`, and `pathname` string fields.

## Extensions (uBlock Origin)

Chromium supports loading unpacked extensions for ad blocking and content
filtering. shadowdriver can automatically download, verify, and cache
[uBlock Origin](https://github.com/gorhill/uBlock) for you.

```python
import shadowdriver

# Downloads uBlock Origin 1.72.0, verifies its SHA-256, unzips to a
# versioned cache directory, and returns the path. Subsequent calls reuse the
# cached directory without re-downloading.
ublock_dir = await shadowdriver.ensure_ublock_origin()

browser, tab = await shadowdriver.ensure_browser(
    extensions=[ublock_dir],
    persistent=True,
)
```

### Version and cache

```python
print(shadowdriver.UBLOCK_ORIGIN_VERSION)  # "1.72.0"
```

The cache is versioned under `~/.cache/shadowdriver/extensions/` (or
`$SHADOWDRIVER_CACHE_DIR` if set).

### Error handling

```python
from shadowdriver import UblockError

try:
    ublock_dir = await shadowdriver.ensure_ublock_origin()
except UblockError as exc:
    print(f"uBlock setup failed: {exc}")
```

### Manual extension paths

You can also pass any unpacked Chrome extension directory directly:

```python
browser, tab = await shadowdriver.ensure_browser(
    extensions=["/path/to/extension"],
)
```

## Human-like interaction

```python
await shadowdriver.human_click(tab, x=400, y=300)
await shadowdriver.human_scroll(tab, target_y=1200)
```

Clicks use randomized curved mouse paths. Scrolls use chunked wheel events
with variable velocity.

## Timing helpers

```python
await shadowdriver.think()  # random 1.5–5.0 second pause
await shadowdriver.think(min_s=0.5, max_s=2.0)
await shadowdriver.sleep(250)  # sleep 250ms
```

## Utility functions

```python
path = await shadowdriver.default_chromium_binary()
path = await shadowdriver.default_profile_dir()

commands = await shadowdriver.profile_process_commands()
log = await shadowdriver.browser_log_tail(lines=40)

await shadowdriver.kill()
```

## Pooled rendering with typed capture

`Pool` is the long-lived alternative to `ensure_browser()`: one browser is
reused across renders, and every render is described by a typed
`RenderPolicy` and answered with typed evidence about the page, the network,
and the browser that produced it.

```python
import asyncio

import shadowdriver


async def main():
    environment = await shadowdriver.chromium_startup_environment(
        profile_root="/tmp/shadowdriver-demo",
    )
    options = shadowdriver.BrowserOptions(
        common=shadowdriver.BrowserCommonOptions(
            headless=True,
            workers=2,
            settle=0.5,
            render_timeout=30.0,
            scroll=False,
            locale="en-US",
            timezone_id="UTC",
            load_deferred_before_frames=True,
            document_start_hooks=[],  # JS sources, run before the document
            pre_capture_hooks=[],  # JS sources, run before capture
            http_only=True,
            collect_assets=True,
            body_concurrency_per_tab=2,
            ignored_target_url_prefixes=[],
            tab_jitter=0.0,
            visual_stability=shadowdriver.VisualStabilityMode.DISABLED,
            visual_stability_tolerance_bytes=0,
        ),
        backend=shadowdriver.ChromiumBackendOptions(
            binary=environment.binary,
            profile_dir=environment.profile_dir,
            control_url=None,  # environment.control_url is derived from port
            fresh_browser=True,
            extensions=environment.extensions,
            stealth=False,
            debug_trace_dir=None,
            user_agent="shadowdriver/1.0",
            startup_environment=environment,
        ),
    )

    pool = await shadowdriver.Pool.create(options)
    try:
        result = await pool.render("https://example.com")
        print(result.title, result.document_metadata.status)
    finally:
        await pool.terminate()


asyncio.run(main())
```

`chromium_startup_environment()` returns a `ChromiumStartupEnvironment`
(`binary`, `profile_dir`, `port`, `control_url`, `headless`, `http_only`,
`extensions`, `args`). Passing it back as
`ChromiumBackendOptions.startup_environment` keeps discovery and launch
configuration from drifting apart; its `control_url` is
`http://127.0.0.1:{port}`.

### Render policy

`pool.render(url, *, policy=None)` uses `pool.default_render_policy()` when no
policy is given. That default is derived from the pool's
`BrowserCommonOptions`, so the two never disagree by accident. A policy
computed separately can be passed explicitly:

```python
policy = pool.default_render_policy()
policy.collect_assets = False
policy.render_timeout = 10.0
policy.visual_stability = shadowdriver.VisualStabilityMode.LAYOUT_ONLY
policy.hooks = [
    shadowdriver.ScriptHook(
        id="hide-banner",
        phase=shadowdriver.HookPhase.BEFORE_CAPTURE,
        source="document.querySelector('.banner')?.remove();",
        failure_policy=shadowdriver.HookFailurePolicy.CONTINUE,
    ),
]
result = await pool.render("https://example.com", policy=policy)
```

`RenderPolicy.stable_hash()` is the policy identity reported in render
diagnostics. Hook order affects the hash because hooks run in that order.
`NetworkAccessPolicy` controls allowed origins and blocked URL prefixes.

Cancelling a Python render signals its owning native worker, which drops the
operation and releases queued or active capacity. Pool termination continues
once started even if the Python waiter is cancelled.

### Render evidence

Every successful render returns a `RenderResult`:

| Field | Meaning |
|---|---|
| `html`, `title`, `final_url` | The captured document and where it ended up |
| `browser_generation` | Identity of the Chromium process that rendered it |
| `document_metadata: ResponseMetadata` | Status and headers of the main document; `header(name)` is case-insensitive |
| `collected_responses: list[CollectedResponse]` | Captured subresource bodies (`body: bytes`, `content_type`, `source`, `metadata`) |
| `readiness: ReadinessSnapshot` | Why capture stopped, and what was still pending |
| `canvas_data_uris: list[str]` | Data URIs for canvas elements marked for capture |
| `diagnostics: RenderDiagnostics` | `render_policy_hash`, per-`RenderStage` `stage_timings`, `network_observations`, hook results |

### Failures

`render()` raises `RenderError`, which carries the typed error, the browser
generation, and the diagnostics of the failed attempt:

```python
try:
    result = await pool.render(url)
except shadowdriver.RenderError as failure:
    print(failure.error.kind, failure.diagnostics.render_policy_hash)
    if failure.error.kind == "http_status":
        print(failure.error.status, failure.error.url, failure.error.response)
    if failure.error.is_transient_render_error():
        ...  # the same URL is worth retrying
    if failure.error.is_infrastructure():
        ...  # the browser, not the page, needs replacing
```

`failure.error` is a typed `BrowserError`. Its `kind` is `not_html`,
`http_status`, `timeout`, `pool_closed`, `connection_dead`, `protocol`,
`browser_crashed`, or `backend`. `RenderError` is separate from the session
API's `ProtocolError` and `BackendError`.

The error classifiers distinguish browser failures from retryable page errors:

| Method | True when |
|---|---|
| `is_infrastructure()` | `pool_closed`, `connection_dead`, `browser_crashed`, `backend` — the browser must be replaced |
| `is_transient_render_error()` | Anything worth retrying, including `http_status` 408/425/429/5xx and timeouts — but not 404/410 or `not_html` |

A `500` is retryable but not an infrastructure failure; a `404` is neither.

### Cookies, statistics, and shutdown

```python
await pool.set_cookies_file("/path/to/cookies.json")  # browser export or Netscape
await pool.set_cookies([{"name": "session", "value": "abc", "url": url}])

provenance = await pool.provenance()  # current browser generation
frozen = pool.provenance_for_generation(generation)  # no browser query
stats = await pool.chromium_stats()  # None when there is no browser to report on
live = await pool.chromium_live_stats()  # process, tab, and CDP counters

await pool.terminate()  # graceful, bounded
pool.force_terminate()  # synchronous process cleanup
```

`force_terminate()` is synchronous and intended for Python signal callbacks or
an `except` block when the event loop is unavailable. It performs filesystem
and process work synchronously. `terminate()` remains the async, graceful
counterpart.

Duration fields such as `settle` and `render_timeout` use seconds. List-valued
options are read as copies, so replace them by assignment rather than
mutating them in place.

## Interactive login windows

`launch_browser_window()` opens the browser for interactive use (e.g.
logging into a site) and `wait_browser_window_exit()` blocks until the
window is closed. On macOS the browser is launched through LaunchServices
so it becomes the foreground application and receives keyboard input.

`wait_browser_window_exit()` raises `BrowserCrashedError` with launch and log
diagnostics when the browser exits unexpectedly.

```python
await shadowdriver.launch_browser_window(
    url="https://example.com/login",
    extra_args=[f"--load-extension={ublock_dir}"],
)
try:
    await shadowdriver.wait_browser_window_exit()
except shadowdriver.BrowserCrashedError as exc:
    print(f"browser crashed: {exc}")
finally:
    await shadowdriver.kill()
```

## Error handling

Seven public exception types are raised from the library:

| Exception | When |
|---|---|
| `shadowdriver.ProtocolError` | Invalid CDP command, connection dead, decode error |
| `shadowdriver.BackendError` | Browser binary not found, process failed to start, filesystem error |
| `shadowdriver.BrowserInUseError` | Profile already locked by another session |
| `shadowdriver.UblockError` | uBlock Origin download failed, checksum mismatch, cache error |
| `shadowdriver.BrowserCrashedError` | Interactive browser window exited unexpectedly (crash, not a manual close) |
| `shadowdriver.RenderError` | `Pool.render()` failed; carries `.error`, `.browser_generation`, `.diagnostics` |
| `shadowdriver.BrowserError` | `.error` of a `RenderError`: typed `kind` plus payload fields |

All inherit from `Exception`. The session API raises the first five; the pool
API raises `RenderError` wrapping `BrowserError`, and neither is a subclass of
the other, so a handler must name the one it means.

```python
from shadowdriver import ProtocolError, BackendError, BrowserInUseError

try:
    await tab.navigate("https://example.com")
except ProtocolError as exc:
    print(f"protocol error: {exc}")
except BackendError as exc:
    print(f"backend error: {exc}")
```

## Browser profiles

With `persistent=True`, the browser profile is preserved between runs.
Managed profiles live under the default profile directory. You can also
specify a custom profile:

```python
browser, tab = await shadowdriver.ensure_browser(
    profile_dir="/path/to/custom/profile",
    persistent=True,
)
```
