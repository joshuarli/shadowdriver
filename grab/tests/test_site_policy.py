"""Site policy composition and the persisted policy-hash contract.

Ports ``site::policy::tests`` and the registry composition of
``site::registry.rs``.

The ``KNOWN_*`` digests below were produced by running the *unmodified* Rust
policy/registry modules through a scratch crate that loaded them with
``#[path = "..."]`` and printed ``stable_hash()``/``contribution_hash()``/
``contributors_json()``. They pin the byte-for-byte encoding of the persisted
contract (field order, atom framing, Debug-rendered scalars, UTF-8 byte
lengths), not merely its shape.
"""

from __future__ import annotations

from datetime import timedelta

import pytest

from grab.config import Config
from grab.site import overrides, registry
from grab.site.platform import Platform, shopify, substack
from grab.site.policy import (
    CaptureScalars,
    ContributorTier,
    DuplicateContributorError,
    DuplicateDefinitionError,
    NamedHook,
    PageClassifier,
    PolicyContribution,
    PolicyPatch,
    ReadinessIgnoreRule,
    RequestBlockRule,
    RewriteRule,
    ScalarConflictError,
    resolve_capture_policy,
)

# One contribution per category, spanning two tiers — the case whose hash
# pins every part of `_patch_contract` and `_resolved_contract`.
KNOWN_RICH_STABLE_HASH = "e11946d989a6bb282e4eef976b874ab1b634528eea20575d87035d8f0298c5e4"
KNOWN_RICH_GENERIC_CONTRIBUTION_HASH = "7edb9555ac902be56b8e014e6be0017a2878e0e258f19072a80762634ae0a3c4"
KNOWN_RICH_PLATFORM_CONTRIBUTION_HASH = "c8dfc4fe1b31fcec0203d87693bb1bc4668febe1e71cd0d0ba3b54dc1f4fc5b2"
# Non-ASCII identity, reason, and definitions: pins `atom`'s UTF-8 byte-length
# framing, which a code-point `len()` would get wrong.
KNOWN_UNICODE_CONTRIBUTION_HASH = "872a04d3893fb3434fbe8204602639c768b0f9839ee6425e9f3149ecb06520cc"
KNOWN_UNICODE_STABLE_HASH = "a2e3138c0286d82124bd27180a73956b90d68c5846a968c14aedf58d4de19ed5"
KNOWN_DEFAULT_CONTRIBUTION_HASH = "4016a0f0cc06afa0b182c054288c68ec7232eb03ab69db94fa450e7555ef4031"
KNOWN_CLI_CONTRIBUTION_HASH = "3e1cee50c58a65a33b7465ba1cc0bd94ccc91a5f37af79f03632e95c1b305190"
# `resolve_for_page` with the Rust config defaults (scroll=true, settle=1500ms).
KNOWN_PAGE_HASHES = {
    None: "586a24d925dc0ab9705f2403a3307c2416544fce4640a25ccf17274f655258a4",
    Platform.SUBSTACK: "a934117c320a8039ce1ff661d4f3cd282a1a3a0265210ef668e35ce7246badfe",
    Platform.SHOPIFY: "a033bcf4e9146e8d39a482a726407279329171bb5ce601646098d011c681a656",
}
KNOWN_PAGE_CONTRIBUTORS_JSON = {
    None: (
        '[{"id":"generic.grab-defaults","tier":"generic","hash":"4016a0f0cc06afa0b182c054288c68ec7232eb03ab69db94fa450e7555ef4031"},'
        '{"id":"cli.capture-options","tier":"cli","hash":"3e1cee50c58a65a33b7465ba1cc0bd94ccc91a5f37af79f03632e95c1b305190"}]'
    ),
    Platform.SUBSTACK: (
        '[{"id":"generic.grab-defaults","tier":"generic","hash":"4016a0f0cc06afa0b182c054288c68ec7232eb03ab69db94fa450e7555ef4031"},'
        '{"id":"platform.substack","tier":"platform","hash":"4c85cdd00ae6996bee3782ef328cf5e14dfb3337e28c17d47eb80a02a9ea8310"},'
        '{"id":"cli.capture-options","tier":"cli","hash":"3e1cee50c58a65a33b7465ba1cc0bd94ccc91a5f37af79f03632e95c1b305190"}]'
    ),
    Platform.SHOPIFY: (
        '[{"id":"generic.grab-defaults","tier":"generic","hash":"4016a0f0cc06afa0b182c054288c68ec7232eb03ab69db94fa450e7555ef4031"},'
        '{"id":"platform.shopify","tier":"platform","hash":"156ba4ef0dac1762bebc14465feaa7cfa9b452a6c7e3e2160dbd596dcee08b3d"},'
        '{"id":"cli.capture-options","tier":"cli","hash":"3e1cee50c58a65a33b7465ba1cc0bd94ccc91a5f37af79f03632e95c1b305190"}]'
    ),
}


def contribution(id: str, tier: ContributorTier, patch: PolicyPatch) -> PolicyContribution:  # noqa: A002 - the Rust test helper's signature
    """The Rust test helper: a contribution whose only provenance is ``test``."""
    return PolicyContribution(id=id, tier=tier, reason="test", patch=patch)


def rich_contributions() -> list[PolicyContribution]:
    """The two contributions whose digests are asserted below.

    Written out in full because the digest covers the provenance too, and this
    is the exact input the Rust oracle was run with.
    """
    return [
        PolicyContribution(
            id="generic.rich",
            tier=ContributorTier.GENERIC,
            reason="generic rich fixture",
            patch=PolicyPatch(
                scalars=CaptureScalars(auto_scroll=False),
                document_start_hooks=[
                    NamedHook(id="grab.document-start", definition="window.__grabStart = true;")
                ],
                page_classifiers=[
                    PageClassifier(id="grab.soft-404", definition="title-contains-404")
                ],
            ),
        ),
        PolicyContribution(
            id="platform.rich",
            tier=ContributorTier.PLATFORM,
            reason="platform rich fixture",
            patch=PolicyPatch(
                scalars=CaptureScalars(settle_timeout_ms=750),
                behavior_hooks=[NamedHook(id="grab.settle", definition="void 0;")],
                pre_capture_hooks=[
                    NamedHook(id="grab.reveal", definition="window.__grabReveal && window.__grabReveal();")
                ],
                request_blocks=[
                    RequestBlockRule(id="shopify.checkout-web", pattern="/cdn/shopifycloud/checkout-web/")
                ],
                readiness_ignores=[ReadinessIgnoreRule(id="grab.ignore-fonts", signal="font-load")],
                rewrite_rules=[RewriteRule(id="grab.carousel", definition="staticize-carousel")],
            ),
        ),
    ]


def default_config() -> Config:
    """The Rust config defaults the KNOWN_PAGE_* digests were computed with."""
    return Config(scroll=True, settle=timedelta(milliseconds=1500))


def test_precedence_is_generic_platform_site_cli() -> None:
    policies = [
        contribution(
            "cli", ContributorTier.CLI, PolicyPatch(scalars=CaptureScalars(auto_scroll=False))
        ),
        contribution(
            "generic", ContributorTier.GENERIC, PolicyPatch(scalars=CaptureScalars(auto_scroll=True))
        ),
        contribution(
            "site", ContributorTier.SITE, PolicyPatch(scalars=CaptureScalars(auto_scroll=True))
        ),
        contribution(
            "platform", ContributorTier.PLATFORM, PolicyPatch(scalars=CaptureScalars(auto_scroll=False))
        ),
    ]

    resolved = resolve_capture_policy(policies)

    assert resolved.auto_scroll is False
    assert [item.id for item in resolved.contributors] == ["generic", "platform", "site", "cli"]


def test_scalar_conflict_at_same_tier_is_an_error() -> None:
    def patch(value: bool) -> PolicyPatch:
        return PolicyPatch(scalars=CaptureScalars(auto_scroll=value))

    with pytest.raises(ScalarConflictError) as caught:
        resolve_capture_policy(
            [
                contribution("a", ContributorTier.PLATFORM, patch(True)),
                contribution("b", ContributorTier.PLATFORM, patch(False)),
            ]
        )

    error = caught.value
    assert error.tier is ContributorTier.PLATFORM
    assert error.field == "auto_scroll"
    assert error.first_contributor == "a"
    assert error.second_contributor == "b"
    assert str(error) == "conflicting auto_scroll values at platform tier: a and b"


def test_same_tier_scalars_that_agree_are_accepted() -> None:
    resolved = resolve_capture_policy(
        [
            contribution("a", ContributorTier.PLATFORM, PolicyPatch(scalars=CaptureScalars(auto_scroll=True))),
            contribution("b", ContributorTier.PLATFORM, PolicyPatch(scalars=CaptureScalars(auto_scroll=True))),
        ]
    )

    assert resolved.auto_scroll is True


def test_additive_rules_deduplicate_and_reject_changed_definitions() -> None:
    def hook(definition: str) -> NamedHook:
        return NamedHook(id="platform.ready", definition=definition)

    def patch(definition: str) -> PolicyPatch:
        return PolicyPatch(
            behavior_hooks=[hook(definition)],
            request_blocks=[RequestBlockRule(id="analytics", pattern="/track")],
            readiness_ignores=[ReadinessIgnoreRule(id="font", signal="font-load")],
        )

    a = contribution("a", ContributorTier.GENERIC, patch("wait"))
    b = contribution("b", ContributorTier.PLATFORM, patch("wait"))

    resolved = resolve_capture_policy([a, b])

    assert (
        len(resolved.behavior_hooks),
        len(resolved.request_blocks),
        len(resolved.readiness_ignores),
    ) == (1, 1, 1)

    changed = contribution("b", ContributorTier.PLATFORM, PolicyPatch(behavior_hooks=[hook("click")]))
    with pytest.raises(DuplicateDefinitionError) as caught:
        resolve_capture_policy([contribution("a", ContributorTier.GENERIC, patch("wait")), changed])

    error = caught.value
    assert error.category == "behavior hook"
    assert error.id == "platform.ready"
    assert error.first_contributor == "a"
    assert error.second_contributor == "b"
    assert str(error) == "conflicting behavior hook definition for platform.ready: a and b"


def test_duplicate_contributor_is_an_error() -> None:
    with pytest.raises(DuplicateContributorError) as caught:
        resolve_capture_policy(
            [
                contribution("generic", ContributorTier.GENERIC, PolicyPatch()),
                contribution("generic", ContributorTier.GENERIC, PolicyPatch()),
            ]
        )

    error = caught.value
    assert error.tier is ContributorTier.GENERIC
    assert error.id == "generic"
    assert str(error) == "duplicate generic policy contributor generic"


def test_resolved_hash_is_stable_across_input_order() -> None:
    a = contribution(
        "generic",
        ContributorTier.GENERIC,
        PolicyPatch(
            readiness_ignores=[ReadinessIgnoreRule(id="network.analytics", signal="analytics")]
        ),
    )
    b = contribution(
        "platform", ContributorTier.PLATFORM, PolicyPatch(scalars=CaptureScalars(settle_timeout_ms=500))
    )

    first = resolve_capture_policy([a, b])
    second = resolve_capture_policy(
        [
            contribution(
                "platform",
                ContributorTier.PLATFORM,
                PolicyPatch(scalars=CaptureScalars(settle_timeout_ms=500)),
            ),
            contribution(
                "generic",
                ContributorTier.GENERIC,
                PolicyPatch(
                    readiness_ignores=[ReadinessIgnoreRule(id="network.analytics", signal="analytics")]
                ),
            ),
        ]
    )

    assert first.stable_hash() == second.stable_hash()
    assert first.stable_hash() == "beb2c93b17585ee1bcddc1358faa0a84ccd239bd4c5d78dbec50cc052338eefb"
    assert first.contributors == second.contributors


def test_known_rich_policy_hashes_match_rust() -> None:
    resolved = resolve_capture_policy(rich_contributions())

    assert [item.contribution_hash() for item in resolved.contributors] == [
        KNOWN_RICH_GENERIC_CONTRIBUTION_HASH,
        KNOWN_RICH_PLATFORM_CONTRIBUTION_HASH,
    ]
    assert resolved.stable_hash() == KNOWN_RICH_STABLE_HASH
    # The resolved view merged each category into one entry, in contributor order.
    assert resolved.auto_scroll is False
    assert resolved.settle_timeout_ms == 750
    assert [hook.id for hook in resolved.document_start_hooks] == ["grab.document-start"]
    assert [rule.pattern for rule in resolved.request_blocks] == ["/cdn/shopifycloud/checkout-web/"]
    assert [rule.signal for rule in resolved.readiness_ignores] == ["font-load"]


def test_known_unicode_hashes_match_rust() -> None:
    """Atoms frame values by UTF-8 byte length, not by character count."""
    unicode_contribution = PolicyContribution(
        id="unicode.é",
        tier=ContributorTier.SITE,
        reason="café — 500",
        patch=PolicyPatch(
            document_start_hooks=[
                NamedHook(id="ünïcode.hook", definition="window.__grabÉ = '✓';")
            ],
            request_blocks=[RequestBlockRule(id="blöck", pattern="/träck/")],
        ),
    )

    assert unicode_contribution.contribution_hash() == KNOWN_UNICODE_CONTRIBUTION_HASH
    assert resolve_capture_policy([unicode_contribution]).stable_hash() == KNOWN_UNICODE_STABLE_HASH


def test_changed_contribution_changes_the_hash() -> None:
    baseline = resolve_capture_policy(rich_contributions()).stable_hash()
    seen = {baseline}

    mutations = [
        # A different definition for the same rule ID is a different policy.
        contribution(
            "generic.rich",
            ContributorTier.GENERIC,
            PolicyPatch(
                scalars=CaptureScalars(auto_scroll=False),
                document_start_hooks=[
                    NamedHook(id="grab.document-start", definition="window.__grabStart = 1;")
                ],
            ),
        ),
        # Provenance is part of the contract: the reason is hashed.
        PolicyContribution(
            id="generic.rich",
            tier=ContributorTier.GENERIC,
            reason="a different reason",
            patch=PolicyPatch(scalars=CaptureScalars(auto_scroll=False)),
        ),
        # An explicit `false` is not the same as leaving the scalar unset.
        contribution(
            "generic.rich",
            ContributorTier.GENERIC,
            PolicyPatch(scalars=CaptureScalars(auto_scroll=None)),
        ),
    ]
    for mutation in mutations:
        digest = resolve_capture_policy([mutation]).stable_hash()
        assert digest not in seen
        seen.add(digest)


def test_explicit_false_and_unset_scalars_are_different_decisions() -> None:
    unset = resolve_capture_policy([contribution("a", ContributorTier.CLI, PolicyPatch())])
    explicit = resolve_capture_policy(
        [contribution("a", ContributorTier.CLI, PolicyPatch(scalars=CaptureScalars(auto_scroll=False)))]
    )

    assert unset.auto_scroll is None
    assert explicit.auto_scroll is False
    assert unset.stable_hash() != explicit.stable_hash()


def test_contributors_json_escapes_like_rust() -> None:
    policy = resolve_capture_policy(
        [
            PolicyContribution(
                id='id"with\\slash\nnewline\ttab\rcr é',
                tier=ContributorTier.CLI,
                reason="r",
                patch=PolicyPatch(),
            )
        ]
    )

    assert registry.contributors_json(policy) == (
        r'[{"id":"id\"with\\slash\nnewline\ttab\rcr é","tier":"cli",'
        r'"hash":"27e475ecb36ec7f985d600103ebb97a3766c7f082b395f6a24388db291f5bdd0"}]'
    )


def test_resolve_for_page_hash_matches_rust() -> None:
    for platform, known_hash in KNOWN_PAGE_HASHES.items():
        resolved = registry.resolve_for_page("example.com", platform, default_config())

        assert resolved.stable_hash() == known_hash, platform
        assert registry.contributors_json(resolved) == KNOWN_PAGE_CONTRIBUTORS_JSON[platform], platform


def test_resolve_for_page_layers_and_scalars() -> None:
    resolved = registry.resolve_for_page("example.com", Platform.SHOPIFY, default_config())

    assert [item.id for item in resolved.contributors] == [
        "generic.grab-defaults",
        "platform.shopify",
        "cli.capture-options",
    ]
    # The CLI layer carries the effective values; the platform layer adds a rule.
    assert resolved.auto_scroll is True
    assert resolved.settle_timeout_ms == 1500
    assert resolved.allow_seed_recapture is True
    assert [rule.pattern for rule in resolved.request_blocks] == ["/cdn/shopifycloud/checkout-web/"]
    assert resolved.contributors[1].contribution_hash() == (
        "156ba4ef0dac1762bebc14465feaa7cfa9b452a6c7e3e2160dbd596dcee08b3d"
    )


def test_resolved_config_values_change_the_page_hash() -> None:
    base = registry.resolve_for_page("example.com", None, default_config())
    other = registry.resolve_for_page(
        "example.com", None, Config(scroll=False, settle=timedelta(milliseconds=1500))
    )

    assert base.stable_hash() != other.stable_hash()
    assert other.auto_scroll is False


def test_settle_is_milliseconds_and_clamped_to_u64() -> None:
    resolved = registry.resolve_for_page(
        "example.com", None, Config(scroll=True, settle=timedelta(milliseconds=1234))
    )

    assert resolved.settle_timeout_ms == 1234
    assert registry.resolve_for_page(
        "example.com", None, Config(scroll=True, settle=timedelta(microseconds=-1))
    ).settle_timeout_ms == 0


def test_exact_site_overrides_are_empty_until_fixture_backed() -> None:
    assert overrides.exact_site_overrides() == ()
    assert registry.exact_site_override("example.com") is None


def test_platform_contributions_are_platform_tier() -> None:
    for contribution_fn in (shopify.contribution, substack.contribution):
        assert contribution_fn().tier is ContributorTier.PLATFORM
