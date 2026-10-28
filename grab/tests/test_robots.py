"""Tests for `grab.robots`.

The first block ports every test from the ``mod tests`` block of
``src/robots.rs``; the rest cover behaviors that module implements, including
the page-level ``<meta name="robots">`` behavior.
"""

from __future__ import annotations

from datetime import timedelta

import pytest

from grab.robots import (
    Matcher,
    Rule,
    allow_all,
    allowed,
    match_pattern,
    meta_robots_nofollow,
    parse,
    should_enqueue_page_links,
)

# --- ported from src/robots.rs ------------------------------------------------


def test_allow_all() -> None:
    matcher = allow_all()
    assert allowed(matcher, "/anything")
    assert allowed(matcher, "/")


def test_disallow_slash() -> None:
    matcher = parse("User-agent: *\nDisallow: /\n", "grab")
    assert not allowed(matcher, "/")
    assert not allowed(matcher, "/anything")


def test_allow_path() -> None:
    matcher = parse("User-agent: *\nDisallow: /private\nAllow: /public\n", "grab")
    assert not allowed(matcher, "/private")
    assert not allowed(matcher, "/private/more")
    assert allowed(matcher, "/public")
    assert allowed(matcher, "/other")


def test_longer_rule_wins() -> None:
    matcher = parse("User-agent: *\nAllow: /foo/bar\nDisallow: /foo\n", "grab")
    assert allowed(matcher, "/foo/bar")
    assert not allowed(matcher, "/foo/baz")


def test_specific_agent() -> None:
    data = "User-agent: google\nDisallow: /\nUser-agent: *\nAllow: /\n"
    matcher = parse(data, "grab")
    assert allowed(matcher, "/anything")
    matcher_google = parse(data, "google")
    assert not allowed(matcher_google, "/anything")


def test_wildcard_pattern() -> None:
    matcher = parse("User-agent: *\nDisallow: /*/private\n", "grab")
    assert not allowed(matcher, "/a/private")
    assert not allowed(matcher, "/foo/private/bar")
    assert allowed(matcher, "/public")


def test_anchored_pattern() -> None:
    matcher = parse("User-agent: *\nDisallow: /tmp$\n", "grab")
    assert not allowed(matcher, "/tmp")
    assert allowed(matcher, "/tmp/file")


def test_sitemap_collection() -> None:
    matcher = parse("Sitemap: https://example.com/sitemap.xml\nUser-agent: *\nDisallow:\n", "grab")
    assert matcher.sitemaps == ("https://example.com/sitemap.xml",)


# --- parsing: fields, groups and comments -------------------------------------


def test_parse_returns_no_rules_without_a_group() -> None:
    """Directives before any User-agent line belong to no group."""
    matcher = parse("Disallow: /\nAllow: /x\nSitemap: https://example.com/s.xml\n", "grab")
    assert matcher.rules == ()
    assert allowed(matcher, "/anything")
    assert matcher.sitemaps == ("https://example.com/s.xml",)


def test_consecutive_user_agent_lines_share_one_group() -> None:
    data = "User-agent: a\nUser-agent: b\nDisallow: /x\n"
    for agent in ("a", "b", "abc"):
        assert not allowed(parse(data, agent), "/x")


def test_new_user_agent_line_after_rules_starts_a_new_group() -> None:
    data = "User-agent: a\nDisallow: /x\nUser-agent: b\nDisallow: /y\n"
    assert parse(data, "a").rules == (Rule(pattern="/x", allow=False),)
    assert parse(data, "b").rules == (Rule(pattern="/y", allow=False),)


def test_crawl_delay_starts_a_new_group() -> None:
    """A Crawl-delay line closes the group even though it adds no rule."""
    data = "User-agent: a\nCrawl-delay: 5\nUser-agent: b\nDisallow: /x\n"
    group_a = parse(data, "a")
    assert group_a.rules == ()
    assert group_a.crawl_delay == timedelta(seconds=5)
    assert parse(data, "b").rules == (Rule(pattern="/x", allow=False),)


def test_empty_disallow_allows_everything() -> None:
    matcher = parse("User-agent: *\nDisallow:\n", "grab")
    assert allowed(matcher, "/")
    assert allowed(matcher, "/anything")


def test_empty_disallow_does_not_reallow() -> None:
    """An empty value is skipped, so it cannot re-allow a still-matching rule."""
    matcher = parse("User-agent: *\nDisallow: /private\nDisallow:\n", "grab")
    assert not allowed(matcher, "/private")
    assert allowed(matcher, "/public")


def test_empty_path_is_treated_as_root() -> None:
    matcher = parse("User-agent: *\nDisallow: /\n", "grab")
    assert not allowed(matcher, "")


def test_comments_are_stripped_before_parsing() -> None:
    data = "# header\nUser-agent: * # everything\nDisallow: /foo#bar\n"
    matcher = parse(data, "grab")
    assert matcher.rules == (Rule(pattern="/foo", allow=False),)
    assert not allowed(matcher, "/foo")
    assert not allowed(matcher, "/foobar")


def test_malformed_lines_are_ignored() -> None:
    data = "User-agent: *\nDisallow\n\n: value\n   \nDisallow: /x\n"
    assert parse(data, "grab").rules == (Rule(pattern="/x", allow=False),)


def test_lf_crlf_and_final_line_without_newline() -> None:
    for data in (
        "User-agent: *\nDisallow: /x",
        "User-agent: *\r\nDisallow: /x\r\n",
        "User-agent: *\nDisallow: /x\n",
    ):
        assert not allowed(parse(data, "grab"), "/x")


def test_first_colon_splits_the_field() -> None:
    """Only the first colon separates key from value."""
    data = "User-agent: *\nDisallow: /search:old\n"
    assert parse(data, "grab").rules == (Rule(pattern="/search:old", allow=False),)


# --- agent selection ----------------------------------------------------------


def test_agent_match_is_case_insensitive() -> None:
    data = "User-agent: GOOGLEBOT\nDisallow: /\n"
    assert not allowed(parse(data, "GoogleBot"), "/x")
    assert not allowed(parse(data, "googlebot"), "/x")


def test_agent_match_accepts_substrings() -> None:
    """Rust matches on prefix or containment, not on equality."""
    data = "User-agent: ra\nDisallow: /\nUser-agent: *\nAllow: /\n"
    assert not allowed(parse(data, "grab"), "/x")
    assert allowed(parse(data, "other"), "/x")


def test_longest_agent_token_wins() -> None:
    data = "User-agent: grab\nAllow: /\nUser-agent: grabber\nDisallow: /\n"
    assert allowed(parse(data, "grab"), "/x")
    assert not allowed(parse(data, "grabber"), "/x")


def test_star_group_is_the_fallback() -> None:
    data = "User-agent: google\nDisallow: /\nUser-agent: *\nDisallow: /only\n"
    assert not allowed(parse(data, "grab"), "/only")
    assert allowed(parse(data, "grab"), "/other")


def test_last_star_group_wins() -> None:
    data = "User-agent: *\nDisallow: /a\nUser-agent: *\nDisallow: /b\n"
    matcher = parse(data, "grab")
    assert matcher.rules == (Rule(pattern="/b", allow=False),)
    assert allowed(matcher, "/a")
    assert not allowed(matcher, "/b")


def test_sitemaps_are_collected_across_groups() -> None:
    data = "Sitemap: https://example.com/a.xml\nUser-agent: a\nDisallow: /\nSitemap: https://example.com/b.xml\n"
    matcher = parse(data, "a")
    assert matcher.sitemaps == ("https://example.com/a.xml", "https://example.com/b.xml")
    assert not allowed(matcher, "/x")


def test_empty_sitemap_value_is_skipped() -> None:
    assert parse("Sitemap:\nSitemap: https://example.com/a.xml\n", "grab").sitemaps == (
        "https://example.com/a.xml",
    )


# --- match_pattern ------------------------------------------------------------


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


def test_allow_wins_a_tie() -> None:
    """Equal-length patterns resolve in favour of Allow (robots.rs:156)."""
    matcher = parse("User-agent: *\nDisallow: /same\nAllow: /same\n", "grab")
    assert allowed(matcher, "/same")
    matcher = parse("User-agent: *\nAllow: /same\nDisallow: /same\n", "grab")
    assert allowed(matcher, "/same")


# --- crawl-delay --------------------------------------------------------------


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
    Rust panics on all of those (``robots.rs:233``). The last case used to raise
    ``OverflowError`` out of ``parse``, so a hostile robots.txt failed the site
    it was supposed to be polite to.
    """
    matcher = parse(f"User-agent: *\nCrawl-delay: {value}\n", "grab")
    assert matcher.crawl_delay == timedelta(0)


def test_crawl_delay_is_per_group() -> None:
    data = "User-agent: google\nCrawl-delay: 5\nUser-agent: *\nCrawl-delay: 1\n"
    assert parse(data, "google").crawl_delay == timedelta(seconds=5)
    assert parse(data, "grab").crawl_delay == timedelta(seconds=1)


def test_allow_all_matcher_shape() -> None:
    matcher = allow_all()
    assert matcher == Matcher(rules=(), sitemaps=(), crawl_delay=timedelta(0))


# --- page-level <meta name="robots"> ------------------------------------------
# Ports the two meta-robots tests from src/asset/html.rs:1253-1283, which is
# where the Rust detects the flag that controls this behavior.


def test_meta_robots_nofollow_reported_when_respected() -> None:
    assert meta_robots_nofollow("robots", "noindex, nofollow")


def test_meta_robots_nofollow_ignored_when_not_respected() -> None:
    """The flag is detected either way; only ``--robots`` acts on it (cloner.rs:3247)."""
    assert meta_robots_nofollow("robots", "nofollow")
    assert should_enqueue_page_links(respect_robots=False, meta_robots_nofollow=True)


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
    assert not should_enqueue_page_links(respect_robots=True, meta_robots_nofollow=True)
    assert should_enqueue_page_links(respect_robots=True, meta_robots_nofollow=False)
    assert should_enqueue_page_links(respect_robots=False, meta_robots_nofollow=True)
    assert should_enqueue_page_links(respect_robots=False, meta_robots_nofollow=False)
