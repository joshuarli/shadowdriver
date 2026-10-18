export class InstagramHttpError extends Error {
  constructor(message: string, readonly status = 0, readonly retry_after: number | null = null, readonly url = "") {
    super(message);
    this.name = new.target.name;
  }

  backoff_seconds(): number { return this.retry_after === null ? 900 : Math.max(60, Math.min(7200, this.retry_after)); }
}

export class WebApiError extends InstagramHttpError {}
export class ProfileTimelineUnavailableError extends InstagramHttpError {}
export class HqVideoFetchError extends InstagramHttpError {}
export class RateLimitError extends InstagramHttpError {
  constructor(readonly shortid: string, retry_after: number | null = null, url = "") {
    super(`Instagram returned HTTP 429${shortid ? ` for ${shortid}` : ""}; stopping downloads`, 429, retry_after, url);
  }
}

export function parse_retry_after(value: string | null): number | null {
  if (!value?.trim()) return null;
  const trimmed = value.trim();
  if (/^[+-]?(?:infinity|inf|nan|(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?)$/i.test(trimmed)) {
    const numeric = Number(trimmed);
    return Number.isNaN(numeric) ? 0 : Math.max(0, numeric);
  }
  const date = Date.parse(value);
  return Number.isFinite(date) ? Math.max(0, (date - Date.now()) / 1000) : null;
}

export function check_abort(signal?: AbortSignal): void { signal?.throwIfAborted(); }

export function delay(ms: number, signal?: AbortSignal): Promise<void> {
  check_abort(signal);
  return new Promise((resolve, reject) => {
    const abort = () => { clearTimeout(timer); signal?.removeEventListener("abort", abort); reject(signal?.reason); };
    const timer = setTimeout(() => { signal?.removeEventListener("abort", abort); resolve(); }, ms);
    signal?.addEventListener("abort", abort, { once: true });
  });
}
