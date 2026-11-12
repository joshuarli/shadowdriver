# Asset capture and finalization

Page rendering collects responses from Chromium's network layer. The asset worker writes a collected response when available and uses the direct HTTP downloader for assets the browser did not capture. CSS is rewritten so its referenced resources also point into the mirror.

`--max-asset-mb` limits direct HTTP downloads and browser-collected bodies, including srcset fallbacks. Asset and finalization writes stay beneath the mirror root, reject symlinked path components, and publish staged files atomically.

## Authenticated fallback

The normal fast path remains unchanged: reuse bodies collected from Chromium,
then fetch missing assets over HTTP. When `--cookies` or `--interactive` is
specified, the HTTP downloader also sends matching cookies for the exact seed
host, using a short-lived Chromium snapshot. Cookies for third-party/CDN hosts
and partitioned cookies are never copied to the HTTP client. The snapshot is
refreshed periodically and never persisted or logged.

This is an authentication consistency improvement, not a replacement for the
Chromium network stack: a site can still reject HTTP fallback because of TLS
fingerprints, Cloudflare clearance binding, or other browser signals. The
captured CDP responses remain the preferred source for those assets.

## Tracking-pixel filters

Three checks can prevent a tracking image from being fetched:

- The HTML rewriter drops an image source when the image is 1×1, hidden, aria-hidden, styled with `display:none` or `visibility:hidden`, has the `wpstats` ID, or points to a hostname with a `pixel` component.
- The asset URL policy also skips hostnames with a `pixel` component, even when the reference came from CSS or another non-image element.
- `--min-asset-bytes N` asks the HTTP fallback downloader to issue a cached HEAD probe and skip a response whose content length is below N. The default is 0 (off). A browser-cache hit bypasses this probe; missing content length or a failed probe does not block the GET.

These are independent filters: a small byte threshold is the fallback catch-all, while markup and host checks avoid the request entirely.

## WebP and integrity report

After page work, asset work, and retries drain, finalization examines referenced manifest assets. It can convert safe JPEG and PNG files to WebP only when the result is smaller. Corrupt, animated, orientation-sensitive, or otherwise unsafe inputs remain unchanged. Bytes already encoded as WebP are never re-encoded.

The finalizer publishes the new file before rewriting exact local references in HTML and CSS. It then records the final path and content metadata in the manifest and writes `_grab/diagnostics/integrity.json`. The report lists missing local targets and remote resource dependencies; external navigation links are counted separately.

Recovery currently infers an interrupted conversion from a referenced WebP
with the same basename. That can mistake an independent asset for a conversion,
delete the original image, and record the wrong bytes for its URL (SHD-20).
Python page completion can also omit manifest entries, excluding those pages
from this audit (SHD-22). Both defects are tracked in [TODO.md](../../TODO.md);
a clean report does not rule them out.

Finalization is deliberately narrow. It does not minify HTML, translate content, optimize arbitrary CSS or fonts, remove page elements, or run as a general postprocessor.
