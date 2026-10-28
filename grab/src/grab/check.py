"""Offline reference audit for an existing mirror tree.

Port of ``src/check.rs``. ``grab check`` walks saved HTML/CSS files on disk and
classifies every reference as local, remote, ignored, or mirror-root escaping.
Remote references are excluded from the CLI audit unless explicitly requested;
finalization reuses the same rules for its integrity report. The CLI audit is
visual-only by default: it keeps references that can supply rendered
appearance or visible embedded media, leaving navigation, feeds, analytics,
and other non-visual links out of the result.

The audit is filesystem-only and never needs crawl state.

Reference extraction is shared with capture and finalization rather than
reimplemented here: CSS ``url()``/``@import()`` forms come from
``asset.css.map_references``, and HTML ``<style>`` blocks and ``srcset``
candidates come from ``asset.html.map_style_blocks`` and
``asset.html.rewrite_srcset_urls`` (see ``src/check.rs:631`` and
``src/check.rs:717``).
"""

from __future__ import annotations

import os
import string
from dataclasses import dataclass, field
from html.parser import HTMLParser
from pathlib import Path
from typing import TYPE_CHECKING

from grab import whitespace
from grab.asset import css, html

if TYPE_CHECKING:
    from collections.abc import Iterator, Sequence

    from grab.seen import CapturedResource

_ASCII_LOWER_TABLE = str.maketrans(string.ascii_uppercase, string.ascii_lowercase)

_SCHEME_PUNCTUATION = frozenset("+-.")

_HTML_TAGS_WITH_HREF = frozenset({"link", "image", "feimage", "use"})
_NAVIGATION_TAGS = frozenset({"a", "area"})
_SRC_TAGS = frozenset({"img", "source", "iframe", "frame", "video", "audio", "track", "embed"})
_SRCSET_TAGS = frozenset({"img", "source"})
_VISUAL_SRC_TAGS = frozenset({"img", "source", "iframe", "frame", "video", "embed"})
_VISUAL_LINK_RELS = frozenset(
    {
        "apple-touch-icon",
        "icon",
        "mask-icon",
        "shortcut",
        "stylesheet",
    }
)


class CheckError(RuntimeError):
    """The audit could not be completed.

    Port of the ``Err(String)`` half of ``check::check``'s ``Result``; the
    message text is the same diagnostic the Rust CLI printed.
    """


@dataclass(frozen=True, slots=True)
class Violation:
    """One classified reference that is worth reporting."""

    containing_file: str
    reference_class: str
    raw_reference: str
    resolved_target: str | None
    reason: str


@dataclass(slots=True)
class ReferenceInventory:
    """Every local target seen, plus the references that did not resolve."""

    local_targets: set[str] = field(default_factory=set)
    broken: list[Violation] = field(default_factory=list)
    remote_resources: list[Violation] = field(default_factory=list)
    external_navigation: list[Violation] = field(default_factory=list)


@dataclass(frozen=True, slots=True)
class CheckReport:
    """The audit result for one mirror root."""

    files_checked: int
    inventory: ReferenceInventory
    visual_only: bool = False

    def broken_local_references(self) -> int:
        return len(self.inventory.broken)

    def remote_resource_dependencies(self) -> int:
        return len(self.inventory.remote_resources)

    def external_navigation_links(self) -> int:
        return len(self.inventory.external_navigation)

    def has_findings(self) -> bool:
        return (
            self.broken_local_references() > 0
            or self.remote_resource_dependencies() > 0
            or self.external_navigation_links() > 0
        )


class ResolvedReference:
    """What a raw reference means for the mirror (``src/check.rs:103``)."""

    __slots__ = ()


@dataclass(frozen=True, slots=True)
class Local(ResolvedReference):
    """A mirror-local file, with the ``?query#fragment`` suffix kept apart."""

    path: str
    suffix: str


@dataclass(frozen=True, slots=True)
class Remote(ResolvedReference):
    """An absolute ``http(s)`` URL or a protocol-relative ``//host`` reference."""


@dataclass(frozen=True, slots=True)
class Ignored(ResolvedReference):
    """A non-fetchable scheme (``data:``, ``mailto:``, …) or an empty value."""


@dataclass(frozen=True, slots=True)
class EscapesRoot(ResolvedReference):
    """A reference that would resolve above the mirror root."""


@dataclass(frozen=True, slots=True)
class _RawReference:
    """A reference as it appeared in a file, before resolution."""

    reference_class: str
    raw: str
    navigation: bool
    visual: bool


def check(root: Path, *, visual_only: bool = True) -> CheckReport:
    """Audit a mirror without counting remote links (``src/check.rs:110``)."""
    return check_with_options(root, False, visual_only)


def check_with_options(
    root: Path,
    include_remote_links: bool,
    visual_only: bool = True,
) -> CheckReport:
    """Audits a mirror, optionally treating remote resource and navigation URLs
    as findings.

    The default ``grab check`` mode is local-only so ordinary external links do
    not make a mirror fail its locality audit. ``visual_only`` keeps only
    references that can affect rendered appearance or visible embedded media.
    The audit never opens the crawl database.
    """
    if not root.is_dir():
        raise CheckError(f"{root}: expected mirror root directory")
    files = _collect_textual_files(root)
    known = _walk_files(root)
    inventory = ReferenceInventory()
    for relative in files:
        path = root / relative
        try:
            input_ = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            raise CheckError(f"read {path}: {error}") from error
        references = (
            _collect_html_references(input_) if is_html_path(relative) else _collect_css_references(input_)
        )
        for reference in references:
            _record_reference(
                root,
                known,
                relative,
                reference,
                include_remote_links,
                visual_only,
                inventory,
            )
    return CheckReport(
        files_checked=len(files),
        inventory=_deduplicate_inventory(inventory),
        visual_only=visual_only,
    )


def inspect_resources(root: Path, resources: Sequence[CapturedResource]) -> ReferenceInventory:
    """Audit the manifest's terminal resources (``src/check.rs:161``).

    Used by finalization, so remote links count: the integrity report separates
    them from broken local targets rather than dropping them.
    """
    known = {resource.local_path for resource in resources}
    inventory = ReferenceInventory()
    for resource in resources:
        if not is_textual_resource(resource):
            continue
        path = mirror_file(root, resource.local_path)
        try:
            input_ = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            raise CheckError(f"read final integrity file {path}: {error}") from error
        references = (
            _collect_html_references(input_) if is_html_resource(resource) else _collect_css_references(input_)
        )
        for reference in references:
            _record_reference(root, known, resource.local_path, reference, True, False, inventory)
    return inventory


def print_check(report: CheckReport, verbose: bool) -> None:
    """Print the audit summary, and every finding when ``verbose``."""
    if verbose:
        _print_violations(report.inventory.broken, navigation=False)
        _print_violations(report.inventory.remote_resources, navigation=False)
        _print_violations(report.inventory.external_navigation, navigation=True)
    broken = report.broken_local_references()
    remote = report.remote_resource_dependencies()
    label = "Check (visual only)" if report.visual_only else "Check"
    print(
        "{}: {} files checked, {} broken local reference{}, {} remote resource dependenc{},"
        " {} remote navigation link{}".format(
            label,
            report.files_checked,
            broken,
            _plural(broken),
            remote,
            "y" if remote == 1 else "ies",
            report.external_navigation_links(),
            _plural(report.external_navigation_links()),
        )
    )
def _deduplicate_inventory(inventory: ReferenceInventory) -> ReferenceInventory:
    return ReferenceInventory(
        local_targets=inventory.local_targets,
        broken=_deduplicate_violations(inventory.broken, by_target=True),
        remote_resources=_deduplicate_violations(inventory.remote_resources, by_target=False),
        external_navigation=_deduplicate_violations(inventory.external_navigation, by_target=False),
    )


def _deduplicate_violations(violations: Sequence[Violation], *, by_target: bool) -> list[Violation]:
    seen: set[str] = set()
    unique: list[Violation] = []
    for violation in violations:
        if by_target:
            key = (
                violation.resolved_target
                if violation.resolved_target is not None
                else f"{violation.reason}:{violation.raw_reference}"
            )
        else:
            key = f"{violation.reason}:{violation.raw_reference}"
        if key in seen:
            continue
        seen.add(key)
        unique.append(violation)
    return unique


def _print_violations(violations: Sequence[Violation], *, navigation: bool) -> None:
    for violation in violations:
        print(violation.containing_file)
        if navigation:
            print("WARN")
            print(f"remote navigation    {violation.raw_reference}")
        else:
            print("FAIL")
            print(f"failure              {violation.reason}: {violation.raw_reference}")
        if violation.resolved_target is not None:
            print(f"resolved target      {violation.resolved_target}")
        print(f"reference class      {violation.reference_class}")
        print()


def _plural(count: int) -> str:
    return "" if count == 1 else "s"


def _collect_textual_files(root: Path) -> list[str]:
    """Every saved HTML/CSS file below ``root``, as sorted slash paths."""
    files: list[str] = []
    for path in _iter_regular_files(root):
        relative = _relative_path(root, path)
        if is_html_path(relative) or is_css_path(relative):
            files.append(relative)
    files.sort()
    return files


def _walk_files(root: Path) -> set[str]:
    """Every saved file below ``root``: the local targets a reference may name."""
    return {_relative_path(root, path) for path in _iter_regular_files(root)}


def _iter_regular_files(root: Path) -> Iterator[Path]:
    """Depth-first walk of regular files.

    Symlinks are not followed, matching ``fs::DirEntry::file_type``, so a link
    cannot make the audit read outside the mirror.
    """
    try:
        entries = list(os.scandir(root))
    except OSError as error:
        raise CheckError(f"read {root}: {error}") from error
    for entry in entries:
        if entry.is_dir(follow_symlinks=False):
            yield from _iter_regular_files(Path(entry.path))
        elif entry.is_file(follow_symlinks=False):
            yield Path(entry.path)


def _relative_path(root: Path, path: Path) -> str:
    try:
        relative = path.relative_to(root)
    except ValueError as error:
        raise CheckError(f"strip {root} prefix from {path}: {error}") from error
    return str(relative).replace("\\", "/")


def _record_reference(
    root: Path,
    known: set[str],
    containing_file: str,
    reference: _RawReference,
    include_remote_links: bool,
    visual_only: bool,
    inventory: ReferenceInventory,
) -> None:
    if visual_only and not reference.visual:
        return
    resolved = resolve_reference(containing_file, reference.raw)
    match resolved:
        case Ignored():
            return
        case Remote():
            if not include_remote_links:
                return
            violation = Violation(
                containing_file=containing_file,
                reference_class=reference.reference_class,
                raw_reference=reference.raw,
                resolved_target=None,
                reason="remote-navigation-link" if reference.navigation else "remote-resource-dependency",
            )
            if reference.navigation:
                inventory.external_navigation.append(violation)
            else:
                inventory.remote_resources.append(violation)
        case EscapesRoot():
            inventory.broken.append(
                Violation(
                    containing_file=containing_file,
                    reference_class=reference.reference_class,
                    raw_reference=reference.raw,
                    resolved_target=None,
                    reason="reference-escapes-mirror-root",
                )
            )
        case Local(path=path):
            target = _known_target(path, known)
            inventory.local_targets.add(target if target is not None else path)
            exists = target is not None and _is_mirror_file(root, target)
            if not exists:
                inventory.broken.append(
                    Violation(
                        containing_file=containing_file,
                        reference_class=reference.reference_class,
                        raw_reference=reference.raw,
                        resolved_target=target if target is not None else path,
                        reason="missing-or-untracked-local-target",
                    )
                )


def _is_mirror_file(root: Path, local: str) -> bool:
    """Whether ``local`` names a tracked file, treating an unsafe path as absent
    rather than as an audit failure (``src/check.rs:601``)."""
    try:
        return mirror_file(root, local).is_file()
    except CheckError:
        return False


def _known_target(path: str, known: set[str]) -> str | None:
    """``path`` as a tracked file, falling back to its directory index."""
    if path in known:
        return path
    directory = path.strip("/")
    index = "index.html" if not directory else f"{directory}/index.html"
    return index if index in known else None


def _collect_css_references(input_: str) -> list[_RawReference]:
    references: list[_RawReference] = []

    def capture(raw: str) -> str | None:
        references.append(_RawReference(reference_class="css-url", raw=raw, navigation=False, visual=True))
        return None

    css.map_references(input_, capture)
    return references


def _collect_html_references(input_: str) -> list[_RawReference]:
    references: list[_RawReference] = []
    collector = _HtmlReferenceCollector(references)
    collector.feed(input_)
    collector.close()

    def capture_style_block(inner: str) -> str:
        def capture(raw: str) -> str | None:
            references.append(_RawReference(reference_class="style-block", raw=raw, navigation=False, visual=True))
            return None

        css.map_references(inner, capture)
        return inner

    html.map_style_blocks(input_, capture_style_block)
    return references


def _is_visual_href(tag: str, attributes: dict[str, str]) -> bool:
    """Whether an ``href`` can provide visible page content.

    Shopify pages emit canonical, alternate-feed, and other metadata links
    alongside stylesheets and icons. They all use ``<link href=...>``; the
    relationship is the contract that separates visual dependencies from
    metadata and navigation.
    """
    if tag != "link":
        return True
    relationships = {_ascii_lower(value) for value in whitespace.split_whitespace(attributes.get("rel", ""))}
    if relationships & _VISUAL_LINK_RELS:
        return True
    if "preload" in relationships:
        return _ascii_lower(whitespace.trim(attributes.get("as", ""))) in {"font", "image", "style"}
    return False


def _attribute_values(tag_text: str, attrs: list[tuple[str, str | None]]) -> dict[str, str]:
    """One start tag's attributes with their values as written.

    Takes the values from the tag's source spans, because the parser hands back
    a value with character references already resolved and the audit has to see
    what lol-html sees. Falls back to the parser's values when the scanner
    cannot describe the tag, so a shape it does not model downgrades to the old
    behaviour instead of dropping the tag's references from the audit.
    """
    spans = html.scan_tag_attributes(tag_text)
    attributes: dict[str, str] = {}
    if spans is None or [span.name for span in spans] != [name for name, _ in attrs]:
        for name, value in attrs:
            # HTML parsing keeps the first occurrence of a repeated attribute.
            attributes.setdefault(name, "" if value is None else value)
        return attributes
    for span in spans:
        raw = "" if span.value_start is None else tag_text[span.value_start : span.value_end]
        attributes.setdefault(span.name, raw)
    return attributes


class _HtmlReferenceCollector(HTMLParser):
    """Collects the references the Rust audit harvested through ``lol_html``.

    Handlers fire in the same order they were registered there, so an element
    that carries several reference-bearing attributes reports them in the same
    sequence. Attribute values come from the tag's source text rather than from
    the parser, which resolves character references: each reference class maps
    the value lol-html's ``Element::get_attribute`` would have returned, and
    only the ``style`` class decodes grab's own entities from it.
    """

    def __init__(self, references: list[_RawReference]) -> None:
        super().__init__(convert_charrefs=False)
        self._references = references

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        attributes = _attribute_values(self.get_starttag_text() or "", attrs)
        if tag in _NAVIGATION_TAGS:
            self._capture(attributes, "href", "navigation", navigation=True, visual=False)
        if tag in _HTML_TAGS_WITH_HREF:
            self._capture(
                attributes,
                "href",
                "resource-href",
                navigation=False,
                visual=_is_visual_href(tag, attributes),
            )
        if tag in _SRC_TAGS:
            self._capture(
                attributes,
                "src",
                "resource-src",
                navigation=False,
                visual=tag in _VISUAL_SRC_TAGS,
            )
        if tag == "video":
            self._capture(attributes, "poster", "video-poster", navigation=False, visual=True)
        if tag == "object":
            self._capture(attributes, "data", "object-data", navigation=False, visual=True)
        self._capture(attributes, "background", "background", navigation=False, visual=True)
        if tag in _SRCSET_TAGS and "srcset" in attributes:
            self._capture_srcset(attributes["srcset"])
        if "style" in attributes:
            self._capture_inline_style(attributes["style"])

    def _capture(
        self,
        attributes: dict[str, str],
        attribute: str,
        reference_class: str,
        *,
        navigation: bool,
        visual: bool,
    ) -> None:
        value = attributes.get(attribute)
        if value is None:
            return
        self._references.append(
            _RawReference(reference_class=reference_class, raw=value, navigation=navigation, visual=visual)
        )

    def _capture_srcset(self, value: str) -> None:
        def capture(raw: str) -> str | None:
            self._references.append(_RawReference(reference_class="srcset", raw=raw, navigation=False, visual=True))
            return None

        html.rewrite_srcset_urls(value, capture)

    def _capture_inline_style(self, value: str) -> None:
        decoded = decode_html_attribute(value)

        def capture(raw: str) -> str | None:
            self._references.append(
                _RawReference(reference_class="inline-style", raw=raw, navigation=False, visual=True)
            )
            return None

        css.map_references(decoded, capture)


def resolve_reference(containing_file: str, raw: str) -> ResolvedReference:
    """Classify one raw reference (``src/check.rs:747``)."""
    raw = whitespace.trim(raw)
    if raw == "":
        return Ignored()
    if raw.startswith("//"):
        return Remote()
    index = raw.find(":")
    if index != -1:
        scheme = raw[:index]
        if _ascii_lower(scheme) in ("http", "https"):
            return Remote()
        scheme_characters = (
            (character.isascii() and character.isalnum()) or character in _SCHEME_PUNCTUATION
            for character in scheme
        )
        if all(scheme_characters):
            return Ignored()
    path, suffix = _split_suffix(raw)
    parts: list[str] = []
    if not path.startswith("/"):
        directory, separator, _ = containing_file.rpartition("/")
        if separator:
            parts = [part for part in directory.split("/") if part]
    if path == "":
        return Local(path=containing_file, suffix=suffix)
    try:
        decoded = _percent_decode_once(path.lstrip("/"))
    except ValueError:
        return EscapesRoot()
    for segment in decoded.split("/"):
        if segment in ("", "."):
            continue
        if segment == "..":
            if not parts:
                return EscapesRoot()
            parts.pop()
            continue
        parts.append(segment)
    return Local(path="/".join(parts), suffix=suffix)


def _split_suffix(raw: str) -> tuple[str, str]:
    """Split ``path?query#fragment`` into its path and everything after it."""
    fragment = raw.find("#")
    if fragment == -1:
        fragment = len(raw)
    query = raw[:fragment].find("?")
    if query == -1:
        query = fragment
    path_end = min(query, fragment)
    return raw[:path_end], raw[path_end:]


def _percent_decode_once(input_: str) -> str:
    """Invert grab's single pass of percent-encoding.

    Raises ``ValueError`` when the decoded bytes are not valid UTF-8, which the
    caller reports as a reference escaping the mirror root.
    """
    data = input_.encode("utf-8")
    decoded = bytearray()
    index = 0
    while index < len(data):
        high = _hex(data[index + 1]) if index + 2 < len(data) else None
        low = _hex(data[index + 2]) if index + 2 < len(data) else None
        if data[index] == 0x25 and high is not None and low is not None:
            decoded.append((high << 4) | low)
            index += 3
            continue
        decoded.append(data[index])
        index += 1
    try:
        return decoded.decode("utf-8")
    except UnicodeDecodeError as error:
        raise ValueError(str(error)) from error


def _hex(byte: int) -> int | None:
    if 0x30 <= byte <= 0x39:
        return byte - 0x30
    if 0x61 <= byte <= 0x66:
        return byte - 0x61 + 10
    if 0x41 <= byte <= 0x46:
        return byte - 0x41 + 10
    return None


def decode_html_attribute(value: str) -> str:
    """The HTML attribute entities grab itself emitted (``src/check.rs:843``)."""
    return (
        value.replace("&quot;", '"')
        .replace("&#34;", '"')
        .replace("&#x22;", '"')
        .replace("&#X22;", '"')
        .replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
        .replace("&#X26;", "&")
    )


def _ascii_lower(text: str) -> str:
    """``str::to_ascii_lowercase``: only A-Z folds, so a non-ASCII path can
    never accidentally match a suffix like ``.html``."""
    return text.translate(_ASCII_LOWER_TABLE)


def is_html_path(path: str) -> bool:
    return _ascii_lower(path).endswith((".html", ".htm"))


def is_css_path(path: str) -> bool:
    return _ascii_lower(path).endswith(".css")


def is_html_resource(resource: CapturedResource) -> bool:
    return (
        resource.kind == "page"
        or resource.content_type.startswith("text/html")
        or is_html_path(resource.local_path)
    )


def is_textual_resource(resource: CapturedResource) -> bool:
    return (
        is_html_resource(resource)
        or resource.content_type.startswith("text/css")
        or is_css_path(resource.local_path)
    )


def mirror_file(root: Path, local: str) -> Path:
    """Resolve a mirror-relative slash path, refusing anything unsafe."""
    if local == "" or local.startswith("/"):
        raise CheckError(f"unsafe mirror-local path {local}")
    output = root
    for part in local.split("/"):
        if part == "" or part in (".", ".."):
            raise CheckError(f"unsafe mirror-local path {local}")
        output = output / part
    return output
