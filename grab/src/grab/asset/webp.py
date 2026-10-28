"""Narrow JPEG/PNG-to-WebP codec boundary used by mirror finalization.

Port of ``src/asset/webp.rs``. The crawler never calls this while rewriting a
page. Conversion happens only after the crawl has drained, so
``urlx.local_path`` remains the ordinary URL-to-file contract during capture.

The Rust version used focused codecs (``webpx``/``zune-jpeg``/``png``); Pillow
is the only maintained Python codec library, so it is the narrowest available
choice. Every skip rule is written out here rather than left to a Pillow
default:

* the format is identified from bytes by :func:`sniff`, never from an extension;
* animated PNGs are rejected from the ``acTL`` chunk before any decoding, so a
  still-image decoder can never flatten an animation to frame zero, and the
  ``n_frames``/``is_animated`` pair Pillow exposes is checked as well;
* a JPEG with a non-default EXIF orientation is rejected; EXIF that cannot be
  parsed fails closed;
* 16-bit PNGs are rejected for fidelity;
* images beyond :data:`MAX_DECODED_PIXELS` are rejected from the header, so a
  compressed bomb is never decoded.

Encoding parameters are Pillow's WebP defaults except for the ones stated in
:data:`WEBP_QUALITY` and :data:`WEBP_METHOD`. The Rust encoder additionally set
libwebp's ``Preset::Photo`` and ``sharp_yuv``; Pillow exposes neither, so the
two knobs it does expose (quality, method) are pinned to the Rust values and the
rest is libwebp's own default. Because finalization only publishes an artifact
that is strictly smaller than its source, a different-but-valid encode can only
change *whether* a conversion is beneficial, never whether it is safe.
"""

from __future__ import annotations

import enum
from dataclasses import dataclass
from io import BytesIO
from typing import Final

from PIL import Image

PNG_SIGNATURE: Final[bytes] = b"\x89PNG\r\n\x1a\n"

#: Refuse to decode anything larger than this many pixels (``src/asset/webp.rs:14``).
MAX_DECODED_PIXELS: Final[int] = 64 * 1024 * 1024

#: Lossy quality for JPEG sources (``src/asset/webp.rs:109``).
WEBP_QUALITY: Final[float] = 90.0

#: Encoder effort. ``src/asset/webp.rs`` passed 3 to both encoders.
WEBP_METHOD: Final[int] = 3

#: Pillow reports failures through these; ``DecompressionBombError`` is the one
#: Pillow-level guard that is not an ``OSError`` and is handled separately so a
#: bomb is reported as a pixel-limit skip rather than as a decode error.
_PILLOW_FAILURES: Final[tuple[type[BaseException], ...]] = (OSError, ValueError)


class ImageFormat(enum.Enum):
    """The file format identified from bytes, never from an extension."""

    JPEG = "jpeg"
    PNG = "png"
    WEBP = "webp"
    OTHER = "other"


@dataclass(frozen=True, slots=True)
class EncodedWebp:
    """A successful encoded image.

    The caller still decides whether it is useful by comparing
    ``len(bytes)`` with the original source length.
    """

    bytes: bytes
    width: int
    height: int
    source: ImageFormat


class OptimizeResult:
    """Conversion is deliberately non-fatal: unsupported or malformed images
    keep their original bytes and references."""

    __slots__ = ()


@dataclass(frozen=True, slots=True)
class Encoded(OptimizeResult):
    """Port of ``OptimizeResult::Encoded``."""

    image: EncodedWebp


@dataclass(frozen=True, slots=True)
class AlreadyWebp(OptimizeResult):
    """Input already carries WebP bytes; it must be renamed, never re-encoded."""


@dataclass(frozen=True, slots=True)
class Skipped(OptimizeResult):
    """Input is retained as-is; ``reason`` is diagnostic text."""

    reason: str


def sniff(data: bytes) -> ImageFormat:
    """The format of ``data`` from its magic bytes (``src/asset/webp.rs:44``)."""
    if len(data) >= 12 and data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return ImageFormat.WEBP
    if data.startswith(b"\xff\xd8\xff"):
        return ImageFormat.JPEG
    if data.startswith(PNG_SIGNATURE):
        return ImageFormat.PNG
    return ImageFormat.OTHER


def encode_webp(data: bytes) -> OptimizeResult:
    """Convert eligible bytes once.

    The result does not compare output sizes; that policy belongs at the
    manifest-backed finalization boundary (``src/asset/webp.rs:58``).
    """
    match sniff(data):
        case ImageFormat.JPEG:
            return _encode_jpeg(data)
        case ImageFormat.PNG:
            return _encode_png(data)
        case ImageFormat.WEBP:
            return AlreadyWebp()
        case _:
            return Skipped("not a JPEG or PNG")


def is_smaller(candidate: bytes, original: bytes) -> bool:
    """Whether ``candidate`` may replace ``original`` (``src/asset/webp.rs:67``)."""
    return len(candidate) < len(original)


def _encode_jpeg(data: bytes) -> OptimizeResult:
    try:
        image = Image.open(BytesIO(data))
    except Image.DecompressionBombError:
        return Skipped("JPEG exceeds decoded-pixel limit")
    except _PILLOW_FAILURES as error:
        return Skipped(f"JPEG headers: {error}")
    with image:
        width, height = image.size
        if width == 0 or height == 0:
            return Skipped("JPEG has no dimensions")
        if not _within_pixel_limit(width, height):
            return Skipped("JPEG exceeds decoded-pixel limit")
        exif = _exif_payload(image)
        if exif is not None:
            try:
                orientation = jpeg_orientation(exif)
            except ValueError:
                # Malformed EXIF deliberately fails closed.
                return Skipped("JPEG EXIF orientation is not safely preservable")
            if orientation != 1:
                return Skipped("JPEG EXIF orientation is not safely preservable")
        try:
            # Rust decodes with the output colorspace forced to RGB and then
            # expands to RGBA with an opaque alpha; ``convert("RGBA")`` is that
            # same step for every JPEG colorspace Pillow decodes.
            rgba_image = image.convert("RGBA")
            rgba = rgba_image.tobytes()
        except _PILLOW_FAILURES as error:
            return Skipped(f"JPEG decode: {error}")
        if len(rgba) != width * height * 4:
            return Skipped("JPEG decoder returned unexpected pixel layout")
        return _encode(rgba_image, ImageFormat.JPEG, lossless=False)


def _encode_png(data: bytes) -> OptimizeResult:
    if is_animated_png(data):
        return Skipped("animated PNG is retained")
    header = png_ihdr(data)
    if header is None:
        return Skipped("PNG headers: invalid IHDR")
    width, height, bit_depth, _color_type = header
    if bit_depth == 16:
        return Skipped("16-bit PNG is retained for fidelity")
    if not _within_pixel_limit(width, height):
        return Skipped("PNG exceeds decoded-pixel limit")
    try:
        image = Image.open(BytesIO(data))
    except Image.DecompressionBombError:
        return Skipped("PNG exceeds decoded-pixel limit")
    except _PILLOW_FAILURES as error:
        return Skipped(f"PNG headers: {error}")
    with image:
        if image.format != "PNG":
            return Skipped("PNG headers: not a PNG image")
        if getattr(image, "is_animated", False) or getattr(image, "n_frames", 1) > 1:
            return Skipped("animated PNG is retained")
        try:
            image.load()
        except _PILLOW_FAILURES as error:
            return Skipped(f"PNG decode: {error}")
        try:
            # Pillow expands palette, sub-8-bit samples, and grayscale the same
            # way the Rust decoder's ``Transformations::EXPAND`` did, so only the
            # alpha-form RGBA layout has to be produced here.
            rgba_image = image.convert("RGBA")
            rgba = rgba_image.tobytes()
        except _PILLOW_FAILURES as error:
            return Skipped(f"PNG decode: {error}")
        if len(rgba) != width * height * 4:
            return Skipped("PNG decoder returned unexpected pixel layout")
        return _encode(rgba_image, ImageFormat.PNG, lossless=True)


def _encode(image: Image.Image, source: ImageFormat, *, lossless: bool) -> OptimizeResult:
    output = BytesIO()
    try:
        if lossless:
            image.save(output, "WEBP", lossless=True, method=WEBP_METHOD, exact=True)
        else:
            image.save(output, "WEBP", quality=WEBP_QUALITY, method=WEBP_METHOD)
    except _PILLOW_FAILURES as error:
        return Skipped(f"WebP encode: {error}")
    return Encoded(
        EncodedWebp(
            bytes=output.getvalue(),
            width=image.width,
            height=image.height,
            source=source,
        )
    )


def _within_pixel_limit(width: int, height: int) -> bool:
    """``src/asset/webp.rs:170``. Rust checks the product with a checked
    multiply; Python integers cannot overflow, so the product check is direct."""
    return width > 0 and height > 0 and width * height <= MAX_DECODED_PIXELS


def _exif_payload(image: Image.Image) -> bytes | None:
    """The raw EXIF slice the Rust decoder exposed, or ``None`` when absent.

    zune-jpeg hands back the TIFF block after the ``Exif\\0\\0`` identifier;
    Pillow keeps that identifier in ``info["exif"]``, so it is stripped here.
    """
    raw = image.info.get("exif")
    if not isinstance(raw, bytes) or not raw:
        return None
    return raw.removeprefix(b"Exif\x00\x00")


def png_ihdr(data: bytes) -> tuple[int, int, int, int] | None:
    """``(width, height, bit_depth, color_type)`` from a PNG's first chunk.

    Pillow cannot represent a 16-bit RGB PNG (it silently narrows the samples),
    so the bit depth is read from IHDR directly to keep the Rust fidelity rule.
    """
    if not data.startswith(PNG_SIGNATURE) or len(data) < 29:
        return None
    if data[12:16] != b"IHDR":
        return None
    width = int.from_bytes(data[16:20], "big")
    height = int.from_bytes(data[20:24], "big")
    return width, height, data[24], data[25]


def is_animated_png(data: bytes) -> bool:
    """Whether a PNG carries the APNG ``acTL`` chunk (``src/asset/webp.rs:214``).

    Detected before normal decoding so a still-image decoder can never flatten
    an animation to frame zero.
    """
    if not data.startswith(PNG_SIGNATURE):
        return False
    offset = len(PNG_SIGNATURE)
    while offset + 12 <= len(data):
        length = int.from_bytes(data[offset : offset + 4], "big")
        if data[offset + 4 : offset + 8] == b"acTL":
            return True
        offset += 12 + length
    return False


def jpeg_orientation(exif: bytes) -> int:
    """The TIFF IFD0 orientation tag in a raw EXIF slice.

    Port of ``src/asset/webp.rs:238``. Malformed EXIF raises ``ValueError`` so
    the caller fails closed, exactly as the Rust ``Result<u16, ()>`` did.
    """
    if len(exif) < 8:
        raise ValueError("EXIF is too short")
    if exif[:2] == b"II":
        little = True
    elif exif[:2] == b"MM":
        little = False
    else:
        raise ValueError("EXIF has no byte-order marker")
    if _read_u16(exif, 2, little) != 42:
        raise ValueError("EXIF has no TIFF magic")
    ifd = _read_u32(exif, 4, little)
    count = _read_u16(exif, ifd, little)
    entries = ifd + 2
    for index in range(count):
        offset = entries + index * 12
        if offset + 12 > len(exif):
            raise ValueError("EXIF entry is out of bounds")
        if _read_u16(exif, offset, little) == 0x0112:
            if _read_u16(exif, offset + 2, little) != 3 or _read_u32(exif, offset + 4, little) != 1:
                raise ValueError("EXIF orientation is not a SHORT of count 1")
            return _read_u16(exif, offset + 8, little)
    return 1


def _read_u16(bytes_: bytes, offset: int, little: bool) -> int:
    if offset < 0 or offset + 2 > len(bytes_):
        raise ValueError("EXIF read is out of bounds")
    return int.from_bytes(bytes_[offset : offset + 2], "little" if little else "big")


def _read_u32(bytes_: bytes, offset: int, little: bool) -> int:
    if offset < 0 or offset + 4 > len(bytes_):
        raise ValueError("EXIF read is out of bounds")
    return int.from_bytes(bytes_[offset : offset + 4], "little" if little else "big")
