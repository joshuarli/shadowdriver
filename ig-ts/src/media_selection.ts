import type { ScrapedPost } from "./types.ts";
import { number, object } from "./types.ts";

export function is_ig_image_url(value: string): boolean {
  try {
    const url = new URL(value);
    return /(?:^|\.)(?:cdninstagram\.com|fbcdn\.net)$/.test(url.hostname) && /\/t\d+\.\d+-(?:15|6)\//.test(url.pathname);
  } catch { return false; }
}

export function strip_byte_range(value: string): string {
  const url = new URL(value);
  url.searchParams.delete("bytestart");
  url.searchParams.delete("byteend");
  return url.href;
}

export function video_metadata(value: string): Record<string, unknown> {
  try {
    const raw = new URL(value).searchParams.get("efg");
    if (!raw) return {};
    const encoded = raw.replace(/-/g, "+").replace(/_/g, "/");
    return object(JSON.parse(atob(encoded.padEnd(Math.ceil(encoded.length / 4) * 4, "="))));
  } catch { return {}; }
}

export function is_video_track(value: string): boolean | null {
  const metadata = video_metadata(value);
  return Object.keys(metadata).length === 0 ? null : !JSON.stringify(metadata).toLowerCase().includes("audio");
}

export function video_quality_hint(value: string): number {
  const metadata = video_metadata(value);
  const tag = String(metadata.vencode_tag ?? "").toLowerCase();
  const hints = [number(metadata.width), number(metadata.height)];
  for (const match of tag.matchAll(/(?:^|[._-])(?:c\d+\.)?(\d{3,4})p(?:$|[._-])/g)) hints.push(Number(match[1]));
  for (const match of tag.matchAll(/(?:^|[._-])c\d+\.(\d{3,4})(?:$|[._-])/g)) hints.push(Number(match[1]));
  return Math.max(...hints) || (tag.includes("dash_baseline") ? 1 : 0);
}

function video_score(value: string): readonly number[] {
  const metadata = video_metadata(value);
  const tag = String(metadata.vencode_tag ?? "").toLowerCase();
  return [tag.includes("audio") ? -1 : 1, number(metadata.duration_s), video_quality_hint(value),
    /vp9|av1/.test(tag) ? 2 : 1, number(metadata.bitrate), Number(tag.includes("progressive")) + Number(tag.includes("dash_baseline"))];
}

function compare_scores(left: readonly number[], right: readonly number[]): number {
  for (let index = 0; index < Math.max(left.length, right.length); index++) {
    const difference = (right[index] ?? 0) - (left[index] ?? 0);
    if (difference !== 0) return difference;
  }
  return 0;
}

export function downloadable_video_urls(values: readonly string[]): string[] {
  return [...new Set(values.filter((value) => /^https?:\/\//.test(value) && value.includes(".mp4")).map(strip_byte_range))];
}

export function ranked_video_urls(values: readonly string[]): string[] {
  return downloadable_video_urls(values).filter((url) => video_score(url)[0] === 1).sort((a, b) => compare_scores(video_score(a), video_score(b)));
}

export function best_audio_url(values: readonly string[]): string | null {
  return downloadable_video_urls(values).filter((url) => String(video_metadata(url).vencode_tag ?? "").toLowerCase().includes("audio"))
    .sort((a, b) => {
      const left = video_metadata(a); const right = video_metadata(b);
      return number(right.duration_s) - number(left.duration_s) || number(right.bitrate) - number(left.bitrate);
    })[0] ?? null;
}

export function image_quality_score(value: string): number {
  const path = value.split("?", 1)[0] ?? "";
  const stp = /[?&]stp=([^&]*)/.exec(value)?.[1] ?? "";
  const dimensions = [...`${path}?${stp}`.matchAll(/[ps](\d{2,5})x(\d{2,5})/g)].map((match) => Number(match[1]) * Number(match[2]));
  if (dimensions.length > 0) return Math.max(...dimensions);
  const crops = [...value.matchAll(/[?&]stp=[^&]*c\d+(?:\.\d+)?\.\d+(?:\.\d+)?\.(\d{2,5})\.(\d{2,5})a(?:_|%5F)/g)].map((match) => Number(match[1]) * Number(match[2]));
  if (crops.length > 0) return Math.max(...crops);
  return /[?&]stp=(?:cp\d+_)?dst-(?:jpg|jpegr)(?:_e\d+)?(?:_tt\d+)?(?:&|$)/.test(value) ? 10_000_000 : 0;
}

export function best_image_variant(url: string, captured: readonly string[]): string {
  const filename = new URL(url).pathname.split("/").at(-1);
  return [url, ...captured.filter((value) => is_ig_image_url(value) && new URL(value).pathname.split("/").at(-1) === filename)]
    .sort((a, b) => image_quality_score(b) - image_quality_score(a))[0] ?? url;
}

export function validate_media_urls(post: ScrapedPost): void {
  if (post.media_urls.length === 0) throw new Error(`${post.shortid}: scrape produced no media URLs`);
  if (post.post_type === "video" && post.media_urls.length !== 1) throw new Error(`${post.shortid}: video must resolve to exactly one media URL`);
  for (const value of post.media_urls) {
    const url = new URL(value);
    if (!/^https?:$/.test(url.protocol)) throw new Error(`${post.shortid}: invalid media URL`);
    if (post.post_type !== "video" && is_ig_image_url(value) && image_quality_score(value) > 0 && image_quality_score(value) < 1_000_000) {
      throw new Error(`${post.shortid}: low-quality Instagram image URL selected`);
    }
  }
}
