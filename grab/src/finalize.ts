import * as fs from "node:fs/promises";
/** Narrow, manifest-backed final mirror pass.
 *
 * Image decoding/encoding and HTML/CSS parsing are supplied by the caller.
 * This module owns candidate selection, durable publication, reference mapping,
 * manifest transitions, and the integrity report.
 */

import {
  CheckError,
  inspect_resources,
  is_html_resource,
  is_textual_resource,
  mirror_file,
  resolve_reference,
  type CapturedResource,
  type ReferenceCodec,
  type ReferenceInventory,
  type Violation,
} from "./check.ts";
import { writeMirrorFile } from "./mirror_fs.ts";

export interface ResourceMeta {
  readonly local_path: string;
  readonly content_type: string;
  readonly content_length: number;
  readonly content_hash: string;
  readonly etag: null;
  readonly last_modified: null;
}

export interface FinalizationState {
  completed_resources(): readonly CapturedResource[];
  mark_asset_finalized(key: string, meta: ResourceMeta): void | Promise<void>;
}

export type ImageFormat = "jpeg" | "png" | "webp" | "other";
export type WebpResult =
  | { readonly kind: "encoded"; readonly bytes: Uint8Array }
  | { readonly kind: "already_webp" }
  | { readonly kind: "skipped"; readonly reason: string };

export interface FinalizationCodec extends ReferenceCodec {
  sniff_image(bytes: Uint8Array): ImageFormat;
  encode_webp(bytes: Uint8Array): WebpResult | Promise<WebpResult>;
  /** Rewrite only the reference forms owned by the HTML finalization pass. */
  rewrite_html_references(
    source: string,
    containing_file: string,
    map_reference: (raw: string) => string | null,
  ): string;
  /** Rewrite CSS url()/import references while preserving all other source. */
  rewrite_css_references(source: string, map_reference: (raw: string) => string | null): string;
  /** Return a URL-safe reference from a containing directory to a mirror path. */
  relative_path(containing_directory: string, destination: string): string;
}

export interface FinalizationSummary {
  image_candidates: number;
  images_converted: number;
  images_kept_original: number;
  images_skipped: number;
  bytes_before: number;
  bytes_after: number;
  bytes_saved: number;
  broken_local_references: number;
  remote_resource_dependencies: number;
  external_navigation_count: number;
  /** Retained for report compatibility; the source implementation never increments it. */
  policy_excluded_references: number;
  integrity_clean: boolean;
  report_path: string;
  infrastructure_error: string | null;
  percent_saved(): number;
}

export class FinalizeError extends Error {
  override name = "FinalizeError";
}

interface Conversion {
  readonly key: string;
  readonly source: string;
  readonly destination: string;
  readonly bytes: Uint8Array;
  readonly was_encoded: boolean;
}

/** Run once all crawl queues have drained. */
export async function run(root: string, state: FinalizationState, codec: FinalizationCodec): Promise<FinalizationSummary> {
  try {
    return await run_inner(root, state, codec);
  } catch (error) {
    if (error instanceof CheckError) throw new FinalizeError(error.message);
    throw error;
  }
}

async function run_inner(root: string, state: FinalizationState, codec: FinalizationCodec): Promise<FinalizationSummary> {
  const resources = state.completed_resources();
  const initial = await inspect_resources(root, resources, codec);
  const summary = new_summary();
  const conversions = await recover_interrupted_conversions(root, resources, initial.local_targets, codec);
  const recovered_sources = new Set(conversions.map((conversion) => conversion.source));
  for (const conversion of conversions) {
    summary.image_candidates++;
    summary.bytes_before += await file_size(root, conversion.source);
  }

  const candidates = await image_candidates(root, resources, initial.local_targets, codec);
  const filtered = candidates.filter((resource) => !recovered_sources.has(resource.local_path));
  const occupied = new Set(resources.map((resource) => resource.local_path));
  const preferred_counts = preferred_destination_counts(filtered);

  for (const resource of filtered) {
    summary.image_candidates++;
    const source_path = await mirror_file(root, resource.local_path);
    let source_bytes: Uint8Array;
    try {
      source_bytes = await fs.readFile(source_path);
    } catch (error) {
      summary.images_skipped++;
      summary.images_kept_original++;
      console.warn(`cannot read image for finalization: ${source_path}: ${error_message(error)}`);
      continue;
    }
    summary.bytes_before += source_bytes.byteLength;
    const destination = await destination_for(resource.local_path, resource.key, preferred_counts, occupied);
    const result = await codec.encode_webp(source_bytes);
    if (result.kind === "encoded" && is_smaller(result.bytes, source_bytes)) {
      await atomic_write(root, destination, result.bytes);
      conversions.push({ key: resource.key, source: resource.local_path, destination, bytes: result.bytes, was_encoded: true });
    } else if (result.kind === "already_webp") {
      await atomic_write(root, destination, source_bytes);
      conversions.push({ key: resource.key, source: resource.local_path, destination, bytes: source_bytes, was_encoded: false });
    } else if (result.kind === "encoded") {
      summary.images_kept_original++;
      summary.bytes_after += source_bytes.byteLength;
    } else {
      summary.images_skipped++;
      summary.images_kept_original++;
      summary.bytes_after += source_bytes.byteLength;
      console.debug(`image optimization skipped: ${source_path}: ${result.reason}`);
    }
  }

  const mapping = new Map(conversions.map((conversion) => [conversion.source, conversion.destination]));
  if (mapping.size > 0) await rewrite_references(root, resources, mapping, codec);

  const after_rewrite = await inspect_resources(root, resources, codec);
  for (const conversion of conversions) {
    if (after_rewrite.local_targets.has(conversion.source)) {
      summary.images_kept_original++;
      summary.bytes_after += await file_size(root, conversion.source);
      continue;
    }
    const size = conversion.bytes.byteLength;
    const digest = await sha256_hex(conversion.bytes);
    await state.mark_asset_finalized(conversion.key, {
      local_path: conversion.destination,
      content_type: "image/webp",
      content_length: size,
      content_hash: digest,
      etag: null,
      last_modified: null,
    });
    summary.images_converted++;
    summary.bytes_after += size;
    if (conversion.was_encoded) {
      summary.bytes_saved += Math.max((await file_size(root, conversion.source)) - size, 0);
    }
    try { await fs.rm(await mirror_file(root, conversion.source)); } catch { /* A stale original is harmless. */ }
  }

  const final_resources = state.completed_resources();
  const integrity = await inspect_resources(root, final_resources, codec);
  summary.broken_local_references = integrity.broken.length;
  summary.remote_resource_dependencies = integrity.remote_resources.length;
  summary.external_navigation_count = integrity.external_navigation.length;
  summary.integrity_clean = summary.broken_local_references === 0 && summary.remote_resource_dependencies === 0;
  summary.report_path = "_grab/diagnostics/integrity.json";
  await write_report(root, summary, integrity);
  return summary;
}

export function new_summary(): FinalizationSummary {
  return {
    image_candidates: 0,
    images_converted: 0,
    images_kept_original: 0,
    images_skipped: 0,
    bytes_before: 0,
    bytes_after: 0,
    bytes_saved: 0,
    broken_local_references: 0,
    remote_resource_dependencies: 0,
    external_navigation_count: 0,
    policy_excluded_references: 0,
    integrity_clean: false,
    report_path: "",
    infrastructure_error: null,
    percent_saved() { return this.bytes_before === 0 ? 0 : this.bytes_saved * 100 / this.bytes_before; },
  };
}

export function failed(reason: string): FinalizationSummary {
  const summary = new_summary();
  summary.infrastructure_error = reason;
  return summary;
}

export async function image_candidates(
  root: string,
  resources: readonly CapturedResource[],
  referenced: ReadonlySet<string>,
  codec: FinalizationCodec,
): Promise<CapturedResource[]> {
  const candidates: CapturedResource[] = [];
  for (const resource of resources) {
    if (resource.kind !== "asset" || !referenced.has(resource.local_path) || !nominal_image_resource(resource)) continue;
    try {
      const data = await fs.readFile(await mirror_file(root, resource.local_path));
      if (["jpeg", "png", "webp"].includes(codec.sniff_image(data))) candidates.push(resource);
    } catch { /* Missing or unreadable assets stay as captured. */ }
  }
  return candidates;
}

function nominal_image_resource(resource: CapturedResource): boolean {
  const extension = resource.local_path.slice(resource.local_path.lastIndexOf(".") + 1).toLowerCase();
  return ["jpg", "jpeg", "png"].includes(extension)
    || resource.content_type.startsWith("image/jpeg")
    || resource.content_type.startsWith("image/png");
}

async function recover_interrupted_conversions(
  root: string,
  resources: readonly CapturedResource[],
  referenced: ReadonlySet<string>,
  codec: FinalizationCodec,
): Promise<Conversion[]> {
  const recovered: Conversion[] = [];
  for (const resource of resources) {
    if (resource.kind !== "asset" || referenced.has(resource.local_path) || !nominal_image_resource(resource)) continue;
    let source_bytes: Uint8Array;
    try { source_bytes = await fs.readFile(await mirror_file(root, resource.local_path)); } catch { continue; }
    const source_format = codec.sniff_image(source_bytes);
    if (!["jpeg", "png", "webp"].includes(source_format)) continue;
    for (const destination of await recovery_destinations(resource.local_path, resource.key)) {
      if (!referenced.has(destination)) continue;
      let data: Uint8Array;
      try { data = await fs.readFile(await mirror_file(root, destination)); } catch { continue; }
      if (codec.sniff_image(data) !== "webp") continue;
      recovered.push({
        key: resource.key,
        source: resource.local_path,
        destination,
        bytes: data,
        was_encoded: source_format !== "webp",
      });
      break;
    }
  }
  return recovered;
}

async function recovery_destinations(source: string, key: string): Promise<string[]> {
  const preferred = preferred_destination(source);
  if (preferred === null) return [];
  const stem = preferred.slice(0, -".webp".length);
  return [preferred, `${stem}__src-${(await sha256_hex(new TextEncoder().encode(key))).slice(0, 12)}.webp`];
}

function preferred_destination_counts(resources: readonly CapturedResource[]): Map<string, number> {
  const counts = new Map<string, number>();
  for (const resource of resources) {
    const preferred = preferred_destination(resource.local_path);
    if (preferred !== null) counts.set(preferred, (counts.get(preferred) ?? 0) + 1);
  }
  return counts;
}

async function destination_for(source: string, key: string, counts: ReadonlyMap<string, number>, occupied: ReadonlySet<string>): Promise<string> {
  const preferred = preferred_destination(source);
  if (preferred === null) throw new FinalizeError(`no filename for ${source}`);
  const conflict = (counts.get(preferred) ?? 0) > 1 || (occupied.has(preferred) && preferred !== source);
  if (!conflict) return preferred;
  return `${preferred.slice(0, -".webp".length)}__src-${(await sha256_hex(new TextEncoder().encode(key))).slice(0, 12)}.webp`;
}

function preferred_destination(source: string): string | null {
  const slash = source.lastIndexOf("/") + 1;
  const dot = source.slice(slash).lastIndexOf(".");
  const stem = dot === -1 ? source : source.slice(0, slash + dot);
  return stem === "" ? null : `${stem}.webp`;
}

async function rewrite_references(
  root: string,
  resources: readonly CapturedResource[],
  mapping: ReadonlyMap<string, string>,
  codec: FinalizationCodec,
): Promise<void> {
  for (const resource of resources) {
    if (!is_textual_resource(resource)) continue;
    const path = await mirror_file(root, resource.local_path);
    let input: string;
    try { input = await fs.readFile(path, "utf8"); } catch (error) {
      throw new FinalizeError(`read finalization reference file ${path}: ${error_message(error)}`);
    }
    const map_reference = (raw: string): string | null => {
      const resolved = resolve_reference(resource.local_path, raw);
      if (resolved.kind !== "local") return null;
      const destination = mapping.get(resolved.path);
      if (destination === undefined) return null;
      const directory = resource.local_path.includes("/") ? resource.local_path.slice(0, resource.local_path.lastIndexOf("/")) : "";
      return `${codec.relative_path(directory, destination)}${resolved.suffix}`;
    };
    const output = is_html_resource(resource)
      ? codec.rewrite_html_references(input, resource.local_path, map_reference)
      : codec.rewrite_css_references(input, map_reference);
    if (output !== input) await atomic_write(root, resource.local_path, new TextEncoder().encode(output));
  }
}

async function file_size(root: string, local: string): Promise<number> {
  try { return (await fs.stat(await mirror_file(root, local))).size; } catch { return 0; }
}

function is_smaller(candidate: Uint8Array, original: Uint8Array): boolean {
  return candidate.byteLength < original.byteLength;
}

async function atomic_write(root: string, local: string, bytes: Uint8Array): Promise<void> {
  try { await writeMirrorFile(root, local, bytes); }
  catch (error) { throw new FinalizeError(`publish ${local}: ${error_message(error)}`); }
}

async function write_report(root: string, summary: FinalizationSummary, inventory: ReferenceInventory): Promise<void> {
  const violations = [...inventory.broken, ...inventory.remote_resources];
  violations.sort((left, right) => compare_tuple(
    [left.containing_file, left.reference_class, left.raw_reference],
    [right.containing_file, right.reference_class, right.raw_reference],
  ));
  const path = await mirror_file(root, summary.report_path);
  await atomic_write(root, summary.report_path, new TextEncoder().encode(integrity_json(summary, violations)));
}

export function integrity_json(summary: FinalizationSummary, violations: readonly Violation[]): string {
  const rendered = violations.map(violation_json).join(",");
  return `{\n"schema_version":1,"image_candidates":${summary.image_candidates},"images_converted":${summary.images_converted},` +
    `"images_kept_original":${summary.images_kept_original},"images_skipped":${summary.images_skipped},` +
    `"bytes_before":${summary.bytes_before},"bytes_after":${summary.bytes_after},"bytes_saved":${summary.bytes_saved},` +
    `"broken_local_references":${summary.broken_local_references},"remote_resource_dependencies":${summary.remote_resource_dependencies},` +
    `"external_navigation_count":${summary.external_navigation_count},"policy_excluded_references":${summary.policy_excluded_references},` +
    `"integrity_clean":${summary.integrity_clean ? "true" : "false"},"violations":[${rendered}]\n}`;
}

function violation_json(violation: Violation): string {
  return `{"containing_file":${JSON.stringify(violation.containing_file)},` +
    `"reference_class":${JSON.stringify(violation.reference_class)},` +
    `"raw_reference":${JSON.stringify(violation.raw_reference)},` +
    `"resolved_target":${violation.resolved_target === null ? "null" : JSON.stringify(violation.resolved_target)},` +
    `"reason":${JSON.stringify(violation.reason)}}`;
}

async function sha256_hex(bytes: Uint8Array): Promise<string> {
  const input = new Uint8Array(bytes.byteLength);
  input.set(bytes);
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", input.buffer));
  return Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function compare_tuple(left: readonly string[], right: readonly string[]): number {
  for (let index = 0; index < left.length; index++) {
    if (left[index]! < right[index]!) return -1;
    if (left[index]! > right[index]!) return 1;
  }
  return 0;
}
function error_message(error: unknown): string { return error instanceof Error ? error.message : String(error); }
