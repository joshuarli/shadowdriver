import * as fsSync from "node:fs";
import * as fs from "node:fs/promises";
import { is_system_error } from "./system_error.ts";
import type { Dirent } from "node:fs";
import type { DatabaseSync } from "node:sqlite";
import { basename, dirname, extname, join, relative, resolve } from "node:path";
import { collection_scopes, scanned_shortids } from "./db.ts";
import { media_path, nonempty_file, profile_key, MEDIA_DIR } from "./media.ts";
import { is_post_type, text } from "./types.ts";
import { shortcode_to_media_id } from "./hq_video.ts";
import { check_abort } from "./errors.ts";
import { atomic_write } from "./save_post.ts";
import { command_output as run_output, run_command } from "./subprocess.ts";
import { confined_path, confined_target } from "./paths.ts";

export interface Caption {
  readonly likes: number;
  readonly author: string;
  readonly posted_at: Date | null;
  readonly text: string;
}

export function parse_caption(raw: string | null): Caption {
  const caption = raw?.trim() ?? "";
  const match = /^([\d,]+) likes?, [\d,]+ comments? - (\S+) on ([A-Za-z]+ \d{1,2}, \d{4})(?::(?: "([\s\S]*)"\.?)?)?$/.exec(caption);
  if (!match) return { likes: 0, author: "", posted_at: null, text: caption };
  const date = new Date(match[3] ?? "");
  return { likes: Number((match[1] ?? "0").replaceAll(",", "")), author: match[2] ?? "", posted_at: Number.isFinite(date.getTime()) ? date : null, text: match[4] ?? "" };
}

export function post_datetime_from_shortid(shortid: string): Date | null {
  try {
    const value = new Date(Number((BigInt(shortcode_to_media_id(shortid)) >> 23n) + 1_314_220_021_721n));
    return Number.isFinite(value.getTime()) ? value : null;
  } catch { return null; }
}

function escape(value: string): string {
  return value.replace(/[&<>"']/g, (character) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#x27;" })[character] ?? character);
}

function format_date(value: Date | null): string {
  if (!value) return "";
  const month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][value.getMonth()];
  return `${month} ${value.getDate()}, ${value.getFullYear()}`;
}

export interface ArchiveMedia {
  readonly type: "image" | "video";
  readonly src: string;
  readonly source: string;
  readonly legacy_source: string;
}

export interface ArchivePost {
  readonly shortid: string;
  readonly post_type: "image" | "carousel" | "video";
  readonly author: string;
  readonly archive_key: string;
  readonly archive_label: string;
  readonly caption: Caption;
  readonly posted_at: Date | null;
  readonly media: readonly ArchiveMedia[];
  thumb: string | null;
}

type Archive = Map<string, ArchivePost[]>;

export function load_posts(db: DatabaseSync, media_dir = MEDIA_DIR): Archive {
  const archive: Archive = new Map();
  for (const scope of collection_scopes(db)) {
    const key = profile_key(scope.username, scope.saved);
    const posts: ArchivePost[] = [];
    for (const shortid of scanned_shortids(db, scope)) {
      const row = db.prepare("SELECT username,caption,post_type FROM post WHERE shortid=?").get(shortid);
      if (!row || !is_post_type(row.post_type)) continue;
      const post_type = row.post_type;
      const media = db.prepare("SELECT idx,url FROM media WHERE shortid=? ORDER BY idx").all(shortid);
      if (media.length === 0) continue;
      const items = media.map((item) => {
        const source = media_path(shortid, post_type, Number(item.idx), media.length, media_dir, text(item.url), key);
        return {
          type: source.endsWith(".mp4") ? "video" as const : "image" as const,
          src: join("images", "by-profile", key, basename(source)).replaceAll("\\", "/"), source,
          legacy_source: media_path(shortid, post_type, Number(item.idx), media.length, media_dir, text(item.url)),
        };
      });
      const caption = parse_caption(text(row.caption));
      posts.push({
        shortid, post_type: row.post_type, author: caption.author || text(row.username) || "",
        archive_key: key, archive_label: `@${scope.username}${scope.saved === "saved" ? " saved" : ""}`,
        caption, posted_at: post_datetime_from_shortid(shortid) ?? caption.posted_at, media: items, thumb: null,
      });
    }
    posts.sort((a, b) => (b.posted_at?.getTime() ?? -Infinity) - (a.posted_at?.getTime() ?? -Infinity));
    if (posts.length > 0) archive.set(key, posts);
  }
  return archive;
}

function page(title: string, body: string, script = false, prefix = ""): string {
  return `<!DOCTYPE html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n<meta name="viewport" content="width=device-width, initial-scale=1">\n<title>${escape(title)}</title>\n<link rel="stylesheet" href="${prefix}assets/site.css">\n${script ? `<script src="${prefix}assets/site.js" defer></script>` : ""}\n</head>\n<body>\n${body}\n</body>\n</html>`;
}

export function post_payload(post: ArchivePost): Record<string, unknown> {
  return {
    shortid: post.shortid, post_type: post.post_type, author: post.author,
    url: `https://www.instagram.com/p/${post.shortid}/`,
    media: post.media.map(({ type, src }) => ({ type, src })),
    meta: format_date(post.posted_at), caption: post.caption.text,
  };
}

export function build_profile(key: string, posts: readonly ArchivePost[]): string {
  const label = posts[0]?.archive_label ?? `@${key}`;
  const items = posts.map((post) => {
    const first = post.media[0];
    if (!first) return "";
    const thumbnail = post.thumb ?? first.src;
    const icons = `${post.media.length > 1 ? '<img class="carousel-icon" src="assets/carousel.svg" alt="" aria-hidden="true">' : ""}${post.media.some((media) => media.type === "video") ? '<img class="play-icon" src="assets/play.svg" alt="" aria-hidden="true">' : ""}`;
    const media = thumbnail.endsWith(".mp4")
      ? `<video src="${escape(thumbnail)}" muted playsinline preload="metadata"></video>`
      : `<img src="${escape(thumbnail)}" alt="" loading="lazy">`;
    return `<a class="grid-item" href="p/${post.shortid}" data-open-modal="${post.shortid}">${media}${icons}</a>`;
  }).join("");
  return page(label, `<header class="profile-header"><a href="index.html" class="back">&#8592; All profiles</a><h1>${escape(label)}</h1><div class="post-count">${posts.length} posts</div></header><main class="grid" data-posts-src="data/${escape(key)}.json">${items}</main><div class="modal" id="post-modal" aria-hidden="true"><button class="modal-backdrop" type="button" data-close-modal aria-label="Close post"></button><div class="modal-content"><button class="modal-close" type="button" data-close-modal aria-label="Close post">&#x2715;</button><div class="carousel" id="modal-carousel"></div><div class="modal-caption"><div class="modal-author"></div><div class="modal-meta"></div><a class="modal-post-link" href="#" target="_blank" rel="noopener">View on Instagram</a><div class="modal-text"></div></div></div></div>`, true);
}

export function build_post_page(post: ArchivePost): string {
  const author = post.author ? `@${post.author}` : post.archive_label;
  const media = post.media.map((item) => `<figure class="single-post-media">${item.type === "video" ? `<video src="../${escape(item.src)}" controls loop playsinline preload="metadata"></video>` : `<img src="../${escape(item.src)}" alt="" loading="lazy">`}</figure>`).join("");
  return page(`${author} / ${post.shortid}`, `<header class="profile-header"><a href="../${escape(post.archive_key)}.html" class="back">&#8592; ${escape(post.archive_label)}</a><h1>${escape(author)}</h1><a class="back" href="https://www.instagram.com/p/${post.shortid}/" target="_blank" rel="noopener">Instagram</a></header><main class="single-post"><section class="single-post-gallery">${media}</section><section class="single-post-caption"><div class="modal-author">${escape(author)}</div><div class="modal-meta">${escape(format_date(post.posted_at))}</div><div class="modal-text">${escape(post.caption.text)}</div></section></main>`, false, "../");
}

async function write_if_changed(path: string, value: string | Uint8Array, signal?: AbortSignal): Promise<boolean> {
  const bytes = typeof value === "string" ? new TextEncoder().encode(value) : value;
  try {
    const previous = await fs.readFile(path);
    if (previous.length === bytes.length && previous.every((byte, idx) => byte === bytes[idx])) return false;
  } catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
  await atomic_write(path, bytes, signal);
  return true;
}

async function materialize(source: string, destination: string, signal?: AbortSignal): Promise<boolean> {
  check_abort(signal);
  const src = resolve(source); const dst = resolve(destination);
  if (src === dst) {
    const info = await fs.lstat(dst);
    if (!info.isSymbolicLink()) return false;
    source = await fs.realpath(source);
  }
  const sourceInfo = await fs.stat(source);
  try {
    const info = await fs.lstat(destination);
    if (!info.isSymbolicLink() && info.isFile() && info.size === sourceInfo.size && info.mtime?.getTime() === sourceInfo.mtime?.getTime()) return false;
  } catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
  await fs.mkdir(dirname(destination), { recursive: true });
  const temporary = await fs.mkdtemp(join(dirname(destination), ".media."));
  const pending = join(temporary, basename(destination));
  try {
    try { await fs.link(source, pending); }
    catch { await fs.copyFile(source, pending); if (sourceInfo.atime && sourceInfo.mtime) await fs.utimes(pending, sourceInfo.atime, sourceInfo.mtime); }
    check_abort(signal);
    await fs.rename(pending, destination);
    return true;
  } finally { await fs.rm(temporary, { recursive: true }); }
}

async function children(root: string, relative_path: string): Promise<Dirent[]> {
  const path = confined_path(root, relative_path);
  try { return await fs.readdir(path, { withFileTypes: true }); }
  catch (error) { if (is_system_error(error, "ENOENT")) return []; throw error; }
}

async function files_under(root: string, relative_path: string): Promise<string[]> {
  const files: string[] = [];
  for (const entry of await children(root, relative_path)) {
    const child_relative = join(relative_path, entry.name);
    const child = confined_path(root, child_relative);
    if (entry.isDirectory() && !entry.isSymbolicLink()) files.push(...await files_under(root, child_relative));
    else files.push(child);
  }
  return files;
}

async function migrate_profile_symlinks(out: string): Promise<number> {
  const base = "images/by-profile";
  let migrated = 0;
  for (const profile of await children(out, base)) {
    if (!profile.isDirectory() || profile.isSymbolicLink()) continue;
    const directory = join(base, profile.name);
    for (const entry of await children(out, directory)) {
      if (!entry.isSymbolicLink()) continue;
      const item = confined_path(out, join(directory, entry.name));
      const target_text = fsSync.readlinkSync(item);
      let target = confined_target(out, resolve(dirname(item), target_text));
      try { if (!(await fs.stat(target)).isFile()) continue; }
      catch (error) {
        if (!(is_system_error(error, "ENOENT"))) throw error;
        target = confined_target(out, item);
        try { if (!(await fs.stat(target)).isFile()) continue; }
        catch (fallback_error) { if (is_system_error(fallback_error, "ENOENT")) continue; throw fallback_error; }
      }
      const temporary = confined_path(out, join(directory, `.${entry.name}.migrating`));
      try {
        await fs.copyFile(target, temporary);
        await fs.rm(item);
        await fs.rename(temporary, item);
        migrated++;
      } catch (error) {
        await fs.rm(temporary).catch((cleanup_error) => {
          if (!is_system_error(cleanup_error, "ENOENT")) throw cleanup_error;
        });
        if (is_system_error(error, "ENOENT") || is_system_error(error, "EPERM")) continue;
        throw error;
      }
    }
  }
  return migrated;
}

/** Media pruning requires every referenced source; an empty or partial archive cannot establish that old files are stale. */
async function sync_media(archive: Archive, out: string, prune: boolean, signal?: AbortSignal): Promise<{ copied: number; removed: number; missing: number }> {
  let copied = 0; let removed = 0; let missing = 0;
  if (archive.size === 0) return { copied, removed, missing };
  await migrate_profile_symlinks(out);
  const expected = new Set<string>();
  for (const posts of archive.values()) for (const post of posts) for (const media of post.media) {
    check_abort(signal);
    const destination = confined_path(out, media.src);
    expected.add(resolve(destination));
    if (!nonempty_file(media.source) && nonempty_file(media.legacy_source)) {
      if (await materialize(media.legacy_source, media.source, signal)) copied++;
    }
    if (!nonempty_file(media.source)) { missing++; continue; }
    if (await materialize(media.source, destination, signal)) copied++;
  }
  if (prune && missing === 0) {
    check_abort(signal);
    const base = "images/by-profile";
    for (const entry of await children(out, base)) {
      const directory = confined_path(out, join(base, entry.name));
      check_abort(signal);
      if (!entry.isDirectory() || entry.isSymbolicLink()) { await fs.rm(directory, { recursive: entry.isDirectory() }); removed++; continue; }
      for (const item of await children(out, join(base, entry.name))) {
        check_abort(signal);
        const path = confined_path(out, join(base, entry.name, item.name));
        if (!expected.has(resolve(path))) { await fs.rm(path, { recursive: item.isDirectory() && !item.isSymbolicLink() }); removed++; }
      }
      if ((await children(out, join(base, entry.name))).length === 0) await fs.rmdir(directory);
    }
    for (const entry of await children(out, "images")) {
      check_abort(signal);
      if (/^[A-Za-z0-9_-]{2}$/.test(entry.name)) {
        await fs.rm(confined_path(out, join("images", entry.name)), { recursive: entry.isDirectory() && !entry.isSymbolicLink() }); removed++;
      }
    }
  }
  return { copied, removed, missing };
}

type ThumbnailBackend = "ffmpeg-webp" | "ffmpeg-jpg-sips" | "ffmpeg-jpg-cwebp";

export function select_thumbnail_backend(encoders: string | null, sips_formats: string | null, has_cwebp: boolean, macos: boolean): ThumbnailBackend {
  if (encoders === null) throw new Error("ffmpeg is required to generate thumbnails");
  if (/\blibwebp\b/.test(encoders)) return "ffmpeg-webp";
  if (!/\bmjpeg\b/.test(encoders)) throw new Error("ffmpeg supports neither libwebp nor mjpeg thumbnails");
  if (macos && sips_formats?.split("\n").some((line) => /webp/i.test(line) && line.includes("Writable"))) return "ffmpeg-jpg-sips";
  if (has_cwebp) return "ffmpeg-jpg-cwebp";
  throw new Error("ffmpeg lacks libwebp and no WebP converter is available");
}

async function command_output(binary: string, args: string[]): Promise<string | null> {
  try {
    const result = await run_output(binary, args);
    return result.success ? new TextDecoder().decode(result.stdout) : null;
  } catch (error) { if (is_system_error(error, "ENOENT")) return null; throw error; }
}

async function thumbnail_backend(): Promise<ThumbnailBackend> {
  const encoders = await command_output("ffmpeg", ["-hide_banner", "-encoders"]);
  if (encoders === null || /\blibwebp\b/.test(encoders) || !/\bmjpeg\b/.test(encoders)) {
    return select_thumbnail_backend(encoders, null, false, process.platform === "darwin");
  }
  const formats = process.platform === "darwin" ? await command_output("sips", ["--formats"]) : null;
  const has_cwebp = await command_output("cwebp", ["-version"]) !== null;
  return select_thumbnail_backend(encoders, formats, has_cwebp, process.platform === "darwin");
}

export async function generate_thumbnail(source: string, destination: string, backend: ThumbnailBackend, signal?: AbortSignal, execute: typeof run_command = run_command): Promise<void> {
  await fs.mkdir(dirname(destination), { recursive: true });
  const temporary = await fs.mkdtemp(join(dirname(destination), ".thumb."));
  try {
    const output = join(temporary, "thumbnail.webp");
    const jpg = join(temporary, "thumbnail.jpg");
    const video = /\.(mp4|mov|m4v|webm)$/i.test(source);
    let lastError: unknown;
    for (const seek of video ? ["1", "0"] : [null]) {
      try {
        const args = ["-hide_banner", "-loglevel", "error", "-y", ...(seek === null ? [] : ["-ss", seek]), "-i", source,
          "-vf", "scale='min(640,iw)':'min(640,ih)':force_original_aspect_ratio=decrease", "-frames:v", "1"];
        if (backend === "ffmpeg-webp") await execute("ffmpeg", [...args, "-c:v", "libwebp", "-quality", "80", output], signal);
        else {
          await execute("ffmpeg", [...args, "-q:v", "3", jpg], signal);
          if (backend === "ffmpeg-jpg-sips") await execute("sips", ["-s", "format", "webp", jpg, "--out", output], signal);
          else await execute("cwebp", ["-quiet", "-q", "80", jpg, "-o", output], signal);
        }
        if (!nonempty_file(output)) throw new Error(`thumbnail generation produced no output: ${source}`);
        check_abort(signal);
        await fs.rename(output, destination);
        return;
      } catch (error) { check_abort(signal); lastError = error; }
    }
    throw lastError;
  } finally { await fs.rm(temporary, { recursive: true }); }
}

export async function run_thumbnail_workers(tasks: readonly (readonly [string, string])[], backend: ThumbnailBackend, worker_count: number, signal?: AbortSignal, generate: typeof generate_thumbnail = generate_thumbnail): Promise<number> {
  let generated = 0;
  let cursor = 0;
  const results = await Promise.allSettled(Array.from({ length: Math.min(tasks.length, worker_count) }, async () => {
    while (cursor < tasks.length) {
      check_abort(signal);
      const item = tasks[cursor++];
      if (!item) return;
      await generate(item[1], item[0], backend, signal);
      generated++;
      console.log(`thumbnails: ${generated}/${tasks.length}`);
    }
  }));
  const failure = results.find((result) => result.status === "rejected");
  if (failure?.status === "rejected") throw failure.reason;
  return generated;
}

async function sync_thumbnails(archive: Archive, out: string, signal?: AbortSignal): Promise<{ generated: number; removed: number; missing: number }> {
  const expected = new Set<string>();
  const queue = new Map<string, string>();
  let missing = 0;
  for (const posts of archive.values()) for (const post of posts) {
    const first = post.media[0];
    if (!first) continue;
    const stem = basename(first.src, extname(first.src));
    const shortid = stem.replace(/_\d+$/, "");
    const relativePath = join("thumbs", shortid.slice(-2).toLowerCase(), `${stem}.webp`);
    const destination = confined_path(out, relativePath);
    expected.add(resolve(destination));
    if (!nonempty_file(first.source)) { post.thumb = first.src; missing++; continue; }
    post.thumb = relativePath.replaceAll("\\", "/");
    if (!nonempty_file(destination)) queue.set(destination, first.source);
  }
  let generated = 0;
  if (queue.size > 0) {
    const backend = await thumbnail_backend();
    generated = await run_thumbnail_workers([...queue].map(([destination, source]) => [destination, source] as const), backend, navigator.hardwareConcurrency || 1, signal);
  }
  let removed = 0;
  for (const path of await files_under(out, "thumbs")) {
    check_abort(signal);
    if (!expected.has(resolve(path))) { await fs.rm(path); removed++; }
  }
  return { generated, removed, missing };
}

export interface BuildOptions {
  readonly media_dir?: string;
  readonly out?: string;
  readonly signal?: AbortSignal;
}

export async function build(db: DatabaseSync, options: BuildOptions = {}): Promise<void> {
  const out = options.out ?? "site";
  const archive = load_posts(db, options.media_dir ?? MEDIA_DIR);
  console.log(`Building ${archive.size} collections from SQLite`);
  await fs.mkdir(out, { recursive: true });
  for (const name of ["site.js", "site.css", "carousel.svg", "play.svg"]) {
    await write_if_changed(confined_path(out, join("assets", name)), await fs.readFile(new URL(`../web/assets/${name}`, import.meta.url)), options.signal);
  }
  const represented = new Set([...archive].flatMap(([scope, posts]) => posts.map((post) => `${scope}:${post.shortid}`)));
  const prune = db.prepare("SELECT DISTINCT m.shortid,p.username FROM media m JOIN post p ON p.shortid=m.shortid").all().every((row) => typeof row.shortid === "string" && typeof row.username === "string" && represented.has(`${row.username}:${row.shortid}`));
  const media = await sync_media(archive, out, prune, options.signal);
  const thumbs = await sync_thumbnails(archive, out, options.signal);
  const expectedData = new Set<string>();
  const expectedPosts = new Set<string>();
  const standalone = new Map<string, ArchivePost>();
  for (const [key, posts] of archive) {
    const data = confined_path(out, join("data", `${key}.json`));
    expectedData.add(resolve(data));
    await write_if_changed(data, JSON.stringify({ posts: posts.map(post_payload) }), options.signal);
    await write_if_changed(confined_path(out, `${key}.html`), build_profile(key, posts), options.signal);
    for (const post of posts) if (!standalone.has(post.shortid)) standalone.set(post.shortid, post);
  }
  for (const [shortid, post] of standalone) {
    const path = confined_path(out, join("p", shortid));
    expectedPosts.add(resolve(path));
    await write_if_changed(path, build_post_page(post), options.signal);
  }
  for (const [directory, expected] of [["data", expectedData], ["p", expectedPosts]] as const) {
    for (const path of await files_under(out, directory)) {
      if ((directory !== "data" || path.endsWith(".json")) && !expected.has(resolve(path))) await fs.rm(path);
    }
  }
  const index = [...archive].sort(([a], [b]) => a.localeCompare(b)).map(([key, posts]) => `<li><a href="${escape(key)}.html">${escape(posts[0]?.archive_label ?? key)}</a></li>`).join("");
  await write_if_changed(confined_path(out, "index.html"), page("Instagram Archive", `<header class="index-header"><h1>Instagram Archive</h1></header><main class="index-list"><ul>${index}</ul></main>`), options.signal);
  console.log(`Site written to ${relative(process.cwd(), resolve(out)) || "."}/: ${media.copied} media copied, ${media.removed} stale media removed, ${thumbs.generated} thumbnails generated, ${media.missing} media missing`);
}
