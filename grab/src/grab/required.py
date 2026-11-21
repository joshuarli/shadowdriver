"""Required-resource preservation, decided after assets are published.

The browser capture engine collects response bodies on a best-effort, bounded
basis: a body can be omitted after a read failure, an undecodable payload or a
full backlog, and the page render still succeeds. A completed page capture
therefore says nothing about whether the resources the mirror depends on were
preserved. Grab records each omission, lets the asset workers recover what they
can by HTTP fallback, and judges the result here once publication is over.

The conclusions are about omissions only. A resource the browser captured
without trouble is never listed, and a published replacement is not compared to
what the browser received.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import StrEnum
from typing import Any, Final

from grab.asset.download import collected_cache_key
from grab.seen import BodyOmissionRecord, OmittedBodies, OmittedBodyRow

MAX_SAMPLES: Final = 5


class OmissionOutcome(StrEnum):
    """What became of one omitted body once the crawl finished."""

    #: The mirror never asked for this URL, so nothing depends on it.
    UNREFERENCED = "unreferenced"
    #: An asset was published under the URL's key. Its bytes came from HTTP
    #: fallback or from another page's browser capture; they are not verified
    #: to equal the omitted browser response.
    PUBLISHED = "published"
    #: The mirror asked for this URL and no asset was published for it.
    MISSING = "missing"


class RequiredResourcesConclusion(StrEnum):
    """The mirror-level result, distinct from page capture completion."""

    #: No omitted body is referenced by the mirror without a published asset
    #: replacing it, and none needed replacing.
    COMPLETE = "complete"
    #: Every referenced omitted body has a published asset, but at least one
    #: was published after the browser omitted it.
    RECOVERED = "recovered"
    #: At least one referenced omitted body has no published asset.
    INCOMPLETE = "incomplete"


@dataclass(frozen=True, slots=True)
class AssessedOmission:
    row: OmittedBodyRow
    outcome: OmissionOutcome


@dataclass(slots=True)
class RequiredResourcesSummary:
    """Required-resource preservation for one mirror."""

    conclusion: RequiredResourcesConclusion
    #: Visited pages whose body capture was recorded and is covered here.
    pages_assessed: int = 0
    #: Visited pages with no body-capture record, for example captured before
    #: this evidence existed. Nothing is concluded about them.
    pages_unassessed: int = 0
    #: Assessed pages whose omission list the capture engine cut short, so
    #: their counts are a lower bound.
    pages_truncated: int = 0
    omitted: int = 0
    published: int = 0
    missing: int = 0
    unreferenced: int = 0
    #: Up to :data:`MAX_SAMPLES` missing resources, for a bounded diagnostic.
    missing_samples: list[str] = field(default_factory=list)

    def describe(self) -> str:
        """One line naming the conclusion and the counts it rests on."""
        text = (
            f"{self.conclusion.value} — {self.omitted} omitted browser bodies: "
            f"{self.published} published, {self.missing} missing, "
            f"{self.unreferenced} unreferenced"
        )
        if self.pages_unassessed:
            text += f"; {self.pages_unassessed} pages not assessed"
        if self.pages_truncated:
            text += f"; {self.pages_truncated} pages with truncated omission lists"
        return text


def omission_records(
    diagnostics: Any, sort_query: bool, strip_www: bool
) -> tuple[list[BodyOmissionRecord], int, bool]:
    """A render's omitted bodies as records, with the engine's total and cut flag."""
    records = [
        BodyOmissionRecord(
            url=omission.url,
            asset_key=collected_cache_key(omission.url, sort_query, strip_www) or "",
            resource_type=omission.resource_type,
            reason=omission.reason.as_str(),
            detail=omission.detail,
        )
        for omission in diagnostics.body_omissions
    ]
    return records, diagnostics.total_body_omission_count, diagnostics.body_omissions_truncated


def assess_omission(row: OmittedBodyRow) -> AssessedOmission:
    if row.asset_status is None:
        outcome = OmissionOutcome.UNREFERENCED
    elif row.asset_status == "done":
        outcome = OmissionOutcome.PUBLISHED
    else:
        outcome = OmissionOutcome.MISSING
    return AssessedOmission(row, outcome)


def summarize(omitted: OmittedBodies) -> RequiredResourcesSummary:
    """Conclude from the omitted bodies and the manifest state they joined to."""
    assessed = [assess_omission(row) for row in omitted.rows]
    summary = RequiredResourcesSummary(
        conclusion=RequiredResourcesConclusion.COMPLETE,
        pages_assessed=omitted.pages_assessed,
        pages_unassessed=max(omitted.pages_visited - omitted.pages_assessed, 0),
        pages_truncated=omitted.pages_truncated,
        omitted=len(assessed),
    )
    for item in assessed:
        match item.outcome:
            case OmissionOutcome.PUBLISHED:
                summary.published += 1
            case OmissionOutcome.MISSING:
                summary.missing += 1
                if item.row.url not in summary.missing_samples and len(summary.missing_samples) < MAX_SAMPLES:
                    summary.missing_samples.append(item.row.url)
            case OmissionOutcome.UNREFERENCED:
                summary.unreferenced += 1
    if summary.missing:
        summary.conclusion = RequiredResourcesConclusion.INCOMPLETE
    elif summary.published:
        summary.conclusion = RequiredResourcesConclusion.RECOVERED
    return summary
