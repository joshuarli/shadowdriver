import { is_system_error } from "./system_error.ts";
import * as fs from "node:fs/promises";
import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { dirname, basename } from "node:path";
import { add_profile_post, transaction, upsert_post } from "./db.ts";
import { dest_path, media_url_ext, nonempty_file, profile_key, MEDIA_DIR } from "./media.ts";
import { validate_media_urls } from "./media_selection.ts";
import { http_request } from "./http_retry.ts";
import { API_USER_AGENT } from "./web_api.ts";
import { check_abort, InstagramHttpError, RateLimitError } from "./errors.ts";
import type { ProfileScope, Reporter, ScrapedPost } from "./types.ts";
import { reporter } from "./types.ts";

async function make_temp_file(directory: string, prefix: string): Promise<string> {
  const path = `${directory}/${prefix}${randomUUID()}`;
  const file = await fs.open(path, "wx");
  await file.close();
  return path;
}

export interface SaveOptions {
  readonly media_dir?: string;
  readonly scope?: ProfileScope;
  readonly browser_fetch?: (url: string) => Promise<Uint8Array>;
  readonly captured_bodies?: ReadonlyMap<string, Uint8Array>;
  readonly fresh_files?: ReadonlySet<string>;
  readonly skip_existing_files?: boolean;
  readonly reporter?: Reporter;
  readonly signal?: AbortSignal;
  readonly on_rate_limit?: (error: InstagramHttpError) => void;
}

export async function download_bytes(url: string, signal?: AbortSignal, on_rate_limit?: (error: InstagramHttpError) => void): Promise<Uint8Array> {
  try { return await http_request(url, { "User-Agent": API_USER_AGENT, Referer: "https://www.instagram.com/" }, signal); }
  catch (error) {
    if (error instanceof InstagramHttpError && error.status === 429) on_rate_limit?.(error);
    throw error;
  }
}

export function validate_downloaded_bytes(body: Uint8Array, destination: string): void {
  if (body.length === 0) throw new Error(`${basename(destination)}: downloaded an empty file`);
  const ascii = (offset: number, length: number) => String.fromCharCode(...body.subarray(offset, offset + length));
  if (destination.endsWith(".jpg")) {
    if (body[0] === 0xff && body[1] === 0xd8) return;
    if (ascii(0, 8) === "\x89PNG\r\n\x1a\n") return;
    if (ascii(0, 4) === "RIFF" && ascii(8, 4) === "WEBP") return;
    throw new Error(`${basename(destination)}: downloaded body is not a JPEG, PNG, or WebP`);
  }
  if (destination.endsWith(".mp4") && (body.length < 12 || ascii(4, 4) !== "ftyp")) throw new Error(`${basename(destination)}: downloaded body is not an MP4`);
}

export async function atomic_write(destination: string, body: Uint8Array, signal?: AbortSignal): Promise<void> {
  check_abort(signal);
  await fs.mkdir(dirname(destination), { recursive: true });
  const pending = await make_temp_file(dirname(destination), `.${basename(destination)}.`);
  try { await fs.writeFile(pending, body); check_abort(signal); await fs.rename(pending, destination); }
  finally { await fs.rm(pending).catch((error) => { if (!(is_system_error(error, "ENOENT"))) throw error; }); }
}

/** Download staging precedes the synchronous database transaction; promotion follows it so interrupted saves remain pending. */
export async function save_post(db: DatabaseSync, post: ScrapedPost, options: SaveOptions = {}): Promise<void> {
  validate_media_urls(post);
  check_abort(options.signal);
  const output = options.reporter ?? reporter(post.shortid);
  const media_dir = options.media_dir ?? MEDIA_DIR;
  const key = options.scope ? profile_key(options.scope.username, options.scope.saved) : post.username;
  const staged: Array<{ pending: string; destination: string }> = [];
  output.progress(`download phase started (${post.media_urls.length} files)`);
  try {
    const results = await Promise.allSettled(post.media_urls.map(async (url, idx) => {
      check_abort(options.signal);
      const destination = dest_path(post.shortid, idx, post.media_urls.length, media_url_ext(post.post_type, url), media_dir, key);
      if ((options.skip_existing_files ?? true) && nonempty_file(destination)) {
        output.detail(`${destination} (${options.fresh_files?.has(destination) ? "created" : "cached"})`);
        return;
      }
      let body = options.captured_bodies?.get(url);
      if (body === undefined && options.browser_fetch) {
        try { body = await options.browser_fetch(url); }
        catch (error) {
          check_abort(options.signal);
          if (error instanceof RateLimitError || (error instanceof InstagramHttpError && error.status === 429)) { options.on_rate_limit?.(error); throw error; }
          output.detail(`browser fetch unavailable (${String(error)}); downloading from CDN`);
        }
      }
      body ??= await download_bytes(url, options.signal, options.on_rate_limit);
      check_abort(options.signal);
      validate_downloaded_bytes(body, destination);
      await fs.mkdir(dirname(destination), { recursive: true });
      const pending = await make_temp_file(dirname(destination), `.${basename(destination)}.pending.`);
      staged.push({ pending, destination });
      await fs.writeFile(pending, body);
      output.progress(`download finished file ${idx + 1}/${post.media_urls.length}`);
    }));
    const failed = results.filter((result): result is PromiseRejectedResult => result.status === "rejected");
    const rateLimit = failed.map((result) => result.reason as unknown).find((reason) => reason instanceof InstagramHttpError && reason.status === 429);
    if (rateLimit instanceof InstagramHttpError) throw new RateLimitError(post.shortid, rateLimit.retry_after, rateLimit.url);
    if (failed.length > 0) throw new AggregateError(failed.map((result) => result.reason as unknown), `${post.shortid}: ${failed.length} downloads failed: ${failed.map((result) => String(result.reason)).join("; ")}`);
    check_abort(options.signal);
    output.progress("database write started");
    transaction(db, () => {
      upsert_post(db, post);
      if (options.scope) add_profile_post(db, options.scope, post.shortid);
    });
    db.exec("PRAGMA wal_checkpoint(PASSIVE)");
    output.progress("database write finished");
    output.progress("file promotion started");
    for (const { pending, destination } of staged) { check_abort(options.signal); await fs.rename(pending, destination); }
    output.progress("file promotion finished");
  } finally {
    await Promise.all(staged.map(({ pending }) => fs.rm(pending).catch((error) => { if (!(is_system_error(error, "ENOENT"))) throw error; })));
  }
}
