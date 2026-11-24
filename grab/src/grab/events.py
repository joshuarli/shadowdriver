"""Machine-readable crawl events for ``--events PATH``.

The CLI writes one JSON object per line (JSONL) and flushes after every record so
an operator can tail the file while the crawl is running. Every record shape is
defined once here; call sites use the typed constructors on :class:`EventWriter`
instead of assembling dictionaries.

The schema is versioned by the ``started`` record. A consumer should ignore
record types it does not know rather than fail the crawl.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path
from typing import Literal, Protocol, TextIO

__all__ = [
    "EventWriter",
    "Finished",
    "InteractionReason",
    "NeedsInteraction",
    "Outcome",
    "Progress",
    "Resumed",
    "Started",
]

type Outcome = Literal["succeeded", "failed", "cancelled", "interrupted"]
type InteractionReason = Literal["login", "challenge"]


@dataclass(frozen=True, slots=True)
class Started:
    """The first record of an invocation."""

    urls: tuple[str, ...]
    out: str
    version: int = 1

    def as_object(self) -> dict[str, object]:
        return {
            "type": "started",
            "version": self.version,
            "urls": list(self.urls),
            "out": self.out,
        }


@dataclass(frozen=True, slots=True)
class Progress:
    """A completion snapshot, emitted when a page or asset finishes."""

    pages_done: int
    pages_queued: int
    assets_done: int
    browser_failures: int
    rate_limit_waits: int

    def as_object(self) -> dict[str, object]:
        return {
            "type": "progress",
            "pages_done": self.pages_done,
            "pages_queued": self.pages_queued,
            "assets_done": self.assets_done,
            "browser_failures": self.browser_failures,
            "rate_limit_waits": self.rate_limit_waits,
        }


@dataclass(frozen=True, slots=True)
class NeedsInteraction:
    """The crawl paused because a human must act in the attached browser."""

    reason: InteractionReason
    url: str

    def as_object(self) -> dict[str, object]:
        return {"type": "needs_interaction", "reason": self.reason, "url": self.url}


@dataclass(frozen=True, slots=True)
class Resumed:
    """A previously announced interaction pause was released."""

    def as_object(self) -> dict[str, object]:
        return {"type": "resumed"}


@dataclass(frozen=True, slots=True)
class Finished:
    """The final record, emitted exactly once by the coordinator."""

    outcome: Outcome
    detail: str

    def as_object(self) -> dict[str, object]:
        return {"type": "finished", "outcome": self.outcome, "detail": self.detail}


type Event = Started | Progress | NeedsInteraction | Resumed | Finished


class _Record(Protocol):
    def as_object(self) -> dict[str, object]: ...


class EventWriter:
    """A JSONL event sink that flushes after every record."""

    __slots__ = ("_handle",)

    def __init__(self, handle: TextIO) -> None:
        self._handle = handle

    @classmethod
    def open(cls, path: str | Path) -> EventWriter:
        """Create or truncate ``path`` and return its writer."""
        return cls(Path(path).open("w", encoding="utf-8"))

    def close(self) -> None:
        self._handle.close()

    def _emit(self, record: _Record) -> None:
        self._handle.write(json.dumps(record.as_object(), ensure_ascii=False, separators=(",", ":")))
        self._handle.write("\n")
        self._handle.flush()

    def started(self, urls: tuple[str, ...] | list[str], out: str | Path) -> None:
        self._emit(Started(urls=tuple(str(url) for url in urls), out=str(out)))

    def progress(
        self, pages_done: int, pages_queued: int, assets_done: int, browser_failures: int, rate_limit_waits: int
    ) -> None:
        self._emit(
            Progress(
                pages_done=pages_done,
                pages_queued=pages_queued,
                assets_done=assets_done,
                browser_failures=browser_failures,
                rate_limit_waits=rate_limit_waits,
            )
        )

    def needs_interaction(self, reason: InteractionReason, url: str) -> None:
        self._emit(NeedsInteraction(reason=reason, url=url))

    def resumed(self) -> None:
        self._emit(Resumed())

    def finished(self, outcome: Outcome, detail: str) -> None:
        self._emit(Finished(outcome=outcome, detail=detail))
