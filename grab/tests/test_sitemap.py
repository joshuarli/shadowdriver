"""Tests for `grab.sitemap`.

The first block ports every test from the ``mod tests`` block of
``src/sitemap.rs``; the rest cover the parsing, probing, walking and
error-handling behavior that module implements. HTTP is stubbed through the
`SitemapFetcher` seam and URL policy through the `SitemapUrlPolicy` seam, so
nothing here touches the network.
"""

from __future__ import annotations

import asyncio
import gzip
from urllib.parse import SplitResult, urlsplit, urlunsplit

import pytest

from grab import sitemap
from grab.sitemap import (
    COMMON_SITEMAP_PATHS,
    MAX_SITEMAP_FETCHES,
    SITEMAP_FETCH_ATTEMPTS,
    SITEMAP_FETCH_CHUNK,
    SitemapEntry,
    SitemapResponse,
    collect_sitemaps,
    fetch_sitemap,
    parse_sitemap_xml,
    probe_sitemaps,
    seed_from_sitemaps,
    sitemap_hosts,
    stream_sitemaps,
)

# --- ported from src/sitemap.rs ----------------------------------------------

# Real XML from islandblacksmith.ca WordPress sitemaps (single-line).
WP_SITEMAP_INDEX = r"""<?xml version="1.0" encoding="UTF-8"?><?xml-stylesheet type="text/xsl" href="https://islandblacksmith.ca/wp-sitemap-index.xsl" ?><sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-post-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-page-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-product-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-category-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-post_tag-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-post_format-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_cat-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_tag-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_shipping_class-1.xml</loc></sitemap></sitemapindex>"""

# First few entries of the /wp-sitemap-posts-page-1.xml child sitemap.
WP_PAGES_SITEMAP = r"""<?xml version="1.0" encoding="UTF-8"?><?xml-stylesheet type="text/xsl" href="https://islandblacksmith.ca/wp-sitemap.xsl" ?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://islandblacksmith.ca/bio/</loc><lastmod>2024-12-15T16:28:20-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/news/</loc><lastmod>2015-01-28T19:18:06-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/about/</loc><lastmod>2024-12-15T16:06:44-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/forge/</loc><lastmod>2023-07-11T19:44:18-07:00</lastmod></url><url><loc>https://islandblacksmith.ca/shop/</loc><lastmod>2020-12-22T19:38:00-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/cart/</loc><lastmod>2023-01-07T17:23:53-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/checkout/</loc><lastmod>2024-12-08T19:13:59-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/my-account/</loc><lastmod>2015-11-11T12:08:26-08:00</lastmod></url></urlset>"""


def parse_xml(xml: str) -> tuple[list[str], list[str]]:
    """Parse using the same function as fetch_sitemap (sitemap.rs:487)."""
    return parse_sitemap_xml(xml) or ([], [])


def test_parse_sitemap_index() -> None:
    locs, children = parse_xml(WP_SITEMAP_INDEX)
    assert not locs, "sitemap index has no <url> entries"
    assert len(children) == 9, "9 child sitemaps"
    assert children[0] == "https://islandblacksmith.ca/wp-sitemap-posts-post-1.xml"
    assert len(set(children)) == 9


def test_parse_sitemap_index_preserves_ampersand_query_parameters() -> None:
    xml = """<sitemapindex>
            <sitemap><loc>https://example.com/sitemap_products_1.xml?from=1&amp;to=2</loc></sitemap>
        </sitemapindex>"""
    _, children = parse_xml(xml)
    assert children == ["https://example.com/sitemap_products_1.xml?from=1&to=2"]


def test_parse_sitemap_pages() -> None:
    locs, children = parse_xml(WP_PAGES_SITEMAP)
    assert not children, "child sitemap has no nested sitemaps"
    assert len(locs) == 8, "8 page URLs"
    assert "https://islandblacksmith.ca/cart/" in locs
    assert "https://islandblacksmith.ca/checkout/" in locs
    assert "https://islandblacksmith.ca/shop/" in locs


def test_sitemap_hosts_include_www_equivalent() -> None:
    assert sitemap_hosts("example.com", True) == ["example.com", "www.example.com"]
    assert sitemap_hosts("www.example.com", True) == ["example.com", "www.example.com"]
    assert sitemap_hosts("example.com", False) == ["example.com"]


# --- parsing ------------------------------------------------------------------


def test_parse_empty_document_returns_none() -> None:
    assert parse_sitemap_xml("") is None
    assert parse_sitemap_xml("<urlset></urlset>") is None
    assert parse_sitemap_xml("<html><body>not a sitemap</body></html>") is None


def test_parse_truncated_document_keeps_complete_entries() -> None:
    """Malformed input keeps what parsed before the error (sitemap.rs:263)."""
    truncated = '<urlset><url><loc>https://example.com/a/</loc></url><url><loc>https://example.com/b/'
    assert parse_sitemap_xml(truncated) == (["https://example.com/a/"], [])


def test_parse_trailing_garbage_keeps_entries() -> None:
    xml = "<urlset><url><loc>https://example.com/a/</loc></url></urlset>trailing"
    assert parse_sitemap_xml(xml) == (["https://example.com/a/"], [])


def test_parse_ignores_namespaces() -> None:
    """Element names are matched on their local name, so any namespace parses."""
    prefixed = '<sm:urlset xmlns:sm="http://www.sitemaps.org/schemas/sitemap/0.9"><sm:url><sm:loc>https://example.com/a/</sm:loc></sm:url></sm:urlset>'
    wrong = '<urlset xmlns="urn:not-the-sitemap-namespace"><url><loc>https://example.com/a/</loc></url></urlset>'
    assert parse_sitemap_xml(prefixed) == (["https://example.com/a/"], [])
    assert parse_sitemap_xml(wrong) == (["https://example.com/a/"], [])


def test_parse_preserves_duplicate_locations() -> None:
    """The parser does not deduplicate; the crawl's seen set does."""
    xml = "<urlset><url><loc>https://example.com/a/</loc></url><url><loc>https://example.com/a/</loc></url></urlset>"
    assert parse_sitemap_xml(xml) == (["https://example.com/a/", "https://example.com/a/"], [])


def test_parse_trims_whitespace_and_drops_empty_locations() -> None:
    xml = "<urlset><url><loc>\n   https://example.com/a/ \n</loc></url><url><loc>   </loc></url><url><loc></loc></url></urlset>"
    assert parse_sitemap_xml(xml) == (["https://example.com/a/"], [])


def test_parse_ignores_loc_outside_url_and_sitemap() -> None:
    """<loc> is only read inside <url> or <sitemap> (sitemap.rs:217)."""
    assert parse_sitemap_xml("<root><loc>https://example.com/a/</loc></root>") is None


def test_parse_ignores_lastmod_and_other_children() -> None:
    xml = (
        '<urlset><url><loc>https://example.com/a/</loc>'
        "<lastmod>2024-12-15T16:28:20-08:00</lastmod><priority>0.8</priority></url></urlset>"
    )
    assert parse_sitemap_xml(xml) == (["https://example.com/a/"], [])


def test_parse_keeps_self_closing_url_out_of_the_results() -> None:
    xml = "<urlset><url/><url><loc>https://example.com/a/</loc></url></urlset>"
    assert parse_sitemap_xml(xml) == (["https://example.com/a/"], [])


def test_parse_reads_cdata_locations() -> None:
    """Deliberate divergence: the Rust ignores Event::CData (sitemap.rs:246)."""
    xml = "<urlset><url><loc><![CDATA[https://example.com/a/]]></loc></url></urlset>"
    assert parse_sitemap_xml(xml) == (["https://example.com/a/"], [])


def test_parse_url_and_sitemap_entries_together() -> None:
    xml = (
        "<root><sitemap><loc>https://example.com/index.xml</loc></sitemap>"
        "<url><loc>https://example.com/a/</loc></url></root>"
    )
    assert parse_sitemap_xml(xml) == (["https://example.com/a/"], ["https://example.com/index.xml"])


def test_parse_does_not_resolve_external_entities() -> None:
    """An external entity reference is a parse error, never a file read."""
    xxe = (
        '<?xml version="1.0"?><!DOCTYPE r [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>'
        "<urlset><url><loc>&xxe;</loc></url></urlset>"
    )
    assert parse_sitemap_xml(xxe) is None


def test_parse_does_not_validate_urls() -> None:
    """Locations are copied verbatim; urlx decides what is a crawlable page."""
    assert parse_sitemap_xml("<urlset><url><loc>/relative</loc></url></urlset>") == (["/relative"], [])


def test_module_constants() -> None:
    assert SITEMAP_FETCH_ATTEMPTS == 3
    assert SITEMAP_FETCH_CHUNK == 8
    assert MAX_SITEMAP_FETCHES == 100
    assert COMMON_SITEMAP_PATHS[0] == "/sitemap.xml"
    assert "/sitemap.xml.gz" in COMMON_SITEMAP_PATHS


# --- fakes and helpers --------------------------------------------------------


class FakeFetcher:
    """A `SitemapFetcher` over canned responses, recording every call."""

    def __init__(self) -> None:
        self.heads: dict[str, int] = {}
        self.gets: dict[str, SitemapResponse] = {}
        self.failures: dict[str, int] = {}
        self.calls: list[tuple[str, str]] = []

    async def fetch(self, url: str, method: str = "GET") -> SitemapResponse | None:
        self.calls.append((method, url))
        remaining = self.failures.get(url, 0)
        if remaining:
            self.failures[url] = remaining - 1
            return None
        if method == "HEAD":
            status = self.heads.get(url)
            return None if status is None else SitemapResponse(status=status)
        return self.gets.get(url)

    def fetched(self, method: str) -> list[str]:
        return [url for call_method, url in self.calls if call_method == method]


class RaisingFetcher:
    """A fetcher that raises: `SitemapFetcher` implementations return None."""

    async def fetch(self, url: str, method: str = "GET") -> SitemapResponse | None:
        raise RuntimeError(f"transport error for {url} ({method})")


class SlowFetcher:
    """A fetcher that never answers within the caller's timeout."""

    async def fetch(self, url: str, method: str = "GET") -> SitemapResponse | None:
        await asyncio.sleep(30)
        return SitemapResponse(status=200)


class FakePolicy:
    """A `SitemapUrlPolicy` with a fixed scope, recording every call."""

    def __init__(self, *, site: str = "example.com") -> None:
        self.site = site
        self.canonicalize_calls: list[str] = []
        self.resolve_calls: list[str] = []

    def canonicalize(self, raw: str) -> str:
        self.canonicalize_calls.append(raw)
        parts = urlsplit(raw)
        if not parts.scheme or not parts.hostname:
            return raw
        return urlunsplit((parts.scheme.lower(), parts.netloc.lower(), parts.path, parts.query, ""))

    def resolve_page(self, raw: str) -> SplitResult | None:
        self.resolve_calls.append(raw)
        url = urlsplit(raw)
        if url.hostname != self.site:
            return None
        if url.path.endswith(".pdf"):  # stands in for urlx.likely_page
            return None
        return url


@pytest.fixture
def no_retries(monkeypatch: pytest.MonkeyPatch) -> None:
    """Skip the 200ms/400ms retry backoff in tests that are not about retries."""
    monkeypatch.setattr(sitemap, "SITEMAP_FETCH_ATTEMPTS", 1)


INDEX = "https://example.com/index.xml"
CHILD_A = "https://example.com/child-a.xml"
CHILD_B = "https://example.com/child-b.xml"


def urlset(*urls: str) -> str:
    body = "".join(f"<url><loc>{url}</loc></url>" for url in urls)
    return f'<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">{body}</urlset>'


def sitemapindex(*urls: str) -> str:
    body = "".join(f"<sitemap><loc>{url}</loc></sitemap>" for url in urls)
    return f'<sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">{body}</sitemapindex>'


def serve(fetcher: FakeFetcher, url: str, *locations: str) -> None:
    fetcher.gets[url] = SitemapResponse(status=200, body=urlset(*locations).encode())


# --- fetch_sitemap ------------------------------------------------------------


async def test_fetch_sitemap_returns_locations_and_children() -> None:
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=sitemapindex(CHILD_A).encode())
    assert await fetch_sitemap(fetcher, INDEX, 5.0) == ([], [CHILD_A])
    serve(fetcher, INDEX, "https://example.com/a/")
    assert await fetch_sitemap(fetcher, INDEX, 5.0) == (["https://example.com/a/"], [])


async def test_fetch_sitemap_uses_get() -> None:
    fetcher = FakeFetcher()
    serve(fetcher, INDEX, "https://example.com/a/")
    await fetch_sitemap(fetcher, INDEX, 5.0)
    assert fetcher.calls == [("GET", INDEX)]


@pytest.mark.parametrize("status", [204, 301, 304, 404, 410, 500, 503])
async def test_fetch_sitemap_rejects_anything_but_200(status: int) -> None:
    """Only 200 carries a body worth parsing (sitemap.rs:181)."""
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=status, body=urlset(CHILD_A).encode())
    assert await fetch_sitemap(fetcher, INDEX, 5.0) is None


async def test_fetch_sitemap_rejects_invalid_utf8() -> None:
    """The Rust uses str::from_utf8, which is strict rather than lossy."""
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=b"\xff\xfe<urlset/>")
    assert await fetch_sitemap(fetcher, INDEX, 5.0) is None


async def test_fetch_sitemap_does_not_decode_gzip() -> None:
    """No Accept-Encoding handling exists in sitemap.rs, so .gz bodies fail."""
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=gzip.compress(urlset(CHILD_A).encode()))
    assert await fetch_sitemap(fetcher, INDEX, 5.0) is None


async def test_fetch_sitemap_returns_none_when_the_request_fails() -> None:
    assert await fetch_sitemap(FakeFetcher(), INDEX, 5.0) is None
    assert await fetch_sitemap(RaisingFetcher(), INDEX, 5.0) is None


async def test_fetch_sitemap_returns_none_on_timeout() -> None:
    assert await fetch_sitemap(SlowFetcher(), INDEX, 0.01) is None


async def test_fetch_sitemap_returns_none_for_an_empty_sitemap() -> None:
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=b"<urlset></urlset>")
    assert await fetch_sitemap(fetcher, INDEX, 5.0) is None


# --- probe_sitemaps -----------------------------------------------------------


async def test_probe_sitemaps_returns_valid_candidates_in_order() -> None:
    fetcher = FakeFetcher()
    for host in ("example.com", "www.example.com"):
        fetcher.heads[f"https://{host}/sitemap.xml"] = 200
        fetcher.heads[f"https://{host}/wp-sitemap.xml"] = 200
    found = await probe_sitemaps(fetcher, "https", "example.com", None, 5.0, True)
    assert found == [
        "https://example.com/sitemap.xml",
        "https://example.com/wp-sitemap.xml",
        "https://www.example.com/sitemap.xml",
        "https://www.example.com/wp-sitemap.xml",
    ]


async def test_probe_sitemaps_ignores_missing_and_erroring_paths() -> None:
    fetcher = FakeFetcher()
    fetcher.heads["https://example.com/sitemap.xml"] = 404
    fetcher.heads["https://example.com/sitemap_index.xml"] = 500
    assert await probe_sitemaps(fetcher, "https", "example.com", None, 5.0, False) == []


async def test_probe_sitemaps_falls_back_to_get_on_405_and_501() -> None:
    fetcher = FakeFetcher()
    fetcher.heads["https://example.com/sitemap.xml"] = 405
    fetcher.heads["https://example.com/sitemap.txt"] = 501
    serve(fetcher, "https://example.com/sitemap.xml", CHILD_A)
    serve(fetcher, "https://example.com/sitemap.txt", CHILD_B)
    found = await probe_sitemaps(fetcher, "https", "example.com", None, 5.0, False)
    assert found == ["https://example.com/sitemap.xml", "https://example.com/sitemap.txt"]


async def test_probe_sitemaps_rejects_the_get_fallback_when_it_is_not_a_sitemap() -> None:
    fetcher = FakeFetcher()
    fetcher.heads["https://example.com/sitemap.xml"] = 405
    fetcher.gets["https://example.com/sitemap.xml"] = SitemapResponse(status=200, body=b"<html>hello</html>")
    assert await probe_sitemaps(fetcher, "https", "example.com", None, 5.0, False) == []


async def test_probe_sitemaps_includes_the_port() -> None:
    fetcher = FakeFetcher()
    await probe_sitemaps(fetcher, "http", "example.com", 8080, 5.0, False)
    assert fetcher.fetched("HEAD") == [f"http://example.com:8080{path}" for path in COMMON_SITEMAP_PATHS]


async def test_probe_sitemaps_brackets_ipv6_hosts() -> None:
    fetcher = FakeFetcher()
    await probe_sitemaps(fetcher, "https", "::1", 8080, 5.0, True)
    assert fetcher.fetched("HEAD") == [f"https://[::1]:8080{path}" for path in COMMON_SITEMAP_PATHS]


async def test_probe_sitemaps_without_strip_www_probes_one_host() -> None:
    fetcher = FakeFetcher()
    await probe_sitemaps(fetcher, "https", "www.example.com", None, 5.0, False)
    assert fetcher.fetched("HEAD") == [f"https://www.example.com{path}" for path in COMMON_SITEMAP_PATHS]


@pytest.mark.parametrize(
    ("host", "expected"),
    [
        ("example.com", ["example.com", "www.example.com"]),
        ("www.example.com", ["example.com", "www.example.com"]),
        ("WWW.Example.com", ["Example.com", "WWW.Example.com"]),
        ("shop.example.com", ["shop.example.com"]),
        ("a.b.example.com", ["a.b.example.com"]),
        # The www variant is derived from the host string, port included.
        ("example.com:8080", ["example.com:8080", "www.example.com:8080"]),
        ("localhost", ["localhost"]),
    ],
)
def test_sitemap_hosts(host: str, expected: list[str]) -> None:
    assert sitemap_hosts(host, True) == expected


def test_sitemap_hosts_does_not_strip_www() -> None:
    assert sitemap_hosts("www.example.com", False) == ["www.example.com"]
    assert sitemap_hosts("::1", False) == ["::1"]


# --- collect_sitemaps ---------------------------------------------------------


async def test_collect_sitemaps_walks_an_index_into_children() -> None:
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=sitemapindex(CHILD_A, CHILD_B).encode())
    serve(fetcher, CHILD_A, "https://example.com/a/", "https://example.com/b/")
    serve(fetcher, CHILD_B, "https://example.com/c/")
    found = await collect_sitemaps(fetcher, [INDEX], 5.0, FakePolicy())
    assert found == ["https://example.com/a/", "https://example.com/b/", "https://example.com/c/"]


async def test_collect_sitemaps_canonicalizes_seeds_and_children() -> None:
    policy = FakePolicy()
    fetcher = FakeFetcher()
    raw_seed = "HTTPS://example.com/Index.xml#frag"
    raw_child = "HTTPS://Example.com/Child.xml"
    fetcher.gets["https://example.com/Index.xml"] = SitemapResponse(
        status=200, body=sitemapindex(raw_child).encode()
    )
    serve(fetcher, "https://example.com/Child.xml", "https://example.com/a/")
    assert await collect_sitemaps(fetcher, [raw_seed], 5.0, policy) == ["https://example.com/a/"]
    assert policy.canonicalize_calls == [raw_seed, raw_child]
    assert fetcher.fetched("GET") == ["https://example.com/Index.xml", "https://example.com/Child.xml"]


async def test_collect_sitemaps_fetches_each_sitemap_once() -> None:
    """A child listed by two parents is fetched once (sitemap.rs:311)."""
    other_index = "https://example.com/other-index.xml"
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=sitemapindex(CHILD_A, CHILD_A).encode())
    fetcher.gets[other_index] = SitemapResponse(status=200, body=sitemapindex(CHILD_A).encode())
    serve(fetcher, CHILD_A, "https://example.com/a/")
    found = await collect_sitemaps(fetcher, [INDEX, other_index], 5.0, FakePolicy())
    assert found == ["https://example.com/a/"]
    assert fetcher.fetched("GET").count(CHILD_A) == 1


async def test_collect_sitemaps_retries_a_transient_failure() -> None:
    fetcher = FakeFetcher()
    fetcher.failures[INDEX] = 1
    serve(fetcher, INDEX, "https://example.com/a/")
    assert await collect_sitemaps(fetcher, [INDEX], 5.0, FakePolicy()) == ["https://example.com/a/"]
    assert fetcher.fetched("GET").count(INDEX) == 2


async def test_collect_sitemaps_gives_up_after_three_attempts() -> None:
    fetcher = FakeFetcher()
    fetcher.failures[INDEX] = 99
    assert await collect_sitemaps(fetcher, [INDEX], 5.0, FakePolicy()) == []
    assert fetcher.fetched("GET").count(INDEX) == SITEMAP_FETCH_ATTEMPTS


async def test_collect_sitemaps_stops_at_the_fetch_cap(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(sitemap, "MAX_SITEMAP_FETCHES", 2)
    deep = "https://example.com/deep.xml"
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=sitemapindex(CHILD_A, CHILD_B).encode())
    fetcher.gets[CHILD_A] = SitemapResponse(status=200, body=sitemapindex(deep).encode())
    serve(fetcher, CHILD_B, "https://example.com/c/")
    found = await collect_sitemaps(fetcher, [INDEX], 5.0, FakePolicy())
    assert found == []
    assert fetcher.fetched("GET") == [INDEX, CHILD_A]
    assert deep not in fetcher.fetched("GET")


async def test_stream_sitemaps_stops_at_the_fetch_cap_across_children(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(sitemap, "MAX_SITEMAP_FETCHES", 2)

    async def no_probes(*args: object, **kwargs: object) -> list[str]:
        return []

    monkeypatch.setattr(sitemap, "probe_sitemaps", no_probes)
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=sitemapindex(CHILD_A, CHILD_B).encode())
    serve(fetcher, CHILD_A, "https://example.com/a/")
    serve(fetcher, CHILD_B, "https://example.com/b/")
    enqueued: list[SplitResult] = []

    await stream_sitemaps(
        fetcher,
        urlsplit("https://example.com/"),
        [INDEX],
        5.0,
        FakePolicy(),
        enqueued.append,
    )

    assert fetcher.fetched("GET") == [INDEX, CHILD_A]
    assert [url.geturl() for url in enqueued] == ["https://example.com/a/"]


async def test_collect_sitemaps_without_seeds_returns_nothing() -> None:
    assert await collect_sitemaps(FakeFetcher(), [], 5.0, FakePolicy()) == []


async def test_collect_sitemaps_returns_locations_unfiltered() -> None:
    """collect_sitemaps applies no scope policy -- seed_from_sitemaps does."""
    policy = FakePolicy()
    fetcher = FakeFetcher()
    serve(fetcher, INDEX, "https://elsewhere.example/x/", "https://example.com/paper.pdf")
    found = await collect_sitemaps(fetcher, [INDEX], 5.0, policy)
    assert found == ["https://elsewhere.example/x/", "https://example.com/paper.pdf"]
    assert policy.resolve_calls == []


# --- stream_sitemaps ----------------------------------------------------------


async def test_stream_sitemaps_enqueues_resolved_pages() -> None:
    fetcher = FakeFetcher()
    serve(fetcher, INDEX, "https://example.com/a/", "https://elsewhere.example/b/", "https://example.com/c.pdf")
    enqueued: list[SplitResult] = []
    await stream_sitemaps(fetcher, urlsplit("https://example.com/"), [INDEX], 5.0, FakePolicy(), enqueued.append)
    assert [url.geturl() for url in enqueued] == ["https://example.com/a/"]


async def test_stream_sitemaps_uses_robots_sitemaps_as_seeds() -> None:
    """Robots sitemaps are walked verbatim, even off-host (sitemap.rs:368)."""
    cdn = "https://cdn.example/sitemap.xml"
    fetcher = FakeFetcher()
    serve(fetcher, cdn, "https://example.com/a/")
    enqueued: list[SplitResult] = []
    await stream_sitemaps(fetcher, urlsplit("https://example.com/"), [cdn], 5.0, FakePolicy(), enqueued.append)
    assert fetcher.fetched("GET") == [cdn]
    assert [url.geturl() for url in enqueued] == ["https://example.com/a/"]


async def test_stream_sitemaps_never_canonicalizes() -> None:
    """Only collect_sitemaps/seed_from_sitemaps canonicalize (sitemap.rs:415)."""
    policy = FakePolicy()
    raw_child = "HTTPS://Example.com/Child.xml"
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=sitemapindex(raw_child).encode())
    serve(fetcher, raw_child, "https://example.com/a/")
    enqueued: list[SplitResult] = []
    await stream_sitemaps(fetcher, urlsplit("https://example.com/"), [INDEX], 5.0, policy, enqueued.append)
    assert policy.canonicalize_calls == []
    assert fetcher.fetched("GET") == [INDEX, raw_child]


async def test_stream_sitemaps_probes_the_www_variant_unconditionally() -> None:
    """stream_sitemaps hardcodes strip_www=true (sitemap.rs:369)."""
    fetcher = FakeFetcher()
    await stream_sitemaps(fetcher, urlsplit("https://example.com/"), [], 5.0, FakePolicy(), lambda url: None)
    assert "https://www.example.com/sitemap.xml" in fetcher.fetched("HEAD")
    assert "https://example.com/sitemap.xml" in fetcher.fetched("HEAD")


@pytest.mark.parametrize(
    ("seed", "authority"),
    [
        ("https://example.com:8443/", "example.com:8443"),
        ("http://example.com:8000/", "example.com:8000"),
        # A default port is stripped, like url::Url::port() (sitemap.rs:369).
        ("http://example.com:80/", "example.com"),
        ("https://example.com:443/", "example.com"),
    ],
)
async def test_stream_sitemaps_probes_the_seed_port(seed: str, authority: str) -> None:
    fetcher = FakeFetcher()
    await stream_sitemaps(fetcher, urlsplit(seed), [], 5.0, FakePolicy(), lambda url: None)
    scheme = urlsplit(seed).scheme
    probed = fetcher.fetched("HEAD")
    assert len(probed) == 2 * len(COMMON_SITEMAP_PATHS)
    assert all(url.startswith((f"{scheme}://{authority}/", f"{scheme}://www.{authority}/")) for url in probed)


@pytest.mark.usefixtures("no_retries")
async def test_stream_sitemaps_continues_after_a_failed_sitemap() -> None:
    fetcher = FakeFetcher()
    serve(fetcher, CHILD_A, "https://example.com/a/")
    enqueued: list[SplitResult] = []
    await stream_sitemaps(fetcher, urlsplit("https://example.com/"), [INDEX, CHILD_A], 5.0, FakePolicy(), enqueued.append)
    assert [url.geturl() for url in enqueued] == ["https://example.com/a/"]


# --- seed_from_sitemaps -------------------------------------------------------


async def test_seed_from_sitemaps_pairs_pages_with_their_sitemap() -> None:
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=sitemapindex(CHILD_A, CHILD_B).encode())
    serve(fetcher, CHILD_A, "https://example.com/a/")
    serve(fetcher, CHILD_B, "https://example.com/b/", "https://elsewhere.example/c/", "https://example.com/d.pdf")
    entries = await seed_from_sitemaps(fetcher, urlsplit("https://example.com/"), [INDEX], 5.0, FakePolicy(), True)
    assert entries == [
        SitemapEntry(url=urlsplit("https://example.com/a/"), sitemap=CHILD_A),
        SitemapEntry(url=urlsplit("https://example.com/b/"), sitemap=CHILD_B),
    ]


async def test_seed_from_sitemaps_canonicalizes_robots_sitemaps() -> None:
    policy = FakePolicy()
    raw_seed = "HTTPS://Example.COM/Index.xml#frag"
    fetcher = FakeFetcher()
    fetcher.gets["https://example.com/Index.xml"] = SitemapResponse(
        status=200, body=urlset("https://example.com/a/").encode()
    )
    entries = await seed_from_sitemaps(fetcher, urlsplit("https://example.com/"), [raw_seed], 5.0, policy, True)
    # Canonicalized once here (sitemap.rs:444) and again inside the walk
    # (sitemap.rs:306); the Rust does both, and canonicalization is idempotent.
    assert policy.canonicalize_calls == [raw_seed, "https://example.com/Index.xml"]
    assert [entry.url.geturl() for entry in entries] == ["https://example.com/a/"]
    assert fetcher.fetched("GET") == ["https://example.com/Index.xml"]


async def test_seed_from_sitemaps_probes_the_host_variants() -> None:
    for strip_www in (True, False):
        fetcher = FakeFetcher()
        await seed_from_sitemaps(fetcher, urlsplit("https://example.com/"), [], 5.0, FakePolicy(), strip_www)
        # The `www` host variant is probed only when the canonicalization keeps it.
        assert ("https://www.example.com/sitemap.xml" in fetcher.fetched("HEAD")) is strip_www


async def test_seed_from_sitemaps_returns_nothing_without_discoverable_pages() -> None:
    fetcher = FakeFetcher()
    fetcher.gets[INDEX] = SitemapResponse(status=200, body=urlset("https://elsewhere.example/a/").encode())
    assert await seed_from_sitemaps(fetcher, urlsplit("https://example.com/"), [INDEX], 5.0, FakePolicy(), True) == []
