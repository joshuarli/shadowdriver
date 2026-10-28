import { node_is_error, node_make_temp_dir, node_mkdir, node_read_file, node_read_file_info, node_read_text_file, node_remove, node_write_file, node_write_text_file } from "./support.ts";
import Vips from "wasm-vips";
import { assert, equal } from "./support.ts";
import { run as finalize } from "../src/finalize.ts";
import { auditCodec } from "../src/audit_codec.ts";
import type { CapturedResource } from "../src/check.ts";
import type { FinalizationState, ResourceMeta } from "../src/finalize.ts";

const PNG_SIGNATURE = Uint8Array.of(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a);

test("PNG RGB and RGBA encode as lossless WebP with dimensions and alpha", async () => {
  const rgb = from_base64("iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAAD0lEQVR4nGPgUbLwi6oGAAPyAYrtNuu8AAAAAElFTkSuQmCC");
  const rgba = await png_bytes(2, 1, 4, Uint8Array.of(1, 2, 3, 0, 4, 5, 6, 127));
  const rgbResult = await auditCodec.encode_webp(rgb);
  const rgbaResult = await auditCodec.encode_webp(rgba);
  assert(rgbResult.kind === "encoded");
  assert(rgbaResult.kind === "encoded");

  const decodedRgb = await decode_rgba(rgbResult.bytes);
  equal([decodedRgb.width, decodedRgb.height], [2, 1]);
  equal([...decodedRgb.data], [12, 34, 56, 255, 78, 90, 123, 255]);
  const decodedRgba = await decode_rgba(rgbaResult.bytes);
  equal([...decodedRgba.data], [1, 2, 3, 0, 4, 5, 6, 127]);
});

test("grayscale PNG and grayscale-alpha PNG expand to RGBA losslessly", async () => {
  const gray = from_base64("iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAAAAADRSSBWAAAAC0lEQVR4nGPgOQEAAOMA1b7bBhUAAAAASUVORK5CYII=");
  const grayAlpha = from_base64("iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAQAAABeK7cBAAAADUlEQVR4nGPgYT3xCwACzgHUYYKVbgAAAABJRU5ErkJggg==");
  const grayResult = await auditCodec.encode_webp(gray);
  const grayAlphaResult = await auditCodec.encode_webp(grayAlpha);
  assert(grayResult.kind === "encoded");
  assert(grayAlphaResult.kind === "encoded");
  equal([...(await decode_rgba(grayResult.bytes)).data], [12, 12, 12, 255, 200, 200, 200, 255]);
  equal([...(await decode_rgba(grayAlphaResult.bytes)).data], [12, 12, 12, 5, 200, 200, 200, 250]);
});

test("structured alpha PNG becomes a smaller lossless WebP", async () => {
  const width = 128;
  const height = 128;
  const pixels = new Uint8Array(width * height * 4);
  for (let y = 24; y < 104; y += 1) {
    for (let x = 24; x < 104; x += 1) {
      const offset = (y * width + x) * 4;
      pixels.set([40, 120, 200, 255], offset);
    }
  }
  const png = await png_bytes(width, height, 4, pixels);
  const result = await auditCodec.encode_webp(png);
  assert(result.kind === "encoded");
  assert(result.bytes.byteLength < png.byteLength);
  const decoded = await decode_rgba(result.bytes);
  equal([decoded.width, decoded.height], [width, height]);
  equal([...decoded.data], [...pixels]);
});

test("JPEG encodes as smaller lossy WebP at the reference quality with metadata removed", async () => {
  const jpeg = with_exif(await jpeg_bytes(256, 192), exif_orientation(1));
  const result = await auditCodec.encode_webp(jpeg);
  assert(result.kind === "encoded");
  assert(result.bytes.byteLength < jpeg.byteLength);
  equal([...result.bytes.subarray(0, 4)], [0x52, 0x49, 0x46, 0x46]);
  equal([...result.bytes.subarray(8, 12)], [0x57, 0x45, 0x42, 0x50]);

  const outputPixels = await decode_rgba(result.bytes);
  equal([outputPixels.width, outputPixels.height], [256, 192]);
  assert(!webp_chunks(result.bytes).some((chunk) => ["EXIF", "ICCP", "XMP "].includes(chunk)));
  const sourcePixels = await decode_rgba(jpeg);
  let difference = 0;
  for (let index = 0; index < sourcePixels.data.length; index += 1) {
    difference += Math.abs(sourcePixels.data[index]! - outputPixels.data[index]!);
  }
  assert(difference > 0 && difference / sourcePixels.data.length < 30, `JPEG conversion should be lossy at quality 90: ${difference / sourcePixels.data.length}`);
});

test("WebP input is left for finalization to rename without re-encoding", async () => {
  const source = await encode_webp(2, 1, Uint8Array.of(9, 8, 7, 255, 9, 8, 7, 255), {
    quality: 90,
    method: 3,
  });
  equal(await auditCodec.encode_webp(source), { kind: "already_webp" });
});

test("corrupt, unsupported and truncated inputs are skipped with diagnostics", async () => {
  equal(await auditCodec.encode_webp(new TextEncoder().encode("<html>not an image</html>")), {
    kind: "skipped",
    reason: "not a JPEG or PNG",
  });
  const jpeg = await auditCodec.encode_webp(Uint8Array.of(0xff, 0xd8, 0xff, 1));
  const png = await auditCodec.encode_webp(PNG_SIGNATURE);
  assert(jpeg.kind === "skipped" && jpeg.reason.startsWith("JPEG headers:"));
  assert(png.kind === "skipped" && png.reason === "PNG headers: invalid IHDR");

  const truncatedPng = await auditCodec.encode_webp((await png_bytes(2, 1, 3, Uint8Array.of(1, 2, 3, 4, 5, 6))).subarray(0, 40));
  assert(truncatedPng.kind === "skipped" && truncatedPng.reason.startsWith("PNG decode:"));
});

test("APNG, 16-bit PNG and oversized PNG are retained before pixel decoding", async () => {
  const png = await png_bytes(2, 1, 3, Uint8Array.of(12, 34, 56, 78, 90, 123));
  equal(await auditCodec.encode_webp(with_actl(png)), {
    kind: "skipped",
    reason: "animated PNG is retained",
  });

  const sixteenBit = new Uint8Array(png);
  sixteenBit[24] = 16;
  equal(await auditCodec.encode_webp(sixteenBit), {
    kind: "skipped",
    reason: "16-bit PNG is retained for fidelity",
  });

  const oversized = new Uint8Array(png);
  write_u32_be(oversized, 16, 100_000);
  write_u32_be(oversized, 20, 100_000);
  equal(await auditCodec.encode_webp(oversized), {
    kind: "skipped",
    reason: "PNG exceeds decoded-pixel limit",
  });
});

test("JPEG EXIF orientation fails closed except for the default orientation", async () => {
  const jpeg = await jpeg_bytes(64, 48);
  const oriented = await auditCodec.encode_webp(with_exif(jpeg, exif_orientation(6)));
  equal(oriented, { kind: "skipped", reason: "JPEG EXIF orientation is not safely preservable" });
  const malformed_exif = [
    new Uint8Array(),
    Uint8Array.of(0x49, 0x49, 42, 0),
    Uint8Array.of(0x58, 0x58, 0, 42, 0, 0, 0, 0),
    Uint8Array.of(0x49, 0x49, 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 4, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0),
    Uint8Array.of(0x49, 0x49, 42, 0, 8, 0, 0, 0, 9, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0),
  ];
  for (const exif of malformed_exif) {
    equal(await auditCodec.encode_webp(with_exif(jpeg, exif)), {
      kind: "skipped",
      reason: "JPEG EXIF orientation is not safely preservable",
    });
  }
  assert((await auditCodec.encode_webp(with_exif(jpeg, exif_orientation(1)))).kind === "encoded");
});

test("finalization publishes a smaller WebP before moving references and manifest metadata", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-webp-" });
  try {
    await node_mkdir(`${root}/_grab/cdn.test`, { recursive: true });
    const jpeg = await jpeg_bytes(256, 192);
    await node_write_text_file(`${root}/index.html`, '<img src="_grab/cdn.test/photo.jpg">');
    await node_write_file(`${root}/_grab/cdn.test/photo.jpg`, jpeg);
    const image: CapturedResource = {
      kind: "asset",
      key: "https://cdn.test/photo.jpg",
      local_path: "_grab/cdn.test/photo.jpg",
      content_type: "image/jpeg",
    };
    let resources: CapturedResource[] = [
      { kind: "page", key: "https://site.test/", local_path: "index.html", content_type: "text/html" },
      image,
    ];
    let finalized: ResourceMeta | undefined;
    const state: FinalizationState = {
      completed_resources: () => resources,
      mark_asset_finalized(key, meta) {
        assert(key === image.key);
        finalized = meta;
        resources = resources.map((resource) => resource.key === key
          ? { ...resource, local_path: meta.local_path, content_type: meta.content_type }
          : resource);
      },
    };

    const summary = await finalize(root, state, auditCodec);
    equal([summary.images_converted, summary.images_skipped, summary.integrity_clean], [1, 0, true]);
    equal(await node_read_text_file(`${root}/index.html`), '<img src="_grab/cdn.test/photo.webp">');
    assert(!(await path_exists(`${root}/_grab/cdn.test/photo.jpg`)));
    assert(await path_exists(`${root}/_grab/cdn.test/photo.webp`));
    equal(finalized?.content_type, "image/webp");
    equal(finalized?.local_path, "_grab/cdn.test/photo.webp");
  } finally {
    await node_remove(root, { recursive: true });
  }
});

test("finalization keeps the original PNG when lossless WebP is not smaller", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-webp-size-" });
  try {
    await node_mkdir(`${root}/_grab/cdn.test`, { recursive: true });
    const pixels = noise_pixels(16, 16);
    const png = await rgb_png_bytes(16, 16, pixels);
    const result = await auditCodec.encode_webp(png);
    assert(result.kind === "encoded" && result.bytes.byteLength >= png.byteLength);
    await node_write_text_file(`${root}/index.html`, '<img src="_grab/cdn.test/noise.png">');
    await node_write_file(`${root}/_grab/cdn.test/noise.png`, png);
    const image: CapturedResource = {
      kind: "asset",
      key: "https://cdn.test/noise.png",
      local_path: "_grab/cdn.test/noise.png",
      content_type: "image/png",
    };
    const resources: CapturedResource[] = [
      { kind: "page", key: "https://site.test/", local_path: "index.html", content_type: "text/html" },
      image,
    ];
    let finalized = false;
    const state: FinalizationState = {
      completed_resources: () => resources,
      mark_asset_finalized() {
        finalized = true;
      },
    };

    const summary = await finalize(root, state, auditCodec);
    equal([summary.images_converted, summary.images_kept_original, summary.images_skipped], [0, 1, 0]);
    equal(await node_read_file(`${root}/_grab/cdn.test/noise.png`), png);
    equal(await node_read_text_file(`${root}/index.html`), '<img src="_grab/cdn.test/noise.png">');
    assert(!(await path_exists(`${root}/_grab/cdn.test/noise.webp`)));
    assert(!finalized);
  } finally {
    await node_remove(root, { recursive: true });
  }
});

test("finalization renames mislabeled WebP without re-encoding", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-webp-existing-" });
  try {
    await node_mkdir(`${root}/_grab/cdn.test`, { recursive: true });
    const original = await encode_webp(2, 1, Uint8Array.of(9, 8, 7, 255, 9, 8, 7, 255), {
      quality: 90,
      method: 3,
    });
    await node_write_text_file(`${root}/index.html`, '<img src="_grab/cdn.test/photo.jpg">');
    await node_write_file(`${root}/_grab/cdn.test/photo.jpg`, original);
    const image: CapturedResource = {
      kind: "asset",
      key: "https://cdn.test/photo.jpg",
      local_path: "_grab/cdn.test/photo.jpg",
      content_type: "image/jpeg",
    };
    let resource = image;
    const state: FinalizationState = {
      completed_resources: () => [
        { kind: "page", key: "https://site.test/", local_path: "index.html", content_type: "text/html" },
        resource,
      ],
      mark_asset_finalized(key, meta) {
        assert(key === image.key);
        resource = { ...image, local_path: meta.local_path, content_type: meta.content_type };
      },
    };

    const summary = await finalize(root, state, auditCodec);
    equal([summary.images_converted, summary.bytes_saved, summary.integrity_clean], [1, 0, true]);
    equal(await node_read_file(`${root}/_grab/cdn.test/photo.webp`), original);
    equal(await node_read_text_file(`${root}/index.html`), '<img src="_grab/cdn.test/photo.webp">');
    assert(!(await path_exists(`${root}/_grab/cdn.test/photo.jpg`)));
    equal([resource.local_path, resource.content_type], ["_grab/cdn.test/photo.webp", "image/webp"]);
  } finally {
    await node_remove(root, { recursive: true });
  }
});

async function png_bytes(width: number, height: number, channels: 1 | 2 | 3 | 4, pixels: Uint8Array): Promise<Uint8Array> {
  const vips = await initialize_fixture_vips();
  const rgba = new Uint8Array(width * height * 4);
  for (let pixel = 0; pixel < width * height; pixel += 1) {
    const source = pixel * channels;
    const destination = pixel * 4;
    if (channels <= 2) {
      rgba[destination] = pixels[source]!;
      rgba[destination + 1] = pixels[source]!;
      rgba[destination + 2] = pixels[source]!;
      rgba[destination + 3] = channels === 2 ? pixels[source + 1]! : 255;
    } else {
      rgba[destination] = pixels[source]!;
      rgba[destination + 1] = pixels[source + 1]!;
      rgba[destination + 2] = pixels[source + 2]!;
      rgba[destination + 3] = channels === 4 ? pixels[source + 3]! : 255;
    }
  }
  const image = vips.Image.newFromMemory(rgba, width, height, 4, vips.BandFormat.uchar);
  try {
    return image.writeToBuffer(".png", { keep: vips.ForeignKeep.none });
  } finally {
    image.delete();
  }
}

async function jpeg_bytes(width: number, height: number): Promise<Uint8Array> {
  const vips = await initialize_fixture_vips();
  const pixels = new Uint8Array(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const offset = (y * width + x) * 4;
      pixels[offset] = (x * 30) % 256;
      pixels[offset + 1] = (y * 30) % 256;
      pixels[offset + 2] = (x * y * 7) % 256;
      pixels[offset + 3] = 255;
    }
  }
  const image = vips.Image.newFromMemory(pixels, width, height, 4, vips.BandFormat.uchar);
  try {
    return image.jpegsaveBuffer({ Q: 95, keep: vips.ForeignKeep.none });
  } finally {
    image.delete();
  }
}

async function rgb_png_bytes(width: number, height: number, pixels: Uint8Array): Promise<Uint8Array> {
  const scanlines = new Uint8Array(height * (width * 3 + 1));
  for (let row = 0; row < height; row += 1) {
    scanlines.set(pixels.subarray(row * width * 3, (row + 1) * width * 3), row * (width * 3 + 1) + 1);
  }
  const compressed = new Uint8Array(await new Response(
    new Blob([array_buffer(scanlines)]).stream().pipeThrough(new CompressionStream("deflate")),
  ).arrayBuffer());
  const header = new Uint8Array(13);
  write_u32_be(header, 0, width);
  write_u32_be(header, 4, height);
  header[8] = 8;
  header[9] = 2;
  const chunks = [
    png_chunk("IHDR", header),
    png_chunk("IDAT", compressed),
    png_chunk("IEND", new Uint8Array()),
  ];
  const result = new Uint8Array(PNG_SIGNATURE.length + chunks.reduce((size, chunk) => size + chunk.length, 0));
  result.set(PNG_SIGNATURE);
  let offset = PNG_SIGNATURE.length;
  for (const chunk of chunks) {
    result.set(chunk, offset);
    offset += chunk.length;
  }
  return result;
}

function png_chunk(name: string, data: Uint8Array): Uint8Array {
  const chunk = new Uint8Array(data.length + 12);
  write_u32_be(chunk, 0, data.length);
  chunk.set(new TextEncoder().encode(name), 4);
  chunk.set(data, 8);
  write_u32_be(chunk, 8 + data.length, png_crc32(chunk.subarray(4, 8 + data.length)));
  return chunk;
}

function png_crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ ((crc & 1) === 1 ? 0xedb88320 : 0);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function noise_pixels(width: number, height: number): Uint8Array {
  const pixels = new Uint8Array(width * height * 3);
  let state = 0x6d2b79f5;
  for (let index = 0; index < pixels.length; index += 1) {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    pixels[index] = state & 0xff;
  }
  return pixels;
}

async function decode_rgba(bytes: Uint8Array): Promise<{ width: number; height: number; data: Uint8Array }> {
  const vips = await initialize_fixture_vips();
  const source = vips.Image.newFromBuffer(bytes, "", { fail_on: vips.FailOn.error });
  let color: ReturnType<typeof vips.Image.newFromBuffer> | undefined;
  let rgba: ReturnType<typeof vips.Image.newFromBuffer> | undefined;
  try {
    color = source.colourspace(vips.Interpretation.srgb);
    rgba = color.hasAlpha() ? color : color.addalpha();
    return { width: rgba.width, height: rgba.height, data: new Uint8Array(rgba.writeToMemory()) };
  } finally {
    rgba?.delete();
    if (color !== rgba) color?.delete();
    source.delete();
  }
}

async function encode_webp(
  width: number,
  height: number,
  pixels: Uint8Array,
  options: { quality: number; method: number },
): Promise<Uint8Array> {
  const vips = await initialize_fixture_vips();
  const image = vips.Image.newFromMemory(pixels, width, height, 4, vips.BandFormat.uchar);
  try {
    return image.webpsaveBuffer({ Q: options.quality, effort: options.method, keep: vips.ForeignKeep.none });
  } finally {
    image.delete();
  }
}

function with_actl(png: Uint8Array): Uint8Array {
  const offset = 33;
  const chunk = Uint8Array.of(0, 0, 0, 8, 0x61, 0x63, 0x54, 0x4c, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0);
  const result = new Uint8Array(png.length + chunk.length);
  result.set(png.subarray(0, offset));
  result.set(chunk, offset);
  result.set(png.subarray(offset), offset + chunk.length);
  return result;
}

function with_exif(jpeg: Uint8Array, tiff: Uint8Array): Uint8Array {
  const payload = new Uint8Array(6 + tiff.length);
  payload.set(Uint8Array.of(0x45, 0x78, 0x69, 0x66, 0, 0));
  payload.set(tiff, 6);
  const size = payload.length + 2;
  const segment = Uint8Array.of(0xff, 0xe1, size >>> 8, size & 0xff, ...payload);
  const result = new Uint8Array(jpeg.length + segment.length);
  result.set(jpeg.subarray(0, 2));
  result.set(segment, 2);
  result.set(jpeg.subarray(2), 2 + segment.length);
  return result;
}

function exif_orientation(value: number): Uint8Array {
  return Uint8Array.of(
    0x49, 0x49, 42, 0, 8, 0, 0, 0, 1, 0,
    0x12, 0x01, 3, 0, 1, 0, 0, 0, value, 0, 0, 0, 0, 0, 0, 0,
  );
}

function write_u32_be(bytes: Uint8Array, offset: number, value: number): void {
  bytes[offset] = value >>> 24;
  bytes[offset + 1] = value >>> 16;
  bytes[offset + 2] = value >>> 8;
  bytes[offset + 3] = value;
}

async function path_exists(path: string): Promise<boolean> {
  try {
    await node_read_file_info(path);
    return true;
  } catch (error) {
    if (node_is_error(error, "ENOENT")) return false;
    throw error;
  }
}

let fixture_vips_ready: Promise<Awaited<ReturnType<typeof Vips>>> | undefined;

async function initialize_fixture_vips(): Promise<Awaited<ReturnType<typeof Vips>>> {
  if (fixture_vips_ready === undefined) fixture_vips_ready = Vips({ dynamicLibraries: [] });
  return await fixture_vips_ready;
}

function from_base64(value: string): Uint8Array {
  return Uint8Array.from(atob(value), (character) => character.charCodeAt(0));
}

function array_buffer(bytes: Uint8Array): ArrayBuffer {
  return new Uint8Array(bytes).buffer;
}

function webp_chunks(bytes: Uint8Array): string[] {
  const chunks: string[] = [];
  let offset = 12;
  while (offset + 8 <= bytes.length) {
    chunks.push(String.fromCharCode(...bytes.subarray(offset, offset + 4)));
    const length = bytes[offset + 4]! + bytes[offset + 5]! * 256 + bytes[offset + 6]! * 65_536 + bytes[offset + 7]! * 16_777_216;
    offset += 8 + length + (length % 2);
  }
  return chunks;
}
