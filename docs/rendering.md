# Rendering and capture contract

shadowdriver renders a page in a real Chromium tab and returns a
final HTML snapshot together with browser-collected responses and readiness
diagnostics. It is a bounded capture of the browser state; there is no
general browser signal that proves an arbitrary site is finished. Timers,
randomness, user input, live data, authentication, service workers, and
external state can continue changing a page indefinitely.

Coupled CDP network events are reduced in their wire order, and Rust
response-body work has a bounded per-tab backlog. Rust fails the render when
the connection dies or its body drain expires. Individual body-read failures,
invalid body payloads, and full body-work backlogs can omit responses without
failing the render. A
successful render therefore does not guarantee a complete response list.

The Rust and Python results name what was dropped. `RenderDiagnostics` carries
`body_omissions`, each with the URL, resource type, a `BodyOmissionReason`
(`read_failed`, `invalid_payload`, or `backlog_saturated`) and bounded detail
text, plus `total_body_omission_count` and `body_omissions_truncated`. The list
holds at most 256 entries; the total keeps counting past it. It is empty when
`collect_assets` is off. An omitted URL can still appear in
`collected_responses` when a later request for the same URL was read, so the
list is evidence of attempts that failed, not a list of missing resources.
Responses that finish with no matching `responseReceived` event cannot be
attributed to a URL and are counted only in logs. The engine does not decide
whether an omission matters: required-resource preservation is the consumer's
judgment after its own fallback, as in [Grab's evidence](../grab/docs/evidence.md#required-resources).
Callers must report omissions themselves.

## Render phases

Each render installs document-start instrumentation before page scripts run,
then follows this sequence:

1. Navigate and wait for the document-ready condition.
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
   URIs, a `ReadinessSnapshot`, and bounded render diagnostics.

A page can replace its own document (a refresh, a client redirect) while a
render step is in flight. Chromium then fails the awaited scroll or preload
evaluation with `-32000 Inspected target navigated or closed`. Those two steps
wait for the replacement document to finish loading and run once more against
it; a second failure, a closed target, or a replacement that never finishes
loading fails the render as before. The render then captures the document the
page ended on: `final_url` names it, while `document_metadata` still describes
the response the render navigated to. The earlier lazy-load and settle phases
are not repeated for the replacement document.

Callers should use `BrowserCommonOptions` and the typed result instead of
reconstructing readiness from logs.

## Browser identity mode

`BrowserCommonOptions.identity_mode` defaults to `BrowserIdentityMode::Emulated`.
Emulated mode applies the configured user agent, locale, timezone, and stealth
script to page and attached targets.

Set `BrowserIdentityMode::BrowserNative` when Chromium owns browser identity.
Shadowdriver then omits UA and platform, locale, timezone, and stealth-script
overrides on those targets. BrowserNative takes precedence over the configured
identity fields and legacy `stealth` option. The capture viewport and
document-start capture scripts still apply.

Managed macOS launches pass `--use-mock-keychain`, which selects Chromium's
fake Keychain provider. BrowserNative launches keep this flag and omit
`--disable-gpu`, `--disable-blink-features=AutomationControlled`, and
`--allow-running-insecure-content`. Other platforms keep the existing launch
flags. `ChromiumSessionOptions.no_sandbox` defaults to false. Set it to pass
`--no-sandbox` on a Rust crawler launch. The render pool and the Python API do
not expose that switch. Rust acceptance sets it from
`CHROMIUM_TEST_NO_SANDBOX=1`. A `ChromiumStartupEnvironment` must use the same mode as its pool; the
pool rejects mismatches. A pool attached through `control_url` cannot change
the external browser's launch flags.

The mode appears in `BrowserSessionProvenance` and its launch-policy hash.
BrowserNative provenance omits locale and timezone because Shadowdriver does
not send those overrides. The browser's observed user agent remains available
as `user_agent`.

Rust adds `identity_mode` to `BrowserCommonOptions`,
`ChromiumSessionOptions`, `ChromiumStartupOptions`,
`ChromiumStartupEnvironment`, `BrowserLaunchPolicy`, and
`BrowserSessionProvenance`. Downstream exhaustive struct literals must set the
new field. Use `BrowserIdentityMode::Emulated` to preserve existing behavior.

## Native compatibility and instrumentation

BrowserNative selects identity ownership. Stock headless Chromium can still
publish automation signals. `NativeCompatibilityMode::Enabled` separately
requests the opt-in macOS Chromium overlay built by the sibling chromium-build
repository. Its default is `Disabled`. Set the same value in startup options,
startup environments, and pool options. Startup verifies native behavior under
a CDP automation override. An ignored or unsupported switch fails startup.

`BrowserInstrumentation::InstrumentedCapture` remains the default. It publishes
capture state in the page world and wraps `Element.prototype.attachShadow`.
These modifications are observable even with BrowserNative identity.

`BrowserInstrumentation::Passive` omits the library's document-start capture
and stealth scripts. Use `CrawlerSession` for passive automation. `Pool` rejects
passive capture before launching a browser because its readiness, closed shadow
root capture, reveal, and serialization depend on instrumentation. Passive
`ready()` returns an error. `document_ready()` and navigation's `complete` wait
check document readiness without claiming application activity observations.
Caller-supplied preload scripts remain explicit main-world effects.

Provenance records `instrumentation` and `native_compatibility`. The launch
policy hash uses schema `shadowdriver-launch-policy-v3`. `launch_policy_verified`
is true for managed launches and managed reuse when the live executable,
full launch arguments and recorded identity mode match. Linux uses the same
arguments for both modes. Shadowdriver stores the PID and mode together
in the profile's `browser-identity` file. Close a browser started by an older
SDK before reconnecting with this version. The profile data can be reused.
Explicit external attachment leaves this value false.
In that case, headless and identity fields describe requested driver policy,
not verified external launch settings. Native compatibility requests still
require the runtime behavior check before attachment succeeds.

Persistent policy changes fail rather than silently reusing a browser with
other launch arguments. Close the warm browser explicitly before switching
launch policy. Missing or stale rendezvous metadata cannot authorize reuse or
termination of an unverified process.

The new fields in public Rust option, startup, and provenance structs require
updates to exhaustive struct literals. Existing runtime defaults remain
Emulated identity, instrumented capture, and disabled native compatibility.

## Provenance and typed render policies

`Pool` captures `BrowserSessionProvenance` once when Chromium starts and again
only if the browser process is actually replaced. A recovered CDP WebSocket to
the same process retains its generation. Every `RenderResult` carries that
small `browser_generation` reference; callers resolve the immutable snapshot
with `Pool::provenance_for_generation()` without making another CDP query.

Use `Pool::render_with(RenderRequest)` for per-page behavior. Its
`RenderPolicy` has a stable hash and named `ScriptHook`s with a phase and
failure policy. `RenderDiagnostics` records bounded hook outcomes, stage
timings, a metadata-only network inventory, and a compact visible-text/page
fingerprint. `Pool::render(url)` remains a compatibility convenience using the
pool's default policy.

`RenderPolicy::network_access` can make a replay render loopback-only: when
`block_unmatched_http` is set, Chromium aborts HTTP(S) requests outside the
explicit normalized-origin allowlist and records each as a failed network
observation. Consumers may also block an explicit HTTP(S) URL prefix while
leaving its origin otherwise permitted. `data:` and `blob:` URLs are not
network egress and remain outside that control.

Required setup failures on a live child target fail the render and attempt to
close the target. Setup errors for a target or session that has already disappeared are
ignored because it can make no further requests. Rust collects child setup
tasks and their first error before returning a render result.

For paused non-service-worker targets, setup finishes before Shadowdriver sends
the resume command. Paused service workers need a different sequence: install
any required request interception first, then queue runtime, network, and
identity setup and resume startup while awaiting that setup. Chromium can
otherwise defer the command responses until startup resumes.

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
The policy should be a narrow named `BeforeCapture` hook, reported as hook
diagnostics, and kept in the consumer rather than embedded as a shadowdriver
capture toggle or site-specific rule.

## Reliability

Render calls are bounded and use an isolated page target. The browser process,
connection, and target lifecycle are documented in `docs/architecture.md`;
this document focuses on capture semantics and readiness evidence.
