"""Tests for the narrow JPEG/PNG-to-WebP codec boundary.

Port of ``mod tests`` in ``src/asset/webp.rs``. The Rust fixtures are golden
files committed under ``tests/fixtures``; here they are generated with Pillow
so every case states its own input and the assertions stay deterministic.
"""

from __future__ import annotations

import io

import pytest
from PIL import Image

from grab.asset import webp

# Mode for each PNG color type the Rust ``png_bytes`` helper could emit.
_PNG_MODES = {
    "rgb": "RGB",
    "rgba": "RGBA",
    "grayscale": "L",
    "grayscale-alpha": "LA",
}


def png_bytes(color: str, pixels: bytes, size: tuple[int, int] = (2, 1)) -> bytes:
    """A real PNG of ``size`` whose raw samples are ``pixels``."""
    with Image.frombytes(_PNG_MODES[color], size, pixels) as image:
        buffer = io.BytesIO()
        image.save(buffer, "PNG")
    return buffer.getvalue()


def gradient_image(size: tuple[int, int]) -> Image.Image:
    """A structured RGB image that a lossy codec compresses well."""
    width, height = size
    image = Image.new("RGB", size)
    image.putdata(
        [((x * 30) % 256, (y * 30) % 256, (x * y * 7) % 256) for y in range(height) for x in range(width)]
    )
    return image


def jpeg_bytes(size: tuple[int, int]) -> bytes:
    """A small but genuinely photographic JPEG (a smooth gradient survives
    lossy WebP far better than a flat color does)."""
    buffer = io.BytesIO()
    gradient_image(size).save(buffer, "JPEG", quality=95)
    return buffer.getvalue()


def logo_png_bytes(size: tuple[int, int]) -> bytes:
    """An alpha PNG with enough structure for lossless WebP to beat PNG."""
    width, height = size
    image = Image.new("RGBA", size)
    image.putdata(
        [
            ((x * 2) % 256, (y * 2) % 256, (x + y) % 256, 255 - min(255, x + y))
            for y in range(height)
            for x in range(width)
        ]
    )
    buffer = io.BytesIO()
    image.save(buffer, "PNG")
    return buffer.getvalue()


def decoded_webp(data: bytes) -> tuple[bytes, int, int]:
    """``(rgba pixels, width, height)`` of encoded WebP bytes."""
    with Image.open(io.BytesIO(data)) as image:
        rgba = image.convert("RGBA")
        return rgba.tobytes(), rgba.width, rgba.height


def test_png_rgb_becomes_lossless_webp_with_dimensions() -> None:
    source = png_bytes("rgb", bytes([12, 34, 56, 78, 90, 123]))
    result = webp.encode_webp(source)
    assert isinstance(result, webp.Encoded)
    encoded = result.image
    assert encoded.source is webp.ImageFormat.PNG
    assert (encoded.width, encoded.height) == (2, 1)
    pixels, width, height = decoded_webp(encoded.bytes)
    assert (width, height) == (2, 1)
    assert pixels == bytes([12, 34, 56, 255, 78, 90, 123, 255])


def test_png_rgba_preserves_alpha() -> None:
    source = png_bytes("rgba", bytes([1, 2, 3, 0, 4, 5, 6, 127]))
    result = webp.encode_webp(source)
    assert isinstance(result, webp.Encoded)
    pixels, _, _ = decoded_webp(result.image.bytes)
    assert pixels == bytes([1, 2, 3, 0, 4, 5, 6, 127])


def test_png_grayscale_and_alpha_are_preserved() -> None:
    gray = webp.encode_webp(png_bytes("grayscale", bytes([12, 200])))
    alpha = webp.encode_webp(png_bytes("grayscale-alpha", bytes([12, 5, 200, 250])))
    assert isinstance(gray, webp.Encoded)
    assert isinstance(alpha, webp.Encoded)
    assert decoded_webp(gray.image.bytes)[0] == bytes([12, 12, 12, 255, 200, 200, 200, 255])
    assert decoded_webp(alpha.image.bytes)[0] == bytes([12, 12, 12, 5, 200, 200, 200, 250])


def test_jpeg_becomes_smaller_webp() -> None:
    source = jpeg_bytes((8, 8))
    result = webp.encode_webp(source)
    assert isinstance(result, webp.Encoded)
    encoded = result.image
    assert encoded.source is webp.ImageFormat.JPEG
    assert webp.sniff(encoded.bytes) is webp.ImageFormat.WEBP
    assert webp.is_smaller(encoded.bytes, source)
    _, width, height = decoded_webp(encoded.bytes)
    assert (width, height) == (8, 8)


def test_alpha_png_becomes_smaller_lossless_webp() -> None:
    source = logo_png_bytes((128, 128))
    result = webp.encode_webp(source)
    assert isinstance(result, webp.Encoded)
    assert webp.is_smaller(result.image.bytes, source)
    pixels, width, height = decoded_webp(result.image.bytes)
    assert (width, height) == (128, 128)
    assert any(pixels[index] < 255 for index in range(3, len(pixels), 4))


def test_webp_under_jpg_name_is_not_reencoded() -> None:
    assert webp.encode_webp(b"RIFF\0\0\0\0WEBP") == webp.AlreadyWebp()


def test_corrupt_images_are_skipped_and_never_panic() -> None:
    assert isinstance(webp.encode_webp(bytes([0xFF, 0xD8, 0xFF, 1])), webp.Skipped)
    assert isinstance(webp.encode_webp(webp.PNG_SIGNATURE), webp.Skipped)


def test_apng_marker_is_skipped_before_decoding() -> None:
    apng = webp.PNG_SIGNATURE + (0).to_bytes(4, "big") + b"acTL" + (0).to_bytes(4, "big")
    result = webp.encode_webp(apng)
    assert isinstance(result, webp.Skipped)
    assert "animated" in result.reason


def test_non_default_exif_orientation_is_detected() -> None:
    exif = bytes(
        [
            0x49,
            0x49,
            42,
            0,
            8,
            0,
            0,
            0,
            1,
            0,
            0x12,
            0x01,
            3,
            0,
            1,
            0,
            0,
            0,
            6,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ]
    )
    assert webp.jpeg_orientation(exif) == 6


def test_output_must_be_strictly_smaller() -> None:
    assert webp.is_smaller(b"small", b"larger")
    assert not webp.is_smaller(b"same", b"same")
    assert not webp.is_smaller(b"larger", b"small")


def test_animated_png_is_retained() -> None:
    """A real APNG, not just a synthetic ``acTL`` chunk."""
    frames = [
        Image.new("RGBA", (8, 8), (255, 0, 0, 255)),
        Image.new("RGBA", (8, 8), (0, 255, 0, 255)),
    ]
    buffer = io.BytesIO()
    frames[0].save(buffer, "PNG", save_all=True, append_images=frames[1:], duration=100, loop=0)
    source = buffer.getvalue()
    assert webp.is_animated_png(source)
    result = webp.encode_webp(source)
    assert isinstance(result, webp.Skipped)
    assert result.reason == "animated PNG is retained"


def test_exif_oriented_jpeg_is_retained_and_default_orientation_is_not() -> None:
    image = gradient_image((8, 8))

    oriented = io.BytesIO()
    exif = Image.Exif()
    exif[0x0112] = 6
    image.save(oriented, "JPEG", quality=95, exif=exif.tobytes())
    result = webp.encode_webp(oriented.getvalue())
    assert isinstance(result, webp.Skipped)
    assert result.reason == "JPEG EXIF orientation is not safely preservable"

    upright = io.BytesIO()
    default = Image.Exif()
    default[0x0112] = 1
    image.save(upright, "JPEG", quality=95, exif=default.tobytes())
    assert isinstance(webp.encode_webp(upright.getvalue()), webp.Encoded)


def test_sixteen_bit_png_is_retained_for_fidelity() -> None:
    image = Image.frombytes("I;16", (4, 1), bytes([1, 2, 3, 4, 5, 6, 7, 8]))
    buffer = io.BytesIO()
    image.save(buffer, "PNG")
    source = buffer.getvalue()
    assert webp.png_ihdr(source) is not None
    result = webp.encode_webp(source)
    assert isinstance(result, webp.Skipped)
    assert result.reason == "16-bit PNG is retained for fidelity"


def test_oversized_png_is_rejected_from_its_header() -> None:
    buffer = io.BytesIO()
    Image.new("RGB", (2, 1), (1, 2, 3)).save(buffer, "PNG")
    patched = bytearray(buffer.getvalue())
    patched[16:20] = (100_000).to_bytes(4, "big")
    patched[20:24] = (100_000).to_bytes(4, "big")
    result = webp.encode_webp(bytes(patched))
    assert isinstance(result, webp.Skipped)
    assert result.reason == "PNG exceeds decoded-pixel limit"


def test_non_image_bytes_are_skipped_with_a_reason() -> None:
    result = webp.encode_webp(b"<html>not an image</html>")
    assert result == webp.Skipped("not a JPEG or PNG")


@pytest.mark.parametrize(
    "exif",
    [
        b"",
        b"II*\0",
        b"XX\0*",
        # Declares an orientation entry that is not a SHORT of count 1.
        bytes([0x49, 0x49, 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 4, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]),
        # Declares more entries than the slice can hold.
        bytes([0x49, 0x49, 42, 0, 8, 0, 0, 0, 9, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0]),
    ],
    ids=["empty", "truncated-tiff", "bad-byte-order", "wrong-field-type", "out-of-bounds-entry"],
)
def test_malformed_exif_fails_closed(exif: bytes) -> None:
    with pytest.raises(ValueError, match="EXIF"):
        webp.jpeg_orientation(exif)


def test_jpeg_with_malformed_exif_is_skipped() -> None:
    """The fail-closed rule reaches the caller as a skip, never an exception."""
    source = jpeg_bytes((8, 8))
    # APP1 segment carrying a TIFF header with an unusable byte order.
    payload = b"Exif\0\0" + b"XX\0*" + b"\0" * 4
    segment = b"\xff\xe1" + (len(payload) + 2).to_bytes(2, "big") + payload
    patched = source[:2] + segment + source[2:]
    result = webp.encode_webp(patched)
    assert isinstance(result, webp.Skipped)
    assert result.reason == "JPEG EXIF orientation is not safely preservable"
