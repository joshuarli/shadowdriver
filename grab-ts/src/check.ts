import * as fs from "node:fs/promises";
import type { Dirent } from "node:fs";
/** Offline reference audit for saved HTML and CSS files.
 *
 * Parsing and serialization are supplied by the caller so this filesystem and
 * path-safety layer does not depend on a particular HTML/CSS package.
 */

import { mirrorPath, UnsafeMirrorPathError } from "./mirror_fs.ts";
import { split_whitespace as splitUnicodeWhitespace, trim_whitespace } from "./whitespace.ts";

export interface RawReference {
  readonly reference_class: string;
  readonly raw: string;
  readonly navigation: boolean;
  readonly visual: boolean;
}

export interface CapturedResource {
  readonly key: string;
  readonly kind: string;
  readonly local_path: string;
  readonly content_type: string;
}

export interface ReferenceCodec {
  collect_html_references(source: string): readonly RawReference[];
  collect_css_references(source: string): readonly RawReference[];
}

export interface Violation {
  readonly containing_file: string;
  readonly reference_class: string;
  readonly raw_reference: string;
  readonly resolved_target: string | null;
  readonly reason: string;
}

export interface ReferenceInventory {
  readonly local_targets: Set<string>;
  readonly broken: Violation[];
  readonly remote_resources: Violation[];
  readonly external_navigation: Violation[];
}

export interface CheckReport {
  readonly files_checked: number;
  readonly inventory: ReferenceInventory;
  readonly visual_only: boolean;
}

export type ResolvedReference =
  | { readonly kind: "local"; readonly path: string; readonly suffix: string }
  | { readonly kind: "remote" }
  | { readonly kind: "ignored" }
  | { readonly kind: "escapes_root" };

export class CheckError extends Error {
  override name = "CheckError";
}

const HTML_EXTENSIONS = [".html", ".htm"] as const;
const VISUAL_LINK_RELS = new Set(["apple-touch-icon", "icon", "mask-icon", "shortcut", "stylesheet"]);

export function check(root: string, codec: ReferenceCodec, visual_only = true): Promise<CheckReport> {
  return check_with_options(root, codec, false, visual_only);
}

export async function check_with_options(
  root: string,
  codec: ReferenceCodec,
  include_remote_links = false,
  visual_only = true,
): Promise<CheckReport> {
  if (!(await is_directory(root))) throw new CheckError(`${root}: expected mirror root directory`);
  const files = await collect_textual_files(root);
  const known = await walk_files(root);
  const inventory = empty_inventory();
  for (const relative of files) {
    const path = await mirror_file(root, relative);
    const source = await read_utf8(path, `read ${path}`);
    const references = is_html_path(relative)
      ? codec.collect_html_references(source)
      : codec.collect_css_references(source);
    for (const reference of references) {
      await record_reference(root, known, relative, reference, include_remote_links, visual_only, inventory);
    }
  }
  return { files_checked: files.length, inventory: deduplicate_inventory(inventory), visual_only };
}

/** Audit textual artifacts listed by crawl state, counting remote references. */
export async function inspect_resources(
  root: string,
  resources: readonly CapturedResource[],
  codec: ReferenceCodec,
): Promise<ReferenceInventory> {
  const known = new Set(resources.map((resource) => resource.local_path));
  const inventory = empty_inventory();
  for (const resource of resources) {
    if (!is_textual_resource(resource)) continue;
    const path = await mirror_file(root, resource.local_path);
    const source = await read_utf8(path, `read final integrity file ${path}`);
    const references = is_html_resource(resource)
      ? codec.collect_html_references(source)
      : codec.collect_css_references(source);
    for (const reference of references) {
      await record_reference(root, known, resource.local_path, reference, true, false, inventory);
    }
  }
  return inventory;
}

export function empty_inventory(): ReferenceInventory {
  return { local_targets: new Set(), broken: [], remote_resources: [], external_navigation: [] };
}

export function resolve_reference(containing_file: string, input: string): ResolvedReference {
  const raw = trim_whitespace(input);
  if (raw === "") return { kind: "ignored" };
  if (raw.startsWith("//")) return { kind: "remote" };
  const colon = raw.indexOf(":");
  if (colon !== -1) {
    const scheme = raw.slice(0, colon);
    if (ascii_lower(scheme) === "http" || ascii_lower(scheme) === "https") return { kind: "remote" };
    if ([...scheme].every((character) => /^[A-Za-z0-9+.-]$/.test(character))) return { kind: "ignored" };
  }
  const [path, suffix] = split_suffix(raw);
  const parts = path.startsWith("/") ? [] : containing_file.split("/").slice(0, -1).filter(Boolean);
  if (path === "") return { kind: "local", path: containing_file, suffix };
  let decoded: string;
  try {
    decoded = percent_decode_once(path.replace(/^\/+/, ""));
  } catch {
    return { kind: "escapes_root" };
  }
  for (const segment of decoded.split("/")) {
    if (segment === "" || segment === ".") continue;
    if (segment === "..") {
      if (parts.length === 0) return { kind: "escapes_root" };
      parts.pop();
    } else {
      parts.push(segment);
    }
  }
  return { kind: "local", path: parts.join("/"), suffix };
}

/** Resolve a slash-separated mirror path and refuse traversal or symlinks. */
export async function mirror_file(root: string, local: string): Promise<string> {
  try { return await mirrorPath(root, local); }
  catch (error) {
    if (error instanceof UnsafeMirrorPathError) throw new CheckError(error.message);
    throw error;
  }
}

export function is_html_path(path: string): boolean {
  const lower = ascii_lower(path);
  return HTML_EXTENSIONS.some((extension) => lower.endsWith(extension));
}

export function is_css_path(path: string): boolean {
  return ascii_lower(path).endsWith(".css");
}

export function is_html_resource(resource: CapturedResource): boolean {
  return resource.kind === "page" || resource.content_type.startsWith("text/html") || is_html_path(resource.local_path);
}

export function is_textual_resource(resource: CapturedResource): boolean {
  return is_html_resource(resource) || resource.content_type.startsWith("text/css") || is_css_path(resource.local_path);
}

export function decode_html_attribute(value: string): string {
  return value.replace(/&quot;|&#34;|&#x22;|&#X22;|&amp;|&#38;|&#x26;|&#X26;/g, (entity) => {
    switch (entity) {
      case "&quot;": case "&#34;": case "&#x22;": case "&#X22;": return '"';
      default: return "&";
    }
  });
}

export function is_visual_href(tag: string, attributes: Readonly<Record<string, string>>): boolean {
  if (tag !== "link") return true;
  const relationships = new Set(split_whitespace(attributes.rel ?? "").map(ascii_lower));
  for (const rel of VISUAL_LINK_RELS) if (relationships.has(rel)) return true;
  return relationships.has("preload") && ["font", "image", "style"].includes(ascii_lower(trim_whitespace(attributes.as ?? "")));
}

export function split_whitespace(value: string): string[] {
  return splitUnicodeWhitespace(value);
}

async function record_reference(
  root: string,
  known: Set<string>,
  containing_file: string,
  reference: RawReference,
  include_remote_links: boolean,
  visual_only: boolean,
  inventory: ReferenceInventory,
): Promise<void> {
  if (visual_only && !reference.visual) return;
  const resolved = resolve_reference(containing_file, reference.raw);
  if (resolved.kind === "ignored") return;
  if (resolved.kind === "remote") {
    if (!include_remote_links) return;
    const violation: Violation = {
      containing_file,
      reference_class: reference.reference_class,
      raw_reference: reference.raw,
      resolved_target: null,
      reason: reference.navigation ? "remote-navigation-link" : "remote-resource-dependency",
    };
    (reference.navigation ? inventory.external_navigation : inventory.remote_resources).push(violation);
    return;
  }
  if (resolved.kind === "escapes_root") {
    inventory.broken.push({
      containing_file,
      reference_class: reference.reference_class,
      raw_reference: reference.raw,
      resolved_target: null,
      reason: "reference-escapes-mirror-root",
    });
    return;
  }
  const target = known_target(resolved.path, known);
  inventory.local_targets.add(target ?? resolved.path);
  let exists = false;
  if (target !== null) {
    try {
      exists = (await fs.stat(await mirror_file(root, target))).isFile();
    } catch {
      exists = false;
    }
  }
  if (!exists) inventory.broken.push({
    containing_file,
    reference_class: reference.reference_class,
    raw_reference: reference.raw,
    resolved_target: target ?? resolved.path,
    reason: "missing-or-untracked-local-target",
  });
}

function deduplicate_inventory(inventory: ReferenceInventory): ReferenceInventory {
  return {
    local_targets: inventory.local_targets,
    broken: deduplicate_violations(inventory.broken, true),
    remote_resources: deduplicate_violations(inventory.remote_resources, false),
    external_navigation: deduplicate_violations(inventory.external_navigation, false),
  };
}

function deduplicate_violations(violations: readonly Violation[], by_target: boolean): Violation[] {
  const seen = new Set<string>();
  return violations.filter((violation) => {
    const key = by_target
      ? violation.resolved_target ?? `${violation.reason}:${violation.raw_reference}`
      : `${violation.reason}:${violation.raw_reference}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

async function collect_textual_files(root: string): Promise<string[]> {
  return (await walk_paths(root)).map((path) => relative_path(root, path))
    .filter((path) => is_html_path(path) || is_css_path(path)).sort();
}

async function walk_files(root: string): Promise<Set<string>> {
  return new Set((await walk_paths(root)).map((path) => relative_path(root, path)));
}

async function walk_paths(root: string): Promise<string[]> {
  const files: string[] = [];
  const visit = async (directory: string): Promise<void> => {
    let entries: Dirent[];
    try {
      entries = await fs.readdir(directory, { withFileTypes: true });
    } catch (error) {
      throw new CheckError(`read ${directory}: ${error_message(error)}`);
    }
    for (const entry of entries) {
      const path = `${directory.replace(/\/$/, "")}/${entry.name}`;
      if (entry.isSymbolicLink()) continue;
      if (entry.isDirectory()) await visit(path);
      else if (entry.isFile()) files.push(path);
    }
  };
  await visit(root);
  return files;
}

async function read_utf8(path: string, message: string): Promise<string> {
  try {
    return await fs.readFile(path, "utf8");
  } catch (error) {
    throw new CheckError(`${message}: ${error_message(error)}`);
  }
}

async function is_directory(path: string): Promise<boolean> {
  try { return (await fs.stat(path)).isDirectory(); } catch { return false; }
}

function relative_path(root: string, path: string): string {
  const prefix = root.endsWith("/") ? root : `${root}/`;
  if (!path.startsWith(prefix)) throw new CheckError(`strip ${root} prefix from ${path}`);
  return path.slice(prefix.length).replaceAll("\\", "/");
}

function known_target(path: string, known: Set<string>): string | null {
  if (known.has(path)) return path;
  const directory = path.replace(/^\/+|\/+$/g, "");
  const index = directory === "" ? "index.html" : `${directory}/index.html`;
  return known.has(index) ? index : null;
}

function split_suffix(raw: string): [string, string] {
  const fragment = raw.indexOf("#");
  const fragment_end = fragment < 0 ? raw.length : fragment;
  const query = raw.slice(0, fragment_end).indexOf("?");
  const end = Math.min(query < 0 ? fragment_end : query, fragment_end);
  return [raw.slice(0, end), raw.slice(end)];
}

function percent_decode_once(input: string): string {
  const bytes = new TextEncoder().encode(input);
  const decoded: number[] = [];
  for (let index = 0; index < bytes.length;) {
    const high = index + 2 < bytes.length ? hex(bytes[index + 1]!) : null;
    const low = index + 2 < bytes.length ? hex(bytes[index + 2]!) : null;
    if (bytes[index] === 0x25 && high !== null && low !== null) {
      decoded.push((high << 4) | low);
      index += 3;
    } else {
      decoded.push(bytes[index]!);
      index++;
    }
  }
  return new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array(decoded));
}

function hex(byte: number): number | null {
  if (byte >= 0x30 && byte <= 0x39) return byte - 0x30;
  if (byte >= 0x61 && byte <= 0x66) return byte - 0x61 + 10;
  if (byte >= 0x41 && byte <= 0x46) return byte - 0x41 + 10;
  return null;
}

function ascii_lower(value: string): string {
  return value.replace(/[A-Z]/g, (character) => String.fromCharCode(character.charCodeAt(0) + 32));
}

function error_message(error: unknown): string { return error instanceof Error ? error.message : String(error); }
