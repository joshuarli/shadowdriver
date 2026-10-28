# Asset capture and finalization

Page rendering collects responses from Chromium's network layer. The asset worker writes a collected response when available and uses the direct HTTP downloader for assets the browser did not capture. CSS is rewritten so its referenced resources also point into the mirror.

`--max-asset-mb` limits direct HTTP downloads and browser-collected bodies, including srcset fallbacks. Asset and finalization writes stay beneath the mirror root, reject symlinked path components, and publish staged files atomically.

## Tracking-pixel filters

Three checks can prevent a tracking image from being fetched:

- The HTML rewriter drops an image source when the image is 1×1, hidden, aria-hidden, styled with `display:none` or `visibility:hidden`, has the `wpstats` ID, or points to a hostname with a `pixel` component.
- The asset URL policy also skips hostnames with a `pixel` component, even when the reference came from CSS or another non-image element.
- `--min-asset-bytes N` asks the HTTP fallback downloader to issue a cached HEAD probe and skip a response whose content length is below N. The default is 0 (off). A browser-cache hit bypasses this probe; missing content length or a failed probe does not block the GET.

These are independent filters: a small byte threshold is the fallback catch-all, while markup and host checks avoid the request entirely.

## WebP and integrity report

After page work, asset work, and retries drain, finalization examines referenced manifest assets. It can convert safe JPEG and PNG files to WebP only when the result is smaller. Corrupt, animated, orientation-sensitive, or otherwise unsafe inputs remain unchanged. Bytes already encoded as WebP are never re-encoded.

The finalizer publishes the new file before rewriting exact local references in HTML and CSS. It then records the final path and content metadata in the manifest and writes `_grab/diagnostics/integrity.json`. The report lists missing local targets and remote resource dependencies; external navigation links are counted separately.

Finalization is deliberately narrow. It does not minify HTML, translate content, optimize arbitrary CSS or fonts, remove page elements, or run as a general postprocessor.
