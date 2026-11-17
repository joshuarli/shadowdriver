"""Tests for `grab.asset.download`.

The first block ports every test from the ``mod tests`` block of
``src/asset/download.rs``. The rest pin the worker's contract against a real
loopback server (`support.fixture_server`): which requests reach the wire, how
long the shared per-host gate holds, what a response head is allowed to make
the downloader do, and what the caller gets back.

The Rust worker is the spec, including where its comments disagree with its
code: only HTTP 429/503 arm the setback gate, a TCP connect failure does not
(``download.rs:245-268`` versus the doc comment above ``record_host_setback``),
and this suite asserts the code.
"""

from __future__ import annotations

import asyncio
import logging
import socket
import tempfile
from datetime import timedelta
from pathlib import Path

import pytest
from support.fixture_server import FixtureServer, Request, Response

from grab import errors
from grab.asset.download import (
    ASSET_BACKOFF_CAP,
    BACKOFF_EXPONENT_CAP,
    RATE_LIMIT_INITIAL_BACKOFF,
    RATE_LIMIT_MAX_BACKOFF,
    AssetResult,
    CollectedAsset,
    Downloader,
    DownloadError,
    DownloadTimeoutError,
    FileBody,
    HeadCacheEntry,
    HostBannedError,
    HostRateState,
    MemoryBody,
    NetworkError,
    NetworkErrorKind,
    ResponseHeader,
    ResponseMetadata,
    StatusError,
    TooLargeError,
    TooSmallError,
    backoff,
    collected_cache_key,
    force_fallback,
    is_css_response,
    is_transient,
    looks_like_html_error_page,
    parse_retry_after,
)
from grab.urlx import Url

USER_AGENT = "grab-test/0.1"

CSS_BODY = b"body { color: red; }"
JS_BODY = b"console.log('hi');"

@pytest.fixture
async def servers():
    """Factory for `FixtureServer`s that are closed at test exit."""
    created: list[FixtureServer] = []

    async def make(routes: dict[str, Response] | None = None) -> FixtureServer:
        server = await FixtureServer(routes).start()
        created.append(server)
        return server

    yield make
    for server in created:
        await server.aclose()


@pytest.fixture
async def downloaders():
    """Factory for `Downloader`s that are closed at test exit.

    The ambient values are the ones the Rust tests used; a test overrides just
    the keyword arguments it is about.
    """
    created: list[Downloader] = []

    async def make(
        *,
        user_agent: str = USER_AGENT,
        timeout: float = 5.0,
        max_bytes: int = 0,
        min_bytes: int = 0,
        ban_threshold: int = 0,
        max_per_host: int = 4,
        # Tests drive one scheme on purpose: the https-first probe doubles the
        # request count and is exercised by its own test.
        http_only: bool = True,
    ) -> Downloader:
        downloader = Downloader(user_agent, timeout, max_bytes, min_bytes, ban_threshold, max_per_host, http_only)
        created.append(downloader)
        return downloader

    yield make
    for downloader in created:
        await downloader.aclose()


def url_of(server: FixtureServer, path: str) -> Url:
    """The parsed URL for ``path`` on ``server``."""
    return Url.parse(server.url(path))


def temp_files() -> set[str]:
    """Names of the downloader's temp files currently on disk."""
    return {path.name for path in Path(tempfile.gettempdir()).glob("grab-dl-*")}


def unused_port() -> int:
    """A loopback port with no listener behind it."""
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def test_rate_limit_constants_match_the_config() -> None:
    """The four delays come from ``config.rs:500-516``."""
    assert RATE_LIMIT_INITIAL_BACKOFF.total_seconds() == 10
    assert RATE_LIMIT_MAX_BACKOFF.total_seconds() == 120
    assert ASSET_BACKOFF_CAP.total_seconds() == 300
    assert BACKOFF_EXPONENT_CAP == 8


# --------------------------------------------------------------------------
# Ports of src/asset/download.rs's mod tests
# --------------------------------------------------------------------------


def test_backoff_range() -> None:
    """Port of ``test_backoff_range``.

    Sampled rather than asserted once: the jitter is a coin flip on top of the
    exponential, and a sign error only shows up across samples.
    """
    for _ in range(200):
        first = backoff(1).total_seconds()
        third = backoff(3).total_seconds()
        assert first >= 0.5, first
        assert first <= 1.5, first
        assert third >= 2.0, third
        assert third <= 6.0, third


def test_backoff_capped() -> None:
    """Port of ``test_backoff_capped``."""
    for attempt in (30, 1000):
        assert backoff(attempt).total_seconds() <= 450.0


def test_looks_like_html_error_page() -> None:
    """Port of ``test_looks_like_html_error_page``, plus its boundaries."""
    assert looks_like_html_error_page(b" \n <html><body>404</body></html>", "text/css")
    assert not looks_like_html_error_page(b"body { color: red; }", "text/css")

    # The check is on the first non-whitespace bytes after the content type is
    # ruled out, and it needs five of them.
    assert looks_like_html_error_page(b"<!DOC", "")
    assert not looks_like_html_error_page(b"<!DO", "")
    assert looks_like_html_error_page(b"<HTML>", "application/json")
    # Real HTML is what the content type is for; whitespace-only is not a page;
    # \v is whitespace in Python but not in Rust's is_ascii_whitespace.
    assert not looks_like_html_error_page(b"<html>", "text/html")
    assert not looks_like_html_error_page(b"<html>", "application/xhtml+xml")
    assert not looks_like_html_error_page(b"", "text/css")
    assert not looks_like_html_error_page(b"   \n\t", "text/css")
    assert not looks_like_html_error_page(b"\x0b<html>x", "text/css")


# --------------------------------------------------------------------------
# Retry-After parsing and the setback arithmetic
# --------------------------------------------------------------------------


def retry_after_header(value: str) -> ResponseMetadata:
    """A 429 metadata carrying one ``Retry-After`` value."""
    return ResponseMetadata(status=429, headers=(ResponseHeader("retry-after", value),))


def test_parse_retry_after_accepts_bare_integer_seconds_only() -> None:
    """``parse_retry_after`` is Rust's ``str::parse::<u64>`` after a trim."""
    assert parse_retry_after(retry_after_header("7")) == timedelta(seconds=7)
    assert parse_retry_after(retry_after_header("  7  ")) == timedelta(seconds=7)
    assert parse_retry_after(retry_after_header("+3")) == timedelta(seconds=3)
    assert parse_retry_after(retry_after_header("0")) == timedelta(seconds=0)
    assert parse_retry_after(ResponseMetadata(status=429)) is None


@pytest.mark.parametrize(
    "value",
    [
        "Wed, 21 Oct 2015 07:28:00 GMT",  # the HTTP-date form is not parsed at all
        "-1",
        "1.5",
        "1 2",
        "0x10",
        "abc",
        "",
        "١٢",  # non-ASCII digits
        "99999999999999999999",  # u64 overflow
    ],
)
def test_parse_retry_after_rejects_everything_else(value: str) -> None:
    """Malformed values fall back to the exponential default, not to zero."""
    assert parse_retry_after(retry_after_header(value)) is None


async def test_record_host_setback_grows_exponentially_and_caps(downloaders) -> None:
    """Base delay x 2^(setbacks-1), capped at `RATE_LIMIT_MAX_BACKOFF`."""
    downloader = await downloaders(ban_threshold=0)
    plain = Url.parse("http://plain.test/x")
    hinted = Url.parse("http://hinted.test/x")

    def armed(url: Url) -> float:
        state = downloader.host_rates[url.host or ""]
        return state.next_allowed - asyncio.get_running_loop().time()

    for setbacks, expected in enumerate([10.0, 20.0, 40.0, 80.0, 120.0, 120.0, 120.0], start=1):
        downloader.record_host_setback(plain, None)
        assert downloader.host_rates["plain.test"].consecutive_setbacks == setbacks
        assert armed(plain) == pytest.approx(expected, abs=0.05)

    # Retry-After replaces the base; the doubling and the cap still apply.
    for expected in [5.0, 10.0, 20.0, 40.0, 80.0, 120.0, 120.0]:
        downloader.record_host_setback(hinted, timedelta(seconds=5))
        assert armed(hinted) == pytest.approx(expected, abs=0.05)

    # A hint above the cap saturates rather than overflowing.
    downloader.record_host_setback(hinted, timedelta(seconds=3600))
    assert armed(hinted) == pytest.approx(120.0, abs=0.05)


async def test_record_host_setback_bans_at_the_threshold(downloaders, caplog) -> None:
    """At `ban_threshold` the host is banned, its rate entry dropped, and the
    operator warned (``download.rs:319-329``)."""
    downloader = await downloaders(ban_threshold=3)
    url = Url.parse("http://banned.test/x")

    with caplog.at_level(logging.WARNING, logger="grab.cloner.progress"):
        downloader.record_host_setback(url, None)
        downloader.record_host_setback(url, None)
        assert downloader.banned_hosts == set()
        assert downloader.host_rates["banned.test"].consecutive_setbacks == 2

        downloader.record_host_setback(url, None)

    assert downloader.banned_hosts == {"banned.test"}
    assert "banned.test" not in downloader.host_rates
    assert "host banned: banned.test after 3 consecutive failures" in caplog.text


async def test_ban_threshold_zero_disables_banning_but_not_backoff(downloaders) -> None:
    """``ban_threshold = 0`` means "never ban", not "no setback state"."""
    downloader = await downloaders(ban_threshold=0)
    url = Url.parse("http://busy.test/x")
    for _ in range(10):
        downloader.record_host_setback(url, None)
    assert downloader.banned_hosts == set()
    assert downloader.host_rates["busy.test"].consecutive_setbacks == 10


async def test_record_host_success_eases_the_setback_count(downloaders) -> None:
    """A success decrements, and the entry disappears at zero."""
    downloader = await downloaders(ban_threshold=0)
    url = Url.parse("http://recovering.test/x")

    downloader.record_host_success(url)  # unknown host: nothing to ease
    assert downloader.host_rates == {}

    downloader.record_host_setback(url, None)
    downloader.record_host_setback(url, None)
    downloader.record_host_success(url)
    assert downloader.host_rates["recovering.test"].consecutive_setbacks == 1

    downloader.record_host_success(url)
    assert downloader.host_rates == {}


async def test_wait_host_gate_sleeps_until_the_window_opens(downloaders) -> None:
    """The gate sleeps out the remaining window plus up to that much jitter,
    and does not sleep once the window has passed (``download.rs:271``)."""
    downloader = await downloaders(ban_threshold=0)
    url = Url.parse("http://gated.test/x")
    loop = asyncio.get_running_loop()

    started = loop.time()
    downloader.host_rates["gated.test"] = HostRateState(next_allowed=started + 0.2, consecutive_setbacks=1)
    await downloader.wait_host_gate(url)
    assert 0.2 <= loop.time() - started <= 0.45

    downloader.host_rates["gated.test"] = HostRateState(next_allowed=loop.time() - 1.0, consecutive_setbacks=1)
    started = loop.time()
    await downloader.wait_host_gate(url)
    assert loop.time() - started < 0.05


# --------------------------------------------------------------------------
# Status classification
# --------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("status", "transient"),
    [
        (403, True),
        (408, True),
        (425, True),
        (429, True),
        (500, True),
        (502, True),
        (503, True),
        (400, False),
        (401, False),
        (404, False),
        (410, False),
        (451, False),
    ],
)
async def test_status_classification(servers, downloaders, status: int, transient: bool) -> None:
    """403/429/408/425 and every 5xx are transient; the rest of 4xx is not
    (``download.rs:561-573``)."""
    server = await servers({"/asset": Response(status=status, body=b"nope", content_type="text/plain")})
    downloader = await downloaders(ban_threshold=0)
    with pytest.raises(StatusError) as caught:
        await downloader.get(url_of(server, "/asset"), "")
    assert caught.value.variant == "http"
    assert caught.value.code == status
    assert caught.value.retry_after is None
    assert is_transient(caught.value) is transient
    assert downloader.banned_hosts == set()


async def test_retry_after_seconds_drive_the_setback_delay(servers, downloaders) -> None:
    """A 429's ``Retry-After`` becomes the gate's delay (``download.rs:257``)."""
    server = await servers(
        {"/limited": Response(status=429, body=b"", content_type=None, headers=(("Retry-After", "7"),))}
    )
    downloader = await downloaders(ban_threshold=0)
    loop = asyncio.get_running_loop()
    started = loop.time()
    with pytest.raises(StatusError) as caught:
        await downloader.get(url_of(server, "/limited"), "")
    assert caught.value.retry_after == timedelta(seconds=7)
    state = downloader.host_rates["127.0.0.1"]
    assert state.consecutive_setbacks == 1
    assert state.next_allowed - started == pytest.approx(7.0, abs=0.5)


async def test_malformed_retry_after_arms_the_default_backoff(servers, downloaders) -> None:
    """An unparseable date-form ``Retry-After`` on a 503 falls back to 10 s."""
    server = await servers(
        {
            "/limited": Response(
                status=503,
                body=b"",
                content_type=None,
                headers=(("Retry-After", "Wed, 21 Oct 2015 07:28:00 GMT"),),
            )
        }
    )
    downloader = await downloaders(ban_threshold=0)
    loop = asyncio.get_running_loop()
    started = loop.time()
    with pytest.raises(StatusError) as caught:
        await downloader.get(url_of(server, "/limited"), "")
    assert caught.value.retry_after is None
    assert downloader.host_rates["127.0.0.1"].next_allowed - started == pytest.approx(
        RATE_LIMIT_INITIAL_BACKOFF.total_seconds(), abs=0.5
    )


async def test_redirects_are_returned_as_content_and_never_followed(servers, downloaders) -> None:
    """A 3xx is below the error threshold, so the body is the asset.

    The transport never follows redirects (``http.rs``), so a redirect target
    is never fetched and the caller sees the hop in the metadata.
    """
    server = await servers(
        {
            "/moved": Response(status=302, body=b"moved along", content_type="text/plain").with_headers(
                location="/target"
            ),
            "/target": Response(body=b"target body"),
        }
    )
    downloader = await downloaders()
    result = await downloader.get(url_of(server, "/moved"), "")
    assert isinstance(result.body, MemoryBody)
    assert result.body.data == b"moved along"
    assert result.metadata.status == 302
    assert result.header("location") == "/target"
    assert server.hits("/target") == 0


# --------------------------------------------------------------------------
# Body policy: size caps, error pages, CSS
# --------------------------------------------------------------------------


async def test_oversize_content_length_is_rejected_before_the_body(servers, downloaders) -> None:
    """A declared ``Content-Length`` over the cap fails the fetch outright
    (``download.rs:539-546``)."""
    server = await servers({"/big": Response(body=b"z" * 100, content_type="application/octet-stream")})
    downloader = await downloaders(max_bytes=50)
    with pytest.raises(TooLargeError) as caught:
        await downloader.get(url_of(server, "/big"), "")
    assert caught.value.variant == "too_large"
    assert is_transient(caught.value) is False
    assert downloader.host_rates == {}


async def test_oversize_streamed_body_is_rejected_without_content_length(servers, downloaders) -> None:
    """The cap is enforced while streaming too, and the temp file is removed."""
    before = temp_files()
    server = await servers(
        {"/big.js": Response(body=b"z" * 100, content_type="application/javascript", chunked=True)}
    )
    downloader = await downloaders(max_bytes=50)
    with pytest.raises(TooLargeError):
        await downloader.get(url_of(server, "/big.js"), "")
    assert temp_files() == before


@pytest.mark.parametrize("sizes, cap, succeeds", [
    ([99], 100, True), ([50, 50], 100, True),
    ([101], 100, False), ([50, 51], 100, False),
    ([100, 1], 100, False), ([40, 40, 40], 100, False),
    ([40, 40, 40], 0, True),
])
async def test_buffer_cap_preserves_or_rejects_complete_body(sizes, cap, succeeds, downloaders) -> None:
    class ResponseChunks:
        status = 200
        http_version = "HTTP/1.1"
        headers = ResponseMetadata(status=200)

        def header(self, name):
            return "text/css" if name == "content-type" else None

        async def aiter_bytes(self):
            for size in sizes:
                yield b"c" * size

    downloader = await downloaders(max_bytes=cap)
    if succeeds:
        result = await downloader._read(ResponseChunks(), Url.parse("https://example.com/a.css"))
        assert result.body.data == b"c" * sum(sizes)
    else:
        with pytest.raises(TooLargeError):
            await downloader._read(ResponseChunks(), Url.parse("https://example.com/a.css"))


async def test_oversize_streamed_body_leaves_no_partial_temp_file(servers, downloaders) -> None:
    """Oversize during the streamed path deletes the partial file
    (``download.rs:650``)."""
    before = temp_files()
    server = await servers(
        {"/big.bin": Response(body=b"z" * 4096, content_type="application/octet-stream", chunked=True)}
    )
    downloader = await downloaders(max_bytes=1024)
    with pytest.raises(TooLargeError):
        await downloader.get(url_of(server, "/big.bin"), "")
    assert temp_files() == before


async def test_html_error_page_served_as_css_is_a_rate_limit_signal(servers, downloaders) -> None:
    """A 200 whose body is an error page becomes a 429 (``download.rs:612``),
    which then arms the setback gate like any other 429."""
    server = await servers(
        {"/fake.css": Response(body=b"<html><body>slow down</body></html>", content_type="text/css")}
    )
    downloader = await downloaders(max_bytes=1024, ban_threshold=0)
    with pytest.raises(StatusError) as caught:
        await downloader.get(url_of(server, "/fake.css"), "")
    assert caught.value.code == 429
    assert caught.value.retry_after is None
    assert is_transient(caught.value)
    assert downloader.host_rates["127.0.0.1"].consecutive_setbacks == 1


async def test_html_error_page_streamed_to_a_file_is_a_rate_limit_signal(servers, downloaders) -> None:
    """The streamed path sniffs the file it wrote, then unlinks it."""
    before = temp_files()
    server = await servers(
        {"/fake.js": Response(body=b"<html>denied</html>", content_type="application/javascript")}
    )
    downloader = await downloaders(max_bytes=1024, ban_threshold=0)
    with pytest.raises(StatusError) as caught:
        await downloader.get(url_of(server, "/fake.js"), "")
    assert caught.value.code == 429
    assert temp_files() == before


async def test_html_error_page_padded_past_one_read_is_still_a_rate_limit_signal(
    servers, downloaders
) -> None:
    """The sniff reads until it can decide, not a fixed number of bytes.

    A CDN that pads its rate-limit page past 4 KiB of newlines is classified
    the same way the Rust classifies it — it reads the whole file back — instead
    of being stored as an asset body while the host keeps rate-limiting.
    """
    body = b"\n" * 8192 + b"<!DOCTYPE html><html><body>slow down</body></html>"
    before = temp_files()
    server = await servers({"/padded.js": Response(body=body, content_type="application/javascript")})
    downloader = await downloaders(max_bytes=1024 * 1024, ban_threshold=0)
    with pytest.raises(StatusError) as caught:
        await downloader.get(url_of(server, "/padded.js"), "")
    assert caught.value.code == 429
    assert temp_files() == before


async def test_genuine_asset_bodies_are_not_flagged(servers, downloaders) -> None:
    """A real CSS body and a real HTML body both come back as content."""
    server = await servers(
        {
            "/real.css": Response(body=CSS_BODY, content_type="text/css"),
            "/page.html": Response(body=b"<html><body>hi</body></html>", content_type="text/html"),
        }
    )
    downloader = await downloaders()
    css = await downloader.get(url_of(server, "/real.css"), "")
    page = await downloader.get(url_of(server, "/page.html"), "")
    assert isinstance(css.body, MemoryBody)
    assert css.body.data == CSS_BODY
    assert page.body.data == b"<html><body>hi</body></html>"


@pytest.mark.parametrize(
    ("content_type", "path", "target", "is_css"),
    [
        ("text/css", "/style", "/style", True),
        ("text/css; charset=utf-8", "/style", "/style", True),
        ("application/javascript", "/style.css", "/style.css", True),
        ("application/javascript", "/style.CSS", "/style.CSS", False),
        ("text/plain", "/style.min.css", "/style.min.css?v=2", True),
        ("text/plain", "/style", "/style", False),
    ],
)
async def test_css_detection(
    servers, downloaders, content_type: str, path: str, target: str, is_css: bool
) -> None:
    """CSS is content type or last path segment, case-sensitively
    (``download.rs:577``); the query string is not part of the test."""
    server = await servers({path: Response(body=CSS_BODY, content_type=content_type)})
    downloader = await downloaders()
    result = await downloader.get(url_of(server, target), "")
    assert result.is_css is is_css
    assert result.content_type == content_type


@pytest.mark.parametrize(
    ("content_type", "path", "expected"),
    [
        ("text/css", "/style.css", True),
        ("text/css", "/style", True),
        ("text/css; charset=utf-8", "/style", True),
        ("text/plain", "/style.css", True),
        ("text/plain", "/style.CSS", False),
        ("text/plain", "/style", False),
    ],
)
def test_is_css_response(content_type: str, path: str, expected: bool) -> None:
    assert is_css_response(content_type, Url.parse(f"http://host{path}")) is expected


async def test_non_css_bodies_stream_to_a_temp_file(servers, downloaders) -> None:
    """With a size cap and a non-CSS body, bytes go to a caller-owned file
    (``download.rs:577``)."""
    server = await servers({"/app.js": Response(body=JS_BODY, content_type="application/javascript")})
    downloader = await downloaders(max_bytes=1024)
    result = await downloader.get(url_of(server, "/app.js"), "")
    assert isinstance(result.body, FileBody)
    assert result.body.path.parent == Path(tempfile.gettempdir())
    assert result.body.path.name.startswith("grab-dl-")
    assert result.body.path.read_bytes() == JS_BODY
    result.body.path.unlink()


async def test_without_a_size_cap_everything_is_buffered(servers, downloaders) -> None:
    """``max_bytes = 0`` disables streaming (and the cap): the body is memory
    (``download.rs:591``)."""
    server = await servers({"/app.js": Response(body=JS_BODY, content_type="application/javascript")})
    downloader = await downloaders(max_bytes=0)
    result = await downloader.get(url_of(server, "/app.js"), "")
    assert isinstance(result.body, MemoryBody)
    assert result.body.data == JS_BODY


async def test_metadata_carries_the_revalidation_evidence(servers, downloaders) -> None:
    """The cloner reads ``etag``/``last-modified`` out of the result."""
    server = await servers(
        {
            "/asset.css": Response(
                body=CSS_BODY,
                content_type="text/css",
                headers=(("ETag", '"v1"'), ("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT")),
            )
        }
    )
    downloader = await downloaders()
    result = await downloader.get(url_of(server, "/asset.css"), "")
    assert result.metadata.status == 200
    assert result.header("etag") == '"v1"'
    assert result.header("last-modified") == "Wed, 21 Oct 2015 07:28:00 GMT"
    assert result.header("content-type") == "text/css"


# --------------------------------------------------------------------------
# Transport failures
# --------------------------------------------------------------------------


async def test_slow_response_times_out(servers, downloaders) -> None:
    """The per-request deadline is the caller's, not the socket's
    (``download.rs:463``)."""
    server = await servers({"/slow.css": Response(body=CSS_BODY, content_type="text/css", delay=5.0)})
    downloader = await downloaders(timeout=0.25)
    loop = asyncio.get_running_loop()
    started = loop.time()
    with pytest.raises(DownloadTimeoutError) as caught:
        await downloader.get(url_of(server, "/slow.css"), "")
    elapsed = loop.time() - started
    assert elapsed < 2.0
    assert caught.value.variant == "timeout"
    assert is_transient(caught.value)


async def test_truncated_body_is_a_read_error(servers, downloaders) -> None:
    """A connection that dies mid-body is a read failure, not a status or a
    timeout (``download.rs:598``)."""
    server = await servers(
        {"/cut.css": Response(body=b"a" * 64, content_type="text/css", truncate=True)}
    )
    downloader = await downloaders()
    with pytest.raises(NetworkError) as caught:
        await downloader.get(url_of(server, "/cut.css"), "")
    assert caught.value.variant == "network"
    assert caught.value.kind is NetworkErrorKind.READ
    assert is_transient(caught.value)


async def test_truncated_streamed_body_leaves_no_temp_file(servers, downloaders) -> None:
    """A read failure during streaming cleans up the partial file."""
    before = temp_files()
    server = await servers(
        {"/cut.js": Response(body=b"a" * 4096, content_type="application/javascript", truncate=True)}
    )
    downloader = await downloaders(max_bytes=1024 * 1024)
    with pytest.raises(NetworkError) as caught:
        await downloader.get(url_of(server, "/cut.js"), "")
    assert caught.value.kind is NetworkErrorKind.READ
    assert temp_files() == before


async def test_unexpected_body_error_is_a_transient_read_error(downloaders) -> None:
    """A non-httpx failure mid-body is still a retryable read error.

    A server-side HTTP/2 GOAWAY surfaces here as a raw ``h2`` protocol error
    that neither httpx2 nor httpcore2 maps; it must not escape ``get`` as an
    unknown exception and abort the whole site.
    """
    import h2.exceptions

    async def failing_bytes():  # type: ignore[no-untyped-def]
        yield b"partial"
        raise h2.exceptions.ProtocolError(
            "Invalid input ConnectionInputs.RECV_DATA in state ConnectionState.CLOSED"
        )
        yield b"unreached"  # pragma: no cover

    class _FailingResponse:
        async def aiter_bytes(self):  # type: ignore[no-untyped-def]
            async for chunk in failing_bytes():
                yield chunk

    downloader = await downloaders()
    with pytest.raises(NetworkError) as caught:
        async for _ in downloader._chunks(_FailingResponse()):  # type: ignore[arg-type]
            pass
    assert caught.value.kind is NetworkErrorKind.READ
    assert is_transient(caught.value)


async def test_connection_failure_is_a_connect_error_and_no_setback(downloaders) -> None:
    """A refused connection maps to ``NetworkErrorKind::CONNECT`` and, unlike
    the doc comment claims, arms nothing (``download.rs:245-268``)."""
    downloader = await downloaders(ban_threshold=2)
    with pytest.raises(NetworkError) as caught:
        await downloader.get(Url.parse(f"http://127.0.0.1:{unused_port()}/gone.css"), "")
    assert caught.value.kind is NetworkErrorKind.CONNECT
    assert caught.value.variant == "network"
    assert is_transient(caught.value)
    assert downloader.host_rates == {}
    assert downloader.banned_hosts == set()


async def test_unknown_host_is_a_connect_error(downloaders) -> None:
    """DNS failure is a connect failure too."""
    downloader = await downloaders(timeout=5.0)
    with pytest.raises(NetworkError) as caught:
        await downloader.get(Url.parse("http://no-such-host.invalid/x.css"), "")
    assert caught.value.kind is NetworkErrorKind.CONNECT


# --------------------------------------------------------------------------
# Per-host gating
# --------------------------------------------------------------------------


@pytest.mark.parametrize("slots", [1, 2, 3])
async def test_per_host_slots_bound_concurrency(servers, downloaders, slots: int) -> None:
    """``max_per_host`` workers per host, no more (``download.rs:451``)."""
    server = await servers(
        {"/work.css": Response(body=CSS_BODY, content_type="text/css", delay=0.15)}
    )
    downloader = await downloaders(max_per_host=slots, timeout=10.0)
    results = await asyncio.gather(
        *(downloader.get(url_of(server, f"/work.css?i={index}"), "") for index in range(6))
    )
    assert len(results) == 6
    assert server.max_in_flight == slots


async def test_the_host_gate_is_keyed_by_host_not_by_url(servers, downloaders) -> None:
    """Every URL on the host shares one gate, so the queue is per origin."""
    server = await servers(
        {
            "/a.css": Response(body=CSS_BODY, content_type="text/css", delay=0.1),
            "/b.css": Response(body=CSS_BODY, content_type="text/css", delay=0.1),
        }
    )
    downloader = await downloaders(max_per_host=1, timeout=10.0)
    await asyncio.gather(
        downloader.get(url_of(server, "/a.css"), ""),
        downloader.get(url_of(server, "/b.css"), ""),
    )
    assert server.max_in_flight == 1


async def test_a_zero_slot_gate_is_rejected(downloaders) -> None:
    """A zero-slot semaphore would never admit a request, so it is refused up
    front rather than deadlocking the crawl."""
    with pytest.raises(ValueError, match="max_per_host"):
        await downloaders(max_per_host=0)


# --------------------------------------------------------------------------
# Scheme handling
# --------------------------------------------------------------------------


async def test_http_only_downgrades_https_and_skips_the_probe(servers, downloaders) -> None:
    """``http_only`` rewrites https→http and never probes for TLS
    (``download.rs:222-235``)."""
    server = await servers({"/style.css": Response(body=CSS_BODY, content_type="text/css")})
    downloader = await downloaders(http_only=True)
    https_url = Url.parse(server.url("/style.css").replace("http://", "https://"))
    result = await downloader.get(https_url, "")
    assert result.body.data == CSS_BODY
    assert server.tls_handshakes == 0
    assert [request.path for request in server.requests] == ["/style.css"]


async def test_the_fallback_protocol_is_logged_under_the_target_status_reads(
    servers, downloaders, caplog
) -> None:
    """`grab status` counts the line by its target, so the target is the contract.

    It reads ``INFO cloner::conn:``, which the formatter makes from a logger
    named ``cloner.conn``. A ``grab.`` prefix renders as ``grab::cloner::conn``
    and the run reports no fallback protocols at all.
    """
    server = await servers({"/a.bin": Response(body=b"x" * 32, content_type="application/octet-stream")})
    downloader = await downloaders(http_only=True)

    with caplog.at_level(logging.INFO, logger="cloner.conn"):
        await downloader.get(url_of(server, "/a.bin"), "")

    records = [record for record in caplog.records if record.name == "cloner.conn"]
    assert records, "the fallback protocol was logged under the target status reads"
    assert "HTTP fallback protocol host=" in records[0].getMessage()


async def test_http_urls_try_https_first_and_fall_back_without_a_setback(servers, downloaders) -> None:
    """For an http URL the worker probes https first; "no TLS" is not treated
    as an overload signal (``download.rs:236-252``)."""
    server = await servers({"/style.css": Response(body=CSS_BODY, content_type="text/css")})
    downloader = await downloaders(http_only=False, timeout=5.0)
    result = await downloader.get(url_of(server, "/style.css"), "")
    assert result.body.data == CSS_BODY
    assert server.tls_handshakes == 1
    assert server.hits("/style.css") == 1
    assert downloader.host_rates == {}


# --------------------------------------------------------------------------
# HEAD pre-flight
# --------------------------------------------------------------------------


async def test_head_pre_flight_skips_assets_below_the_minimum(servers, downloaders) -> None:
    """``min_bytes`` is enforced from a HEAD, and the GET never happens
    (``download.rs:210-217``)."""
    server = await servers({"/tiny.css": Response(body=b"tiny", content_type="text/css")})
    downloader = await downloaders(min_bytes=100)
    with pytest.raises(TooSmallError) as caught:
        await downloader.get(url_of(server, "/tiny.css"), "")
    assert caught.value.variant == "too_small"
    assert is_transient(caught.value) is False
    assert server.methods("/tiny.css") == ["HEAD"]
    assert downloader.host_rates == {}


async def test_skip_head_fetches_a_small_asset_anyway(servers, downloaders) -> None:
    """``skip_head`` drops the pre-flight for retried assets (``download.rs:190``)."""
    server = await servers({"/tiny.css": Response(body=b"tiny", content_type="text/css")})
    downloader = await downloaders(min_bytes=100)
    result = await downloader.get(url_of(server, "/tiny.css"), "", skip_head=True)
    assert result.body.data == b"tiny"
    assert server.methods("/tiny.css") == ["GET"]


async def test_a_failed_pre_flight_does_not_fail_the_fetch(servers, downloaders) -> None:
    """The HEAD pre-flight is best effort: it times out, the GET still runs."""
    def slow_head(request: Request) -> Response:
        """The pre-flight stalls; the fetch itself is immediate."""
        return Response(
            body=CSS_BODY,
            content_type="text/css",
            delay=0.5 if request.method == "HEAD" else 0.0,
        )

    server = await servers({"/slow-head.css": slow_head})
    downloader = await downloaders(min_bytes=1, timeout=0.25)
    result = await downloader.get(url_of(server, "/slow-head.css"), "")
    assert result.body.data == CSS_BODY
    assert server.methods("/slow-head.css") == ["HEAD", "GET"]


async def test_head_results_are_cached_per_url(servers, downloaders) -> None:
    """A URL is HEADed at most once per session, including from `head`
    (``download.rs:360``)."""
    server = await servers({"/cached.css": Response(body=CSS_BODY, content_type="text/css")})
    downloader = await downloaders(min_bytes=1)
    for _ in range(3):
        await downloader.get(url_of(server, "/cached.css"), "")
    assert server.methods("/cached.css") == ["HEAD", "GET", "GET", "GET"]

    assert await downloader.head(url_of(server, "/cached.css")) == 200
    assert await downloader.head_with_timeout(url_of(server, "/cached.css"), 5.0) == 200
    assert server.methods("/cached.css").count("HEAD") == 1


async def test_head_reports_the_status_without_reading_a_body(servers, downloaders) -> None:
    """``head`` is a status probe: 404 is a value, not an exception."""
    server = await servers({"/there.css": Response(body=CSS_BODY, content_type="text/css")})
    downloader = await downloaders()
    assert await downloader.head(url_of(server, "/there.css")) == 200
    assert await downloader.head(url_of(server, "/absent.css")) == 404
    assert await downloader.head(url_of(server, "/absent.css")) == 404


async def test_head_timeout_is_a_timeout_error(servers, downloaders) -> None:
    server = await servers({"/slow.css": Response(body=CSS_BODY, content_type="text/css", delay=5.0)})
    downloader = await downloaders()
    with pytest.raises(DownloadTimeoutError):
        await downloader.head_with_timeout(url_of(server, "/slow.css"), 0.25)


async def test_head_content_length_is_cached_with_its_value(servers, downloaders) -> None:
    """`head_content_length` caches the value; `head` caches only the status."""
    server = await servers({"/sized.css": Response(body=b"x" * 40, content_type="text/css")})
    downloader = await downloaders()
    assert await downloader.head_content_length(url_of(server, "/sized.css")) == 40
    assert downloader.cached_head(server.url("/sized.css")) == HeadCacheEntry(status=200, content_length=40)
    assert await downloader.head_content_length(url_of(server, "/sized.css")) == 40
    assert server.methods("/sized.css") == ["HEAD"]


# --------------------------------------------------------------------------
# Banning
# --------------------------------------------------------------------------


async def test_repeated_429s_ban_the_host_and_stop_the_requests(servers, downloaders) -> None:
    """Once banned, the host is skipped without touching the network
    (``download.rs:198-205``)."""
    server = await servers(
        {"/limited.css": Response(status=429, body=b"", content_type=None, headers=(("Retry-After", "0"),))}
    )
    downloader = await downloaders(ban_threshold=2)
    for _ in range(2):
        with pytest.raises(StatusError):
            await downloader.get(url_of(server, "/limited.css"), "")
    assert downloader.banned_hosts == {"127.0.0.1"}
    assert downloader.host_rates == {}

    with pytest.raises(HostBannedError) as caught:
        await downloader.get(url_of(server, "/limited.css"), "")
    assert caught.value.variant == "host_banned"
    assert is_transient(caught.value) is False
    assert server.hits("/limited.css") == 2


async def test_the_setback_gate_delays_the_next_request(servers, downloaders) -> None:
    """A 429 arms the shared gate, and the next fetch on that host waits the
    window out before opening a connection (``download.rs:219``)."""
    server = await servers(
        {"/limited.css": Response(status=429, body=b"", content_type=None, headers=(("Retry-After", "0"),))}
    )
    downloader = await downloaders(ban_threshold=0)
    loop = asyncio.get_running_loop()
    with pytest.raises(StatusError) as caught:
        await downloader.get(url_of(server, "/limited.css"), "")
    assert caught.value.retry_after == timedelta(seconds=0)
    assert downloader.host_rates["127.0.0.1"].next_allowed <= loop.time()

    # A one-second hint would make this test sleep for it; the arithmetic is
    # covered above, so only the waiting is under test here.
    downloader.host_rates["127.0.0.1"] = HostRateState(next_allowed=loop.time() + 0.25, consecutive_setbacks=1)
    server.route("/limited.css", Response(body=CSS_BODY, content_type="text/css"))
    started = loop.time()
    result = await downloader.get(url_of(server, "/limited.css"), "")
    assert loop.time() - started >= 0.25
    assert result.body.data == CSS_BODY


# --------------------------------------------------------------------------
# Collected responses
# --------------------------------------------------------------------------


async def test_a_collected_body_is_used_instead_of_the_network(servers, downloaders) -> None:
    """Bodies the browser already captured are preferred over a fetch
    (``cloner.rs:3638-3668``) and consumed at most once."""
    server = await servers({"/collected.css": Response(body=b"network", content_type="text/css")})
    downloader = await downloaders()
    target = server.url("/collected.css")
    key = collected_cache_key(target, False, False)
    assert key is not None
    metadata = ResponseMetadata(status=200, headers=(ResponseHeader("content-type", "text/css"),))
    downloader.remember_collected(key, b"from the browser", "text/css", metadata)

    result = await downloader.get(Url.parse(target), "")
    assert isinstance(result.body, MemoryBody)
    assert result.body.data == b"from the browser"
    assert result.is_css is True
    assert result.metadata.status == 200
    assert server.requests == []

    # Consumed: the second fetch goes to the network.
    second = await downloader.get(Url.parse(target), "")
    assert second.body.data == b"network"
    assert server.hits("/collected.css") == 1


async def test_a_collected_body_is_used_even_when_the_host_is_banned(servers, downloaders) -> None:
    """The cache check happens before the ban check, as it does in the cloner,
    which removes the entry before calling the downloader at all."""
    server = await servers({"/collected.css": Response(body=b"network", content_type="text/css")})
    downloader = await downloaders(ban_threshold=1)
    key = collected_cache_key(server.url("/collected.css"), False, False)
    assert key is not None
    downloader.remember_collected(key, b"cached", "text/css", ResponseMetadata(status=200))
    downloader.banned_hosts.add("127.0.0.1")

    result = await downloader.get(url_of(server, "/collected.css"), "")
    assert result.body.data == b"cached"

    with pytest.raises(HostBannedError):
        await downloader.get(url_of(server, "/favicon.ico"), "")


async def test_pdf_urls_bypass_the_collected_cache(servers, downloaders) -> None:
    """A PDF cannot have been collected by the browser, so it is always
    fetched (``cloner.rs:3576``)."""
    server = await servers({"/doc.pdf": Response(body=b"%PDF-1.4 real", content_type="application/pdf")})
    downloader = await downloaders(max_bytes=1024)
    key = collected_cache_key(server.url("/doc.pdf"), False, False)
    assert key is not None
    downloader.remember_collected(key, b"%PDF-1.4 cached", "application/pdf", ResponseMetadata(status=200))

    result = await downloader.get(url_of(server, "/doc.pdf"), "")
    assert result.body.path.read_bytes() == b"%PDF-1.4 real"
    result.body.path.unlink()
    assert server.hits("/doc.pdf") == 1
    assert downloader.take_collected(Url.parse(server.url("/doc.pdf"))) is not None


@pytest.mark.parametrize(
    ("path", "expected"),
    [("/doc.pdf", True), ("/DOC.PDF", True), ("/doc.pdf?v=1", True), ("/doc.pdfx", False), ("/pdf", False)],
)
def test_force_fallback(path: str, expected: bool) -> None:
    assert force_fallback(Url.parse(f"http://host{path}")) is expected


def test_collected_cache_key_rejects_unparseable_urls() -> None:
    """``None`` is the Rust's signal to discard the response rather than cache
    it under a wrong key (``cloner.rs:4632``)."""
    assert collected_cache_key("not a url", False, False) is None
    assert collected_cache_key("http://host/a/", False, False) == "http://host/a"


async def test_take_collected_uses_the_canonical_key(downloaders) -> None:
    """The lookup key is `urlx.key`, so a trailing slash collapses."""
    downloader = await downloaders()
    key = collected_cache_key("http://host/a/", False, False)
    assert key is not None
    downloader.remember_collected(key, b"body{}", "text/css", ResponseMetadata(status=200))
    collected: CollectedAsset | None = downloader.take_collected(Url.parse("http://host/a"))
    assert collected is not None
    assert collected.body == b"body{}"
    assert downloader.take_collected(Url.parse("http://host/a")) is None


async def test_prune_collected_drops_bodies_that_are_no_longer_queued(downloaders) -> None:
    """``prune_collected_cache`` keeps the cache bounded to queued keys
    (``cloner.rs:4638``)."""
    downloader = await downloaders()
    downloader.remember_collected("keep", b"a", "text/css", ResponseMetadata(status=200))
    downloader.remember_collected("drop", b"b", "text/css", ResponseMetadata(status=200))
    downloader.prune_collected(["keep", "drop"], {"keep"})
    assert set(downloader.collected_cache) == {"keep"}


# --------------------------------------------------------------------------
# Error taxonomy contract (read by grab.errors)
# --------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("error", "variant", "code"),
    [
        (StatusError(429, timedelta(seconds=2)), "http", 429),
        (TooLargeError(), "too_large", None),
        (TooSmallError(), "too_small", None),
        (NetworkError(NetworkErrorKind.READ, "boom"), "network", None),
        (DownloadTimeoutError(), "timeout", None),
        (HostBannedError(), "host_banned", None),
    ],
)
def test_download_errors_expose_the_taxonomy_attributes(
    error: DownloadError, variant: str, code: int | None
) -> None:
    """`grab.errors` reads ``variant``, ``code`` and ``kind`` off every
    ``DownloadError``; all three must always be present."""
    assert error.variant == variant
    assert error.code == code
    assert error.kind is None or variant == "network"
    assert str(error)


def test_errors_module_maps_the_variants() -> None:
    """The mapping `grab.errors` builds on top of those attributes."""
    assert errors.kind_from_download_error(StatusError(404)) is errors.ErrorKind.ASSET_HTTP
    assert errors.kind_from_download_error(TooLargeError()) is errors.ErrorKind.ASSET_TOO_LARGE
    assert errors.kind_from_download_error(TooSmallError()) is errors.ErrorKind.ASSET_TOO_SMALL
    assert errors.kind_from_download_error(DownloadTimeoutError()) is errors.ErrorKind.TIMEOUT
    assert errors.kind_from_download_error(HostBannedError()) is errors.ErrorKind.HOST_BANNED
    assert (
        errors.kind_from_download_error(NetworkError(NetworkErrorKind.WRITE, "disk"))
        is errors.ErrorKind.ASSET_WRITE
    )
    assert (
        errors.kind_from_download_error(NetworkError(NetworkErrorKind.READ, "eof"))
        is errors.ErrorKind.ASSET_NETWORK
    )
    assert errors.CrawlError.from_download_error(StatusError(503)).http_status == 503
    assert errors.CrawlError.from_download_error(TooLargeError()).http_status is None


def test_is_transient_matrix() -> None:
    """Oversize, undersize and a banned host are permanent; transport failures
    never are (``download.rs:685``)."""
    assert is_transient(StatusError(403))
    assert is_transient(StatusError(408))
    assert is_transient(StatusError(425))
    assert is_transient(StatusError(429))
    assert is_transient(StatusError(500))
    assert is_transient(StatusError(503))
    assert not is_transient(StatusError(302))
    assert not is_transient(StatusError(400))
    assert not is_transient(StatusError(404))
    assert is_transient(NetworkError(NetworkErrorKind.CONNECT, "refused"))
    assert is_transient(NetworkError(NetworkErrorKind.WRITE, "disk"))
    assert is_transient(DownloadTimeoutError())
    assert not is_transient(TooLargeError())
    assert not is_transient(TooSmallError())
    assert not is_transient(HostBannedError())


def test_network_error_kind_display_matches_the_rust() -> None:
    """The strings are the Rust's ``Display``, which reaches logs and the
    error taxonomy's reason field."""
    assert str(NetworkErrorKind.BUILD_REQUEST) == "build-request"
    assert str(NetworkErrorKind.CONNECT) == "connect"
    assert str(NetworkErrorKind.READ) == "read"
    assert str(NetworkErrorKind.WRITE) == "write"
    assert str(NetworkErrorKind.OTHER) == "other"
    assert str(NetworkError(NetworkErrorKind.READ, "boom")) == "network read: boom"


async def test_asset_result_carries_what_the_cloner_needs(servers, downloaders) -> None:
    """One end-to-end shape check of the return type."""
    server = await servers({"/style.css": Response(body=CSS_BODY, content_type="text/css")})
    downloader = await downloaders()
    result: AssetResult = await downloader.get(url_of(server, "/style.css"), "")
    assert result.content_type == "text/css"
    assert result.is_css is True
    assert result.metadata.status == 200
    assert isinstance(result.body, MemoryBody)
    assert result.body.data == CSS_BODY
