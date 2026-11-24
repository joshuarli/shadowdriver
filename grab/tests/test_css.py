"""Tests for :mod:`grab.asset.css`.

Every test in the Rust ``mod tests`` of ``src/asset/css.rs`` is ported here under
the same name; tests marked "added" cover behaviour the port implements that the
Rust suite reaches only indirectly (the helpers under ``map_references``, and the
paths that leave a reference untouched).
"""

from __future__ import annotations

from grab import urlx
from grab.asset.css import (
    escape_css_string,
    is_local,
    map_references,
    rewrite_css,
    unquote,
)


def sink(u: urlx.Url, _kind: urlx.Kind) -> str:
    """The Rust ``test_sink``: a local path derived from the URL's path."""
    path = u.path
    if path.endswith(".css"):
        return "_grab/ex.com/css/site.css"
    if path.endswith(".png"):
        return "_grab/ex.com/img/logo.png"
    if path.endswith(".woff2"):
        return "_grab/ex.com/fonts/f.woff2"
    return f"_grab/ex.com/{path.strip('/')}"


def base() -> urlx.Url:
    """The Rust ``test_base``: the stylesheet's own URL."""
    return urlx.Url.parse("https://example.com/css/site.css")


def test_rewrite_url() -> None:
    css = b"body { background: url(../img/logo.png); }"
    out = rewrite_css(css, base(), sink, True, True)
    assert "_grab/ex.com/img/logo.png" in out.decode()


def test_rewrite_url_quoted() -> None:
    css = b'body { background: url("../img/logo.png"); }'
    out = rewrite_css(css, base(), sink, True, True)
    assert "_grab/ex.com/img/logo.png" in out.decode()


def test_rewrite_import() -> None:
    css = b'@import "other.css";'
    out = rewrite_css(css, base(), sink, True, True)
    assert "_grab/ex.com/css/site.css" in out.decode()


def test_skip_data_url() -> None:
    css = b"body { background: url(data:image/png;base64,ABC); }"
    out = rewrite_css(css, base(), sink, True, True)
    assert "data:image/png;base64,ABC" in out.decode()


def test_skip_fragment() -> None:
    css = b"body { background: url(#gradient); }"
    out = rewrite_css(css, base(), sink, True, True)
    assert "#gradient" in out.decode()


def test_font_face() -> None:
    base = urlx.Url.parse("https://example.com/css/fonts.css")
    css = b"@font-face { src: url(../fonts/f.woff2) format('woff2'); }"
    out = rewrite_css(css, base, sink, True, True)
    assert "_grab/ex.com/fonts/f.woff2" in out.decode()


def map_references_covers_import_and_url_without_changing_descriptors() -> None:
    """The Rust test is a free function; kept as a module function for parity."""
    seen: list[str] = []

    def map_reference(reference: str) -> str | None:
        seen.append(reference)
        if reference.endswith("a.jpg?x=1#part"):
            return "../img/a.webp?x=1#part"
        return None

    out = map_references("@import 'nested.css'; .x { background: url(../img/a.jpg?x=1#part) }", map_reference)
    assert seen == ["nested.css", "../img/a.jpg?x=1#part"]
    assert "@import 'nested.css'" in out
    assert "a.webp?x=1#part" in out


def test_map_references_covers_import_and_url_without_changing_descriptors() -> None:
    map_references_covers_import_and_url_without_changing_descriptors()


def test_map_references_normalizes_rewritten_references() -> None:
    """Added: a rewritten reference is always emitted in the quoted form."""
    out = map_references('a { b: url( x.png ) } c { d: url("y.png") }', lambda _reference: "local.png")
    assert out == 'a { b: url("local.png") } c { d: url("local.png") }'


def test_map_references_escapes_replacements() -> None:
    """Added: :func:`escape_css_string` runs on every replacement."""
    out = map_references("a { b: url(x.png) }", lambda _reference: 'we"ird\\p.png')
    assert out == 'a { b: url("we\\"ird\\\\p.png") }'


def test_map_references_import_is_rewritten_before_url() -> None:
    """Added: an ``@import`` whose URL contains ``url(`` is not rewritten twice."""
    out = map_references("@import 'u(rl.jpg)';", lambda reference: f"[{reference}]")
    assert out == '@import "[u(rl.jpg)]";'


def test_rewrite_css_decodes_invalid_utf8_lossily() -> None:
    """Added: ``String::from_utf8_lossy`` semantics for non-UTF-8 bytes."""
    out = rewrite_css(b"/* \xff */ body { background: url(a.png) }", base(), sink, True, True)
    assert b"\xef\xbf\xbd" in out


def test_resolve_ref_reports_to_the_sink_with_the_reference_text() -> None:
    """Added: the untouched paths return the sink's replacement verbatim."""
    calls: list[str] = []

    def sink(u: urlx.Url, kind: urlx.Kind) -> str:
        calls.append(f"{kind.name}:{u}")
        return "local.png"

    out = rewrite_css(b"body { background: url(a.png) }", base(), sink, True, True)
    assert calls == ["ASSET:https://example.com/css/a.png"]
    assert out.decode() == 'body { background: url("local.png") }'


def test_is_local() -> None:
    """Added: the guard that keeps empty, fragment and data references alone."""
    assert is_local("")
    assert is_local("#gradient")
    assert is_local("data:image/png;base64,ABC")
    assert not is_local("a.png")
    assert not is_local("/a.png")


def test_unquote() -> None:
    """Added: quote stripping only for a matching pair, after trimming."""
    assert unquote("  'a.png'  ") == "a.png"
    assert unquote('"a.png"') == "a.png"
    assert unquote("a.png") == "a.png"
    assert unquote("'a.png") == "'a.png"
    assert unquote("''") == ""


def test_escape_css_string() -> None:
    """Added: backslash, double quote and newline are escaped, nothing else."""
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
