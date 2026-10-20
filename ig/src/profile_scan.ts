import type { DatabaseSync } from "node:sqlite";
import type { Browser, Tab } from "shadowdriver";
import { Page } from "shadowdriver/protocol";
import { DEFAULT_BROWSER, new_tab, raise_if_login, RateLimitTracker, read_script, with_browser } from "./browser.ts";
import type { BrowserOptions } from "./browser.ts";
import { collection_scopes, clear_failure, is_done, record_failure, save_profile_metadata, save_profile_shortids, scanned_shortids, stored_post } from "./db.ts";
import { check_abort, delay, InstagramHttpError, ProfileTimelineUnavailableError, RateLimitError } from "./errors.ts";
import { fetch_profile_posts_page } from "./profile_timeline.ts";
import { instagram_cookie_values, require_session } from "./web_api.ts";
import { raise_if_page_rate_limited, wait_document_ready } from "./scraper.ts";
import { save_stored_post, scrape_post_in_tab, inter_post_pause } from "./post.ts";
import type { Pace, ProfileScope, ScrapedPost } from "./types.ts";
import { FAST, number, reporter, strings } from "./types.ts";
import { MEDIA_DIR } from "./media.ts";
import { video_quality_hint } from "./media_selection.ts";

export const DEFAULT_SAVED_PROFILE = "________emanon________";

export interface ScanOptions {
  readonly full?: boolean;
  readonly max_pages?: number;
  readonly signal?: AbortSignal;
}

async function scan_timeline(tab: Tab, db: DatabaseSync, scope: ProfileScope, known: ReadonlySet<string>, options: ScanOptions): Promise<void> {
  let cookies;
  try { cookies = await instagram_cookie_values(tab); }
  catch (error) { check_abort(options.signal); throw new ProfileTimelineUnavailableError(`could not read browser cookies: ${String(error)}`); }
  const seen = new Set<string>();
  const cursors = new Set<string>();
  let cursor: string | null = null;
  let inserted = 0;
  for (let pageIndex = 0; options.max_pages === undefined || pageIndex < options.max_pages; pageIndex++) {
    check_abort(options.signal);
    const page = await fetch_profile_posts_page(scope.username, cookies, cursor, options.signal);
    if (page.posts.length === 0) break;
    const unique: ScrapedPost[] = [];
    let newOnPage = 0;
    let sawKnown = false;
    let missingMetadata = false;
    for (const post of page.posts) {
      if (known.has(post.shortid)) { sawKnown = true; if (stored_post(db, post.shortid) === null) missingMetadata = true; }
      else if (!seen.has(post.shortid)) newOnPage++;
      if (!seen.has(post.shortid)) { seen.add(post.shortid); unique.push(post); }
    }
    inserted += save_profile_metadata(db, scope, unique);
    console.log(`scan: @${scope.username} ${seen.size} posts (${inserted} new)`);
    if (!options.full && sawKnown && newOnPage === 0 && !missingMetadata) break;
    if (!page.has_next_page || page.end_cursor === null) break;
    if (cursors.has(page.end_cursor)) throw new ProfileTimelineUnavailableError("profile timeline repeated its pagination cursor");
    cursors.add(page.end_cursor);
    cursor = page.end_cursor;
  }
}

async function wait_grid(tab: Tab, signal?: AbortSignal): Promise<void> {
  for (let pass = 0; pass < 2; pass++) {
    for (let attempt = 0; attempt < (pass === 0 ? 20 : 30); attempt++) {
      check_abort(signal);
      raise_if_login(await tab.evaluate("window.location.href"));
      if (await tab.evaluate(read_script("grid_layout")) || strings(await tab.evaluate(read_script("scan_shortids"))).length > 0) return;
      await delay(500, signal);
    }
    if (pass === 0) {
      console.log("scan: grid did not render; refreshing once");
      await tab.evaluate(read_script("profile_app_refresh")).catch(() => undefined);
      await tab.send(Page.reload({ ignoreCache: true }));
    }
  }
  const content = String(await tab.evaluate(read_script("page_text")));
  throw new Error(content.includes("Something went wrong") ? "Instagram rendered an error page instead of the grid; retry later" : "Instagram grid did not render");
}

export async function scan_profile_in_tab(tab: Tab, db: DatabaseSync, scope: ProfileScope, options: ScanOptions = {}): Promise<void> {
  const known = new Set(options.full ? [] : scanned_shortids(db, scope));
  console.log(`scanning @${scope.username}${scope.saved === "saved" ? " saved" : ""}`);
  await tab.activate();
  if (scope.saved === "saved") await require_session(tab, "scan saved collections");
  if (scope.saved === "profile") {
    try { await scan_timeline(tab, db, scope, known, options); return; }
    catch (error) {
      check_abort(options.signal);
      if (!(error instanceof ProfileTimelineUnavailableError)) throw error;
      if (error.status === 429) throw new RateLimitError("", error.retry_after, error.url);
      console.error(`scan: timeline unavailable (${error.message}); falling back to grid scroll`);
    }
  }
  const url = scope.saved === "saved" ? "https://www.instagram.com/saved/all-posts/" : `https://www.instagram.com/${scope.username}/`;
  const tracker = new RateLimitTracker();
  tracker.attach(tab, "");
  await tab.navigate(url);
  tracker.raise_if_limited();
  await wait_grid(tab, options.signal);
  const seen = new Set<string>();
  let stalls = 0;
  let inserted = 0;
  for (let scrolls = 0; options.max_pages === undefined || scrolls < options.max_pages; scrolls++) {
    check_abort(options.signal);
    tracker.raise_if_limited();
    await raise_if_page_rate_limited(tab, "");
    const ids = strings(await tab.evaluate(read_script("scan_shortids")));
    const added = ids.filter((shortid) => !known.has(shortid) && !seen.has(shortid));
    added.forEach((shortid) => seen.add(shortid));
    inserted += save_profile_shortids(db, scope, added);
    const height = number(await tab.evaluate("document.documentElement.scrollHeight"));
    await tab.evaluate(`window.scrollTo(0,${height})`);
    const deadline = performance.now() + 3000;
    let newHeight = height;
    while (performance.now() < deadline) {
      newHeight = number(await tab.evaluate("document.documentElement.scrollHeight"));
      if (newHeight > height + 10) break;
      await delay(100, options.signal);
    }
    stalls = added.length === 0 && newHeight <= height + 10 ? stalls + 1 : 0;
    console.log(`scan: @${scope.username} ${seen.size} posts (${inserted} new stubs)`);
    if ((!options.full && scrolls > 0 && ids.some((id) => known.has(id)) && added.length === 0 && newHeight <= height + 10) || stalls >= 5) break;
  }
}

export async function scan_profiles_in_session(tab: Tab, db: DatabaseSync, scopes: readonly ProfileScope[], options: ScanOptions = {}, scan: typeof scan_profile_in_tab = scan_profile_in_tab): Promise<void> {
  for (const scope of scopes) {
    try { await scan(tab, db, scope, options); }
    catch (error) {
      check_abort(options.signal);
      if (error instanceof InstagramHttpError && error.status === 429) throw error;
      console.error(`scan: @${scope.username} failed: ${String(error)}`);
    }
  }
}

export async function scan_profiles(db: DatabaseSync, scopes: readonly ProfileScope[], browserOptions: BrowserOptions = DEFAULT_BROWSER, options: ScanOptions = {}): Promise<void> {
  if (scopes.length === 0) return;
  await with_browser(browserOptions, async (_browser, tab) => await scan_profiles_in_session(tab, db, scopes, options), options.signal);
}

export interface DownloadOptions {
  readonly jobs?: number;
  readonly pace?: Pace;
  readonly media_dir?: string;
  readonly signal?: AbortSignal;
}

export function incomplete_scopes(db: DatabaseSync, media_dir = MEDIA_DIR, saved_only = false): ProfileScope[] {
  return collection_scopes(db, saved_only).filter((scope) => scanned_shortids(db, scope).some((id) => !is_done(db, id, media_dir, scope)));
}

export async function download_scope(browser: Browser, db: DatabaseSync, scope: ProfileScope, pending: readonly string[], browserOptions: BrowserOptions, options: DownloadOptions): Promise<RateLimitError | null> {
  const controller = new AbortController();
  const signal = options.signal ? AbortSignal.any([controller.signal, options.signal]) : controller.signal;
  const tabs = new Set<Tab>();
  const closing: Promise<void>[] = [];
  const cancel = () => { for (const tab of tabs) closing.push(tab.close()); };
  signal.addEventListener("abort", cancel, { once: true });
  let index = 0;
  let limited: RateLimitError | null = null;
  const media_dir = options.media_dir ?? MEDIA_DIR;
  const halt = (shortid: string, error: InstagramHttpError): void => {
    if (limited !== null || signal.aborted) return;
    limited = new RateLimitError(shortid, error.retry_after, error.url);
    record_failure(db, scope, shortid, limited);
    console.error(`${shortid}: HTTP 429; stopping active jobs (retry after ${(limited.backoff_seconds() / 60).toFixed(1)} minutes)`);
    controller.abort(limited);
  };

  const worker = async (): Promise<void> => {
    let metadataTab: Tab | null = null;
    let metadataReady = false;
    let currentId = "";
    const metadataTracker = new RateLimitTracker();
    try {
      while (index < pending.length && !signal.aborted) {
        const position = index++;
        const shortid = pending[position];
        if (!shortid) return;
        currentId = shortid;
        const output = reporter(`[${position + 1}/${pending.length}] ${shortid}`);
        output.progress("started scanned post");
        const saveOptions = { media_dir, scope, reporter: output, signal, on_rate_limit: (error: InstagramHttpError) => halt(shortid, error) };
        const direct = async () => {
          check_abort(signal);
          const tab = await new_tab(browser, browserOptions);
          tabs.add(tab);
          try { check_abort(signal); await scrape_post_in_tab(tab, db, shortid, { ...saveOptions, pace: options.pace ?? FAST }); }
          finally { tabs.delete(tab); await tab.close(); }
        };
        try {
          const stored = stored_post(db, shortid);
          if (stored) {
            try {
              if (metadataTab === null) {
                metadataTab = await new_tab(browser, browserOptions);
                tabs.add(metadataTab);
                metadataTracker.attach(metadataTab, "", (error) => halt(currentId, error));
              }
              check_abort(signal);
              if (!metadataReady) {
                output.progress("loading profile metadata page");
                await metadataTab.navigate(`https://www.instagram.com/${scope.username}/`);
                await wait_document_ready(metadataTab, signal);
                metadataTracker.raise_if_limited(shortid);
                raise_if_login(await metadataTab.evaluate("location.href"));
                metadataReady = true;
              }
              output.progress("downloading from stored profile metadata");
              const tab = metadataTab;
              await save_stored_post(tab, db, { ...stored, username: stored.username ?? scope.username }, {
                ...saveOptions, browser_fetch: async (url) => { try { return await tab.fetch_bytes(url); } finally { metadataTracker.raise_if_limited(shortid); } },
              });
            } catch (error) {
              check_abort(signal);
              if (error instanceof InstagramHttpError && error.status === 429) throw error;
              if (is_done(db, shortid, media_dir, scope)) throw error;
              output.progress(`stored metadata failed (${String(error)}); refreshing direct post`);
              await direct();
            }
          } else await direct();
          clear_failure(db, scope, shortid);
          output.progress("completed");
        } catch (error) {
          if (signal.aborted) return;
          if (error instanceof InstagramHttpError && error.status === 429) { halt(shortid, error); return; }
          if (is_done(db, shortid, media_dir, scope)) { clear_failure(db, scope, shortid); output.warning(`post completed; post-processing failed: ${String(error)}`); }
          else { record_failure(db, scope, shortid, error); output.warning(`failed, logged for retry: ${String(error)}`); }
        }
        if (index < pending.length) await inter_post_pause(options.pace ?? FAST, signal);
      }
    } finally { if (metadataTab !== null) { tabs.delete(metadataTab); await metadataTab.close(); } }
  };
  try {
    const results = await Promise.allSettled(Array.from({ length: Math.min(options.jobs ?? 1, pending.length) }, async () => {
      try { await worker(); }
      catch (error) { if (!signal.aborted) controller.abort(error); throw error; }
    }));
    check_abort(options.signal);
    const failed = results.find((result) => result.status === "rejected");
    if (failed?.status === "rejected" && limited === null) throw failed.reason;
    return limited;
  } finally { signal.removeEventListener("abort", cancel); await Promise.allSettled(closing); }
}

export async function download_scanned_profiles(db: DatabaseSync, scopes: readonly ProfileScope[], browserOptions: BrowserOptions = DEFAULT_BROWSER, options: DownloadOptions = {}): Promise<void> {
  const jobs = options.jobs ?? 1;
  if (!Number.isInteger(jobs) || jobs < 1) throw new Error("jobs must be at least 1");
  const plans: Array<{ scope: ProfileScope; pending: string[] }> = [];
  for (const scope of scopes) {
    if (scanned_shortids(db, scope).length === 0) await scan_profiles(db, [scope], browserOptions, { ...(options.signal === undefined ? {} : { signal: options.signal }) });
    const shortids = scanned_shortids(db, scope);
    const pending = pending_profile_shortids(db, scope, options.media_dir ?? MEDIA_DIR);
    console.log(`@${scope.username}${scope.saved === "saved" ? " saved" : ""}: ${shortids.length} known posts, ${pending.length} pending`);
    if (pending.length > 0) plans.push({ scope, pending });
  }
  if (plans.length === 0) return;
  await with_browser(browserOptions, async (browser, bootstrap) => {
    if (plans.some((plan) => plan.scope.saved === "saved")) await require_session(bootstrap, "download saved posts");
    await download_scopes_in_order(plans, async (scope, pending) =>
      await download_scope(browser, db, scope, pending, browserOptions, options));
  }, options.signal);
}

export async function download_scopes_in_order(
  plans: readonly { readonly scope: ProfileScope; readonly pending: readonly string[] }[],
  download: (scope: ProfileScope, pending: readonly string[]) => Promise<RateLimitError | null>,
): Promise<void> {
  for (const { scope, pending } of plans) {
    const limited = await download(scope, pending);
    if (limited !== null) throw limited;
  }
}

export function pending_profile_shortids(db: DatabaseSync, scope: ProfileScope, media_dir = MEDIA_DIR): string[] {
  return scanned_shortids(db, scope).filter((shortid) => {
    if (!is_done(db, shortid, media_dir, scope)) return true;
    const row = db.prepare("SELECT p.post_type,m.url FROM post p LEFT JOIN media m ON m.shortid=p.shortid AND m.idx=0 WHERE p.shortid=?").get(shortid);
    const hint = video_quality_hint(String(row?.url ?? ""));
    if (row?.post_type === "video" && hint > 0 && hint < 1080) return true;
    clear_failure(db, scope, shortid);
    return false;
  });
}
