# Storied Objects / Shopify fixture

- Source site: `https://shopstoriedobjects.com/`
- Snapshot date: 2026-08-28
- Selected source paths: `/`, four collection pages, three product pages, the
  journal index and two journal articles, and three static policy/about pages
  listed in the fixture-local sitemap
- Virtual hosts: `storied.golden.localhost` and
  `cdn.storied.golden.localhost`
- Frozen epoch: 2026-01-01T00:00:00Z

This reduced 15-page corpus captures the structural variety of the source
Shopify storefront rather than reproducing the live catalog. It keeps a large
navigation shape, collection grids and filters, artist collections, product
variants and prices, quick-shop/cart DOM, locale/currency controls, journal
content, and static policy pages. The fixture text is deliberately short and
local; it does not reproduce editorial or catalog descriptions wholesale.

Analytics, checkout/customer APIs, search backends, tracking, captcha,
third-party widgets, and automatic cart activity were removed. The local
`sitemap.xml` is the corpus boundary, and all linked URLs stay inside it.
Images use distinct Shopify-like asset paths but identical neutral-grey 8×8
JPEG placeholders derived from `neutral-grey.svg`; no original product imagery
is included.
