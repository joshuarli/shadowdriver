# Chromium backend

grab uses shadowdriver as its only browser backend. The process coordinator owns one Pool and Chromium process per grab invocation. Within the Pool, a browser-control CDP connection creates and manages targets; each rendered tab gets a dedicated CDP WebSocket connection.

## Render path

The renderer configures Page, Runtime, and Network domains, navigates, waits for the main-frame load lifecycle event, settles the DOM, optionally scrolls, preloads resources, applies pre-capture hooks, and extracts HTML and canvas data. Completed network responses are drained into the asset cache for grab's asset workers.

CDP command and event payloads use generated types from shadowdriver's pinned protocol snapshot. The transport owns framing, request correlation, event subscriptions, deadlines, and teardown. The default command budget is 60 seconds. When the Pool's browser-control connection dies, shadowdriver tries to reconnect to the existing browser process before relaunching it.

Protocol changes must preserve session-scoped event routing, response-body capture, command deadlines, connection cleanup, and tab isolation. Keep command or event shape changes covered by protocol fixtures before relying on real-browser contracts.

## Profiles, attachment, and extensions

Managed profile state is stored at `$HOME/.cache/grab/profile-chromium`, or under the current directory when `HOME` is unavailable. Changing `-o` or `GRAB_HOME` does not change browser cache identity. With `--control-url`, grab attaches to a browser it does not own.

uBlock Origin is loaded by default. `--no-ublock` disables it. `--preserve-native-extensions` keeps extensions supplied by the selected browser; grab enables this mode automatically for the standard Helium application so its built-in uBlock is not duplicated.

## Interactive login

`--interactive` opens ordinary targets in the already-running pool's Chromium
process and waits for confirmation on standard input *before* site dispatch.
It does not start a second Chrome process or import a different profile. The
targets stay open until pool shutdown. A user challenge is not automated or
guaranteed to succeed; `--headful` alone does not pause for login.

The pool also exposes a transient cookie JSON snapshot for explicit
authenticated HTTP fallback. The browser retains ownership of the session.

## Telemetry

`src/grab/chromium_telemetry.py` owns normal Chromium sampling. It writes process samples to each active site's `_grab/chromium.log` and records the telemetry mode in `_grab/chromium-telemetry.meta`. In a multi-site crawl, the samples describe the shared Chromium process, not a per-site resource attribution. A final sample is requested before a site is deactivated.

The managed browser is terminated only after every site task, telemetry write, and site log has completed. The pool and coordinator also own shutdown after an interrupt.

# Historical Helium observations

In 2026, a shopstoriedobjects.com crawl using Helium encountered sustained
origin 429s even after duplicate uBlock injection was removed. Short bounded
runs were clean, but a longer serial run also hit the limiter; one browser
page is not a proven workaround. Disabling browser noise, stealth, QUIC,
uBlock or changing the user agent did not isolate a cause. Use fresh profiles,
cache and output for comparisons, and bound experiments with `--max-pages`
and `--max-runtime`. A native uBlock `managed_storage.json` warning alone is
not evidence of duplicate injection; inspect the observed extension IDs.
