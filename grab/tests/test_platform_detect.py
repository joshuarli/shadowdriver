"""Evidence-only platform detection from rendered markup.

Ports ``site::platform::tests`` (``platform/mod.rs``, ``shopify.rs``,
``substack.rs``) and pins the digests of the two platform contributions.

Detection is a *pair* of frozen-fixture shell markers: a lone marker, generic
markup, and a hostname all fail to select a platform, and detection reports
"not this platform" as ``None`` rather than as an unknown-platform placeholder.
"""

from __future__ import annotations

from pathlib import Path

from grab.site import registry
from grab.site.platform import Detection, Platform, detect, shopify, substack
from grab.site.policy import PolicyPatch

GOLDEN = Path(__file__).parent / "fixtures" / "golden"

# Digests of the compiled platform contributions, printed by the unmodified
# Rust modules (`platform.shopify::contribution()` / `platform.substack::...`).
KNOWN_SHOPIFY_CONTRIBUTION_HASH = "156ba4ef0dac1762bebc14465feaa7cfa9b452a6c7e3e2160dbd596dcee08b3d"
KNOWN_SUBSTACK_CONTRIBUTION_HASH = "4c85cdd00ae6996bee3782ef328cf5e14dfb3337e28c17d47eb80a02a9ea8310"


def golden_html(fixture: str) -> str:
    """The rendered document a frozen golden fixture expects."""
    return (GOLDEN / fixture / "expected" / "index.html").read_text(encoding="utf-8")


def test_generic_markup_does_not_select_a_platform() -> None:
    assert detect("<html><body><main>ordinary article</main></body></html>") is None


def test_detects_rendered_semianalysis_fixture() -> None:
    detection = detect(golden_html("semianalysis"))

    assert detection is not None
    assert detection.platform is Platform.SUBSTACK
    assert detection.detector_id == "substack.rendered-shell-markers"


def test_detects_rendered_storied_objects_fixture() -> None:
    detection = detect(golden_html("storied-objects"))

    assert detection is not None
    assert detection.platform is Platform.SHOPIFY
    assert detection.detector_id == "shopify.rendered-shell-markers"


def test_each_fixture_selects_exactly_one_platform() -> None:
    """Neither frozen fixture may be claimed by the other detector."""
    semianalysis = golden_html("semianalysis")
    storied_objects = golden_html("storied-objects")

    assert substack.detect(semianalysis) is not None
    assert shopify.detect(semianalysis) is None
    assert shopify.detect(storied_objects) is not None
    assert substack.detect(storied_objects) is None


def test_substack_rejects_an_individual_weak_marker() -> None:
    assert substack.detect('<html data-substack-shell="ready">') is None
    assert substack.detect('<header class="substack-shell-ready">') is None


def test_shopify_rejects_an_individual_weak_marker() -> None:
    assert shopify.detect('<html data-shopify-shell="ready">') is None
    assert shopify.detect('<link href="/shop/theme.css">') is None


def test_detection_reports_its_evidence() -> None:
    assert substack.detect(golden_html("semianalysis")) == Detection(
        platform=Platform.SUBSTACK,
        detector_id="substack.rendered-shell-markers",
        evidence="data-substack-shell + substack-shell-ready",
    )
    assert shopify.detect(golden_html("storied-objects")) == Detection(
        platform=Platform.SHOPIFY,
        detector_id="shopify.rendered-shell-markers",
        evidence="data-shopify-shell + /shop/theme.css",
    )


def test_platform_wire_spelling_is_the_detection_evidence_value() -> None:
    assert Platform.SUBSTACK.as_str() == "substack"
    assert Platform.SHOPIFY.as_str() == "shopify"


def test_registry_detect_platform_delegates_to_detection() -> None:
    assert registry.detect_platform("<html><body>plain</body></html>") is None
    assert registry.detect_platform(golden_html("semianalysis")) == detect(
        golden_html("semianalysis")
    )


def test_contribution_blocks_checkout_web_bundles() -> None:
    contribution = shopify.contribution()

    assert contribution.id == "platform.shopify"
    assert contribution.reason == "rendered Shopify shell markers"
    assert len(contribution.patch.request_blocks) == 1
    assert contribution.patch.request_blocks[0].id == "shopify.checkout-web"
    assert contribution.patch.request_blocks[0].pattern == "/cdn/shopifycloud/checkout-web/"
    assert contribution.contribution_hash() == KNOWN_SHOPIFY_CONTRIBUTION_HASH


def test_substack_contribution_is_a_deliberate_no_op() -> None:
    contribution = substack.contribution()

    assert contribution.id == "platform.substack"
    assert contribution.reason == "rendered Substack shell markers"
    # A no-op patch is intentional: provenance records that the platform was
    # selected without inventing a quirk generic capture already handles.
    assert contribution.patch == PolicyPatch()
    assert contribution.contribution_hash() == KNOWN_SUBSTACK_CONTRIBUTION_HASH
