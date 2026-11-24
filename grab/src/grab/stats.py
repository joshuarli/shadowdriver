"""Live counters of a run, read by the CLI progress ticker.

Port of ``src/stats.rs``. The Rust version uses atomics because its workers run
on a multi-threaded executor. Here every mutation happens on the event loop, so
plain integers are correct; the ``Snapshot`` handed to the ticker is a copy and
can be read from anywhere.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import TYPE_CHECKING

from grab.errors import ErrorKind

if TYPE_CHECKING:
    from grab.finalize import FinalizationSummary
    from grab.required import RequiredResourcesSummary

# Keep the recorded-failure list bounded so a pathological crawl cannot grow it
# without limit. Mirrors ``config::MAX_RECORDED_FAILURES``.
MAX_RECORDED_FAILURES = 100


@dataclass(slots=True)
class Failure:
    """One thing that went wrong, kept for the end-of-run report."""

    kind: ErrorKind
    url: str
    referer: str
    reason: str


@dataclass(slots=True)
class Progress:
    """Snapshot of a run for display."""

    pages: int = 0
    page_paths: int = 0
    pages_linked: int = 0
    assets: int = 0
    asset_skipped: int = 0
    page_errors: int = 0
    asset_errors: int = 0
    skipped: int = 0
    browser_failures: int = 0
    rate_limit_waits: int = 0


@dataclass(slots=True)
class RunResult:
    """Final outcome returned by a site run."""

    progress: Progress
    out_dir: str
    failures: list[Failure] = field(default_factory=list)
    finalization: FinalizationSummary | None = None
    required_resources: RequiredResourcesSummary | None = None


class Stats:
    """Counters for one site run."""

    __slots__ = (
        "_asset_errors",
        "_asset_skipped",
        "_assets",
        "_browser_failures",
        "_failures",
        "_page_errors",
        "_page_paths",
        "_pages",
        "_pages_linked",
        "_rate_limit_waits",
        "_seen_path",
        "_skipped",
    )

    def __init__(self) -> None:
        self._pages = 0
        self._page_paths = 0
        self._pages_linked = 0
        self._assets = 0
        self._asset_skipped = 0
        self._page_errors = 0
        self._asset_errors = 0
        self._skipped = 0
        self._browser_failures = 0
        self._rate_limit_waits = 0
        self._seen_path: set[str] = set()
        self._failures: list[Failure] = []

    def record_page(self, path_key: str, deduped: bool) -> None:
        """Count a freshly written page.

        Every write bumps ``pages``; the first write for a given
        query-stripped path also bumps ``page_paths``, and a write that
        deduplicated onto an existing hard link also bumps ``pages_linked``.
        """
        self._pages += 1
        if deduped:
            self._pages_linked += 1
        if path_key not in self._seen_path:
            self._seen_path.add(path_key)
            self._page_paths += 1

    def record_asset(self) -> None:
        self._assets += 1

    def record_asset_skipped(self) -> None:
        self._asset_skipped += 1

    def record_page_error(self) -> None:
        self._page_errors += 1

    def record_asset_error(self) -> None:
        self._asset_errors += 1

    def record_skipped(self) -> None:
        self._skipped += 1

    def record_browser_failure(self) -> None:
        """Count a render that failed for browser infrastructure, including attempts later retried."""
        self._browser_failures += 1

    def record_rate_limit_wait(self) -> None:
        """Count a backoff the origin's rate limiting imposed."""
        self._rate_limit_waits += 1

    def record_failure(self, failure: Failure) -> None:
        if len(self._failures) < MAX_RECORDED_FAILURES:
            self._failures.append(failure)

    def snapshot(self) -> Progress:
        return Progress(
            pages=self._pages,
            page_paths=self._page_paths,
            pages_linked=self._pages_linked,
            assets=self._assets,
            asset_skipped=self._asset_skipped,
            page_errors=self._page_errors,
            asset_errors=self._asset_errors,
            skipped=self._skipped,
            browser_failures=self._browser_failures,
            rate_limit_waits=self._rate_limit_waits,
        )

    def recorded_failures(self) -> list[Failure]:
        return list(self._failures)
