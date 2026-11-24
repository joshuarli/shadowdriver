"""Tests for `grab.robots`.

robots.txt compliance is a crawl contract: the parser must pick the right
user-agent group, the longest matching rule wins with Allow breaking ties,
and crawl-delay values are bounded. Page-level ``<meta name="robots">``
handling is covered at the bottom.
"""

from __future__ import annotations

from datetime import timedelta

import pytest

from grab.robots import (
    Rule,
    allow_all,
    allowed,
    match_pattern,
    meta_robots_nofollow,
    parse,
    should_enqueue_page_links,
)

# --- allowed(): parsing and matching together -------------------------------


@pytest.mark.parametrize(
    ("data", "agent", "path", "expected"),
    [
        # A bare Disallow: / blocks the whole site.
        ("User-agent: *\nDisallow: /\n", "grab", "/", False),
        ("User-agent: *\nDisallow: /\n", "grab", "/anything", False),
        # Allow re-opens a path under a broader Disallow.
        ("User-agent: *\nDisallow: /private\nAllow: /public\n", "grab", "/private", False),
        ("User-agent: *\nDisallow: /private\nAllow: /public\n", "grab", "/private/more", False),
        ("User-agent: *\nDisallow: /private\nAllow: /public\n", "grab", "/public", True),
        ("User-agent: *\nDisallow: /private\nAllow: /public\n", "grab", "/other", True),
        # The longer (more specific) pattern wins over a shorter one.
        ("User-agent: *\nAllow: /foo/bar\nDisallow: /foo\n", "grab", "/foo/bar", True),
        ("User-agent: *\nAllow: /foo/bar\nDisallow: /foo\n", "grab", "/foo/baz", False),
        # A group naming a different agent does not apply; * is the fallback.
        ("User-agent: google\nDisallow: /\nUser-agent: *\nAllow: /\n", "google", "/anything", False),
        ("User-agent: google\nDisallow: /\nUser-agent: *\nAllow: /\n", "grab", "/anything", True),
        # Wildcards and anchors.
        ("User-agent: *\nDisallow: /*/private\n", "grab", "/a/private", False),
        ("User-agent: *\nDisallow: /*/private\n", "grab", "/foo/private/bar", False),
        ("User-agent: *\nDisallow: /*/private\n", "grab", "/public", True),
        ("User-agent: *\nDisallow: /tmp$\n", "grab", "/tmp", False),
        ("User-agent: *\nDisallow: /tmp$\n", "grab", "/tmp/file", True),
        # An empty Disallow allows everything and cannot re-allow either.
        ("User-agent: *\nDisallow:\n", "grab", "/", True),
        ("User-agent: *\nDisallow:\n", "grab", "/anything", True),
        ("User-agent: *\nDisallow: /private\nDisallow:\n", "grab", "/private", False),
        ("User-agent: *\nDisallow: /private\nDisallow:\n", "grab", "/public", True),
        # An empty path is treated as root.
        ("User-agent: *\nDisallow: /\n", "grab", "", False),
        # Comments are stripped before parsing, including inside values.
        ("# header\nUser-agent: * # everything\nDisallow: /foo#bar\n", "grab", "/foo", False),
        ("# header\nUser-agent: * # everything\nDisallow: /foo#bar\n", "grab", "/foobar", False),
        # Malformed lines are ignored.
        ("User-agent: *\nDisallow\n\n: value\n   \nDisallow: /x\n", "grab", "/x", False),
        ("User-agent: *\nDisallow\n\n: value\n   \nDisallow: /x\n", "grab", "/other", True),
        # LF, CRLF and a missing final newline all parse.
        ("User-agent: *\nDisallow: /x", "grab", "/x", False),
        ("User-agent: *\r\nDisallow: /x\r\n", "grab", "/x", False),
        ("User-agent: *\nDisallow: /x\n", "grab", "/x", False),
        # Only the first colon separates field from value.
        ("User-agent: *\nDisallow: /search:old\n", "grab", "/search:old", False),
        # Agent matching is case-insensitive and accepts substrings.
        ("User-agent: GOOGLEBOT\nDisallow: /\n", "GoogleBot", "/x", False),
        ("User-agent: GOOGLEBOT\nDisallow: /\n", "googlebot", "/x", False),
        ("User-agent: ra\nDisallow: /\nUser-agent: *\nAllow: /\n", "grab", "/x", False),
        ("User-agent: ra\nDisallow: /\nUser-agent: *\nAllow: /\n", "other", "/x", True),
        # The longest matching agent token selects the group.
        ("User-agent: grab\nAllow: /\nUser-agent: grabber\nDisallow: /\n", "grab", "/x", True),
        ("User-agent: grab\nAllow: /\nUser-agent: grabber\nDisallow: /\n", "grabber", "/x", False),
        # A non-* group that does not match falls back to the * group.
        ("User-agent: google\nDisallow: /\nUser-agent: *\nDisallow: /only\n", "grab", "/only", False),
        ("User-agent: google\nDisallow: /\nUser-agent: *\nDisallow: /only\n", "grab", "/other", True),
        # The last * group wins.
        ("User-agent: *\nDisallow: /a\nUser-agent: *\nDisallow: /b\n", "grab", "/a", True),
        ("User-agent: *\nDisallow: /a\nUser-agent: *\nDisallow: /b\n", "grab", "/b", False),
        # Equal-length patterns resolve in favour of Allow, in either order.
        ("User-agent: *\nDisallow: /same\nAllow: /same\n", "grab", "/same", True),
        ("User-agent: *\nAllow: /same\nDisallow: /same\n", "grab", "/same", True),
        # Directives before any User-agent line belong to no group.
        ("Disallow: /\nAllow: /x\nSitemap: https://example.com/s.xml\n", "grab", "/anything", True),
    ],
)
def test_allowed(data: str, agent: str, path: str, expected: bool) -> None:
    assert allowed(parse(data, agent), path) is expected


def test_allow_all_permits_everything() -> None:
    matcher = allow_all()
    assert allowed(matcher, "/anything")
    assert allowed(matcher, "/")


# --- parse(): group structure -----------------------------------------------


def test_parse_group_boundaries() -> None:
    # Consecutive User-agent lines share one group.
    shared = "User-agent: a\nUser-agent: b\nDisallow: /x\n"
    for agent in ("a", "b", "abc"):
        assert not allowed(parse(shared, agent), "/x")

    # A User-agent line after rules starts a new group.
    split = "User-agent: a\nDisallow: /x\nUser-agent: b\nDisallow: /y\n"
    assert parse(split, "a").rules == (Rule(pattern="/x", allow=False),)
    assert parse(split, "b").rules == (Rule(pattern="/y", allow=False),)

    # A Crawl-delay line closes the group even though it adds no rule.
    delayed = "User-agent: a\nCrawl-delay: 5\nUser-agent: b\nDisallow: /x\n"
    group_a = parse(delayed, "a")
    assert group_a.rules == ()
    assert group_a.crawl_delay == timedelta(seconds=5)
    assert parse(delayed, "b").rules == (Rule(pattern="/x", allow=False),)

    # Directives before any User-agent line belong to no group.
    orphan = parse("Disallow: /\nAllow: /x\nSitemap: https://example.com/s.xml\n", "grab")
    assert orphan.rules == ()
    assert allowed(orphan, "/anything")


def test_sitemaps_are_collected_across_groups() -> None:
    data = (
        "Sitemap: https://example.com/a.xml\n"
        "User-agent: a\nDisallow: /\n"
        "Sitemap: https://example.com/b.xml\n"
    )
    matcher = parse(data, "a")
    assert matcher.sitemaps == ("https://example.com/a.xml", "https://example.com/b.xml")
    assert not allowed(matcher, "/x")

    # Empty Sitemap values are skipped.
    assert parse("Sitemap:\nSitemap: https://example.com/a.xml\n", "grab").sitemaps == (
        "https://example.com/a.xml",
    )


# --- match_pattern -----------------------------------------------------------


@pytest.mark.parametrize(
    ("pattern", "path", "expected"),
    [
        ("/private", "/private", True),
        ("/private", "/private/more", True),
        ("/private", "/pub", False),
        ("/*/private", "/a/private", True),
        ("/*/private", "/a/b/private", True),
        ("*/private", "/private", True),
        ("*", "/anything", True),
        ("*", "/", True),
        ("", "/anything", True),
        ("/tmp$", "/tmp", True),
        ("/tmp$", "/tmp/file", False),
        ("/foo*", "/foo", True),
        ("/foo*", "/foobar", True),
        ("/foo*$", "/foo", True),
        ("/foo*$", "/foobar", False),
        ("/foo*$", "/barfoo", False),
        ("/a*b*c$", "/axxbyyc", True),
        ("/a*b*c$", "/axxbyy", False),
        ("/private$", "/private/more", False),
        ("$", "", True),
        ("$", "/", False),
    ],
)
def test_match_pattern(pattern: str, path: str, expected: bool) -> None:
    assert match_pattern(pattern, path) is expected


# --- crawl-delay -------------------------------------------------------------


@pytest.mark.parametrize("value", ["1", "1.5", "0.25", " 2 ", "1e1", "0.1"])
def test_crawl_delay_parses(value: str) -> None:
    matcher = parse(f"User-agent: *\nCrawl-delay: {value}\n", "grab")
    assert matcher.crawl_delay == timedelta(seconds=float(value))


@pytest.mark.parametrize(
    "value", ["0", "-1", "-0.5", "abc", "1s", "", "nan", "inf", "-inf", "1e20", "1e999"]
)
def test_crawl_delay_rejects_invalid_values(value: str) -> None:
    """Non-positive and unparseable delays are ignored.

    NaN, infinity and values too large for a ``timedelta`` are rejected too;
    a hostile robots.txt must not crash or stall the crawl.
    """
    matcher = parse(f"User-agent: *\nCrawl-delay: {value}\n", "grab")
    assert matcher.crawl_delay == timedelta(0)


def test_crawl_delay_is_per_group() -> None:
    data = "User-agent: google\nCrawl-delay: 5\nUser-agent: *\nCrawl-delay: 1\n"
    assert parse(data, "google").crawl_delay == timedelta(seconds=5)
    assert parse(data, "grab").crawl_delay == timedelta(seconds=1)


# --- page-level <meta name="robots"> -----------------------------------------


@pytest.mark.parametrize(
    ("name", "content", "expected"),
    [
        ("robots", "nofollow", True),
        ("ROBOTS", "NOFOLLOW", True),
        ("robots", "noindex, nofollow", True),
        ("robots", "noindex,  nofollow ", True),
        ("robots", " nofollow ", True),
        ("robots", "nofollow,nofollow", True),
        ("robots", "noindex", False),
        ("robots", "index, follow", False),
        ("robots", "nofollowx", False),
        ("robots", "", False),
        ("description", "nofollow", False),
        ("", "nofollow", False),
    ],
)
def test_meta_robots_nofollow(name: str, content: str, expected: bool) -> None:
    assert meta_robots_nofollow(name, content) is expected


def test_should_enqueue_page_links_matrix() -> None:
    # A nofollow page is still saved with its assets, but page links found on
    # it are not enqueued -- and only when --robots is respected.
    assert not should_enqueue_page_links(respect_robots=True, meta_robots_nofollow=True)
    assert should_enqueue_page_links(respect_robots=True, meta_robots_nofollow=False)
    assert should_enqueue_page_links(respect_robots=False, meta_robots_nofollow=True)
    assert should_enqueue_page_links(respect_robots=False, meta_robots_nofollow=False)
