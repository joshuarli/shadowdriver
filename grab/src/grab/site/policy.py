"""Deterministic, typed composition for the capture-policy extension boundary.

Port of ``src/site/policy.rs``. Contributors can only describe capture
decisions. They cannot receive a browser connection, a queue, a database
handle, or filesystem access.

The two digests in this module (``PolicyContribution.contribution_hash`` and
``ResolvedCapturePolicy.stable_hash``) are a *persisted contract*: they are
recorded with every capture attempt and are a decision input downstream, not
just evidence. The Rust encoding is therefore reproduced exactly — the same
field order, the same ``<byte length>:<value>|`` atom framing, the same
Debug-rendered scalars (``Some(true)``), UTF-8 *byte* lengths, and SHA-256.
"""

from __future__ import annotations

import hashlib
import itertools
from collections.abc import Iterable
from dataclasses import dataclass, field
from enum import StrEnum
from typing import Protocol

__all__ = [
    "CaptureScalars",
    "ContributorTier",
    "DuplicateContributorError",
    "DuplicateDefinitionError",
    "NamedHook",
    "PageClassifier",
    "PolicyContribution",
    "PolicyError",
    "PolicyPatch",
    "ReadinessIgnoreRule",
    "RequestBlockRule",
    "ResolvedCapturePolicy",
    "RewriteRule",
    "ScalarConflictError",
    "resolve_capture_policy",
]


class ContributorTier(StrEnum):
    """The fixed precedence order for compiled policy contributors.

    Members are declared in ascending precedence, exactly like the Rust enum's
    derived ``Ord``; `_TIER_RANK` turns that declaration order into the sort
    key `resolve_capture_policy` uses.
    """

    GENERIC = "generic"
    PLATFORM = "platform"
    SITE = "site"
    CLI = "cli"

    def as_str(self) -> str:
        """The wire spelling — ``ContributorTier::as_str``."""
        return self.value


# Tier precedence, lowest first. Iterating the enum yields members in
# declaration order, which is the order the Rust enum derives ``Ord`` from.
_TIER_RANK: dict[ContributorTier, int] = {tier: rank for rank, tier in enumerate(ContributorTier)}


@dataclass(frozen=True, slots=True)
class NamedHook:
    """A named declarative hook.

    Engines map its stable ID to their own named hook implementation; policy
    code never evaluates browser-side code.
    """

    id: str
    definition: str


@dataclass(frozen=True, slots=True)
class RequestBlockRule:
    """A declarative full-URL or URL-path prefix to block during a render."""

    id: str
    pattern: str

    @property
    def definition(self) -> str:
        """The hashed definition — ``impl StableDefinition for RequestBlockRule``."""
        return self.pattern


@dataclass(frozen=True, slots=True)
class ReadinessIgnoreRule:
    """A declarative readiness signal that the engine may ignore."""

    id: str
    signal: str

    @property
    def definition(self) -> str:
        """The hashed definition — ``impl StableDefinition for ReadinessIgnoreRule``."""
        return self.signal


@dataclass(frozen=True, slots=True)
class PageClassifier:
    """A stable page classification decision available to compiled platforms."""

    id: str
    definition: str


@dataclass(frozen=True, slots=True)
class RewriteRule:
    """A narrow declarative rewrite operation.

    New operations require evidence from a fixture rather than a
    general-purpose DOM language.
    """

    id: str
    definition: str


class _StableDefinition(Protocol):
    """Mirrors the Rust ``StableDefinition`` trait.

    Every rule and hook contributes a stable ID plus one string that the
    contracts hash as its definition. ``RequestBlockRule`` and
    ``ReadinessIgnoreRule`` name that string ``pattern``/``signal`` and expose
    it through the ``definition`` property, exactly as their Rust trait impls
    do.
    """

    @property
    def id(self) -> str: ...

    @property
    def definition(self) -> str: ...


@dataclass(slots=True)
class CaptureScalars:
    """Scalar capture settings.

    ``None`` means that contributor leaves the setting unchanged. Equal
    same-tier settings agree; differing settings raise `ScalarConflictError`.
    """

    auto_scroll: bool | None = None
    settle_timeout_ms: int | None = None
    allow_seed_recapture: bool | None = None


@dataclass(slots=True)
class PolicyPatch:
    """A typed, side-effect-free policy patch."""

    scalars: CaptureScalars = field(default_factory=CaptureScalars)
    document_start_hooks: list[NamedHook] = field(default_factory=list)
    behavior_hooks: list[NamedHook] = field(default_factory=list)
    pre_capture_hooks: list[NamedHook] = field(default_factory=list)
    request_blocks: list[RequestBlockRule] = field(default_factory=list)
    readiness_ignores: list[ReadinessIgnoreRule] = field(default_factory=list)
    page_classifiers: list[PageClassifier] = field(default_factory=list)
    rewrite_rules: list[RewriteRule] = field(default_factory=list)


@dataclass(slots=True)
class PolicyContribution:
    """One statically compiled policy input and its provenance."""

    id: str
    tier: ContributorTier
    reason: str
    patch: PolicyPatch

    def contribution_hash(self) -> str:
        """A stable digest over this contribution's identity, provenance, and patch."""
        return _sha256_hex(_contribution_contract(self))


@dataclass(slots=True)
class ResolvedCapturePolicy:
    """Fully composed policy together with the ordered provenance that produced it."""

    auto_scroll: bool | None = None
    settle_timeout_ms: int | None = None
    allow_seed_recapture: bool | None = None
    document_start_hooks: list[NamedHook] = field(default_factory=list)
    behavior_hooks: list[NamedHook] = field(default_factory=list)
    pre_capture_hooks: list[NamedHook] = field(default_factory=list)
    request_blocks: list[RequestBlockRule] = field(default_factory=list)
    readiness_ignores: list[ReadinessIgnoreRule] = field(default_factory=list)
    page_classifiers: list[PageClassifier] = field(default_factory=list)
    rewrite_rules: list[RewriteRule] = field(default_factory=list)
    contributors: list[PolicyContribution] = field(default_factory=list)

    def stable_hash(self) -> str:
        """The stable digest of the resolved settings, independent of input order."""
        return _sha256_hex(_resolved_contract(self))


class PolicyError(Exception):
    """Base class for the explicit composition failures of ``PolicyError``.

    The Rust enum has three data-carrying variants. Each is a subclass here so
    a caller can catch the failure it can handle; the variant's fields are
    attributes, and ``str(error)`` is the Rust ``Display`` text.
    """


class DuplicateContributorError(PolicyError):
    """``PolicyError::DuplicateContributor`` — the same tier and ID twice."""

    def __init__(self, tier: ContributorTier, id: str) -> None:  # noqa: A002 - the Rust variant field name
        super().__init__(f"duplicate {tier.as_str()} policy contributor {id}")
        self.tier = tier
        self.id = id


class ScalarConflictError(PolicyError):
    """``PolicyError::ScalarConflict`` — same-tier scalars that disagree."""

    def __init__(
        self,
        tier: ContributorTier,
        field: str,
        first_contributor: str,
        second_contributor: str,
    ) -> None:
        super().__init__(
            f"conflicting {field} values at {tier.as_str()} tier: "
            f"{first_contributor} and {second_contributor}"
        )
        self.tier = tier
        self.field = field
        self.first_contributor = first_contributor
        self.second_contributor = second_contributor


class DuplicateDefinitionError(PolicyError):
    """``PolicyError::DuplicateDefinition`` — one ID with two different definitions."""

    def __init__(
        self,
        category: str,
        id: str,  # noqa: A002 - the Rust variant field name
        first_contributor: str,
        second_contributor: str,
    ) -> None:
        super().__init__(
            f"conflicting {category} definition for {id}: "
            f"{first_contributor} and {second_contributor}"
        )
        self.category = category
        self.id = id
        self.first_contributor = first_contributor
        self.second_contributor = second_contributor


def resolve_capture_policy(contributions: Iterable[PolicyContribution]) -> ResolvedCapturePolicy:
    """Compose generic, platform, exact-site, then CLI policy.

    Input order is not meaningful: each tier is ordered by contributor ID
    before it is applied, so equivalent inputs resolve to the same settings and
    the same `ResolvedCapturePolicy.stable_hash`.

    Raises `DuplicateContributorError` for a repeated tier/ID pair,
    `ScalarConflictError` for same-tier scalars that disagree, and
    `DuplicateDefinitionError` for one rule ID with two different definitions.
    """
    ordered = sorted(contributions, key=lambda item: (_TIER_RANK[item.tier], item.id))
    for first, second in itertools.pairwise(ordered):
        if first.tier == second.tier and first.id == second.id:
            raise DuplicateContributorError(tier=first.tier, id=first.id)

    result = ResolvedCapturePolicy(contributors=list(ordered))
    scalars = _ScalarOrigins()
    definitions = _DefinitionOrigins()
    for item in ordered:
        patch = item.patch
        _apply_scalars(result, scalars, item)
        _merge_definitions(
            result.document_start_hooks, definitions.document_start_hooks, patch.document_start_hooks, "document-start hook", item
        )
        _merge_definitions(
            result.behavior_hooks, definitions.behavior_hooks, patch.behavior_hooks, "behavior hook", item
        )
        _merge_definitions(
            result.pre_capture_hooks, definitions.pre_capture_hooks, patch.pre_capture_hooks, "pre-capture hook", item
        )
        _merge_definitions(
            result.request_blocks, definitions.request_blocks, patch.request_blocks, "request block", item
        )
        _merge_definitions(
            result.readiness_ignores, definitions.readiness_ignores, patch.readiness_ignores, "readiness ignore", item
        )
        _merge_definitions(
            result.page_classifiers, definitions.page_classifiers, patch.page_classifiers, "page classifier", item
        )
        _merge_definitions(
            result.rewrite_rules, definitions.rewrite_rules, patch.rewrite_rules, "rewrite rule", item
        )
    return result


@dataclass(slots=True)
class _ScalarOrigins:
    """Who last set each scalar, so a same-tier disagreement can be reported."""

    auto_scroll: tuple[ContributorTier, bool, str] | None = None
    settle_timeout_ms: tuple[ContributorTier, int, str] | None = None
    allow_seed_recapture: tuple[ContributorTier, bool, str] | None = None


def _apply_scalar[T: (bool, int)](
    origin: tuple[ContributorTier, T, str] | None,
    value: T | None,
    tier: ContributorTier,
    contributor: str,
    field: str,
) -> tuple[ContributorTier, T, str] | None:
    """Record one scalar write and report a same-tier disagreement.

    Returns the new origin; the caller writes the value into the resolved
    policy whenever the result is not ``None``. A contributor that leaves the
    scalar unset passes ``value=None`` and changes nothing.
    """
    if value is None:
        return origin
    if origin is not None:
        previous_tier, previous_value, previous_contributor = origin
        if previous_tier == tier and previous_value != value:
            raise ScalarConflictError(
                tier=tier,
                field=field,
                first_contributor=previous_contributor,
                second_contributor=contributor,
            )
    return (tier, value, contributor)


def _apply_scalars(
    result: ResolvedCapturePolicy,
    origins: _ScalarOrigins,
    contribution: PolicyContribution,
) -> None:
    """Apply one contribution's scalars, last tier wins."""
    scalars = contribution.patch.scalars
    origin = _apply_scalar(
        origins.auto_scroll, scalars.auto_scroll, contribution.tier, contribution.id, "auto_scroll"
    )
    origins.auto_scroll = origin
    if origin is not None:
        result.auto_scroll = origin[1]
    origin = _apply_scalar(
        origins.settle_timeout_ms,
        scalars.settle_timeout_ms,
        contribution.tier,
        contribution.id,
        "settle_timeout_ms",
    )
    origins.settle_timeout_ms = origin
    if origin is not None:
        result.settle_timeout_ms = origin[1]
    origin = _apply_scalar(
        origins.allow_seed_recapture,
        scalars.allow_seed_recapture,
        contribution.tier,
        contribution.id,
        "allow_seed_recapture",
    )
    origins.allow_seed_recapture = origin
    if origin is not None:
        result.allow_seed_recapture = origin[1]


@dataclass(slots=True)
class _DefinitionOrigins:
    """First definition seen for each rule ID, per category, with its source."""

    document_start_hooks: dict[str, tuple[str, str]] = field(default_factory=dict)
    behavior_hooks: dict[str, tuple[str, str]] = field(default_factory=dict)
    pre_capture_hooks: dict[str, tuple[str, str]] = field(default_factory=dict)
    request_blocks: dict[str, tuple[str, str]] = field(default_factory=dict)
    readiness_ignores: dict[str, tuple[str, str]] = field(default_factory=dict)
    page_classifiers: dict[str, tuple[str, str]] = field(default_factory=dict)
    rewrite_rules: dict[str, tuple[str, str]] = field(default_factory=dict)


def _merge_definitions[T: _StableDefinition](
    target: list[T],
    origins: dict[str, tuple[str, str]],
    incoming: Iterable[T],
    category: str,
    contributor: PolicyContribution,
) -> None:
    """Append definitions that are new, dedupe equal ones, reject changed ones.

    The first contributor to declare an ID owns it in the resolved order; a
    later contributor repeating the same definition is the ordinary
    overlapping-policy case and adds nothing.
    """
    for item in incoming:
        origin = origins.get(item.id)
        if origin is not None:
            definition, first_contributor = origin
            if definition != item.definition:
                raise DuplicateDefinitionError(
                    category=category,
                    id=item.id,
                    first_contributor=first_contributor,
                    second_contributor=contributor.id,
                )
            continue
        origins[item.id] = (item.definition, contributor.id)
        target.append(item)


def _sha256_hex(value: str) -> str:
    """Lowercase hex SHA-256 of ``value``'s UTF-8 bytes — ``sha256_hex``."""
    return hashlib.sha256(value.encode("utf-8")).hexdigest()


def _atom(out: list[str], value: str) -> None:
    """Frame one value so concatenation stays unambiguous — ``atom``.

    The length prefix counts UTF-8 *bytes* (Rust's ``str::len``), not Python
    code points; using ``len(value)`` here would silently change every hash of
    a policy that contains a non-ASCII definition.
    """
    out.append(f"{len(value.encode('utf-8'))}:{value}|")


def _definitions(out: list[str], entries: Iterable[_StableDefinition]) -> None:
    for entry in entries:
        _atom(out, entry.id)
        _atom(out, entry.definition)


def _debug_option_bool(value: bool | None) -> str:
    """``format!("{:?}", Option<bool>)`` — ``None``/``Some(true)``."""
    if value is None:
        return "None"
    return "Some(true)" if value else "Some(false)"


def _debug_option_u64(value: int | None) -> str:
    """``format!("{:?}", Option<u64>)`` — ``None``/``Some(500)``."""
    if value is None:
        return "None"
    return f"Some({value})"


def _patch_contract(patch: PolicyPatch) -> str:
    """``patch_contract``: scalars first, then each definition category in order."""
    out: list[str] = []
    _atom(out, _debug_option_bool(patch.scalars.auto_scroll))
    _atom(out, _debug_option_u64(patch.scalars.settle_timeout_ms))
    _atom(out, _debug_option_bool(patch.scalars.allow_seed_recapture))
    _definitions(out, patch.document_start_hooks)
    _definitions(out, patch.behavior_hooks)
    _definitions(out, patch.pre_capture_hooks)
    _definitions(out, patch.request_blocks)
    _definitions(out, patch.readiness_ignores)
    _definitions(out, patch.page_classifiers)
    _definitions(out, patch.rewrite_rules)
    return "".join(out)


def _contribution_contract(contribution: PolicyContribution) -> str:
    """``contribution_contract``: tier, ID, reason, then the whole patch contract.

    The patch contract is atomized as one value, so its own framing survives
    the nesting.
    """
    out: list[str] = []
    _atom(out, contribution.tier.as_str())
    _atom(out, contribution.id)
    _atom(out, contribution.reason)
    _atom(out, _patch_contract(contribution.patch))
    return "".join(out)


def _resolved_contract(policy: ResolvedCapturePolicy) -> str:
    """``resolved_contract``: resolved settings, then contributor provenance."""
    out: list[str] = []
    _atom(out, _debug_option_bool(policy.auto_scroll))
    _atom(out, _debug_option_u64(policy.settle_timeout_ms))
    _atom(out, _debug_option_bool(policy.allow_seed_recapture))
    _definitions(out, policy.document_start_hooks)
    _definitions(out, policy.behavior_hooks)
    _definitions(out, policy.pre_capture_hooks)
    _definitions(out, policy.request_blocks)
    _definitions(out, policy.readiness_ignores)
    _definitions(out, policy.page_classifiers)
    _definitions(out, policy.rewrite_rules)
    for contribution in policy.contributors:
        _atom(out, contribution.tier.as_str())
        _atom(out, contribution.id)
        _atom(out, contribution.contribution_hash())
    return "".join(out)
