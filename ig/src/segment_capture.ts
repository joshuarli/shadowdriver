import { Network } from "shadowdriver/protocol";
import type { Tab } from "shadowdriver";
import { is_video_track, strip_byte_range } from "./media_selection.ts";

interface Track {
  readonly video: boolean;
  readonly segments: Array<readonly [number, Uint8Array]>;
  total: number | null;
}

const max_pending_requests = 256;
const max_body_reads = 4;
const max_body_bytes = 64 * 1024 * 1024;

/** Only contiguous ranges covering the declared whole file are eligible for a captured save. */
export class SegmentCapture {
  readonly #tracks = new Map<string, Track>();
  readonly #pending = new Set<Promise<void>>();
  readonly #requests = new Map<string, { url: string; start: number; total: number | null; whole: boolean }>();
  readonly #invalid = new Set<string>();
  #captured_bytes = 0;
  readonly #max_captured_bytes = 256 * 1024 * 1024;
  #body_reads = 0;

  add(url: string, start: number, body: Uint8Array, total: number | null): void {
    const video = is_video_track(url);
    if (video === null) return;
    const base = strip_byte_range(url);
    const track = this.#tracks.get(base) ?? { video, segments: [], total: null };
    this.#tracks.set(base, track);
    if (start < 0) { this.#invalid.add(base); return; }
    if (this.#invalid.has(base)) return;
    if (total !== null) {
      if (track.total !== null && track.total !== total) { this.#invalid.add(base); return; }
      track.total = total;
    }
    if (body.length > this.#max_captured_bytes - this.#captured_bytes) { this.#invalid.add(base); return; }
    this.#captured_bytes += body.length;
    track.segments.push([start, body]);
  }

  known_bases(): Set<string> { return new Set(this.#tracks.keys()); }
  video_bases(exclude: ReadonlySet<string> = new Set()): string[] {
    return [...this.#tracks].filter(([base, track]) => track.video && !exclude.has(base)).map(([base]) => base);
  }
  audio_bases(exclude: ReadonlySet<string> = new Set()): string[] {
    return [...this.#tracks].filter(([base, track]) => !track.video && !exclude.has(base)).map(([base]) => base);
  }

  is_complete(base: string): boolean {
    const track = this.#tracks.get(base);
    if (!track?.total || track.segments.length === 0 || this.#invalid.has(base)) return false;
    let end = 0;
    let covering_start = 0;
    let covering_body: Uint8Array<ArrayBufferLike> = new Uint8Array();
    for (const [start, body] of [...track.segments].sort(([a], [b]) => a - b)) {
      const segment_end = start + body.length;
      if (start > end || segment_end > track.total) return false;
      const overlap = Math.min(body.length, end - start);
      if (overlap > 0) {
        const offset = start - covering_start;
        for (let index = 0; index < overlap; index++) if (body[index] !== covering_body[offset + index]) return false;
      }
      if (segment_end > end) { end = segment_end; covering_start = start; covering_body = body; }
    }
    return end === track.total;
  }

  assemble(base: string): Uint8Array | null {
    const track = this.#tracks.get(base);
    if (!track || this.#invalid.has(base) || track.segments.length === 0) return null;
    const segments = [...track.segments].sort(([a], [b]) => a - b);
    let end = 0;
    let covering_start = 0;
    let covering_body: Uint8Array<ArrayBufferLike> = new Uint8Array();
    for (const [start, body] of segments) {
      if (start > end) return null;
      const segment_end = start + body.length;
      const overlap = Math.min(body.length, end - start);
      for (let index = 0; index < overlap; index++) if (body[index] !== covering_body[start - covering_start + index]) return null;
      if (segment_end > end) { end = segment_end; covering_start = start; covering_body = body; }
    }
    if (track.total !== null && end > track.total) return null;
    const result = new Uint8Array(end);
    for (const [start, body] of segments) result.set(body, start);
    return result;
  }

  async drain(): Promise<void> { await Promise.allSettled(this.#pending); }

  attach(tab: Tab): void {
    tab.add_handler(Network.events.responseReceived.method, (raw) => {
      const event = Network.events.responseReceived.decode(raw);
      const url = event.response.url;
      let parsed: URL;
      try { parsed = new URL(url); } catch { return; }
      if (!/(?:^|\.)(?:cdninstagram\.com|fbcdn\.net)$/.test(parsed.hostname) || !parsed.pathname.endsWith(".mp4") || event.response.status >= 400) return;
      const headers = Object.fromEntries(Object.entries(event.response.headers).map(([name, value]) => [name.toLowerCase(), String(value)]));
      const range = /bytes\s+(\d+)-(\d+)\/(\d+)/i.exec(headers["content-range"] ?? "");
      const start = range ? Number(range[1]) : Number(parsed.searchParams.get("bytestart") ?? 0);
      const total = range ? Number(range[3]) : event.response.status === 200 && headers["content-length"] ? Number(headers["content-length"]) : null;
      this.add(url, start, new Uint8Array(), total);
      if (!this.#requests.has(event.requestId) && this.#requests.size >= max_pending_requests) {
        const oldest = this.#requests.keys().next().value;
        if (oldest !== undefined) this.#requests.delete(oldest);
      }
      this.#requests.set(event.requestId, { url, start, total, whole: event.response.status === 200 });
    });
    tab.add_handler(Network.events.loadingFailed.method, (raw) => { this.#requests.delete(Network.events.loadingFailed.decode(raw).requestId); });
    tab.add_handler(Network.events.loadingFinished.method, (raw) => {
      const event = Network.events.loadingFinished.decode(raw);
      const request = this.#requests.get(event.requestId);
      if (!request) return;
      this.#requests.delete(event.requestId);
      if (this.#body_reads >= max_body_reads) return;
      this.#body_reads++;
      const pending = (async () => {
        try {
          const result = await tab.send(Network.getResponseBody({ requestId: event.requestId }));
          if ((result.base64Encoded && result.body.length > Math.ceil(max_body_bytes * 4 / 3)) || (!result.base64Encoded && result.body.length > max_body_bytes)) return;
          const bytes = result.base64Encoded ? Uint8Array.from(atob(result.body), (value) => value.charCodeAt(0)) : new TextEncoder().encode(result.body);
          if (bytes.length > max_body_bytes) return;
          this.add(request.url, request.start, bytes, request.total ?? (request.whole && request.start === 0 ? bytes.length : null));
        } catch { return; }
      })();
      this.#pending.add(pending);
      void pending.finally(() => { this.#pending.delete(pending); this.#body_reads--; });
    });
  }
}
