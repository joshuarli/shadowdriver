/** Asset fetching shared by the site's bounded worker pool. */
import type { CollectedResponse, ResponseMetadata } from "shadowdriver";
import { run_effect, try_promise } from "./effect.ts";
import { positiveConcurrencyCount } from "./concurrency.ts";
import { RawHttpClient, RawHttpError, type RawResponse } from "./raw_http.ts";

export interface DownloadOptions {
  readonly maxBytes?: number;
  readonly minBytes?: number;
  readonly timeoutMs?: number;
  readonly maxPerOrigin?: number;
  readonly banThreshold?: number;
  readonly userAgent?: string;
  readonly httpOnly?: boolean;
  readonly canonicalize?: (url: string) => string;
}

export interface AssetResponse {
  readonly bytes: Uint8Array;
  readonly contentType: string;
  readonly metadata: ResponseMetadata;
}

export type DownloadFailureKind = "http" | "network" | "too_large" | "too_small" | "host_banned" | "timeout";
export type DownloadNetworkKind = "connect" | "read" | "write" | "other";

export class DownloadError extends Error {
  readonly kind: DownloadFailureKind;
  readonly variant: DownloadFailureKind;
  readonly code: number | null;
  readonly networkKind: DownloadNetworkKind | null;
  readonly retryable: boolean;
  constructor(message: string, readonly status?: number, readonly retryAfterMs?: number, kind?: DownloadFailureKind, networkKind?: DownloadNetworkKind) {
    super(message);
    this.name = "DownloadError";
    this.kind = kind ?? (status === undefined ? "network" : "http");
    this.variant = this.kind;
    this.code = status ?? null;
    this.networkKind = this.kind === "network" ? networkKind ?? "other" : null;
    this.retryable = this.kind === "network" || this.kind === "timeout" || (this.kind === "http" && status !== undefined && (status === 403 || status === 408 || status === 425 || status === 429 || status >= 500));
  }
}

/** Fetch one asset, preferring the response body already captured by Chromium. */
export class Downloader {
  readonly #options: Required<DownloadOptions>;
  readonly #collected = new Map<string, CollectedResponse>();
  readonly #slots = new Map<string, Semaphore>();
  readonly #hostRates = new Map<string, { until: number; setbacks: number }>();
  readonly #headLengths = new Map<string, number | null>();
  readonly #banned = new Set<string>();
  readonly #transport = new RawHttpClient();

  constructor(options: DownloadOptions = {}) {
    const maxPerOrigin = positiveConcurrencyCount("maxPerOrigin", options.maxPerOrigin ?? 4);
    this.#options = {
      maxBytes: options.maxBytes ?? 512 * 1024 * 1024,
      minBytes: options.minBytes ?? 0,
      timeoutMs: options.timeoutMs ?? 30_000,
      maxPerOrigin,
      banThreshold: options.banThreshold ?? 0,
      userAgent: options.userAgent ?? "grab-ts",
      httpOnly: options.httpOnly ?? false,
      canonicalize: options.canonicalize ?? cacheKey,
    };
  }

  remember(responses: readonly CollectedResponse[], neededUrls: readonly string[]): void {
    const needed = new Set(neededUrls.map(this.#options.canonicalize));
    for (const key of this.#collected.keys()) if (!needed.has(key)) this.#collected.delete(key);
    for (const response of responses) {
      let key: string;
      try { key = this.#options.canonicalize(response.url); } catch { continue; }
      if (!needed.has(key)) continue;
      if (this.#options.maxBytes > 0 && response.body.byteLength > this.#options.maxBytes) this.#collected.delete(key);
      else this.#collected.set(key, response);
    }
  }

  async get(rawUrl: string, referer: string, skipHead = false): Promise<AssetResponse> {
    const key = this.#options.canonicalize(rawUrl);
    const collected = new URL(rawUrl).pathname.toLowerCase().endsWith(".pdf") ? undefined : this.#collected.get(key);
    if (collected) {
      this.#collected.delete(key);
      if (this.#options.maxBytes > 0 && collected.body.byteLength > this.#options.maxBytes) throw new DownloadError("asset exceeds maximum size", undefined, undefined, "too_large");
      if (this.#options.minBytes > 0 && collected.body.byteLength < this.#options.minBytes) throw new DownloadError("asset below minimum size", undefined, undefined, "too_small");
      return {
        bytes: collected.body,
        contentType: collected.content_type,
        metadata: collected.metadata,
      };
    }

    const url = new URL(rawUrl);
    if (this.#options.httpOnly && url.protocol === "https:") url.protocol = "http:";
    const host = url.host.toLowerCase();
    if (this.#banned.has(host)) throw new DownloadError(`host banned: ${host}`, undefined, undefined, "host_banned");
    const gate = this.#slots.get(host) ?? new Semaphore(this.#options.maxPerOrigin);
    this.#slots.set(host, gate);
    await gate.acquire();
    try {
      if (!skipHead && this.#options.minBytes > 0) {
        let length = this.#headLengths.get(key);
        if (length === undefined) {
          try {
            length = await this.#transport.request(url, "HEAD", { "user-agent": this.#options.userAgent }, this.#options.timeoutMs, async (head) => {
              const rawLength = head.headers.get("content-length");
              const parsed = rawLength === null ? Number.NaN : Number(rawLength);
              return Number.isSafeInteger(parsed) && parsed >= 0 ? parsed : null;
            });
            this.#headLengths.set(key, length);
          } catch {
            length = null;
          }
        }
        if (length !== null && length < this.#options.minBytes) throw new DownloadError("asset below minimum size", undefined, undefined, "too_small");
      }
      const rate = this.#hostRates.get(host);
      if (rate && rate.until > Date.now()) {
        const remaining = rate.until - Date.now();
        await delay(remaining + Math.random() * Math.min(remaining, 5_000));
      }
      if (!this.#options.httpOnly && url.protocol === "http:") {
        const upgraded = new URL(url.href);
        upgraded.protocol = "https:";
        try {
          const result = await this.#fetchAsset(upgraded, referer, host, false);
          this.#recordHostSuccess(host);
          return result;
        }
        catch { }
      }
      const result = await this.#fetchAsset(url, referer, host, true);
      this.#recordHostSuccess(host);
      return result;
    } finally {
      gate.release();
    }
  }

  async #fetchAsset(url: URL, referer: string, host: string, recordRate: boolean): Promise<AssetResponse> {
    return await run_effect(try_promise(
      () => this.#transport.request(url, "GET", { referer, "user-agent": this.#options.userAgent }, this.#options.timeoutMs, async (response) => {
        if (recordRate && (response.status === 429 || response.status === 503)) this.#recordHostSetback(host, parseRetryAfterSeconds(response.headers.get("retry-after")));
        if (response.status >= 400) {
          const seconds = parseRetryAfterSeconds(response.headers.get("retry-after"));
          throw new DownloadError(`HTTP ${response.status}`, response.status, seconds === undefined ? undefined : seconds * 1000);
        }
        const length = Number(response.headers.get("content-length"));
        if (this.#options.maxBytes > 0 && Number.isFinite(length) && length > this.#options.maxBytes) throw new DownloadError("asset exceeds maximum size", undefined, undefined, "too_large");
        const contentType = response.headers.get("content-type") ?? "";
        const css = contentType.startsWith("text/css") || url.pathname.split("/").at(-1)?.endsWith(".css") === true;
        const bytes = await readBoundedRawBody(response, this.#options.maxBytes, css);
        if (this.#options.maxBytes > 0 && bytes.byteLength > this.#options.maxBytes) throw new DownloadError("asset exceeds maximum size", undefined, undefined, "too_large");
        if (looksLikeHtmlErrorPage(bytes, contentType)) {
          if (recordRate) this.#recordHostSetback(host, undefined);
          throw new DownloadError("HTML error page served as an asset", 429);
        }
        if (this.#options.minBytes > 0 && bytes.byteLength < this.#options.minBytes) throw new DownloadError("asset below minimum size", undefined, undefined, "too_small");
        return { bytes, contentType, metadata: responseMetadata(response) };
      }),
      (error) => downloadErrorFromTransport(error),
    ));
  }

  close(): void { this.#transport.close(); }

  #recordHostSetback(host: string, retryAfterSeconds: number | undefined): void {
    const current = this.#hostRates.get(host) ?? { until: 0, setbacks: 0 };
    current.setbacks += 1;
    current.until = Date.now() + Math.min(120_000, (retryAfterSeconds ?? 10) * 1000 * 2 ** Math.min(current.setbacks - 1, 8));
    this.#hostRates.set(host, current);
    if (this.#options.banThreshold > 0 && current.setbacks >= this.#options.banThreshold) this.#banned.add(host);
  }

  #recordHostSuccess(host: string): void {
    const current = this.#hostRates.get(host);
    if (current === undefined) return;
    current.setbacks = Math.max(0, current.setbacks - 1);
    if (current.setbacks === 0) this.#hostRates.delete(host);
  }
}

class Semaphore {
  #active = 0;
  #waiters: (() => void)[] = [];
  constructor(readonly limit: number) {}
  async acquire(): Promise<void> {
    if (this.#active < this.limit) { this.#active += 1; return; }
    await new Promise<void>((resolve) => this.#waiters.push(resolve));
  }
  release(): void {
    const next = this.#waiters.shift();
    if (next) next();
    else this.#active -= 1;
  }
}

async function readBoundedRawBody(response: RawResponse, maxBytes: number, bufferedCss = false): Promise<Uint8Array> {
  const chunks: Uint8Array[] = [];
  let received = 0;
  let size = 0;
  try {
    for await (const rawChunk of response.body) {
      const chunk = typeof rawChunk === "string" ? new TextEncoder().encode(rawChunk) : new Uint8Array(rawChunk);
      received += chunk.byteLength;
      if (maxBytes > 0 && received > maxBytes + (bufferedCss ? 1 : 0)) throw new DownloadError("asset exceeds maximum size", undefined, undefined, "too_large");
      if (maxBytes === 0 || received <= maxBytes) { chunks.push(chunk); size += chunk.byteLength; }
    }
  } finally {
    response.cancel();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength; }
  return bytes;
}

function responseMetadata(response: RawResponse): ResponseMetadata {
  return {
    status: response.status,
    headers: response.headerLines,
    header: (name) => response.headerLines.find((header) => header.name.toLowerCase() === name.toLowerCase())?.value,
  };
}

function downloadErrorFromTransport(error: unknown): DownloadError {
  if (error instanceof DownloadError) return error;
  if (error instanceof RawHttpError) {
    if (error.stage === "timeout") return new DownloadError(`request timed out: ${error.message}`, undefined, undefined, "timeout");
    return new DownloadError(`network ${error.stage}: ${error.message}`, undefined, undefined, "network", error.stage);
  }
  return new DownloadError(`asset request failed: ${String(error)}`, undefined, undefined, "network", "other");
}

function cacheKey(raw: string): string {
  const url = new URL(raw);
  url.hash = "";
  return url.toString();
}

function parseRetryAfterSeconds(value: string | null): number | undefined {
  if (value === null || !/^\+?\d+$/.test(value.trim())) return undefined;
  try {
    const seconds = BigInt(value.trim().replace(/^\+/, ""));
    if (seconds > 0xffff_ffff_ffff_ffffn) return undefined;
    return Number(seconds > 120n ? 120n : seconds);
  } catch { return undefined; }
}

function looksLikeHtmlErrorPage(bytes: Uint8Array, contentType: string): boolean {
  if (contentType.startsWith("text/html") || contentType.startsWith("application/xhtml")) return false;
  let offset = 0;
  while (offset < bytes.length && [9, 10, 12, 13, 32].includes(bytes[offset]!)) offset++;
  if (bytes.length - offset < 5) return false;
  const prefix = new TextDecoder().decode(bytes.subarray(offset, offset + 5));
  return prefix.startsWith("<html") || prefix.startsWith("<HTML") || prefix.startsWith("<!DOC");
}

function delay(ms: number): Promise<void> { return new Promise((resolve) => setTimeout(resolve, ms)); }
