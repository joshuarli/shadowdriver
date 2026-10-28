"""Generic rendered-page decisions.

Port of ``src/page/mod.rs``. This package owns interpretation of a rendered
document: WAF challenges, CloudFront access-denied pages, browser error pages,
rate limits, soft-404s, and minimum content. The crawl scheduler decides
retries and queue actions from these typed decisions; classifiers themselves
have no queue, browser, filesystem, or database access.

See `grab.page.classify` for the classifiers and `PageDisposition`.
"""

from __future__ import annotations
