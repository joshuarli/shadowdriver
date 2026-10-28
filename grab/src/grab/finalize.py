"""The narrow, automatic final mirror stage.

Port of ``src/finalize.rs``. Capture continues to use ``urlx`` as the
URL-to-filesystem contract. Only after all crawl work has drained do we inspect
manifest-backed artifacts, convert useful images, update exact local
references, and audit the result.

The order of operations is the contract:

1. a prior interrupted run's staged state is recognized first, so resume
   converges instead of reporting the published WebP as a broken reference;
2. a candidate is converted only when the encoder says it is eligible and the
   result is strictly smaller, and the artifact is published atomically
   (temporary file in the destination directory, ``fsync``, rename);
3. exact local references move only after every final artifact is durable;
4. an artifact whose old path is still referenced after the rewrite is left in
   place and keeps the original manifest record;
5. ``_grab/diagnostics/integrity.json`` records the totals and the audit.

``run`` raises :class:`FinalizeError` where the Rust version returned
``Err(String)``; the caller records it with :meth:`FinalizationSummary.failed`,
exactly as ``src/cloner.rs:1406`` did.

This stage is deliberately narrow: no HTML minification, translation,
CSS/font optimization, element removal, or general postprocessing.
"""

from __future__ import annotations

import hashlib
import logging
import string
from dataclasses import dataclass
from html.parser import HTMLParser
from pathlib import Path
from typing import TYPE_CHECKING

from grab import check, mirror, urlx
from grab.asset import css, html, webp
from grab.seen import ResourceMeta

if TYPE_CHECKING:
    from collections.abc import Mapping, Sequence

    from grab.check import Violation
    from grab.seen import CapturedResource, Seen

_log = logging.getLogger(__name__)

_ASCII_LOWER_TABLE = str.maketrans(string.ascii_uppercase, string.ascii_lowercase)

# Every element the reference rewrite visits, grouped the way the Rust element
# handlers were registered (``src/finalize.rs:402``).
_REWRITE_HREF_TAGS = frozenset({"a", "area", "link", "image", "feimage", "use"})
_REWRITE_SRC_TAGS = frozenset({"img", "source", "iframe", "frame", "video", "audio", "track", "embed"})
_REWRITE_SRCSET_TAGS = frozenset({"img", "source"})


class FinalizeError(RuntimeError):
    """Finalization could not be completed.

    Port of the ``Err(String)`` half of ``finalize::run``'s ``Result``; the
    message is the same diagnostic the Rust call site recorded as a
    ``finalization`` failure.
    """


@dataclass(slots=True)
class FinalizationSummary:
    """What one finalization pass did (``src/finalize.rs:26``)."""

    image_candidates: int = 0
    images_converted: int = 0
    images_kept_original: int = 0
    images_skipped: int = 0
    bytes_before: int = 0
    bytes_after: int = 0
    bytes_saved: int = 0
    broken_local_references: int = 0
    remote_resource_dependencies: int = 0
    external_navigation_count: int = 0
    # Always 0: the original implementation declared and serialized this
    # field but never incremented it, and the port is faithful to that.
    # Do not wire it up without deciding what it should count.
    policy_excluded_references: int = 0
    integrity_clean: bool = False
    report_path: str = ""
    infrastructure_error: str | None = None

    @classmethod
    def failed(cls, reason: str) -> FinalizationSummary:
        """A summary for a pass that could not run to completion."""
        return cls(integrity_clean=False, infrastructure_error=reason)

    def percent_saved(self) -> float:
        if self.bytes_before == 0:
            return 0.0
        return self.bytes_saved * 100.0 / self.bytes_before


@dataclass(slots=True)
class _Conversion:
    """One artifact replacement, pending or recovered."""

    key: str
    source: str
    destination: str
    bytes: bytes
    was_encoded: bool


def run(root: Path, seen: Seen) -> FinalizationSummary:
    """Execute finalization synchronously after the crawl queues have drained.

    A single encoder at a time is intentionally conservative: compressed input
    can expand dramatically while decoded, and finalization must remain
    bounded.
    """
    try:
        return _run(root, seen)
    except check.CheckError as error:
        # The audit boundary reports through the same channel as every other
        # finalization failure, preserving the Rust message.
        raise FinalizeError(str(error)) from error


def _run(root: Path, seen: Seen) -> FinalizationSummary:
    resources = seen.completed_resources()
    initial = check.inspect_resources(root, resources)
    summary = FinalizationSummary()
    # A prior process may have published a WebP and rewritten one or more
    # files before it reached the manifest update. Recognize that safe staged
    # state first so resume converges instead of treating the WebP as an
    # untracked broken reference.
    conversions = _recover_interrupted_conversions(root, resources, initial.local_targets)
    recovered_sources = {conversion.source for conversion in conversions}
    for conversion in conversions:
        summary.image_candidates += 1
        summary.bytes_before += _file_size(root, conversion.source)
    candidates = [
        resource
        for resource in _image_candidates(root, resources, initial.local_targets)
        if resource.local_path not in recovered_sources
    ]
    occupied = {resource.local_path for resource in resources}
    preferred_counts = _preferred_destination_counts(candidates)

    for resource in candidates:
        summary.image_candidates += 1
        source_path = check.mirror_file(root, resource.local_path)
        try:
            source_bytes = mirror.read_bytes(root, resource.local_path)
        except OSError as error:
            summary.images_skipped += 1
            summary.images_kept_original += 1
            _log.warning("cannot read image for finalization: %s: %s", source_path, error)
            continue
        summary.bytes_before += len(source_bytes)
        destination = _destination_for(
            resource.local_path,
            resource.key,
            preferred_counts,
            occupied,
        )
        result = webp.encode_webp(source_bytes)
        match result:
            case webp.Encoded(image=encoded) if webp.is_smaller(encoded.bytes, source_bytes):
                _atomic_write(root, destination, encoded.bytes)
                conversions.append(
                    _Conversion(
                        key=resource.key,
                        source=resource.local_path,
                        destination=destination,
                        bytes=encoded.bytes,
                        was_encoded=True,
                    )
                )
            case webp.AlreadyWebp():
                # A mislabelled WebP must be normalized to its real extension,
                # but never decoded/re-encoded. It has no size-saving claim.
                _atomic_write(root, destination, source_bytes)
                conversions.append(
                    _Conversion(
                        key=resource.key,
                        source=resource.local_path,
                        destination=destination,
                        bytes=source_bytes,
                        was_encoded=False,
                    )
                )
            case webp.Encoded():
                summary.images_kept_original += 1
                summary.bytes_after += len(source_bytes)
            case webp.Skipped(reason=reason):
                summary.images_skipped += 1
                summary.images_kept_original += 1
                summary.bytes_after += len(source_bytes)
                _log.debug("image optimization skipped: %s: %s", source_path, reason)

    mapping = {conversion.source: conversion.destination for conversion in conversions}
    if mapping:
        _rewrite_references(root, resources, mapping)

    # Only a conversion whose old artifact is no longer referenced becomes the
    # manifest's final representation. If a future URL-bearing form was not
    # recognized, retaining both files is safer than declaring the source gone.
    after_rewrite = check.inspect_resources(root, resources)
    for conversion in conversions:
        if conversion.source in after_rewrite.local_targets:
            summary.images_kept_original += 1
            summary.bytes_after += _file_size(root, conversion.source)
            continue
        check.mirror_file(root, conversion.destination)
        size = len(conversion.bytes)
        digest = _sha256_hex(conversion.bytes)
        seen.mark_asset_finalized(
            conversion.key,
            ResourceMeta(
                local_path=conversion.destination,
                content_type="image/webp",
                content_length=size,
                content_hash=digest,
                etag=None,
                last_modified=None,
            ),
        )
        summary.images_converted += 1
        summary.bytes_after += size
        if conversion.was_encoded:
            saved = _file_size(root, conversion.source) - size
            summary.bytes_saved += max(saved, 0)
        # The destination was atomically published before any reference moved.
        # A failed removal merely leaves a harmless stale source, never a bad
        # reference or a false manifest record.
        _unlink(root, conversion.source)
        assert mirror.is_file(root, conversion.destination)  # debug_assert! in the Rust version

    final_resources = seen.completed_resources()
    integrity = check.inspect_resources(root, final_resources)
    summary.broken_local_references = len(integrity.broken)
    summary.remote_resource_dependencies = len(integrity.remote_resources)
    summary.external_navigation_count = len(integrity.external_navigation)
    summary.integrity_clean = summary.broken_local_references == 0 and summary.remote_resource_dependencies == 0
    summary.report_path = "_grab/diagnostics/integrity.json"
    _write_report(root, summary, integrity)
    return summary


def _image_candidates(
    root: Path,
    resources: Sequence[CapturedResource],
    referenced: set[str],
) -> list[CapturedResource]:
    """Manifest-backed, currently referenced image artifacts (``src/finalize.rs:220``)."""
    candidates = []
    for resource in resources:
        if resource.kind != "asset" or resource.local_path not in referenced:
            continue
        if not _nominal_image_resource(resource):
            continue
        check.mirror_file(root, resource.local_path)
        try:
            data = mirror.read_bytes(root, resource.local_path)
        except OSError:
            continue
        if webp.sniff(data) in (webp.ImageFormat.JPEG, webp.ImageFormat.PNG, webp.ImageFormat.WEBP):
            candidates.append(resource)
    return candidates


def _nominal_image_resource(resource: CapturedResource) -> bool:
    """Whether the manifest says this artifact is a JPEG or PNG."""
    _, dot, extension = resource.local_path.rpartition(".")
    if dot and extension.lower() in ("jpg", "jpeg", "png"):
        return True
    return resource.content_type.startswith("image/jpeg") or resource.content_type.startswith("image/png")


def _recover_interrupted_conversions(
    root: Path,
    resources: Sequence[CapturedResource],
    referenced: set[str],
) -> list[_Conversion]:
    """Conversions a previous process published but did not record."""
    recovered: list[_Conversion] = []
    for resource in resources:
        if (
            resource.kind != "asset"
            or resource.local_path in referenced
            or not _nominal_image_resource(resource)
        ):
            continue
        check.mirror_file(root, resource.local_path)
        try:
            source_bytes = mirror.read_bytes(root, resource.local_path)
        except OSError:
            continue
        source_format = webp.sniff(source_bytes)
        if source_format not in (webp.ImageFormat.JPEG, webp.ImageFormat.PNG, webp.ImageFormat.WEBP):
            continue
        for destination in _recovery_destinations(resource.local_path, resource.key):
            if destination not in referenced:
                continue
            try:
                data = mirror.read_bytes(root, destination)
            except OSError:
                continue
            if webp.sniff(data) is not webp.ImageFormat.WEBP:
                continue
            recovered.append(
                _Conversion(
                    key=resource.key,
                    source=resource.local_path,
                    destination=destination,
                    bytes=data,
                    # A JPEG/PNG source plus a durable, referenced WebP is the
                    # exact state left by an interrupted successful conversion.
                    # A mislabelled WebP remains a normalization, not a saving.
                    was_encoded=source_format is not webp.ImageFormat.WEBP,
                )
            )
            break
    return recovered


def _recovery_destinations(source: str, key: str) -> list[str]:
    preferred = _preferred_destination(source)
    if preferred is None:
        return []
    stem = preferred.removesuffix(".webp")
    return [preferred, f"{stem}__src-{_sha256_hex(key.encode())[:12]}.webp"]


def _preferred_destination_counts(resources: Sequence[CapturedResource]) -> dict[str, int]:
    counts: dict[str, int] = {}
    for resource in resources:
        preferred = _preferred_destination(resource.local_path)
        if preferred is not None:
            counts[preferred] = counts.get(preferred, 0) + 1
    return counts


def _destination_for(
    source: str,
    key: str,
    counts: Mapping[str, int],
    occupied: set[str],
) -> str:
    """The `.webp` path for ``source``, disambiguated when names collide."""
    preferred = _preferred_destination(source)
    if preferred is None:
        raise FinalizeError(f"no filename for {source}")
    conflicts = counts.get(preferred, 0) > 1 or (preferred in occupied and preferred != source)
    if not conflicts:
        return preferred
    stem = preferred.removesuffix(".webp")
    return f"{stem}__src-{_sha256_hex(key.encode())[:12]}.webp"


def _preferred_destination(source: str) -> str | None:
    slash = source.rfind("/")
    slash = slash + 1 if slash != -1 else 0
    dot = source[slash:].rfind(".")
    stem = source[: slash + dot] if dot != -1 else source
    return f"{stem}.webp" if stem else None


def _rewrite_references(root: Path, resources: Sequence[CapturedResource], mapping: Mapping[str, str]) -> None:
    """Move every exact local reference onto the published artifact."""
    for resource in resources:
        if not _is_textual_resource(resource):
            continue
        check.mirror_file(root, resource.local_path)
        try:
            input_ = mirror.read_bytes(root, resource.local_path).decode("utf-8")
        except (OSError, UnicodeDecodeError) as error:
            raise FinalizeError(
                f"read finalization reference file {resource.local_path}: {error}"
            ) from error
        if _is_html_resource(resource):
            output = _rewrite_html(input_, root, resource.local_path, mapping)
        else:
            # The file name is bound now, not closed over: the lambda must not
            # see a later loop iteration's resource.
            def map_css(raw: str, file: str = resource.local_path) -> str | None:
                return _mapped_reference(root, file, raw, mapping)

            output = css.map_references(input_, map_css)
        if output != input_:
            _atomic_write(root, resource.local_path, output.encode("utf-8"))


def _rewrite_html(input_: str, root: Path, file: str, mapping: Mapping[str, str]) -> str:
    """Rewrite the mapped reference forms, then the ``<style>`` blocks.

    The Rust version used a streaming HTML rewriter that rewrote only the
    attributes it was told to, leaving the rest of the document byte-identical;
    :class:`_AttributeRewriter` reproduces that by splicing replacements into
    the original text rather than re-serializing the document.
    """
    rewriter = _AttributeRewriter(input_, root, file, mapping)
    rewriter.feed(input_)
    rewriter.close()
    output = _apply_edits(input_, rewriter.edits)
    return html.map_style_blocks(
        output,
        lambda inner: css.map_references(
            inner,
            lambda raw: _mapped_reference(root, file, raw, mapping),
        ),
    )


def _mapped_reference(root: Path, file: str, raw: str, mapping: Mapping[str, str]) -> str | None:
    """The relative link to a published artifact, or ``None`` to leave ``raw``.

    ``None`` covers every case where moving the reference would be unsafe: a
    remote or ignored reference, a target that was not converted, an unsafe
    mirror-local path, and a destination that is not on disk yet
    (``src/finalize.rs:502``).
    """
    resolved = check.resolve_reference(file, raw)
    if not isinstance(resolved, check.Local):
        return None
    destination = mapping.get(resolved.path)
    if destination is None:
        return None
    try:
        check.mirror_file(root, destination)
    except check.CheckError:
        return None
    if not mirror.is_file(root, destination):
        return None
    directory, separator, _ = file.rpartition("/")
    from_dir = directory if separator else ""
    return f"{urlx.rel(from_dir, destination)}{resolved.suffix}"


class _AttributeRewriter(HTMLParser):
    """Collects whole-attribute edits for the reference-bearing attributes.

    Only mapped values produce an edit, and the edit covers the attribute it
    rewrites, so a rewritten document differs from its input nowhere else. What
    replaces it is lol-html's own serialization of a mutated attribute
    (``Attribute::set_value`` then ``Serialize``): the source spelling of the
    name, ``="``, the value with ``"`` escaped as ``&quot;`` and nothing else,
    and a closing quote — so a value that arrived single-quoted or unquoted
    leaves double-quoted, as it does under the Rust.
    """

    def __init__(self, source: str, root: Path, file: str, mapping: Mapping[str, str]) -> None:
        super().__init__(convert_charrefs=False)
        self._source = source
        self._root = root
        self._file = file
        self._mapping = mapping
        self._line_starts = _line_starts(source)
        self.edits: list[tuple[int, int, str]] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        tag_text = self.get_starttag_text()
        if tag_text is None:
            return
        spans = html.scan_tag_attributes(tag_text)
        # A scanner disagreement means this tag is parsed in a way the splice
        # offsets cannot describe; leaving it untouched is always safe.
        if spans is None or [span.name for span in spans] != [name for name, _ in attrs]:
            return
        line, column = self.getpos()
        tag_start = self._line_starts[line - 1] + column
        if self._source[tag_start : tag_start + len(tag_text)] != tag_text:
            return
        for span in spans:
            if span.value_start is None:
                continue
            # The raw slice, not the parser's decoded value: the Rust maps the
            # value `Element::get_attribute` returns, which still holds character
            # references (only `style` decodes grab's own eight, in
            # `_replacement`). A mirror reference can carry a bare `&` — capture
            # writes `&` unescaped — so the parser's `&copy` -> `©` would look up
            # a name that is not on disk and never rewrite the reference.
            raw = tag_text[span.value_start : span.value_end]
            replacement = self._replacement(tag, span.name, raw)
            if replacement is None:
                continue
            edit_start = tag_start + span.name_start
            edit_end = tag_start + span.value_end + len(span.quote)
            edit = f'{span.name_raw}="{html.escape_double_quotes_only(replacement)}"'
            self.edits.append((edit_start, edit_end, edit))

    def _replacement(self, tag: str, name: str, value: str) -> str | None:
        def map_reference(raw: str) -> str | None:
            return _mapped_reference(self._root, self._file, raw, self._mapping)

        if name == "style":
            decoded = check.decode_html_attribute(value)
            rewritten = css.map_references(decoded, map_reference)
            return rewritten if rewritten != decoded else None
        if name == "srcset":
            if tag not in _REWRITE_SRCSET_TAGS:
                return None
            rewritten = html.rewrite_srcset_urls(value, map_reference)
            return rewritten if rewritten != value else None
        if name == "background":
            return map_reference(value)
        if name == "href" and tag in _REWRITE_HREF_TAGS:
            return map_reference(value)
        if name == "src" and tag in _REWRITE_SRC_TAGS:
            return map_reference(value)
        if name == "poster" and tag == "video":
            return map_reference(value)
        if name == "data" and tag == "object":
            return map_reference(value)
        return None


def _line_starts(source: str) -> list[int]:
    """Character offset of the start of every line, for ``HTMLParser.getpos``."""
    starts = [0]
    starts.extend(index + 1 for index, character in enumerate(source) if character == "\n")
    return starts


def _apply_edits(source: str, edits: Sequence[tuple[int, int, str]]) -> str:
    if not edits:
        return source
    parts: list[str] = []
    cursor = 0
    for start, end, replacement in sorted(edits):
        parts.append(source[cursor:start])
        parts.append(replacement)
        cursor = end
    parts.append(source[cursor:])
    return "".join(parts)


def _is_html_resource(resource: CapturedResource) -> bool:
    return (
        resource.kind == "page"
        or resource.content_type.startswith("text/html")
        or resource.local_path.endswith(".html")
        or resource.local_path.endswith(".htm")
    )


def _is_textual_resource(resource: CapturedResource) -> bool:
    return (
        _is_html_resource(resource)
        or resource.content_type.startswith("text/css")
        or _ascii_lower(resource.local_path).endswith(".css")
    )


def _ascii_lower(text: str) -> str:
    """``str::to_ascii_lowercase``: only A-Z folds."""
    return text.translate(_ASCII_LOWER_TABLE)


def _file_size(root: Path, relative: str) -> int:
    """File length, or 0 when the mirror artifact is missing."""
    try:
        return mirror.file_info(root, relative)[0]
    except FileNotFoundError:
        return 0


def _unlink(root: Path, relative: str) -> None:
    """Remove a stale mirror source, tolerating failure and refusing symlink parents."""
    try:
        mirror.unlink(root, relative)
    except FileNotFoundError:
        return
    except OSError as error:
        _log.warning("could not remove stale finalization source %s: %s", relative, error)


def _atomic_write(root: Path, relative: str, data: bytes) -> None:
    """Publish ``data`` at a mirror-relative path without following symlinks.

    A unique temporary file in the destination directory is written, flushed,
    ``fsync``-ed, and renamed over the target, so a reader never observes a
    partial artifact and a crash leaves either the old file or the new one.
    """
    try:
        mirror.atomic_write(root, relative, data)
    except mirror.MirrorPublicationError as error:
        raise FinalizeError(f"{error.operation} {relative}: {error.cause}") from error
    except ValueError as error:
        raise FinalizeError(str(error)) from error
    except OSError as error:
        raise FinalizeError(f"publish {relative}: {error}") from error


def _sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _write_report(root: Path, summary: FinalizationSummary, inventory: check.ReferenceInventory) -> None:
    """Write ``_grab/diagnostics/integrity.json`` (``src/finalize.rs:593``).

    ``grab status`` scans this file rather than parsing it, so the exact byte
    shape -- including ``"key":value`` with no space after the colon -- is part
    of the contract.
    """
    violations = [*inventory.broken, *inventory.remote_resources]
    violations.sort(key=lambda violation: (violation.containing_file, violation.reference_class, violation.raw_reference))
    _atomic_write(root, "_grab/diagnostics/integrity.json", integrity_json(summary, violations).encode("utf-8"))


def integrity_json(summary: FinalizationSummary, violations: Sequence[Violation]) -> str:
    """The integrity report body (``src/finalize.rs:617``)."""
    rendered = ",".join(_violation_json(violation) for violation in violations)
    return (
        '{\n"schema_version":1,'
        f'"image_candidates":{summary.image_candidates},'
        f'"images_converted":{summary.images_converted},'
        f'"images_kept_original":{summary.images_kept_original},'
        f'"images_skipped":{summary.images_skipped},'
        f'"bytes_before":{summary.bytes_before},'
        f'"bytes_after":{summary.bytes_after},'
        f'"bytes_saved":{summary.bytes_saved},'
        f'"broken_local_references":{summary.broken_local_references},'
        f'"remote_resource_dependencies":{summary.remote_resource_dependencies},'
        f'"external_navigation_count":{summary.external_navigation_count},'
        f'"policy_excluded_references":{summary.policy_excluded_references},'
        f'"integrity_clean":{_json_bool(summary.integrity_clean)},'
        f'"violations":[{rendered}]\n'
        "}"
    )


def _violation_json(violation: Violation) -> str:
    resolved_target = (
        f'"{json_escape(violation.resolved_target)}"' if violation.resolved_target is not None else "null"
    )
    return (
        f'{{"containing_file":"{json_escape(violation.containing_file)}",'
        f'"reference_class":"{json_escape(violation.reference_class)}",'
        f'"raw_reference":"{json_escape(violation.raw_reference)}",'
        f'"resolved_target":{resolved_target},'
        f'"reason":"{violation.reason}"}}'
    )


def _json_bool(value: bool) -> str:
    return "true" if value else "false"


def json_escape(value: str) -> str:
    """Escape one JSON string body (``src/finalize.rs:656``)."""
    escaped: list[str] = []
    for character in value:
        match character:
            case "\\":
                escaped.append("\\\\")
            case '"':
                escaped.append('\\"')
            case "\b":
                escaped.append("\\b")
            case "\f":
                escaped.append("\\f")
            case "\n":
                escaped.append("\\n")
            case "\r":
                escaped.append("\\r")
            case "\t":
                escaped.append("\\t")
            case _ if character <= "\x1f":
                escaped.append(f"\\u{ord(character):04x}")
            case _:
                escaped.append(character)
    return "".join(escaped)
