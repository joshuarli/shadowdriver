# Example Domain fixture

- Source site: `https://example.com/`
- Snapshot date: 2026-08-28
- Selected source paths: `/`
- Virtual host: `example.golden.localhost`
- Frozen epoch: 2026-01-01T00:00:00Z

This is the standard one-page Example Domain document, frozen into the local
origin rather than requested from the Internet. Its IANA editorial hyperlink
is intentionally retained as an inert normal link; it is not a crawl target
and does not fetch during page initialization. The fixture has no sitemap, so
the golden server returns stable local 404s for sitemap probes.

No images, scripts, analytics, tracking, or remote fonts were imported. The
fixture server injects its tiny clock prelude before this document's scripts;
`grab` removes scripts from the captured mirror, so it is not present in the
checked-in expected output.
