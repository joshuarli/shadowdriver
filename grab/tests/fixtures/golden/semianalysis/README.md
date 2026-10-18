# SemiAnalysis / Substack fixture

- Source site: `https://newsletter.semianalysis.com/`
- Snapshot date: 2026-08-28
- Selected source paths: `/`, `/archive`, `/about`, and six public `/p/...`
  article paths listed in `origin/hosts/semianalysis.golden.localhost/sitemap.xml`
- Virtual hosts: `semianalysis.golden.localhost` and
  `cdn.semianalysis.golden.localhost`
- Frozen epoch: 2026-01-01T00:00:00Z

This is a reduced regression corpus, not a claim about the production
publication's sitemap endpoint. It preserves a Substack-shaped publication
shell, archive cards, article metadata and body layout, subscribe forms as
inert DOM, responsive image structure, client-side shell initialization, and
cross-subdomain image/CSS paths.

The selected public page names were frozen from the source site on the snapshot
date. Article body copy is short fixture-local representative prose rather than
a reproduction of the publication. Analytics, tracking, comments, payments,
recommendations, remote fonts, service workers, and all external embeds were
removed. Same-site links outside this eight-page corpus are absent rather than
relying on `--max-pages`.

Every raster asset is a distinct URL carrying the same 8×8 neutral-grey JPEG
placeholder. `neutral-grey.svg` documents the conversion source; it is not
served. The fixture-local `sitemap.xml` is the intentional corpus boundary.
