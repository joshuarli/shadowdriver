# Browser-side capture scripts

shadowdriver owns the browser-side render scripts. Their TypeScript sources are in [shadowdriver/js/src](https://github.com/joshuarli/shadowdriver/tree/main/js/src); the Rust crate includes the generated JavaScript at build time.

## Render phases

1. Document-start scripts adjust lazy-load behavior and install the configured stealth hooks.
2. The renderer waits for DOM mutations to settle. `--scroll` can scroll the page and settle again.
3. Asset preloading forces selected srcset, lazy-image, and CSS references through Chromium's network stack so grab can collect their responses.
4. Before capture, fixups preserve form values and video posters, simplify picture elements, rasterize canvases, and serialize open shadow roots.
5. The renderer extracts the settled HTML and canvas data. grab then performs its JavaScript-free rewrite and sanitization.

`--no-stealth` disables the Chromium stealth preload. `--no-scroll` skips auto-scrolling. grab's offline reveal and carousel hook is a separate generic mirror policy owned by grab; see [static site policy](site-policy.md).
