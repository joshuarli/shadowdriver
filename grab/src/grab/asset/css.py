"""CSS reference rewriting, ported from ``src/asset/css.rs``.

:func:`rewrite_css` is the single entry point the HTML pass uses for both
``style=""`` attributes and ``<style>`` element content. :func:`map_references`
is the traversal underneath it, shared with finalization, which rewrites the
already-local references of captured CSS so that CSS URL knowledge does not fork
into a third implementation.

The traversal is deliberately regex-shaped rather than a CSS parser: only the
two reference forms a mirror cares about are touched (``url(...)`` and
``@import "..."``), everything else in the sheet is passed through untouched,
and a reference that the sink cannot resolve keeps its original text.
"""

from __future__ import annotations

import posixpath
import re
from typing import TYPE_CHECKING

from grab import urlx, whitespace

if TYPE_CHECKING:
    from collections.abc import Callable

    from grab.asset import RefSink

__all__ = [
    "IMPORT_RE",
    "URL_RE",
    "anchor_custom_property_urls",
    "escape_css_string",
    "is_local",
    "map_references",
    "rewrite_css",
    "unquote",
]

# ``url( "x" )``, ``url('x')`` and the bare ``url(x)`` form. The bare alternative
# excludes ``)``, ``'`` and ``"`` so a quoted argument is never swallowed by it.
URL_RE = re.compile(r"""url\(\s*("[^"]*"|'[^']*'|[^)'"]*)\s*\)""")

# ``@import "sheet.css"`` — the bare form is not valid CSS, so only quoted URLs
# are matched here.
IMPORT_RE = re.compile(r"""@import\s+("[^"]*"|'[^']*')""")


_CUSTOM_PROPERTY_RE = re.compile(r"\s*--[A-Za-z0-9_-]+\s*:")
_SCHEME_RE = re.compile(r"[A-Za-z][A-Za-z0-9+.-]*:")


def anchor_custom_property_urls(css: str, from_dir: str) -> str:
    """Make relative ``url()`` values of custom properties mirror-root paths.

    Chromium resolves a ``url()`` inside an unregistered custom property
    against the stylesheet where ``var()`` substitutes it, not the one that
    declares it, so a link relative to the declaring file breaks whenever a
    stylesheet in another directory uses the property. ``from_dir`` is the
    mirror-relative directory of the file ``css`` belongs to; a reference that
    would climb above the mirror root is left alone.
    """
    encoded_dir = urlx.rel("", f"{from_dir}/x").removesuffix("/x") if from_dir else ""

    def replace(match: re.Match[str]) -> str:
        if not _in_custom_property(css, match.start()):
            return match.group(0)
        reference = unquote(match.group(1))
        if is_local(reference) or reference.startswith("/") or _SCHEME_RE.match(reference):
            return match.group(0)
        joined = posixpath.normpath(posixpath.join(encoded_dir, reference))
        if joined == ".." or joined.startswith("../"):
            return match.group(0)
        return f'url("/{escape_css_string(joined)}")'

    return URL_RE.sub(replace, css)


def _in_custom_property(css: str, position: int) -> bool:
    start = max(css.rfind(delimiter, 0, position) for delimiter in "{};") + 1
    return _CUSTOM_PROPERTY_RE.match(css, start) is not None


def rewrite_css(
    css: bytes,
    base: urlx.Url,
    sink: RefSink,
    sort_query: bool,
    strip_www: bool,
) -> bytes:
    """Rewrite ``url()`` and ``@import`` references in CSS to local references.

    Mirrors ``rewrite_css`` in ``src/asset/css.rs``: input bytes are decoded
    lossily (invalid UTF-8 becomes U+FFFD, exactly as ``String::from_utf8_lossy``
    does) and the result is re-encoded as UTF-8. Local references — empty,
    fragment-only, or ``data:`` — are left alone.
    """
    text = css.decode("utf-8", errors="replace")

    def resolve(reference: str) -> str | None:
        if is_local(reference):
            return None
        return resolve_ref(base, reference, sink, sort_query, strip_www)

    return map_references(text, resolve).encode("utf-8")


def map_references(input: str, map: Callable[[str], str | None], /) -> str:  # noqa: A002 — the Rust parameter names; both are positional-only
    """Rewrite every CSS reference in ``input`` through ``map``.

    ``map`` returns the replacement reference or ``None`` to leave the original
    text in place. Each rewritten reference is normalized to a quoted form:
    ``@import "..."`` and ``url("...")``, with the replacement escaped by
    :func:`escape_css_string`.
    """

    def replace_import(match: re.Match[str]) -> str:
        replacement = map(unquote(match.group(1)))
        if replacement is None:
            return match.group(0)
        return f'@import "{escape_css_string(replacement)}"'

    def replace_url(match: re.Match[str]) -> str:
        replacement = map(unquote(match.group(1)))
        if replacement is None:
            return match.group(0)
        return f'url("{escape_css_string(replacement)}")'

    return URL_RE.sub(replace_url, IMPORT_RE.sub(replace_import, input))


def resolve_ref(
    base: urlx.Url,
    raw: str,
    sink: RefSink,
    sort_query: bool,
    strip_www: bool,
) -> str | None:
    """Normalize ``raw`` against ``base`` and report it to the sink as an asset.

    Returns ``None`` when the reference cannot be crawled or downloaded, which
    leaves the original CSS text untouched.
    """
    try:
        u = urlx.normalize(base, raw, sort_query, strip_www)
    except urlx.UrlxError:
        return None
    return sink(u, urlx.Kind.ASSET)


def is_local(s: str) -> bool:
    """Whether a reference already points inside the document or is inline data."""
    return s == "" or s.startswith(("#", "data:"))


def unquote(s: str) -> str:
    """Strip one matching pair of surrounding quotes, after trimming whitespace."""
    s = whitespace.trim(s)
    if len(s) >= 2 and s[0] == s[-1] and s[0] in "\"'":
        return s[1:-1]
    return s


def escape_css_string(s: str) -> str:
    """Escape a replacement reference so it can be embedded in a CSS string."""
    return s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
