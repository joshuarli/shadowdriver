"""Tests for :mod:`grab.urlx`.

Covers the crawl contract: seed parsing, canonicalization, scope matching,
dedup keys, mirror paths and the page/asset classifiers. WHATWG parser edge
cases are pinned only where they change crawl behavior (IDN hosts, dot
segments, unsafe schemes, percent-encoded paths).
"""

from __future__ import annotations

import re

import pytest

from grab import urlx
from grab.urlx import (
    DEFAULT_RESERVED,
    Kind,
    ScopeConfig,
    SubdomainsAll,
    SubdomainsNone,
    SubdomainsSome,
    TraversalDirection,
    Url,
    UrlxError,
    _is_cdn_param_segment,
    _safe_raw_query,
    binary_exts,
    blacklisted_asset,
    canonicalize,
    disallowed_page,
    ext,
    in_scope,
    is_shopify_checkout_web,
    is_tracking_subdomain,
    key,
    likely_page,
    local_path,
    mime_to_ext,
    normalize,
    original_image,
    parse_seed,
    rel,
    same_registrable_domain,
    same_site,
    substack_archive_page,
    traversal_direction,
)

# --------------------------------------------------------------------------
# Helpers
# --------------------------------------------------------------------------


def percent_decode_str(s: str) -> str:
    """Simulate an HTTP server's percent-decoding.

    Decodes %XX → byte; passes non-% characters through; leaves invalid
    sequences (trailing %, % not followed by two hex digits) as-is.
    """
    if "%" not in s:
        return s
    raw = s.encode("utf-8")
    out = bytearray()
    i = 0
    while i < len(raw):
        if raw[i] == 0x25 and i + 2 < len(raw) and (h := hex_val(raw[i + 1])) is not None and (low := hex_val(raw[i + 2])) is not None:
            out.append((h << 4) | low)
            i += 3
        else:
            out.append(raw[i])
            i += 1
    return out.decode("utf-8", errors="replace")


def hex_val(b: int) -> int | None:
    if ord("0") <= b <= ord("9"):
        return b - ord("0")
    if ord("a") <= b <= ord("f"):
        return b - ord("a") + 10
    if ord("A") <= b <= ord("F"):
        return b - ord("A") + 10
    return None


# --------------------------------------------------------------------------
# Seeds and URL parsing
# --------------------------------------------------------------------------


def test_parse_seed_forms() -> None:
    # A bare host defaults to https; a full URL keeps its path.
    u = parse_seed("example.com", True, True, False)
    assert (u.scheme, u.host, u.path) == ("https", "example.com", "/")
    u = parse_seed("https://example.com/docs", True, True, False)
    assert u.path == "/docs"
    # http_only switches the assumed scheme; an explicit scheme wins.
    assert parse_seed("example.com", True, True, True).scheme == "http"
    assert parse_seed("https://example.com", True, True, True).scheme == "https"
    # strip_www defaults off.
    assert parse_seed("www.example.com", True, False, False).host == "www.example.com"


def test_parse_seed_rejects_empty_and_hostless() -> None:
    for arg in ("", "   ", "ex ample.com", "https:example.com"):
        with pytest.raises(UrlxError):
            parse_seed(arg, True, True, False)
    with pytest.raises(UrlxError, match="no host"):
        parse_seed("file:///etc/passwd", True, True, False)


def test_strip_www_only_when_it_is_the_sole_subdomain() -> None:
    assert parse_seed("www.example.com", True, True, False).host == "example.com"
    # A deeper www is not the registrable apex.
    assert parse_seed("www.foo.example.com", True, True, False).host == "www.foo.example.com"


def test_url_parse_rejects_relative_references() -> None:
    with pytest.raises(UrlxError):
        Url.parse("page.html")
    with pytest.raises(UrlxError):
        Url.parse("//example.com/page")


def test_url_round_trips_canonical_forms() -> None:
    for text in (
        "https://example.com/",
        "https://example.com/docs",
        "https://example.com:8443/x",
        "http://example.com/x?y=1#z",
        "https://sub.example.com/a/b/?c=1",
    ):
        assert str(Url.parse(text)) == text


def test_default_ports_are_dropped_for_scheme() -> None:
    assert Url.parse("http://example.com:80/x").port is None
    assert Url.parse("https://example.com:443/x").port is None
    # A non-default port survives, and an equal port on the other scheme is kept.
    assert Url.parse("https://example.com:8443/x").port == 8443
    assert Url.parse("http://example.com:443/x").port == 443


def test_http_urls_require_a_host() -> None:
    # Extra slashes collapse into the authority, so the text after them is the
    # host; an authority that really is empty is a parse failure.
    assert str(Url.parse("https:///x")) == "https://x/"
    with pytest.raises(UrlxError, match="empty host"):
        Url.parse("https://@/x")
    with pytest.raises(UrlxError, match="empty host"):
        Url.parse("https://:8080/x")


@pytest.mark.parametrize(
    ("host", "expected"),
    [
        # Internationalized names are punycoded.
        ("bücher.de", "xn--bcher-kva.de"),
        ("münchen.de", "xn--mnchen-3ya.de"),
        # The host is percent-decoded before it is processed.
        ("ex%61mple.com", "example.com"),
        # WHATWG's "ends in a number" rule canonicalizes IPv4 spellings.
        ("127.1", "127.0.0.1"),
        ("2130706433", "127.0.0.1"),
        # Fullwidth forms map to ASCII.
        ("ＡＢＣ.com", "abc.com"),  # noqa: RUF001 — the fullwidth forms are the case
    ],
)
def test_hosts_are_canonicalized(host: str, expected: str) -> None:
    assert Url.parse(f"http://{host}/").host == expected


@pytest.mark.parametrize(
    "host",
    [
        "1.2.3.4.5",  # five parts
        "256.1.1.1",  # a part above 255
        "a%20b.com",  # a denied code point after decoding
        "%ff.com",  # not valid UTF-8 once decoded
        "xn--",  # malformed punycode
        "a^b.com",  # the WHATWG deny list
        "a|b.com",
    ],
)
def test_hosts_with_unsafe_or_malformed_names_are_rejected(host: str) -> None:
    with pytest.raises(UrlxError):
        Url.parse(f"http://{host}/")


def test_idna_host_is_punycoded() -> None:
    u = Url.parse("https://münchen.de/straße")
    assert u.host == "xn--mnchen-3ya.de"
    assert u.path == "/stra%C3%9Fe"


def test_a_numeric_host_is_in_scope_for_its_canonical_spelling() -> None:
    """`http://127.1/` is `127.0.0.1`, so a link to it stays in scope.

    Left as the domain `127.1`, `same_site` judged it a different site and the
    link was never crawled.
    """
    seed = parse_seed("http://127.0.0.1/", True, True, False)
    assert same_site(seed, Url.parse("http://127.1/"), SubdomainsAll())


def test_input_whitespace_is_preprocessed() -> None:
    # ASCII tab/newline are dropped wherever they appear, and C0 controls and
    # space are trimmed from both ends. Interior spaces are encoded, not
    # dropped: they are real URL content.
    assert str(Url.parse("https://example.com/a\tb")) == "https://example.com/ab"
    assert str(Url.parse("https://example.com/a\nb")) == "https://example.com/ab"
    assert str(Url.parse("https://exa\tmple.com/x")) == "https://example.com/x"
    assert str(Url.parse(" \x00https://example.com/x\n")) == "https://example.com/x"
    assert str(Url.parse("https://example.com/a b")) == "https://example.com/a%20b"


def test_path_dot_segments_are_resolved_at_parse_time() -> None:
    assert Url.parse("https://example.com/a/b/../c").path == "/a/c"
    assert Url.parse("https://example.com/a/./b").path == "/a/b"
    assert Url.parse("https://example.com/a/b/../").path == "/a/"
    assert Url.parse("https://example.com/../../x").path == "/x"
    # Percent-encoded dot segments count too.
    assert Url.parse("https://example.com/a/%2e%2e/b").path == "/b"


def test_dot_segment_ending_the_path_keeps_its_trailing_slash() -> None:
    # A trailing dot segment resolves to a directory, not the parent
    # directory's file; local_path() turns that into index.html in the same
    # place a browser does.
    assert Url.parse("https://example.com/a/b/..").path == "/a/"
    assert Url.parse("https://example.com/a/.").path == "/a/"
    assert Url.parse("https://example.com/a/..").path == "/"
    assert Url.parse("https://example.com/..").path == "/"
    assert Url.parse("https://example.com/a/%2e%2e").path == "/"
    assert Url.parse("https://example.com/a/.").path == Url.parse("https://example.com/a/./").path


def test_path_bytes_are_percent_encoded() -> None:
    assert Url.parse("https://example.com/a b/c").path == "/a%20b/c"
    assert Url.parse("https://example.com/café").path == "/caf%C3%A9"
    # Existing escapes are preserved verbatim (they name real files on disk).
    assert Url.parse("https://example.com/image%2F1371349").path == "/image%2F1371349"


def test_a_backslash_is_a_separator_before_the_query_only() -> None:
    """`\\` separates path segments, and stops doing so once the query begins.

    A query holding a Windows path is part of the URL's identity: the backslash
    is percent-encoded (`%5C`) rather than rewritten to `/`, so the reference
    keeps one key, mirror filename and seen row.
    """
    base = parse_seed("https://example.com/a/b/c.html", True, True, False)
    assert str(normalize(base, "https://example.com/dir\\sub?x=1", True, True)) == (
        "https://example.com/dir/sub?x=1"
    )
    assert str(normalize(base, "https://example.com/p.html?q=a\\b", True, True)) == (
        "https://example.com/p.html?q=a%5Cb"
    )


def test_a_special_scheme_without_slashes_is_relative_to_the_base() -> None:
    """`https:/about` is the base's `/about`, not a host named `about`.

    WHATWG's special relative-or-authority rule: a reference repeating the
    base's special scheme without `//` is read as relative. Parsed as absolute,
    grab fetches and mirrors hosts it should never visit.
    """
    base = parse_seed("https://example.com/a/b/c.html", True, True, False)
    assert str(normalize(base, "https:/about", True, True)) == "https://example.com/about"
    assert str(normalize(base, "https:a/b", True, True)) == "https://example.com/a/b/a/b"
    assert str(normalize(base, "https:?q=1", True, True)) == "https://example.com/a/b/c.html?q=1"
    # A different scheme is an absolute URL, and `//host/path` still is one.
    assert str(normalize(base, "http://other.com/x", True, True)) == "http://other.com/x"
    assert str(normalize(base, "https://other.com/x", True, True)) == "https://other.com/x"


# --------------------------------------------------------------------------
# Canonicalization and normalize()
# --------------------------------------------------------------------------


def test_canonical_form() -> None:
    # Scheme and host lowercase; fragment and default port are dropped.
    u = parse_seed("HTTPS://Example.COM/Path", True, True, False)
    assert (u.scheme, u.host, u.path) == ("https", "example.com", "/Path")
    u = parse_seed("https://example.com/page#section", True, True, False)
    assert u.fragment is None
    u = parse_seed("https://example.com:443/foo", True, True, False)
    assert u.port is None
    # Redundant slashes and dot segments collapse; meaningful trailing
    # slashes and non-empty queries survive.
    u = parse_seed("https://example.com//a//b/./c/../", True, True, False)
    assert u.path == "/a/b/"
    assert parse_seed("https://example.com/docs/", True, True, False).path == "/docs/"
    assert parse_seed("https://example.com/docs", True, True, False).path == "/docs"
    assert parse_seed("https://example.com/p?", True, True, False).query is None
    assert parse_seed("https://example.com/p?a=1", True, True, False).query == "a=1"


def test_query_parameters_are_sorted_when_enabled() -> None:
    sorted_u = parse_seed("https://example.com/p?b=2&a=1", True, True, False)
    assert sorted_u.query == "a=1&b=2"
    unsorted = parse_seed("https://example.com/p?b=2&a=1", False, True, False)
    assert unsorted.query == "b=2&a=1"
    # The sort is stable for duplicate keys and treats bare pairs as keys.
    u = parse_seed("https://example.com/p?b=2&a=1&b=1", True, True, False)
    assert u.query == "a=1&b=2&b=1"
    u = parse_seed("https://example.com/p?b&a=1", True, True, False)
    assert u.query == "a=1&b"


def test_query_is_percent_encoded_but_keeps_sub_delimiters() -> None:
    u = parse_seed("https://example.com/p?q=a b&r=x/y?z", True, True, False)
    assert u.query == "q=a%20b&r=x/y?z"


def test_normalize_relative_reference() -> None:
    base = parse_seed("https://example.com/docs/", True, True, False)
    assert str(normalize(base, "page.html", True, True)) == "https://example.com/docs/page.html"
    assert str(normalize(base, "../x", True, True)) == "https://example.com/x"
    assert str(normalize(base, "/root", True, True)) == "https://example.com/root"
    assert str(normalize(base, "//other.com/p", True, True)) == "https://other.com/p"
    assert str(normalize(base, "?q=2", True, True)) == "https://example.com/docs/?q=2"


def test_normalize_absolute_reference() -> None:
    base = parse_seed("https://example.com", True, True, False)
    u = normalize(base, "HTTPS://EXAMPLE.COM/Path", True, True)
    assert (u.scheme, u.host, u.path) == ("https", "example.com", "/Path")
    # The reference's fragment is dropped.
    u = normalize(base, "https://other.com/page#section", True, True)
    assert u.fragment is None


def test_normalize_without_base_rejects_relative() -> None:
    with pytest.raises(UrlxError):
        normalize(None, "/page", True, True)


@pytest.mark.parametrize(
    "reference",
    [
        "   ",
        "#top",
        "javascript:void(0)",
        "java\tscript:alert(1)",  # tab inside the scheme is dropped first
        "ftp://example.com/x",
        "ws://example.com/x",
        "file:///etc/passwd",
    ],
)
def test_normalize_rejects_uncrawlable_references(reference: str) -> None:
    base = parse_seed("https://example.com", True, True, False)
    with pytest.raises(UrlxError):
        normalize(base, reference, True, True)


def test_safe_raw_query_preserves_escapes_and_encodes_stray_bytes() -> None:
    # Existing %XX escapes keep their case; a stray % and spaces are encoded.
    assert _safe_raw_query("q=%2f%2F") == "q=%2f%2F"
    assert _safe_raw_query("a%zz") == "a%25zz"
    assert _safe_raw_query("100%") == "100%25"
    assert _safe_raw_query("q=hello world") == "q=hello%20world"
    assert _safe_raw_query("") == ""


# --------------------------------------------------------------------------
# Scope
# --------------------------------------------------------------------------


def test_same_site() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    same = parse_seed("https://example.com/foo", True, True, False)
    sub = parse_seed("https://sub.example.com", True, True, False)
    other = parse_seed("https://other.com", True, True, False)
    assert same_site(seed, same, SubdomainsNone())
    assert same_site(seed, same, SubdomainsAll())
    assert same_site(seed, sub, SubdomainsAll())
    assert not same_site(seed, sub, SubdomainsNone())
    assert not same_site(seed, other, SubdomainsNone())
    assert not same_site(seed, other, SubdomainsAll())


def test_same_site_subdomain_some() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    foo = parse_seed("https://foo.example.com", True, True, False)
    bar = parse_seed("https://bar.example.com", True, True, False)
    subfoo = parse_seed("https://sub.foo.example.com", True, True, False)
    other = parse_seed("https://other.example.com", True, True, False)

    listed = SubdomainsSome(("foo", "bar"))
    assert same_site(seed, foo, listed)
    assert same_site(seed, bar, listed)
    # A subdomain of a listed prefix is in scope; an unlisted sibling is not.
    assert same_site(seed, subfoo, listed)
    assert not same_site(seed, other, listed)
    # An empty prefix list is exact-host only.
    assert same_site(seed, seed, SubdomainsSome(()))
    assert not same_site(seed, foo, SubdomainsSome(()))


def test_same_site_subdomain_never_goes_up() -> None:
    # Seed is a subdomain — parent and sibling subdomains must never match.
    seed = parse_seed("https://library.example.com", True, True, False)
    parent = parse_seed("https://example.com", True, True, False)
    sibling = parse_seed("https://blog.example.com", True, True, False)
    child = parse_seed("https://sub.library.example.com", True, True, False)

    assert not same_site(seed, parent, SubdomainsAll())
    assert not same_site(seed, sibling, SubdomainsAll())
    assert same_site(seed, child, SubdomainsAll())
    assert same_site(seed, seed, SubdomainsAll())


def test_same_registrable_domain_is_exact_host_match() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    same = parse_seed("https://example.com/x", True, True, False)
    sub = parse_seed("https://cdn.example.com/x", True, True, False)
    assert same_registrable_domain(seed, same)
    assert not same_registrable_domain(seed, sub)


def test_in_scope_applies_prefix_and_excludes() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    cfg = ScopeConfig(SubdomainsAll(), scope_prefix="/docs", exclude_paths=("/private",))
    assert in_scope(seed, Url.parse("https://example.com/docs/a"), cfg)
    assert not in_scope(seed, Url.parse("https://example.com/blog"), cfg)
    assert not in_scope(seed, Url.parse("https://example.com/docs/private/x"), cfg)
    assert not in_scope(seed, Url.parse("https://other.com/docs/a"), cfg)
    # An empty exclude entry is ignored rather than matching everything.
    assert in_scope(seed, Url.parse("https://example.com/docs/a"), ScopeConfig(SubdomainsNone(), "", ("",)))


def test_traversal_direction() -> None:
    def at(path: str) -> Url:
        return Url.parse(f"https://example.com{path}")

    assert traversal_direction(at("/a/b/"), at("/a/b/c")) is TraversalDirection.DOWN
    assert traversal_direction(at("/a/b/"), at("/a/b/c/d")) is TraversalDirection.DOWN
    assert traversal_direction(at("/a/b/"), at("/a/b")) is TraversalDirection.SAME
    assert traversal_direction(at("/a/b"), at("/a/b")) is TraversalDirection.SAME
    assert traversal_direction(at("/a/b/"), at("/a")) is TraversalDirection.UP
    assert traversal_direction(at("/a/b/"), at("/x")) is TraversalDirection.UP
    # Root referrer reaches anything below it.
    assert traversal_direction(at("/"), at("/x")) is TraversalDirection.DOWN
    assert traversal_direction(at("/"), at("/")) is TraversalDirection.SAME


# --------------------------------------------------------------------------
# Extensions, pages and assets
# --------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("url", "expected"),
    [
        ("https://example.com/file.pdf?v=2", ".pdf"),
        ("https://example.com/a.PDF", ".PDF"),  # case is preserved
        ("https://example.com/file", ""),
        ("https://example.com/a.b/file", ""),
        ("https://example.com/a.b/file.", "."),
        ("https://example.com/dir/", ""),
    ],
)
def test_ext(url: str, expected: str) -> None:
    assert ext(Url.parse(url)) == expected


@pytest.mark.parametrize(
    ("url", "expected"),
    [
        ("https://example.com/page", True),
        ("https://example.com/page.HTML", True),  # extension case ignored
        ("https://example.com/doc.pdf", False),
        ("https://example.com/doc.PDF", False),
    ],
)
def test_likely_page(url: str, expected: bool) -> None:
    assert likely_page(Url.parse(url)) is expected


def test_binary_exts_contains_the_download_extensions() -> None:
    exts = binary_exts()
    assert {".pdf", ".zip", ".css", ".js", ".png", ".woff2"} <= exts
    assert ".html" not in exts


def test_original_image() -> None:
    # A width= parameter marks a resized variant; the original drops it.
    transformed = Url.parse("https://example.com/cdn/shop/files/photo.jpg?v=7&width=2400")
    assert str(original_image(transformed)) == "https://example.com/cdn/shop/files/photo.jpg?v=7"

    generic = Url.parse("https://images.example.net/render/photo?width=2400&quality=80")
    assert str(original_image(generic)) == "https://images.example.net/render/photo?quality=80"

    # Other parameters survive, and a URL without width= is untouched.
    u = Url.parse("https://images.example.net/photo.jpg?w=1&width=2&v=3&width=4")
    assert str(original_image(u)) == "https://images.example.net/photo.jpg?w=1&v=3"
    unchanged = Url.parse("https://example.com/cdn/shop/files/photo.jpg?v=7")
    assert original_image(unchanged) is None


def test_original_image_width_parameter_rules() -> None:
    # Only the exact `width` key counts — `max_width` is not a resize hint.
    u = Url.parse("https://images.example.net/photo.jpg?max_width=2400&width=1200&width=2400")
    assert str(original_image(u)) == "https://images.example.net/photo.jpg?max_width=2400"
    # A `;` query separator is honored the same way `&` is.
    u = Url.parse("https://shop.example/cdn/photo.jpg?amp;width=500&v=7")
    assert str(original_image(u)) == "https://shop.example/cdn/photo.jpg?amp&v=7"
    # A bare `width` word is not a key=value pair.
    assert original_image(Url.parse("https://images.example.net/photo.jpg?width")) is None
    assert original_image(Url.parse("https://images.example.net/photo.jpg?width&a=1")) is None
    # A bare word is kept when a real width parameter is present too.
    u = Url.parse("https://images.example.net/photo.jpg?a=1&width&width=2&b=3")
    assert str(original_image(u)) == "https://images.example.net/photo.jpg?a=1&width&b=3"


def test_substack_archive_page() -> None:
    archive = Url.parse("https://example.substack.com/archive")
    assert substack_archive_page(archive)
    archive_slash = Url.parse("https://example.substack.com/archive/")
    assert substack_archive_page(archive_slash)
    archive_sub = Url.parse("https://example.substack.com/archive/2024")
    assert substack_archive_page(archive_sub)
    # Not archive root.
    article = Url.parse("https://example.substack.com/p/some-article")
    assert not substack_archive_page(article)
    archival = Url.parse("https://example.substack.com/archival")
    assert not substack_archive_page(archival)
    archive_cat = Url.parse("https://example.substack.com/archive-category")
    assert not substack_archive_page(archive_cat)
    # Non-substack host.
    other = Url.parse("https://example.com/archive")
    assert not substack_archive_page(other)


@pytest.mark.parametrize(
    ("url", "expected"),
    [
        # Cart, auth and account paths are never crawled as pages.
        ("https://example.com/cart", True),
        ("https://example.com/cart/", True),
        ("https://example.com/checkout", True),
        ("https://example.com/CHECKOUT", True),
        ("https://example.com/login", True),
        ("https://example.com/signin", True),
        ("https://example.com/signup", True),
        ("https://example.com/register", True),
        ("https://example.com/account", True),
        ("https://example.com/accounts", True),
        ("https://example.com/wishlist", True),
        ("https://example.com/search", True),
        ("https://example.com/basket", True),
        ("https://example.com/cdn-cgi/l/email-protection", True),
        ("https://example.com/cart?add=1", True),
        # Prefix semantics: /cart also matches /cartography.
        ("https://example.com/cartography", True),
        # Shopify paths.
        ("https://example.com/admin", True),
        ("https://example.com/admin/settings", True),
        ("https://example.com/shop/admin", True),
        ("https://example.com/orders", True),
        ("https://example.com/orders/123", True),
        ("https://example.com/services", True),
        ("https://example.com/services/login_with_shop", True),
        ("https://example.com/checkouts", True),
        ("https://example.com/checkouts/abc", True),
        ("https://example.com/recommendations/products", True),
        ("https://example.com/shop/recommendations/products", True),
        ("https://example.com/sf_foo", True),
        ("https://example.com/sf_redirect", True),
        ("https://example.com/collections/mens-sort_by-price", True),
        ("https://example.com/shop/collections/mens-sort_by-asc", True),
        ("https://example.com/collections/mens+accessories", True),
        ("https://example.com/shop/collections/mens+accessories", True),
        ("https://example.com/blogs/2024+page=2", True),
        ("https://example.com/shop/blogs/2024+page=2", True),
        # web-pixels sandbox scripts.
        ("https://example.com/web-pixels@6392291bw48edd0b4/sandbox/modern/products/pebble-lamp-vi", True),
        ("https://example.com/shop/web-pixels@abc123/sandbox.js", True),
        # customer authentication.
        ("https://example.com/customer_authentication", True),
        ("https://example.com/customer_authentication/redirect", True),
        ("https://example.com/shop/customer_authentication", True),
        ("https://example.com/not-customer_authentication", False),
        # Unaffected paths.
        ("https://example.com/about", False),
        ("https://example.com/products/sword", False),
        ("https://example.com/", False),
        ("https://example.com", False),
        # Nested /*/ patterns match the same segment at any depth.
        ("https://example.com/products/cart", True),
        ("https://example.com/shop/checkout", True),
        ("https://example.com/my/account", True),
        ("https://example.com/store/accounts", True),
        ("https://example.com/store/services", True),
        ("https://example.com/api/orders", True),
        # Clean no-match: a wildcard-free pattern anchors at the path start,
        # and partial segment names do not match.
        ("https://example.com/sword", False),
        ("https://example.com/product", False),
        ("https://example.com/notadmin", False),
        ("https://example.com/blogs", False),
        ("https://example.com/collections/", False),
        ("https://example.com/x/logo.png", False),
        ("https://example.com/collections/mens", False),
        ("https://example.com/shop/collections/mens", False),
        ("https://example.com/blogs/2024", False),
        ("https://example.com/x/cart", True),
        ("https://example.com/x/cart1", True),
    ],
)
def test_disallowed_page(url: str, expected: bool) -> None:
    u = Url.parse(url)
    assert disallowed_page(u) is expected, f"disallowed_page({url}) should be {expected}"


def test_is_tracking_subdomain() -> None:
    assert is_tracking_subdomain("pixel.wp.com")
    assert is_tracking_subdomain("pixel.facebook.com")
    assert is_tracking_subdomain("PIXEL.example.com")
    assert is_tracking_subdomain("track.pixel.example.org")
    assert not is_tracking_subdomain("example.com")
    assert not is_tracking_subdomain("pixelperfect.com")
    assert not is_tracking_subdomain("pixelated.co.uk")
    assert not is_tracking_subdomain("")


def test_blacklisted_asset() -> None:
    favicon = Url.parse("https://example.com/favicon.ico")
    assert blacklisted_asset(favicon)

    root_favicon = Url.parse("https://example.com/favicon.ico?v=2")
    assert blacklisted_asset(root_favicon)

    other = Url.parse("https://example.com/logo.png")
    assert not blacklisted_asset(other)

    path = Url.parse("https://example.com/images/favicon.ico")
    assert blacklisted_asset(path)

    not_icon = Url.parse("https://example.com/")
    assert not blacklisted_asset(not_icon)

    # Shopify checkout-web assets are blacklisted on any host.
    checkout_css = Url.parse("https://shop.example/cdn/shopifycloud/checkout-web/assets/app.css")
    assert is_shopify_checkout_web(checkout_css)
    assert blacklisted_asset(checkout_css)
    checkout_js = Url.parse("https://shop.example/cdn/shopifycloud/checkout-web/app.js")
    assert is_shopify_checkout_web(checkout_js)
    lookalike = Url.parse("https://shop.example/cdn/shopifycloud/checkout-web-extra/app.js")
    assert not is_shopify_checkout_web(lookalike)

    # Shopify web-pixels sandbox scripts.
    web_pixels = Url.parse(
        "https://example.com/web-pixels@6392291bw48edd0b4/sandbox/modern/products/pebble-lamp-vi"
    )
    assert blacklisted_asset(web_pixels)
    nested = Url.parse("https://example.com/shop/web-pixels@abc123/sandbox.js")
    assert blacklisted_asset(nested)


def test_blacklisted_asset_cdn_fragments() -> None:
    # Bare CDN param on publication domain — blacklisted.
    w_frag = Url.parse("https://wineterroirs.substack.com/w_424")
    assert blacklisted_asset(w_frag), "w_424 on pub domain should be blacklisted"

    c_frag = Url.parse("https://wineterroirs.substack.com/c_limit")
    assert blacklisted_asset(c_frag)

    f_frag = Url.parse("https://wineterroirs.substack.com/f_auto")
    assert blacklisted_asset(f_frag)

    # Full CDN URL on publication domain — also blacklisted.
    full_cdn = Url.parse(
        "https://wineterroirs.substack.com/w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg"
    )
    assert blacklisted_asset(full_cdn), "full CDN URL on pub domain should be blacklisted"

    # $s_ fragment on CDN host — blacklisted (missing source URL).
    s_frag = Url.parse("https://substackcdn.com/image/fetch/$s_!PB_O!")
    assert blacklisted_asset(s_frag), "$s_ fragment on CDN host should be blacklisted"

    # Real CDN URL on CDN host — NOT blacklisted.
    real_cdn = Url.parse(
        "https://substackcdn.com/image/fetch/w_1456,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg"
    )
    assert not blacklisted_asset(real_cdn), "real CDN URL should NOT be blacklisted"

    # Normal URLs — NOT blacklisted.
    normal = Url.parse("https://example.com/images/photo.jpg")
    assert not blacklisted_asset(normal)


@pytest.mark.parametrize(
    ("segment", "expected"),
    [
        ("w_424", True),
        ("w_1360", True),
        ("h_96", True),
        ("c_limit", True),
        ("c_fill", True),
        ("f_auto", True),
        ("f_webp", True),
        ("q_auto:good", True),
        ("q_auto:best", True),
        ("fl_progressive:steep", True),
        ("$s_!PB_O!", True),
        ("$s_!abc123!", True),
        # A bare w_/h_ still counts; the word-shaped arms need a remainder.
        ("w_", True),
        ("h_", True),
        ("c_", False),
        ("f_", False),
        ("q_", False),
        ("fl_", False),
        # Not CDN params.
        ("index.html", False),
        ("logo.png", False),
        ("p", False),
        ("some-article", False),
        ("", False),
        # Comma-separated forms: every part must be a CDN param.
        ("w_424,c_limit,f_webp", True),
        ("w_424,index.html", False),
    ],
)
def test_is_cdn_param_segment(segment: str, expected: bool) -> None:
    assert _is_cdn_param_segment(segment) is expected


def test_canonical_substack_cdn_dedup() -> None:
    # Two different CDN variants of the same source image canonicalize to the
    # same URL.
    a = Url.parse(
        "https://substackcdn.com/image/fetch/w_1456,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg"
    )
    b = Url.parse(
        "https://substackcdn.com/image/fetch/f_auto,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg"
    )

    ca = canonicalize(a, True, True)
    cb = canonicalize(b, True, True)

    assert ca == cb, "different CDN variants should canonicalize to the same URL"
    assert "substackcdn.com/image/fetch/" in str(ca), "still a CDN URL"
    assert "substack-post-media.s3.amazonaws.com" in str(ca), "source URL preserved"

    # Non-Substack URLs are unaffected.
    other = Url.parse("https://example.com/images/photo.jpg")
    co = canonicalize(other, True, True)
    assert co == other, "non-CDN URL unchanged"


# --------------------------------------------------------------------------
# Dedup keys
# --------------------------------------------------------------------------


def test_key() -> None:
    # /page and /page/ are the same page; the root slash is significant.
    a = Url.parse("https://example.com/page")
    b = Url.parse("https://example.com/page/")
    assert key(a) == key(b)
    assert key(a) == "https://example.com/page"
    assert key(Url.parse("https://example.com/")) == "https://example.com/"
    # A query does not resurrect the stripped slash.
    a = Url.parse("https://example.com/page/?q=1")
    b = Url.parse("https://example.com/page?q=1")
    assert key(a) == key(b)
    assert "page?q=1" in key(a)
    assert "/?" not in key(a)
    # Single-character paths keep their form.
    assert key(Url.parse("https://example.com/?q=1")) == "https://example.com/?q=1"
    assert key(Url.parse("https://example.com/a")) == "https://example.com/a"


# --------------------------------------------------------------------------
# Mirror paths
# --------------------------------------------------------------------------


def test_local_path_pages() -> None:
    assert local_path("example.com", parse_seed("https://example.com/", True, True, False), Kind.PAGE, "_grab") == "index.html"
    assert local_path("example.com", Url.parse("https://example.com/about"), Kind.PAGE, "_grab") == "about/index.html"
    # index.html/index.htm collapse into the directory.
    assert local_path("example.com", Url.parse("https://example.com/docs/index.html"), Kind.PAGE, "_grab") == "docs/index.html"
    assert local_path("example.com", Url.parse("https://example.com/docs/index.htm"), Kind.PAGE, "_grab") == "docs/index.html"
    assert local_path("example.com", Url.parse("https://example.com/index.html"), Kind.PAGE, "_grab") == "index.html"
    # Other hosts get their own top-level directory.
    assert local_path("example.com", Url.parse("https://other.com/about"), Kind.PAGE, "_grab") == "other.com/about/index.html"
    # A trailing dot segment resolves to the parent directory.
    assert local_path("example.com", Url.parse("https://example.com/a/b/.."), Kind.PAGE, "_grab") == "a/index.html"
    assert local_path("example.com", Url.parse("https://example.com/a/."), Kind.PAGE, "_grab") == "a/index.html"
    assert local_path("example.com", Url.parse("https://example.com/a/b/../"), Kind.PAGE, "_grab") == "a/index.html"
    # A query folds into the filename before the extension.
    p = local_path("example.com", Url.parse("https://example.com/page?q=1"), Kind.PAGE, "_grab")
    assert p.startswith("page/index__q-")
    assert p.endswith(".html")


def test_local_path_assets() -> None:
    assert local_path("example.com", Url.parse("https://example.com/css/site.css"), Kind.ASSET, "_grab") == (
        "_grab/example.com/css/site.css"
    )
    assert local_path("example.com", Url.parse("https://example.com/"), Kind.ASSET, "_grab") == (
        "_grab/example.com/index"
    )
    assert local_path("example.com", Url.parse("https://example.com/img/"), Kind.ASSET, "_grab") == (
        "_grab/example.com/img/index"
    )
    assert local_path("example.com", Url.parse("https://cdn.example.com/x.js"), Kind.ASSET, "_grab") == (
        "_grab/cdn.example.com/x.js"
    )
    # A query folds into an extensionless asset name too.
    p = local_path("example.com", Url.parse("https://example.com/thing?v=1"), Kind.ASSET, "_grab")
    assert p.startswith("_grab/example.com/thing__q-")
    assert "." not in p.rsplit("/", 1)[-1].split("__q-")[0]


def test_local_path_falls_back_to_default_reserved_and_ignores_host_case() -> None:
    u = Url.parse("https://example.com/css/site.css")
    assert local_path("example.com", u, Kind.ASSET, "") == f"{DEFAULT_RESERVED}/example.com/css/site.css"
    page = Url.parse("https://example.com/about")
    assert local_path("Example.COM", page, Kind.PAGE, "_grab") == "about/index.html"


def test_local_path_asset_truncates_long_name() -> None:
    # A leaf filename far exceeding NAME_MAX (255) must be clamped while keeping
    # its extension and gaining a `__t-<hash>` tag. Two distinct long names must
    # not collide.
    stem = "x" * 600
    u1 = Url.parse(f"https://ex.com/p/{stem}.jpg")
    u2 = Url.parse(f"https://ex.com/p/{stem}.png")
    p1 = local_path("ex.com", u1, Kind.ASSET, "_grab")
    p2 = local_path("ex.com", u2, Kind.ASSET, "_grab")
    leaf1 = p1.rsplit("/", 1)[-1]
    leaf2 = p2.rsplit("/", 1)[-1]
    assert len(leaf1) <= 255, len(leaf1)
    assert len(leaf2) <= 255, len(leaf2)
    assert leaf1.endswith(".jpg")
    assert leaf2.endswith(".png")
    assert "__t-" in leaf1
    assert "__t-" in leaf2
    assert leaf1 != leaf2
    # Short names are untouched.
    short = Url.parse("https://ex.com/p/short.jpg")
    ps = local_path("ex.com", short, Kind.ASSET, "_grab")
    assert ps == "_grab/ex.com/p/short.jpg"


def test_truncate_name_keeps_the_result_within_name_max_for_long_extensions() -> None:
    u = Url.parse(f"https://ex.com/p/{'x' * 10}.{'y' * 300}")
    leaf = local_path("ex.com", u, Kind.ASSET, "_grab").rsplit("/", 1)[-1]
    assert len(leaf) <= 255
    # The unkeepable extension is dropped, and the deterministic truncation
    # marker is the whole suffix.
    assert re.fullmatch(r"x{10}__t-[0-9a-f]{8}", leaf), leaf
    assert not leaf.endswith("y")


# --------------------------------------------------------------------------
# Relative links
# --------------------------------------------------------------------------


def test_rel() -> None:
    assert rel("about", "about/team/index.html") == "team/index.html"
    assert rel("docs/api", "index.html") == "../../index.html"
    assert rel("", "index.html") == "index.html"
    # .. segments pass through unchanged; redundant slashes are normalized.
    assert rel("a/b/c", "index.html") == "../../../index.html"
    assert rel("", "a/b/c") == "a/b/c"
    assert rel("a//b", "a/b/c.html") == "c.html"
    assert rel("/docs/", "/docs/api/index.html") == "api/index.html"
    assert rel("docs", "docs") == "."
    # Path segments are percent-encoded so they survive HTTP decoding.
    assert rel("x", "a b/c.html") == "../a%20b/c.html"
    assert rel("a b", "a b/c.html") == "c.html"
    assert rel("x", "a\tb/c d.html") == "../a%09b/c%20d.html"
    assert rel("x", "caf\u00e9.html") == "../caf%C3%A9.html"


def test_rel_percent_encoded_path_survives_http_decode() -> None:
    # The real-world case: image URLs with %2F in path segments.
    from_dir = "2026/06/plate-transitional-period-mid-17th-century.html"
    to_file = "_grab/image.canalblog.com/6Pp-2gaSW03JFtDqfm9lRnKj7w0=/filters:no_upscale()/image%2F1371349%2F20260619%2Fob_e149f6_19080.jpg"
    r = rel(from_dir, to_file)
    # Simulate HTTP percent-decoding (what a file server does). After one
    # decode pass, the path must resolve back to the file on disk.
    decoded = percent_decode_str(r)
    assert decoded == (
        "../../../_grab/image.canalblog.com/6Pp-2gaSW03JFtDqfm9lRnKj7w0=/filters:no_upscale()/image%2F1371349%2F20260619%2Fob_e149f6_19080.jpg"
    )
    # Raw output: % in filename must be encoded as %25 so %2F → %252F.
    assert "%252F" in r, f"expected %252F in output, got: {r}"
    assert "%2F" not in r, "bare %2F would be decoded to / by HTTP server"


@pytest.mark.parametrize(
    ("file", "expected"),
    [
        ("foo/bar/baz.html", "foo/bar"),
        ("index.html", ""),
    ],
)
def test_dir(file: str, expected: str) -> None:
    # Qualified as `urlx.dir` because the name deliberately shadows the builtin.
    assert urlx.dir(file) == expected


def test_mime_to_ext() -> None:
    assert mime_to_ext("image/png") == ".png"
    assert mime_to_ext("text/html; charset=utf-8") == ".html"
    assert mime_to_ext("  application/json  ") == ".json"
    assert mime_to_ext("font/woff2") == ".woff2"
    assert mime_to_ext("application/octet-stream") is None
    # The table is case-sensitive.
    assert mime_to_ext("IMAGE/PNG") is None
