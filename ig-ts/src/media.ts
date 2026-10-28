import * as fsSync from "node:fs";
import { is_system_error } from "./system_error.ts";
import { join } from "node:path";
import type { PostType, SavedScope } from "./types.ts";
import { validate_shortid } from "./types.ts";
import { confined_path } from "./paths.ts";

export const MEDIA_DIR = "site/images";

export function profile_key(username: string, saved: SavedScope = "profile"): string {
  if (!/^[A-Za-z0-9._]{1,30}$/.test(username) || username === "." || username === "..") throw new Error("invalid username");
  return saved === "saved" ? `${username}-saved` : username;
}

export function media_url_ext(post_type: PostType | null, url: string | null = null): ".mp4" | ".jpg" {
  if (post_type === "video") return ".mp4";
  if (url && /\.(mp4|mov|m4v|webm)$/i.test(new URL(url).pathname)) return ".mp4";
  return ".jpg";
}

export function dest_path(shortid: string, idx: number, total: number, ext: ".mp4" | ".jpg", media_dir = MEDIA_DIR, profile: string | null = null): string {
  validate_shortid(shortid);
  if (!Number.isInteger(idx)) throw new Error("invalid media index");
  if (profile !== null && (!/^[A-Za-z0-9._-]+$/.test(profile) || profile === "." || profile === "..")) throw new Error("invalid profile key");
  const name = total === 1 ? `${shortid}${ext}` : `${shortid}_${idx + 1}${ext}`;
  const child = profile === null ? join(shortid.slice(-2).toLowerCase(), name) : join("by-profile", profile, name);
  return confined_path(media_dir, child);
}

export function media_path(shortid: string, type: PostType | null, idx: number, total: number, media_dir = MEDIA_DIR, url: string | null = null, profile: string | null = null): string {
  return dest_path(shortid, idx, total, media_url_ext(type, url), media_dir, profile);
}

export function nonempty_file(path: string): boolean {
  try { const info = fsSync.statSync(path); return info.isFile() && info.size > 0; }
  catch (error) { if (is_system_error(error, "ENOENT")) return false; throw error; }
}
