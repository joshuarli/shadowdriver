"""Tests for :mod:`grab.asset.html`.

Every test in the Rust ``mod tests`` of ``src/asset/html.rs`` is ported here under
the same name; tests marked "added" pin behaviour the port implements that the
Rust suite reaches only indirectly (byte preservation, the selector subset, the
element model, the namespace simulation, and the URL handlers the Rust tests
never exercise individually).

The port is a streaming rewriter, so most added tests assert the *whole* output
string rather than a substring: that is the only way to prove untouched markup
survives byte for byte.
"""

from __future__ import annotations

import os
from pathlib import Path

import pytest

from grab import urlx
from grab.asset.html import (
    _NS_HTML,
    EVENT_ATTRS,
    JS_URL_ATTRS,
    HtmlOptions,
    HtmlReport,
    _Element,
    _parse_start_tag,
    decode_html_entities,
    descriptor_pat,
    ends_with_descriptor,
    highest_resolution_srcset_entry,
    is_conditional_comment,
    is_hiding_style,
    is_loading_ui,
    is_non_screen_media,
    is_protected_ui,
    is_tracking_pixel_el,
    link_is_script_preload,
    link_rel_downloadable,
    map_style_blocks,
    merge_srcset_entries,
    normalize_html_url,
    parse_selectors,
    rewrite_html,
    rewrite_srcset_urls,
    rewrite_style_blocks,
    starts_new_entry,
    strip_viewport_styles,
)

# The extension gate the Rust test reads from `crate::config::default_accept_exts`,
# which this module cannot import (config is a sibling port). The values here are
# the image/document extensions that gate exercises.
_ACCEPT_EXTS = frozenset({".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".pdf", ".txt"})


def sink(u: urlx.Url, kind: urlx.Kind) -> str:
    """The Rust ``test_sink``: a page becomes ``<path>/index.html``, an asset ``assets/<path>``."""
    if kind is urlx.Kind.PAGE:
        path = u.path.strip("/")
        return "index.html" if path == "" else f"{path}/index.html"
    return f"assets/{u.path.strip('/')}"


def base() -> urlx.Url:
    """The Rust ``test_base``."""
    return urlx.Url.parse("https://example.com")


def rewrite(
    html: str,
    opts: HtmlOptions | None = None,
    sink_fn=sink,
    sort_query: bool = True,
    strip_www: bool = True,
) -> tuple[str, HtmlReport]:
    return rewrite_html(html, base(), sink_fn, opts if opts is not None else HtmlOptions(), sort_query, strip_www)


def element(raw: str, ns: str = _NS_HTML) -> _Element:
    """Build the element a start tag describes, for the ``el``-taking helpers."""
    name, name_raw, attrs, self_closing = _parse_start_tag(raw, "div", False)
    return _Element(
        name=name,
        name_raw=name_raw,
        attrs=attrs,
        self_closing=self_closing,
        can_have_content=name not in {"img", "input", "link", "meta", "base", "br"},
        ns=ns,
        start=0,
        end=len(raw),
    )


# ---------------------------------------------------------------------------
# Ported from html.rs
# ---------------------------------------------------------------------------


def test_rewrite_href() -> None:
    out, _ = rewrite('<a href="/docs">Docs</a>')
    assert "docs/index.html" in out, f"got: {out}"


def test_rasterizes_captured_canvas() -> None:
    opts = HtmlOptions(canvas_data_uris=("data:image/png;base64,AAAA",))
    out, report = rewrite('<canvas data-grab-canvas="0" width="4" height="2"></canvas>', opts)
    assert "<canvas" not in out, f"got: {out}"
    assert "data:image/png;base64,AAAA" in out, f"got: {out}"
    assert 'width="4"' in out, f"got: {out}"
    assert 'height="2"' in out, f"got: {out}"
    assert report.canvases_rasterized == 1


def test_rewrite_img_src() -> None:
    out, _ = rewrite('<img src="/img/logo.png">')
    assert "assets/img/logo.png" in out, f"got: {out}"


def test_rewrite_link_stylesheet() -> None:
    out, _ = rewrite('<link rel="stylesheet" href="/css/site.css">')
    assert "assets/css/site.css" in out, f"got: {out}"


def test_rewrite_body_stylesheet_with_media_all() -> None:
    out, _ = rewrite(
        '<body><div><link href="/css/section.css" rel="stylesheet" type="text/css" media="all"></div></body>'
    )
    assert "assets/css/section.css" in out, f"got: {out}"


def test_script_preload_is_not_discovered() -> None:
    captured: list[urlx.Url] = []

    def sink_fn(u: urlx.Url, _kind: urlx.Kind) -> str:
        captured.append(u)
        return "asset.js"

    html = '<link rel="preload" as="script" href="/app.js"><link rel="preload" as="style" href="/site.css">'
    rewrite(html, sink_fn=sink_fn)

    assert len(captured) == 1
    assert captured[0].path == "/site.css"


def test_meta_robots_nofollow_matches_case_insensitively() -> None:
    """Added: the name and the nofollow token compare ASCII case-insensitively."""
    opts = HtmlOptions(respect_meta_robots=True)
    _, report = rewrite('<meta NAME="ROBOTS" CONTENT="index, NoFollow">', opts)
    assert report.meta_robots_nofollow

    _, report2 = rewrite('<meta name="robots" content="nofollowish">', opts)
    assert not report2.meta_robots_nofollow, "the token must match the whole word"


def test_dead_link_preload_of_a_script_href() -> None:
    """Added: the other two dead-link rules — modulepreload, and a ``.js`` href."""
    _out, report = rewrite('<link rel="modulepreload" href="/app.js">')
    assert report.dead_links_removed == 1

    _out2, report2 = rewrite('<link rel="prefetch" as="style" href="/app.js">')
    assert report2.dead_links_removed == 1, "a preload/prefetch of a .js href is dead whatever `as` says"

    _out3, report3 = rewrite('<link rel="prefetch" as="style" href="/app.css">')
    assert report3.dead_links_removed == 0


def test_meta_robots_nofollow_reported_when_respected() -> None:
    opts = HtmlOptions(respect_meta_robots=True)
    _, report = rewrite(
        '<html><head><meta name="robots" content="noindex, nofollow"></head>'
        '<body><a href="/next">next</a></body></html>',
        opts,
    )
    assert report.meta_robots_nofollow


def test_meta_robots_nofollow_ignored_when_not_respected() -> None:
    _, report = rewrite('<html><head><meta name="robots" content="nofollow"></head></html>')
    assert not report.meta_robots_nofollow


def test_remove_scripts() -> None:
    out, report = rewrite("<html><body><script>alert(1)</script><p>hi</p></body></html>")
    assert report.scripts_removed == 1
    assert "<script>" not in out


def test_strip_event_handlers() -> None:
    out, report = rewrite('<div onclick="alert(1)">click</div>')
    assert report.handlers_removed == 1
    assert "onclick" not in out


def test_strip_all_html_and_svg_event_handlers() -> None:
    out, report = rewrite(
        '<details open ONtoggle="run()" onunknown="run()">details</details>'
        '<svg><g onbegin="run()"></g></svg>'
    )

    assert report.handlers_removed == 3
    assert "ONtoggle" not in out
    assert "onunknown" not in out
    assert "onbegin" not in out


@pytest.mark.browser
def test_sanitized_ontoggle_does_not_execute_in_chromium(tmp_path: Path) -> None:
    import asyncio
    import os
    import selectors
    import signal
    import subprocess

    import shadowdriver

    source = (
        '<details open ontoggle="document.documentElement.setAttribute(\'data-ontoggle-proof\',\'fired\')">'
        "details</details>"
        '<a href="javascript:document.documentElement.setAttribute(\'data-javascript-url-proof\',\'fired\')">link</a>'
    )
    sanitized, report = rewrite(source)
    assert report.handlers_removed == 1
    assert report.js_urls_neutralized == 1
    assert 'href="#"' in sanitized

    def replay(document: str, name: str) -> str:
        page = tmp_path / f"{name}.html"
        page.write_text(document)
        environment = asyncio.run(
            shadowdriver.chromium_startup_environment(
                profile_root=str(tmp_path / f"{name}-profile"),
                headless=True,
                ublock=False,
            )
        )
        args = [
            arg
            for arg in environment.args
            if arg != "about:blank" and not arg.startswith("--remote-debugging-port=")
        ]
        args.extend(("--virtual-time-budget=1000", "--dump-dom", page.as_uri()))
        process = subprocess.Popen(
            [str(environment.binary), *args],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        try:
            assert process.stdout is not None
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                assert selector.select(timeout=15), "Chromium did not return the replay DOM"
                return os.read(process.stdout.fileno(), 65536).decode("utf-8")
        finally:
            try:
                os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait(timeout=5)
            if process.stdout is not None:
                process.stdout.close()

    raw_dom = replay(source, "raw")
    sanitized_dom = replay(sanitized, "sanitized")
    assert "data-ontoggle-proof" in raw_dom
    assert "<details open" in sanitized_dom
    assert "data-ontoggle-proof" not in sanitized_dom
    assert "data-javascript-url-proof" not in sanitized_dom


def test_neutralize_javascript_href() -> None:
    out, report = rewrite('<a href="javascript:void(0)">link</a>')
    assert report.js_urls_neutralized == 1
    assert 'href="#"' in out


def test_remove_dead_link() -> None:
    out, report = rewrite('<html><head><link rel="preconnect" href="https://cdn.com"></head></html>')
    assert report.dead_links_removed >= 1
    assert "preconnect" not in out


def test_inject_charset() -> None:
    out, report = rewrite("<html><head><title>Test</title></head><body></body></html>")
    assert report.charset_added
    assert "utf-8" in out


def test_rewrite_style_block_css() -> None:
    out, _ = rewrite("<html><head><style>body { background: url(/img/bg.png); }</style></head></html>")
    assert "assets/img/bg.png" in out, f"got: {out}"


def test_tracking_pixel_removed() -> None:
    # 1x1 pixel — entire element removed
    out, report = rewrite(
        '<div>before</div><img src="https://pixel.example.com/g.gif" width="1" height="1"><div>after</div>'
    )
    assert report.tracking_pixels_removed == 1
    assert "<img" not in out, f"tracking pixel element must be removed entirely: {out}"
    assert "<div>before</div>" in out, "surrounding content preserved"
    assert "<div>after</div>" in out, "surrounding content preserved"

    # hidden attribute — element removed
    out2, report2 = rewrite('<img src="https://example.com/a.png" hidden>')
    assert report2.tracking_pixels_removed == 1
    assert "<img" not in out2, f"hidden img element must be removed: {out2}"

    # display:none style — element removed
    out3, report3 = rewrite('<img src="https://example.com/b.png" style="display:none">')
    assert report3.tracking_pixels_removed == 1
    assert "<img" not in out3, f"display:none img element must be removed: {out3}"

    # Normal img is rewritten normally (not counted as tracking pixel)
    out4, report4 = rewrite('<img src="https://example.com/logo.png" width="200" height="100">')
    assert report4.tracking_pixels_removed == 0
    assert "assets/logo.png" in out4, f"normal img must be rewritten: {out4}"
    assert "<img" in out4, "normal img element preserved"


def test_tracking_pixel_wpstats_id_removed() -> None:
    # WordPress Stats tracking pixel — width=6 height=5, hidden via
    # CSS stylesheet rule img#wpstats{display:none}, not inline style.
    out, report = rewrite(
        '<div>before</div><img src="https://pixel.wp.com/g.gif?v=ext&amp;blog=123" alt="" '
        'width="6" height="5" id="wpstats"><div>after</div>'
    )
    assert report.tracking_pixels_removed == 1
    assert "<img" not in out, f"wpstats pixel element must be removed: {out}"
    assert "<div>before</div>" in out, "surrounding content preserved"
    assert "<div>after</div>" in out, "surrounding content preserved"


def test_tracking_pixel_src_host_removed() -> None:
    # Tracking pixel on a *.pixel.* host that doesn't match width/height
    # or style checks — caught by the src URL host check.
    out, report = rewrite(
        '<div>before</div><img src="https://pixel.facebook.com/tr?id=123" width="6" height="5"><div>after</div>'
    )
    assert report.tracking_pixels_removed == 1
    assert "<img" not in out, f"tracking host pixel must be removed: {out}"
    assert "<div>before</div>" in out, "surrounding content preserved"
    assert "<div>after</div>" in out, "surrounding content preserved"

    # pixel.wp.com with non-1x1 dimensions — caught by host check
    out2, report2 = rewrite(
        '<img src="https://pixel.wp.com/g.gif?v=ext" width="6" height="5" id="wpstats">'
    )
    assert report2.tracking_pixels_removed == 1
    assert "<img" not in out2, f"pixel.wp.com host must be removed: {out2}"

    # Non-tracking host with non-1x1 dimensions — not a tracking pixel
    out3, report3 = rewrite('<img src="https://pixelperfect.com/logo.png" width="200" height="100">')
    assert report3.tracking_pixels_removed == 0
    assert "<img" in out3, f"non-tracking host pixelperfect.com preserved: {out3}"
    assert "assets/logo.png" in out3, "src rewritten normally"


def test_hidden_input_removed() -> None:
    out, report = rewrite(
        '<form><input type="hidden" name="csrf" value="abc123"><input type="text" name="q"></form>'
    )
    assert report.hidden_inputs_removed == 1
    assert 'type="hidden"' not in out, f"hidden input removed: {out}"
    assert 'type="text"' in out, f"visible input preserved: {out}"

    # Multiple hidden inputs
    _out2, report2 = rewrite(
        '<form><input type="hidden" name="a" value="1"><input type="hidden" name="b" value="2">'
        '<input type="text"></form>'
    )
    assert report2.hidden_inputs_removed == 2

    # Bare hidden input with no other attributes
    _out3, report3 = rewrite('<input type="hidden">')
    assert report3.hidden_inputs_removed == 1

    # type=hidden inside a div (no form) — still removed
    _out4, report4 = rewrite('<div><input type="hidden" name="x"></div>')
    assert report4.hidden_inputs_removed == 1


def test_template_removed() -> None:
    out, report = rewrite("<div>before</div><template><p>hidden content</p></template><div>after</div>")
    assert report.templates_removed == 1
    assert "<template" not in out, f"template removed: {out}"
    assert "<div>before</div>" in out, "surrounding preserved"
    assert "<div>after</div>" in out, "surrounding preserved"

    # Multiple templates
    out2, report2 = rewrite("<template><span>a</span></template><template><span>b</span></template>")
    assert report2.templates_removed == 2
    assert "<template" not in out2, f"all templates removed: {out2}"

    # Declarative shadow-root templates are capture output, not inert page
    # templates, and must survive into the JavaScript-free mirror.
    out3, report3 = rewrite('<template id="tmpl" shadowrootmode="open"><p>x</p></template>')
    assert report3.templates_removed == 0
    assert 'shadowrootmode="open"' in out3


def test_empty_stylesheet_link_removed() -> None:
    # Missing href entirely
    out, report = rewrite('<link rel="stylesheet"><link rel="stylesheet" href="/css/site.css">')
    assert report.empty_stylesheet_links_removed == 1
    assert 'rel="stylesheet">' not in out, f"empty link removed: {out}"
    assert "assets/css/site.css" in out, f"valid link preserved: {out}"

    # Empty href
    out2, report2 = rewrite('<link rel="stylesheet" href=""><link rel="stylesheet" href="/css/main.css">')
    assert report2.empty_stylesheet_links_removed == 1
    assert "assets/css/main.css" in out2, f"valid link preserved: {out2}"

    # Multiple empty links
    _out3, report3 = rewrite('<link rel="stylesheet"><link rel="stylesheet" href="">')
    assert report3.empty_stylesheet_links_removed == 2

    # rel="alternate stylesheet" — [rel*=stylesheet] is a substring match
    _out4, report4 = rewrite('<link rel="alternate stylesheet">')
    assert report4.empty_stylesheet_links_removed == 1

    # link without rel=stylesheet — NOT affected
    _out5, report5 = rewrite('<link rel="icon" href=""><link rel="preload" as="style">')
    assert report5.empty_stylesheet_links_removed == 0

    # Both empty-href AND non-screen media — both handlers fire,
    # both conditions are true so both counters increment.
    _out6, report6 = rewrite('<link rel="stylesheet" href="" media="print">')
    assert report6.empty_stylesheet_links_removed == 1
    assert report6.alt_media_removed == 1, "both conditions true even though element was already removed"


def test_shopify_checkout_web_prefetches_removed() -> None:
    out, report = rewrite(
        '<link rel="prefetch" as="style" href="/cdn/shopifycloud/checkout-web/assets/app.css">'
        '<link rel="prefetch" as="script" href="/cdn/shopifycloud/checkout-web/app.js">'
        '<link rel="stylesheet" href="/css/site.css">'
    )
    assert report.shopify_checkout_web_removed == 2
    assert "checkout-web" not in out, f"checkout prefetch remained: {out}"
    assert "assets/css/site.css" in out, f"normal stylesheet removed: {out}"


def test_alt_media_removed() -> None:
    # print media — should be removed
    out, report = rewrite(
        '<link rel="stylesheet" href="/css/print.css" media="print">'
        '<link rel="stylesheet" href="/css/screen.css" media="screen">'
    )
    assert report.alt_media_removed == 1
    assert "print.css" not in out, f"print media removed: {out}"
    assert "screen.css" in out, f"screen media preserved: {out}"

    # Multiple non-screen links
    _out1b, report1b = rewrite(
        '<link rel="stylesheet" href="/a.css" media="print"><link rel="stylesheet" href="/b.css" media="speech">'
    )
    assert report1b.alt_media_removed == 2

    # screen with query — media type is still "screen", keep
    out2, report2 = rewrite('<link rel="stylesheet" href="/css/resp.css" media="screen and (max-width: 600px)">')
    assert report2.alt_media_removed == 0
    assert "resp.css" in out2, f"screen+query preserved: {out2}"

    # No media attr on a stylesheet — keep (treated as "all")
    out3, _ = rewrite('<link rel="stylesheet" href="/css/default.css">')
    assert "default.css" in out3, f"no media attr preserved: {out3}"

    # link with media attr but without rel*=stylesheet — NOT affected
    _out3b, report3b = rewrite('<link rel="preload" as="style" href="/css/pre.css" media="print">')
    assert report3b.alt_media_removed == 0

    # <style media="print"> — removed
    out4, report4 = rewrite('<style media="print">body { font-size: 12pt; }</style><style>body { color: red; }</style>')
    assert report4.alt_media_removed == 1
    assert "12pt" not in out4, f"print style removed: {out4}"
    assert "color: red" in out4, f"screen style preserved: {out4}"

    # <style media="all"> — keep
    _out5, report5 = rewrite('<style media="all">body { margin: 0; }</style>')
    assert report5.alt_media_removed == 0

    # "only print" — non-screen, remove
    _out6, report6 = rewrite('<link rel="stylesheet" href="/css/p.css" media="only print">')
    assert report6.alt_media_removed == 1

    # "not screen" — excludes screen, remove
    _out7, report7 = rewrite('<link rel="stylesheet" href="/css/ns.css" media="not screen">')
    assert report7.alt_media_removed == 1

    # "not print" — excludes print, so screen IS included, keep
    _out8, report8 = rewrite('<link rel="stylesheet" href="/css/np.css" media="not print">')
    assert report8.alt_media_removed == 0
    assert "np.css" in _out8, f"not print preserved: {_out8}"


def test_hidden_elements_removed() -> None:
    # display:none on a div
    out, report = rewrite('<div>visible</div><div style="display:none">hidden</div>')
    assert report.hidden_elements_removed == 1
    assert "visible" in out, f"visible div preserved: {out}"
    assert "hidden</div>" not in out, f"hidden div removed: {out}"

    # visibility:hidden on a span
    out2, report2 = rewrite('<span style="visibility:hidden">invisible</span><span>ok</span>')
    assert report2.hidden_elements_removed == 1
    assert "invisible</span>" not in out2, f"hidden span removed: {out2}"
    assert "ok</span>" in out2, f"visible span preserved: {out2}"

    # display:none on an img is tracked by the img handler, not the catch-all
    out3, report3 = rewrite('<img src="https://example.com/p.png" style="display:none">')
    assert report3.tracking_pixels_removed == 1
    assert report3.hidden_elements_removed == 0, "img hidden style counted as tracking pixel, not hidden element"
    assert "<img" not in out3, f"hidden img removed: {out3}"

    # Element with style that does NOT hide — not removed
    _out4, report4 = rewrite('<div style="color:red; font-size:12px">styled</div>')
    assert report4.hidden_elements_removed == 0

    # Element with no style attribute — not removed
    _out5, report5 = rewrite("<div>plain</div>")
    assert report5.hidden_elements_removed == 0

    # Element with empty style attribute — not removed
    _out6, report6 = rewrite('<div style="">empty-style</div>')
    assert report6.hidden_elements_removed == 0

    # UPPERCASE display:none — should still match (we lowercase)
    _out7, report7 = rewrite('<div style="DISPLAY:NONE">caps</div>')
    assert report7.hidden_elements_removed == 1

    # Compound style with display:none among other properties
    _out8, report8 = rewrite('<p style="color:red; display:none; font-size:12px">compound</p>')
    assert report8.hidden_elements_removed == 1

    # Multiple hidden elements in one document
    _out9, report9 = rewrite('<div style="display:none">a</div><span style="visibility:hidden">b</span><p>c</p>')
    assert report9.hidden_elements_removed == 2
    assert "<p>c</p>" in _out9, "visible element preserved"

    # Element that is both hidden AND has event handlers — both actions apply
    _out10, report10 = rewrite('<div style="display:none" onclick="alert(1)">double</div>')
    assert report10.hidden_elements_removed == 1
    assert report10.handlers_removed == 1


def test_hidden_states_can_be_preserved() -> None:
    opts = HtmlOptions(preserve_hidden_states=True)
    out, report = rewrite(
        '<div style="display:none">hidden</div><span style="visibility:hidden">also hidden</span>', opts
    )
    assert report.hidden_elements_removed == 0
    assert "hidden" in out, f"hidden content was discarded: {out}"
    assert "display:none" in out, f"hidden style was changed: {out}"


def test_is_non_screen_media() -> None:
    assert is_non_screen_media("print")
    assert is_non_screen_media("speech")
    assert not is_non_screen_media("screen")
    assert not is_non_screen_media("all")
    assert not is_non_screen_media("")
    assert not is_non_screen_media("screen and (max-width: 600px)")
    assert not is_non_screen_media("only screen")
    assert is_non_screen_media("not screen")
    # "screen, print" — one screen query means keep
    assert not is_non_screen_media("screen, print")
    # "print, braille" — all non-screen
    assert is_non_screen_media("print, braille")


def test_is_hiding_style() -> None:
    assert is_hiding_style("display:none")
    assert is_hiding_style("display: none")
    assert is_hiding_style("visibility:hidden")
    assert is_hiding_style("color:red;display:none;font-size:12px")
    assert not is_hiding_style("color: red")
    assert not is_hiding_style("display: block")
    assert not is_hiding_style("")


def test_strip_viewport_styles() -> None:
    # Typical force_lazy.js output — all three stripped
    assert (
        strip_viewport_styles(
            "transform: scale3d(0.101171, 0.101171, 1) !important; "
            "transform-origin: 50% 0px 0px !important; min-height: 988.426vh !important"
        )
        == ""
    )

    # Viewport styles mixed with legitimate styles
    assert (
        strip_viewport_styles(
            "color: red; transform: scale3d(0.5, 0.5, 1) !important; font-size: 12px; min-height: 200vh !important"
        )
        == "color: red; font-size: 12px"
    )

    # Only legitimate styles — no change
    assert strip_viewport_styles("color: red; font-size: 12px") == "color: red; font-size: 12px"

    # Empty style
    assert strip_viewport_styles("") == ""

    # Only transform-origin (edge case)
    assert strip_viewport_styles("transform-origin: 0 0 0 !important") == ""

    # Legitimate min-height WITHOUT scale3d — preserved
    assert strip_viewport_styles("min-height: 100vh; color: red") == "min-height: 100vh; color: red"

    # Legitimate min-height WITH scale3d — stripped (optimization detected)
    assert strip_viewport_styles("transform: scale3d(0.5, 0.5, 1); min-height: 100vh; color: red") == "color: red"


def test_viewport_styles_stripped_from_html() -> None:
    # Simulates the full HTML path: <html> with viewport optimization
    # styles should have them stripped.
    out, _ = rewrite(
        '<html style="transform: scale3d(0.1, 0.1, 1) !important; transform-origin: 50% 0 0 !important; '
        'min-height: 1000vh !important;"><head></head><body><p>hi</p></body></html>'
    )
    assert "scale3d" not in out, f"scale3d stripped: {out}"
    assert "transform-origin" not in out, f"transform-origin stripped: {out}"
    assert "min-height" not in out, f"min-height stripped: {out}"
    assert "<p>hi</p>" in out, f"content preserved: {out}"


def test_viewport_styles_preserve_legitimate_html_style() -> None:
    # <html> with only legitimate styles should not be affected
    out, _ = rewrite(
        '<html style="color: red; font-size: 16px;"><head></head><body><p>hi</p></body></html>'
    )
    assert "color: red" in out, f"legitimate style preserved: {out}"
    assert "font-size: 16px" in out, f"legitimate style preserved: {out}"


# --- merge_srcset_entries tests ---


def test_merge_srcset_entries_normal() -> None:
    # Normal srcset with comma-space separated entries.
    entries = merge_srcset_entries("img.jpg 1x, img@2x.jpg 2x")
    assert len(entries) == 2, "two normal entries"
    assert entries[0].strip() == "img.jpg 1x"
    assert entries[1].strip() == "img@2x.jpg 2x"


def test_merge_srcset_entries_single() -> None:
    entries = merge_srcset_entries("img.jpg")
    assert len(entries) == 1, "single entry"
    assert entries[0].strip() == "img.jpg"


def test_merge_srcset_entries_substack_cdn() -> None:
    # Substack-style srcset: CDN URLs with embedded commas in path.
    srcset = (
        "w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com"
        "%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 424w, w_640,c_limit,f_webp,q_auto:good,fl_progressive:steep/"
        "https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 640w"
    )
    entries = merge_srcset_entries(srcset)
    assert len(entries) == 2, "two srcset entries (not 12 fragments)"
    # Each entry should contain the full CDN URL with its descriptor.
    assert "fl_progressive:steep/https%3A%2F%2Fsubstack-post-media" in entries[0], (
        f"entry 0 has full CDN URL: {entries[0]}"
    )
    assert entries[0].strip().endswith("424w"), f"entry 0 ends with descriptor: {entries[0]}"
    assert "fl_progressive:steep/https%3A%2F%2Fsubstack-post-media" in entries[1], (
        f"entry 1 has full CDN URL: {entries[1]}"
    )
    assert entries[1].strip().endswith("640w"), f"entry 1 ends with descriptor: {entries[1]}"


def test_merge_srcset_entries_substack_with_newlines() -> None:
    # Multi-line srcset as commonly found in Substack HTML.
    srcset = (
        "w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com"
        "%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 424w,\nw_640,c_limit,f_webp,q_auto:good,fl_progressive:steep/"
        "https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 640w"
    )
    entries = merge_srcset_entries(srcset)
    assert len(entries) == 2, "multiline srcset: two entries"
    assert entries[0].strip().endswith("424w"), f"first entry: {entries[0]}"
    assert entries[1].strip().endswith("640w"), f"second entry: {entries[1]}"


def test_merge_srcset_entries_mixed_absolute_and_relative() -> None:
    # Absolute URLs alongside relative CDN URLs — absolute ones start
    # new entries.
    srcset = "https://cdn.example.com/a.jpg 1x, icon-32.png 2x"
    entries = merge_srcset_entries(srcset)
    assert len(entries) == 2
    assert "https://cdn.example.com/a.jpg" in entries[0]
    assert "icon-32.png" in entries[1]


def test_merge_srcset_entries_root_relative() -> None:
    # Root-relative URLs should NOT be merged — each starts a new entry.
    srcset = "/img/small.jpg 480w, /img/large.jpg 1024w"
    entries = merge_srcset_entries(srcset)
    assert len(entries) == 2
    assert "/img/small.jpg" in entries[0]
    assert "/img/large.jpg" in entries[1]


# --- Full HTML rewrite with Substack srcset ---


def test_srcset_substack_cdn_through_html() -> None:
    # Verify that Substack CDN srcset survives HTML rewriting
    # without being fragmented.
    html = (
        '<img srcset="w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media'
        '.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 424w, w_640,c_limit,f_webp,q_auto:good,'
        "fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500"
        '.jpeg 640w">'
    )
    out, _ = rewrite(html)
    # Only the highest-resolution candidate is retained. Check that no
    # fragment became a separate srcset entry and the source URL remains.
    assert "424w" not in out, f"smaller descriptor removed: {out}"
    assert "640w" in out, f"640w descriptor preserved: {out}"
    assert "substack-post-media" in out, f"source URL preserved: {out}"
    # Verify one entry by counting occurrences of the sink prefix.
    assert out.count("assets/") == 1, f"exactly 1 rewritten URL in srcset: {out}"


def test_srcset_normal_entries_unaffected() -> None:
    # Normal srcset retains only the highest-resolution candidate.
    html = '<img srcset="/img/small.jpg 480w, /img/large.jpg 1024w">'
    out, _ = rewrite(html)
    assert "img/small.jpg" not in out, f"small image removed: {out}"
    assert "img/large.jpg" in out, f"large image present: {out}"
    assert "1024w" in out, f"descriptor preserved: {out}"


def test_srcset_decodes_amp_query_separator() -> None:
    captured: list[urlx.Url] = []

    def sink_fn(u: urlx.Url, _kind: urlx.Kind) -> str:
        captured.append(u)
        return "asset.jpg"

    html = '<img srcset="/img/product.jpg?v=1&amp;width=200 200w">'
    rewrite(html, sink_fn=sink_fn)

    assert len(captured) == 1
    query = captured[0].query
    assert query is not None, "the source URL carries the query under test"
    assert [(part.split("=")[0], part.split("=")[1]) for part in query.split("&")] == [
        ("v", "1"),
        ("width", "200"),
    ]


def test_srcset_source_element() -> None:
    # <source srcset> should also be handled.
    html = (
        '<source srcset="w_424,c_limit,f_webp/https%3A%2F%2Fs3.example.com%2Fimg.jpeg 424w, '
        'w_640,c_limit,f_webp/https%3A%2F%2Fs3.example.com%2Fimg.jpeg 640w">'
    )
    out, _ = rewrite(html)
    # Only the highest-resolution descriptor remains, with no bare fragments.
    assert "424w" not in out, f"smaller descriptor removed: {out}"
    assert "640w" in out, f"640w descriptor preserved: {out}"
    assert out.count("assets/") == 1, f"one source URL: {out}"


def test_rewrite_srcset_urls_preserves_every_descriptor() -> None:
    out = rewrite_srcset_urls("small.jpg 400w, large.jpg 2x", lambda reference: reference.replace(".jpg", ".webp"))
    assert out == "small.webp 400w, large.webp 2x"


# --- Unit tests for helpers ---


def test_descriptor_pat() -> None:
    assert descriptor_pat("424w")
    assert descriptor_pat("2x")
    assert descriptor_pat("1x")
    assert not descriptor_pat("424")
    assert not descriptor_pat("w424")
    assert not descriptor_pat("abc")
    assert not descriptor_pat("")
    assert not descriptor_pat("w")
    assert not descriptor_pat("x")


def test_starts_new_entry() -> None:
    assert starts_new_entry("https://example.com/img.jpg")
    assert starts_new_entry("http://example.com/img.jpg")
    assert starts_new_entry("/img.jpg")
    assert starts_new_entry("./img.jpg")
    assert starts_new_entry("../img.jpg")
    assert not starts_new_entry("w_424")
    assert not starts_new_entry("fl_progressive:steep")
    assert not starts_new_entry("img.jpg 1x")


def test_ends_with_descriptor() -> None:
    assert ends_with_descriptor("w_424,c_limit/https://.../img.jpeg 424w")
    assert not ends_with_descriptor("w_424,c_limit")
    assert ends_with_descriptor("https://ex.com/img.jpg 2x")
    assert not ends_with_descriptor("https://ex.com/img.jpg")


def test_accept_exts_comments_out_banned_when_populated() -> None:
    # The Rust test reads `crate::config::default_accept_exts()`; the Python port
    # cannot (config is a sibling port), so the set is spelled out here.
    opts = HtmlOptions(accept_exts=_ACCEPT_EXTS)

    # .swf is NOT in the accepted set → commented out
    out, _ = rewrite('<a href="/game.swf">Play</a>', opts)
    assert "<!--<a href" in out, f".swf link must be wrapped in comments, got: {out}"
    assert "-->" in out, f".swf link must be wrapped in comments, got: {out}"
    assert "game.swf" in out, f".swf URL text preserved inside comment, got: {out}"

    # .png IS in the accepted set → rewritten normally (not commented)
    out2, _ = rewrite('<a href="/img/photo.png">Photo</a>', opts)
    assert not out2.startswith("<!--"), f".png link must not be commented out, got: {out2}"
    assert "photo.png" in out2, f".png URL rewritten to local path, got: {out2}"

    # Extensionless paths are always accepted
    out3, _ = rewrite('<a href="/api/data">Data</a>', opts)
    assert not out3.startswith("<!--"), f"extensionless link must not be commented out, got: {out3}"


def test_accept_exts_empty_set_comments_nothing_out() -> None:
    opts = HtmlOptions(accept_exts=frozenset())

    out, _ = rewrite('<a href="/game.swf">Play</a>', opts)
    assert not out.startswith("<!--"), (
        f"empty accept set must not comment anything out (backwards compat), got: {out}"
    )


# ---------------------------------------------------------------------------
# Added: byte preservation
# ---------------------------------------------------------------------------


def test_untouched_markup_is_byte_identical() -> None:
    """Added: everything the handlers don't touch is emitted from the source.

    Quoting, attribute case, duplicate attributes, unquoted values, entities,
    comments and self-closing syntax all survive. The only edit is the charset
    meta ``handle_head`` prepends.
    """
    html = (
        "<!DOCTYPE html>\n"
        '<html lang="en">\n'
        "<head>\n"
        '  <meta charset="utf-8">\n'
        "  <title>A &amp; B</title>\n"
        "</head>\n"
        "<body>\n"
        "<!-- keep me -->\n"
        "<p class='x' id=p1 data-q=\"say &quot;hi&quot;\">Hi &copy; there</p>\n"
        "<br/>\n"
        "<input type=text value=unquoted>\n"
        "</body>\n"
        "</html>"
    )
    out, _ = rewrite(html)
    assert out == html.replace("<head>", '<head><meta charset="utf-8">')


def test_untouched_markup_is_byte_identical_without_head() -> None:
    """Added: no ``<head>`` means the document passes through unchanged."""
    html = "<div class='a' DATA-X=1><br/><p>a &lt; b &#169;</p><!-- c --></div>"
    out, _ = rewrite(html)
    assert out == html


def test_doctype_and_processing_instructions_pass_through() -> None:
    """Added: declaration and PI tokens are byte-preserved."""
    html = '<!DOCTYPE html><?php echo "x"; ?><p>ok</p>'
    out, _ = rewrite(html)
    assert out == html


def test_removed_element_leaves_no_gap() -> None:
    """Added: dropping an element drops exactly its bytes and its content."""
    out, _ = rewrite("<div><script>var x = 1;</script><p>keep</p></div>")
    assert out == "<div><p>keep</p></div>"


def test_removed_void_element_keeps_following_content() -> None:
    """Added: ``remove()`` on a void element drops the start tag only."""
    out, report = rewrite('<p><img src="https://example.com/a.png" width="1" height="1">tail</p>')
    assert report.tracking_pixels_removed == 1
    assert out == "<p>tail</p>"


def test_mutated_tag_keeps_source_spelling() -> None:
    """Added: a mutated tag re-serializes unmodified attributes verbatim."""
    out, _ = rewrite("""<a HREF="/docs" TITLE='X' data-a=1 tabindex>Docs</a>""")
    assert out == """<a HREF="docs/index.html" TITLE='X' data-a=1 tabindex>Docs</a>"""


def test_set_attribute_targets_the_first_duplicate() -> None:
    """Added: ``set_attribute`` replaces the first match; duplicates survive."""
    out, _ = rewrite('<a href="/docs" data-x="1" href="/other">Docs</a>')
    assert out == '<a href="docs/index.html" data-x="1" href="/other">Docs</a>'


def test_attribute_value_escaping_matches_lol_html() -> None:
    """Added: only ``"`` is escaped in a written attribute value; ``&`` is not."""
    out, _ = rewrite('<img src="/a.png" alt="b">', sink_fn=lambda _u, _k: "a&b\"c.png")
    assert out == '<img src="a&b&quot;c.png" alt="b">'


def test_self_closing_start_tag_gains_a_space_when_rewritten() -> None:
    """Added: lol-html writes ``/>`` with a separating space after attributes."""
    out, _ = rewrite('<svg><image href="a.png"/></svg>')
    assert out == '<svg><image href="assets/a.png" /></svg>'


# ---------------------------------------------------------------------------
# Added: handler dispatch and the element model
# ---------------------------------------------------------------------------


def test_handlers_run_inside_removed_content() -> None:
    """Added: handlers inside removed content still run; only output is dropped.

    lol-html dispatches every matching handler and only suppresses the *output*
    of elements inside removed content, so the sink is still called and counters
    still increment.
    """
    captured: list[str] = []

    def sink_fn(u: urlx.Url, _kind: urlx.Kind) -> str:
        captured.append(str(u))
        return "assets/a.png"

    out, report = rewrite('<template><img src="/img/a.png"><input type="hidden"></template>', sink_fn=sink_fn)
    assert out == ""
    assert report.templates_removed == 1
    assert report.hidden_inputs_removed == 1, "handlers inside removed content still run"
    assert captured == ["https://example.com/img/a.png"], "the sink is still called inside removed content"

    # Document content handlers run there too, even though the comment's output
    # is dropped either way.
    out2, report2 = rewrite("<template><!--[if IE]><p>old</p><![endif]--></template>", sink_fn=sink_fn)
    assert out2 == ""
    assert report2.cond_comments_removed == 1


def test_remove_and_keep_content_keeps_content_verbatim() -> None:
    """Added: unwrapping ``<noscript>`` keeps its raw text untouched."""
    opts = HtmlOptions(keep_noscript=True)
    out, report = rewrite("<noscript>plain &amp; <b>bold</b></noscript>", opts)
    assert out == "plain &amp; <b>bold</b>"
    assert report.noscript_unwrapped == 1
    assert report.noscript_removed == 0


def test_noscript_content_is_not_dispatched_to_handlers() -> None:
    """Added: lol-html lexes ``<noscript>`` as raw text, so nothing inside runs."""
    captured: list[str] = []

    def sink_fn(u: urlx.Url, _kind: urlx.Kind) -> str:
        captured.append(str(u))
        return "assets/a.png"

    out, report = rewrite("<noscript><img src=\"/img/a.png\"></noscript>", HtmlOptions(keep_noscript=True), sink_fn)
    assert out == '<img src="/img/a.png">'
    assert captured == []
    assert report.tracking_pixels_removed == 0

    out2, report2 = rewrite("<noscript><img src=\"/img/a.png\"></noscript>", sink_fn=sink_fn)
    assert out2 == ""
    assert report2.noscript_removed == 1
    assert captured == []


def test_noscript_removed_by_default() -> None:
    """Added: the default path drops the element and its content entirely."""
    out, report = rewrite("<div>a</div><noscript><p>x</p></noscript><div>b</div>")
    assert out == "<div>a</div><div>b</div>"
    assert report.noscript_removed == 1


def test_plaintext_makes_the_rest_of_the_document_opaque() -> None:
    """Added: lol-html's PLAINTEXT state swallows the rest of the input."""
    html = "<div>a</div><plaintext><script>alert(1)</script>"
    out, report = rewrite(html)
    assert out == html
    assert report.scripts_removed == 0


def test_script_content_with_markup_is_not_rewritten() -> None:
    """Added: raw-text content is never dispatched to handlers."""
    captured: list[str] = []

    def sink_fn(u: urlx.Url, _kind: urlx.Kind) -> str:
        captured.append(str(u))
        return "assets/a.png"

    out, report = rewrite('<script>var s = \'<img src="/a.png">\';</script>', sink_fn=sink_fn)
    assert out == ""
    assert report.scripts_removed == 1
    assert captured == []


def test_unclosed_removed_element_drops_the_tail() -> None:
    """Added: content after an unclosed removed element is still suppressed."""
    out, report = rewrite("<div><script>var x = 1;<p>tail</p>")
    assert report.scripts_removed == 1
    assert out == "<div>"


def test_element_stack_pops_to_the_last_matching_element() -> None:
    """Added: ``pop_up_to`` matches the innermost element of that name."""
    out, _ = rewrite("<div><div><img src=\"/a.png\"></div></div>")
    assert out == '<div><div><img src="assets/a.png"></div></div>'


def test_end_tag_without_an_open_element_is_preserved() -> None:
    """Added: an end tag with no matching open element is emitted verbatim."""
    out, _ = rewrite("</div><p>x</p>")
    assert out == "</div><p>x</p>"


def test_stray_start_tag_at_eof_is_preserved() -> None:
    """Added: an unterminated tag at EOF never reaches a handler."""
    out, _ = rewrite("<p>x</p><img src='/a.png'")
    assert out == "<p>x</p><img src='/a.png'"


# ---------------------------------------------------------------------------
# Added: selector subset
# ---------------------------------------------------------------------------


def test_parse_selectors_shapes() -> None:
    """Added: the subset parses into a tag plus attribute predicates."""
    (selector,) = parse_selectors("link[rel*=stylesheet]:not([href])")
    assert selector.tag == "link"
    assert [(p.name, p.op, p.value) for p in selector.preds] == [("rel", "*=", "stylesheet"), ("href", ":not", "")]

    (quoted,) = parse_selectors('meta[http-equiv="refresh"]')
    assert (quoted.tag, [(p.name, p.op, p.value) for p in quoted.preds]) == ("meta", [("http-equiv", "=", "refresh")])

    star = parse_selectors("*")
    assert star[0].tag == "*"
    assert star[0].preds == ()

    many = parse_selectors("a[href], area[href]")
    assert [s.tag for s in many] == ["a", "area"]

    (uppercase,) = parse_selectors("feImage[href]")
    assert uppercase.tag == "feimage", "tag names are matched lowercased"


def test_parse_selectors_rejects_unsupported_syntax() -> None:
    """Added: anything outside the implemented subset fails loudly."""
    for spec in ("div > a", "a:hover", "div.a", "#id", "[href]~[src]"):
        with pytest.raises(ValueError, match="unsupported selector"):
            parse_selectors(spec)


def test_input_type_hidden_matches_case_insensitively() -> None:
    """Added: ``type`` is on the HTML case-insensitive attribute list."""
    _out, report = rewrite('<input TYPE="HIDDEN">')
    assert report.hidden_inputs_removed == 1


def test_svg_namespace_uses_case_sensitive_attribute_values() -> None:
    """Added: outside the HTML namespace attribute values compare exactly."""
    _out, report = rewrite('<svg><link rel="STYLESHEET"></svg>')
    assert report.empty_stylesheet_links_removed == 0, "SVG attribute values compare case-sensitively"

    _out2, report2 = rewrite('<link rel="STYLESHEET">')
    assert report2.empty_stylesheet_links_removed == 1, "HTML attribute values compare case-insensitively"


def test_font_with_a_face_attribute_leaves_foreign_content() -> None:
    """Added: ``<font color|size|face>`` exits foreign content into HTML."""
    _out, report = rewrite('<svg><font color="red"><link rel="STYLESHEET"></font></svg>')
    assert report.empty_stylesheet_links_removed == 1

    _out2, report2 = rewrite('<svg><font><link rel="STYLESHEET"></font></svg>')
    assert report2.empty_stylesheet_links_removed == 0


def test_svg_self_closing_child_stays_in_svg() -> None:
    """Added: a self-closing foreign element has no content and no children."""
    out, _ = rewrite('<svg><image href="a.png"/><image href="b.png"></image></svg>')
    assert out == '<svg><image href="assets/a.png" /><image href="assets/b.png"></image></svg>'


def test_integration_point_enters_html() -> None:
    """Added: ``<title>`` inside SVG is an HTML integration point."""
    _out, report = rewrite('<svg><title><link rel="STYLESHEET"></title></svg>')
    assert report.empty_stylesheet_links_removed == 1

    # Closing it returns to SVG, where values compare case-sensitively again.
    _out2, report2 = rewrite('<svg><title></title><link rel="STYLESHEET"></svg>')
    assert report2.empty_stylesheet_links_removed == 0


def test_annotation_xml_encoding_enters_html() -> None:
    """Added: MathML ``<annotation-xml encoding=text/html>`` enters HTML."""
    _out, report = rewrite('<math><annotation-xml encoding="text/html"><link rel="STYLESHEET"></annotation-xml></math>')
    assert report.empty_stylesheet_links_removed == 1

    _out2, report2 = rewrite('<math><annotation-xml encoding="nope/html"><link rel="STYLESHEET"></annotation-xml></math>')
    assert report2.empty_stylesheet_links_removed == 0


def test_foreign_content_exit_tag_returns_to_html() -> None:
    """Added: ``causes_foreign_content_exit`` tags leave foreign content."""
    _out, report = rewrite('<svg><div><link rel="STYLESHEET"></div></svg>')
    assert report.empty_stylesheet_links_removed == 1


def test_rcdata_tags_are_markup_in_foreign_content() -> None:
    """Added: the text-type adjustment only applies in the HTML namespace."""
    # ``<title>`` in HTML content is RCDATA: nothing inside is dispatched.
    out, _ = rewrite('<title><img src="/a.png"></title>')
    assert out == '<title><img src="/a.png"></title>'

    # The same markup under ``<svg>`` is ordinary markup, because the SVG
    # ``<title>`` integration point never switched the tokenizer to RCDATA.
    out2, _ = rewrite('<svg><title><img src="/a.png"></title></svg>')
    assert out2 == '<svg><title><img src="assets/a.png"></title></svg>'


def test_noscript_content_is_markup_in_foreign_content() -> None:
    """Added: a foreign ``<noscript>`` is not raw text, so its content runs."""
    calls: list[str] = []

    def sink_fn(u: urlx.Url, _kind: urlx.Kind) -> str:
        calls.append(str(u))
        return "assets/a.png"

    out, report = rewrite('<svg><noscript><img src="/a.png"></noscript></svg>', sink_fn=sink_fn)
    assert out == "<svg></svg>"
    assert report.noscript_removed == 1
    assert calls == ["https://example.com/a.png"], "the img inside ran before the content was dropped"

    calls.clear()
    _out2, report2 = rewrite("<noscript><img src=\"/a.png\"></noscript>", sink_fn=sink_fn)
    assert report2.noscript_removed == 1
    assert calls == [], "in HTML the noscript content is raw text"


def test_cdata_section_only_in_foreign_content() -> None:
    """Added: lol-html's ``SetAllowCdata`` — ``<![CDATA[`` only opens a section
    while a foreign namespace is current."""
    out, _ = rewrite('<svg><![CDATA[a > <img src="/x.png">]]></svg>')
    assert out == '<svg><![CDATA[a > <img src="/x.png">]]></svg>'

    # In HTML content it is a bogus comment ending at the first ``>``, so what
    # follows is markup again.
    out2, _ = rewrite('<div><![CDATA[a > <img src="/x.png">]]></div>')
    assert out2 == '<div><![CDATA[a > <img src="assets/x.png">]]></div>'


def test_self_closing_svg_is_still_pushed() -> None:
    """Added: the stack directive uses the namespace from *before* the token, and
    ``svg`` is not a void element there, so ``<svg/>`` opens an element."""
    out, report = rewrite("<svg/><template><p>gone</p></template></svg><p>kept</p>")
    assert out == "<svg/></svg><p>kept</p>"
    assert report.templates_removed == 1


def test_svg_reference_fragment_is_left_alone() -> None:
    """Added: ``<use href="#icon">`` is a local fragment, not a reference.

    A fragment on a real reference is dropped, exactly as ``urlx::canonical``
    does before the sink sees the URL.
    """
    out, _ = rewrite('<svg><use href="#icon"></use><use href="/sprite.svg#a"></use></svg>')
    assert out == '<svg><use href="#icon"></use><use href="assets/sprite.svg"></use></svg>'


# ---------------------------------------------------------------------------
# Added: the URL handlers
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("html", "expected"),
    [
        ('<iframe src="/frame.html"></iframe>', '<iframe src="frame.html/index.html"></iframe>'),
        ('<source src="/media/a.mp4">', '<source src="assets/media/a.mp4">'),
        ('<video src="/media/a.mp4" poster="/media/p.png"></video>',
         '<video src="assets/media/a.mp4" poster="assets/media/p.png"></video>'),
        ('<audio src="/media/a.mp3"></audio>', '<audio src="assets/media/a.mp3"></audio>'),
        ('<track src="/media/a.vtt">', '<track src="assets/media/a.vtt">'),
        ('<embed src="/media/a.swf">', '<embed src="assets/media/a.swf">'),
        ('<object data="/media/a.pdf"></object>', '<object data="assets/media/a.pdf"></object>'),
    ],
)
def test_url_attribute_handlers(html: str, expected: str) -> None:
    """Added: the media/embed/frame handlers the Rust tests never exercise."""
    out, _ = rewrite(html)
    assert out == expected


def test_style_attribute_css_is_rewritten() -> None:
    """Added: inline ``style`` goes through the same CSS rewriter."""
    out, _ = rewrite('<div style="background: url(/img/a.png); color: red">x</div>')
    assert out == '<div style="background: url(&quot;assets/img/a.png&quot;); color: red">x</div>'


def test_lazy_load_attributes_are_promoted() -> None:
    """Added: ``data-src``/``data-srcset`` are promoted and then removed."""
    out, _ = rewrite('<img data-src="/img/a.png" data-srcset="/img/b.png 2x">')
    assert out == '<img src="assets/img/a.png" srcset="assets/img/b.png 2x">'


def test_img_srcset_highest_resolution_entry_wins() -> None:
    """Added: the retained entry is the highest ``w``, later wins ties."""
    out, _ = rewrite('<img srcset="/img/a.jpg 480w, /img/b.jpg 1024w, /img/c.jpg 1024w">')
    assert out == '<img srcset="assets/img/c.jpg 1024w">'


def test_rewrite_srcset_urls_keeps_unresolved_entries() -> None:
    """Added: a candidate the callback cannot resolve keeps its original text."""
    out = rewrite_srcset_urls("a.jpg 1x, data:image/png;base64,AA 2x", lambda reference: None)
    assert out == "a.jpg 1x, data:image/png;base64,AA 2x"


def test_highest_resolution_srcset_entry_last_maximum_wins() -> None:
    """Added: Rust's ``max_by_key`` returns the last of equal maximums."""
    assert highest_resolution_srcset_entry(["a.jpg 1x", "b.jpg 1x"]) == "b.jpg 1x"
    assert highest_resolution_srcset_entry(["a.jpg 2x", "b.jpg 1x"]) == "a.jpg 2x"
    assert highest_resolution_srcset_entry([]) is None


def test_normalize_html_url_decodes_amp_and_rejects_unusable() -> None:
    """Added: entity decoding, and ``None`` where the Rust pass gets an ``Err``."""
    decoded = normalize_html_url(base(), "/p?a=1&amp;b=2", True, True)
    assert decoded is not None
    assert decoded.query == "a=1&b=2"
    assert normalize_html_url(base(), "javascript:void(0)", True, True) is None
    assert normalize_html_url(base(), "#frag", True, True) is None


def test_decode_html_entities() -> None:
    """Added: the four ``&`` spellings, and nothing else."""
    assert decode_html_entities("a&amp;b") == "a&b"
    assert decode_html_entities("a&AMP;b") == "a&b"
    assert decode_html_entities("a&#38;b") == "a&b"
    assert decode_html_entities("a&#x26;b") == "a&b"
    assert decode_html_entities("a&#X26;b") == "a&b"
    assert decode_html_entities("a&amp;amp;b") == "a&amp;b"
    assert decode_html_entities("a&nbsp;b") == "a&nbsp;b"


def test_link_rel_downloadable() -> None:
    """Added: only the downloadable rel tokens count."""
    assert link_rel_downloadable("stylesheet")
    assert link_rel_downloadable("alternate STYLESHEET")
    assert link_rel_downloadable("apple-touch-icon-precomposed")
    assert link_rel_downloadable("mask-icon")
    assert link_rel_downloadable("manifest")
    assert not link_rel_downloadable("iconic")
    assert not link_rel_downloadable("preloads")
    assert not link_rel_downloadable("")


def test_link_is_script_preload() -> None:
    """Added: only preload/prefetch hints with a script-ish ``as``."""
    assert link_is_script_preload("preload", "script")
    assert link_is_script_preload("prefetch", "MODULE")
    assert not link_is_script_preload("preload", "style")
    assert not link_is_script_preload("preload", None)
    assert not link_is_script_preload("stylesheet", "script")


def test_is_protected_ui() -> None:
    """Added: captured UI keeps its hidden state."""
    assert is_protected_ui(element('<div id="cookie-banner" style="display:none">'))
    assert is_protected_ui(element('<div class="Modal__root" style="display:none">'))
    assert is_protected_ui(element('<div role="dialog" style="display:none">'))
    assert not is_protected_ui(element('<div class="content" style="display:none">'))


def test_is_loading_ui() -> None:
    """Added: loading placeholders are not treated as hidden content."""
    assert is_loading_ui(element('<div class="skeleton-row">'))
    assert is_loading_ui(element('<div id="spinner">'))
    assert is_loading_ui(element('<div aria-busy="true">'))
    assert not is_loading_ui(element('<div class="content">'))


def test_is_tracking_pixel_el() -> None:
    """Added: the tracking-pixel predicates, including the src host rule."""
    assert is_tracking_pixel_el(element('<img width="1" height="1">'))
    assert is_tracking_pixel_el(element("<img hidden>"))
    assert is_tracking_pixel_el(element('<img aria-hidden="true">'))
    assert is_tracking_pixel_el(element('<img id="wpstats">'))
    assert is_tracking_pixel_el(element('<img src="https://pixel.wp.com/g.gif">'))
    assert not is_tracking_pixel_el(element('<img src="/logo.png" width="200" height="100">'))
    assert not is_tracking_pixel_el(element('<img src="not a url">'))


def test_is_conditional_comment() -> None:
    """Added: downlevel-hidden conditional comments are the removable ones."""
    assert is_conditional_comment("[if IE]>x<![endif]")
    assert is_conditional_comment("[endif]")
    assert is_conditional_comment("<![endif]")
    assert not is_conditional_comment(" a normal comment ")
    assert not is_conditional_comment("")


def test_event_and_js_url_attr_lists_match_the_rust_order() -> None:
    """Added: the attribute lists are lifted from the Rust source in order."""
    assert EVENT_ATTRS[0] == "onclick"
    assert EVENT_ATTRS[-1] == "ondrop"
    assert len(EVENT_ATTRS) == 62
    assert JS_URL_ATTRS == ("href", "src", "action", "formaction", "poster", "data", "background", "xlink:href")


# ---------------------------------------------------------------------------
# Added: report and option behaviour
# ---------------------------------------------------------------------------


def test_conditional_comments_removed() -> None:
    """Added: conditional comments go, ordinary comments stay."""
    out, report = rewrite("<!--[if IE]><p>old</p><![endif]--><div>a</div><!-- keep -->")
    assert out == "<div>a</div><!-- keep -->"
    assert report.cond_comments_removed == 1


def test_meta_refresh_removed_by_default() -> None:
    """Added: refresh redirects are dropped unless asked for."""
    out, report = rewrite('<meta http-equiv="refresh" content="0; url=/next">')
    assert out == ""
    assert report.meta_refresh_removed == 1


def test_meta_refresh_kept_without_javascript() -> None:
    """Added: ``keep_meta_refresh`` keeps a plain refresh but never a ``javascript:`` one."""
    opts = HtmlOptions(keep_meta_refresh=True)
    out, report = rewrite('<meta http-equiv="refresh" content="5">', opts)
    assert out == '<meta http-equiv="refresh" content="5">'
    assert report.meta_refresh_removed == 0

    out2, report2 = rewrite('<meta http-equiv="refresh" content="0; url=javascript:alert(1)">', opts)
    assert out2 == ""
    assert report2.meta_refresh_removed == 1


def test_base_removed() -> None:
    """Added: ``<base>`` is dropped so relative URLs stay page-relative."""
    out, report = rewrite('<html><head><base href="https://other.example/"></head><body></body></html>')
    assert "<base" not in out
    assert report.base_removed == 1


def test_computed_hidden_and_overlay_removed() -> None:
    """Added: the pre-capture markers are honoured, and both are countable."""
    out, report = rewrite('<div data-grab-hidden>x</div><div data-grab-overlay>y</div><p>z</p>')
    assert out == "<p>z</p>"
    assert report.computed_hidden_removed == 1
    assert report.overlays_removed == 1


def test_computed_hidden_preserved_on_request() -> None:
    """Added: ``preserve_hidden_states`` also protects the pre-capture marks."""
    opts = HtmlOptions(preserve_hidden_states=True)
    out, report = rewrite('<div data-grab-hidden>x</div>', opts)
    assert out == '<div data-grab-hidden>x</div>'
    assert report.computed_hidden_removed == 0
    assert report.hidden_elements_removed == 0


def test_ping_and_attributionsrc_are_stripped() -> None:
    """Added: beacon attributes are dropped from every element."""
    out, _ = rewrite('<a href="/docs" ping="/track" attributionsrc>Docs</a>')
    assert out == '<a href="docs/index.html">Docs</a>'


def test_ping_stripped_from_a_removed_element_too() -> None:
    """Added: the catch-all runs even for elements other handlers remove."""
    out, _ = rewrite('<template ping="/track">x</template>')
    assert out == ""


def test_javascript_urls_removed_from_non_href_attributes() -> None:
    """Added: only ``href`` is neutralized to ``#``; the rest are dropped."""
    out, report = rewrite('<img src="javascript:alert(1)" alt="x"><form action="javascript:go()"></form>')
    assert report.js_urls_neutralized == 2
    assert out == '<img alt="x"><form></form>'


def test_banner_is_prepended_after_the_html_start_tag() -> None:
    """Added: the banner is an HTML comment right after ``<html>``."""
    opts = HtmlOptions(banner="archived 2026-09-18")
    out, report = rewrite('<html lang="en"><body></body></html>', opts)
    assert out == '<html lang="en"><!-- archived 2026-09-18 --><body></body></html>'
    assert report.banner_added


def test_no_banner_handler_when_banner_is_empty() -> None:
    """Added: an empty banner registers no handler at all."""
    out, report = rewrite("<html><body></body></html>")
    assert out == "<html><body></body></html>"
    assert not report.banner_added


def test_head_charset_is_prepended_to_every_head() -> None:
    """Added: the charset meta goes right after each ``<head>`` start tag."""
    out, report = rewrite("<head><title>a</title></head><head></head>")
    assert out == '<head><meta charset="utf-8"><title>a</title></head><head><meta charset="utf-8"></head>'
    assert report.charset_added


def test_html_style_is_removed_when_nothing_legitimate_remains() -> None:
    """Added: ``strip_viewport_styles`` empties the attribute, so it is removed."""
    out, _ = rewrite('<html style="transform: scale3d(1, 1, 1)"><body></body></html>')
    assert out == "<html><body></body></html>"


def test_style_blocks_and_map_style_blocks() -> None:
    """Added: the ``<style>`` post-pass used by both the pass and the finalizer."""
    calls: list[str] = []

    def mapper(inner: str) -> str:
        calls.append(inner)
        return "REWRITTEN"

    out = map_style_blocks('<style media="screen">a{}</style><style>b{}</style><link rel=stylesheet>', mapper)
    assert out == '<style media="screen">REWRITTEN</style><style>REWRITTEN</style><link rel=stylesheet>'
    assert calls == ["a{}", "b{}"]


def test_rewrite_style_blocks_rewrites_urls_only_inside_style() -> None:
    """Added: a ``url()`` in body text or an attribute is left alone."""
    out = rewrite_style_blocks(
        '<style>a { background: url(/img/a.png) }</style><p>url(/img/a.png)</p>',
        base(),
        sink,
        True,
        True,
    )
    assert out == '<style>a { background: url("assets/img/a.png") }</style><p>url(/img/a.png)</p>'


def test_report_defaults_are_zero() -> None:
    """Added: a pass over trivial markup reports nothing."""
    _out, report = rewrite("<div><p>plain</p></div>")
    assert report == HtmlReport()


@pytest.mark.parametrize("attributes", [
    'srcdoc="&lt;script&gt;parent.marker=1&lt;/script&gt;"',
    "SRCDOC='<script>parent.marker=1</script>'",
    'srcdoc="one" SRCDOC="two"',
    'srcdoc="&lt;iframe srcdoc=&quot;payload&quot;&gt;"',
])
def test_iframe_srcdoc_is_removed_and_src_is_rewritten(attributes):
    output, _ = rewrite(f'<iframe {attributes} src="/frame.html"></iframe>')
    assert "srcdoc" not in output.lower()
    assert "parent.marker" not in output
    assert 'src="' in output


@pytest.mark.asyncio
@pytest.mark.skipif(not os.environ.get("SHADOWDRIVER_CHROMIUM_BINARY"), reason="requires local Chromium")
async def test_sanitized_srcdoc_cannot_execute_in_browser(tmp_path):
    from urllib.parse import quote
    import shadowdriver
    output, _ = rewrite('<iframe srcdoc="&lt;script&gt;parent.marker=1&lt;/script&gt;"></iframe>')
    browser, tab = await shadowdriver.ensure_browser(profile_dir=tmp_path / "profile", persistent=False)
    try:
        await tab.navigate("data:text/html," + quote(output), wait="complete")
        assert await tab.evaluate("window.marker === undefined") is True
        assert await tab.evaluate("document.querySelector('iframe').hasAttribute('srcdoc')") is False
    finally:
        await browser.close(terminate=True)


def test_custom_property_urls_in_style_blocks_and_attributes_are_anchored() -> None:
    from grab.asset.html import anchor_custom_property_urls

    page = (
        '<style>:root { --arrow: url("../../_grab/ex.com/a.png") }</style>'
        '<div style="--bg: url(&quot;../img/b.png&quot;); color: red">x</div>'
        '<p>--not: url(css.png)</p>'
    )
    assert anchor_custom_property_urls(page, "pages/press") == (
        '<style>:root { --arrow: url("/_grab/ex.com/a.png") }</style>'
        '<div style="--bg: url(&quot;/pages/img/b.png&quot;); color: red">x</div>'
        '<p>--not: url(css.png)</p>'
    )
