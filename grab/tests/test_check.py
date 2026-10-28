"""Tests for the offline reference audit.

Port of ``mod tests`` in ``src/check.rs``. The Rust tests built throwaway
directories under the system temp dir; ``tmp_path`` gives the same isolation
with cleanup owned by pytest.
"""

from __future__ import annotations

from pathlib import Path

from grab import check
from grab.seen import CapturedResource, ResourceMeta


def test_resolver_handles_local_suffixes_and_escaping() -> None:
    resolved = check.resolve_reference("nested/page/index.html", "../../_grab/cdn/photo%20one.jpg?size=2#hero")
    assert resolved == check.Local(path="_grab/cdn/photo one.jpg", suffix="?size=2#hero")
    assert check.resolve_reference("index.html", "../../escape.jpg") == check.EscapesRoot()
    assert check.resolve_reference("nested/index.html", "#fragment") == check.Local(
        path="nested/index.html", suffix="#fragment"
    )
    assert check.resolve_reference("nested/index.html", "?x=1") == check.Local(
        path="nested/index.html", suffix="?x=1"
    )


def test_resolver_distinguishes_network_navigation_and_ignored_schemes() -> None:
    assert check.resolve_reference("index.html", "https://example.test/a") == check.Remote()
    assert check.resolve_reference("index.html", "//cdn.example.test/a") == check.Remote()
    assert check.resolve_reference("index.html", "HTTPS://cdn.example.test/a") == check.Remote()
    assert check.resolve_reference("index.html", "mailto:a@example.test") == check.Ignored()
    assert check.resolve_reference("index.html", "data:image/png;base64,AA") == check.Ignored()


def test_resolver_inverts_grab_relative_path_encoding_once() -> None:
    resolved = check.resolve_reference("nested/index.html", "../_grab/cdn/literal%25name.jpg")
    assert resolved == check.Local(path="_grab/cdn/literal%name.jpg", suffix="")
    resolved = check.resolve_reference("index.html", "_grab/cdn/space%20and%20snowman%E2%98%83.jpg")
    assert resolved == check.Local(path="_grab/cdn/space and snowman☃.jpg", suffix="")
    resolved = check.resolve_reference("index.html", "_grab/cdn/literal%252Fsegment.jpg")
    assert resolved == check.Local(path="_grab/cdn/literal%2Fsegment.jpg", suffix="")
    assert check.resolve_reference("nested/index.html", "/about/") == check.Local(path="about", suffix="")
    assert check.resolve_reference("nested/index.html", "./sibling.html") == check.Local(
        path="nested/sibling.html", suffix=""
    )


def test_check_distinguishes_broken_remote_resources_and_remote_navigation(tmp_path: Path) -> None:
    (tmp_path / "index.html").write_text(
        '<html><head><link rel="stylesheet" href="/app.css"></head><body>'
        '<a href="https://outside.test/page">offsite</a>'
        '<img src="https://cdn.test/image.jpg">'
        '<img src="missing.png">'
        '<a href="nested/">nested</a>'
        "</body></html>",
        encoding="utf-8",
    )
    (tmp_path / "app.css").write_text(".hero{background:url(../escape.png)}", encoding="utf-8")
    (tmp_path / "nested").mkdir()
    (tmp_path / "nested" / "index.html").write_text("<p>nested</p>", encoding="utf-8")

    report = check.check_with_options(tmp_path, True, visual_only=False)
    assert report.files_checked == 3
    assert report.broken_local_references() == 2
    assert report.remote_resource_dependencies() == 1
    assert report.external_navigation_links() == 1
    assert any(
        violation.reason == "missing-or-untracked-local-target" for violation in report.inventory.broken
    )
    assert any(violation.reason == "reference-escapes-mirror-root" for violation in report.inventory.broken)
    assert report.has_findings()


def test_check_is_visual_only_by_default(tmp_path: Path) -> None:
    """Metadata and ordinary navigation do not masquerade as visual gaps."""
    (tmp_path / "index.html").write_text(
        '<link rel="canonical" href="missing-canonical.html">'
        '<link rel="alternate" type="application/atom+xml" href="missing.atom">'
        '<link rel="stylesheet" href="missing.css">'
        '<a href="missing-page.html">page</a>'
        '<img src="missing.png">',
        encoding="utf-8",
    )

    report = check.check(tmp_path)

    assert report.visual_only
    assert [violation.resolved_target for violation in report.inventory.broken] == [
        "missing.css",
        "missing.png",
    ]


def test_check_can_include_non_visual_references(tmp_path: Path) -> None:
    (tmp_path / "index.html").write_text(
        '<link rel="canonical" href="missing-canonical.html">'
        '<a href="missing-page.html">page</a>',
        encoding="utf-8",
    )

    report = check.check_with_options(tmp_path, False, visual_only=False)

    assert not report.visual_only
    assert {violation.resolved_target for violation in report.inventory.broken} == {
        "missing-canonical.html",
        "missing-page.html",
    }


def test_check_excludes_remote_links_by_default(tmp_path: Path) -> None:
    """The default ``grab check`` mode is local-only: an ordinary external link
    is not a locality failure, but a missing local target still is."""
    (tmp_path / "index.html").write_text(
        '<a href="https://outside.test/page">offsite</a><img src="missing.png">',
        encoding="utf-8",
    )
    report = check.check(tmp_path)
    assert report.files_checked == 1
    assert report.broken_local_references() == 1
    assert report.remote_resource_dependencies() == 0
    assert report.external_navigation_links() == 0


def test_a_reference_holding_a_bare_ampersand_resolves_as_written(tmp_path: Path) -> None:
    """The audit reads the reference as written, not as a parser decodes it.

    Capture stores a resource under the name grab wrote it with — ``&``
    unescaped — so the audit has to resolve that same text. A parser resolves
    ``&copy`` to ``©`` before the audit sees it, and the file that is on disk
    gets reported as a broken reference.
    """
    (tmp_path / "_grab" / "cdn.test").mkdir(parents=True)
    (tmp_path / "_grab" / "cdn.test" / "x&copy.jpg").write_bytes(b"jpeg")
    (tmp_path / "index.html").write_text(
        '<img src="_grab/cdn.test/x&copy.jpg">'
        '<a href="_grab/cdn.test/x&copy.jpg?q=1&amp;page=2">same file, query form</a>',
        encoding="utf-8",
    )

    report = check.check(tmp_path)

    assert report.inventory.broken == []
    assert report.broken_local_references() == 0


def test_inspect_resources_reuses_the_audit_rules_for_manifest_resources(tmp_path: Path) -> None:
    """``inspect_resources`` is the finalizer's integrity boundary: it audits
    only manifest resources and always counts remote dependencies."""
    (tmp_path / "_grab" / "cdn.test").mkdir(parents=True)
    (tmp_path / "index.html").write_text(
        '<a href="https://outside.test/page">offsite</a>'
        '<img src="https://cdn.test/remote.jpg">'
        '<img src="_grab/cdn.test/photo.jpg">'
        '<link rel="stylesheet" href="_grab/cdn.test/style.css">',
        encoding="utf-8",
    )
    (tmp_path / "_grab" / "cdn.test" / "photo.jpg").write_bytes(b"jpeg")
    (tmp_path / "_grab" / "cdn.test" / "style.css").write_text(
        ".card{background:url(photo.jpg)}.missing{background:url(gone.png)}", encoding="utf-8"
    )
    resources = [
        CapturedResource(kind="page", key="https://site.test/", local_path="index.html", content_type="text/html"),
        CapturedResource(
            kind="asset",
            key="https://cdn.test/photo.jpg",
            local_path="_grab/cdn.test/photo.jpg",
            content_type="image/jpeg",
        ),
        CapturedResource(
            kind="asset",
            key="https://cdn.test/style.css",
            local_path="_grab/cdn.test/style.css",
            content_type="text/css",
        ),
    ]
    inventory = check.inspect_resources(tmp_path, resources)
    # Every target named by a saved reference, whether or not it exists.
    assert inventory.local_targets == {
        "_grab/cdn.test/photo.jpg",
        "_grab/cdn.test/style.css",
        "_grab/cdn.test/gone.png",
    }
    assert [violation.reason for violation in inventory.broken] == ["missing-or-untracked-local-target"]
    assert [violation.reason for violation in inventory.remote_resources] == ["remote-resource-dependency"]
    assert [violation.reason for violation in inventory.external_navigation] == ["remote-navigation-link"]
    assert inventory.remote_resources[0].raw_reference == "https://cdn.test/remote.jpg"


def test_manifest_backed_audit_uses_the_manifest_not_the_filesystem(tmp_path: Path) -> None:
    """A file that exists on disk but is not a manifest resource is still a
    broken reference: finalization's integrity report describes the mirror the
    manifest claims, not whatever happens to be lying around."""
    (tmp_path / "index.html").write_text('<img src="untracked.png">', encoding="utf-8")
    (tmp_path / "untracked.png").write_bytes(b"png")
    resources = [
        CapturedResource(kind="page", key="https://site.test/", local_path="index.html", content_type="text/html")
    ]
    inventory = check.inspect_resources(tmp_path, resources)
    assert [violation.resolved_target for violation in inventory.broken] == ["untracked.png"]


def test_check_walks_every_saved_file_not_just_the_manifest(tmp_path: Path) -> None:
    """``check`` audits the mirror on disk: a saved file that never reached a
    manifest is still a file, and a reference to it still resolves."""
    (tmp_path / "kept.html").write_text('<a href="also-kept.html">x</a>', encoding="utf-8")
    (tmp_path / "also-kept.html").write_text("<p>ok</p>", encoding="utf-8")
    report = check.check(tmp_path)
    assert report.files_checked == 2
    assert report.broken_local_references() == 0


def test_textual_resource_classification() -> None:
    """Finalization decides which manifest resources to rewrite through these."""
    page = CapturedResource(kind="page", key="k", local_path="index.html", content_type="text/html")
    stylesheet = CapturedResource(
        kind="asset", key="k", local_path="_grab/a/style.css", content_type="text/css"
    )
    image = CapturedResource(kind="asset", key="k", local_path="_grab/a/photo.jpg", content_type="image/jpeg")
    assert check.is_html_resource(page)
    assert check.is_textual_resource(page)
    assert not check.is_html_resource(stylesheet)
    assert check.is_textual_resource(stylesheet)
    assert not check.is_textual_resource(image)
    assert ResourceMeta().content_length is None
