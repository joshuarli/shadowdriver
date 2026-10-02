import { Schema } from "effect";
import { ProtocolError } from "./types.ts";
import type { JSONValue, PageFingerprint } from "./types.ts";
import { sha256Hex } from "./hash.ts";

const CaptureSchema = Schema.Struct({
  html: Schema.String, url: Schema.String, title: Schema.String,
  canvases: Schema.Array(Schema.String), readiness: Schema.Record(Schema.String, Schema.MutableJson),
});
const Count = Schema.Int.check(Schema.isGreaterThanOrEqualTo(0));
const FingerprintSchema = Schema.Struct({
  text: Schema.String, textTruncated: Schema.Boolean,
  elementCount: Count, linkCount: Count, imageCount: Count, loadedImageCount: Count,
  stylesheetCount: Count, controlCount: Count, documentWidth: Count, documentHeight: Count,
  viewportWidth: Count, viewportHeight: Count,
});

function decodeJson<S extends Schema.ConstraintDecoder<unknown>>(schema: S, value: JSONValue, description: string): S["Type"] {
  try { return Schema.decodeUnknownSync(Schema.fromJsonString(schema))(value); }
  catch (cause) { throw new ProtocolError(`invalid ${description}: ${String(cause)}`); }
}

/** Decode the shared browser serializer before any caller can publish its output. */
export function parseCapture(value: JSONValue): typeof CaptureSchema.Type {
  const capture = decodeJson(CaptureSchema, value, "page serialization");
  if (capture.html === "") throw new ProtocolError("page serialization returned an empty document");
  return capture;
}

/** Bound UTF-8 diagnostics without splitting a code point. */
export function boundedText(value: string, limit: number): { text: string; truncated: boolean } {
  const bytes = new TextEncoder().encode(value);
  if (bytes.length <= limit) return { text: value, truncated: false };
  let end = limit;
  while (end > 0 && (bytes[end]! & 0xc0) === 0x80) end--;
  return { text: new TextDecoder().decode(bytes.subarray(0, end)) + "…[truncated]", truncated: true };
}

export async function parseFingerprint(value: JSONValue): Promise<PageFingerprint> {
  const payload = decodeJson(FingerprintSchema, value, "page fingerprint");
  const { text, truncated } = boundedText(payload.text, 256 * 1024);
  const words = text.match(/\S+/gu) ?? [];
  return {
    visible_text_sha256: await sha256Hex(text), visible_text_simhash: simhash(words),
    visible_text_bytes: new TextEncoder().encode(text).length, visible_text_words: words.length,
    element_count: payload.elementCount, link_count: payload.linkCount,
    image_count: payload.imageCount, loaded_image_count: payload.loadedImageCount,
    stylesheet_count: payload.stylesheetCount, control_count: payload.controlCount,
    document_width: payload.documentWidth, document_height: payload.documentHeight,
    viewport_width: payload.viewportWidth, viewport_height: payload.viewportHeight,
    text_truncated: payload.textTruncated || truncated,
  };
}

function simhash(words: readonly string[]): bigint {
  const weights = new Array<number>(64).fill(0);
  for (const word of words) {
    let hash = 0xcbf29ce484222325n;
    for (const byte of new TextEncoder().encode(word)) hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
    for (let bit = 0; bit < 64; bit++) weights[bit] = weights[bit]! + ((hash >> BigInt(bit)) & 1n ? 1 : -1);
  }
  let result = 0n;
  for (let bit = 0; bit < 64; bit++) if (weights[bit]! > 0) result |= 1n << BigInt(bit);
  return result;
}
