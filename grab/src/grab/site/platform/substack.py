"""Substack detection is based on the rendered shell markers in the frozen
SemiAnalysis fixture, not on a custom-domain hostname.

Port of ``src/site/platform/substack.rs``.
"""

from __future__ import annotations

from grab.site.platform import Detection, Platform
from grab.site.policy import ContributorTier, PolicyContribution, PolicyPatch

__all__ = ["contribution", "detect"]

SHELL_ATTRIBUTE = "data-substack-shell="
SHELL_HEADER_CLASS = "substack-shell-ready"


def detect(html: str) -> Detection | None:
    """Report Substack when both rendered shell markers are present.

    The fixture's publication script leaves both a document-level state marker
    and a header class. Requiring the pair avoids treating editorial wording or
    a lone CSS class as a platform assertion.
    """
    if SHELL_ATTRIBUTE in html and SHELL_HEADER_CLASS in html:
        return Detection(
            platform=Platform.SUBSTACK,
            detector_id="substack.rendered-shell-markers",
            evidence="data-substack-shell + substack-shell-ready",
        )
    return None


def contribution() -> PolicyContribution:
    """The capture policy a detected Substack publication selects.

    The fixture-proven rendered shell currently needs no capture override.
    Keeping a no-op contributor is intentional: provenance records that the
    platform was selected without inventing a quirk generic capture handles.
    """
    return PolicyContribution(
        id="platform.substack",
        tier=ContributorTier.PLATFORM,
        reason="rendered Substack shell markers",
        patch=PolicyPatch(),
    )
