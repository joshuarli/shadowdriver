"""The error taxonomy shared by the scheduler database, stats, and CLI output.

Port of ``src/errors.rs``. ``ErrorKind.as_str()`` strings are a wire contract:
they appear in CLI output, in run summaries, and in persisted evidence, so the
spelling of every value matters and must not be "cleaned up".
"""

from __future__ import annotations

import enum
from dataclasses import dataclass

from grab.asset.download import DownloadError, NetworkErrorKind


class ErrorKind(enum.StrEnum):
    """Why a page or asset failed. Values mirror ``ErrorKind::as_str``.

    A ``StrEnum`` so a kind compares equal to its wire spelling. The Rust side
    stores these as TEXT and accepts them as ``&str`` in several signatures, so
    callers may pass either the member or the plain string.
    """

    ASSET_HTTP = "asset-http"
    ASSET_NETWORK = "asset-network"
    ASSET_TOO_LARGE = "asset-too-large"
    ASSET_TOO_SMALL = "asset-too-small"
    ASSET_WRITE = "asset-write"
    BROWSER_INFRASTRUCTURE = "browser-infrastructure"
    FINALIZATION = "finalization"
    HOST_BANNED = "host-banned"
    PAGE_NOT_FOUND = "page-not-found"
    PAGE_RENDER = "page-render"
    PAGE_UNREACHABLE = "page-unreachable"
    PAGE_REWRITE = "page-rewrite"
    PAGE_WRITE = "page-write"
    RATE_LIMITED = "rate-limited"
    ROBOTS_DENIED = "robots-denied"
    TIMEOUT = "timeout"

    def as_str(self) -> str:
        return self.value


@dataclass(slots=True)
class CrawlError:
    """One failure with the reason text and optional HTTP status that caused it."""

    kind: ErrorKind
    reason: str
    http_status: int | None = None

    @classmethod
    def new(cls, kind: ErrorKind, reason: str) -> CrawlError:
        return cls(kind=kind, reason=reason)

    @classmethod
    def with_status(cls, kind: ErrorKind, reason: str, http_status: int) -> CrawlError:
        return cls(kind=kind, reason=reason, http_status=http_status)

    @classmethod
    def from_download_error(cls, error: DownloadError) -> CrawlError:
        """Map an ``asset.download.DownloadError`` onto this taxonomy."""
        status = error.code if error.variant == "http" else None
        return cls(kind=kind_from_download_error(error), reason=str(error), http_status=status)


def kind_from_download_error(error: DownloadError) -> ErrorKind:
    """Port of ``ErrorKind::from_download_error``. Order of the checks matters:
    ``network`` is the fallback within the network variant, and an unrecognised
    variant lands on ``ASSET_NETWORK`` as the Rust match arm does."""
    match error.variant:
        case "http":
            return ErrorKind.ASSET_HTTP
        case "too_large":
            return ErrorKind.ASSET_TOO_LARGE
        case "too_small":
            return ErrorKind.ASSET_TOO_SMALL
        case "timeout":
            return ErrorKind.TIMEOUT
        case "host_banned":
            return ErrorKind.HOST_BANNED
        case "network":
            return ErrorKind.ASSET_WRITE if error.kind is NetworkErrorKind.WRITE else ErrorKind.ASSET_NETWORK
        case _:
            return ErrorKind.ASSET_NETWORK
