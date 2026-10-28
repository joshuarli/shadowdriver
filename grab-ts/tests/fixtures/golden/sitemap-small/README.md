# Sitemap and browser fixture

- Source site: purpose-built local fixture
- Snapshot date: 2026-08-28
- Selected source paths: `/`, `/linked-only/`, `/sitemap-only/`, and
  `/nested/article/`
- Virtual host: `sitemap.golden.localhost`
- Frozen epoch: 2026-01-01T00:00:00Z

This fixture is intentionally small enough to inspect, while exercising the
real browser pipeline: a robots-advertised sitemap index, a child URL sitemap,
browser-executed DOM mutation, stylesheet and CSS image rewriting, lazy image
handling, `srcset`, relative and absolute same-origin links, and query sorting.

All images are identical neutral-grey JPEG placeholders with distinct paths.
`neutral-grey.svg` is the checked-in source used to derive those 8×8 JPEG
files; it is not served or linked by the fixture.
There are no analytics, remote fonts, service workers, or networked APIs. The
fixture-local sitemap defines the corpus boundary: `sitemap-only/` is only in
the child sitemap; `linked-only/` and `nested/article/` are only found through
HTML links.
