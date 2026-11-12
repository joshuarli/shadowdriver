"""Tests for the narrow post-drain finalization stage.

Port of ``mod tests`` in ``src/finalize.rs``. The Rust suite read golden
fixtures from ``tests/fixtures``; the image fixtures here are generated with
Pillow instead, so each case states its own input:

* ``gradient_jpeg`` re-encodes far smaller as WebP (a beneficial conversion);
* ``noise_png`` is incompressible, so lossless WebP is *larger* and the source
  must be kept (the non-beneficial branch, distinct from a skip);
* ``solid_webp`` is already WebP bytes and must be renamed, never re-encoded;
* ``animated_png`` and ``oriented_jpeg`` are ineligible inputs.
"""

from __future__ import annotations

import io
import json
import random
from pathlib import Path

import pytest
from PIL import Image

from grab import finalize, status
from grab.asset import css, webp
from grab.seen import CapturedResource, ResourceMeta, Seen

_PHOTO_KEY = "https://cdn.test/photo.jpg"
_STYLE_KEY = "https://cdn.test/style.css"
_PAGE_KEY = "https://site.test/"
_PHOTO_DIR = "_grab/cdn.test"


def gradient_image(size: tuple[int, int]) -> Image.Image:
    """A structured RGB image that a lossy codec compresses well."""
    width, height = size
    image = Image.new("RGB", size)
    image.putdata(
        [((x * 30) % 256, (y * 30) % 256, (x * y * 7) % 256) for y in range(height) for x in range(width)]
    )
    return image


def gradient_jpeg(size: tuple[int, int] = (64, 64), quality: int = 95) -> bytes:
    """A real but highly compressible JPEG."""
    buffer = io.BytesIO()
    gradient_image(size).save(buffer, "JPEG", quality=quality)
    return buffer.getvalue()


def noise_png(size: tuple[int, int] = (16, 16), seed: int = 0) -> bytes:
    """Incompressible pixels: lossless WebP ends up larger than the PNG."""
    generator = random.Random(seed)
    image = Image.new("RGB", size)
    image.putdata(
        [
            (generator.randrange(256), generator.randrange(256), generator.randrange(256))
            for _ in range(size[0] * size[1])
        ]
    )
    buffer = io.BytesIO()
    image.save(buffer, "PNG")
    return buffer.getvalue()


def solid_webp() -> bytes:
    """Stand-in for the Rust suite's ``one-by-one.webp``."""
    buffer = io.BytesIO()
    Image.new("RGBA", (1, 1), (9, 8, 7, 255)).save(buffer, "WEBP")
    return buffer.getvalue()


def animated_png(size: tuple[int, int] = (8, 8)) -> bytes:
    frames = [
        Image.new("RGBA", size, (255, 0, 0, 255)),
        Image.new("RGBA", size, (0, 255, 0, 255)),
    ]
    buffer = io.BytesIO()
    frames[0].save(buffer, "PNG", save_all=True, append_images=frames[1:], duration=100, loop=0)
    return buffer.getvalue()


def oriented_jpeg(orientation: int, size: tuple[int, int] = (64, 64)) -> bytes:
    image = gradient_image(size)
    exif = Image.Exif()
    exif[0x0112] = orientation
    buffer = io.BytesIO()
    image.save(buffer, "JPEG", quality=95, exif=exif.tobytes())
    return buffer.getvalue()


def mirror_html(name: str) -> str:
    return (
        '<html><head><link rel="stylesheet" href="_grab/cdn.test/style.css">'
        f"<style>.hero{{background:url(_grab/cdn.test/{name})}}</style></head>"
        f'<body><a href="_grab/cdn.test/{name}">'
        f'<img src="_grab/cdn.test/{name}" srcset="_grab/cdn.test/{name} 1x"></a>'
        f'<div style="background:url(_grab/cdn.test/{name}#hero)"></div></body></html>'
    )


def tracked_mirror(
    root: Path,
    *,
    name: str = "photo.jpg",
    content_type: str = "image/jpeg",
    payload: bytes | None = None,
) -> Seen:
    """The same three-resource mirror the Rust ``tracked_mirror`` built."""
    (root / _PHOTO_DIR).mkdir(parents=True, exist_ok=True)
    (root / "index.html").write_text(mirror_html(name), encoding="utf-8")
    (root / _PHOTO_DIR / "style.css").write_text(f".card{{background:url({name})}}", encoding="utf-8")
    (root / _PHOTO_DIR / name).write_bytes(gradient_jpeg() if payload is None else payload)
    seen = Seen(0)
    seen.offer_page(_PAGE_KEY, _PAGE_KEY, 0, "", "seed")
    seen.mark_visited_meta(
        _PAGE_KEY,
        _PAGE_KEY,
        ResourceMeta(
            local_path="index.html",
            content_type="text/html",
            content_length=None,
            content_hash="page",
            etag=None,
            last_modified=None,
        ),
    )
    seen.offer_asset_url(_STYLE_KEY, _STYLE_KEY, "", "html")
    seen.mark_asset_done_meta(
        _STYLE_KEY,
        ResourceMeta(
            local_path=f"{_PHOTO_DIR}/style.css",
            content_type="text/css",
            content_length=None,
            content_hash="css",
            etag=None,
            last_modified=None,
        ),
    )
    seen.offer_asset_url(_PHOTO_KEY, _PHOTO_KEY, "", "html")
    seen.mark_asset_done_meta(
        _PHOTO_KEY,
        ResourceMeta(
            local_path=f"{_PHOTO_DIR}/{name}",
            content_type=content_type,
            content_length=None,
            content_hash="image",
            etag=None,
            last_modified=None,
        ),
    )
    return seen


def text(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def temporary_files(directory: Path) -> list[str]:
    return [entry.name for entry in directory.iterdir() if entry.name.startswith(".")]


def resource(key: str, local_path: str, content_type: str) -> CapturedResource:
    return CapturedResource(kind="asset", key=key, local_path=local_path, content_type=content_type)


def test_destination_disambiguates_extension_collisions_and_keeps_query_paths_distinct() -> None:
    resources = [
        resource("a", "_grab/a/foo.jpg", "image/jpeg"),
        resource("b", "_grab/a/foo.png", "image/png"),
        resource("c", "_grab/a/foo__q-one.jpg", "image/jpeg"),
    ]
    counts = finalize._preferred_destination_counts(resources)
    occupied: set[str] = set()
    assert "__src-" in finalize._destination_for("_grab/a/foo.jpg", "a", counts, occupied)
    assert "__src-" in finalize._destination_for("_grab/a/foo.png", "b", counts, occupied)
    assert (
        finalize._destination_for("_grab/a/foo__q-one.jpg", "c", counts, occupied) == "_grab/a/foo__q-one.webp"
    )
    assert finalize._preferred_destination("_grab/a/content-addressed-image") == (
        "_grab/a/content-addressed-image.webp"
    )


def test_report_is_machine_readable_and_stable() -> None:
    summary = finalize.FinalizationSummary(integrity_clean=True)
    report = finalize.integrity_json(summary, [])
    assert report.count("{") == report.count("}")
    assert report.rstrip().endswith("}")
    assert '"schema_version":1' in report
    assert '"integrity_clean":true' in report
    assert report.startswith('{\n"schema_version":1,')
    # ``grab status`` reads these fields by scanning for ``"key":value``, so no
    # space may follow any colon.
    for key in (
        "image_candidates",
        "images_converted",
        "images_kept_original",
        "images_skipped",
        "bytes_before",
        "bytes_after",
        "bytes_saved",
        "broken_local_references",
        "remote_resource_dependencies",
        "external_navigation_count",
        "policy_excluded_references",
        "violations",
    ):
        assert f'"{key}":' in report
    assert ": " not in report
    assert finalize.json_escape('quote" slash\\\b\f\n\r\t\x1f') == 'quote\\" slash\\\\\\b\\f\\n\\r\\t\\u001f'


def test_candidate_selection_accepts_uppercase_extension_when_bytes_are_an_image(tmp_path: Path) -> None:
    (tmp_path / _PHOTO_DIR).mkdir(parents=True)
    payload = gradient_jpeg()
    (tmp_path / _PHOTO_DIR / "PHOTO.JPG").write_bytes(payload)
    (tmp_path / _PHOTO_DIR / "content-addressed-image").write_bytes(payload)
    resources = [
        resource("https://cdn.test/PHOTO.JPG", "_grab/cdn.test/PHOTO.JPG", "image/jpeg"),
        resource("https://cdn.test/content-addressed-image", "_grab/cdn.test/content-addressed-image", "image/jpeg"),
    ]
    referenced = {"_grab/cdn.test/PHOTO.JPG", "_grab/cdn.test/content-addressed-image"}
    assert finalize._image_candidates(tmp_path, resources, referenced) == resources


def test_rewrite_html_covers_localized_image_reference_forms_without_touching_unmapped_urls(
    tmp_path: Path,
) -> None:
    destination = tmp_path / _PHOTO_DIR / "photo.webp"
    destination.parent.mkdir(parents=True)
    destination.write_bytes(solid_webp())
    mapping = {f"{_PHOTO_DIR}/photo.jpg": f"{_PHOTO_DIR}/photo.webp"}
    input_ = (
        '<html><head><link rel="icon" href="../_grab/cdn.test/photo.jpg?icon=1">'
        "<style>.x{background:url(../_grab/cdn.test/photo.jpg#style)}</style></head><body>"
        '<a href="../_grab/cdn.test/photo.jpg#link">'
        '<img src="../_grab/cdn.test/photo.jpg" srcset="../_grab/cdn.test/photo.jpg 400w,'
        ' ../_grab/cdn.test/other.jpg 800w"></a>'
        '<source src="../_grab/cdn.test/photo.jpg" srcset="../_grab/cdn.test/photo.jpg 2x">'
        '<video poster="../_grab/cdn.test/photo.jpg#poster"></video>'
        '<object data="../_grab/cdn.test/photo.jpg"></object>'
        '<svg><image href="../_grab/cdn.test/photo.jpg"></image></svg>'
        '<div style="background:url(../_grab/cdn.test/photo.jpg#inline)"></div></body></html>'
    )
    output = finalize._rewrite_html(input_, tmp_path, "nested/index.html", mapping)
    assert "../_grab/cdn.test/photo.webp?icon=1" in output
    assert "../_grab/cdn.test/photo.webp#link" in output
    assert "../_grab/cdn.test/photo.webp 400w, ../_grab/cdn.test/other.jpg 800w" in output
    assert "../_grab/cdn.test/photo.webp 2x" in output
    assert "../_grab/cdn.test/photo.webp#poster" in output
    assert "../_grab/cdn.test/photo.webp#style" in output
    assert "../_grab/cdn.test/photo.webp#inline" in output
    assert "../_grab/cdn.test/other.jpg 800w" in output
    # The rewritten forms match the committed golden mirror's spelling: CSS
    # references are normalized to double quotes, and the attribute's own
    # quotes are entity-escaped in place.
    assert '<style>.x{background:url("../_grab/cdn.test/photo.webp#style")}</style>' in output
    assert 'style="background:url(&quot;../_grab/cdn.test/photo.webp#inline&quot;)"' in output
    # Nothing outside the rewritten attribute values moves.
    assert output.startswith('<html><head><link rel="icon" href=')
    assert "<video poster=" in output
    assert "</video>" in output


def test_a_reference_holding_a_bare_ampersand_is_rewritten_as_written(tmp_path: Path) -> None:
    """The value rewritten is the one in the source, not the parser's.

    Capture writes a reference with ``&`` unescaped
    (``escape_double_quotes_only``), so ``x&copy`` is the name on disk, and
    lol-html's ``get_attribute`` hands the rewriter that same text. A parser's
    value resolves ``&copy`` to ``©`` first — a name that matches no file — so
    the reference, and the WebP rewrite of it, would be left behind.

    The rewritten attribute is what lol-html serializes for a mutated one: the
    source spelling of the name, double quotes, ``&`` unescaped.
    """
    destination = tmp_path / _PHOTO_DIR / "x.webp"
    destination.parent.mkdir(parents=True)
    destination.write_bytes(solid_webp())
    mapping = {f"{_PHOTO_DIR}/x&copy": f"{_PHOTO_DIR}/x.webp"}
    input_ = (
        f'<img src="{_PHOTO_DIR}/x&copy" alt="&copy; 2026">'
        f"<a href='{_PHOTO_DIR}/x&copy?q=1&copy'>x</a>"
        f"<IMG SRC={_PHOTO_DIR}/x&copy>"
    )

    output = finalize._rewrite_html(input_, tmp_path, "index.html", mapping)

    assert f'<img src="{_PHOTO_DIR}/x.webp" alt="&copy; 2026">' in output
    assert f'<a href="{_PHOTO_DIR}/x.webp?q=1&copy">x</a>' in output
    # A single-quoted or unquoted attribute leaves double-quoted, and the tag
    # and attribute keep the case they were written with.
    assert f"<IMG SRC=\"{_PHOTO_DIR}/x.webp\">" in output
    assert output.count("x.webp") == 3


def test_corrupt_jpeg_is_retained_without_moving_its_references(tmp_path: Path) -> None:
    seen = tracked_mirror(tmp_path, payload=b"\xff\xd8\xff\xe0not-a-real-jpeg")
    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 0
    assert summary.images_skipped == 1
    assert (tmp_path / _PHOTO_DIR / "photo.jpg").is_file()
    assert not (tmp_path / _PHOTO_DIR / "photo.webp").exists()
    assert "photo.jpg" in text(tmp_path / "index.html")


def test_mislabeled_webp_is_normalized_without_reencoding(tmp_path: Path) -> None:
    seen = tracked_mirror(tmp_path, payload=solid_webp())
    original = solid_webp()
    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 1
    assert summary.bytes_saved == 0
    assert (tmp_path / _PHOTO_DIR / "photo.webp").read_bytes() == original
    assert not (tmp_path / _PHOTO_DIR / "photo.jpg").exists()
    assert seen.asset_local_path(_PHOTO_KEY) == f"{_PHOTO_DIR}/photo.webp"


def test_unproven_webp_does_not_take_ownership_of_original(tmp_path: Path) -> None:
    seen = tracked_mirror(tmp_path)
    source = (tmp_path / _PHOTO_DIR / "photo.jpg").read_bytes()
    result = webp.encode_webp(source)
    assert isinstance(result, webp.Encoded)
    (tmp_path / _PHOTO_DIR / "photo.webp").write_bytes(result.image.bytes)
    for path in (tmp_path / "index.html", tmp_path / _PHOTO_DIR / "style.css"):
        path.write_text(text(path).replace("photo.jpg", "photo.webp"), encoding="utf-8")

    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 0
    assert not summary.integrity_clean
    assert (tmp_path / _PHOTO_DIR / "photo.jpg").read_bytes() == source
    assert seen.asset_local_path(_PHOTO_KEY) == f"{_PHOTO_DIR}/photo.jpg"


def test_finalization_rewrites_exact_local_references_and_is_idempotent(tmp_path: Path) -> None:
    seen = tracked_mirror(tmp_path)
    source_size = (tmp_path / _PHOTO_DIR / "photo.jpg").stat().st_size
    first = finalize.run(tmp_path, seen)
    assert first.images_converted == 1
    assert first.integrity_clean
    assert first.bytes_before == source_size
    assert first.bytes_saved > 0
    assert seen.asset_local_path(_PHOTO_KEY) == f"{_PHOTO_DIR}/photo.webp"
    assert (tmp_path / _PHOTO_DIR / "photo.webp").is_file()
    assert not (tmp_path / _PHOTO_DIR / "photo.jpg").exists()
    html = text(tmp_path / "index.html")
    css = text(tmp_path / _PHOTO_DIR / "style.css")
    assert "photo.jpg" not in html
    assert "photo.webp 1x" in html
    assert "photo.webp#hero" in html
    assert "photo.webp" in css
    assert (tmp_path / "_grab/diagnostics/integrity.json").is_file()
    before = (tmp_path / "index.html").read_bytes()
    second = finalize.run(tmp_path, seen)
    assert second.images_converted == 0
    assert second.integrity_clean
    assert before == (tmp_path / "index.html").read_bytes()


def test_non_beneficial_conversion_keeps_the_original_bytes_and_references(tmp_path: Path) -> None:
    """An eligible image whose WebP is not strictly smaller is kept: the
    published artifact would only cost bytes."""
    payload = noise_png()
    encoded = webp.encode_webp(payload)
    assert isinstance(encoded, webp.Encoded)
    assert webp.is_smaller(encoded.image.bytes, payload) is False
    seen = tracked_mirror(tmp_path, name="photo.png", content_type="image/png", payload=payload)
    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 0
    assert summary.images_skipped == 0
    assert summary.images_kept_original == 1
    assert (tmp_path / _PHOTO_DIR / "photo.png").read_bytes() == payload
    assert not (tmp_path / _PHOTO_DIR / "photo.webp").exists()
    assert "photo.png" in text(tmp_path / "index.html")
    assert "photo.png" in text(tmp_path / _PHOTO_DIR / "style.css")


def test_animated_png_is_retained_without_touching_its_references(tmp_path: Path) -> None:
    seen = tracked_mirror(tmp_path, name="photo.png", content_type="image/png", payload=animated_png())
    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 0
    assert summary.images_skipped == 1
    assert (tmp_path / _PHOTO_DIR / "photo.png").is_file()
    assert not (tmp_path / _PHOTO_DIR / "photo.webp").exists()
    assert "photo.png" in text(tmp_path / "index.html")


def test_exif_oriented_jpeg_is_retained_but_a_default_orientation_converts(tmp_path: Path) -> None:
    oriented = tracked_mirror(tmp_path / "oriented", payload=oriented_jpeg(6))
    summary = finalize.run(tmp_path / "oriented", oriented)
    assert summary.images_converted == 0
    assert summary.images_skipped == 1
    assert (tmp_path / "oriented" / _PHOTO_DIR / "photo.jpg").is_file()

    upright = tracked_mirror(tmp_path / "upright", payload=oriented_jpeg(1))
    assert finalize.run(tmp_path / "upright", upright).images_converted == 1


def test_source_survives_when_a_reference_cannot_be_moved(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """A conversion whose old path is still referenced after the rewrite keeps
    the original file *and* the original manifest record."""
    seen = tracked_mirror(tmp_path)
    real_mapping = finalize._mapped_reference

    def refusing(root: Path, file: str, raw: str, mapping: dict[str, str]) -> str | None:
        if "photo.jpg" in raw:
            return None  # pretend this reference form was not recognized
        return real_mapping(root, file, raw, mapping)

    monkeypatch.setattr(finalize, "_mapped_reference", refusing)
    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 0
    assert summary.images_kept_original == 1
    assert (tmp_path / _PHOTO_DIR / "photo.jpg").is_file()
    assert seen.asset_local_path(_PHOTO_KEY) == f"{_PHOTO_DIR}/photo.jpg"
    assert "photo.jpg" in text(tmp_path / "index.html")


def test_a_failed_publish_does_not_move_any_reference(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    seen = tracked_mirror(tmp_path)
    html_before = (tmp_path / "index.html").read_bytes()
    css_before = (tmp_path / _PHOTO_DIR / "style.css").read_bytes()
    real_publish = finalize._atomic_write

    def failing_publish(root: Path, relative: str, data: bytes) -> None:
        if relative.endswith(".webp"):
            raise finalize.FinalizeError(f"create {relative}: disk full")
        real_publish(root, relative, data)

    monkeypatch.setattr(finalize, "_atomic_write", failing_publish)
    with pytest.raises(finalize.FinalizeError):
        finalize.run(tmp_path, seen)
    assert (tmp_path / "index.html").read_bytes() == html_before
    assert (tmp_path / _PHOTO_DIR / "style.css").read_bytes() == css_before
    assert not (tmp_path / _PHOTO_DIR / "photo.webp").exists()
    assert (tmp_path / _PHOTO_DIR / "photo.jpg").is_file()


def test_references_move_only_after_the_artifact_is_durable(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    seen = tracked_mirror(tmp_path)
    observed: list[tuple[bool, bool, str | None]] = []
    real_unlink = finalize._unlink

    def recording_unlink(root: Path, relative: str) -> None:
        observed.append(
            (
                (tmp_path / _PHOTO_DIR / "photo.webp").is_file(),
                "photo.jpg" not in text(tmp_path / "index.html"),
                seen.asset_local_path(_PHOTO_KEY),
            )
        )
        real_unlink(root, relative)

    monkeypatch.setattr(finalize, "_unlink", recording_unlink)
    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 1
    assert observed == [(True, True, f"{_PHOTO_DIR}/photo.webp")]


def test_publish_is_atomic_and_leaves_no_temporary_files(tmp_path: Path) -> None:
    seen = tracked_mirror(tmp_path)
    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 1
    assert list(temporary_files(tmp_path)) == []
    assert list(temporary_files(tmp_path / _PHOTO_DIR)) == []
    assert list(temporary_files(tmp_path / "_grab/diagnostics")) == []


def test_atomic_write_keeps_the_previous_artifact_when_the_rename_fails(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    target = tmp_path / "photo.webp"
    target.write_bytes(b"old")

    def failing_rename(source: str, destination: str, **kwargs: object) -> None:
        raise OSError("disk full")

    monkeypatch.setattr(finalize.mirror.os, "replace", failing_rename)
    with pytest.raises(finalize.FinalizeError, match="rename"):
        finalize._atomic_write(tmp_path, "photo.webp", b"new")
    assert target.read_bytes() == b"old"


def test_atomic_write_refuses_an_unwritable_destination(tmp_path: Path) -> None:
    blocker = tmp_path / "photo.webp"
    blocker.write_bytes(b"old")
    with pytest.raises(finalize.FinalizeError, match="open parent"):
        finalize._atomic_write(tmp_path, "photo.webp/nested.webp", b"new")
    assert blocker.read_bytes() == b"old"


def test_integrity_report_rejects_a_symlink_parent(tmp_path: Path) -> None:
    outside = tmp_path.parent / f"{tmp_path.name}-outside"
    outside.mkdir()
    (tmp_path / "_grab").symlink_to(outside, target_is_directory=True)

    with pytest.raises(finalize.FinalizeError):
        finalize._write_report(
            tmp_path,
            finalize.FinalizationSummary(),
            finalize.check.ReferenceInventory(),
        )

    assert list(outside.iterdir()) == []


def test_already_finalized_documents_are_byte_preserved() -> None:
    """Finalization must not reformat what it does not rewrite.

    The committed golden mirror is what the Rust implementation produced; with
    nothing left to map, both the HTML and the CSS passes have to return it
    byte for byte, including its already-normalized ``<style>`` block.
    """
    expected = Path(__file__).parent / "fixtures/golden/finalization/expected"
    index = (expected / "index.html").read_text(encoding="utf-8")
    assert finalize._rewrite_html(index, expected, "index.html", {}) == index
    stylesheet = (expected / "_grab/finalization.golden.localhost/style.css").read_text(encoding="utf-8")
    assert css.map_references(stylesheet, lambda raw: None) == stylesheet


def test_integrity_report_is_valid_json_carrying_the_audit(tmp_path: Path) -> None:
    seen = tracked_mirror(tmp_path)
    (tmp_path / "index.html").write_text(
        mirror_html("photo.jpg") + '<a href="missing%22quoted.html">x</a>', encoding="utf-8"
    )
    summary = finalize.run(tmp_path, seen)
    assert summary.images_converted == 1
    assert summary.broken_local_references == 1
    assert summary.remote_resource_dependencies == 0
    assert not summary.integrity_clean
    assert summary.report_path == "_grab/diagnostics/integrity.json"
    parsed = json.loads(text(tmp_path / summary.report_path))
    assert parsed["schema_version"] == 1
    assert parsed["images_converted"] == 1
    assert parsed["broken_local_references"] == 1
    assert parsed["integrity_clean"] is False
    assert parsed["violations"] == [
        {
            "containing_file": "index.html",
            "reference_class": "navigation",
            "raw_reference": "missing%22quoted.html",
            "resolved_target": 'missing"quoted.html',
            "reason": "missing-or-untracked-local-target",
        }
    ]
    # ``grab status`` scans this file rather than parsing it; the two must agree.
    reported = status.load_finalization_status(tmp_path / summary.report_path)
    assert reported is not None
    assert reported.images_converted == summary.images_converted
    assert reported.broken_local_references == summary.broken_local_references
    assert reported.bytes_saved == summary.bytes_saved
    assert reported.integrity_clean is False


def test_failed_summary_records_the_infrastructure_error() -> None:
    summary = finalize.FinalizationSummary.failed("boom")
    assert summary.infrastructure_error == "boom"
    assert not summary.integrity_clean
    assert summary.report_path == ""
    assert finalize.FinalizationSummary().percent_saved() == 0.0
    saved = finalize.FinalizationSummary(bytes_before=4, bytes_saved=1)
    assert saved.percent_saved() == 25.0


def test_independent_webp_cannot_replace_same_basename_png(tmp_path: Path) -> None:
    original = noise_png()
    seen = tracked_mirror(tmp_path, name="photo.png", content_type="image/png", payload=original)
    independent = solid_webp()
    (tmp_path / _PHOTO_DIR / "photo.webp").write_bytes(independent)
    other = "https://cdn.test/photo.webp"
    seen.offer_asset_url(other, other, "", "html")
    seen.mark_asset_done_meta(other, ResourceMeta(local_path=f"{_PHOTO_DIR}/photo.webp", content_type="image/webp"))
    for path in (tmp_path / "index.html", tmp_path / _PHOTO_DIR / "style.css"):
        path.write_text(text(path).replace("photo.png", "photo.webp"))
    summary = finalize.run(tmp_path, seen)
    assert summary.integrity_clean
    assert (tmp_path / _PHOTO_DIR / "photo.png").read_bytes() == original
    assert (tmp_path / _PHOTO_DIR / "photo.webp").read_bytes() == independent
    assert seen.asset_local_path(_PHOTO_KEY) == f"{_PHOTO_DIR}/photo.png"
