# Rendering and capture contract

shadowdriver renders a page in a real Chromium or Firefox tab and returns a
final HTML snapshot together with browser-collected responses and readiness
diagnostics. It is a bounded capture of the browser state; there is no
general browser signal that proves an arbitrary site is finished. Timers,
randomness, user input, live data, authentication, service workers, and
external state can continue changing a page indefinitely.

## Render phases

Each render installs document-start instrumentation before page scripts run,
then follows this sequence:

1. Navigate and wait for the backend's document-ready condition.
2. Force deferred content and track lazy-load observers, generated images,
   dynamic stylesheets, fonts, and other resources.
3. Wait for activity-aware DOM and application settling. The host owns the
   deadline; page timers are observations, not authoritative clocks.
4. Optionally scroll the document and independently scrollable containers,
   then settle again so scroll-triggered content can load.
5. Preload discoverable `srcset`, lazy, and CSS `url()` resources through the
   browser network layer.
6. Wait for finite network work, images, videos, fonts, custom elements,
   animation frames, and layout stability. Network idle is one input, not the
   readiness decision.
7. Serialize capture-only state: form values, video posters, pictures,
   canvases, shadow roots, adopted stylesheets, and the final stylesheet
   snapshot. Temporary markers and transforms are removed before HTML is
   returned.
8. Return `RenderResult` with HTML, collected response bodies, canvas data
   URIs, and a `ReadinessSnapshot`.

The same contract is implemented by both backends. Protocol-specific behavior
belongs in the backend; callers should use `BrowserCommonOptions` and the
typed result instead of reconstructing readiness from logs.

## Readiness and diagnostics

Readiness is stable when finite work is empty and the page has reached the
required consecutive stable animation frames. Otherwise capture ends at the
bounded deadline and records `ReadinessReason::Deadline` (or a more specific
reason when available). A recorded snapshot includes pending application
work, network and target inventories, lazy-load strategies, stylesheet order
and readability, hidden-content samples and bounds, layout shifts, and visual
stability results.

`ReadinessSnapshot::recompute_reason()` and
`decision_matches_recorded_reason()` let a trace consumer audit the logical
decision without rerunning page JavaScript. Enable a backend debug trace when
investigating a page that captures inconsistently; compare the termination
reason, pending work, active network inventory, stylesheet diagnostics, and
visual/layout stability before changing timeouts.

## JavaScript-free consumers

shadowdriver's finalization makes the browser snapshot internally coherent,
but it does not implement a site's interactive behavior. A consumer that
removes JavaScript must apply its own offline policy: preserve content-bearing
visible state, normalize runtime-only component geometry, and keep dialogs,
drawers, menus, cookie prompts, and other intentionally closed overlays closed.
The policy should be narrow, reported as diagnostics, and kept in the
consumer rather than embedded as site-specific rules in shadowdriver.

## Reliability

One managed browser process is shared by the pool, while each render uses an
isolated tab/target and a semaphore bounds concurrency. Connection mutexes are
held only while checking or replacing a connection; they are never held across
an await. If a protocol connection dies, the pool reconnects to the same
browser process before relaunching and cleans up orphaned page targets.

Firefox response-body drains are globally serialized because they share one
BiDi connection. Chromium and Firefox both use split WebSocket read/write
tasks so a canceled read cannot corrupt the next protocol frame. Every
protocol command has a timeout.
