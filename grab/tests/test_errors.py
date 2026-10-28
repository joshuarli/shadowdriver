"""The error taxonomy's wire spellings and construction helpers."""

from __future__ import annotations

from grab.errors import CrawlError, ErrorKind


def test_kind_strings_are_stable_wire_values() -> None:
    # These strings are persisted and printed; changing one is a compatibility
    # break, not a rename.
    assert {kind.name: kind.as_str() for kind in ErrorKind} == {
        "ASSET_HTTP": "asset-http",
        "ASSET_NETWORK": "asset-network",
        "ASSET_TOO_LARGE": "asset-too-large",
        "ASSET_TOO_SMALL": "asset-too-small",
        "ASSET_WRITE": "asset-write",
        "BROWSER_INFRASTRUCTURE": "browser-infrastructure",
        "FINALIZATION": "finalization",
        "HOST_BANNED": "host-banned",
        "PAGE_NOT_FOUND": "page-not-found",
        "PAGE_RENDER": "page-render",
        "PAGE_UNREACHABLE": "page-unreachable",
        "PAGE_REWRITE": "page-rewrite",
        "PAGE_WRITE": "page-write",
        "RATE_LIMITED": "rate-limited",
        "ROBOTS_DENIED": "robots-denied",
        "TIMEOUT": "timeout",
    }


def test_crawl_error_carries_optional_status() -> None:
    plain = CrawlError.new(ErrorKind.PAGE_RENDER, "no body")
    assert plain.kind is ErrorKind.PAGE_RENDER
    assert plain.reason == "no body"
    assert plain.http_status is None

    with_status = CrawlError.with_status(ErrorKind.ASSET_HTTP, "404", 404)
    assert with_status.http_status == 404
