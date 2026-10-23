# Helium browser investigation

These measurements came from the older Python Grab implementation through 2026-09-20. Treat them as historical evidence.
This TypeScript implementation has not been verified with an equivalent complete Helium crawl.

The current CLI preserves browser-owned extensions when it detects Helium and uBlock is enabled. This prevents Grab from injecting a second uBlock copy.
See [extension selection](src/cli.ts) and [Chromium startup](../ts/src/browser.ts).
This change did not resolve the page rate limiting described below.

## Findings

The tests used shopstoriedobjects.com. Chromium completed a crawl of 1,022 pages and 2,427 assets without sustained 429 responses from the page origin.
Helium still encountered sustained 429 responses after duplicate uBlock injection was removed.

| Browser and settings | Result |
|---|---|
| Chromium, 4 workers and 4 browser pages | 1,022 pages and 2,427 assets. Three page errors and ten asset errors. No sustained page-origin rate limiting. |
| Helium, 4 workers and 4 browser pages, duplicate uBlock | Stopped after 148 pages and 947 assets. Backoff grew from 10 to 80 seconds. |
| Helium with native extensions, 4 browser pages | Rate limiting began after about 100 seconds. The run stopped after about 10 pages. |
| Helium with native extensions, 1 browser page, 10-page limit | Completed 9 pages and 93 assets without a page-origin 429. |
| Helium with native extensions, 2 browser pages, 12-page limit | Completed 11 pages and 94 assets without a page-origin 429. A longer run at this setting later hit the limiter. |
| Helium with 4 workers and 2 browser pages | Eventually hit repeated 429 responses and stopped after 9 pages. |
| Helium with 1 browser page, 30-page limit | Recorded 51 rate-limit events. The first arrived while no page was in flight. |

The short runs do not show that serial navigation is a reliable workaround for a complete crawl.
A clean rate of 20 seconds per page would make a 1,000-page crawl take several hours.
The longer serial run still hit the limiter.

The browser versions differed.
Chromium reported Chrome 150.0.7871.46 with V8 15.0.
Helium reported Chrome 153.0.8010.52 with V8 15.3.
Both runs recorded the same launch-policy hash and uBlock content hash.
The comparison did not use the same browser build.

## Controls that did not isolate the cause

- Disabling HeliumNoise, HeliumNoiseCpuCores, canvas, audio, CPU noise, ReduceAcceptLanguage, or TLSTrustAnchorIDs did not prevent sustained throttling.
- Disabling background and component network activity did not prevent throttling.
- Disabling Grab's stealth preload, uBlock, QUIC, or changing the User-Agent did not produce a durable clean run.
- Disabling HTTP/2 avoided 429s in one six-page diagnostic, but pages took about 30 seconds each and the run did not finalize. That result does not establish a usable fix.

Helium's TLS ClientHello included Trust Anchor IDs. Stock Chromium at the same Chromium 153 revision did too.
Disabling that feature still throttled Helium.
Helium's ReduceAcceptLanguage setting changed HTTP/2 header order.
Disabling it restored Chromium-like order but did not stop throttling.

The official macOS release build was checked for a special proxy, request relay, or network launch configuration.
None was found.
The evidence points to an unresolved interaction between the Helium build or its request pattern and the site's edge policy.
It does not identify a safe code-level fix.

## Extension evidence

The final native-extension Helium run recorded no configured external extensions and one observed extension ID, `blockjmkbacgjkknlgpkjjiijinjdanf`. Helium still logged a `managed_storage.json` warning for its own uBlock extension. That warning did not mean Grab had injected a duplicate.

The current CLI enables native extension preservation for a detected Helium binary when uBlock is enabled. `--no-ublock` disables that behavior. `--preserve-native-extensions` enables it explicitly for other browser binaries.

## Follow-up evidence

Use fresh output and browser profiles for each comparison.
Compare one blocked route and one successful route in Helium and ordinary Chrome on the same network.
Record request and response headers, CloudFront request IDs, protocol, connection identity, browser version, User-Agent, client hints, Accept-Language, and request timing.

If ordinary Chrome receives the same denial, investigate route, IP, or site policy with the site operator.
Browser fingerprint changes would not resolve an IP allow list or route restriction.

## References

- [Helium build flags](https://raw.githubusercontent.com/imputnet/helium/main/flags.gn)
- [Helium network patches](https://github.com/imputnet/helium/tree/main/patches/helium/core/network)
- [Helium macOS release build](https://github.com/imputnet/helium-macos)
