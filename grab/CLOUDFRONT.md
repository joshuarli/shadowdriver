# CloudFront 403 investigation

**Status: pending.** grab recognizes CloudFront's generated access-denied page
and records it as a failed page render. `looks_like_cloudfront_block_page()` in
`src/grab/page/classify.py` identifies the 403 template; the page worker in
`src/grab/cloner.py` rejects it without saving it as site content or retrying it
as a JavaScript challenge.

## Evidence from analoguelife.com

On 2026-10-01, `uv run grab -j1 --force analoguelife.com` completed in about
29 minutes. It recorded 303 page attempts: 10 successful captures and 293
CloudFront-generated 403 rejections. Of 322 asset attempts, 319 succeeded and
3 returned HTTP 404. The run recorded no 429 responses. A search of saved HTML
found no CloudFront error pages, confirming those responses were not mirrored
as site content.

The default browser rendered some pages, including Japanese landing and product
pages and English artist pages, while most discovered artist, brand, and
product pages received 403s. This is evidence against a blanket headless browser
block, but it does not identify the rule responsible for individual denials.
The run used grab's default stealth preload and headless mode.

CloudFront's generated error page is not diagnostic by itself. AWS's
`secure-static-site` sample produces the same template from a WAF rule for an
empty User-Agent and also demonstrates IP allow-list denials. The
`fast-secure-ecommerce-demo` sample shows WAF rate-limit rules returning 403
responses. These examples establish possible causes; they do not show which
rule, if any, analoguelife.com uses.

During finalization, the integrity audit also stopped on a Google Fonts
resource: the file is valid WOFF2 data, but its manifest content type is
`text/html`, so the text audit attempted a UTF-8 decode. This is separate from
the CloudFront rejections and leaves the run without a complete integrity
report.

## Pending investigation

1. Preserve the main-document response headers and CloudFront request ID for
   both successful and rejected page attempts. The current attempt evidence
   records status and failure classification but does not identify the edge
   response or WAF action.
2. Compare one known blocked URL and one known successful URL in ordinary
   interactive Chrome on the same network. Keep the URLs, egress address, and
   request timing comparable. This separates browser-mode differences from
   rules tied to a route or network address.
3. If ordinary Chrome succeeds where grab fails, compare headless and the
   existing `--headful` mode, then check consistency among User-Agent, UA
   Client Hints, Accept-Language, platform, timezone, and graphics signals.
4. Evaluate a patched Chromium only if those comparisons show that a
   browser-internal fingerprint difference changes the result. The current
   JavaScript preload cannot change browser-native or TLS behavior. The
   `clark-browser` project documents an alpha patched Chromium fork and
   general bot-detection tests, but does not document a CloudFront-specific
   result: <https://github.com/clark-labs-inc/clark-browser>.
5. If ordinary Chrome receives the same 403, investigate site or edge policy
   with the site operator. Browser fingerprint changes would not resolve an
   IP allow list, route restriction, or rate-limit rule.

For comparison, the recent OmniRoute TLS-fingerprint discussion concerns
Cloudflare rejecting a non-browser HTTP transport, not grab's Chromium page
navigation: <https://github.com/diegosouzapw/OmniRoute/issues/12529>.

## References

- AWS WAF, User-Agent, and IP allow-list examples:
  <https://github.com/aws-samples/secure-static-site>
- AWS WAF rate-limit example:
  <https://github.com/aws-samples/fast-secure-ecommerce-demo>
