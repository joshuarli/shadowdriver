import * as fsSync from "node:fs";
import { Effect } from "effect";
import { Browser, Tab, UblockError, ensure_ublock_origin } from "shadowdriver";
import { Network } from "shadowdriver/protocol";
import { join } from "node:path";
import { run_effect, try_promise } from "./effect.ts";
import { check_abort, parse_retry_after, RateLimitError } from "./errors.ts";
import { API_USER_AGENT } from "./web_api.ts";

export interface BrowserOptions {
  readonly live: boolean;
  readonly extensions: readonly string[];
  readonly ublock: boolean;
  readonly verbose: boolean;
}

export const DEFAULT_BROWSER: BrowserOptions = { live: false, extensions: [], ublock: true, verbose: false };

/** Instagram uses its own persistent profile, separate from the crawler and personal Chromium windows. */
export function profile_dir(): string {
  const home = process.env.HOME;
  if (!home) throw new Error("HOME is required to locate the isolated Instagram profile");
  return join(home, ".cache", "ig", "chromium", "profile");
}

export async function browser_extensions_with(options: BrowserOptions, ensure: typeof ensure_ublock_origin): Promise<string[]> {
  const extensions = [...options.extensions];
  if (options.ublock) {
    try { extensions.push(await ensure()); }
    catch (error) {
      if (!(error instanceof UblockError)) throw error;
      console.error(`uBlock Origin setup failed: ${String(error)}`);
    }
  }
  return extensions;
}

export async function browser_extensions(options: BrowserOptions): Promise<string[]> {
  return await browser_extensions_with(options, ensure_ublock_origin);
}

async function close_preserving_error(primary: unknown, close: () => Promise<void>, resource: string): Promise<never> {
  try { await close(); }
  catch (cleanup) { console.error(`failed to close ${resource} while handling an earlier error: ${String(cleanup)}`); }
  throw primary;
}

type BrowserResource = { readonly browser: Browser; readonly tab: Tab; failed: boolean };
type BrowserConnector = (options: Parameters<typeof Browser.connect>[0]) => Promise<Browser>;
type BrowserTabOpener = (browser: Browser, options: BrowserOptions) => Promise<Tab>;

export async function with_browser_effects<A>(options: BrowserOptions, operation: (browser: Browser, tab: Tab) => Promise<A>, signal: AbortSignal | undefined, connect: BrowserConnector, open_tab: BrowserTabOpener): Promise<A> {
  const program = Effect.acquireUseRelease(
    try_promise(async () => {
      check_abort(signal);
      const extensions = await browser_extensions(options);
      check_abort(signal);
      const browser = await connect({
        headless: !options.live, persistent: true, profile_dir: profile_dir(),
        stealth: true, extensions, user_agent: API_USER_AGENT,
      });
      try { const tab = await open_tab(browser, options); check_abort(signal); return { browser, tab, failed: false } satisfies BrowserResource; }
      catch (error) { return await close_preserving_error(error, () => browser.close(true), "browser"); }
    }),
    (resource: BrowserResource) => try_promise(async () => {
      let closing: Promise<void> | null = null;
      const abort = () => { const promise = resource.browser.close(true); closing = promise; void promise.catch(() => undefined); };
      signal?.addEventListener("abort", abort, { once: true });
      try { check_abort(signal); return await operation(resource.browser, resource.tab); }
      catch (error) { resource.failed = true; throw error; }
      finally {
        signal?.removeEventListener("abort", abort);
        if (closing !== null) {
          try { await closing; }
          catch (error) {
            if (!resource.failed) throw error;
            console.error(`failed to close browser while handling an earlier error: ${String(error)}`);
          }
        }
      }
    }),
    (resource: BrowserResource) => Effect.promise(async () => {
      try { await resource.browser.close(true); }
      catch (error) {
        if (!resource.failed) throw error;
        console.error(`failed to close browser while handling an earlier error: ${String(error)}`);
      }
    }),
  );
  return await run_effect(program);
}

export async function with_browser<A>(options: BrowserOptions, operation: (browser: Browser, tab: Tab) => Promise<A>, signal?: AbortSignal): Promise<A> {
  return await with_browser_effects(options, operation, signal, Browser.connect, new_tab);
}

export async function new_tab(browser: Browser, options: BrowserOptions = DEFAULT_BROWSER): Promise<Tab> {
  const tab = await browser.new_tab();
  try {
    await tab.block_requests([{ protocol: "https", hostname: "edge-chat.facebook.com", pathname: "/mqtt/pull" }]);
    const request_urls = new Map<string, string>();
    const blocked_notices = new Set<string>();
    tab.add_handler(Network.events.requestWillBeSent.method, (raw) => {
      const event = Network.events.requestWillBeSent.decode(raw);
      request_urls.set(event.requestId, event.request.url);
    });
    tab.add_handler(Network.events.responseReceived.method, (raw) => {
      const event = Network.events.responseReceived.decode(raw);
      if (event.response.status >= 400) console.error(`[net] HTTP ${event.response.status} ${event.response.url.slice(0, 120)}`);
    });
    tab.add_handler(Network.events.loadingFinished.method, (raw) => { request_urls.delete(Network.events.loadingFinished.decode(raw).requestId); });
    tab.add_handler(Network.events.loadingFailed.method, (raw) => {
      const event = Network.events.loadingFailed.decode(raw);
      const url = request_urls.get(event.requestId) ?? "(url unknown)";
      request_urls.delete(event.requestId);
      if (event.canceled || is_blocked_request(url)) return;
      if (event.errorText.endsWith("ERR_BLOCKED_BY_CLIENT")) {
        if (options.verbose && url !== "(url unknown)" && !blocked_notices.has(url)) {
          blocked_notices.add(url);
          const parsed = new URL(url);
          const query = parsed.search ? parsed.search.slice(1, 61) + (parsed.search.length > 61 ? "..." : "") : "";
          console.error(`[ublock] ${parsed.hostname}${parsed.pathname}${query ? `?${query}` : ""}`);
        }
        return;
      }
      const short = url.length > 120 ? `${url.slice(0, 120)}...` : url;
      console.error(`[net] FAILED ${short}${event.errorText ? ` error=${event.errorText}` : ""}`);
    });
    return tab;
  } catch (error) { return await close_preserving_error(error, () => tab.close(), "tab"); }
}

function is_blocked_request(value: string): boolean {
  try {
    const url = new URL(value);
    return url.protocol === "https:" && url.hostname === "edge-chat.facebook.com" && url.pathname === "/mqtt/pull";
  } catch { return false; }
}

export class RateLimitTracker {
  #failure: RateLimitError | null = null;

  attach(tab: Tab, shortid: string, on_limit?: (error: RateLimitError) => void): void {
    tab.add_handler(Network.events.responseReceived.method, (raw) => {
      const event = Network.events.responseReceived.decode(raw);
      if (event.response.status !== 429 || this.#failure !== null) return;
      const retry = Object.entries(event.response.headers).find(([name]) => name.toLowerCase() === "retry-after")?.[1];
      this.#failure = new RateLimitError(shortid, parse_retry_after(retry === undefined ? null : String(retry)), event.response.url);
      on_limit?.(this.#failure);
    });
  }

  raise_if_limited(shortid?: string): void {
    if (this.#failure !== null) throw shortid === undefined ? this.#failure : new RateLimitError(shortid, this.#failure.retry_after, this.#failure.url);
  }
}

type ScriptName = "signal" | "scrape" | "script_slide_urls" | "script_video_urls" |
  "performance_video_urls" | "modal_btn_doc_pos" | "modal_imgs" | "page_text" |
  "grid_layout" | "profile_app_refresh" | "scan_shortids" | "fingerprint";
const scriptCache = new Map<ScriptName, string>();

export function read_script(name: ScriptName): string {
  let source = scriptCache.get(name);
  if (source === undefined) {
    source = fsSync.readFileSync(new URL(`./browser_scripts/${name}.js`, import.meta.url), "utf8");
    scriptCache.set(name, source);
  }
  return source;
}

export function raise_if_login(href: unknown): void {
  if (typeof href === "string" && /\/accounts\/login\/?/.test(href)) throw new Error("Instagram login required; run login in the isolated profile");
}
