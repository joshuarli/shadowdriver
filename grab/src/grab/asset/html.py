"""Single-pass HTML rewriting and sanitization, ported from ``src/asset/html.rs``.

The Rust pass is built on lol-html, a streaming rewriter that emits untouched
source bytes verbatim and re-serializes only the start tags a handler mutates.
This port keeps that contract on top of :class:`html.parser.HTMLParser`
(``convert_charrefs=False``): every token is emitted from a slice of the
original document, so untouched markup stays byte-for-byte identical and only
the targeted attributes change. The re-serialization rules for a mutated start
tag match lol_html 3.0.0 exactly: attributes are separated by one space, a
modified attribute is written ``name="value"`` with only ``"`` escaped (``&`` is
not), unmodified attributes keep their original source text including quoting and
case, the tag name keeps its source case, duplicate attributes survive, and end
tags are always emitted verbatim.

The handler set, its registration order, the sink contract, the report counters
and the helper functions all mirror ``src/asset/html.rs``; the Rust ``mod tests``
are the specification and every case is reproduced in ``tests/test_html.py``.

Behaviors that are easy to get wrong, all pinned against lol_html 3.0.0:

* Handlers run in registration order against the attributes the element was
  parsed with, and every matching handler runs even when an earlier one removed
  the element (``test_empty_stylesheet_link_removed`` depends on it).
* Handlers also run for elements *inside* removed content: the sink is still
  called and counters still increment, only their output is dropped. Dropping is
  a counter over removed content-capable elements
  (``matched_elements_with_removed_content``).
* ``remove()`` on a content-capable element drops the element, its content and
  its end tag, and clears content queued by ``prepend``. ``before()`` and
  ``after()`` content survive removal, which is how canvas rasterization and the
  ``accept_exts`` comment-out work. ``remove()`` on a void element (``<img>``)
  drops only the start tag.
* The element namespace is assigned after the foreign-content feedback, so
  ``<svg><div>`` gives the ``div`` the HTML namespace and with it the HTML
  case-insensitive attribute-matching rules.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field
from html.parser import HTMLParser
from typing import TYPE_CHECKING

from grab import urlx, whitespace
from grab.asset.css import rewrite_css

if TYPE_CHECKING:
    from collections.abc import Callable, Iterable, Sequence

    from grab.asset import RefSink

__all__ = [
    "EVENT_ATTRS",
    "JS_URL_ATTRS",
    "STYLE_RE",
    "AttributeSpan",
    "HtmlOptions",
    "HtmlReport",
    "decode_html_entities",
    "descriptor_pat",
    "ends_with_descriptor",
    "escape_double_quotes_only",
    "highest_resolution_srcset_entry",
    "is_conditional_comment",
    "is_hiding_style",
    "is_loading_ui",
    "is_non_screen_media",
    "is_protected_ui",
    "is_tracking_pixel_el",
    "link_is_script_preload",
    "link_rel_downloadable",
    "map_style_blocks",
    "merge_srcset_entries",
    "normalize_html_url",
    "parse_selectors",
    "rewrite_html",
    "rewrite_srcset_urls",
    "rewrite_style_blocks",
    "scan_tag_attributes",
    "starts_new_entry",
    "strip_viewport_styles",
]

#: ``<style>...</style>`` blocks: lazy match with dot-matches-newline.
STYLE_RE = re.compile(r"(?s)<style[^>]*>(.*?)</style\s*>")

#: Well-known inline event-handler attributes; sanitization also removes other
#: ``on*`` names so the list stays useful as a reference, not an allowlist.
EVENT_ATTRS: tuple[str, ...] = (
    "onclick",
    "ondblclick",
    "onmousedown",
    "onmouseup",
    "onmouseover",
    "onmousemove",
    "onmouseout",
    "onkeypress",
    "onkeydown",
    "onkeyup",
    "onload",
    "onerror",
    "onsubmit",
    "onchange",
    "onfocus",
    "onblur",
    "onresize",
    "onscroll",
    "onunload",
    "onabort",
    "oncanplay",
    "oncanplaythrough",
    "ondurationchange",
    "onemptied",
    "onended",
    "oninput",
    "oninvalid",
    "onpause",
    "onplay",
    "onplaying",
    "onprogress",
    "onratechange",
    "onreset",
    "onseeked",
    "onseeking",
    "onselect",
    "onshow",
    "onstalled",
    "onsuspend",
    "ontimeupdate",
    "onvolumechange",
    "onwaiting",
    "oncopy",
    "oncut",
    "onpaste",
    "oncontextmenu",
    "ontouchstart",
    "ontouchend",
    "ontouchmove",
    "ontouchcancel",
    "onwheel",
    "onanimationend",
    "onanimationiteration",
    "onanimationstart",
    "ontransitionend",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
)

#: Attributes that may carry ``javascript:`` URLs.
JS_URL_ATTRS: tuple[str, ...] = (
    "href",
    "src",
    "action",
    "formaction",
    "poster",
    "data",
    "background",
    "xlink:href",
)

#: Void elements in the HTML namespace: lol-html's selector VM never pushes these
#: on the open-element stack and never emits a synthetic end tag for them.
VOID_ELEMENTS: frozenset[str] = frozenset(
    {
        "area",
        "base",
        "basefont",
        "bgsound",
        "br",
        "col",
        "embed",
        "hr",
        "img",
        "input",
        "keygen",
        "link",
        "meta",
        "param",
        "source",
        "track",
        "wbr",
    }
)

#: lol-html switches to the PLAINTEXT lexer state here: everything after the tag
#: is text to the end of the document.
_PLAINTEXT_TAG = "plaintext"

#: lol-html's ``RawText`` set is script/style/iframe/xmp/noembed/noframes/
#: noscript. :class:`html.parser.HTMLParser` already treats everything but
#: ``noscript`` as raw text, so ``noscript`` is the one element whose content this
#: port replays verbatim instead of parsing: nothing inside is dispatched to
#: handlers and nothing inside reaches the sink.
_OPAQUE_CONTENT_TAGS: frozenset[str] = frozenset({"noscript"})

#: Attribute names whose values selectors compare ASCII case-insensitively in an
#: HTML document (the HTML spec's case-insensitive attribute list, implemented by
#: lol-html's selector VM). ``input[type=HIDDEN]`` matching ``input[type=hidden]``
#: relies on this.
_CASE_INSENSITIVE_ATTRS: frozenset[str] = frozenset(
    {
        "accept",
        "accept-charset",
        "align",
        "alink",
        "axis",
        "bgcolor",
        "charset",
        "checked",
        "clear",
        "codetype",
        "color",
        "compact",
        "declare",
        "defer",
        "dir",
        "direction",
        "disabled",
        "enctype",
        "face",
        "frame",
        "hreflang",
        "http-equiv",
        "lang",
        "language",
        "link",
        "media",
        "method",
        "multiple",
        "nohref",
        "noresize",
        "noshade",
        "nowrap",
        "readonly",
        "rel",
        "rev",
        "rules",
        "scope",
        "scrolling",
        "selected",
        "shape",
        "target",
        "text",
        "type",
        "valign",
        "valuetype",
        "vlink",
    }
)

#: Namespaces tracked by lol-html's tree builder simulator.
_NS_HTML = "html"
_NS_SVG = "svg"
_NS_MATHML = "mathml"

#: ``causes_foreign_content_exit``: start tags that pop back out of foreign content.
_FOREIGN_CONTENT_EXIT_TAGS: frozenset[str] = frozenset(
    {
        "b",
        "big",
        "blockquote",
        "body",
        "br",
        "center",
        "code",
        "dd",
        "div",
        "dl",
        "dt",
        "em",
        "embed",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "head",
        "hr",
        "i",
        "img",
        "li",
        "listing",
        "menu",
        "meta",
        "nobr",
        "ol",
        "p",
        "pre",
        "ruby",
        "s",
        "small",
        "span",
        "strong",
        "strike",
        "sub",
        "sup",
        "table",
        "tt",
        "u",
        "ul",
        "var",
    }
)

#: ``is_text_integration_point_in_math_ml``.
_MATHML_INTEGRATION_POINTS: frozenset[str] = frozenset({"mi", "mo", "mn", "ms", "mtext"})

#: ``is_html_integration_point_in_svg`` (tag names are matched lowercased).
_SVG_INTEGRATION_POINTS: frozenset[str] = frozenset({"desc", "title", "foreignobject"})


@dataclass(slots=True)
class HtmlOptions:
    """Options for the HTML pass, mirroring ``HtmlOptions`` in ``src/asset/html.rs``."""

    keep_noscript: bool = False
    preserve_hidden_states: bool = False
    keep_meta_refresh: bool = False
    respect_meta_robots: bool = False
    banner: str = ""
    accept_exts: frozenset[str] = frozenset()
    canvas_data_uris: tuple[str, ...] = ()


@dataclass(slots=True)
class HtmlReport:
    """Report of what the HTML pass removed or changed."""

    scripts_removed: int = 0
    handlers_removed: int = 0
    noscript_removed: int = 0
    noscript_unwrapped: int = 0
    js_urls_neutralized: int = 0
    meta_refresh_removed: int = 0
    dead_links_removed: int = 0
    cond_comments_removed: int = 0
    tracking_pixels_removed: int = 0
    shopify_checkout_web_removed: int = 0
    hidden_inputs_removed: int = 0
    computed_hidden_removed: int = 0
    overlays_removed: int = 0
    hidden_elements_removed: int = 0
    alt_media_removed: int = 0
    canvases_rasterized: int = 0
    empty_stylesheet_links_removed: int = 0
    templates_removed: int = 0
    base_removed: int = 0
    meta_robots_nofollow: bool = False
    charset_added: bool = False
    banner_added: bool = False


def rewrite_html(
    html: str,
    base: urlx.Url,
    sink: RefSink,
    opts: HtmlOptions,
    sort_query: bool,
    strip_www: bool,
) -> tuple[str, HtmlReport]:
    """Rewrite and sanitize HTML in a single pass.

    Returns the rewritten HTML and a report of what was changed. The Rust pass
    returns ``Result<.., String>`` because lol-html can fail internally; the
    streaming rewriter used here cannot fail, so there is no error path.
    """
    output, report = _streaming_pass(html, base, sink, opts, sort_query, strip_www)

    # Post-pass: rewrite CSS url() in <style> elements. lol-html exposes
    # attribute reads/writes but not element text, so the Rust pass runs the same
    # regex post-pass over its own output.
    output = rewrite_style_blocks(output, base, sink, sort_query, strip_www)

    return output, report


def _streaming_pass(
    html: str,
    base: urlx.Url,
    sink: RefSink,
    opts: HtmlOptions,
    sort_query: bool,
    strip_www: bool,
) -> tuple[str, HtmlReport]:
    """Run the element and document handlers once over ``html``."""
    rewriter = _HtmlRewriter(html, base, sink, opts, sort_query, strip_www)
    rewriter.feed(html)
    rewriter.close()
    return rewriter.finish(), rewriter.report


def rewrite_style_blocks(
    html: str,
    base: urlx.Url,
    sink: RefSink,
    sort_query: bool,
    strip_www: bool,
) -> str:
    """Rewrite CSS url() references inside ``<style>`` blocks."""

    def rewrite(inner: str) -> str:
        return rewrite_css(inner.encode("utf-8"), base, sink, sort_query, strip_www).decode(
            "utf-8", errors="replace"
        )

    return map_style_blocks(html, rewrite)


_STYLE_ATTRIBUTE_RE = re.compile(r'(\sstyle=")([^"]*)(")', re.IGNORECASE)


def anchor_custom_property_urls(html: str, from_dir: str) -> str:
    """Apply :func:`grab.asset.css.anchor_custom_property_urls` to a page.

    Covers ``<style>`` blocks and the double-quoted ``style`` attributes the
    rewriter serializes, whose only escaped character is ``"``.
    """
    from grab.asset.css import anchor_custom_property_urls as anchor_css

    html = map_style_blocks(html, lambda inner: anchor_css(inner, from_dir))

    def replace(match: re.Match[str]) -> str:
        value = match.group(2).replace("&quot;", '"')
        anchored = anchor_css(value, from_dir)
        if anchored == value:
            return match.group(0)
        return f"{match.group(1)}{escape_double_quotes_only(anchored)}{match.group(3)}"

    return _STYLE_ATTRIBUTE_RE.sub(replace, html)


def map_style_blocks(html: str, map: Callable[[str], str], /) -> str:  # noqa: A002 — the Rust name; see src/asset/html.rs map_style_blocks()
    """Apply a narrow transform to the CSS content of every ``<style>`` block.

    The finalizer uses this same post-pass rather than inventing a second HTML
    text-block parser. The opening tag is reproduced verbatim up to and including
    its first ``>`` and the closing tag is normalized to ``</style>``.
    """

    def replace(match: re.Match[str]) -> str:
        full = match.group(0)
        new_inner = map(match.group(1))
        split = full.find(">")
        if split < 0:
            return full
        return f"{full[: split + 1]}{new_inner}</style>"

    return STYLE_RE.sub(replace, html)


# ---------------------------------------------------------------------------
# Element model
# ---------------------------------------------------------------------------


@dataclass(slots=True)
class _Attr:
    """One attribute of a start tag, in source order.

    ``name`` is lowercased for matching and ``name_raw`` keeps the source
    spelling, which is what a mutated attribute is re-serialized with. ``raw`` is
    the attribute's original source text, which is what an unmutated attribute in
    an otherwise mutated tag is re-serialized with.
    """

    name: str
    name_raw: str
    value: str
    raw: str
    mutable: bool = False
    removed: bool = False


@dataclass(slots=True)
class _Element:
    """An open element, mirroring the state lol-html exposes to a handler."""

    name: str
    name_raw: str
    attrs: list[_Attr]
    self_closing: bool
    can_have_content: bool
    ns: str
    start: int
    end: int
    removed: bool = False
    keep_content: bool = False
    mutated: bool = False
    # lol-html's start tag ``content_before`` / ``content_after`` and the end
    # tag's ``content_after``. The fields are named for their insertion point
    # because ``before()``/``after()``/``prepend()`` are the element's methods.
    before_chunks: list[str] = field(default_factory=list)
    after_chunks: list[str] = field(default_factory=list)
    prepend_chunks: list[str] = field(default_factory=list)

    def tag_name(self) -> str:
        """The tag name, always ASCII lowercased."""
        return self.name

    def get_attribute(self, name: str) -> str | None:
        """The value of the first attribute named ``name`` (case-insensitive).

        The value keeps any HTML entities, exactly as lol-html reports it.
        """
        lowered = name.lower()
        for attr in self.attrs:
            if not attr.removed and attr.name == lowered:
                return attr.value
        return None

    def has_attribute(self, name: str) -> bool:
        """Whether an attribute named ``name`` is present (case-insensitive)."""
        return self.get_attribute(name) is not None

    def set_attribute(self, name: str, value: str) -> None:
        """Set ``name`` to ``value``, adding the attribute when it is absent.

        An existing attribute keeps its source spelling; a new one is named with
        the lowercased ``name``. ``"`` is escaped as ``&quot;``, ``&`` is not.
        """
        lowered = name.lower()
        for attr in self.attrs:
            if not attr.removed and attr.name == lowered:
                attr.value = value
                attr.mutable = True
                self.mutated = True
                return
        self.attrs.append(_Attr(name=lowered, name_raw=lowered, value=value, raw="", mutable=True))
        self.mutated = True

    def remove_attribute(self, name: str) -> None:
        """Remove every attribute named ``name`` (case-insensitive)."""
        lowered = name.lower()
        found = False
        for attr in self.attrs:
            if not attr.removed and attr.name == lowered:
                attr.removed = True
                found = True
        if found:
            self.mutated = True

    def before(self, content: str) -> None:
        """Insert HTML content before the element. Survives :meth:`remove`."""
        self.before_chunks.append(content)

    def after(self, content: str) -> None:
        """Insert HTML content after the element. Survives :meth:`remove`.

        For a void element the content lands right after the start tag; otherwise
        it lands after the element's end tag. Consequent calls prepend, so the
        last call ends up first.
        """
        self.after_chunks.insert(0, content)

    def prepend(self, content: str) -> None:
        """Insert HTML content right after the element's start tag."""
        if not self.can_have_content:
            return
        self.prepend_chunks.insert(0, content)
        self.self_closing = False

    def remove(self) -> None:
        """Remove the element and, when it can have content, its inner content."""
        self.removed = True
        self.prepend_chunks.clear()

    def remove_and_keep_content(self) -> None:
        """Remove the element's start and end tags but keep its content."""
        self.removed = True
        self.keep_content = True


def escape_double_quotes_only(value: str) -> str:
    """``escape_double_quotes_only``: ``"`` becomes ``&quot;`` and nothing else."""
    return value.replace('"', "&quot;")


# ---------------------------------------------------------------------------
# Start tag parsing and serialization
# ---------------------------------------------------------------------------

_TAG_NAME_STOP = " \t\n\r\f/>"
_ATTR_NAME_STOP = " \t\n\r\f/>="
_SPACE = " \t\n\r\f"


def _parse_start_tag(raw: str, fallback_name: str, fallback_self_closing: bool) -> tuple[str, str, list[_Attr], bool]:
    """Split a raw start tag into ``(name, name_raw, attributes, self_closing)``.

    The scan follows the HTML tokenizer: the name ends at whitespace, ``/`` or
    ``>``; a ``/`` immediately before ``>`` is the self-closing flag and any other
    solidus is a stray character inside the tag. Duplicate attributes are kept, as
    lol-html keeps them. Attribute values lose their quotes but keep entities,
    which is what ``Element::get_attribute`` reports.
    """
    if not raw.startswith("<"):
        return fallback_name, fallback_name, [], fallback_self_closing

    length = len(raw)
    index = 1
    while index < length and raw[index] not in _TAG_NAME_STOP:
        index += 1
    name_raw = raw[1:index]
    if name_raw == "":
        return fallback_name, fallback_name, [], fallback_self_closing

    attrs: list[_Attr] = []
    self_closing = False
    while index < length:
        while index < length and raw[index] in _SPACE:
            index += 1
        if index >= length or raw[index] == ">":
            break
        if raw[index] == "/":
            if raw[index + 1 : index + 2] == ">":
                self_closing = True
                break
            index += 1
            continue

        attr_start = index
        while index < length and raw[index] not in _ATTR_NAME_STOP:
            index += 1
        attr_name = raw[attr_start:index]

        probe = index
        while probe < length and raw[probe] in _SPACE:
            probe += 1
        if probe < length and raw[probe] == "=":
            probe += 1
            while probe < length and raw[probe] in _SPACE:
                probe += 1
            if probe < length and raw[probe] in "\"'":
                quote = raw[probe]
                close = raw.find(quote, probe + 1)
                if close < 0:
                    close = length
                value = raw[probe + 1 : close]
                index = close + 1
            else:
                value_start = probe
                while probe < length and raw[probe] not in _SPACE and raw[probe] != ">":
                    probe += 1
                value = raw[value_start:probe]
                index = probe
        else:
            value = ""

        attrs.append(_Attr(name=attr_name.lower(), name_raw=attr_name, value=value, raw=raw[attr_start:index]))

    return name_raw.lower(), name_raw, attrs, self_closing


@dataclass(frozen=True, slots=True)
class AttributeSpan:
    """Where one attribute sits inside its start tag.

    ``value_start`` is ``None`` for a valueless attribute (``<a download>``);
    ``quote`` is the attribute's own quote character, or ``""`` when it was
    unquoted. The offsets index the tag's source text, which is what makes the
    value recoverable *raw* — see :func:`scan_tag_attributes`.

    ``name`` is lowercased for matching; ``name_raw`` and ``name_start`` are the
    source spelling, which is what a re-serialized attribute keeps (lol-html's
    ``Attribute::set_value`` replaces the value and leaves the parsed name
    bytes alone).
    """

    name: str
    name_raw: str
    name_start: int
    value_start: int | None
    value_end: int
    quote: str


def scan_tag_attributes(tag_text: str) -> list[AttributeSpan] | None:
    """The attributes of one start tag with their value spans.

    ``None`` means the tag does not have the shape this scanner can describe.

    Callers that need an attribute's *value* have to come through here rather
    than take ``html.parser``'s: the parser hands back a value with character
    references already resolved, which is not the value lol-html's
    ``Element::get_attribute`` returns and not the one grab itself wrote (see
    ``escape_double_quotes_only`` above). Slicing ``tag_text`` recovers the
    bytes as they stand.
    """
    length = len(tag_text)
    index = 1
    while index < length and not tag_text[index].isspace() and tag_text[index] not in "/>":
        index += 1
    spans: list[AttributeSpan] = []
    while index < length:
        while index < length and (tag_text[index].isspace() or tag_text[index] == "/"):
            index += 1
        if index >= length or tag_text[index] == ">":
            break
        name_start = index
        while index < length and not tag_text[index].isspace() and tag_text[index] not in "=/>":
            index += 1
        name = tag_text[name_start:index]
        if not name:
            return None
        while index < length and tag_text[index].isspace():
            index += 1
        if index < length and tag_text[index] == "=":
            index += 1
            while index < length and tag_text[index].isspace():
                index += 1
            if index < length and tag_text[index] in "\"'":
                quote = tag_text[index]
                value_start = index + 1
                value_end = tag_text.find(quote, value_start)
                if value_end == -1:
                    return None
                spans.append(AttributeSpan(name.lower(), name, name_start, value_start, value_end, quote))
                index = value_end + 1
            else:
                value_start = index
                # An unquoted value runs to whitespace or the tag's end.
                while index < length and not tag_text[index].isspace() and tag_text[index] != ">":
                    index += 1
                spans.append(AttributeSpan(name.lower(), name, name_start, value_start, index, ""))
        else:
            spans.append(AttributeSpan(name.lower(), name, name_start, None, 0, ""))
    return spans


def _render_start_tag(el: _Element) -> str:
    """Serialize a mutated start tag the way lol-html does.

    Attributes are separated by a single space; a modified attribute is written
    ``name="value"``; an unmodified one keeps its original source text. A
    self-closing tag keeps a space before ``/>`` when attributes remain, so a
    trailing valueless attribute is not glued to the slash.
    """
    parts: list[str] = ["<", el.name_raw]
    visible = 0
    for attr in el.attrs:
        if attr.removed:
            continue
        parts.append(" ")
        visible += 1
        if attr.mutable:
            parts.append(f'{attr.name_raw}="{escape_double_quotes_only(attr.value)}"')
        else:
            parts.append(attr.raw)
    if el.self_closing:
        if visible:
            parts.append(" ")
        parts.append("/>")
    else:
        parts.append(">")
    return "".join(parts)


# ---------------------------------------------------------------------------
# Selector subset
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class _AttrPred:
    """One attribute predicate; ``op`` is ``""``, ``"="``, ``"*="`` or ``":not"``."""

    name: str
    op: str
    value: str


@dataclass(frozen=True, slots=True)
class _Selector:
    """A single compound selector: a tag name or ``*`` plus attribute predicates."""

    tag: str
    preds: tuple[_AttrPred, ...]


_SELECTOR_PART_RE = re.compile(r"\[(?P<body>[^\]]*)\]|:not\(\[(?P<not_body>[^\]]*)\]\)")
_ATTR_BODY_RE = re.compile(r"^(?P<name>[^=*]*)(?P<op>\*?=)?(?P<value>.*)$", re.DOTALL)


def parse_selectors(spec: str) -> list[_Selector]:
    """Parse the selector subset the Rust pass uses.

    Supported: a tag name or ``*``, ``[attr]``, ``[attr=value]``,
    ``[attr*=value]``, ``:not([attr])``, and comma-separated lists of those. No
    combinators and no other pseudo-classes: every selector in
    ``src/asset/html.rs`` is a single compound selector.
    """
    selectors: list[_Selector] = []
    for raw_selector in spec.split(","):
        text = raw_selector.strip()
        if text == "":
            continue
        preds: list[_AttrPred] = []
        position = 0
        tag = "*"
        name_match = re.match(r"(?P<tag>\*|[A-Za-z][-\w]*)", text)
        if name_match:
            tag = name_match.group("tag").lower()
            position = name_match.end()
        while position < len(text):
            part = _SELECTOR_PART_RE.match(text, position)
            if part is None:
                raise ValueError(f"unsupported selector: {spec!r}")
            position = part.end()
            if part.group("not_body") is not None:
                preds.append(_AttrPred(name=part.group("not_body").strip().lower(), op=":not", value=""))
                continue
            body = _ATTR_BODY_RE.match(part.group("body").strip())
            if body is None:  # pragma: no cover - _ATTR_BODY_RE matches everything
                raise ValueError(f"unsupported selector: {spec!r}")
            operator = body.group("op") or ""
            value = body.group("value") or ""
            if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
                value = value[1:-1]
            preds.append(_AttrPred(name=body.group("name").strip().lower(), op=operator, value=value))
        selectors.append(_Selector(tag=tag, preds=tuple(preds)))
    return selectors


def _matches(selector: _Selector, el: _Element) -> bool:
    """Whether ``el`` matches ``selector``.

    Tag names compare ASCII case-insensitively (lowercase both sides, as
    lol-html does). Attribute names compare case-insensitively; values compare
    case-insensitively only for the HTML spec's case-insensitive attribute list,
    and only on HTML-namespaced elements.
    """
    if selector.tag != "*" and selector.tag != el.name:
        return False
    for pred in selector.preds:
        value = el.get_attribute(pred.name)
        if pred.op == ":not":
            if value is not None:
                return False
            continue
        if value is None:
            return False
        if pred.op == "":
            continue
        if pred.op == "=":
            if not _attr_value_equal(pred.name, value, pred.value, el.ns):
                return False
        elif pred.op == "*=":
            if not _contains_value(pred.name, value, pred.value, el.ns):
                return False
        else:  # pragma: no cover - parse_selectors only produces "" = "*=" ":not"
            raise ValueError(f"unsupported attribute operator: {pred.op!r}")
    return True


def _attr_value_equal(name: str, actual: str, expected: str, ns: str) -> bool:
    if ns == _NS_HTML and name in _CASE_INSENSITIVE_ATTRS:
        return actual.lower() == expected.lower()
    return actual == expected


def _contains_value(name: str, actual: str, expected: str, ns: str) -> bool:
    if ns == _NS_HTML and name in _CASE_INSENSITIVE_ATTRS:
        return expected.lower() in actual.lower()
    return expected in actual


#: Selector spec and handler method for each handler, in lol-html registration order.
_HANDLER_TABLE: tuple[tuple[str, str], ...] = (
    ("canvas[data-grab-canvas]", "handle_canvas"),
    ("a[href], area[href]", "handle_link_href"),
    ("iframe[src], frame[src]", "handle_frame_src"),
    ("link[href][rel]", "handle_link"),
    ("img[src], img[srcset], img[data-src], img[data-srcset]", "handle_img"),
    ("image[href], feImage[href], use[href]", "handle_svg_reference"),
    ("source[src], source[srcset]", "handle_source"),
    ("video[src], video[poster]", "handle_video"),
    ("audio[src], track[src], embed[src], object[data]", "handle_media"),
    ("*[style]", "handle_style_attribute"),
    ("html[style]", "handle_html_style"),
    ("input[type=hidden]", "handle_hidden_input"),
    ("template:not([shadowrootmode])", "handle_template"),
    ("base", "handle_base"),
    ('link[rel*=stylesheet]:not([href]), link[rel*=stylesheet][href=""]', "handle_empty_stylesheet_link"),
    ("link[rel*=stylesheet][media], style[media]", "handle_alt_media"),
    ("script", "handle_script"),
    ("noscript", "handle_noscript"),
    ('meta[http-equiv="refresh"]', "handle_meta_refresh"),
    ("meta[name]", "handle_meta_name"),
    ("link[rel]", "handle_dead_link"),
    ("[data-grab-hidden]", "handle_computed_hidden"),
    ("[data-grab-overlay]", "handle_overlay"),
    ("*", "handle_catch_all"),
    ("head", "handle_head"),
)

#: Registered last, and only when a banner is configured (``handle_banner``).
_BANNER_SELECTOR = "html"


# ---------------------------------------------------------------------------
# The streaming rewriter
# ---------------------------------------------------------------------------


class _HtmlRewriter(HTMLParser):
    """Streaming, byte-preserving rewriter mirroring the lol-html pass.

    Output is produced from slices of the source document. A token that needs no
    rewriting is left pending: the next token flushes everything between the
    cursor and itself, so the pending bytes are emitted unchanged. Only a mutated
    start tag, a dropped element or inserted content is emitted explicitly.
    """

    def __init__(
        self,
        source: str,
        base: urlx.Url,
        sink: RefSink,
        opts: HtmlOptions,
        sort_query: bool,
        strip_www: bool,
    ) -> None:
        super().__init__(convert_charrefs=False)
        self.source = source
        self.base = base
        self.sink = sink
        self.opts = opts
        self.sort_query = sort_query
        self.strip_www = strip_www
        self.report = HtmlReport()

        self.out: list[str] = []
        self.cursor = 0
        # Open elements whose content is being dropped
        # (lol-html's matched_elements_with_removed_content).
        self.suppress = 0
        # Raw-text element whose content is replayed verbatim instead of parsed.
        self.opaque_tag: str | None = None
        self.opaque_forever = False
        self.stack: list[_Element] = []
        self.ns = _NS_HTML
        self.ns_stack: list[str] = [_NS_HTML]
        # Whether the tag the stdlib is about to tokenize may put its tokenizer
        # into raw-text/RCDATA mode, and whether ``<![CDATA[`` opens a CDATA
        # section. lol-html does both only while the HTML namespace is current
        # (``SetAllowCdata``); ``reset`` starts the stdlib out permissive.
        self._text_mode_allowed = True
        self._support_cdata = False

        line_starts = [0]
        for index, char in enumerate(source):
            if char == "\n":
                line_starts.append(index + 1)
        self.line_starts = line_starts

        table = list(_HANDLER_TABLE)
        if opts.banner != "":
            table.append((_BANNER_SELECTOR, "handle_banner"))
        self.handlers: list[tuple[list[_Selector], Callable[[_Element], None]]] = [
            (parse_selectors(spec), getattr(self, method)) for spec, method in table
        ]

    # -- output plumbing ---------------------------------------------------

    def finish(self) -> str:
        """Emit any pending source after the last token and return the output."""
        if self.suppress == 0 and self.cursor < len(self.source):
            self.out.append(self.source[self.cursor :])
        self.cursor = len(self.source)
        return "".join(self.out)

    def _flat_pos(self) -> int:
        """Absolute offset of the token currently being handled."""
        lineno, offset = self.getpos()
        if 1 <= lineno <= len(self.line_starts):
            return self.line_starts[lineno - 1] + offset
        return len(self.source)  # pragma: no cover - getpos stays in range

    def _flush(self) -> int:
        """Emit the pending source before the current token and return its start.

        While content is being dropped nothing is emitted: the cursor simply
        moves forward, so dropped bytes are never replayed later.
        """
        start = self._flat_pos()
        if start < self.cursor:
            start = self.cursor
        if self.suppress == 0 and start > self.cursor:
            self.out.append(self.source[self.cursor:start])
        self.cursor = start
        return start

    def _emit(self, text: str) -> None:
        """Emit generated content, unless its position is inside dropped content."""
        if self.suppress == 0 and text:
            self.out.append(text)

    def _advance(self, end: int) -> None:
        if end > self.cursor:
            self.cursor = end

    def _drop(self, end: int) -> bool:
        """Consume the current token when it sits inside dropped content."""
        if self.suppress > 0:
            self._advance(end)
            return True
        return False

    # -- token extents -----------------------------------------------------

    def _tag_end(self, start: int) -> int:
        """End of a start tag: the parser hands us its exact source text."""
        raw = self.get_starttag_text()
        if raw is not None and self.source.startswith(raw, start):
            return start + len(raw)
        found = self.source.find(">", start)  # pragma: no cover - defensive
        return len(self.source) if found < 0 else found + 1

    def _endtag_end(self, start: int) -> int:
        """End of an end tag: the first ``>`` outside a quoted attribute value."""
        index = start + 1
        length = len(self.source)
        while index < length:
            char = self.source[index]
            if char == ">":
                return index + 1
            if char in "\"'":
                close = self.source.find(char, index + 1)
                index = length if close < 0 else close + 1
                continue
            index += 1
        return length

    def _comment_end(self, start: int) -> int:
        """End of a comment, bogus comment or CDATA section."""
        if self.source.startswith("<!--", start):
            found = self.source.find("-->", start + 4)
            if found >= 0:
                return found + 3
            found = self.source.find("--!>", start + 4)
            if found >= 0:
                return found + 4
            return len(self.source)
        found = self.source.find(">", start + 2)
        return len(self.source) if found < 0 else found + 1

    # -- token callbacks ---------------------------------------------------

    def handle_starttag(self, tag: str, attrs: Sequence[tuple[str, str | None]]) -> None:
        self._start_tag(tag)

    def handle_startendtag(self, tag: str, attrs: Sequence[tuple[str, str | None]]) -> None:
        self._start_tag(tag)

    def handle_endtag(self, tag: str) -> None:
        start = self._flush()
        end = self._endtag_end(start)
        if self.opaque_tag is not None:
            if self.opaque_forever or tag != self.opaque_tag:
                self._drop(end)
                return
            self.opaque_tag = None
        self._feedback_for_end_tag(tag)
        self._end_tag(tag, start, end)

    def handle_data(self, data: str) -> None:
        start = self._flush()
        if self.suppress > 0:
            self._advance(min(start + len(data), len(self.source)))

    def handle_entityref(self, name: str) -> None:
        self._reference(len(name) + 1)

    def handle_charref(self, name: str) -> None:
        self._reference(len(name) + 2)

    def _reference(self, offset: int) -> None:
        start = self._flush()
        if self.suppress > 0:
            end = start + offset
            if self.source[end : end + 1] == ";":
                end += 1
            self._advance(min(end, len(self.source)))

    def handle_comment(self, data: str) -> None:
        start = self._flush()
        if self.opaque_tag is not None:
            return
        end = self._comment_end(start)
        if is_conditional_comment(data):
            self.report.cond_comments_removed += 1
            self._advance(end)
            return
        self._drop(end)

    def handle_decl(self, decl: str) -> None:
        start = self._flush()
        found = self.source.find(">", start + 9)
        self._drop(len(self.source) if found < 0 else found + 1)

    def unknown_decl(self, data: str) -> None:
        start = self._flush()
        found = self.source.find("]]>", start + 9)
        self._drop(len(self.source) if found < 0 else found + 3)

    def handle_pi(self, data: str) -> None:
        start = self._flush()
        found = self.source.find(">", start + 2)
        self._drop(len(self.source) if found < 0 else found + 1)

    # -- stdlib tokenizer mode ---------------------------------------------

    def set_cdata_mode(self, elem: str, *, escapable: bool = False) -> None:
        """Switch the tokenizer's raw-text/RCDATA mode only where lol-html would.

        ``html.parser`` calls this immediately after ``handle_starttag`` for
        every ``script``/``style``/``xmp``/``iframe``/``noembed``/``noframes``/
        ``plaintext``/``title``/``textarea`` start tag. lol-html instead derives
        the text mode from the tree-builder feedback, which only adjusts the
        text type while the current namespace is HTML — so in the mirror a
        ``<title>`` or ``<style>`` inside ``<svg>``/``<math>`` keeps its content
        as ordinary markup, and the handlers in this module see it as such.
        """
        if self._text_mode_allowed:
            super().set_cdata_mode(elem, escapable=escapable)
        else:
            self.clear_cdata_mode()

    # -- start tag ---------------------------------------------------------

    def _start_tag(self, tag: str) -> None:
        start = self._flush()
        end = self._tag_end(start)
        if self.opaque_tag is not None:
            # Inside a replayed raw-text element, keep the stdlib tokenizer in
            # ordinary markup mode: the tokens are dropped and their bytes are
            # replayed verbatim from the source, so the only thing that matters
            # is that the element's own end tag is still recognised.
            self._text_mode_allowed = False
            self._drop(end)
            return
        self._advance(end)

        raw = self.get_starttag_text() or self.source[start:end]
        if not raw.startswith("<"):  # pragma: no cover - defensive
            raw = "<" + raw
        name, name_raw, attrs, self_closing = _parse_start_tag(raw, tag, False)
        # lol-html tags a token with the namespace that was current when it was
        # dispatched, before the tree-builder feedback below runs: that namespace
        # is what the selector VM sees, and what decides whether the element is
        # treated as void or self-closing on the open-element stack. The feedback
        # only changes the namespace for the token's *children*.
        ns = self.ns
        self._enter_namespace(name, attrs, self_closing)
        can_have_content = not (ns == _NS_HTML and name in VOID_ELEMENTS) and not (
            ns != _NS_HTML and self_closing
        )
        el = _Element(
            name=name,
            name_raw=name_raw,
            attrs=attrs,
            self_closing=self_closing,
            can_have_content=can_have_content,
            ns=ns,
            start=start,
            end=end,
        )

        matching = [
            handler for selectors, handler in self.handlers if any(_matches(selector, el) for selector in selectors)
        ]
        for handler in matching:
            handler(el)

        self._emit_element(el)
        if el.can_have_content:
            self.stack.append(el)
            if el.removed and not el.keep_content:
                self.suppress += 1
        # ``get_text_type_adjustment`` only applies to tags dispatched in the
        # HTML namespace, so a ``<plaintext>``/``<noscript>`` inside ``<svg>``
        # stays ordinary markup, and a ``<title>``/``<style>``/``<script>``
        # inside foreign content is not raw text either. The stdlib sets its own
        # raw-text mode right after this call returns; ``set_cdata_mode`` below
        # consults this flag.
        self._text_mode_allowed = ns == _NS_HTML
        if ns != _NS_HTML:
            return
        if name == _PLAINTEXT_TAG:
            self.opaque_tag = name
            self.opaque_forever = True
        elif name in _OPAQUE_CONTENT_TAGS:
            self.opaque_tag = name
            self.opaque_forever = False

    def _emit_element(self, el: _Element) -> None:
        """Emit an element's start tag and everything queued around it.

        ``before`` chunks survive removal, and so does ``prepend`` content: only
        :meth:`_Element.remove` clears it, which is why ``remove_and_keep_content``
        still emits what was prepended.
        """
        for chunk in el.before_chunks:
            self._emit(chunk)
        if not el.removed:
            rendered = _render_start_tag(el) if el.mutated else self.source[el.start : el.end]
            self._emit(rendered)
        for chunk in el.prepend_chunks:
            self._emit(chunk)
        if not el.can_have_content:
            for chunk in el.after_chunks:
                self._emit(chunk)

    # -- end tag -----------------------------------------------------------

    def _end_tag(self, tag: str, start: int, end: int) -> None:
        index: int | None = None
        for position in range(len(self.stack) - 1, -1, -1):
            if self.stack[position].name == tag:
                index = position
                break
        if index is None:
            # No matching open element: lol-html's stack stays as it is and the
            # end tag token is emitted verbatim.
            return

        for dropped in self.stack[index + 1 :]:
            if _drops_content(dropped):
                self.suppress -= 1
        del self.stack[index + 1 :]
        el = self.stack.pop()
        if _drops_content(el):
            self.suppress -= 1

        self._advance(end)
        if not el.removed:
            self._emit(self.source[start:end])
        for chunk in el.after_chunks:
            self._emit(chunk)

    # -- namespace simulation (lol-html's tree_builder_simulator) ----------

    def _enter_namespace(self, name: str, attrs: Sequence[_Attr], self_closing: bool) -> None:
        """Apply ``get_feedback_for_start_tag``: the namespace for the tag's children."""
        if name == "svg":
            self._enter_ns(_NS_SVG)
        elif name == "math":
            self._enter_ns(_NS_MATHML)
        elif self.ns != _NS_HTML:
            self._foreign_content_feedback(name, attrs, self_closing)

    def _foreign_content_feedback(self, name: str, attrs: Sequence[_Attr], self_closing: bool) -> None:
        """``get_feedback_for_start_tag_in_foreign_content``.

        ``<svg>``/``<math>`` are handled before this runs, so a nested ``<svg>``
        always enters SVG no matter which foreign namespace is current. The
        integration points only enter HTML when the tag is not self-closing.
        """
        if name in _FOREIGN_CONTENT_EXIT_TAGS:
            self._leave_ns()
            return
        if (self.ns == _NS_SVG and name in _SVG_INTEGRATION_POINTS) or (
            self.ns == _NS_MATHML and name in _MATHML_INTEGRATION_POINTS
        ):
            if not self_closing:
                self._enter_ns(_NS_HTML)
            return
        if name == "font":
            # <font> needs its attributes to decide on the foreign-context exit.
            if any(attr.name in ("color", "size", "face") for attr in attrs):
                self._leave_ns()
            return
        if self.ns == _NS_MATHML and name == "annotation-xml" and not self_closing:
            for attr in attrs:
                if attr.name == "encoding" and attr.value.lower() in (
                    "text/html",
                    "application/xhtml+xml",
                ):
                    self._enter_ns(_NS_HTML)
                    return

    def _enter_ns(self, ns: str) -> None:
        self.ns_stack.append(ns)
        self.ns = ns
        self._support_cdata = ns != _NS_HTML

    def _leave_ns(self) -> None:
        if len(self.ns_stack) > 1:
            self.ns_stack.pop()
        self.ns = self.ns_stack[-1]
        self._support_cdata = self.ns != _NS_HTML

    def _feedback_for_end_tag(self, name: str) -> None:
        """``get_feedback_for_end_tag``: the namespace stack is all that matters here.

        An end tag that closes an integration point leaves the HTML namespace the
        integration point entered; ``</svg>``/``</math>`` leave their own, and
        ``</p>``/``</br>`` leave foreign content entirely. The ``annotation-xml``
        case is part of the same disjunction: in lol-html it is the
        "unknown tag name" branch of ``check_integration_point_exit``, which can
        only name that element.
        """
        if self.ns == _NS_HTML:
            if len(self.ns_stack) < 2:
                return
            previous = self.ns_stack[-2]
            if (
                (previous == _NS_MATHML and name in _MATHML_INTEGRATION_POINTS)
                or (previous == _NS_SVG and name in _SVG_INTEGRATION_POINTS)
                or (previous == _NS_MATHML and name == "annotation-xml")
            ):
                self._leave_ns()
        elif (
            # ``should_leave_ns``: the element's own namespace, or a p/br inside
            # either foreign namespace.
            (self.ns == _NS_SVG and name == "svg")
            or (self.ns == _NS_MATHML and name == "math")
            or (self.ns in (_NS_SVG, _NS_MATHML) and name in ("p", "br"))
        ):
            self._leave_ns()

    # -- handlers, in lol-html registration order --------------------------

    def handle_canvas(self, el: _Element) -> None:
        index = _parse_usize(el.get_attribute("data-grab-canvas") or "")
        if index is None or index >= len(self.opts.canvas_data_uris):
            return
        data_uri = self.opts.canvas_data_uris[index]
        dimensions = "".join(
            f' {name}="{value}"' for name in ("width", "height") if (value := el.get_attribute(name)) is not None
        )
        el.before(f'<img src="{data_uri}" data-grab-canvas-rasterized="{index}"{dimensions}>')
        el.remove()
        self.report.canvases_rasterized += 1

    def handle_link_href(self, el: _Element) -> None:
        href = el.get_attribute("href")
        if href is None:
            return
        u = normalize_html_url(self.base, href, self.sort_query, self.strip_www)
        if u is None:
            return
        page_candidate = _join(self.base, href)
        kind = (
            urlx.Kind.PAGE if page_candidate is not None and urlx.likely_page(page_candidate) else urlx.Kind.ASSET
        )
        ext = urlx.ext(u)
        is_html_page = kind is urlx.Kind.PAGE and ext.lower() in (".html", ".htm")
        if not is_html_page and ext != "" and self.opts.accept_exts and ext not in self.opts.accept_exts:
            el.before("<!--")
            el.after("-->")
            return
        el.set_attribute("href", self.sink(u, kind))

    def handle_frame_src(self, el: _Element) -> None:
        src = el.get_attribute("src")
        if src is None:
            return
        u = normalize_html_url(self.base, src, self.sort_query, self.strip_www)
        if u is None:
            return
        kind = urlx.Kind.PAGE if urlx.likely_page(u) else urlx.Kind.ASSET
        el.set_attribute("src", self.sink(u, kind))

    def handle_link(self, el: _Element) -> None:
        rel = el.get_attribute("rel")
        if rel is None or not link_rel_downloadable(rel):
            return
        href = el.get_attribute("href")
        if href is None:
            return
        u = normalize_html_url(self.base, href, self.sort_query, self.strip_www)
        if u is None:
            return
        if urlx.is_shopify_checkout_web(u):
            el.remove()
            self.report.shopify_checkout_web_removed += 1
            return
        if link_is_script_preload(rel, el.get_attribute("as")):
            return
        ext = urlx.ext(u)
        if ext != "" and self.opts.accept_exts and ext not in self.opts.accept_exts:
            el.before("<!--")
            el.after("-->")
            return
        el.set_attribute("href", self.sink(u, urlx.Kind.ASSET))

    def handle_img(self, el: _Element) -> None:
        if is_tracking_pixel_el(el):
            self.report.tracking_pixels_removed += 1
            el.remove()
            return
        src = el.get_attribute("src")
        if src is None:
            src = el.get_attribute("data-src")
        if src is not None and src != "":
            u = normalize_html_url(self.base, src, self.sort_query, self.strip_www)
            if u is not None:
                el.set_attribute("src", self.sink(u, urlx.Kind.ASSET))
                el.remove_attribute("data-src")
        srcset = el.get_attribute("srcset")
        if srcset is None:
            srcset = el.get_attribute("data-srcset")
        if srcset is not None:
            el.set_attribute(
                "srcset", rewrite_srcset_value(srcset, self.base, self.sink, self.sort_query, self.strip_www)
            )
            el.remove_attribute("data-srcset")

    def handle_svg_reference(self, el: _Element) -> None:
        href = el.get_attribute("href")
        if href is None or href.startswith("#"):
            return
        u = normalize_html_url(self.base, href, self.sort_query, self.strip_www)
        if u is not None:
            el.set_attribute("href", self.sink(u, urlx.Kind.ASSET))

    def handle_source(self, el: _Element) -> None:
        src = el.get_attribute("src")
        if src is not None:
            u = normalize_html_url(self.base, src, self.sort_query, self.strip_www)
            if u is not None:
                el.set_attribute("src", self.sink(u, urlx.Kind.ASSET))
        srcset = el.get_attribute("srcset")
        if srcset is not None:
            el.set_attribute(
                "srcset", rewrite_srcset_value(srcset, self.base, self.sink, self.sort_query, self.strip_www)
            )

    def handle_video(self, el: _Element) -> None:
        src = el.get_attribute("src")
        if src is not None:
            u = normalize_html_url(self.base, src, self.sort_query, self.strip_www)
            if u is not None:
                el.set_attribute("src", self.sink(u, urlx.Kind.ASSET))
        poster = el.get_attribute("poster")
        if poster is not None:
            u = normalize_html_url(self.base, poster, self.sort_query, self.strip_www)
            if u is not None:
                el.set_attribute("poster", self.sink(u, urlx.Kind.ASSET))

    def handle_media(self, el: _Element) -> None:
        for name in ("src", "data"):
            value = el.get_attribute(name)
            if value is None:
                continue
            u = normalize_html_url(self.base, value, self.sort_query, self.strip_www)
            if u is not None:
                el.set_attribute(name, self.sink(u, urlx.Kind.ASSET))

    def handle_style_attribute(self, el: _Element) -> None:
        style = el.get_attribute("style")
        if style is None:
            return
        rewritten = rewrite_css(style.encode("utf-8"), self.base, self.sink, self.sort_query, self.strip_www)
        el.set_attribute("style", rewritten.decode("utf-8", errors="replace"))

    def handle_html_style(self, el: _Element) -> None:
        style = el.get_attribute("style")
        if style is None:
            return
        cleaned = strip_viewport_styles(style)
        if cleaned == "":
            el.remove_attribute("style")
        else:
            el.set_attribute("style", cleaned)

    def handle_hidden_input(self, el: _Element) -> None:
        self.report.hidden_inputs_removed += 1
        el.remove()

    def handle_template(self, el: _Element) -> None:
        self.report.templates_removed += 1
        el.remove()

    def handle_base(self, el: _Element) -> None:
        self.report.base_removed += 1
        el.remove()

    def handle_empty_stylesheet_link(self, el: _Element) -> None:
        self.report.empty_stylesheet_links_removed += 1
        el.remove()

    def handle_alt_media(self, el: _Element) -> None:
        media = el.get_attribute("media")
        if media is not None and is_non_screen_media(media):
            self.report.alt_media_removed += 1
            el.remove()

    def handle_script(self, el: _Element) -> None:
        self.report.scripts_removed += 1
        el.remove()

    def handle_noscript(self, el: _Element) -> None:
        if self.opts.keep_noscript:
            el.remove_and_keep_content()
            self.report.noscript_unwrapped += 1
        else:
            el.remove()
            self.report.noscript_removed += 1

    def handle_meta_refresh(self, el: _Element) -> None:
        content = el.get_attribute("content") or ""
        if not self.opts.keep_meta_refresh or "javascript:" in content.lower():
            self.report.meta_refresh_removed += 1
            el.remove()

    def handle_meta_name(self, el: _Element) -> None:
        if not self.opts.respect_meta_robots:
            return
        name = el.get_attribute("name") or ""
        if name.lower() != "robots":
            return
        content = el.get_attribute("content") or ""
        if any(whitespace.trim(token).lower() == "nofollow" for token in content.split(",")):
            self.report.meta_robots_nofollow = True

    def handle_dead_link(self, el: _Element) -> None:
        rel = el.get_attribute("rel")
        if rel is None:
            return
        for token in whitespace.split_whitespace(rel.lower()):
            if token in ("preconnect", "dns-prefetch", "modulepreload"):
                remove = True
            elif token in ("preload", "prefetch"):
                as_attr = (el.get_attribute("as") or "").lower()
                href = (el.get_attribute("href") or "").lower()
                remove = as_attr == "script" or href.endswith(".js")
            else:
                remove = False
            if remove:
                self.report.dead_links_removed += 1
                el.remove()
                return

    def handle_computed_hidden(self, el: _Element) -> None:
        if self.opts.preserve_hidden_states:
            return
        self.report.computed_hidden_removed += 1
        el.remove()

    def handle_overlay(self, el: _Element) -> None:
        self.report.overlays_removed += 1
        el.remove()

    def handle_catch_all(self, el: _Element) -> None:
        if el.tag_name() == "iframe":
            el.remove_attribute("srcdoc")
        event_names = dict.fromkeys(
            attr.name for attr in el.attrs if not attr.removed and attr.name.startswith("on")
        )
        for name in event_names:
            self.report.handlers_removed += 1
            el.remove_attribute(name)
        for name in JS_URL_ATTRS:
            value = el.get_attribute(name)
            if value is not None and whitespace.trim(value).lower().startswith("javascript:"):
                self.report.js_urls_neutralized += 1
                if name == "href":
                    el.set_attribute(name, "#")
                else:
                    el.remove_attribute(name)
        # Strip tracking attributes: ping sends beacon requests on link click,
        # attributionsrc triggers the Attribution Reporting API.
        el.remove_attribute("ping")
        el.remove_attribute("attributionsrc")
        if (
            not self.opts.preserve_hidden_states
            and not is_protected_ui(el)
            and not is_loading_ui(el)
            and el.tag_name() != "img"
        ):
            style = el.get_attribute("style")
            if style is not None and is_hiding_style(style):
                self.report.hidden_elements_removed += 1
                el.remove()

    def handle_head(self, el: _Element) -> None:
        # We can't easily check for an existing charset meta, so always inject.
        # If there is already a charset, the browser honors the first one.
        self.report.charset_added = True
        el.prepend('<meta charset="utf-8">')

    def handle_banner(self, el: _Element) -> None:
        self.report.banner_added = True
        el.prepend(f"<!-- {self.opts.banner} -->")


def _drops_content(el: _Element) -> bool:
    """Whether this element's content is currently being dropped."""
    return el.removed and el.can_have_content and not el.keep_content


# ---------------------------------------------------------------------------
# URL helpers
# ---------------------------------------------------------------------------


def _parse_usize(value: str) -> int | None:
    """Parse an unsigned integer the way Rust's ``str::parse::<usize>`` does."""
    digits = value.removeprefix("+")
    if not digits.isascii() or not digits.isdigit():
        return None
    number = int(digits)
    return number if number <= 0xFFFFFFFFFFFFFFFF else None


def normalize_html_url(
    base: urlx.Url | None,
    reference: str,
    sort_query: bool,
    strip_www: bool,
) -> urlx.Url | None:
    """Resolve and canonicalize ``reference``, decoding the entities HTML uses for ``&``.

    Returns ``None`` where the Rust pass gets an ``Err`` from ``urlx::normalize``.
    """
    try:
        return urlx.normalize(base, decode_html_entities(reference), sort_query, strip_www)
    except urlx.UrlxError:
        return None


def _join(base: urlx.Url, reference: str) -> urlx.Url | None:
    """Resolve ``reference`` against ``base`` the way ``Url::join`` does.

    ``urlx`` exposes no public join; :func:`urlx.normalize` with both
    canonicalization switches off is the closest public equivalent. The result is
    only fed to :func:`urlx.likely_page`, which reads the last path segment that
    canonicalization would not change.
    """
    try:
        return urlx.normalize(base, reference, False, False)
    except urlx.UrlxError:
        return None


def decode_html_entities(value: str) -> str:
    """Decode the handful of ``&`` spellings that appear in URL attributes."""
    return (
        value.replace("&amp;", "&")
        .replace("&AMP;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
        .replace("&#X26;", "&")
    )


# ---------------------------------------------------------------------------
# Element policy helpers
# ---------------------------------------------------------------------------


def link_rel_downloadable(rel: str) -> bool:
    """Whether a ``rel`` token list names something worth downloading."""
    for token in whitespace.split_whitespace(rel.lower()):
        if token in (
            "stylesheet",
            "icon",
            "apple-touch-icon",
            "apple-touch-icon-precomposed",
            "mask-icon",
            "manifest",
            "preload",
            "prefetch",
        ):
            return True
    return False


def link_is_script_preload(rel: str, as_attr: str | None) -> bool:
    """Whether a ``preload``/``prefetch`` hint targets a script."""
    is_preload = any(token in ("preload", "prefetch") for token in whitespace.split_whitespace(rel.lower()))
    return is_preload and as_attr is not None and as_attr.lower() in ("script", "module")


def strip_viewport_styles(style: str) -> str:
    """Remove viewport-optimization declarations from an inline style string.

    ``transform`` and ``transform-origin`` are always stripped (no real page
    applies ``scale3d`` to the root element). ``min-height`` is only stripped
    when ``scale3d`` is also present, since legitimate pages often set
    ``min-height`` on ``<html>``.
    """
    has_scale3d = "scale3d(" in style.lower()
    kept: list[str] = []
    for declaration in style.split(";"):
        trimmed = whitespace.trim(declaration)
        if trimmed == "":
            continue
        lower = trimmed.lower()
        if lower.startswith(("transform:", "transform-origin:")) or (
            has_scale3d and lower.startswith("min-height:")
        ):
            continue
        kept.append(trimmed)
    return "; ".join(kept)


def _split_media_query(query: str) -> list[str]:
    """``query.split(|c| c.is_whitespace() || c == '(')`` with each token trimmed.

    The Rust splits on every such character and trims what falls between, so a
    run of them leaves empty tokens for the caller's filter to drop. Splitting
    on every character rather than on runs is what keeps the two identical for
    the whitespace set they disagree about (see `grab.whitespace`).
    """
    tokens: list[str] = []
    current: list[str] = []
    for character in query:
        if whitespace.is_whitespace(character) or character == "(":
            tokens.append(whitespace.trim("".join(current)))
            current = []
            continue
        current.append(character)
    tokens.append(whitespace.trim("".join(current)))
    return tokens


def is_hiding_style(style: str) -> bool:
    """Whether an inline style hides the element (``display:none``/``visibility:hidden``)."""
    compact = "".join(whitespace.split_whitespace(style.lower()))
    return "display:none" in compact or "visibility:hidden" in compact


def is_protected_ui(el: _Element) -> bool:
    """Whether the element looks like captured UI whose hidden state is meaningful."""
    markers = (
        "modal",
        "dialog",
        "drawer",
        "menu",
        "tooltip",
        "cookie",
        "consent",
        "popup",
        "newsletter",
        "overlay",
    )
    for attribute in ("id", "class", "role"):
        value = el.get_attribute(attribute)
        if value is not None and any(marker in value.lower() for marker in markers):
            return True
    return False


def is_loading_ui(el: _Element) -> bool:
    """Whether the element looks like a loading placeholder."""
    identity = " ".join(
        value for attribute in ("id", "class") if (value := el.get_attribute(attribute)) is not None
    ).lower()
    if any(token in identity for token in ("loading", "skeleton", "placeholder", "spinner", "shimmer")):
        return True
    return el.get_attribute("aria-busy") == "true"


def is_non_screen_media(media: str) -> bool:
    """Whether a media attribute targets only non-screen media.

    A media list can be comma-separated (``"screen, print"``); if any query
    targets screen or all, the element is kept.
    """
    media = whitespace.trim(media)
    if media == "":
        return False
    for query in media.split(","):
        tokens = [
            token
            for token in _split_media_query(query)
            if token != "" and token not in ("only", "and")
        ]
        if tokens[:1] == ["not"]:
            inverted = True
            media_type = tokens[1] if len(tokens) > 1 else ""
        else:
            inverted = False
            media_type = tokens[0] if tokens else ""
        keep = media_type != "" and (
            media_type not in ("screen", "all") if inverted else media_type in ("all", "screen")
        )
        if keep:
            return False
    return True


def is_tracking_pixel_el(el: _Element) -> bool:
    """Whether an ``<img>`` looks like a tracking pixel."""
    if el.get_attribute("width") == "1" and el.get_attribute("height") == "1":
        return True
    if el.has_attribute("hidden"):
        return True
    if el.get_attribute("aria-hidden") == "true":
        return True
    style = el.get_attribute("style")
    if style is not None and is_hiding_style(style):
        return True
    if el.get_attribute("id") == "wpstats":
        return True
    src = el.get_attribute("src")
    if src is not None:
        try:
            host = urlx.Url.parse(src).host
        except urlx.UrlxError:
            host = None
        if host is not None and urlx.is_tracking_subdomain(host):
            return True
    return False


# ---------------------------------------------------------------------------
# srcset handling
# ---------------------------------------------------------------------------


def rewrite_srcset_value(
    val: str,
    base: urlx.Url,
    sink: RefSink,
    sort_query: bool,
    strip_www: bool,
) -> str:
    """Reduce a srcset to its highest-resolution entry and rewrite that entry."""
    entries = merge_srcset_entries(decode_html_entities(val))
    retained = highest_resolution_srcset_entry(entries) or ""

    def rewrite(reference: str) -> str | None:
        u = normalize_html_url(base, reference, sort_query, strip_www)
        return None if u is None else sink(u, urlx.Kind.ASSET)

    return rewrite_srcset_urls(retained, rewrite)


def rewrite_srcset_urls(val: str, rewrite: Callable[[str], str | None], /) -> str:
    """Rewrite every srcset candidate without touching its descriptors.

    Capture deliberately keeps only the chosen source candidate; finalization
    needs the complementary operation over the local srcset already emitted.
    """
    rewritten: list[str] = []
    for entry in merge_srcset_entries(decode_html_entities(val)):
        fields = whitespace.split_whitespace(entry)
        if not fields:
            rewritten.append(whitespace.trim(entry))
            continue
        reference, descriptors = fields[0], fields[1:]
        replacement = rewrite(reference)
        if replacement is None:
            rewritten.append(whitespace.trim(entry))
            continue
        result = replacement
        for descriptor in descriptors:
            result += f" {descriptor}"
        rewritten.append(result)
    return ", ".join(rewritten)


def highest_resolution_srcset_entry(entries: Iterable[str]) -> str | None:
    """The entry with the largest ``w``/``x`` descriptor.

    Rust's ``max_by_key`` returns the last of several equally maximum elements, so
    the comparison is ``>=`` rather than ``>``, and the key comes from the first
    field carrying a ``w``/``x`` suffix (which may still fail to parse and then
    counts as 0).
    """
    best: str | None = None
    best_key = 0
    for entry in entries:
        key = _resolution_key(entry)
        if best is None or key >= best_key:
            best = entry
            best_key = key
    return best


def _resolution_key(entry: str) -> int:
    """The numeric value of the entry's first ``w``/``x`` descriptor, or 0.

    Rust calls the whitespace-separated piece a ``field``; it is ``part`` here
    because ``field`` is this module's ``dataclasses`` import.
    """
    for part in whitespace.split_whitespace(entry):
        if part.endswith(("w", "x")):
            parsed = _parse_usize(part[:-1])
            return 0 if parsed is None else parsed
    return 0


def merge_srcset_entries(val: str) -> list[str]:
    """Merge comma-separated segments that belong to the same srcset entry.

    Certain CDNs (Substack/Imgix) use commas as path-level parameter separators
    inside URLs, e.g. ``w_424,c_limit,f_webp,q_auto:good/https://.../img.jpeg 424w``.
    A naive split on every comma would fragment that single URL into several bogus
    entries. Consecutive segments are re-joined when the accumulated buffer has
    not yet reached a descriptor and the next segment does not begin a new URL.
    """
    entries: list[str] = []
    buf = ""
    for segment in val.split(","):
        trimmed = whitespace.trim(segment)
        if trimmed == "":
            continue
        if buf == "":
            buf = segment
        elif starts_new_entry(trimmed) or ends_with_descriptor(buf):
            entries.append(buf)
            buf = segment
        else:
            buf += ","
            buf += segment
    if whitespace.trim(buf) != "":
        entries.append(buf)
    return entries


def starts_new_entry(s: str) -> bool:
    """Whether a segment starts a URL, meaning it begins a new srcset entry."""
    return s.startswith(("http://", "https://", "/", "./", "../"))


def ends_with_descriptor(entry: str) -> bool:
    """Whether the last whitespace-delimited field of an entry is a descriptor."""
    fields = whitespace.split_whitespace(entry)
    return descriptor_pat(fields[-1]) if fields else False


def descriptor_pat(s: str) -> bool:
    """Whether ``s`` is a ``\\d+[wx]`` descriptor."""
    if len(s) < 2 or s[-1] not in ("w", "x"):
        return False
    return s[:-1].isascii() and s[:-1].isdigit()


def is_conditional_comment(data: str) -> bool:
    """Whether a comment is a downlevel-hidden conditional comment."""
    text = whitespace.trim(data)
    return text.startswith(("[if", "<![endif]", "[endif]"))
