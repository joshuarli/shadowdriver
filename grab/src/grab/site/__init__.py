"""Statically compiled site and platform policy contracts.

Port of ``src/site/mod.rs``. This package deliberately describes policy only.
Crawl engines remain the owners of browser, scheduler, filesystem, and
persistence operations, and there is no dynamic plugin loading: a policy
contribution is a typed, side-effect-free patch, never code that runs with a
browser connection or a database handle.

* `grab.site.policy` — composition, precedence, and the stable hashes.
* `grab.site.registry` — `resolve_for_page`, `contributors_json`, detection.
* `grab.site.platform` — evidence-only Shopify/Substack detection.
* `grab.site.overrides` — exact-host overrides, empty until fixture-backed.
"""

from __future__ import annotations
