# CloudFront access-denied investigation

The cause of these denials remains unknown. The run below used the older Python Grab implementation on 2026-10-01.
The current TypeScript implementation classifies CloudFront's generated access-denied HTML as blocked.
It matches combined 403, request-blocked, and CloudFront markers in the first 2,048 bytes.
It records a rejected capture attempt and does not publish the page as site content.
See [the classifier](src/page/classify.ts), [the page worker](src/cloner.ts), and [the classification tests](tests/page_classify_parity_test.ts).

## Evidence from analoguelife.com

The crawl took about 29 minutes and recorded 303 page attempts.
Ten pages were captured successfully; 293 received CloudFront access-denied pages.
Of 322 asset attempts, 319 succeeded and 3 returned HTTP 404.
The run recorded no 429 responses.
A search of saved HTML found no CloudFront error pages.

The browser rendered some Japanese landing and product pages and English artist pages.
Most discovered artist, brand, and product pages received denials.
The run was not blocked on every route, but it does not identify why CloudFront denied individual requests.
Grab used its default stealth preload and headless mode.

The generated error page does not reveal the WAF rule.
AWS examples produce the same template for an empty User-Agent rule and an IP allow-list denial.
Another AWS example returns 403 for a rate-limit rule.
These examples describe possible causes. They do not identify the rule for analoguelife.com.

These AWS examples provide context:

- [AWS secure static site examples](https://github.com/aws-samples/secure-static-site)
- [AWS rate-limit example](https://github.com/aws-samples/fast-secure-ecommerce-demo)

The same run found an unrelated integrity-audit issue.
A valid WOFF2 Google Fonts file had a manifest content type of `text/html`.
The audit failed while decoding it as UTF-8.
This came from the older implementation and has not been checked against the current TypeScript implementation.

## Evidence needed to identify the cause

Current `capture_attempts` rows retain the final URL, HTTP status, and classifier.
They have no response-header or CloudFront request-ID fields.
Capture those values for a known denied route and a known successful route.

Compare both routes in ordinary interactive Chrome and Grab on the same network.
Keep the URLs and timing comparable.
If only Grab is denied, compare headful and headless runs.
Check User-Agent, client hints, Accept-Language, platform, timezone, and graphics signals.
Consider a browser build change only if a controlled comparison ties a browser-native difference to the denial.

If ordinary Chrome receives the same denial, ask the site operator about its route or edge policy.
The generated page alone cannot distinguish a WAF rule, IP restriction, or rate limit.
