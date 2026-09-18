# shadowdriver

Python bindings for headless Chromium automation via CDP.

Built on [PyO3](https://pyo3.rs/) — the Python layer is a thin wrapper around a
native Rust driver with no intermediate Selenium or WebDriver server.

## Installation

```bash
pip install shadowdriver
# or
uv add shadowdriver
```

ShadowDriver requires Python ≥ 3.13 and supports GIL-enabled CPython on macOS
11 or newer, with arm64 and x86_64 wheels. Chromium is an external prerequisite
and is not bundled into the package.

Chromium is selected in this order:

1. `SHADOWDRIVER_CHROMIUM_BINARY`, when set to an explicit executable path.
2. Standard macOS Chromium, Google Chrome, and Microsoft Edge application paths.
3. Executables named `chromium`, `chromium-browser`, `google-chrome`,
   `google-chrome-stable`, `chrome`, or `microsoft-edge` on `PATH`.

The same resolver is used by `ensure_browser()` and
`default_chromium_binary()`. A missing or unusable executable raises
`BackendError` when a browser operation starts.

## Quick start

```python
import asyncio

import shadowdriver


async def main():
    browser, tab = await shadowdriver.ensure_browser(
        headless=True,  # omit for headed debugging
        persistent=True,  # reuse profile across restarts
        stealth=True,  # apply anti-detection measures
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

### `ensure_browser()`

Returns a `(Browser, Tab)` pair. On first call it launches the browser and
creates a fresh tab. On subsequent calls with `persistent=True` it reconnects
to the existing browser and provides a new tab.

```python
browser, tab = await shadowdriver.ensure_browser(
    binary=None,  # auto-detect from default install location
    profile_dir=None,  # use managed profile directory
    headless=True,
    persistent=True,
    stealth=True,
    extensions=None,  # optional list of unpacked extension dirs
)
```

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
shadowdriver's document-start instrumentation; a timeout returns control with
best-effort semantics.

For external screenshot or debugging tools, `chromium_startup_environment()`
returns a `ChromiumStartupEnvironment` holding shadowdriver's resolved
Chromium binary, isolated `profile_dir`, DevTools port, uBlock/extension
paths, and exact argument list. Its default includes the cached uBlock Origin
extension and `--use-mock-keychain`. The same object is accepted by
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

### Cookies

```python
cookies = await tab.get_cookies()
```

### Multiple tabs

```python
tab2 = await browser.new_tab()
tab3 = await browser.new_tab(preload_script="window.__custom = 1")
```

Each call owns a distinct page target. The first tab may adopt Chromium's
startup `about:blank` target; later calls always create a fresh target, even
when an existing tab is still blank. This keeps tabs independent when they
are allocated before concurrent workers begin navigating.

## Raw commands

Send arbitrary CDP commands. This is the escape hatch for protocol operations
not yet wrapped by higher-level methods.

```python
result = await tab.command(
    "Page.navigate",
    {"url": "https://example.com"},
)
```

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
| `network.responseCompleted` | Response body complete |
| `network.fetchError` | Network-level error (DNS, TCP, TLS) |

Event names follow the WebDriver BiDi vocabulary; payloads are mapped from
CDP internally.

The following BiDi-era event names are no longer emitted:
`browsingContext.navigationStarted`, `browsingContext.domContentLoaded`,
`browsingContext.load`, `log.entryAdded`.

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

When extensions are provided, Chromium is launched with `--load-extension`
instead of `--disable-extensions`, and the managed profile is marked as using
extension developer mode before launch. On startup and reconnection to a
persistent profile, shadowdriver verifies that an extension background target
is present before accepting the connection, preventing silent
extension-free reuse.

### Version and cache

```python
print(shadowdriver.UBLOCK_ORIGIN_VERSION)  # "1.72.0"
```

The cache key is namespaced by version, so bumping `UBLOCK_ORIGIN_VERSION`
triggers a fresh download. Cache lives under `~/.cache/shadowdriver/extensions/`
(or `$SHADOWDRIVER_CACHE_DIR` if set).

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
    extensions=[Path("/path/to/extension")],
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
and the browser that produced it. The session API above and the pool API share
the same core; nothing here changes the behaviour of `ensure_browser()`.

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

`RenderPolicy.stable_hash()` is the Rust-computed sha256 identity of the
policy: it is what the render reports back as
`result.diagnostics.render_policy_hash`, so a stored result can be tied to the
exact policy that produced it. Prefix and origin lists are order-insensitive
(they are sorted); hooks are not (they run in order, and the hash reflects
that). `NetworkAccessPolicy(block_unmatched_http=False,
allowed_http_origins=[], blocked_http_url_prefixes=[])` controls network
access from the policy.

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

`failure.error` is a `BrowserError` whose `kind` is one of `not_html`,
`http_status`, `timeout`, `pool_closed`, `connection_dead`, `protocol`,
`browser_crashed`, or `backend`, with the payload fields for that kind
populated (`url`, `status`, `response`, `backend`, `message`, `code`) and the
rest `None`. `RenderError` is not a `BrowserError` and the pool's
`BrowserError` is not the session API's `ProtocolError`/`BackendError`, so
catching one never silently catches the other.

The two classifiers answer different questions and deliberately disagree:

| Method | True when |
|---|---|
| `is_infrastructure()` | `pool_closed`, `connection_dead`, `browser_crashed`, `backend` — the browser must be replaced |
| `is_transient_render_error()` | Anything worth retrying, including `http_status` 408/425/429/5xx and timeouts — but not 404/410 or `not_html` |

A `500` is therefore transient but not infrastructure; a `404` is neither.

### Cookies, statistics, and shutdown

```python
await pool.set_cookies_file("/path/to/cookies.json")  # browser export or Netscape
await pool.set_cookies([{"name": "session", "value": "abc", "url": url}])

provenance = await pool.provenance()  # current browser generation
frozen = pool.provenance_for_generation(generation)  # no browser query
stats = await pool.chromium_stats()  # None when there is no browser to report on
live = await pool.chromium_live_stats()  # process, tab, and CDP counters

await pool.terminate()  # graceful, bounded
pool.force_terminate()  # synchronous, signal-handler safe
```

`force_terminate()` is deliberately synchronous and does not await anything:
it is meant to be called from a signal handler or an `except` block while the
event loop is unavailable. `terminate()` remains the async, graceful
counterpart.

### Signatures

```python
class Pool:
    @staticmethod
    def create(options: BrowserOptions) -> Awaitable[Pool]: ...
    def render(self, url: str, *, policy: RenderPolicy | None = None) -> Awaitable[RenderResult]: ...
    def default_render_policy(self) -> RenderPolicy: ...
    def provenance(self) -> Awaitable[BrowserProvenance]: ...
    def provenance_for_generation(self, generation: int) -> BrowserProvenance | None: ...
    def set_cookies_file(self, path: str | Path) -> Awaitable[None]: ...
    def set_cookies(self, cookies: JSONValue) -> Awaitable[None]: ...
    def chromium_stats(self) -> Awaitable[ChromiumStats | None]: ...
    def chromium_live_stats(self) -> Awaitable[ChromiumLiveStats]: ...
    def terminate(self) -> Awaitable[None]: ...
    def force_terminate(self) -> None: ...
```

Everything except `default_render_policy()`, `provenance_for_generation()`, and
`force_terminate()` is `async`. Duration fields (`settle`, `render_timeout`)
are float seconds and are validated when they cross into Rust; list-valued
fields are read as copies, so replace them by assignment rather than mutating
in place; path fields read as `Path` and accept `str` or `PathLike`. The
complete typed surface ships as `shadowdriver/_native.pyi`.

The pool surface is covered by `py/tests/test_pool.py` (hermetic: options,
policy hashing, error classification) and `py/tests/test_pool_render.py`
(real browser; set `SHADOWDRIVER_POOL_BROWSER=1` to run it).

## Interactive login windows

`launch_browser_window()` opens the browser for interactive use (e.g.
logging into a site) and `wait_browser_window_exit()` blocks until the
window is closed. On macOS the browser is launched through LaunchServices
so it becomes the foreground application and receives keyboard input.

`wait_browser_window_exit()` distinguishes a manual window close from a
crash and raises `BrowserCrashedError` with diagnostics (launch age, leftover
singleton lock files, log tail) when it detects the latter. A browser that
never comes up is always a crash. Leftover singleton lock files are the crash
signal — Chromium removes them on a clean exit, so this catches both instant
crashes and crashes that happen minutes after launch. An exit without crash
artifacts is a normal close.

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
    profile_dir=Path("/path/to/custom/profile"),
    persistent=True,
)
```

## Full example

```python
import asyncio
from pathlib import Path

import shadowdriver
from shadowdriver import ProtocolError


async def scrape():
    async with shadowdriver.browser_session(
        headless=True,
        terminate=True,
    ) as (browser, tab):
        await tab.navigate("https://httpbin.org/links/10")

        links = await tab.evaluate("Array.from(document.querySelectorAll('a')).map(a => a.href)")
        print(f"Found {len(links)} links")

        for i, url in enumerate(links[:3]):
            await tab.navigate(url)
            title = await tab.evaluate("document.title")
            print(f"  [{i}] {title}")

        return links


asyncio.run(scrape())
```
