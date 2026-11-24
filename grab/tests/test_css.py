"""Tests for :mod:`grab.asset.css`.

Covers the reference rewriting contract: ``url()`` and ``@import`` references
are resolved against the stylesheet URL and passed through the sink, while
empty, fragment and ``data:`` references are left alone.
"""

from __future__ import annotations

import pytest

from grab import urlx
from grab.asset.css import (
    escape_css_string,
    is_local,
    map_references,
    rewrite_css,
    unquote,
)


def sink(u: urlx.Url, _kind: urlx.Kind) -> str:
    """A local path derived from the URL's path."""
    path = u.path
    if path.endswith(".css"):
        return "_grab/ex.com/css/site.css"
    if path.endswith(".png"):
        return "_grab/ex.com/img/logo.png"
    if path.endswith(".woff2"):
        return "_grab/ex.com/fonts/f.woff2"
    return f"_grab/ex.com/{path.strip('/')}"


def base() -> urlx.Url:
    """The stylesheet's own URL."""
    return urlx.Url.parse("https://example.com/css/site.css")


def test_rewrite_css_rewrites_url_and_import_references() -> None:
    # Quoted and unquoted url() forms both rewrite.
    for css in (
        b"body { background: url(../img/logo.png); }",
        b'body { background: url("../img/logo.png"); }',
    ):
        out = rewrite_css(css, base(), sink, True, True)
        assert "_grab/ex.com/img/logo.png" in out.decode()

    out = rewrite_css(b'@import "other.css";', base(), sink, True, True)
    assert "_grab/ex.com/css/site.css" in out.decode()

    # References resolve against the stylesheet's own directory.
    fonts = urlx.Url.parse("https://example.com/css/fonts.css")
    out = rewrite_css(
        b"@font-face { src: url(../fonts/f.woff2) format('woff2'); }",
        fonts,
        sink,
        True,
        True,
    )
    assert "_grab/ex.com/fonts/f.woff2" in out.decode()


def test_rewrite_css_leaves_untouched_references_verbatim() -> None:
    cases = {
        b"body { background: url(data:image/png;base64,ABC); }": "data:image/png;base64,ABC",
        b"body { background: url(#gradient); }": "#gradient",
    }
    for css, needle in cases.items():
        out = rewrite_css(css, base(), sink, True, True).decode()
        assert needle in out


def test_map_references_rewrites_import_and_url() -> None:
    seen: list[str] = []

    def map_reference(reference: str) -> str | None:
        seen.append(reference)
        if reference.endswith("a.jpg?x=1#part"):
            return "../img/a.webp?x=1#part"
        return None

    out = map_references(
        "@import 'nested.css'; .x { background: url(../img/a.jpg?x=1#part) }",
        map_reference,
    )
    # The @import is reported first and left alone when the mapper declines it.
    assert seen == ["nested.css", "../img/a.jpg?x=1#part"]
    assert "@import 'nested.css'" in out
    # A rewritten reference keeps its query and fragment, quoted.
    assert "a.webp?x=1#part" in out


def test_map_references_normalizes_rewritten_references() -> None:
    """A rewritten reference is always emitted in the quoted form."""
    out = map_references('a { b: url( x.png ) } c { d: url("y.png") }', lambda _reference: "local.png")
    assert out == 'a { b: url("local.png") } c { d: url("local.png") }'


def test_map_references_escapes_replacements() -> None:
    """escape_css_string runs on every replacement."""
    out = map_references("a { b: url(x.png) }", lambda _reference: 'we"ird\\p.png')
    assert out == 'a { b: url("we\\"ird\\\\p.png") }'


def test_map_references_import_is_rewritten_before_url() -> None:
    """An ``@import`` whose URL contains ``url(`` is not rewritten twice."""
    out = map_references("@import 'u(rl.jpg)';", lambda reference: f"[{reference}]")
    assert out == '@import "[u(rl.jpg)]";'


def test_rewrite_css_decodes_invalid_utf8_lossily() -> None:
    """Non-UTF-8 bytes become U+FFFD rather than failing the rewrite."""
    out = rewrite_css(b"/* \xff */ body { background: url(a.png) }", base(), sink, True, True)
    assert b"\xef\xbf\xbd" in out


def test_rewrite_css_reports_the_resolved_url_to_the_sink() -> None:
    """The sink sees the absolute URL and the reference's kind."""
    calls: list[str] = []

    def recording_sink(u: urlx.Url, kind: urlx.Kind) -> str:
        calls.append(f"{kind.name}:{u}")
        return "local.png"

    out = rewrite_css(b"body { background: url(a.png) }", base(), recording_sink, True, True)
    assert calls == ["ASSET:https://example.com/css/a.png"]
    assert out.decode() == 'body { background: url("local.png") }'


@pytest.mark.parametrize(
    ("reference", "expected"),
    [
        ("", True),
        ("#gradient", True),
        ("data:image/png;base64,ABC", True),
        ("a.png", False),
        ("/a.png", False),
    ],
)
def test_is_local(reference: str, expected: bool) -> None:
    """Empty, fragment and data references are never fetched or rewritten."""
    assert is_local(reference) is expected


@pytest.mark.parametrize(
    ("quoted", "expected"),
    [
        ("  'a.png'  ", "a.png"),
        ('"a.png"', "a.png"),
        ("a.png", "a.png"),
        ("'a.png", "'a.png"),  # unmatched quote is not stripped
        ("''", ""),
    ],
)
def test_unquote(quoted: str, expected: str) -> None:
    assert unquote(quoted) == expected


def test_escape_css_string() -> None:
    """Backslash, double quote and newline are escaped, nothing else."""
    assert escape_css_string('a"b\\c\nd') == 'a\\"b\\\\c\\nd'
    assert escape_css_string("plain") == "plain"
    assert escape_css_string("it's") == "it's"


def test_custom_property_urls_are_anchored_at_the_mirror_root() -> None:
    # An unregistered custom property's url() resolves where var() uses it,
    # often a stylesheet in another directory, so only a root path is right.
    from grab.asset.css import anchor_custom_property_urls

    css = (
        ':root { --arrow: url("../../_grab/ex.com/t/26/assets/arrow.png"); --n: 1 }\n'
        '.a { --bg:url(x%20y.png) center; background: url("../img/logo.png") }\n'
        ".b { --data: url(data:image/png;base64,AA); --abs: url(/already.png); --remote: url(https://cdn.test/a.png) }\n"
    )
    assert anchor_custom_property_urls(css, "pages/press") == (
        ':root { --arrow: url("/_grab/ex.com/t/26/assets/arrow.png"); --n: 1 }\n'
        '.a { --bg:url("/pages/press/x%20y.png") center; background: url("../img/logo.png") }\n'
        ".b { --data: url(data:image/png;base64,AA); --abs: url(/already.png); --remote: url(https://cdn.test/a.png) }\n"
    )
    assert anchor_custom_property_urls('a { --x: url("../../../up.png") }', "one") == 'a { --x: url("../../../up.png") }'
    assert anchor_custom_property_urls('a { --x: url("p.png") }', "") == 'a { --x: url("/p.png") }'
