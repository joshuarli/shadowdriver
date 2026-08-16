# shadowdriver

Python bindings for headless browser automation via WebDriver BiDi and CDP.

Supports **Chromium** and **Firefox** backends with a unified API. Built on
[PyO3](https://pyo3.rs/) — the Python layer is a thin wrapper around a
native Rust driver with no intermediate Selenium or WebDriver server.

## Installation

```bash
uv add /path/to/crates/shadowdriver-py
# or
pip install /path/to/crates/shadowdriver-py
```

Requires Python ≥ 3.13. Chromium or Firefox must be installed on the host.

## Quick start

```python
import asyncio

import shadowdriver


async def main():
    browser, tab = await shadowdriver.ensure_browser(
        browser="chromium",      # or "firefox"
        headless=True,           # omit for headed debugging
        persistent=True,         # reuse profile across restarts
        stealth=True,            # apply anti-detection measures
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
    browser="chromium",
    binary=None,               # auto-detect from default install location
    profile_dir=None,          # use managed profile directory
    headless=True,
    persistent=True,
    stealth=True,
    extensions=None,           # optional list of unpacked extension dirs
)
```

### `browser_session()`

Context manager that handles setup and teardown automatically:

```python
async with shadowdriver.browser_session(browser="chromium") as (browser, tab):
    await tab.navigate("https://example.com")
    # ...scrape...
# tab is closed, browser is terminated on exit
```

The context manager `terminate` flag (default `True`) controls whether the
browser process is killed on exit. Set `terminate=False` to leave it running
for the next `browser_session()` call with `persistent=True`.

### Manual close

```python
await tab.close()              # close one tab
await browser.close()          # close browser session (non-destructive)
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
returns shadowdriver's resolved Chromium binary, isolated `profile_dir`,
DevTools port, uBlock/extension paths, and exact argument list. Its default
includes the cached uBlock Origin extension and `--use-mock-keychain`.

### Evaluating JavaScript

```python
title = await tab.evaluate("document.title")
scroll_y = await tab.evaluate("window.scrollY")
hrefs = await tab.evaluate(
    "Array.from(document.querySelectorAll('a')).map(a => a.href)"
)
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

## Raw commands

Send arbitrary WebDriver BiDi or CDP commands. This is the escape hatch for
protocol operations not yet wrapped by higher-level methods.

```python
# BiDi (works with both backends)
result = await tab.command(
    "browsingContext.navigate",
    {"url": "https://example.com", "wait": "complete"},
)

# CDP (Chromium only)
result = await browser.command(
    "Page.navigate",
    {"url": "https://example.com"},
)
```

## Event handlers

Subscribe to browser events and run Python callbacks:

```python
def on_navigation(params):
    url = params.get("url")
    context = params.get("context")
    print(f"[{context}] navigated to {url}")

tab.add_handler("browsingContext.navigationStarted", on_navigation)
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
| `browsingContext.navigationStarted` | Navigation begins |
| `browsingContext.domContentLoaded` | DOM ready |
| `browsingContext.load` | Full page load |
| `log.entryAdded` | Console messages |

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

Pattern fields (`protocol`, `hostname`, `port`, `pathname`, `search`) are all
optional — omitted fields match anything.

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
    browser="chromium",
    extensions=[ublock_dir],
    persistent=True,
)
```

When extensions are provided, Chromium is launched with `--load-extension`
instead of `--disable-extensions`. On reconnection to a persistent profile,
shadowdriver verifies that an extension target is present before accepting
the connection, preventing silent extension-free reuse.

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
    browser="chromium",
    extensions=[Path("/path/to/extension")],
)
```

Extensions are Chromium-only. Passing `extensions` with `browser="firefox"`
raises `ValueError`.

## Human-like interaction

```python
await shadowdriver.human_click(tab, x=400, y=300)
await shadowdriver.human_scroll(tab, target_y=1200)
```

Clicks use randomized curved mouse paths. Scrolls use chunked wheel events
with variable velocity.

## Timing helpers

```python
await shadowdriver.think()            # random 1.5–5.0 second pause
await shadowdriver.think(min_s=0.5, max_s=2.0)
await shadowdriver.sleep(250)         # sleep 250ms
```

## Utility functions

```python
path = await shadowdriver.default_chromium_binary()
path = await shadowdriver.default_firefox_binary()
path = await shadowdriver.default_browser_binary(browser="chromium")
path = await shadowdriver.default_profile_dir(browser="chromium")

commands = await shadowdriver.profile_process_commands(browser="chromium")
log = await shadowdriver.browser_log_tail(lines=40, browser="chromium")

await shadowdriver.kill(browser="chromium")
```

## Interactive login windows

`launch_browser_window()` opens the browser for interactive use (e.g.
logging into a site) and `wait_browser_window_exit()` blocks until the
window is closed. On macOS the browser is launched through LaunchServices
so it becomes the foreground application and receives keyboard input.

`wait_browser_window_exit()` distinguishes a manual window close from a
crash and raises `BrowserCrashedError` with diagnostics (launch age, leftover
singleton lock files, log tail) when it detects the latter. A browser that
never comes up is always a crash. For Chromium, leftover singleton lock files
are the crash signal — Chromium removes them on a clean exit, so this catches
both instant crashes and crashes that happen minutes after launch. For
backends without that signal (Firefox), an exit inside the `grace_seconds`
window after launch is treated as a crash. An exit without crash artifacts
after the grace window is a normal close.

```python
await shadowdriver.launch_browser_window(
    browser="chromium",
    url="https://example.com/login",
    extra_args=[f"--load-extension={ublock_dir}"],
)
try:
    await shadowdriver.wait_browser_window_exit(
        browser="chromium",
        grace_seconds=15,
    )
except shadowdriver.BrowserCrashedError as exc:
    print(f"browser crashed: {exc}")
finally:
    await shadowdriver.kill(browser="chromium")
```

## Error handling

Three exception types are raised from the library:

| Exception | When |
|---|---|
| `shadowdriver.ProtocolError` | Invalid BiDi/CDP command, connection dead, decode error |
| `shadowdriver.BackendError` | Browser binary not found, process failed to start, filesystem error |
| `shadowdriver.BrowserInUseError` | Profile already locked by another session |
| `shadowdriver.UblockError` | uBlock Origin download failed, checksum mismatch, cache error |
| `shadowdriver.BrowserCrashedError` | Interactive browser window exited unexpectedly (crash, not a manual close) |

All inherit from `Exception`.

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
    browser="chromium",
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
        browser="chromium",
        headless=True,
        terminate=True,
    ) as (browser, tab):
        await tab.navigate("https://httpbin.org/links/10")

        links = await tab.evaluate(
            "Array.from(document.querySelectorAll('a')).map(a => a.href)"
        )
        print(f"Found {len(links)} links")

        for i, url in enumerate(links[:3]):
            await tab.navigate(url)
            title = await tab.evaluate("document.title")
            print(f"  [{i}] {title}")

        return links


asyncio.run(scrape())
```
