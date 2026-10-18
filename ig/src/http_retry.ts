import { InstagramHttpError, check_abort, delay, parse_retry_after } from "./errors.ts";
import { try_promise, run_effect } from "./effect.ts";

const RETRYABLE = new Set([408, 425, 500, 502, 503, 504]);

/** HTTP 429 is never retried at the transport boundary. */
export async function http_request(url: string, headers: Record<string, string>, signal?: AbortSignal): Promise<Uint8Array> {
  return await run_effect(try_promise(async () => {
    for (let attempt = 0; attempt < 3; attempt++) {
      check_abort(signal);
      const timeout = AbortSignal.timeout(30_000);
      const requestSignal = signal === undefined ? timeout : AbortSignal.any([signal, timeout]);
      try {
        const response = await fetch(url, { headers, signal: requestSignal, redirect: headers.Cookie === undefined ? "follow" : "error" });
        if (!response.ok) {
          await response.body?.cancel();
          throw new InstagramHttpError(`HTTP ${response.status}`, response.status, parse_retry_after(response.headers.get("retry-after")), url);
        }
        return new Uint8Array(await response.arrayBuffer());
      } catch (error) {
        check_abort(signal);
        if (attempt === 2 || (error instanceof InstagramHttpError && !RETRYABLE.has(error.status))) throw error;
      }
      await delay(500 * 2 ** attempt, signal);
    }
    throw new Error("unreachable HTTP retry state");
  }));
}

export async function http_request_json(url: string, headers: Record<string, string>, signal?: AbortSignal): Promise<unknown> {
  const body = await http_request(url, headers, signal);
  return JSON.parse(new TextDecoder().decode(body)) as unknown;
}
