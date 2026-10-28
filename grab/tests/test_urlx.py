"""Tests for :mod:`grab.urlx`.

Every test in the Rust ``mod tests`` of ``src/urlx.rs`` is ported here under the
same name; tests marked "added" cover behavior the port implements that the
Rust suite reaches only indirectly (URL parsing, percent-encoding, scope
matching, file naming) or pins a port-specific decision.
"""

from __future__ import annotations

import re

import pytest

from grab import urlx
from grab.urlx import (
    DEFAULT_RESERVED,
    PAGE_DISALLOW,
    Kind,
    ScopeConfig,
    SubdomainsAll,
    SubdomainsNone,
    SubdomainsSome,
    TraversalDirection,
    Url,
    UrlxError,
    _apply_query,
    _encode_path_segment,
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
    """Simulate an HTTP server's percent-decoding (matches srv's behavior).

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
# Seeds and canonicalization
# --------------------------------------------------------------------------


def test_parse_seed_bare_host() -> None:
    u = parse_seed("example.com", True, True, False)
    assert u.scheme == "https"
    assert u.host == "example.com"
    assert u.path == "/"


def test_parse_seed_full_url() -> None:
    u = parse_seed("https://example.com/docs", True, True, False)
    assert u.scheme == "https"
    assert u.path == "/docs"


def test_strip_www_only_when_it_is_the_sole_subdomain() -> None:
    root = parse_seed("www.example.com", True, True, False)
    assert root.host == "example.com"

    nested = parse_seed("www.foo.example.com", True, True, False)
    assert nested.host == "www.foo.example.com"


def test_parse_seed_empty() -> None:
    with pytest.raises(UrlxError):
        parse_seed("", True, True, False)


# Every expectation below comes from running the `url` 2.5.8 crate the Rust
# pinned (see the note above `_parse_host`); they are the oracle's answers, not
# a reading of the spec.
@pytest.mark.parametrize(
    ("host", "expected"),
    [
        # UTS-46, not the stdlib's IDNA2003: `faß.de` is a different domain
        # under transitional processing (`fass.de`).
        ("faß.de", "xn--fa-hia.de"),
        ("ẞ.de", "xn--zca.de"),
        ("☃.example", "xn--n3h.example"),
        ("☃_☃.com", "xn--_-0xpb.com"),
        ("bücher.de", "xn--bcher-kva.de"),
        ("例え.テスト", "xn--r8jz45g.xn--zckzah"),
        ("é.com", "xn--9ca.com"),
        # Mapping: fullwidth to ASCII, ignored characters dropped.
        ("ＡＢＣ.com", "abc.com"),  # noqa: RUF001 — the fullwidth forms are the case
        ("ⅷ.com", "viii.com"),
        ("①.com", "1.com"),
        ("a­b.com", "ab.com"),
        ("a​b.com", "ab.com"),
        ("a。b", "a.b"),
        # The host is percent-decoded before it is processed.
        ("ex%61mple.com", "example.com"),
        ("%c3%9f.de", "xn--zca.de"),
        # WHATWG's "ends in a number" rule canonicalizes IPv4 spellings.
        ("127.1", "127.0.0.1"),
        ("0x7f.0.0.1", "127.0.0.1"),
        ("0177.1", "127.0.0.1"),
        ("2130706433", "127.0.0.1"),
        # Domain names the deny list leaves alone.
        ("a_b.example", "a_b.example"),
        ('a"b.com', 'a"b.com'),
        ("a{b.com", "a{b.com"),
        ("xn--n3h.com", "xn--n3h.com"),
    ],
)
def test_hosts_are_processed_the_way_the_url_crate_processes_them(host: str, expected: str) -> None:
    assert Url.parse(f"http://{host}/").host == expected


@pytest.mark.parametrize(
    "host",
    [
        "1.2.3.4.5",  # five parts
        "256.1.1.1",  # a part above 255
        "09.1.1.1",  # invalid octal
        "0x100000000",  # overflows the address
        "a%20b.com",  # a denied code point after decoding
        "a%2fb.com",
        "%ff.com",  # not valid UTF-8 once decoded
        "xn--",
        "xn--a",
        "☃‍☃.com",  # a joiner with no virama before it
        "aא.com",  # the bidi rule
        "́a.com",  # a label that begins with a combining mark
        "�.com",
        "a^b.com",  # the WHATWG deny list
        "a|b.com",
        "a<b.com",
    ],
)
def test_hosts_the_url_crate_rejects_are_rejected(host: str) -> None:
    with pytest.raises(UrlxError):
        Url.parse(f"http://{host}/")


def test_a_numeric_host_is_in_scope_for_its_canonical_spelling() -> None:
    """`http://127.1/` is `127.0.0.1`, so a link to it stays in scope.

    Left as the domain `127.1`, `same_site` judged it a different site and the
    link was never crawled.
    """
    seed = parse_seed("http://127.0.0.1/", True, True, False)
    assert same_site(seed, Url.parse("http://127.1/"), SubdomainsAll())


def test_canonical_lowercases() -> None:
    u = parse_seed("HTTPS://Example.COM/Path", True, True, False)
    assert u.scheme == "https"
    assert u.host == "example.com"
    assert u.path == "/Path"


def test_canonical_strips_fragment() -> None:
    u = parse_seed("https://example.com/page#section", True, True, False)
    assert u.fragment is None


def test_canonical_strips_default_port() -> None:
    u = parse_seed("https://example.com:443/foo", True, True, False)
    assert u.port is None


def test_normalize_rejects_javascript() -> None:
    base = parse_seed("https://example.com", True, True, False)
    with pytest.raises(UrlxError):
        normalize(base, "javascript:void(0)", True, True)


def test_normalize_rejects_fragment_only() -> None:
    base = parse_seed("https://example.com", True, True, False)
    with pytest.raises(UrlxError):
        normalize(base, "#top", True, True)


def test_normalize_absolute_url() -> None:
    base = parse_seed("https://example.com", True, True, False)
    u = normalize(base, "https://other.com/page", True, True)
    assert u.host == "other.com"


def test_normalize_rejects_a_scheme_split_by_a_tab_or_newline() -> None:
    """WHATWG preprocessing drops tab and newline before anything reads a scheme.

    Left in, `java\\tscript:` matches no scheme, resolves as a relative path and
    is requested and archived — the Rust refuses it, because it strips the tab
    first.
    """
    base = parse_seed("https://example.com/a/b/c.html", True, True, False)
    for reference in ("java\tscript:alert(1)", "java\nscript:alert(1)", "java\rscript:x"):
        with pytest.raises(UrlxError, match="non-crawlable scheme"):
            normalize(base, reference, True, True)


def test_a_special_scheme_without_slashes_is_relative_to_the_base() -> None:
    """`https:/about` is the base's `/about`, not a host named `about`.

    WHATWG's special relative-or-authority rule: a reference repeating the base's
    special scheme without `//` is read as relative. Parsed as absolute, grab
    fetches and mirrors hosts the Rust never visits.
    """
    base = parse_seed("https://example.com/a/b/c.html", True, True, False)
    assert str(normalize(base, "https:/about", True, True)) == "https://example.com/about"
    assert str(normalize(base, "https:a/b", True, True)) == "https://example.com/a/b/a/b"
    assert str(normalize(base, "https:?q=1", True, True)) == "https://example.com/a/b/c.html?q=1"
    # A different scheme is an absolute URL, and `//host/path` still is one.
    assert str(normalize(base, "http://other.com/x", True, True)) == "http://other.com/x"
    assert str(normalize(base, "https://other.com/x", True, True)) == "https://other.com/x"


def test_a_backslash_is_a_separator_before_the_query_only() -> None:
    """`\\` separates path segments, and stops doing so once the query begins.

    A query holding a Windows path is part of the URL's identity: the Rust
    percent-encodes the byte (`%5C`) rather than rewriting it to `/`, so the
    reference keeps one key, mirror filename and seen row.
    """
    base = parse_seed("https://example.com/a/b/c.html", True, True, False)
    assert str(normalize(base, "https://example.com/dir\\sub?x=1", True, True)) == (
        "https://example.com/dir/sub?x=1"
    )
    assert str(normalize(base, "https://example.com/p.html?q=a\\b", True, True)) == (
        "https://example.com/p.html?q=a%5Cb"
    )


# --------------------------------------------------------------------------
# Scope
# --------------------------------------------------------------------------


def test_same_site_exact() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    u = parse_seed("https://example.com/foo", True, True, False)
    assert same_site(seed, u, SubdomainsNone())
    assert same_site(seed, u, SubdomainsAll())


def test_same_site_different() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    u = parse_seed("https://other.com", True, True, False)
    assert not same_site(seed, u, SubdomainsNone())
    assert not same_site(seed, u, SubdomainsAll())


def test_same_site_subdomain_allowed() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    u = parse_seed("https://sub.example.com", True, True, False)
    assert same_site(seed, u, SubdomainsAll())


def test_same_site_subdomain_denied() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    u = parse_seed("https://sub.example.com", True, True, False)
    assert not same_site(seed, u, SubdomainsNone())


def test_same_site_subdomain_some() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    foo = parse_seed("https://foo.example.com", True, True, False)
    bar = parse_seed("https://bar.example.com", True, True, False)
    subfoo = parse_seed("https://sub.foo.example.com", True, True, False)
    other = parse_seed("https://other.example.com", True, True, False)

    listed = SubdomainsSome(("foo", "bar"))
    assert same_site(seed, foo, listed)
    assert same_site(seed, bar, listed)
    assert same_site(seed, subfoo, listed)  # subdomain of a listed prefix
    assert not same_site(seed, other, listed)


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


# --------------------------------------------------------------------------
# Extensions and images
# --------------------------------------------------------------------------


def test_ext() -> None:
    u = Url.parse("https://example.com/file.pdf?v=2")
    assert ext(u) == ".pdf"


def test_ext_none() -> None:
    u = Url.parse("https://example.com/file")
    assert ext(u) == ""


def test_original_image() -> None:
    transformed = Url.parse("https://example.com/cdn/shop/files/photo.jpg?v=7&width=2400")
    assert str(original_image(transformed)) == "https://example.com/cdn/shop/files/photo.jpg?v=7"

    generic = Url.parse("https://images.example.net/render/photo?width=2400&quality=80")
    assert str(original_image(generic)) == "https://images.example.net/render/photo?quality=80"

    unchanged = Url.parse("https://example.com/cdn/shop/files/photo.jpg?v=7")
    assert original_image(unchanged) is None


def test_original_image_matches_only_width_key() -> None:
    u = Url.parse("https://images.example.net/photo.jpg?max_width=2400&width=1200&width=2400")
    assert str(original_image(u)) == "https://images.example.net/photo.jpg?max_width=2400"


def test_original_image_handles_semicolon_query_separator() -> None:
    u = Url.parse("https://shop.example/cdn/photo.jpg?amp;width=500&v=7")
    assert str(original_image(u)) == "https://shop.example/cdn/photo.jpg?amp&v=7"


def test_original_image_ignores_a_bare_width_word() -> None:
    # Only key=value pairs are width parameters, so `?width` on its own is not a
    # resized variant and is left alone (src/urlx.rs:131 counts split_once('=')).
    assert original_image(Url.parse("https://images.example.net/photo.jpg?width")) is None
    assert original_image(Url.parse("https://images.example.net/photo.jpg?width&a=1")) is None
    # A bare word is kept when a real width parameter is present too.
    u = Url.parse("https://images.example.net/photo.jpg?a=1&width&width=2&b=3")
    assert str(original_image(u)) == "https://images.example.net/photo.jpg?a=1&width&b=3"


def test_likely_page_html() -> None:
    u = Url.parse("https://example.com/page")
    assert likely_page(u)


def test_likely_page_pdf() -> None:
    u = Url.parse("https://example.com/doc.pdf")
    assert not likely_page(u)


# --------------------------------------------------------------------------
# Local paths
# --------------------------------------------------------------------------


def test_local_path_page_root() -> None:
    u = parse_seed("https://example.com/", True, True, False)
    p = local_path("example.com", u, Kind.PAGE, "_grab")
    assert p == "index.html"


def test_local_path_page_slash_page() -> None:
    u = Url.parse("https://example.com/about")
    p = local_path("example.com", u, Kind.PAGE, "_grab")
    assert p == "about/index.html"


def test_local_path_page_index_collapse() -> None:
    u = Url.parse("https://example.com/docs/index.html")
    p = local_path("example.com", u, Kind.PAGE, "_grab")
    assert p == "docs/index.html"


def test_local_path_asset() -> None:
    u = Url.parse("https://example.com/css/site.css")
    p = local_path("example.com", u, Kind.ASSET, "_grab")
    assert p == "_grab/example.com/css/site.css"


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


def test_local_path_page_with_query() -> None:
    u = Url.parse("https://example.com/page?q=1")
    p = local_path("example.com", u, Kind.PAGE, "_grab")
    assert p.startswith("page/index__q-")
    assert p.endswith(".html")


def test_local_path_of_a_trailing_dot_segment_is_the_parent_directory() -> None:
    # /a/b/.. resolves to the directory /a/, so the page file goes to a/, not to
    # a file named "a" beside it. This is what keeps dotted links mirrored where a
    # browser would put them.
    assert local_path("example.com", Url.parse("https://example.com/a/b/.."), Kind.PAGE, "_grab") == "a/index.html"
    assert local_path("example.com", Url.parse("https://example.com/a/."), Kind.PAGE, "_grab") == "a/index.html"
    assert local_path("example.com", Url.parse("https://example.com/a/b/../"), Kind.PAGE, "_grab") == "a/index.html"


# --------------------------------------------------------------------------
# Relative links
# --------------------------------------------------------------------------


def test_rel_same_dir() -> None:
    r = rel("about", "about/team/index.html")
    assert r == "team/index.html"


def test_rel_parent() -> None:
    r = rel("docs/api", "index.html")
    assert r == "../../index.html"


def test_rel_self() -> None:
    r = rel("", "index.html")
    assert r == "index.html"


def test_rel_percent_encoded_path_survives_http_decode() -> None:
    # The real-world case: image URLs with %2F in path segments.
    from_dir = "2026/06/plate-transitional-period-mid-17th-century.html"
    to_file = "_grab/image.canalblog.com/6Pp-2gaSW03JFtDqfm9lRnKj7w0=/filters:no_upscale()/image%2F1371349%2F20260619%2Fob_e149f6_19080.jpg"
    r = rel(from_dir, to_file)
    # Simulate HTTP percent-decoding (what srv does). After one decode pass, the
    # path must resolve back to the file on disk.
    decoded = percent_decode_str(r)
    assert decoded == (
        "../../../_grab/image.canalblog.com/6Pp-2gaSW03JFtDqfm9lRnKj7w0=/filters:no_upscale()/image%2F1371349%2F20260619%2Fob_e149f6_19080.jpg"
    )
    # Raw output: % in filename must be encoded as %25 so %2F → %252F.
    assert "%252F" in r, f"expected %252F in output, got: {r}"
    assert "%2F" not in r, "bare %2F would be decoded to / by HTTP server"


@pytest.mark.parametrize(
    "segment",
    [
        "index.html",
        "site.css",
        "logo-v2.png",
        "filters:no_upscale()",
        "6Pp-2gaSW03JFtDqfm9lRnKj7w0=",
        "..",
        ".",
        "_grab",
        "2026",
        "fonts.over-blog.com",
        "image.canalblog.com",
        "cdnjs.cloudflare.com",
        "hello_world~",
        "a!b$c&d'e(f)g*h+i,j;k=l:m@n",
    ],
)
def test_encode_path_segment_fast_path(segment: str) -> None:
    # These segments are all pchar — the encoder must return them unchanged.
    assert _encode_path_segment(segment) == segment


def test_encode_path_segment_encodes_non_pchar() -> None:
    # % is the primary non-pchar that appears in real paths.
    assert _encode_path_segment("image%2F1371349") == "image%252F1371349"
    # Space, control chars, non-ASCII should all be encoded.
    assert _encode_path_segment("hello world") == "hello%20world"
    assert _encode_path_segment("tab\there") == "tab%09here"
    assert _encode_path_segment("café") == "caf%C3%A9"
    # Mixed: only non-pchar bytes get encoded.
    assert _encode_path_segment("a%2Fb c") == "a%252Fb%20c"


def test_rel_preserves_dot_dot_segments() -> None:
    # .. segments must pass through unchanged (they're all pchar).
    assert rel("a/b/c", "index.html") == "../../../index.html"
    assert rel("", "a/b/c") == "a/b/c"


def test_percent_decode_str_matches_srv_behavior() -> None:
    # Passthrough when no %.
    assert percent_decode_str("hello") == "hello"
    # Decodes valid %XX.
    assert percent_decode_str("hello%20world") == "hello world"
    # %2F → / (this is what causes the mismatch with disk paths).
    assert percent_decode_str("a%2Fb") == "a/b"
    # %25 → % (so %252F roundtrips back to %2F).
    assert percent_decode_str("a%252Fb") == "a%2Fb"
    # Invalid sequences pass through.
    assert percent_decode_str("100%") == "100%"
    assert percent_decode_str("%ZZ") == "%ZZ"
    assert percent_decode_str("%0") == "%0"


def test_apply_query_preserves_extension() -> None:
    u = Url.parse("https://example.com/logo.png?v=3")
    name = _apply_query("logo.png", u)
    assert name.startswith("logo__q-")
    assert name.endswith(".png")


def test_safe_raw_query_preserves_escapes() -> None:
    raw = "q=hello%20world"
    safe = _safe_raw_query(raw)
    assert safe == "q=hello%20world"


def test_safe_raw_query_encodes_spaces() -> None:
    raw = "q=hello world"
    safe = _safe_raw_query(raw)
    assert safe == "q=hello%20world"


def test_dir_with_path() -> None:
    # Qualified as `urlx.dir` because the name deliberately shadows the builtin.
    assert urlx.dir("foo/bar/baz.html") == "foo/bar"


def test_dir_no_slash() -> None:
    assert urlx.dir("index.html") == ""


# --------------------------------------------------------------------------
# Page policy
# --------------------------------------------------------------------------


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
        # Original segment-based patterns — now path-prefix matched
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
        # Unaffected negative cases
        ("https://example.com/about", False),
        ("https://example.com/products/sword", False),
        ("https://example.com/", False),
        ("https://example.com", False),
        # Now matched: robots prefix semantics — /cart matches /cartography
        ("https://example.com/cartography", True),
        # ## begin shopify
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
        # ## end shopify
        # Nested path matching via /*/ patterns
        ("https://example.com/products/cart", True),
        ("https://example.com/shop/checkout", True),
        ("https://example.com/my/account", True),
        ("https://example.com/store/accounts", True),
        ("https://example.com/store/services", True),
        ("https://example.com/api/orders", True),
        # Clean no-match
        ("https://example.com/sword", False),
        ("https://example.com/product", False),
        ("https://example.com/collections/mens", False),
        ("https://example.com/shop/collections/mens", False),
        ("https://example.com/blogs/2024", False),
        # web-pixels
        ("https://example.com/web-pixels@6392291bw48edd0b4/sandbox/modern/products/pebble-lamp-vi", True),
        ("https://example.com/shop/web-pixels@abc123/sandbox.js", True),
        # customer authentication
        ("https://example.com/customer_authentication", True),
        ("https://example.com/customer_authentication/redirect", True),
        ("https://example.com/shop/customer_authentication", True),
        ("https://example.com/not-customer_authentication", False),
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
        # Not CDN params.
        ("index.html", False),
        ("logo.png", False),
        ("p", False),
        ("some-article", False),
        ("", False),
    ],
)
def test_is_cdn_param_segment(segment: str, expected: bool) -> None:
    assert _is_cdn_param_segment(segment) is expected


def test_blacklisted_asset_cdn_fragments() -> None:
    # Bare CDN param on publication domain — blacklisted.
    w_frag = Url.parse("https://wineterroirs.substack.com/w_424")
    assert blacklisted_asset(w_frag), "w_424 on pub domain should be blacklisted"

    c_frag = Url.parse("https://wineterroirs.substack.com/c_limit")
    assert blacklisted_asset(c_frag)

    f_frag = Url.parse("https://wineterroirs.substack.com/f_auto")
    assert blacklisted_asset(f_frag)

    # Full CDN URL on publication domain (post-Fix-1 correctly joined URL) — also blacklisted.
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


def test_canonical_substack_cdn_dedup() -> None:
    # Two different CDN variants of the same source image should canonicalize to
    # the same URL. (The Rust test calls the private `canonical(u, false, …)`;
    # `canonicalize` is that same function with root=false.)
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


def test_key_strips_trailing_slash() -> None:
    a = Url.parse("https://example.com/page")
    b = Url.parse("https://example.com/page/")
    assert key(a) == key(b)
    assert key(a) == "https://example.com/page"


def test_key_preserves_root_slash() -> None:
    u = Url.parse("https://example.com/")
    assert key(u) == "https://example.com/"


def test_key_preserves_no_path_slash() -> None:
    # Url::parse("https://example.com") normalizes the path to "/", so the
    # serialized form always has a trailing slash for root paths.
    u = Url.parse("https://example.com")
    assert u.path == "/"
    assert key(u) == "https://example.com/"


def test_key_strips_trailing_slash_with_query() -> None:
    a = Url.parse("https://example.com/page/?q=1")
    b = Url.parse("https://example.com/page?q=1")
    assert key(a) == key(b)
    assert "page?q=1" in key(a)
    assert "/?" not in key(a)


# --------------------------------------------------------------------------
# Added: URL parsing and canonicalization details
# --------------------------------------------------------------------------


def test_parse_seed_honours_http_only() -> None:
    assert parse_seed("example.com", True, True, True).scheme == "http"
    assert parse_seed("http://example.com", True, True, True).scheme == "http"
    # An explicit scheme wins over http_only.
    assert parse_seed("https://example.com", True, True, True).scheme == "https"


def test_parse_seed_rejects_relative_and_invalid() -> None:
    with pytest.raises(UrlxError):
        parse_seed("   ", True, True, False)
    # Mirrors the Rust check: without "://" the argument is treated as a bare
    # host, so "https:example.com" becomes the host "https" with the invalid
    # port "example.com".
    with pytest.raises(UrlxError):
        parse_seed("https:example.com", True, True, False)
    with pytest.raises(UrlxError):
        parse_seed("ex ample.com", True, True, False)


def test_parse_seed_strips_www_is_off_by_default_switch() -> None:
    assert parse_seed("www.example.com", True, False, False).host == "www.example.com"


def test_url_parse_rejects_relative() -> None:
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


def test_userinfo_keeps_only_the_separator_colon_literal() -> None:
    # WHATWG splits the userinfo at the first ":" and percent-encodes both halves
    # with the userinfo set, so the password's own colons are encoded.
    assert str(Url.parse("https://user:pass@example.com/x")) == "https://user:pass@example.com/x"
    assert str(Url.parse("https://user:p:a@example.com/x")) == "https://user:p%3Aa@example.com/x"
    assert Url.parse("https://user:pass@example.com/x").userinfo == "user:pass"
    u = Url.parse("https://user:pass@example.com:8443/x")
    assert (u.host, u.port) == ("example.com", 8443)


def test_empty_userinfo_disappears_from_the_url() -> None:
    for text in ("https://@example.com/x", "https://:@example.com/x"):
        assert str(Url.parse(text)) == "https://example.com/x"
        assert Url.parse(text).userinfo is None
    # An empty half keeps whatever colon separates it from the other half.
    assert str(Url.parse("https://:p@example.com/x")) == "https://:p@example.com/x"
    assert str(Url.parse("https://u:@example.com/x")) == "https://u@example.com/x"


def test_only_the_last_at_sign_starts_the_userinfo() -> None:
    assert str(Url.parse("https://u@v@example.com/x")) == "https://u%40v@example.com/x"
    assert Url.parse("https://us er@example.com/x").userinfo == "us%20er"
    # An existing escape is left verbatim, as everywhere else in the URL.
    assert Url.parse("https://u%3Ap@example.com/x").userinfo == "u%3Ap"


def test_file_urls_allow_an_empty_host() -> None:
    # `file:` is the one special scheme where an empty host is legal, so the
    # three-slash form round-trips instead of failing the way http(s) would.
    assert str(Url.parse("file:///etc/passwd")) == "file:///etc/passwd"
    assert Url.parse("file:///etc/passwd").host is None
    assert Url.parse("file:///etc/passwd").path == "/etc/passwd"
    # A literal localhost host is dropped, and a missing authority is implied.
    assert str(Url.parse("file://localhost/etc/passwd")) == "file:///etc/passwd"
    assert str(Url.parse("file://LOCALHOST/x")) == "file:///x"
    assert str(Url.parse("file:/etc/passwd")) == "file:///etc/passwd"
    assert str(Url.parse("file:etc/passwd")) == "file:///etc/passwd"
    # A named host is kept, and the path stays absolute.
    assert str(Url.parse("file://host/x")) == "file://host/x"
    assert Url.parse("file://host/x").host == "host"
    assert Url.parse("file://host/x").port is None


def test_file_urls_are_not_seeds_or_crawl_targets() -> None:
    # Both rejections come from urlx.rs: a file URL has no host to check, and the
    # scheme check in normalize rejects every non-http(s) scheme. A file URL with
    # a named host passes parse_seed's host check, exactly as it does in Rust.
    with pytest.raises(UrlxError, match="no host"):
        parse_seed("file:///etc/passwd", True, True, False)
    with pytest.raises(UrlxError, match="non-http scheme"):
        normalize(None, "file:///etc/passwd", True, True)


def test_http_urls_still_require_a_host() -> None:
    # Extra slashes collapse into the authority, so the text after them is the
    # host; an authority that really is empty is a parse failure.
    assert str(Url.parse("https:///x")) == "https://x/"
    with pytest.raises(UrlxError, match="empty host"):
        Url.parse("https://@/x")
    with pytest.raises(UrlxError, match="empty host"):
        Url.parse("https://:8080/x")


def test_backslashes_are_slashes_for_special_schemes() -> None:
    assert str(Url.parse("https:\\\\example.com\\x")) == "https://example.com/x"
    assert str(Url.parse("https:\\\\\\\\example.com\\x")) == "https://example.com/x"


def test_input_whitespace_is_preprocessed_like_the_whatwg_parser() -> None:
    # ASCII tab/newline are dropped wherever they appear — a URL wrapped across
    # lines is the same URL — and C0 controls and space are trimmed from both
    # ends. Tabs come out of the host too, because preprocessing precedes parsing.
    assert str(Url.parse("https://example.com/a\tb")) == "https://example.com/ab"
    assert str(Url.parse("https://example.com/a\nb")) == "https://example.com/ab"
    assert str(Url.parse("https://example.com/a\rb")) == "https://example.com/ab"
    assert str(Url.parse("https://exa\tmple.com/x")) == "https://example.com/x"
    assert str(Url.parse("https://example.com/x?a\tb=1#c\td")) == "https://example.com/x?ab=1#cd"
    assert str(Url.parse(" \x00https://example.com/x\n")) == "https://example.com/x"
    # Interior spaces are not dropped, only encoded: they are real URL content.
    assert str(Url.parse("https://example.com/a b")) == "https://example.com/a%20b"


def test_path_dot_segments_are_resolved_at_parse_time() -> None:
    assert Url.parse("https://example.com/a/b/../c").path == "/a/c"
    assert Url.parse("https://example.com/a/./b").path == "/a/b"
    assert Url.parse("https://example.com/a/b/../").path == "/a/"
    assert Url.parse("https://example.com/../../x").path == "/x"
    # Percent-encoded dot segments count too, as the WHATWG parser decides them.
    assert Url.parse("https://example.com/a/%2e%2e/b").path == "/b"


def test_dot_segment_ending_the_path_keeps_its_trailing_slash() -> None:
    # The WHATWG path state leaves the empty final segment a separator would have
    # produced, so a trailing dot segment resolves to a directory, not the parent
    # directory's file. local_path() turns that into index.html in the same place
    # a browser does.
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


def test_canonical_cleans_redundant_path_slashes_and_segments() -> None:
    u = parse_seed("https://example.com//a//b/./c/../", True, True, False)
    assert u.path == "/a/b/"


def test_canonical_preserves_meaningful_trailing_slash() -> None:
    assert parse_seed("https://example.com/docs/", True, True, False).path == "/docs/"
    assert parse_seed("https://example.com/docs", True, True, False).path == "/docs"


def test_canonical_drops_empty_query_but_keeps_content() -> None:
    assert parse_seed("https://example.com/p?", True, True, False).query is None
    assert parse_seed("https://example.com/p?a=1", True, True, False).query == "a=1"


def test_query_parameters_are_sorted_by_key_when_enabled() -> None:
    sorted_u = parse_seed("https://example.com/p?b=2&a=1", True, True, False)
    assert sorted_u.query == "a=1&b=2"
    unsorted = parse_seed("https://example.com/p?b=2&a=1", False, True, False)
    assert unsorted.query == "b=2&a=1"


def test_query_sort_is_stable_for_duplicate_keys() -> None:
    u = parse_seed("https://example.com/p?b=2&a=1&b=1", True, True, False)
    assert u.query == "a=1&b=2&b=1"


def test_query_sort_treats_bare_pairs_as_keys() -> None:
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


def test_normalize_uppercase_absolute_reference() -> None:
    base = parse_seed("https://example.com", True, True, False)
    u = normalize(base, "HTTPS://EXAMPLE.COM/Path", True, True)
    assert (u.scheme, u.host, u.path) == ("https", "example.com", "/Path")


def test_normalize_without_base_rejects_relative() -> None:
    with pytest.raises(UrlxError):
        normalize(None, "/page", True, True)


def test_normalize_rejects_empty_whitespace_and_other_schemes() -> None:
    base = parse_seed("https://example.com", True, True, False)
    with pytest.raises(UrlxError):
        normalize(base, "   ", True, True)
    with pytest.raises(UrlxError, match="non-crawlable scheme"):
        normalize(base, "ftp://example.com/x", True, True)
    with pytest.raises(UrlxError, match="non-http scheme"):
        normalize(base, "ws://example.com/x", True, True)


def test_normalize_drops_reference_fragment() -> None:
    base = parse_seed("https://example.com", True, True, False)
    u = normalize(base, "https://other.com/page#section", True, True)
    assert u.fragment is None


def test_key_keeps_root_query_and_single_char_paths() -> None:
    assert key(Url.parse("https://example.com/?q=1")) == "https://example.com/?q=1"
    assert key(Url.parse("https://example.com/a")) == "https://example.com/a"


def test_same_registrable_domain_is_exact_host_match() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    same = parse_seed("https://example.com/x", True, True, False)
    sub = parse_seed("https://cdn.example.com/x", True, True, False)
    assert same_registrable_domain(seed, same)
    assert not same_registrable_domain(seed, sub)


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


def test_in_scope_applies_prefix_and_excludes() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    cfg = ScopeConfig(SubdomainsAll(), scope_prefix="/docs", exclude_paths=("/private",))
    assert in_scope(seed, Url.parse("https://example.com/docs/a"), cfg)
    assert not in_scope(seed, Url.parse("https://example.com/blog"), cfg)
    assert not in_scope(seed, Url.parse("https://example.com/docs/private/x"), cfg)
    assert not in_scope(seed, Url.parse("https://other.com/docs/a"), cfg)
    # An empty exclude entry is ignored rather than matching everything.
    assert in_scope(seed, Url.parse("https://example.com/docs/a"), ScopeConfig(SubdomainsNone(), "", ("",)))


def test_same_site_some_with_empty_prefix_list_is_exact_host() -> None:
    seed = parse_seed("https://example.com", True, True, False)
    sub = parse_seed("https://foo.example.com", True, True, False)
    assert same_site(seed, seed, SubdomainsSome(()))
    assert not same_site(seed, sub, SubdomainsSome(()))


def test_ext_preserves_case_and_uses_last_segment() -> None:
    assert ext(Url.parse("https://example.com/a.PDF")) == ".PDF"
    assert ext(Url.parse("https://example.com/a.b/file")) == ""
    assert ext(Url.parse("https://example.com/a.b/file.")) == "."
    assert ext(Url.parse("https://example.com/dir/")) == ""


def test_likely_page_lowercases_the_extension() -> None:
    assert not likely_page(Url.parse("https://example.com/doc.PDF"))
    assert likely_page(Url.parse("https://example.com/page.HTML"))


def test_binary_exts_contains_the_download_extensions() -> None:
    exts = binary_exts()
    assert {".pdf", ".zip", ".css", ".js", ".png", ".woff2"} <= exts
    assert ".html" not in exts


def test_is_shopify_checkout_web_ignores_trailing_slashes() -> None:
    assert is_shopify_checkout_web(Url.parse("https://shop.example/cdn/shopifycloud/checkout-web/"))
    assert not is_shopify_checkout_web(Url.parse("https://shop.example/cdn/shopifycloud/checkout-website/"))


def test_is_cdn_param_segment_matches_rust_empty_remainder_rule() -> None:
    # The Rust `w_`/`h_` arms accept an empty remainder (vacuous `all()`), so a
    # bare "w_" is treated as a CDN parameter.
    assert _is_cdn_param_segment("w_")
    assert _is_cdn_param_segment("h_")
    # The word-shaped arms additionally require a non-empty remainder.
    assert not _is_cdn_param_segment("c_")
    assert not _is_cdn_param_segment("f_")
    assert not _is_cdn_param_segment("q_")
    assert not _is_cdn_param_segment("fl_")
    # Whole-segment and comma-separated forms.
    assert _is_cdn_param_segment("w_424,c_limit,f_webp")
    assert not _is_cdn_param_segment("w_424,index.html")


def test_local_path_asset_directory_and_index() -> None:
    assert local_path("example.com", Url.parse("https://example.com/"), Kind.ASSET, "_grab") == (
        "_grab/example.com/index"
    )
    assert local_path("example.com", Url.parse("https://example.com/img/"), Kind.ASSET, "_grab") == (
        "_grab/example.com/img/index"
    )
    assert local_path("example.com", Url.parse("https://cdn.example.com/x.js"), Kind.ASSET, "_grab") == (
        "_grab/cdn.example.com/x.js"
    )


def test_local_path_page_uses_host_directory_for_other_hosts() -> None:
    u = Url.parse("https://other.com/about")
    assert local_path("example.com", u, Kind.PAGE, "_grab") == "other.com/about/index.html"


def test_local_path_falls_back_to_default_reserved_and_ignores_host_case() -> None:
    u = Url.parse("https://example.com/css/site.css")
    assert local_path("example.com", u, Kind.ASSET, "") == f"{DEFAULT_RESERVED}/example.com/css/site.css"
    page = Url.parse("https://example.com/about")
    assert local_path("Example.COM", page, Kind.PAGE, "_grab") == "about/index.html"


def test_local_path_collapses_index_htm() -> None:
    assert local_path("example.com", Url.parse("https://example.com/docs/index.htm"), Kind.PAGE, "_grab") == (
        "docs/index.html"
    )
    assert local_path("example.com", Url.parse("https://example.com/index.html"), Kind.PAGE, "_grab") == (
        "index.html"
    )


def test_apply_query_appends_when_there_is_no_extension() -> None:
    u = Url.parse("https://example.com/thing?v=1")
    name = _apply_query("thing", u)
    assert name.startswith("thing__q-")
    assert "." not in name
    # No query at all: the name is untouched.
    assert _apply_query("thing", Url.parse("https://example.com/thing")) == "thing"


def test_truncate_name_keeps_the_result_within_name_max_for_long_extensions() -> None:
    u = Url.parse(f"https://ex.com/p/{'x' * 10}.{'y' * 300}")
    leaf = local_path("ex.com", u, Kind.ASSET, "_grab").rsplit("/", 1)[-1]
    assert len(leaf) <= 255
    # The unkeepable extension is dropped, and the deterministic truncation
    # marker is the whole suffix.
    assert re.fullmatch(r"x{10}__t-[0-9a-f]{8}", leaf), leaf
    assert not leaf.endswith("y")


def test_safe_raw_query_encodes_stray_percent_and_preserves_hex_case() -> None:
    assert _safe_raw_query("a%zz") == "a%25zz"
    assert _safe_raw_query("100%") == "100%25"
    assert _safe_raw_query("q=%2f%2F") == "q=%2f%2F"
    assert _safe_raw_query("") == ""


def test_mime_to_ext() -> None:
    assert mime_to_ext("image/png") == ".png"
    assert mime_to_ext("text/html; charset=utf-8") == ".html"
    assert mime_to_ext("  application/json  ") == ".json"
    assert mime_to_ext("font/woff2") == ".woff2"
    assert mime_to_ext("application/octet-stream") is None
    # The Rust table is case-sensitive.
    assert mime_to_ext("IMAGE/PNG") is None


def test_rel_encodes_each_path_segment() -> None:
    assert rel("x", "a b/c.html") == "../a%20b/c.html"
    assert rel("a b", "a b/c.html") == "c.html"
    assert rel("docs", "docs") == "."


def test_rel_normalizes_redundant_slashes() -> None:
    assert rel("a//b", "a/b/c.html") == "c.html"
    assert rel("/docs/", "/docs/api/index.html") == "api/index.html"


def test_extended_page_disallow_patterns_still_hold() -> None:
    # The wildcard matcher must not match across a missing leading segment.
    assert not disallowed_page(Url.parse("https://example.com/notadmin"))
    assert not disallowed_page(Url.parse("https://example.com/blogs"))
    assert not disallowed_page(Url.parse("https://example.com/collections/"))
    # A plain (wildcard-free) pattern anchors at the start of the path...
    assert not disallowed_page(Url.parse("https://example.com/x/logo.png"))
    # ...while the /*/… forms match the same segment at any depth.
    assert disallowed_page(Url.parse("https://example.com/x/cart"))
    assert disallowed_page(Url.parse("https://example.com/x/cart1"))


def test_extended_original_image_keeps_other_parameters() -> None:
    u = Url.parse("https://images.example.net/photo.jpg?w=1&width=2&v=3&width=4")
    assert str(original_image(u)) == "https://images.example.net/photo.jpg?w=1&v=3"


def test_idna_host_is_punycoded() -> None:
    u = Url.parse("https://münchen.de/straße")
    assert u.host == "xn--mnchen-3ya.de"
    assert u.path == "/stra%C3%9Fe"


def test_python_attributes_mirror_rust_accessors() -> None:
    u = parse_seed("https://example.com:8443/a?b=1#c", True, True, False)
    assert u.scheme == "https"
    assert u.host == "example.com"
    assert u.port == 8443
    assert u.path == "/a"
    assert u.query == "b=1"
    assert u.fragment is None


def test_page_disallow_table_is_the_rust_table() -> None:
    # Spot-check the exported table so an accidental edit is visible.
    assert len(PAGE_DISALLOW) == 45
    assert PAGE_DISALLOW[0] == "/admin"
    assert PAGE_DISALLOW[-1] == "/*/cdn-cgi"


def test_public_surface_is_the_ported_pub_surface() -> None:
    assert len(urlx.__all__) == len(set(urlx.__all__))
    assert not any(name.startswith("_") for name in urlx.__all__)
    for name in urlx.__all__:
        assert hasattr(urlx, name), name
    # The helpers the port keeps to itself are not contract.
    for helper in ("_apply_query", "_encode_path", "_is_cdn_param_segment", "_preprocess_url"):
        assert helper not in urlx.__all__
