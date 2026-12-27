//! Narrow JPEG/PNG-to-WebP codec boundary used by mirror finalization.
//!
//! The crawler never calls this while rewriting a page. Conversion happens only
//! after the crawl has drained, so `urlx::local_path` remains the ordinary
//! URL-to-file contract during capture.

use std::io::Cursor;

use webpx::{Encoder, Preset, Unstoppable};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const MAX_DECODED_PIXELS: u64 = 64 * 1024 * 1024;

/// The file format identified from bytes, never from an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Jpeg,
    Png,
    Webp,
    Other,
}

/// A successful encoded image. The caller still decides whether it is useful
/// by comparing `bytes.len()` with the original source length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedWebp {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub source: ImageFormat,
}

/// Conversion is deliberately non-fatal: unsupported or malformed images keep
/// their original bytes and references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptimizeResult {
    Encoded(EncodedWebp),
    AlreadyWebp,
    Skipped(String),
}

pub fn sniff(bytes: &[u8]) -> ImageFormat {
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        ImageFormat::Webp
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        ImageFormat::Jpeg
    } else if bytes.starts_with(PNG_SIGNATURE) {
        ImageFormat::Png
    } else {
        ImageFormat::Other
    }
}

/// Convert eligible bytes once. The result does not compare output sizes; that
/// policy belongs at the manifest-backed finalization boundary.
pub fn encode_webp(bytes: &[u8]) -> OptimizeResult {
    match sniff(bytes) {
        ImageFormat::Jpeg => encode_jpeg(bytes),
        ImageFormat::Png => encode_png(bytes),
        ImageFormat::Webp => OptimizeResult::AlreadyWebp,
        ImageFormat::Other => OptimizeResult::Skipped("not a JPEG or PNG".to_string()),
    }
}

pub fn is_smaller(candidate: &[u8], original: &[u8]) -> bool {
    candidate.len() < original.len()
}

fn encode_jpeg(bytes: &[u8]) -> OptimizeResult {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    if let Err(error) = decoder.decode_headers() {
        return OptimizeResult::Skipped(format!("JPEG headers: {error}"));
    }
    let Some(info) = decoder.info() else {
        return OptimizeResult::Skipped("JPEG has no dimensions".to_string());
    };
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    if !within_pixel_limit(width, height) {
        return OptimizeResult::Skipped("JPEG exceeds decoded-pixel limit".to_string());
    }
    if let Some(exif) = decoder.exif()
        && (jpeg_orientation(exif) != Ok(1))
    {
        return OptimizeResult::Skipped(
            "JPEG EXIF orientation is not safely preservable".to_string(),
        );
    }
    let rgb = match decoder.decode() {
        Ok(pixels) => pixels,
        Err(error) => return OptimizeResult::Skipped(format!("JPEG decode: {error}")),
    };
    let expected = width as usize * height as usize * 3;
    if rgb.len() != expected {
        return OptimizeResult::Skipped(
            "JPEG decoder returned unexpected pixel layout".to_string(),
        );
    }
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for pixel in rgb.as_chunks::<3>().0 {
        rgba.extend_from_slice(pixel);
        rgba.push(255);
    }
    let encoded = Encoder::new_rgba(&rgba, width, height)
        .preset(Preset::Photo)
        .quality(90.0)
        .method(3)
        .sharp_yuv(true)
        .encode(Unstoppable);
    match encoded {
        Ok(bytes) => OptimizeResult::Encoded(EncodedWebp {
            bytes,
            width,
            height,
            source: ImageFormat::Jpeg,
        }),
        Err(error) => OptimizeResult::Skipped(format!("WebP encode: {error}")),
    }
}

fn png_ihdr(bytes: &[u8]) -> Option<(u32, u32, u8, u8)> {
    if !bytes.starts_with(PNG_SIGNATURE) || bytes.len() < 29 {
        return None;
    }
    if &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height, bytes[24], bytes[25]))
}

fn encode_png(bytes: &[u8]) -> OptimizeResult {
    if is_animated_png(bytes) {
        return OptimizeResult::Skipped("animated PNG is retained".to_string());
    }
    let Some((width, height, bit_depth, _color_type)) = png_ihdr(bytes) else {
        return OptimizeResult::Skipped("PNG headers: invalid IHDR".to_string());
    };
    if bit_depth == 16 {
        return OptimizeResult::Skipped("16-bit PNG is retained for fidelity".to_string());
    }
    if !within_pixel_limit(width, height) {
        return OptimizeResult::Skipped("PNG exceeds decoded-pixel limit".to_string());
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = match decoder.read_info() {
        Ok(reader) => reader,
        Err(error) => return OptimizeResult::Skipped(format!("PNG headers: {error}")),
    };
    let info = reader.info();
    if info.animation_control.is_some() {
        return OptimizeResult::Skipped("animated PNG is retained".to_string());
    }
    if info.bit_depth == png::BitDepth::Sixteen {
        return OptimizeResult::Skipped("16-bit PNG is retained for fidelity".to_string());
    }
    if !within_pixel_limit(info.width, info.height) {
        return OptimizeResult::Skipped("PNG exceeds decoded-pixel limit".to_string());
    }
    let mut decoded = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let frame = match reader.next_frame(&mut decoded) {
        Ok(frame) => frame,
        Err(error) => return OptimizeResult::Skipped(format!("PNG decode: {error}")),
    };
    decoded.truncate(frame.buffer_size());
    let rgba = match png_to_rgba(&decoded, frame.width, frame.height, frame.color_type) {
        Ok(rgba) => rgba,
        Err(reason) => return OptimizeResult::Skipped(reason),
    };
    let encoded = Encoder::new_rgba(&rgba, frame.width, frame.height)
        .lossless(true)
        .method(3)
        .exact(true)
        .encode(Unstoppable);
    match encoded {
        Ok(bytes) => OptimizeResult::Encoded(EncodedWebp {
            bytes,
            width: frame.width,
            height: frame.height,
            source: ImageFormat::Png,
        }),
        Err(error) => OptimizeResult::Skipped(format!("WebP encode: {error}")),
    }
}

fn within_pixel_limit(width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && u64::from(width)
            .checked_mul(u64::from(height))
            .is_some_and(|pixels| pixels <= MAX_DECODED_PIXELS)
}

fn png_to_rgba(
    decoded: &[u8],
    width: u32,
    height: u32,
    color: png::ColorType,
) -> Result<Vec<u8>, String> {
    let pixels = width as usize * height as usize;
    let channels = match color {
        png::ColorType::Grayscale => 1,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("PNG palette was not expanded".to_string()),
    };
    if decoded.len() != pixels.saturating_mul(channels) {
        return Err("PNG decoder returned unexpected pixel layout".to_string());
    }
    let mut rgba = Vec::with_capacity(pixels * 4);
    for pixel in decoded.chunks_exact(channels) {
        match color {
            png::ColorType::Grayscale => {
                rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], 255])
            }
            png::ColorType::Rgb => rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]),
            png::ColorType::GrayscaleAlpha => {
                rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
            png::ColorType::Rgba => rgba.extend_from_slice(pixel),
            png::ColorType::Indexed => unreachable!(),
        }
    }
    Ok(rgba)
}

/// APNG uses an `acTL` chunk. Detect it before normal decoding so a still-image
/// decoder can never flatten an animation to frame zero.
fn is_animated_png(bytes: &[u8]) -> bool {
    if !bytes.starts_with(PNG_SIGNATURE) {
        return false;
    }
    let mut offset = PNG_SIGNATURE.len();
    while offset.checked_add(12).is_some_and(|end| end <= bytes.len()) {
        let length = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let chunk = &bytes[offset + 4..offset + 8];
        if chunk == b"acTL" {
            return true;
        }
        let Some(next) = offset.checked_add(12 + length) else {
            return false;
        };
        if next > bytes.len() {
            return false;
        }
        offset = next;
    }
    false
}

/// Parse the TIFF IFD0 orientation in zune-jpeg's raw EXIF slice. No EXIF is
/// handled by the caller; malformed EXIF deliberately fails closed.
fn jpeg_orientation(exif: &[u8]) -> Result<u16, ()> {
    if exif.len() < 8 {
        return Err(());
    }
    let little = match &exif[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err(()),
    };
    if read_u16(exif, 2, little)? != 42 {
        return Err(());
    }
    let ifd = read_u32(exif, 4, little)? as usize;
    let count = read_u16(exif, ifd, little)? as usize;
    let entries = ifd.checked_add(2).ok_or(())?;
    for index in 0..count {
        let offset = entries
            .checked_add(index.checked_mul(12).ok_or(())?)
            .ok_or(())?;
        if offset.checked_add(12).is_none_or(|end| end > exif.len()) {
            return Err(());
        }
        if read_u16(exif, offset, little)? == 0x0112 {
            if read_u16(exif, offset + 2, little)? != 3 || read_u32(exif, offset + 4, little)? != 1
            {
                return Err(());
            }
            return read_u16(exif, offset + 8, little);
        }
    }
    Ok(1)
}

fn read_u16(bytes: &[u8], offset: usize, little: bool) -> Result<u16, ()> {
    let data: [u8; 2] = bytes
        .get(offset..offset + 2)
        .ok_or(())?
        .try_into()
        .map_err(|_| ())?;
    Ok(if little {
        u16::from_le_bytes(data)
    } else {
        u16::from_be_bytes(data)
    })
}

fn read_u32(bytes: &[u8], offset: usize, little: bool) -> Result<u32, ()> {
    let data: [u8; 4] = bytes
        .get(offset..offset + 4)
        .ok_or(())?
        .try_into()
        .map_err(|_| ())?;
    Ok(if little {
        u32::from_le_bytes(data)
    } else {
        u32::from_be_bytes(data)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 2, 1);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(pixels).unwrap();
        drop(writer);
        out
    }

    fn decoded_webp(bytes: &[u8]) -> (Vec<u8>, u32, u32) {
        webpx::decode_rgba(bytes).unwrap()
    }

    #[test]
    fn png_rgb_becomes_lossless_webp_with_dimensions() {
        let source = png_bytes(png::ColorType::Rgb, &[12, 34, 56, 78, 90, 123]);
        let OptimizeResult::Encoded(encoded) = encode_webp(&source) else {
            panic!("RGB PNG should encode");
        };
        assert_eq!(encoded.source, ImageFormat::Png);
        assert_eq!((encoded.width, encoded.height), (2, 1));
        let (pixels, width, height) = decoded_webp(&encoded.bytes);
        assert_eq!((width, height), (2, 1));
        assert_eq!(pixels, vec![12, 34, 56, 255, 78, 90, 123, 255]);
    }

    #[test]
    fn png_rgba_preserves_alpha() {
        let source = png_bytes(png::ColorType::Rgba, &[1, 2, 3, 0, 4, 5, 6, 127]);
        let OptimizeResult::Encoded(encoded) = encode_webp(&source) else {
            panic!("RGBA PNG should encode");
        };
        let (pixels, _, _) = decoded_webp(&encoded.bytes);
        assert_eq!(pixels, vec![1, 2, 3, 0, 4, 5, 6, 127]);
    }

    #[test]
    fn png_grayscale_and_alpha_are_preserved() {
        let gray = png_bytes(png::ColorType::Grayscale, &[12, 200]);
        let alpha = png_bytes(png::ColorType::GrayscaleAlpha, &[12, 5, 200, 250]);
        let OptimizeResult::Encoded(gray) = encode_webp(&gray) else {
            panic!("gray");
        };
        let OptimizeResult::Encoded(alpha) = encode_webp(&alpha) else {
            panic!("gray alpha");
        };
        assert_eq!(
            decoded_webp(&gray.bytes).0,
            vec![12, 12, 12, 255, 200, 200, 200, 255]
        );
        assert_eq!(
            decoded_webp(&alpha.bytes).0,
            vec![12, 12, 12, 5, 200, 200, 200, 250]
        );
    }

    fn fixture_jpeg() -> &'static [u8] {
        include_bytes!(
            "../../tests/fixtures/golden/sitemap-small/origin/hosts/sitemap.golden.localhost/images/normal.jpg"
        )
    }

    fn with_app1_exif(source: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut segment = vec![0xff, 0xe1];
        segment.extend_from_slice(&(payload.len() as u16 + 2).to_be_bytes());
        segment.extend_from_slice(payload);
        let mut insert_at = source.len();
        let mut offset = 2;
        while offset + 4 <= source.len() {
            if source[offset] != 0xff {
                break;
            }
            let marker = source[offset + 1];
            if marker == 0xda {
                insert_at = offset;
                break;
            }
            if matches!(marker, 0xd0..=0xd9 | 0x01) {
                offset += 2;
                continue;
            }
            let length = usize::from(u16::from_be_bytes([
                source[offset + 2],
                source[offset + 3],
            ]));
            offset = offset.saturating_add(2 + length);
        }
        let mut patched = source[..insert_at].to_vec();
        patched.extend_from_slice(&segment);
        patched.extend_from_slice(&source[insert_at..]);
        patched
    }

    fn tiff_orientation(orientation: u16) -> Vec<u8> {
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&orientation.to_le_bytes());
        tiff.extend_from_slice(&[0, 0]);
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff
    }

    #[test]
    fn test_jpeg_becomes_smaller_webp() {
        let source = fixture_jpeg();
        let OptimizeResult::Encoded(encoded) = encode_webp(source) else {
            panic!("fixture JPEG should encode");
        };
        assert_eq!(encoded.source, ImageFormat::Jpeg);
        assert!(sniff(&encoded.bytes) == ImageFormat::Webp);
        assert!(is_smaller(&encoded.bytes, source));
        let (_, width, height) = decoded_webp(&encoded.bytes);
        assert_eq!((width, height), (8, 8));
    }

    #[test]
    fn test_alpha_png_becomes_smaller_lossless_webp() {
        let source = include_bytes!(
            "../../tests/fixtures/golden/finalization/origin/hosts/finalization.golden.localhost/logo.png"
        );
        let OptimizeResult::Encoded(encoded) = encode_webp(source) else {
            panic!("fixture alpha PNG should encode");
        };
        assert!(is_smaller(&encoded.bytes, source));
        let (pixels, width, height) = decoded_webp(&encoded.bytes);
        assert_eq!((width, height), (128, 128));
        assert!(pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] < 255));
    }

    #[test]
    fn webp_under_jpg_name_is_not_reencoded() {
        assert_eq!(
            encode_webp(b"RIFF\0\0\0\0WEBP"),
            OptimizeResult::AlreadyWebp
        );
    }

    #[test]
    fn corrupt_images_are_skipped_and_never_panic() {
        assert!(matches!(
            encode_webp(&[0xff, 0xd8, 0xff, 1]),
            OptimizeResult::Skipped(_)
        ));
        assert!(matches!(
            encode_webp(PNG_SIGNATURE),
            OptimizeResult::Skipped(_)
        ));
    }

    #[test]
    fn apng_marker_is_skipped_before_decoding() {
        let mut apng = PNG_SIGNATURE.to_vec();
        apng.extend_from_slice(&0_u32.to_be_bytes());
        apng.extend_from_slice(b"acTL");
        apng.extend_from_slice(&0_u32.to_be_bytes());
        assert!(
            matches!(encode_webp(&apng), OptimizeResult::Skipped(reason) if reason.contains("animated"))
        );
    }

    #[test]
    fn non_default_exif_orientation_is_detected() {
        let exif = [
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0,
            0,
        ];
        assert_eq!(jpeg_orientation(&exif), Ok(6));
    }

    #[test]
    fn test_animated_png_is_retained() {
        let source = png_bytes(png::ColorType::Rgba, &[255, 0, 0, 255, 0, 255, 0, 255]);
        let mut apng = source[..33].to_vec();
        apng.extend_from_slice(&0u32.to_be_bytes());
        apng.extend_from_slice(b"acTL");
        apng.extend_from_slice(&2u32.to_be_bytes());
        apng.extend_from_slice(&0u32.to_be_bytes());
        apng.extend_from_slice(&0u32.to_be_bytes());
        apng.extend_from_slice(&source[33..]);
        assert!(is_animated_png(&apng));
        let result = encode_webp(&apng);
        assert!(
            matches!(result, OptimizeResult::Skipped(ref reason) if reason == "animated PNG is retained"),
            "got: {result:?}"
        );
    }

    #[test]
    fn test_exif_oriented_jpeg_is_retained_and_default_orientation_is_not() {
        let source = fixture_jpeg();
        let mut payload = b"Exif\0\0".to_vec();
        payload.extend_from_slice(&tiff_orientation(6));
        let oriented = with_app1_exif(source, &payload);
        let result = encode_webp(&oriented);
        assert!(
            matches!(result, OptimizeResult::Skipped(ref reason) if reason == "JPEG EXIF orientation is not safely preservable"),
            "got: {result:?}"
        );

        let mut payload = b"Exif\0\0".to_vec();
        payload.extend_from_slice(&tiff_orientation(1));
        let upright = with_app1_exif(source, &payload);
        assert!(
            matches!(encode_webp(&upright), OptimizeResult::Encoded(_)),
            "got: {:?}",
            encode_webp(&upright)
        );
    }

    #[test]
    fn test_sixteen_bit_png_is_retained_for_fidelity() {
        let mut source = Vec::new();
        let mut encoder = png::Encoder::new(&mut source, 4, 1);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        drop(writer);
        assert!(png_ihdr(&source).is_some());
        let result = encode_webp(&source);
        assert!(
            matches!(result, OptimizeResult::Skipped(ref reason) if reason == "16-bit PNG is retained for fidelity"),
            "got: {result:?}"
        );
    }

    #[test]
    fn test_oversized_png_is_rejected_from_its_header() {
        let mut patched = png_bytes(png::ColorType::Rgb, &[1, 2, 3, 12, 34, 56]);
        patched[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        patched[20..24].copy_from_slice(&100_000u32.to_be_bytes());
        let result = encode_webp(&patched);
        assert!(
            matches!(result, OptimizeResult::Skipped(ref reason) if reason == "PNG exceeds decoded-pixel limit"),
            "got: {result:?}"
        );
    }

    #[test]
    fn test_non_image_bytes_are_skipped_with_a_reason() {
        assert_eq!(
            encode_webp(b"<html>not an image</html>"),
            OptimizeResult::Skipped("not a JPEG or PNG".to_string())
        );
    }

    #[test]
    fn test_malformed_exif_fails_closed() {
        let cases: [&[u8]; 5] = [
            b"",
            b"II*\0",
            b"XX\0*",
            &[
                0x49, 0x49, 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 4, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0,
                0, 0, 0,
            ],
            &[
                0x49, 0x49, 42, 0, 8, 0, 0, 0, 9, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0,
            ],
        ];
        for (index, exif) in cases.iter().enumerate() {
            assert!(jpeg_orientation(exif).is_err(), "case {index}");
        }
    }

    #[test]
    fn test_jpeg_with_malformed_exif_is_skipped() {
        let mut payload = b"Exif\0\0".to_vec();
        payload.extend_from_slice(b"XX\0*");
        payload.extend_from_slice(&[0, 0, 0, 0]);
        let patched = with_app1_exif(fixture_jpeg(), &payload);
        let result = encode_webp(&patched);
        assert!(
            matches!(result, OptimizeResult::Skipped(ref reason) if reason == "JPEG EXIF orientation is not safely preservable"),
            "got: {result:?}"
        );
    }

    #[test]
    fn output_must_be_strictly_smaller() {
        assert!(is_smaller(b"small", b"larger"));
        assert!(!is_smaller(b"same", b"same"));
        assert!(!is_smaller(b"larger", b"small"));
    }
}
