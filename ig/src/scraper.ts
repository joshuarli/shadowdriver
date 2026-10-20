import type { Tab } from "shadowdriver";
import { ProtocolError } from "shadowdriver";
import { Network } from "shadowdriver/protocol";
import { read_script, raise_if_login, RateLimitTracker } from "./browser.ts";
import { best_image_variant, image_quality_score, is_ig_image_url, ranked_video_urls } from "./media_selection.ts";
import { SegmentCapture } from "./segment_capture.ts";
import { check_abort, delay, RateLimitError } from "./errors.ts";
import type { Pace, Reporter, ScrapedPost } from "./types.ts";
import { FAST, number, object, reporter, strings, text } from "./types.ts";

export async function wait_document_ready(tab: Tab, signal?: AbortSignal): Promise<void> {
  check_abort(signal);
  await tab._documentReady(20);
  check_abort(signal);
  raise_if_login(await tab.evaluate("window.location.href"));
}

export async function raise_if_page_rate_limited(tab: Tab, shortid: string): Promise<void> {
  const value = object(await tab.evaluate(`(() => ({
    href: location.href, text: ((document.title || '') + ' ' + (document.body?.innerText || '')).slice(0, 2000),
    statuses: [...performance.getEntriesByType('navigation'), ...performance.getEntriesByType('resource')].map(entry => entry.responseStatus || entry.status || 0)
  }))()`));
  const content = String(value.text ?? "").toLowerCase();
  if ((Array.isArray(value.statuses) && value.statuses.includes(429)) || content.includes("http error 429") || content.includes("please wait a few minutes") || (content.includes("try again later") && /we restrict|we limit/.test(content))) {
    throw new RateLimitError(shortid, null, String(value.href ?? ""));
  }
}

export interface ModalWaitEffects {
  readonly now: () => number;
  readonly wait: (milliseconds: number, signal?: AbortSignal) => Promise<void>;
}

const modal_wait_effects: ModalWaitEffects = { now: () => performance.now(), wait: delay };

export async function collect_modal_images(tab: Tab, carousel: boolean, captured: readonly string[], pace: Pace, signal?: AbortSignal, effects: ModalWaitEffects = modal_wait_effects): Promise<string[]> {
  const urls = new Map<string, string>();
  const absorb = async (): Promise<boolean> => {
    let changed = false;
    for (let value of strings(await tab.evaluate(read_script("modal_imgs")))) {
      const deadline = effects.now() + 1500;
      while (image_quality_score(value) > 0 && image_quality_score(value) < 1_000_000 && effects.now() < deadline) {
        const variant = best_image_variant(value, captured);
        if (variant !== value) { value = variant; break; }
        await effects.wait(50, signal);
      }
      value = best_image_variant(value, captured);
      const name = new URL(value).pathname.split("/").at(-1) ?? value;
      const previous = urls.get(name);
      if (previous === undefined || image_quality_score(value) > image_quality_score(previous)) { urls.set(name, value); changed = true; }
    }
    return changed;
  };
  await absorb();
  if (!carousel) return [...urls.values()];
  const next = `!!document.querySelector('article button[aria-label="Next"]')`;
  const index = `Number(new URLSearchParams(location.search).get('img_index') || 1)`;
  let stagnant = 0;
  for (let slide = 0; slide < 20; slide++) {
    check_abort(signal);
    if (!await tab.evaluate(next)) break;
    const previousIndex = await tab.evaluate(index);
    const position = object(await tab.evaluate(read_script("modal_btn_doc_pos")));
    if (Object.keys(position).length === 0 || position.disabled === true) break;
    await tab.human_scroll(Math.max(0, number(position.docY) - number(position.viewH) / 2));
    const rect = object(await tab.evaluate(`(() => { const button=document.querySelector('article button[aria-label="Next"]'); if (!button) return null; const r=button.getBoundingClientRect(); return { x:r.left+r.width/2,y:r.top+r.height/2 }; })()`));
    if (Object.keys(rect).length === 0) break;
    try { await tab.human_click(number(rect.x), number(rect.y)); }
    catch (error) {
      check_abort(signal);
      if (!(error instanceof ProtocolError) || !error.message.includes("out of bounds")) throw error;
      await tab.evaluate(`document.querySelector('article button[aria-label="Next"]').click()`);
    }
    const deadline = effects.now() + 3000;
    let added = false;
    let hasNext = true;
    let currentIndex = previousIndex;
    while (effects.now() < deadline) {
      added = await absorb();
      hasNext = Boolean(await tab.evaluate(next));
      currentIndex = await tab.evaluate(index);
      if (added || !hasNext || currentIndex !== previousIndex) break;
      await effects.wait(100, signal);
    }
    await effects.wait(pace.slide_render * 1000, signal);
    added = await absorb() || added;
    stagnant = !added && hasNext && currentIndex === previousIndex ? stagnant + 1 : 0;
    if (stagnant >= 2) break;
  }
  return [...urls.values()];
}

export interface ScrapeOptions {
  readonly pace?: Pace;
  readonly capture?: SegmentCapture;
  readonly bases_before?: ReadonlySet<string>;
  readonly captured_images?: readonly string[];
  readonly reporter?: Reporter;
  readonly signal?: AbortSignal;
}

/** Wait for article-level post content (article, JSON-LD, embedded post data, or video). Logged-out login walls only ever render the og:image meta signal, so callers can tell a wall apart from slow rendering. */
async function wait_post_content(tab: Tab, signal?: AbortSignal): Promise<boolean> {
  const deadline = performance.now() + 10_000;
  while (performance.now() < deadline) {
    check_abort(signal);
    const ready = await tab.evaluate(`!!(document.querySelector('article') || document.querySelector('script[type="application/ld+json"]') || document.querySelector('main video') || [...document.querySelectorAll('script:not([src])')].some((script) => (script.textContent || '').includes('PolarisPostRootQuery')))`);
    if (ready === true) return true;
    await delay(500, signal);
  }
  return false;
}

export function observe_image_urls(tab: Tab): string[] {
  const urls: string[] = [];
  const seen = new Set<string>();
  tab.add_handler(Network.events.responseReceived.method, (raw) => {
    const { response } = Network.events.responseReceived.decode(raw);
    if (is_ig_image_url(response.url) && !seen.has(response.url)) { seen.add(response.url); urls.push(response.url); }
  });
  return urls;
}

export async function scrape_direct(tab: Tab, shortid: string, options: ScrapeOptions = {}): Promise<ScrapedPost> {
  const pace = options.pace ?? FAST;
  const output = options.reporter ?? reporter(shortid);
  const capture = options.capture ?? new SegmentCapture();
  const before = options.bases_before ?? new Set<string>();
  const deadline = performance.now() + 20_000;
  let ready = false;
  while (performance.now() < deadline) {
    check_abort(options.signal);
    raise_if_login(await tab.evaluate("location.href"));
    await raise_if_page_rate_limited(tab, shortid);
    if (await tab.evaluate(read_script("signal"))) { ready = true; break; }
    await delay(500, options.signal);
  }
  if (!ready) throw new Error(`${shortid}: page did not signal ready`);
  await delay((pace.modal_think[0] + Math.random() * (pace.modal_think[1] - pace.modal_think[0])) * 1000, options.signal);
  const contentReady = await wait_post_content(tab, options.signal);
  const info = object(await tab.evaluate(read_script("scrape")));
  const slides = strings(await tab.evaluate(read_script("script_slide_urls")));
  const scriptVideos = strings(await tab.evaluate(read_script("script_video_urls")));
  const hasVideo = scriptVideos.length > 0 || Boolean(await tab.evaluate(`!!document.querySelector('article video,main video')`));
  const hasCarousel = info.type === "carousel" || slides.length > 1 || Boolean(await tab.evaluate(`!!document.querySelector('article button[aria-label="Next"]')`));
  const type = info.type === "video" || (!hasCarousel && hasVideo) ? "video" : hasCarousel ? "carousel" : "image";
  const resolveVideos = async (): Promise<string[]> => {
    const candidates = [...strings(info.mediaUrls), ...scriptVideos, ...capture.video_bases(before)];
    const end = performance.now() + 5000;
    while (candidates.length === 0 && performance.now() < end) { await delay(200, options.signal); candidates.push(...capture.video_bases(before)); }
    candidates.push(...strings(await tab.evaluate(read_script("performance_video_urls"))));
    return ranked_video_urls(candidates);
  };
  let urls: string[];
  if (type === "video") urls = (await resolveVideos()).slice(0, 1);
  else if (hasVideo) urls = [...await resolveVideos(), ...(slides.length > 0 ? slides : await collect_modal_images(tab, true, options.captured_images ?? [], pace, options.signal))];
  else urls = slides.length > 0 ? slides.map((url) => best_image_variant(url, options.captured_images ?? [])) : await collect_modal_images(tab, type === "carousel", options.captured_images ?? [], pace, options.signal);
  if (urls.length === 0) {
    if (!contentReady) throw new Error(`${shortid}: post page did not render article content (login wall, private, or deleted post); run 'pnpm start login' first if the session expired`);
    throw new Error(`${shortid}: scrape produced no media URLs`);
  }
  output.detail(`${type}: ${urls.length} media`);
  return { shortid, post_type: type, media_urls: urls, username: text(info.username), caption: text(info.caption) };
}

export async function navigate_post(tab: Tab, shortid: string, tracker: RateLimitTracker, signal?: AbortSignal): Promise<void> {
  check_abort(signal);
  await tab.activate();
  const url = `https://www.instagram.com/p/${shortid}/`;
  await tab.navigate(url);
  const deadline = performance.now() + 3000;
  while (performance.now() < deadline) {
    const href = String(await tab.evaluate("location.href"));
    if (href === url || href.startsWith("chrome-error://")) break;
    await delay(100, signal);
  }
  tracker.raise_if_limited(shortid);
  await wait_document_ready(tab, signal);
  tracker.raise_if_limited(shortid);
  await raise_if_page_rate_limited(tab, shortid);
}
