import * as fsSync from "node:fs";
import * as fs from "node:fs/promises";
import { createHash } from "node:crypto";
import { DatabaseSync, type SQLOutputValue } from "node:sqlite";
import { join, relative } from "node:path";

const HASH_CHUNK_BYTES = 1 << 20;

export class DiffError extends Error {
  override name = "DiffError";
}

export interface RootStats {
  pages_ok: number;
  pages_fail: number;
  assets_ok: number;
  assets_fail: number;
}

export interface DiffEntry {
  key: string;
  kind: string;
  status1: string;
  status2: string;
  hash1: string;
  hash2: string;
}

export interface DiffResult {
  root1: string;
  root2: string;
  stats1: RootStats;
  stats2: RootStats;
  pages_same: number;
  pages_added: number;
  pages_removed: number;
  pages_changed: number;
  assets_same: number;
  assets_added: number;
  assets_removed: number;
  assets_changed: number;
  files_same: number;
  files_added: number;
  files_removed: number;
  files_changed: number;
  added_files: string[];
  removed_files: string[];
  changed_files: string[];
  changed_pages: DiffEntry[];
  added_pages: DiffEntry[];
  removed_pages: DiffEntry[];
}

export interface FileEntry {
  size: number;
  hash: string;
}

export interface ManifestEntry {
  kind: string;
  key: string;
  status: string;
  content_hash: string;
}

export interface RowDelta {
  same: number;
  added: number;
  removed: number;
  changed: number;
}

export function is_success(kind: string, status: string): boolean {
  return (kind === "page" && status === "visited") || (kind === "asset" && status === "done");
}

export function open_db(root: string): DatabaseSync {
  const statePath = join(root, "_grab", "state.db");
  try {
    if (!fsSync.statSync(statePath).isFile()) throw new Error();
  } catch {
    throw new DiffError(`${root}: no state.db found at '${statePath}'`);
  }
  try {
    return new DatabaseSync(statePath, { readOnly: true });
  } catch (error) {
    throw new DiffError(`${root}: failed to open state.db: ${error instanceof Error ? error.message : String(error)}`);
  }
}

function text_column(value: SQLOutputValue | undefined): string {
  if (value === null || value === undefined) {
    throw new DiffError("collect capture_manifest rows: unexpected NULL text column");
  }
  return String(value);
}

export function load_manifest(database: DatabaseSync): ManifestEntry[] {
  let rows: Record<string, SQLOutputValue>[];
  try {
    rows = database.prepare("SELECT kind,key,status,content_hash FROM capture_manifest").all();
  } catch (error) {
    throw new DiffError(`query capture_manifest: ${error instanceof Error ? error.message : String(error)}`);
  }
  return rows.map((row) => ({
    kind: text_column(row.kind),
    key: text_column(row.key),
    status: text_column(row.status),
    content_hash: text_column(row.content_hash),
  }));
}

export async function hash_file(path: string): Promise<string> {
  let file: Awaited<ReturnType<typeof fs.open>>;
  try {
    file = await fs.open(path, "r");
  } catch (error) {
    throw new DiffError(`${path}: failed to open file: ${error instanceof Error ? error.message : String(error)}`);
  }
  const hash = createHash("sha256");
  const buffer = new Uint8Array(HASH_CHUNK_BYTES);
  try {
    for (;;) {
      const { bytesRead } = await file.read(buffer, 0, buffer.byteLength, null);
      if (bytesRead === 0) break;
      hash.update(buffer.subarray(0, bytesRead));
    }
  } catch (error) {
    throw new DiffError(`${path}: failed to hash file: ${error instanceof Error ? error.message : String(error)}`);
  } finally {
    await file.close();
  }
  return hash.digest("hex");
}

export async function load_files(root: string): Promise<Map<string, FileEntry>> {
  const files = new Map<string, FileEntry>();
  await collect_files(root, root, files);
  return files;
}

async function collect_files(root: string, directory: string, files: Map<string, FileEntry>): Promise<void> {
  let entries: import("node:fs").Dirent[];
  try {
    entries = await fs.readdir(directory, { withFileTypes: true });
  } catch (error) {
    throw new DiffError(`${directory}: failed to read directory: ${error instanceof Error ? error.message : String(error)}`);
  }
  for (const entry of entries) {
    const path = join(directory, entry.name);
    const pathFromRoot = relative(root, path).split("\\").join("/");
    if (pathFromRoot === "_grab") continue;
    if (entry.isDirectory()) {
      await collect_files(root, path, files);
      continue;
    }
    let size: number;
    try {
      size = (await fs.stat(path)).size;
    } catch (error) {
      throw new DiffError(`${path}: failed to stat file: ${error instanceof Error ? error.message : String(error)}`);
    }
    files.set(pathFromRoot, { size, hash: await hash_file(path) });
  }
}

export function make_entry(entry1: ManifestEntry, entry2: ManifestEntry | undefined): DiffEntry {
  return {
    key: entry1.key,
    kind: entry1.kind,
    status1: entry1.status,
    status2: entry2?.status ?? "",
    hash1: entry1.content_hash,
    hash2: entry2?.content_hash ?? "",
  };
}

function empty_result(root1: string, root2: string): DiffResult {
  return {
    root1,
    root2,
    stats1: { pages_ok: 0, pages_fail: 0, assets_ok: 0, assets_fail: 0 },
    stats2: { pages_ok: 0, pages_fail: 0, assets_ok: 0, assets_fail: 0 },
    pages_same: 0,
    pages_added: 0,
    pages_removed: 0,
    pages_changed: 0,
    assets_same: 0,
    assets_added: 0,
    assets_removed: 0,
    assets_changed: 0,
    files_same: 0,
    files_added: 0,
    files_removed: 0,
    files_changed: 0,
    added_files: [],
    removed_files: [],
    changed_files: [],
    changed_pages: [],
    added_pages: [],
    removed_pages: [],
  };
}

export function is_empty(result: DiffResult): boolean {
  return result.pages_added === 0 && result.pages_removed === 0 && result.pages_changed === 0 &&
    result.assets_added === 0 && result.assets_removed === 0 && result.assets_changed === 0 &&
    result.files_added === 0 && result.files_removed === 0 && result.files_changed === 0;
}

export function compute(
  root1: string,
  root2: string,
  entries1: readonly ManifestEntry[],
  entries2: readonly ManifestEntry[],
  files1: ReadonlyMap<string, FileEntry>,
  files2: ReadonlyMap<string, FileEntry>,
): DiffResult {
  const result = empty_result(root1, root2);
  const map1 = new Map(entries1.map((entry) => [`${entry.kind}\0${entry.key}`, entry]));
  const map2 = new Map(entries2.map((entry) => [`${entry.kind}\0${entry.key}`, entry]));
  for (const [path, file1] of files1) {
    const file2 = files2.get(path);
    if (file2 === undefined) {
      result.files_removed += 1;
      result.removed_files.push(path);
    } else if (file1.size === file2.size && file1.hash === file2.hash) result.files_same += 1;
    else {
      result.files_changed += 1;
      result.changed_files.push(path);
    }
  }
  for (const path of files2.keys()) {
    if (!files1.has(path)) {
      result.files_added += 1;
      result.added_files.push(path);
    }
  }
  result.changed_files.sort(compare_text);
  result.added_files.sort(compare_text);
  result.removed_files.sort(compare_text);
  count_stats(entries1, result.stats1);
  count_stats(entries2, result.stats2);
  const keys = [...map1.keys(), ...[...map2.keys()].filter((key) => !map1.has(key))];
  for (const composite of keys) {
    const entry1 = map1.get(composite);
    const entry2 = map2.get(composite);
    const entry = entry1 ?? entry2!;
    if (entry1 === undefined) {
      if (entry.kind === "page") {
        result.pages_added += 1;
        result.added_pages.push(make_entry(entry, undefined));
      } else if (entry.kind === "asset") result.assets_added += 1;
      continue;
    }
    if (entry2 === undefined) {
      if (entry.kind === "page") {
        result.pages_removed += 1;
        result.removed_pages.push(make_entry(entry1, undefined));
      } else if (entry.kind === "asset") result.assets_removed += 1;
      continue;
    }
    const ok1 = is_success(entry1.kind, entry1.status);
    const ok2 = is_success(entry2.kind, entry2.status);
    if (ok1 && ok2) {
      const sameHash = entry1.content_hash !== "" && entry2.content_hash !== "" && entry1.content_hash === entry2.content_hash;
      if (entry.kind === "page") {
        if (sameHash) result.pages_same += 1;
        else {
          result.pages_changed += 1;
          result.changed_pages.push(make_entry(entry1, entry2));
        }
      } else if (entry.kind === "asset") {
        if (sameHash) result.assets_same += 1;
        else result.assets_changed += 1;
      }
    } else if (!ok1 && !ok2) {
      if (entry.kind === "page") result.pages_same += 1;
      else if (entry.kind === "asset") result.assets_same += 1;
    } else if (entry.kind === "page") {
      result.pages_changed += 1;
      result.changed_pages.push(make_entry(entry1, entry2));
    } else if (entry.kind === "asset") result.assets_changed += 1;
  }
  result.changed_pages.sort((a, b) => compare_text(a.key, b.key));
  result.added_pages.sort((a, b) => compare_text(a.key, b.key));
  result.removed_pages.sort((a, b) => compare_text(a.key, b.key));
  return result;
}

function count_stats(entries: readonly ManifestEntry[], stats: RootStats): void {
  for (const entry of entries) {
    const success = is_success(entry.kind, entry.status);
    if (entry.kind === "page") {
      if (success) stats.pages_ok += 1;
      else stats.pages_fail += 1;
    } else if (entry.kind === "asset") {
      if (success) stats.assets_ok += 1;
      else stats.assets_fail += 1;
    }
  }
}

function compare_text(left: string, right: string): number {
  const leftPoints = Array.from(left, (character) => character.codePointAt(0)!);
  const rightPoints = Array.from(right, (character) => character.codePointAt(0)!);
  for (let index = 0; index < Math.min(leftPoints.length, rightPoints.length); index++) {
    if (leftPoints[index]! !== rightPoints[index]!) return leftPoints[index]! - rightPoints[index]!;
  }
  return leftPoints.length - rightPoints.length;
}

export async function diff(root1: string, root2: string): Promise<DiffResult> {
  const database1 = open_db(root1);
  let database2: DatabaseSync | undefined;
  try {
    database2 = open_db(root2);
    const entries1 = load_manifest(database1);
    const entries2 = load_manifest(database2);
    const [files1, files2] = await Promise.all([load_files(root1), load_files(root2)]);
    return compute(root1, root2, entries1, entries2, files1, files2);
  } finally {
    database1.close();
    database2?.close();
  }
}

export function print_row(label: string, ok1: number, fail1: number, ok2: number, fail2: number, delta: RowDelta): string {
  return `${label.padStart(6)}: ${String(ok1).padStart(4)} ok + ${String(fail1).padStart(3)} fail  → ${String(ok2).padStart(4)} ok + ${String(fail2).padStart(3)} fail   ` +
    `(${String(delta.same).padStart(4)} same, ${String(delta.added).padStart(4)} new, ${String(delta.removed).padStart(4)} gone, ${String(delta.changed).padStart(4)} changed)`;
}

function print_section(heading: string, entries: readonly DiffEntry[]): string[] {
  return [`${heading} (${entries.length}):`, ...(entries.length ? entries.map((entry) => `  ${entry.key}`) : ["  (none)"])];
}

function print_file_section(heading: string, entries: readonly string[]): string[] {
  return entries.length ? ["", `${heading} (${entries.length}):`, ...entries.map((entry) => `  ${entry}`)] : [];
}

export function render_diff(result: DiffResult): string {
  const files1 = result.files_same + result.files_removed + result.files_changed;
  const files2 = result.files_same + result.files_added + result.files_changed;
  const lines = [
    `Files (excluding _grab): ${String(files1).padStart(5)} → ${String(files2).padStart(5)}   ` +
      `(${String(result.files_same).padStart(5)} same, ${String(result.files_added).padStart(4)} new,` +
      ` ${String(result.files_removed).padStart(4)} gone, ${String(result.files_changed).padStart(4)} changed)`,
    print_row("Pages", result.stats1.pages_ok, result.stats1.pages_fail, result.stats2.pages_ok, result.stats2.pages_fail, {
      same: result.pages_same, added: result.pages_added, removed: result.pages_removed, changed: result.pages_changed,
    }),
    print_row("Assets", result.stats1.assets_ok, result.stats1.assets_fail, result.stats2.assets_ok, result.stats2.assets_fail, {
      same: result.assets_same, added: result.assets_added, removed: result.assets_removed, changed: result.assets_changed,
    }),
  ];
  if (result.changed_pages.length || result.added_pages.length || result.removed_pages.length) lines.push("");
  lines.push(...print_section("Changed pages", result.changed_pages));
  lines.push(...print_section("New pages", result.added_pages));
  lines.push(...print_section("Gone pages", result.removed_pages));
  lines.push(...print_file_section("Changed files", result.changed_files));
  lines.push(...print_file_section("New files", result.added_files));
  lines.push(...print_file_section("Gone files", result.removed_files));
  return lines.join("\n");
}

export function print_diff(result: DiffResult, write: (text: string) => void = console.log): void {
  write(render_diff(result));
}
