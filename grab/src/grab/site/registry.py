"""Static registry helpers. There is no dynamic plugin loading.

Port of ``src/site/registry.rs``. The registry resolves the static policy
layers in fixed order — generic grab defaults, detected platform, exact-site
override, then explicit CLI/configuration values — and records compact
provenance for the attempt evidence.
"""

from __future__ import annotations

from datetime import timedelta
from typing import assert_never

from grab.config import Config, duration_ms
from grab.site.overrides import SiteOverride, exact_site_overrides
from grab.site.platform import Detection, Platform, detect, shopify, substack
from grab.site.policy import (
    CaptureScalars,
    ContributorTier,
    PolicyContribution,
    PolicyPatch,
    ResolvedCapturePolicy,
    resolve_capture_policy,
)

__all__ = ["contributors_json", "detect_platform", "exact_site_override", "resolve_for_page"]

# The largest value the Rust `settle_timeout_ms` scalar can hold (`u64`).
_U64_MAX = 2**64 - 1


def detect_platform(html: str) -> Detection | None:
    """Rendered-site platform evidence, for the crawl engine to cache per host."""
    return detect(html)


def exact_site_override(host: str) -> SiteOverride | None:
    """The exact-host override for ``host``, if one is registry-backed."""
    for entry in exact_site_overrides():
        if _eq_ignore_ascii_case(entry.host, host):
            return entry
    return None


def resolve_for_page(
    host: str,
    detected_platform: Platform | None,
    cfg: Config,
) -> ResolvedCapturePolicy:
    """Resolve the static policy layers for one URL.

    ``detected_platform`` is rendered-site evidence cached by the crawl engine,
    not hostname folklore.

    Raises `grab.site.policy.PolicyError` if the compiled contributions
    conflict; the shipped registry is checked so that cannot happen.
    """
    contributions = [
        PolicyContribution(
            id="generic.grab-defaults",
            tier=ContributorTier.GENERIC,
            reason="generic offline capture",
            patch=PolicyPatch(),
        )
    ]
    if detected_platform is not None:
        contributions.append(_platform_contribution(detected_platform))
    override = exact_site_override(host)
    if override is not None:
        contributions.append(override.contribution)
    contributions.append(
        PolicyContribution(
            id="cli.capture-options",
            tier=ContributorTier.CLI,
            reason="explicit effective CLI/configuration values",
            patch=PolicyPatch(
                scalars=CaptureScalars(
                    auto_scroll=cfg.scroll,
                    settle_timeout_ms=_settle_timeout_ms(cfg.settle),
                    allow_seed_recapture=True,
                ),
            ),
        )
    )
    return resolve_capture_policy(contributions)


def contributors_json(policy: ResolvedCapturePolicy) -> str:
    """Compact deterministic provenance stored with each capture attempt.

    Policy source remains in compiled code; the database receives only stable
    IDs, tiers, and semantic contribution hashes. The escaping is deliberately
    Rust's five replacements rather than ``json.dumps``, so the bytes stored by
    both implementations are identical.
    """
    entries = ",".join(
        f'{{"id":"{_json_escape(contribution.id)}","tier":"{contribution.tier.as_str()}",'
        f'"hash":"{contribution.contribution_hash()}"}}'
        for contribution in policy.contributors
    )
    return f"[{entries}]"


def _platform_contribution(platform: Platform) -> PolicyContribution:
    match platform:
        case Platform.SUBSTACK:
            return substack.contribution()
        case Platform.SHOPIFY:
            return shopify.contribution()
        case _:
            # Rust fails to compile when a `Platform` variant loses its arm;
            # this is the Python equivalent of that exhaustiveness check.
            assert_never(platform)


def _settle_timeout_ms(settle: timedelta) -> int:
    """``cfg.settle`` in milliseconds, clamped to ``u64``.

    Mirrors ``cfg.settle.as_millis().min(u128::from(u64::MAX)) as u64``. Rust's
    ``Duration`` cannot be negative; Python's ``timedelta`` can, so the low end
    is clamped too and the scalar stays inside the domain the persisted hash
    and the database column expect.
    """
    return max(0, min(duration_ms(settle), _U64_MAX))


def _eq_ignore_ascii_case(left: str, right: str) -> bool:
    """``str::eq_ignore_ascii_case``: fold ``A-Z`` only.

    Comparing ``bytes`` rather than ``str`` keeps the fold ASCII-only, so a
    non-ASCII host cannot match through Unicode case folding.
    """
    return left.encode("utf-8").lower() == right.encode("utf-8").lower()


def _json_escape(value: str) -> str:
    """``json_escape``: backslash, quote, and the three whitespace escapes."""
    return (
        value.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\n", "\\n")
        .replace("\r", "\\r")
        .replace("\t", "\\t")
    )
