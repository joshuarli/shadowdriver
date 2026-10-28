"""Unit tests for the golden fixture harness itself.

Ports of the ``#[cfg(test)]`` modules inside ``tests/support/golden_server.rs``
and ``tests/support/golden_snapshot.rs``. They exercise the harness's own
guarantees — the frozen clock, path containment, banner normalization, and the
diagnostics a mismatch reports — so a broken harness cannot quietly make a
golden comparison pass. None of them need a browser.
"""

from __future__ import annotations

from pathlib import Path

import pytest
from support import golden_server, golden_snapshot
from support.golden_snapshot import GoldenSnapshotError


def test_date_prelude_freezes_implicit_dates_only() -> None:
    """Port of ``golden_server.rs::date_prelude_freezes_implicit_dates_only``.

    Only the *implicit* clock is frozen: ``Date.now()`` and a zero-argument
    ``new Date()`` return the frozen epoch, while an explicit argument is passed
    through to the native constructor. A fixture rendering a literal date must
    keep rendering that literal date.
    """
    prelude = golden_server._DETERMINISM_PRELUDE

    assert "<script data-golden-determinism>" in prelude
    assert f"const epoch={golden_server.FROZEN_EPOCH_MILLIS}" in prelude

    # The implicit forms are pinned to the epoch...
    assert "args.length?args:[epoch]" in prelude, "a zero-argument Date must use the epoch"
    assert "FrozenDate.now=()=>epoch" in prelude, "Date.now must be pinned"

    # ...while the explicit constructor still defers to the native one.
    assert "new NativeDate(...(args.length?args:[epoch]))" in prelude
    assert "FrozenDate.parse=NativeDate.parse" in prelude
    assert "FrozenDate.UTC=NativeDate.UTC" in prelude

    # It is injected into <head>, not merely prepended, so a document's own
    # scripts still observe the freeze.
    injected = golden_server._inject_determinism_prelude(
        "<!doctype html><html><head><title>t</title></head><body></body></html>"
    )
    assert injected.index(prelude) < injected.index("<title>")


def test_file_resolution_rejects_parent_traversal(tmp_path: Path) -> None:
    """Port of ``golden_server.rs::file_resolution_rejects_parent_traversal``.

    A fixture origin serves only files beneath ``<fixture root>/hosts/<host>/``;
    a traversal attempt must resolve to nothing rather than escaping that tree.
    """
    fixture_root = tmp_path
    host_root = fixture_root / "hosts" / "example.golden.localhost"
    (host_root / "nested").mkdir(parents=True)
    (host_root / "index.html").write_text("ok")
    (host_root / "nested" / "page.html").write_text("ok")
    (fixture_root / "secret.txt").write_text("secret")

    resolve = golden_server._resolve_file

    assert resolve(fixture_root, "example.golden.localhost", "/") == host_root / "index.html"
    assert resolve(fixture_root, "example.golden.localhost", "/nested/page.html") == host_root / "nested" / "page.html"
    assert resolve(fixture_root, "example.golden.localhost", "/nested/") == host_root / "nested" / "index.html"

    # Traversal is rejected outright rather than resolved-and-escaped.
    assert resolve(fixture_root, "example.golden.localhost", "/../secret.txt") is None
    assert resolve(fixture_root, "example.golden.localhost", "/../../etc/passwd") is None
    assert resolve(fixture_root, "example.golden.localhost", "/nested/../../secret.txt") is None

    # The Host header is a single safe path component too: the Rust resolver
    # joins it straight into the tree, so containment is enforced on both halves.
    assert resolve(fixture_root, "../hosts", "/index.html") is None
    assert resolve(fixture_root, "a/b", "/index.html") is None


def test_mismatch_reports_first_byte_and_hashes() -> None:
    """Port of ``golden_snapshot.rs::mismatch_reports_first_byte_and_hashes``.

    The failure has to say *where* and *what*, or a one-byte rewrite is
    indistinguishable from a full re-serialization.
    """
    with pytest.raises(GoldenSnapshotError) as raised:
        golden_snapshot.compare_snapshots(
            "example",
            [("index.html", b"abcdef"), ("gone.html", b"x")],
            [("index.html", b"abcXef"), ("new.html", b"y")],
        )

    message = str(raised.value)
    assert "index.html" in message
    assert "3" in message, "the first differing byte offset must be reported"
    assert golden_snapshot._sha256(b"abcdef")[:12] in message
    assert golden_snapshot._sha256(b"abcXef")[:12] in message
    assert "new.html" in message, "added paths are reported"
    assert "gone.html" in message, "removed paths are reported"


def test_normalizes_only_the_grab_banner_value() -> None:
    """Port of ``golden_snapshot.rs::normalizes_only_the_grab_banner_value``.

    Only the origin inside grab's own provenance comment is replaced. Any other
    occurrence of the same URL in the document is content and must survive — a
    blanket substitution would hide a real difference.
    """
    origin = "http://example.golden.localhost:41234"
    body = (
        f"<html><!-- cloned by grab from {origin} --><head></head>"
        f'<body><a href="{origin}/other">kept</a></body></html>'
    ).encode()

    normalized = golden_snapshot.normalize_grab_banner([("index.html", body)])
    text = normalized[0][1].decode()

    assert "{{GRAB_ORIGIN}}" in text
    assert f'href="{origin}/other"' in text, "the document's own references are content"
    # Exactly one substitution: the banner.
    assert text.count("{{GRAB_ORIGIN}}") == 1

    # A file with no banner is returned unchanged.
    untouched = golden_snapshot.normalize_grab_banner([("a.css", b"body{color:red}")])
    assert untouched == [("a.css", b"body{color:red}")]
