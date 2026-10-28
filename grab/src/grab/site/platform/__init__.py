"""Evidence-only platform detection from rendered markup.

Port of ``src/site/platform/mod.rs``. Platform selection comes from successful
rendered markup, not from custom-domain hostname folklore: each detector
matches a *pair* of shell markers that a frozen fixture proves a real render
emits, and records which detector fired and on what evidence.
"""

from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum

__all__ = ["Detection", "Platform", "detect"]


class Platform(StrEnum):
    """A CMS platform whose rendered shell markers a fixture has proven."""

    SUBSTACK = "substack"
    SHOPIFY = "shopify"

    def as_str(self) -> str:
        """The wire spelling persisted with detection evidence — ``Platform::as_str``."""
        return self.value


@dataclass(frozen=True, slots=True)
class Detection:
    """One platform decision, the detector that made it, and the evidence."""

    platform: Platform
    detector_id: str
    evidence: str


def detect(html: str) -> Detection | None:
    """Detect a platform from rendered, fixture-proven shell markers only.

    Detector order is part of the contract: Substack is asked first, then
    Shopify (``substack::detect(html).or_else(|| shopify::detect(html))``).
    """
    # Imported inside the function because both detectors import this package
    # for ``Detection``/``Platform``; a module-level import here would be a
    # cycle that only import order resolves.
    from grab.site.platform import shopify, substack

    detection = substack.detect(html)
    if detection is not None:
        return detection
    return shopify.detect(html)
