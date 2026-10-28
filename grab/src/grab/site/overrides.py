"""Exact-site overrides are deliberately opt-in and empty until fixture-backed.

Port of ``src/site/overrides/mod.rs``. An override is the *last resort* layer of
the capture policy: recurring CMS behaviour belongs in ``grab.site.platform``,
and a site enters this registry only with a frozen regression fixture plus
replay evidence that generic capture cannot handle it. The registry therefore
stays empty rather than carrying speculative hosts.
"""

from __future__ import annotations

from dataclasses import dataclass

from grab.site.policy import PolicyContribution

__all__ = ["SiteOverride", "exact_site_overrides"]


@dataclass(frozen=True, slots=True)
class SiteOverride:
    """One exact host and the contribution that replaces its defaults."""

    host: str
    contribution: PolicyContribution


def exact_site_overrides() -> tuple[SiteOverride, ...]:
    """Registry hook for exact hosts. Platform policy remains the preferred path.

    Intentionally empty, like the Rust ``&[]`` (src/site/overrides/mod.rs:13).
    """
    return ()
