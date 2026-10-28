"""Typed generic classification of rendered HTML.

Port of ``src/page/classify.rs``. WAF, browser-error, rate-limit, soft-404,
minimum-content, and CloudFront access-denied checks are web-wide behaviour
rather than platform policies.
The output is deliberately small and stable so attempt evidence can say which
generic classifier made a decision without parsing a human error string.

This module is pure: no browser, filesystem, or database access. Two details
are load-bearing because the Rust code measures *bytes*, not characters: the
minimum-content guard compares ``str::len``, and the bounded scan window is the
first 2048 UTF-8 bytes rounded up to a code-point boundary.
"""

from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum

__all__ = [
    "Accept",
    "Blocked",
    "ChallengeKind",
    "NotFound",
    "PageDisposition",
    "Retry",
    "RetryReason",
    "classify_rendered_html",
    "looks_like_browser_error_page",
    "looks_like_cloudfront_block_page",
    "looks_like_not_found_page",
    "looks_like_rate_limit_page",
    "looks_like_waf_challenge",
]

# Byte cap for the marker scans, mirroring `prefix` (src/page/classify.rs:160).
_MAX_PREFIX_BYTES = 2048


class RetryReason(StrEnum):
    """Why a rendered document is worth another attempt."""

    TOO_SMALL = "page_too_small"
    BROWSER_ERROR_PAGE = "browser_error_page"
    RATE_LIMITED = "rate_limited"

    def as_str(self) -> str:
        """The wire spelling recorded as evidence — ``RetryReason::as_str``."""
        return self.value

    def classifier_id(self) -> str:
        """The generic classifier that made the decision.

        Rust keeps this one crate-private (``RetryReason::classifier_id``);
        it is public here because `PageDisposition.classifier_id` dispatches
        through it.
        """
        match self:
            case RetryReason.TOO_SMALL:
                return "generic.minimum_content"
            case RetryReason.BROWSER_ERROR_PAGE:
                return "generic.browser_error_page"
            case RetryReason.RATE_LIMITED:
                return "generic.rate_limit"


class ChallengeKind(StrEnum):
    """The kind of access denial or challenge interstitial that blocked a capture."""

    WAF = "waf_challenge"
    CLOUDFRONT = "cloudfront_blocked"

    def as_str(self) -> str:
        """The wire spelling recorded as evidence — ``ChallengeKind::as_str``."""
        return self.value

    def classifier_id(self) -> str:
        """Name the generic classifier that made the decision."""
        match self:
            case ChallengeKind.WAF:
                return "generic.waf_challenge"
            case ChallengeKind.CLOUDFRONT:
                return "generic.cloudfront_blocked"


@dataclass(frozen=True, slots=True)
class Accept:
    """The document is the page."""

    def classifier_id(self) -> str:
        return "generic.accept"

    def decision(self) -> str:
        return "accept"


@dataclass(frozen=True, slots=True)
class Retry:
    """Capture the page again, for the recorded reason."""

    reason: RetryReason

    def classifier_id(self) -> str:
        return self.reason.classifier_id()

    def decision(self) -> str:
        return "retry"


@dataclass(frozen=True, slots=True)
class NotFound:
    """The origin answered with a soft 404: a page that is not the page."""

    def classifier_id(self) -> str:
        return "generic.soft_not_found"

    def decision(self) -> str:
        return "not_found"


@dataclass(frozen=True, slots=True)
class Blocked:
    """An access-denied or challenge interstitial stands in for the document."""

    challenge: ChallengeKind

    def classifier_id(self) -> str:
        return self.challenge.classifier_id()

    def decision(self) -> str:
        return "blocked"


# A data-carrying Rust enum, so the variants are frozen dataclasses and the
# enum itself is their union — the same shape as `grab.config.Subdomains`.
# Every variant carries both `classifier_id()` and `decision()`, so callers can
# read either without knowing which variant they hold.
type PageDisposition = Accept | Retry | NotFound | Blocked


def classify_rendered_html(html: str, minimum_bytes: int) -> PageDisposition:
    """Classify one rendered document. Check order is part of the contract."""
    # Rate-limit documents are often deliberately tiny (the historical
    # DigitalFire response was 81 bytes). Classify that semantic marker before
    # the generic size guard so it reaches origin backoff rather than being
    # treated as an ordinary undersized-render retry.
    if looks_like_rate_limit_page(html):
        return Retry(reason=RetryReason.RATE_LIMITED)
    if looks_like_cloudfront_block_page(html):
        return Blocked(challenge=ChallengeKind.CLOUDFRONT)
    if _byte_len(html) < minimum_bytes:
        return Retry(reason=RetryReason.TOO_SMALL)
    if looks_like_browser_error_page(html):
        return Retry(reason=RetryReason.BROWSER_ERROR_PAGE)
    if looks_like_waf_challenge(html):
        return Blocked(challenge=ChallengeKind.WAF)
    if looks_like_not_found_page(html):
        return NotFound()
    return Accept()


def looks_like_browser_error_page(html: str) -> bool:
    """Chromium's own error document has enough bytes to resemble a page but no
    site content. The class marker is its stable signal.

    Unlike the marker scans below, this one reads the whole document.
    """
    return 'class="neterror"' in html


def looks_like_cloudfront_block_page(html: str) -> bool:
    """Recognize CloudFront's generated 403 document, not site-authored errors.

    The combined markers distinguish the CDN's access-denied template from an
    ordinary page that mentions CloudFront or a forbidden resource.
    """
    head = _prefix(html).lower()
    return (
        "403 error" in head
        and "the request could not be satisfied" in head
        and "request blocked" in head
        and "generated by cloudfront (cloudfront)" in head
    )


def looks_like_waf_challenge(html: str) -> bool:
    """Generic Cloudflare/DataDome/Turnstile/reCAPTCHA challenge markers.

    Cap the scan because every rendered page crosses this classifier.
    """
    head = _prefix(html)
    return (
        "<title>Just a moment...</title>" in head
        or "challenges.cloudflare.com" in head
        or "cf-turnstile" in head
        or "captcha-delivery.com" in head
        or "protected by datadome" in head
        or "geo.captcha-delivery" in head
        or "g-recaptcha" in head
        or "recaptcha/api.js" in head
        or "google.com/recaptcha" in head
    )


def looks_like_not_found_page(html: str) -> bool:
    """Common soft-404 markers, scanned in the document's first 2048 bytes."""
    head = _prefix(html)
    return (
        "<title>404 Not" in head
        or "<title>404 Page" in head
        or "<title>404 -" in head
        or "<title>404 |" in head
        or "<title>404</title>" in head
        or "<title>Page not found" in head
        or "<title>Not Found</title>" in head
        or "<title>Error 404" in head
        or "<hr><center>nginx" in head
        or "The requested URL was not found" in head
    )


def looks_like_rate_limit_page(html: str) -> bool:
    """Rate-limit and throttle markers, scanned in the first 2048 bytes."""
    head = _prefix(html)
    return (
        "Too many requests" in head
        or "too many requests" in head
        or "Rate limit" in head
        or "rate limit" in head
        or "503 Service Temporarily Unavailable" in head
        or "503 Service Unavailable" in head
        or "Request was throttled" in head
        or "Access Denied - Too Many" in head
        or "<title>429 Too Many Requests</title>" in head
    )


def _byte_len(html: str) -> int:
    """``str::len`` — UTF-8 bytes, not Python's code-point count."""
    return len(html.encode("utf-8"))


def _prefix(html: str) -> str:
    """The document's first 2048 UTF-8 bytes, extended to a code-point boundary.

    Mirrors ``prefix`` (src/page/classify.rs:160): Rust bounds the scan by
    *bytes* and rounds up to the next ``char`` boundary with
    ``ceil_char_boundary``, so a multi-byte character straddling byte 2048 is
    kept rather than split. Python slices by code point, so the encode/decode
    here is what makes the window match.
    """
    # Slice a 2048-character window before encoding: N characters always encode
    # to at least N bytes, so the first 2048 bytes are inside it, and a large
    # document is never encoded in full.
    window = html[:_MAX_PREFIX_BYTES]
    data = window.encode("utf-8")
    if len(data) <= _MAX_PREFIX_BYTES:
        return window
    end = _MAX_PREFIX_BYTES
    # A byte with the high bits `10` continues a UTF-8 sequence; keep going
    # until the window ends on a sequence boundary.
    while end < len(data) and data[end] & 0xC0 == 0x80:
        end += 1
    return data[:end].decode("utf-8")
