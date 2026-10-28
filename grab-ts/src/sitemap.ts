/** Sitemap discovery and parsing using Fetch and URL. */
import { readBoundedResponseBody } from "./http_body.ts";
import { trim_whitespace } from "./whitespace.ts";

export const COMMON_SITEMAP_PATHS = [
  "/sitemap.xml",
  "/sitemap_index.xml",
  "/sitemap-index.xml",
  "/wp-sitemap.xml",
  "/sitemap.php",
  "/sitemap.txt",
  "/sitemap.xml.gz",
] as const;

export const SITEMAP_FETCH_ATTEMPTS = 3;
export const SITEMAP_FETCH_CHUNK = 8;
export const MAX_SITEMAP_FETCHES = 100;
export const MAX_SITEMAP_BYTES = 50 * 1024 * 1024;

export interface SitemapResponse {
  readonly status: number;
  readonly body: Uint8Array;
}

/** Fetches a sitemap or probe response; failures should resolve to null. */
export interface SitemapFetcher {
  fetch(url: string, method?: "GET" | "HEAD", signal?: AbortSignal): Promise<SitemapResponse | null>;
}

/** A dependency-free adapter over the Web Fetch API. */
export const nativeSitemapFetcher: SitemapFetcher = {
  async fetch(url, method = "GET", signal) {
    const controller = new AbortController();
    try {
      const response = await fetch(url, {
        method,
        redirect: "manual",
        signal: signal === undefined ? controller.signal : AbortSignal.any([signal, controller.signal]),
      });
      if (method === "HEAD") {
        await response.body?.cancel().catch(() => undefined);
        return { status: response.status, body: new Uint8Array() };
      }
      return {
        status: response.status,
        body: await readBoundedResponseBody(response, MAX_SITEMAP_BYTES, {
          resource: "sitemap", url, abort: () => controller.abort(),
        }),
      };
    } catch {
      return null;
    }
  },
};

/** URL canonicalization and page-scope policy supplied by the crawler. */
export interface SitemapUrlPolicy {
  canonicalize(raw: string): string;
  resolvePage(raw: string): URL | null;
}

export interface SitemapEntry {
  readonly url: URL;
  readonly sitemap: string;
}

/** Probe canonical sitemap paths, keeping host-major candidate order. */
export async function probeSitemaps(
  fetcher: SitemapFetcher,
  scheme: string,
  host: string,
  port: number | null,
  timeout: number,
  stripWww: boolean,
): Promise<string[]> {
  const candidates: string[] = [];
  for (const probeHost of sitemapHosts(host, stripWww)) {
    const authorityHost = probeHost.includes(":") && !probeHost.startsWith("[") ? `[${probeHost}]` : probeHost;
    const authority = port === null ? authorityHost : `${authorityHost}:${port}`;
    for (const path of COMMON_SITEMAP_PATHS) candidates.push(`${scheme}://${authority}${path}`);
  }
  const results = await Promise.all(candidates.map(async (candidate) =>
    await hasSitemap(fetcher, candidate, timeout) ? candidate : null
  ));
  return results.filter((candidate): candidate is string => candidate !== null);
}

/** Hostnames to probe, adding or removing www only for two/three-label names. */
export function sitemapHosts(host: string, stripWww: boolean): string[] {
  const hosts = new Set([host]);
  if (stripWww) {
    const labels = host.split(".");
    if (labels.length === 2) hosts.add(`www.${host}`);
    else if (labels.length === 3 && labels[0]?.toLowerCase() === "www") hosts.add(labels.slice(1).join("."));
  }
  return [...hosts].sort();
}

/** HEAD a sitemap, falling back to GET when HEAD is unsupported. */
export async function hasSitemap(fetcher: SitemapFetcher, url: string, timeout: number): Promise<boolean> {
  const response = await request(fetcher, url, "HEAD", timeout);
  if (response === null) return false;
  if (response.status >= 200 && response.status < 300) return true;
  if (response.status === 405 || response.status === 501) return await fetchSitemap(fetcher, url, timeout) !== null;
  return false;
}

/** Fetch and parse one sitemap; only a successful 200 response is accepted. */
export async function fetchSitemap(
  fetcher: SitemapFetcher,
  url: string,
  timeout: number,
): Promise<[string[], string[]] | null> {
  const response = await request(fetcher, url, "GET", timeout);
  if (response === null || response.status !== 200) return null;
  if (response.body.byteLength > MAX_SITEMAP_BYTES) return null;
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(response.body);
  } catch {
    return null;
  }
  return parseSitemapXml(text);
}

/** Parse sitemap locations without resolving DTDs or external entities. */
export function parseSitemapXml(text: string): [string[], string[]] | null {
  const locations: string[] = [];
  const children: string[] = [];
  const stack: string[] = [];
  let kind: "url" | "sitemap" | undefined;
  let currentLocation: string | undefined;
  let locationText: string | undefined;
  let offset = 0;
  const tokens = /<\?[\s\S]*?\?>|<!--[\s\S]*?-->|<!\[CDATA\[([\s\S]*?)\]\]>|<!DOCTYPE[^>]*>|<\/?([A-Za-z_][\w:.-]*)(?:[^"'<>]|"[^"]*"|'[^']*')*>|[^<]+/g;
  for (const token of text.matchAll(tokens)) {
    if (token.index !== offset) break;
    const source = token[0];
    offset += source.length;
    if (source.startsWith("<?") || source.startsWith("<!--")) continue;
    if (source.startsWith("<!DOCTYPE")) {
      if (source.includes("[")) break;
      continue;
    }
    if (token[1] !== undefined) {
      if (locationText !== undefined) locationText += token[1];
      continue;
    }
    const qualifiedName = token[2];
    if (qualifiedName === undefined) {
      const decoded = decodeXmlText(source);
      if (decoded === null) break;
      if (locationText !== undefined) locationText += decoded;
      else if (stack.length === 0 && trim_whitespace(source) !== "") break;
      continue;
    }
    const name = qualifiedName.split(":").at(-1);
    const closing = source.startsWith("</");
    const selfClosing = source.endsWith("/>");
    if (closing && stack.pop() !== qualifiedName) break;
    if (!closing) {
      if (!selfClosing) stack.push(qualifiedName);
      if (name === "url" || name === "sitemap") {
        kind = name;
        currentLocation = undefined;
      } else if (name === "loc" && kind !== undefined) locationText = "";
    }
    if (closing || selfClosing) {
      if (name === "loc" && locationText !== undefined) {
        const trimmedLocation = trim_whitespace(locationText);
        if (trimmedLocation !== "") currentLocation = trimmedLocation;
        locationText = undefined;
      } else if (name === "url" || name === "sitemap") {
        if (currentLocation !== undefined) (name === "url" ? locations : children).push(currentLocation);
        currentLocation = undefined;
        kind = undefined;
      }
    }
  }
  return locations.length === 0 && children.length === 0 ? null : [locations, children];
}

function decodeXmlText(value: string): string | null {
  const cdata = value;
  if (/&(?!(?:amp|lt|gt|quot|apos|#\d+|#x[\da-f]+);)/i.test(cdata)) return null;
  try {
    return cdata.replace(/&(?:amp|lt|gt|quot|apos|#\d+|#x[\da-f]+);/gi, (entity) => {
      const named: Record<string, string> = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": "\"", "&apos;": "'" };
      const direct = named[entity.toLowerCase()];
      if (direct !== undefined) return direct;
      const hex = entity[2]?.toLowerCase() === "x";
      const digits = entity.slice(hex ? 3 : 2, -1);
      return String.fromCodePoint(Number.parseInt(digits, hex ? 16 : 10));
    });
  } catch { return null; }
}

/** Collect all discovered page location strings from sitemap seeds. */
export async function collectSitemaps(
  fetcher: SitemapFetcher,
  seeds: readonly string[],
  timeout: number,
  policy: SitemapUrlPolicy,
): Promise<string[]> {
  return (await collectWithSources(fetcher, seeds, timeout, policy)).map(([url]) => url);
}

/** Discover sitemap page URLs and retain the source sitemap for each entry. */
export async function seedFromSitemaps(
  fetcher: SitemapFetcher,
  seed: URL,
  robotsSitemaps: readonly string[],
  timeout: number,
  policy: SitemapUrlPolicy,
  stripWww: boolean,
): Promise<SitemapEntry[]> {
  const seeds = robotsSitemaps.map((sitemap) => policy.canonicalize(sitemap));
  seeds.push(...await probeSitemaps(fetcher, seed.protocol.slice(0, -1), seed.hostname, effectivePort(seed), timeout, stripWww));
  const entries: SitemapEntry[] = [];
  for (const [raw, sitemap] of await collectWithSources(fetcher, seeds, timeout, policy)) {
    const url = policy.resolvePage(raw);
    if (url !== null) entries.push({ url, sitemap });
  }
  return entries;
}

/** Stream in-scope URLs to enqueue while walking sitemap levels. */
export async function streamSitemaps(
  fetcher: SitemapFetcher,
  seed: URL,
  robotsSitemaps: readonly string[],
  timeout: number,
  policy: SitemapUrlPolicy,
  enqueue: (url: URL) => void,
): Promise<void> {
  const seeds = [...robotsSitemaps];
  seeds.push(...await probeSitemaps(fetcher, seed.protocol.slice(0, -1), seed.hostname, effectivePort(seed), timeout, true));
  const seen = new Set<string>();
  let current = seeds;
  let total = 0;
  while (current.length > 0 && total < MAX_SITEMAP_FETCHES) {
    current = dedupe(current, seen).slice(0, MAX_SITEMAP_FETCHES - total);
    if (current.length === 0) break;
    const next: string[] = [];
    for (const chunk of chunks(current, SITEMAP_FETCH_CHUNK)) {
      const results = await Promise.all(chunk.map((url) => fetchWithRetries(fetcher, url, timeout)));
      for (let i = 0; i < chunk.length; i++) {
        total++;
        const result = results[i] ?? null;
        if (result === null) continue;
        const [locations, children] = result;
        for (const location of locations) {
          const url = policy.resolvePage(location);
          if (url !== null) enqueue(url);
        }
        next.push(...children.filter((child) => !seen.has(child)));
      }
    }
    current = next;
  }
}

async function collectWithSources(
  fetcher: SitemapFetcher,
  seeds: readonly string[],
  timeout: number,
  policy: SitemapUrlPolicy,
): Promise<Array<[string, string]>> {
  const out: Array<[string, string]> = [];
  const seen = new Set<string>();
  let current = seeds.map((seed) => policy.canonicalize(seed));
  let total = 0;
  while (current.length > 0 && total < MAX_SITEMAP_FETCHES) {
    current = dedupe(current, seen).slice(0, MAX_SITEMAP_FETCHES - total);
    if (current.length === 0) break;
    const next: string[] = [];
    for (const chunk of chunks(current, SITEMAP_FETCH_CHUNK)) {
      const results = await Promise.all(chunk.map((url) => fetchWithRetries(fetcher, url, timeout)));
      for (let i = 0; i < chunk.length; i++) {
        total++;
        const result = results[i] ?? null;
        if (result === null) continue;
        const [locations, children] = result;
        for (const location of locations) out.push([location, chunk[i]!]);
        next.push(...children.filter((child) => !seen.has(child)).map((child) => policy.canonicalize(child)));
      }
    }
    current = next;
  }
  return out;
}

async function fetchWithRetries(
  fetcher: SitemapFetcher,
  url: string,
  timeout: number,
): Promise<[string[], string[]] | null> {
  for (let attempt = 0; attempt < SITEMAP_FETCH_ATTEMPTS; attempt++) {
    const result = await fetchSitemap(fetcher, url, timeout);
    if (result !== null) return result;
    if (attempt + 1 < SITEMAP_FETCH_ATTEMPTS) await delay(200 * (attempt + 1));
  }
  return null;
}

async function request(
  fetcher: SitemapFetcher,
  url: string,
  method: "GET" | "HEAD",
  timeout: number,
): Promise<SitemapResponse | null> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), Math.max(0, timeout * 1000));
  let abortRequest: (() => void) | undefined;
  const timedOut = new Promise<null>((resolve) => {
    abortRequest = () => resolve(null);
    controller.signal.addEventListener("abort", abortRequest, { once: true });
  });
  try {
    return await Promise.race([fetcher.fetch(url, method, controller.signal), timedOut]);
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
    if (abortRequest !== undefined) controller.signal.removeEventListener("abort", abortRequest);
  }
}

function effectivePort(url: URL): number | null {
  if (url.port === "") return null;
  const port = Number(url.port);
  return port === (url.protocol === "http:" ? 80 : url.protocol === "https:" ? 443 : -1) ? null : port;
}

function dedupe(values: readonly string[], seen: Set<string>): string[] {
  const fresh: string[] = [];
  for (const value of values) {
    if (!seen.has(value)) {
      seen.add(value);
      fresh.push(value);
    }
  }
  return fresh;
}

function chunks<T>(values: readonly T[], size: number): T[][] {
  const result: T[][] = [];
  for (let i = 0; i < values.length; i += size) result.push(values.slice(i, i + size));
  return result;
}

function delay(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

