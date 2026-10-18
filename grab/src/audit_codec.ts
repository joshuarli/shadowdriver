import { map_references } from "./asset/css.ts";
import Vips from "wasm-vips";
import { rel } from "./urlx.ts";
import {
  decode_html_entities,
  map_style_blocks,
  rewrite_srcset_urls,
  scan_tag_attributes,
} from "./asset/html.ts";
import { decode_html_attribute, is_visual_href } from "./check.ts";
import type { RawReference } from "./check.ts";
import type { FinalizationCodec, ImageFormat, WebpResult } from "./finalize.ts";

const TAG_RE = /<(?:[^<>"']|"[^"]*"|'[^']*')*>/g;
const PNG_SIGNATURE = Uint8Array.of(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a);
const MAX_DECODED_PIXELS = 64 * 1024 * 1024;
let vips_ready: Promise<Awaited<ReturnType<typeof Vips>>> | undefined;

/** Extract local, external, and CSS references from saved source text. */
export const auditCodec: FinalizationCodec = {
  collect_html_references(source) {
    const references: RawReference[] = [];
    const record = (reference_class: string, raw: string, navigation: boolean, visual: boolean): void => {
      if (raw.trim() !== "") references.push({ reference_class, raw, navigation, visual });
    };
    for (const match of source.matchAll(TAG_RE)) {
      const tag = match[0];
      const name = /^<\s*([A-Za-z][\w:-]*)/.exec(tag)?.[1]?.toLowerCase();
      if (name === undefined) continue;
      const attributes: Record<string, string> = {};
      for (const attribute of scan_tag_attributes(tag) ?? []) {
        if (attribute.value_start === undefined) continue;
        const raw = tag.slice(attribute.value_start, attribute.value_end);
        attributes[attribute.name] = attribute.name === "style" ? decode_html_attribute(raw) : decode_html_entities(raw);
      }

      if (name === "a" || name === "area") {
        record(`${name}[href]`, attributes.href ?? "", true, false);
      } else if (["link", "image", "feimage", "use"].includes(name)) {
        record(`${name}[href]`, attributes.href ?? "", false, is_visual_href(name, attributes));
      }

      if (["img", "source", "iframe", "frame", "video", "audio", "track", "embed"].includes(name)) {
        record(`${name}[src]`, attributes.src ?? "", false, ["img", "source", "iframe", "frame", "video", "embed"].includes(name));
      }
      if (name === "video") record("video[poster]", attributes.poster ?? "", false, true);
      if (name === "object") record("object[data]", attributes.data ?? "", false, true);
      if ((name === "img" || name === "source") && attributes.srcset !== undefined) {
        rewrite_srcset_urls(attributes.srcset, (url) => {
          record(`${name}[srcset]`, url, false, true);
          return url;
        });
      }
      if (attributes.style !== undefined) collectCss(attributes.style, references, `${name}[style]`);
    }
    map_style_blocks(source, (css) => {
      collectCss(css, references, "style-block");
      return css;
    });
    return references;
  },
  collect_css_references(source) {
    const references: RawReference[] = [];
    collectCss(source, references, "css");
    return references;
  },
  sniff_image: sniff_image,
  encode_webp: encode_webp,
  rewrite_html_references: rewrite_html_references,
  rewrite_css_references(source, map_reference) {
    return map_references(source, (reference) => map_reference(reference) ?? undefined);
  },
  relative_path: rel,
};

const HREF_TAGS = new Set(["a", "area", "link", "image", "feimage", "use"]);
const SRC_TAGS = new Set(["img", "source", "iframe", "frame", "video", "audio", "track", "embed"]);

function sniff_image(bytes: Uint8Array): ImageFormat {
  if (bytes.length >= 8 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47) return "png";
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) return "jpeg";
  if (bytes.length >= 12 && ascii(bytes, 0, 4) === "RIFF" && ascii(bytes, 8, 4) === "WEBP") return "webp";
  return "other";
}

async function encode_webp(bytes: Uint8Array): Promise<WebpResult> {
  const format = sniff_image(bytes);
  if (format === "webp") return { kind: "already_webp" };
  if (format === "other") return { kind: "skipped", reason: "not a JPEG or PNG" };

  if (format === "png") {
    if (is_animated_png(bytes)) return { kind: "skipped", reason: "animated PNG is retained" };
    const header = png_ihdr(bytes);
    if (header === null) return { kind: "skipped", reason: "PNG headers: invalid IHDR" };
    if (header.bit_depth === 16) return { kind: "skipped", reason: "16-bit PNG is retained for fidelity" };
    if (!within_pixel_limit(header.width, header.height)) {
      return { kind: "skipped", reason: "PNG exceeds decoded-pixel limit" };
    }
  } else {
    const orientation = jpeg_orientation(bytes);
    if (orientation === undefined || (orientation !== null && orientation !== 1)) {
      return { kind: "skipped", reason: "JPEG EXIF orientation is not safely preservable" };
    }
    const dimensions = jpeg_dimensions(bytes);
    if (dimensions === null) return { kind: "skipped", reason: "JPEG headers: invalid dimensions" };
    if (!within_pixel_limit(dimensions.width, dimensions.height)) {
      return { kind: "skipped", reason: "JPEG exceeds decoded-pixel limit" };
    }
  }

  const source = format === "jpeg" ? "JPEG" : "PNG";
  const vips = await initialize_vips();
  let decoded: ReturnType<typeof vips.Image.newFromBuffer> | undefined;
  let rgba: ReturnType<typeof vips.Image.newFromBuffer> | undefined;
  let ready_for_encoding = false;
  try {
    decoded = vips.Image.newFromBuffer(bytes, "", { fail_on: vips.FailOn.error });
    if (!within_pixel_limit(decoded.width, decoded.height)) {
      return { kind: "skipped", reason: `${source} exceeds decoded-pixel limit` };
    }
    const dimensions = format === "jpeg" ? jpeg_dimensions(bytes) : png_ihdr(bytes);
    if (dimensions === null || dimensions.width !== decoded.width || dimensions.height !== decoded.height) {
      return { kind: "skipped", reason: `${source} decoder returned unexpected dimensions` };
    }
    rgba = decoded.colourspace(vips.Interpretation.srgb);
    if (!rgba.hasAlpha()) {
      const with_alpha = rgba.addalpha();
      rgba.delete();
      rgba = with_alpha;
    }
    const materialized = rgba.copyMemory();
    rgba.delete();
    rgba = materialized;
    if (rgba.bands !== 4) {
      return { kind: "skipped", reason: `${source} decoder returned unexpected pixel layout` };
    }
    ready_for_encoding = true;
  } catch (error) {
    return { kind: "skipped", reason: `${source} decode: ${error_message(error)}` };
  } finally {
    if (!ready_for_encoding) rgba?.delete();
    decoded?.delete();
  }

  try {
    const output = format === "jpeg"
      ? rgba.webpsaveBuffer({ Q: 90, effort: 3, keep: vips.ForeignKeep.none })
      : rgba.webpsaveBuffer({ Q: 80, lossless: true, effort: 3, exact: true, keep: vips.ForeignKeep.none });
    return { kind: "encoded", bytes: new Uint8Array(output) };
  } catch (error) {
    return { kind: "skipped", reason: `WebP encode: ${error_message(error)}` };
  } finally {
    rgba.delete();
  }
}

function rewrite_html_references(
  source: string,
  _containing_file: string,
  map_reference: (raw: string) => string | null,
): string {
  const html = source.replace(TAG_RE, (tag) => {
    const name = /^<\s*([A-Za-z][\w:-]*)/.exec(tag)?.[1]?.toLowerCase();
    if (name === undefined) return tag;
    const spans = scan_tag_attributes(tag) ?? [];
    const replacements: Array<{ start: number; end: number; value: string }> = [];
    for (const span of spans) {
      if (span.value_start === undefined) continue;
      const raw = tag.slice(span.value_start, span.value_end);
      let replacement: string | null = null;
      if ((span.name === "href" && HREF_TAGS.has(name)) || (span.name === "src" && SRC_TAGS.has(name))
        || (span.name === "poster" && name === "video") || (span.name === "data" && name === "object")) {
        replacement = map_reference(decode_html_entities(raw));
      } else if (span.name === "srcset" && (name === "img" || name === "source")) {
        let changed = false;
        const mapped = rewrite_srcset_urls(decode_html_entities(raw), (url) => {
          const result = map_reference(url);
          if (result !== null) changed = true;
          return result ?? undefined;
        });
        if (changed) replacement = mapped;
      } else if (span.name === "style") {
        let changed = false;
        const mapped = map_references(decode_html_attribute(raw), (url) => {
          const result = map_reference(url);
          if (result !== null) changed = true;
          return result ?? undefined;
        });
        if (changed) replacement = mapped;
      }
      if (replacement !== null && replacement !== decode_html_entities(raw)) {
        replacements.push({
          start: span.quote === "" ? span.value_start : span.value_start - 1,
          end: span.quote === "" ? span.value_end : span.value_end + 1,
          value: escape_attribute(replacement),
        });
      }
    }
    let output = tag;
    for (const replacement of replacements.sort((left, right) => right.start - left.start)) {
      const value = `"${replacement.value}"`;
      output = `${output.slice(0, replacement.start)}${value}${output.slice(replacement.end)}`;
    }
    return output;
  });
  return map_style_blocks(html, (css) => map_references(css, (reference) => map_reference(reference) ?? undefined));
}

function escape_attribute(value: string): string {
  return value.replaceAll("\"", "&quot;");
}

function ascii(bytes: Uint8Array, start: number, length: number): string {
  return String.fromCharCode(...bytes.subarray(start, start + length));
}

function png_ihdr(bytes: Uint8Array): { width: number; height: number; bit_depth: number } | null {
  if (!starts_with(bytes, PNG_SIGNATURE) || bytes.length < 29 || ascii(bytes, 12, 4) !== "IHDR") return null;
  return {
    width: read_u32_be(bytes, 16),
    height: read_u32_be(bytes, 20),
    bit_depth: bytes[24]!,
  };
}

function is_animated_png(bytes: Uint8Array): boolean {
  if (!starts_with(bytes, PNG_SIGNATURE)) return false;
  let offset = PNG_SIGNATURE.length;
  while (offset + 12 <= bytes.length) {
    const length = read_u32_be(bytes, offset);
    if (ascii(bytes, offset + 4, 4) === "acTL") return true;
    offset += 12 + length;
  }
  return false;
}

function jpeg_orientation(bytes: Uint8Array): number | null | undefined {
  if (bytes[0] !== 0xff || bytes[1] !== 0xd8) return null;
  let offset = 2;
  while (offset < bytes.length) {
    if (bytes[offset] !== 0xff) return null;
    while (bytes[offset] === 0xff) offset += 1;
    if (offset >= bytes.length) return null;
    const marker = bytes[offset++]!;
    if (marker === 0xd9 || marker === 0xda) return null;
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) continue;
    if (offset + 2 > bytes.length) return null;
    const length = read_u16(bytes, offset, false);
    if (length < 2) return null;
    const payload = offset + 2;
    const end = offset + length;
    if (end > bytes.length) {
      return starts_with(bytes.subarray(payload), Uint8Array.of(0x45, 0x78, 0x69, 0x66, 0, 0)) ? undefined : null;
    }
    if (marker === 0xe1 && starts_with(bytes.subarray(payload, end), Uint8Array.of(0x45, 0x78, 0x69, 0x66, 0, 0))) {
      return parse_exif_orientation(bytes.subarray(payload + 6, end));
    }
    offset = end;
  }
  return null;
}

function jpeg_dimensions(bytes: Uint8Array): { width: number; height: number } | null {
  if (bytes[0] !== 0xff || bytes[1] !== 0xd8) return null;
  let offset = 2;
  while (offset < bytes.length) {
    if (bytes[offset] !== 0xff) return null;
    while (bytes[offset] === 0xff) offset += 1;
    if (offset >= bytes.length) return null;
    const marker = bytes[offset++]!;
    if (marker === 0xd9 || marker === 0xda) return null;
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) continue;
    if (offset + 2 > bytes.length) return null;
    const length = read_u16(bytes, offset, false);
    if (length < 2 || offset + length > bytes.length) return null;
    const payload = offset + 2;
    if (is_jpeg_start_of_frame(marker)) {
      if (length < 8) return null;
      return {
        height: read_u16(bytes, payload + 1, false),
        width: read_u16(bytes, payload + 3, false),
      };
    }
    offset += length;
  }
  return null;
}

function is_jpeg_start_of_frame(marker: number): boolean {
  return [0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7, 0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf].includes(marker);
}

function parse_exif_orientation(bytes: Uint8Array): number | undefined {
  try {
    if (bytes.length < 8) throw new RangeError();
    const little_endian = bytes[0] === 0x49 && bytes[1] === 0x49;
    if (!little_endian && !(bytes[0] === 0x4d && bytes[1] === 0x4d)) throw new RangeError();
    if (read_u16(bytes, 2, little_endian) !== 42) throw new RangeError();
    const ifd = read_u32(bytes, 4, little_endian);
    const count = read_u16(bytes, ifd, little_endian);
    const entries = ifd + 2;
    for (let index = 0; index < count; index += 1) {
      const entry = entries + index * 12;
      if (entry + 12 > bytes.length) throw new RangeError();
      if (read_u16(bytes, entry, little_endian) === 0x0112) {
        if (read_u16(bytes, entry + 2, little_endian) !== 3 || read_u32(bytes, entry + 4, little_endian) !== 1) {
          throw new RangeError();
        }
        return read_u16(bytes, entry + 8, little_endian);
      }
    }
    return 1;
  } catch {
    return undefined;
  }
}

function read_u16(bytes: Uint8Array, offset: number, little_endian: boolean): number {
  if (offset < 0 || offset + 2 > bytes.length) throw new RangeError();
  return little_endian
    ? bytes[offset]! + bytes[offset + 1]! * 256
    : bytes[offset]! * 256 + bytes[offset + 1]!;
}

function read_u32(bytes: Uint8Array, offset: number, little_endian: boolean): number {
  if (offset < 0 || offset + 4 > bytes.length) throw new RangeError();
  return little_endian
    ? bytes[offset]! + bytes[offset + 1]! * 256 + bytes[offset + 2]! * 65_536 + bytes[offset + 3]! * 16_777_216
    : bytes[offset]! * 16_777_216 + bytes[offset + 1]! * 65_536 + bytes[offset + 2]! * 256 + bytes[offset + 3]!;
}

function read_u32_be(bytes: Uint8Array, offset: number): number {
  return read_u32(bytes, offset, false);
}

function within_pixel_limit(width: number, height: number): boolean {
  return width > 0 && height > 0 && BigInt(width) * BigInt(height) <= BigInt(MAX_DECODED_PIXELS);
}

function starts_with(bytes: Uint8Array, prefix: Uint8Array): boolean {
  return bytes.length >= prefix.length && prefix.every((byte, index) => bytes[index] === byte);
}

function error_message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

async function initialize_vips(): Promise<Awaited<ReturnType<typeof Vips>>> {
  if (vips_ready === undefined) {
    vips_ready = Vips({ dynamicLibraries: [] });
  }
  return await vips_ready;
}

function collectCss(source: string, output: RawReference[], reference_class: string): void {
  map_references(source, (reference) => {
    output.push({ reference_class, raw: reference, navigation: false, visual: true });
    return reference;
  });
}
