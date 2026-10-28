# Helium investigation handoff

> Superseded handoff. This records Helium experiments through 2026-09-20; measurements and repository-state notes below are historical. See [current Chromium behavior](docs/chromium.md) and [current CLI behavior](docs/cli.md).

## Problem statement

`grab` can crawl `https://shopstoriedobjects.com` concurrently with
Chromium, but the same crawl becomes severely throttled when the browser
binary is `/Applications/Helium.app/Contents/MacOS/Helium`. The throttling is
browser-navigation specific: Helium receives sustained origin HTTP 429s when
multiple browser tabs navigate concurrently, while Chromium completed the
large crawl with the same grab worker model.

The immediate goal for the next coding agent is to determine why Helium's
concurrent navigation pattern is treated differently, and either make
Helium work at the intended concurrency or establish a principled, tested
browser-specific limit. Do not assume that the remaining problem is stale
profile state or uBlock; those hypotheses have already been tested.

## Current conclusion

There were two separate issues:

1. Helium ships a browser-owned uBlock Origin extension. `grab` previously
   injected its own unpacked uBlock copy as well, producing duplicate
   extension state and a Helium `managed_storage.json` warning.
2. After duplicate injection was removed, Helium still triggered sustained
   page-origin throttling at two or four concurrent browser pages. A fresh
   Helium profile with one browser page completed cleanly. This remaining
   behavior is probably related to browser/build/network fingerprinting or
   request scheduling, not extension duplication.

Short, fresh Helium runs can still look healthy, but serial navigation is not
a proven full-crawl workaround. A later 30-page serial run received 51
page-origin rate-limit events, with the first event while no page was in
flight. The conservative operational workaround is therefore to keep Helium
crawls bounded with `--max-pages` and/or `--max-runtime`, and to treat
`--browser-pages 1` as a lower-risk experiment rather than a guarantee.

For a short bounded run, use:

```sh
.venv/bin/grab \
  --binary /Applications/Helium.app/Contents/MacOS/Helium \
  --jobs 4 \
  --browser-pages 1 \
  --max-pages 20 \
  --max-runtime 300 \
  --asset-workers 16 \
  --out /tmp/grab-shopstoried-helium \
  https://shopstoriedobjects.com
```

This keeps four page workers and sixteen asset workers, but admits only one
browser navigation at a time. Do not silently override an explicit
`--browser-pages` value without a deliberate contract change and tests. No
full Helium crawl was attempted after the newer evidence because the
browser-origin interaction is not understood well enough to make one
high-confidence.

## Follow-up investigation (2026-09-20)

The investigation was extended with isolated profiles, output trees, and
shadowdriver caches. The origin-safe bounded matrix was clean at eight-page
limits (seven captured pages each) for Chromium at one and two browser pages
and Helium at one and two browser pages. Longer fresh Helium runs then
reproduced the same cumulative failure, so the short matrix does not establish
equivalence.

The following targeted controls did not remove the failure:

| Control | Result |
|---|---|
| `--disable-features=HeliumNoise` | First 429 at about +107 s; rate-limit retries followed. |
| `--disable-features=HeliumNoiseCpuCores` | Rate-limit retries followed. |
| Helium canvas/audio/CPU noise, `ReduceAcceptLanguage`, and `TLSTrustAnchorIDs` all disabled | 14 pages visited and 12 rate-limit log entries before interruption; first at about +102 s. |
| Background/component-network suppression flags | Five rate-limit entries; first at about +100 s. |
| `--no-stealth` | 11 pages completed before the 220 s bound; first 429 at about +96.6 s. |
| `--disable-http2` | No 429 in the six-page diagnostic, but pages took about 30 s each and the run did not finalize; not a viable fix. |

The wire and browser evidence narrows the cause without identifying a safe
fix:

- Helium 153's TLS ClientHello includes Trust Anchor IDs (`0xCA34`), but
  stock Chromium for the same Chromium 153 revision includes it too; disabling
  `TLSTrustAnchorIDs` still throttled Helium.
- Helium enables `ReduceAcceptLanguage`, changing HTTP/2 header order;
  disabling it restores the Chromium-like order locally, but the bounded
  crawl still throttled.
- Helium's built-in canvas/audio/hardware noise changes browser-visible
  values; disabling those features, or disabling shadowdriver's stealth
  preload, still throttled.
- Removing uBlock, suppressing background/component activity, changing the
  UA, serializing navigation, and disabling QUIC did not produce a durable
  clean run.

The official macOS release build was also checked. It is an official Chromium
build with the normal Helium source and platform GN arguments; no release-only
proxy, request relay, or special network launch configuration was found. The
remaining difference is therefore most consistent with an interaction between
the Helium-compiled browser and the site's edge/WAF, or an unobserved browser
transport behavior. `grab` does not currently have evidence for a principled
code-level fix, so no speculative Helium-only launch flag or silent concurrency
downgrade was added.

Source references: [Helium build flags](https://raw.githubusercontent.com/imputnet/helium/main/flags.gn),
[Helium network patches](https://github.com/imputnet/helium/tree/main/patches/helium/core/network),
and the [macOS release build](https://github.com/imputnet/helium-macos).

## Repositories and current investigation changes

The investigation spans both repositories:

- `grab`: `/Users/developer/d/grab`
- `shadowdriver`: `/Users/developer/d/shadowdriver`

The following changes belong to this investigation and are present in the
current worktrees. The worktrees were clean before the follow-up, and the only
new change from this pass is this evidence update in `grab/HELIUM.md`:

### grab

- `src/grab/coordinator.py`
  - detects the standard Helium executable;
  - automatically preserves browser-owned extensions for Helium when uBlock
    is enabled;
  - passes `keep_browser_extensions` to shadowdriver;
  - honors `--profile-root`.
- `src/grab/cli.py`
  - exposes `--profile-root` and `--preserve-native-extensions`.
- `tests/test_coordinator.py` and `tests/test_config.py`
  - cover Helium detection, native-extension selection, and CLI parsing.
- `docs/chromium.md` and `docs/cli.md`
  - document native-extension mode.
- `Makefile`
  - includes the scoped browser-state cleanup target added during the crawl
    investigation.

### shadowdriver

- `src/chromium.rs`
  - adds `ChromiumStartupOptions::keep_browser_extensions`;
  - avoids injecting bundled uBlock and avoids extension-disabling launch
    flags in native-extension mode.
- `py/src/lib.rs` and `py/python/shadowdriver/_native.pyi`
  - expose the option through the Python binding.
- `py/tests/test_package.py`, `py/tests/test_pool.py`, and Rust tests
  - cover the new option.

The rebuilt shadowdriver wheel is installed into grab's environment. If
shadowdriver source changes, rebuild it from `/Users/developer/d/shadowdriver`
with its existing `make build-py` workflow before testing grab.

## Evidence already collected

All experiments used fresh, isolated output directories and browser profiles
unless stated otherwise. Earlier shared profiles and `/tmp` state were
purged before the serial comparison.

| Browser/configuration | Result |
| --- | --- |
| Chromium, `--jobs 4 --browser-pages 4` | Completed 1,022 pages and 2,427 assets. There were 3 page errors and 10 asset errors, but no sustained `page origin rate limited` events. It did log isolated 429/retry activity. |
| Original Helium, `--jobs 4 --browser-pages 4`, duplicate injected uBlock | Stopped after 148 pages and 947 assets; repeated page-origin backoff escalated from 10s to 20s, 40s, and 80s. |
| Fixed Helium native-extension mode, `--browser-pages 4` | Still hit page-origin throttling after roughly 100 seconds; stopped after about 10 pages. |
| Fixed Helium with explicit Chrome/153 desktop UA, `--browser-pages 4` | Still hit origin 429s; stopped after 14 pages. |
| Helium with `--no-ublock`, `--browser-pages 4` | Still hit origin 429s; stopped after 8 pages. uBlock is therefore not the primary cause. |
| Fixed Helium, `--jobs 1 --browser-pages 1`, max 10 pages | Completed 9 pages and 93 assets with 0 page-origin 429s. |
| Fixed Helium, `--jobs 2 --browser-pages 2`, max 12 pages | Completed 11 pages and 94 assets with 0 page-origin 429s in the bounded run. A longer two-page run eventually hit the limiter. |
| Fixed Helium, `--jobs 4 --browser-pages 2` | Eventually hit repeated page-origin 429s; stopped after 9 pages. |

The full Chromium run took roughly two hours. Helium's clean serial rate was
about 20 seconds per page, so a full ~1,000-page Helium run at one browser
page would take several hours. No claim of a completed full Helium mirror has
been made after the native-extension fix.

## Browser identity and extension evidence

The browser provenance recorded for the problematic runs showed:

- Chromium: `Chrome/150.0.7871.46`, raw headless UA `HeadlessChrome/150`, V8
  15.0.
- Helium: `Chrome/153.0.8010.52`, raw headless UA `HeadlessChrome/153`, V8
  15.3.
- Both used the same launch-policy hash and the same uBlock content hash.

In the final native-extension Helium run, the state database reported:

- browser product: `Chrome/153.0.8010.52`;
- no configured external extension rows;
- exactly one observed extension ID:
  `blockjmkbacgjkknlgpkjjiijinjdanf`.

Helium still writes a `managed_storage.json` warning in its own
`chromium.log`. This is the browser's native uBlock extension and remains
even when grab does not inject a second copy. It is not evidence that grab's
duplicate extension path is still active.

Useful verification query:

```sh
sqlite3 /path/to/site/_grab/state.db <<'SQL'
SELECT product, revision FROM browser_sessions;
SELECT name, version, enabled FROM browser_extensions;
SELECT extension_id FROM browser_observed_extension_ids;
SQL
```

## Reproduction protocol

Use a new output directory, profile directory, and shadowdriver cache for
each matrix cell. This avoids resume state, cookies, service workers, and
browser cache contaminating the comparison.

```sh
run_root=$(mktemp -d /tmp/grab-helium-run.XXXXXX)
profile_root=$(mktemp -d /tmp/grab-helium-profile.XXXXXX)
driver_cache=$(mktemp -d /tmp/shadowdriver-helium.XXXXXX)

SHADOWDRIVER_CACHE_DIR="$driver_cache" \
  .venv/bin/grab \
  --out "$run_root/out" \
  --profile-root "$profile_root" \
  --jobs 4 \
  --browser-pages 1 \
  --asset-workers 16 \
  --max-pages 20 \
  --binary /Applications/Helium.app/Contents/MacOS/Helium \
  --log-level info \
  https://shopstoriedobjects.com
```

Repeat with `--browser-pages 2` and `--browser-pages 4`. For Chromium,
replace the binary with:

```text
/Applications/Chromium.app/Contents/MacOS/Chromium
```

Keep `--jobs`, `--asset-workers`, max pages, timeout, profile freshness, and
output isolation identical. Do not use `--resume` for a comparison cell.

For a UA control, use the same explicit desktop UA in both runs and record
both the browser-visible values and network request headers. Changing only
the UA did not eliminate Helium throttling in the original experiment.

## What to measure

For every run, record:

1. The first timestamp of `page origin rate limited`.
2. Number of those events, maximum backoff, and the number of pages completed
   before the first event.
3. Page and asset totals from `grab status`.
4. HTTP status, final URL, request method, cookies, and selected headers for
   the page navigations that receive 429.
5. Browser product, revision, user-agent, user-agent client hints, V8
   version, launch-policy hash, and extension provenance.
6. Browser target count and active-tab count from `_grab/chromium.log`.
7. Whether 429s occur on the HTML navigation, browser subresources, or only
   HTTP fallback asset requests.

Start with the authoritative crawl state:

```sh
.venv/bin/grab status /path/to/site
```

Then inspect the latest invocation, not the entire append-only log:

```sh
rg -n 'page origin rate limited|HTTP 429|rate limit|render error' \
  /path/to/site/_grab/grab.log
```

The capture manifest is the right source for URL-level failure evidence:

```sh
sqlite3 /path/to/site/_grab/state.db <<'SQL'
SELECT kind, status, http_status, failure_kind, COUNT(*)
FROM capture_manifest
GROUP BY kind, status, http_status, failure_kind
ORDER BY COUNT(*) DESC;
SQL
```

## Leading hypotheses

Rank these with evidence rather than changing several launch variables at
once:

1. Helium's Chromium build or network stack presents a different browser
   fingerprint or connection pattern to the site's CDN/WAF. The build is
   materially newer than the Chromium build used in the successful crawl.
2. Helium's page-navigation timing, connection reuse, HTTP/2 or HTTP/3
   behavior, or CDP attach/render sequence differs enough that concurrent
   tabs look like abusive traffic.
3. Native Helium browser services or extension background traffic alter the
   request pattern. This is not the leading explanation because the
   `--no-ublock` control also throttled, but it should be measured rather
   than assumed away.
4. The origin has temporary IP/session-level state from the preceding test
   series. Fresh local profiles do not create a fresh public IP, so a clean
   profile alone cannot rule this out.
5. Client hints or other browser properties are inconsistent with the UA
   string. The explicit desktop UA test changed the obvious UA value but did
   not necessarily make `navigator.userAgentData` or `Sec-CH-UA` match.

## Optional future experiments

The high-value local controls below have now been run. These are the remaining
external-state experiments, not prerequisites for the current grab change:

### 1. Capture the exact navigation request comparison

Instrument or extend the existing CDP network diagnostics to capture, for
Chromium and Helium, the first document request and the first 429 request:

- URL and redirect chain;
- request and response headers, especially cookies, `User-Agent`,
  `Sec-CH-UA*`, `Accept`, `Accept-Language`, `Referer`, and cache headers;
- protocol and connection identifiers when available;
- request start, response, and completion timestamps;
- whether the request came from a page navigation or a subresource.

Compare one-page and two-page runs. The important question is whether the
second Helium tab changes headers or merely changes request timing.

### 2. Compare browser-visible fingerprint values

On the same site and same profile policy, record:

```js
({
  userAgent: navigator.userAgent,
  platform: navigator.platform,
  language: navigator.language,
  webdriver: navigator.webdriver,
  userAgentData: navigator.userAgentData && {
    brands: navigator.userAgentData.brands,
    mobile: navigator.userAgentData.mobile,
    platform: navigator.userAgentData.platform,
  },
})
```

Do this before and after the first concurrent navigation. Do not infer
client-hint equivalence from the legacy UA string alone.

### 3. Diff effective launch arguments

Compare the recorded launch policy and actual process arguments. Native
extension mode intentionally differs from clean Chromium mode by preserving
browser extensions and not adding these clean-profile suppressions:

- `--disable-background-networking`
- `--disable-component-extensions-with-background-pages`
- `--disable-component-update`
- `--disable-extensions`

Test these flags individually where compatible with Helium's native uBlock.
Do not reintroduce `--disable-extensions` while claiming native uBlock is
enabled. A useful result would identify one flag whose removal or presence
changes the 429 threshold.

### 4. Sweep concurrency with bounded fresh runs

Run `browser-pages` at 1, 2, and 4 with max pages 20, then repeat the
successful level for 50 pages. Plot pages completed before the first 429 and
the time between document requests. This separates an immediate concurrency
threshold from a cumulative session/IP limiter.

### 5. Separate public-IP state from browser state

If possible, repeat the smallest 1/2/4-page matrix from an independent network
egress or after a sufficient cooldown. This is the only way to distinguish a
Helium-specific fingerprint from a temporarily penalized public IP without
server-side visibility.

### 6. Check whether adaptive admission is warranted

`src/grab/admission.py` already owns browser admission and the site circuit
breaker. If evidence shows that the same origin consistently rejects Helium
concurrency, consider a typed, observable browser/site admission policy rather
than a silent global downgrade. Any adaptation must:

- record why concurrency changed;
- preserve an explicit operator limit as an upper bound;
- avoid changing Chromium behavior;
- have deterministic tests for recovery and backoff;
- report the effective concurrency in status/log output.

## Acceptance criteria

The investigation is complete when one of these outcomes is demonstrated:

1. Helium runs at the intended concurrent browser-page count for at least a
   meaningful bounded crawl without sustained page-origin 429s, with the
   responsible launch/network difference identified; or
2. The origin/browser interaction is proven to require serial Helium
   navigation, and grab implements or documents an explicit, observable
   policy for that limit without silently overriding user configuration.

In either case, native uBlock must remain enabled exactly once when Helium
uses its default settings, Chromium's existing behavior must remain intact,
and focused Rust/Python/grab tests must pass.

The current evidence does not satisfy either implementation outcome: it does
not prove that serial Helium navigation remains healthy over a full crawl, and
no browser/build difference has been isolated strongly enough to change
shadowdriver or grab. The follow-up therefore closes the investigation with a
documented unresolved browser-origin interaction, bounded-run guidance, and no
speculative code change.

## Constraints for the next agent

- Do not discard the existing uncommitted changes in either repository.
- Do not use formatters, linters, or pre-commit hooks; the project owner runs
  those independently.
- Do not treat the Helium `managed_storage.json` warning as proof of a grab
  duplicate after native-extension mode is active; verify extension IDs in
  `state.db`.
- Do not use a resumed crawl as a browser comparison. Resume state is
  authoritative and skips already visited pages.
- Keep all experimental output and profiles outside the repositories.
- Do not claim equivalency from page counts alone; compare manifest URLs,
  final paths, content hashes, failures, browser provenance, and integrity
  diagnostics.
