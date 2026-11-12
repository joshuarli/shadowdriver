# Interactive authentication: implementation and handoff

This feature intentionally avoids archive formats and keeps WebP conversion,
offline rewriting, and the regular crawl engine unchanged.

## Usage

```sh
grab --interactive --single https://example.com/private
# Chromium opens a headed tab. Log in, then press Enter in the terminal.
# The same pool continues rendering with the logged-in browser context.

grab --cookies cookies.json https://example.com/private
# No interaction required for sites where exported cookies work.

grab --interactive --profile-root ~/.cache/grab/private https://example.com
# Separate a sensitive site's browser profile from the default grab profile.
```

`--interactive` requires a TTY on standard input and handles multiple seeds in
order. The open tab remains alive during crawling; it is not a second browser
or a cookie export. `--control-url` is also supported if the attached browser
is headed. Treat the DevTools endpoint as an authentication credential.

The browser's normal persistent profile stores session information. As with
any browser profile, protect its directory from other users. Grab's crawl
state, diagnostics, and outputs do not intentionally record cookie values.

## Authenticated asset fallback

Previously, `--cookies` only affected Chromium; the `httpx2` asset
downloader sent no cookies. The new opt-in bridge reads Chromium cookies
lazily, refreshes the snapshot every 60 seconds, and selects a Cookie header
using host, domain, path, expiration, and Secure constraints. It operates
only on the exact seed host; external CDN hosts receive no copied cookies.
Partitioned cookies are deliberately excluded. Captured CDP asset bodies
are still used before the HTTP fallback, and the normal unauthenticated
path does not incur cookie polling overhead.

This does **not** make the separate `httpx2` TLS fingerprint identical to
Chromium. Cloudflare clearance, Turnstile, other WAF decisions, or third-party
asset permissions can still prevent fallback resources from downloading.
No challenge solving is automated. A future native-CDP resource fallback should
use Chromium's network stack and apply bounded resource sizes, correct
first-party context, and explicit error/evidence classification.

## Verification handoff (not executed in this commit)

1. Build the Rust extension and Python package: `cd grab && make build`.
2. Run offline checks: `make check`, then `make integration`. The new
   `test_auth.py` covers cookie scope, expiry, refresh, CLI, and HTTP fallback.
3. On a site requiring authentication, compare a page capture using only
   `--cookies` against `--interactive`; check `grab verify` and `_grab/diagnostics/integrity.json`.
4. Confirm the interactive tab is visibly opened and can complete login;
   confirm the crawler uses the *same Chromium PID and profile* after Enter.
5. Test a same-host protected CSS/image absent from the CDP cache. Verify
   matching session cookies reach the fallback GET and HEAD; verify unrelated
   CDN requests never receive them.
6. Test multiple seeds, EOF/no-TTY rejection, cancellation while waiting for
   Enter, remote `--control-url` attachment, and profile reuse.
7. Investigate a known Cloudflare/CloudFront failure separately. A generated
   CloudFront 403 may be a WAF rule, not an interactive challenge; no guarantee
   of success is claimed.

Known limitations: no automatic re-prompt on mid-crawl challenges, no generic
per-tab sessionStorage replication, no browser-native fallback for assets missed
by CDP, and no credential propagation to unrelated CDN hosts. The next step
should be driven by failed examples, not by introducing a login framework.
