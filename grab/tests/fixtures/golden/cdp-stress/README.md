# CDP concurrency stress fixture

`index.html` creates 128 query-distinct page links in Chromium. `page.html`
renders its identity in JavaScript, requests two query-distinct copies of the
single SVG payload, and parser-blocks on a fixture-only per-page subdomain so
a 32/64 worker crawl has real tab overlap without per-origin socket
serialization. The source page intentionally does not contain its rendered
page marker.
