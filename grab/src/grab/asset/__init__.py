"""Reference-rewriting seams shared by the HTML and CSS passes.

Ported from ``src/asset/mod.rs``, which declares one shared type::

    pub type RefSink = Arc<dyn Fn(Url, urlx::Kind) -> String + Send + Sync>;

A :class:`RefSink` maps a normalized URL to the local reference that must appear
in the rewritten document, and reports that reference — enqueuing a page or
downloading an asset — as a side effect. Keeping the reporting in the sink is
what lets :mod:`grab.asset.html` and :mod:`grab.asset.css` stay ignorant of where
output lands on disk: they resolve a reference, take the string back, and paste
it into the document.

The Rust side passes the sink by ``Arc`` clone; in Python the same callable is
handed to each pass directly. Sinks must be callable more than once and must not
raise for a URL they cannot place — they return the local reference instead.
"""

from __future__ import annotations

from typing import Protocol

from grab import urlx

__all__ = ["RefSink"]


class RefSink(Protocol):
    """Maps a normalized URL to the local reference written into the document."""

    def __call__(self, url: urlx.Url, kind: urlx.Kind, /) -> str: ...
