"""Shopify detection is based on the rendered shell markers in the frozen
Storied Objects fixture, not on a shop hostname or URL shape.

Port of ``src/site/platform/shopify.rs``.
"""

from __future__ import annotations

from grab.site.platform import Detection, Platform
from grab.site.policy import ContributorTier, PolicyContribution, PolicyPatch, RequestBlockRule

__all__ = ["contribution", "detect"]

SHELL_ATTRIBUTE = "data-shopify-shell="
THEME_STYLESHEET = "/shop/theme.css"


def detect(html: str) -> Detection | None:
    """Report Shopify when both rendered shell markers are present.

    The fixture's theme script writes a document-level shell marker, while the
    rendered documents consistently retain the theme stylesheet identity. The
    pair is stronger than generic product/cart vocabulary and remains visible
    after a custom domain is rendered.
    """
    if SHELL_ATTRIBUTE in html and THEME_STYLESHEET in html:
        return Detection(
            platform=Platform.SHOPIFY,
            detector_id="shopify.rendered-shell-markers",
            evidence="data-shopify-shell + /shop/theme.css",
        )
    return None


def contribution() -> PolicyContribution:
    """The capture policy a detected Shopify storefront selects.

    Shopify storefront pages preload checkout-web bundles for accelerated
    checkout. Those bundles cannot make a JavaScript-free offline mirror
    functional, so block the path during browser capture as well as in the
    generic asset-discovery filter.
    """
    return PolicyContribution(
        id="platform.shopify",
        tier=ContributorTier.PLATFORM,
        reason="rendered Shopify shell markers",
        patch=PolicyPatch(
            request_blocks=[
                RequestBlockRule(
                    id="shopify.checkout-web",
                    pattern="/cdn/shopifycloud/checkout-web/",
                )
            ],
        ),
    )
