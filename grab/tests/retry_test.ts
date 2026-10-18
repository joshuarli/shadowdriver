import { retryAfterMs } from "../src/retry.ts";
import { equal } from "./support.ts";

Deno.test("Page and asset retries interpret seconds, dates, expiry and the delay cap consistently", () => {
  const now = Date.parse("2026-10-02T12:00:00Z");
  equal(retryAfterMs("1.5", now), 1500);
  equal(retryAfterMs("Fri, 02 Oct 2026 12:00:04 GMT", now), 4000);
  equal(retryAfterMs("Fri, 02 Oct 2026 11:59:00 GMT", now), 0);
  equal(retryAfterMs("999999", now), 300_000);
  equal(retryAfterMs("invalid", now), undefined);
  equal(retryAfterMs(null, now), undefined);
});
