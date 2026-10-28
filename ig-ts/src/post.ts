import type { DatabaseSync } from "node:sqlite";
import type { Tab } from "shadowdriver";
import { RateLimitTracker } from "./browser.ts";
import { navigate_post, observe_image_urls, raise_if_page_rate_limited, scrape_direct } from "./scraper.ts";
import { SegmentCapture } from "./segment_capture.ts";
import { save_post } from "./save_post.ts";
import type { SaveOptions } from "./save_post.ts";
import { download_and_mux_av, resolve_audio_url, save_video_post_media } from "./video_save.ts";
import { dest_path, media_url_ext, profile_key, MEDIA_DIR } from "./media.ts";
import { check_abort, delay } from "./errors.ts";
import type { Pace, ScrapedPost } from "./types.ts";
import { FAST, reporter, text } from "./types.ts";

export interface PostOptions extends SaveOptions {
  readonly pace?: Pace;
  readonly hq_video?: boolean;
}

async function maybe_like(tab: Tab, options: SaveOptions): Promise<void> {
  if (Math.random() >= 0.05) return;
  check_abort(options.signal);
  try {
    const liked = await tab.evaluate(`(() => {
      for (const svg of document.querySelectorAll('svg[aria-label="Like"]')) {
        const target = svg.closest('button,[role="button"]'); if (!target) continue;
        const r=target.getBoundingClientRect();
        if (!r.width || !r.height || r.bottom<=0 || r.right<=0 || r.top>=innerHeight || r.left>=innerWidth) continue;
        target.click(); return true;
      }
      return false;
    })()`);
    if (liked) { options.reporter?.detail("liked"); await delay(300 + Math.random() * 500, options.signal); }
  } catch (error) { check_abort(options.signal); options.reporter?.detail(`like skipped: ${String(error)}`); }
}

export async function scrape_post_in_tab(tab: Tab, db: DatabaseSync, shortid: string, options: PostOptions = {}): Promise<void> {
  const output = options.reporter ?? reporter(shortid);
  const capture = new SegmentCapture();
  capture.attach(tab);
  const images = observe_image_urls(tab);
  const tracker = new RateLimitTracker();
  tracker.attach(tab, shortid, options.on_rate_limit);
  const before = capture.known_bases();
  output.progress("page load started");
  await navigate_post(tab, shortid, tracker, options.signal);
  output.progress("page load finished");
  output.progress("scrape started");
  const parsed = await scrape_direct(tab, shortid, {
    ...options, capture, bases_before: before, captured_images: images, reporter: output,
  });
  tracker.raise_if_limited(shortid);
  await raise_if_page_rate_limited(tab, shortid);
  const existing = db.prepare("SELECT username FROM post WHERE shortid=?").get(shortid);
  const post: ScrapedPost = { ...parsed, username: parsed.username ?? text(existing?.username) ?? options.scope?.username ?? "unknown" };
  output.progress(`scrape finished (${post.post_type}, ${post.media_urls.length} media)`);
  const saveOptions: SaveOptions = {
    ...options, reporter: output,
    browser_fetch: async (url) => { try { return await tab.fetch_bytes(url); } finally { tracker.raise_if_limited(shortid); } },
  };
  if (post.post_type === "video") {
    await save_video_post_media(tab, db, post, { ...options, capture, bases_before: before, reporter: output });
  } else {
    const videoItems = post.media_urls.map((url, idx) => ({ url, idx })).filter(({ url }) => media_url_ext(post.post_type, url) === ".mp4");
    const fresh_files = new Set<string>();
    if (videoItems.length > 0) {
      const audio = await resolve_audio_url(tab, capture, before);
      if (audio) {
        const key = options.scope ? profile_key(options.scope.username, options.scope.saved) : post.username;
        for (const { url, idx } of videoItems) {
          const destination = dest_path(shortid, idx, post.media_urls.length, ".mp4", options.media_dir ?? MEDIA_DIR, key);
          output.progress(`carousel video mux started (${idx + 1}/${post.media_urls.length})`);
          await download_and_mux_av(url, audio, destination, options.signal, options.on_rate_limit);
          fresh_files.add(destination);
        }
      }
    }
    await save_post(db, post, { ...saveOptions, fresh_files });
  }
  await maybe_like(tab, { ...options, reporter: output });
  await capture.drain();
}

export async function save_stored_post(tab: Tab, db: DatabaseSync, post: ScrapedPost, options: SaveOptions): Promise<void> {
  if (post.post_type === "video") {
    await save_video_post_media(tab, db, post, { ...options, resolve_captured_audio: false });
  } else {
    await save_post(db, post, options);
  }
}

export async function inter_post_pause(pace: Pace = FAST, signal?: AbortSignal): Promise<void> {
  await delay(pace.inter_post[0] * 1000, signal);
}
