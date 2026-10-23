import { is_system_error } from "./system_error.ts";
import * as fsSync from "node:fs";
import * as fs from "node:fs/promises";
import type { DatabaseSync } from "node:sqlite";
import { join } from "node:path";
import { collection_scopes, is_done, saved_int, scanned_shortids, transaction } from "./db.ts";
import { media_path, profile_key, MEDIA_DIR } from "./media.ts";
import type { ProfileScope } from "./types.ts";
import { is_post_type, text } from "./types.ts";

export function info(db: DatabaseSync, media_dir = MEDIA_DIR, images = false, usernames = false): void {
  const scopes = collection_scopes(db);
  if (usernames) { console.log(scopes.filter((scope) => scope.saved === "profile").map((scope) => `@${scope.username}`).join(" ")); return; }
  if (scopes.length === 0) { console.log("database is empty — no profiles scanned yet"); return; }
  const profiles = new Map<string, { username: string; saved: boolean; total: number; done: number; images: number; carousels: number; videos: number; following: number }>();
  let grandTotal = 0; let grandCompleted = 0;
  for (const scope of scopes) {
    const ids = scanned_shortids(db, scope);
    const completed = images ? ids.filter((id) => is_done(db, id, media_dir, scope)).length : 0;
    const following = scope.saved === "saved" ? 0 : Number(db.prepare("SELECT COUNT(*) AS count FROM profile_following WHERE username=? AND current=1").get(scope.username)?.count ?? 0);
    const row = { username: scope.username, saved: scope.saved === "saved", total: ids.length, done: completed, images: 0, carousels: 0, videos: 0, following };
    const counts = db.prepare(`SELECT p.post_type,COUNT(*) AS count FROM profile_post pp LEFT JOIN post p ON p.shortid=pp.shortid
      WHERE pp.username=? AND pp.saved=? GROUP BY p.post_type`).all(scope.username, saved_int(scope));
    for (const count of counts) {
      if (count.post_type === "image") row.images = Number(count.count);
      else if (count.post_type === "carousel") row.carousels = Number(count.count);
      else if (count.post_type === "video") row.videos = Number(count.count);
    }
    profiles.set(`${scope.username}\0${saved_int(scope)}`, row);
    grandTotal += ids.length; grandCompleted += completed;
  }
  console.log(`${"profile".padEnd(24)} ${"posts".padStart(6)} ${images ? "done" : "  -".padStart(6)} ${"follow".padStart(7)}  ${"img".padStart(5)} ${"car".padStart(5)} ${"vid".padStart(5)}`);
  console.log("-".repeat(72));
  for (const row of profiles.values()) {
    const label = `@${row.username}${row.saved ? " saved" : ""}`;
    const done = images ? String(row.done).padStart(6) : "     -";
    const line = `${label.padEnd(24)} ${String(row.total).padStart(6)} ${done} ${String(row.following).padStart(7)}  ${String(row.images).padStart(5)} ${String(row.carousels).padStart(5)} ${String(row.videos).padStart(5)}`;
    console.log(images && row.total > 0 && row.total === row.done ? `\x1b[32m${line}\x1b[0m` : line);
  }
  console.log("-".repeat(72));
  const total = `${"total".padEnd(24)} ${String(grandTotal).padStart(6)} ${images ? String(grandCompleted).padStart(6) : "     -"}`;
  console.log(images && grandTotal > 0 && grandTotal === grandCompleted ? `\x1b[32m${total}\x1b[0m` : total);
}

export async function remove_profile(db: DatabaseSync, scope: ProfileScope, media_dir = MEDIA_DIR, dry_run = false): Promise<void> {
  const key = profile_key(scope.username, scope.saved);
  const ids = scanned_shortids(db, scope);
  if (ids.length === 0) { console.log(`no posts found for @${scope.username}${scope.saved === "saved" ? " saved" : ""}`); return; }
  const paths: Array<{ shortid: string; profile: string; legacy: string }> = [];
  for (const id of ids) {
    const post = db.prepare("SELECT post_type FROM post WHERE shortid=?").get(id);
    const type = is_post_type(post?.post_type) ? post.post_type : null;
    const media = db.prepare("SELECT idx,url FROM media WHERE shortid=? ORDER BY idx").all(id);
    for (const item of media) paths.push({ shortid: id, profile: media_path(id, type, Number(item.idx), media.length, media_dir, text(item.url), key), legacy: media_path(id, type, Number(item.idx), media.length, media_dir, text(item.url)) });
  }
  console.log(`@${scope.username}${scope.saved === "saved" ? " saved" : ""}: ${ids.length} posts, ${paths.length} media files`);
  paths.forEach((path) => console.log(`  ${path.profile}`));
  if (dry_run) return;
  const orphaned = new Set(ids.filter((id) => !db.prepare(
    "SELECT 1 FROM profile_post WHERE shortid=? AND NOT (username=? AND saved=?)",
  ).get(id, scope.username, saved_int(scope))));
  let deleted = 0;
  for (const path of paths) {
    for (const candidate of orphaned.has(path.shortid) ? [path.profile, path.legacy] : [path.profile]) {
      try {
        if ((await fs.lstat(candidate)).isDirectory()) await fs.rmdir(candidate);
        else await fs.rm(candidate);
        deleted++;
      }
      catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
    }
  }
  try {
    const directory = join(media_dir, "by-profile", key);
    const entries = fsSync.readdirSync(directory);
    if (entries.length === 0) await fs.rmdir(directory);
  } catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
  transaction(db, () => {
    db.prepare("DELETE FROM profile_post WHERE username=? AND saved=?").run(scope.username, saved_int(scope));
    db.prepare("DELETE FROM profile_failure WHERE username=? AND saved=?").run(scope.username, saved_int(scope));
    if (scope.saved === "profile") db.prepare("DELETE FROM profile_scrape WHERE username=?").run(scope.username);
    for (const id of ids) if (!db.prepare("SELECT 1 FROM profile_post WHERE shortid=?").get(id)) {
      db.prepare("DELETE FROM media WHERE shortid=?").run(id);
      db.prepare("DELETE FROM post WHERE shortid=?").run(id);
    }
  });
  db.exec("PRAGMA wal_checkpoint(PASSIVE)");
  console.log(`removed: ${ids.length} posts, ${deleted} files deleted`);
}
