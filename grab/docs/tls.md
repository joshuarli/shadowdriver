# TLS and direct HTTP

The direct HTTP transport in `src/http.rs` serves asset fallback requests, robots.txt, and sitemaps. Page content is rendered by Chromium and does not use this transport.

HTTPS uses `rustls` with the Graviola provider and certificate roots from the platform trust store. It accepts TLS 1.2 or 1.3 and advertises ALPN as `h2` then HTTP/1.1. The client ignores proxy environment variables and does not follow redirects by itself.

The request uses `Accept-Encoding: identity` so reported content lengths and size limits describe the response bytes being stored. The per-request timeout applies to socket operations; the caller also imposes a whole-fetch deadline.

Sitemap responses are limited to 50 MiB and robots.txt responses to 500 KiB. The transport checks Content-Length and stops streamed reads before retaining a chunk that exceeds the limit, then closes the response. Oversized responses carry resource, URL, limit, and received-byte fields; the crawl logs a warning. Sitemap discovery follows its existing failed-fetch retry path, while unavailable robots policy keeps its existing permissive behavior.

Robots discovery probes HTTPS first, including for HTTP seeds, and falls back to HTTP if that probe fails. `--http-only` disables the HTTPS probe. A redirect is followed up to five times, including to another host such as `www`, so the policy is the one the site serves.
