import { ErrorKind } from "../src/errors.ts";
import { MAX_RECORDED_FAILURES, Stats } from "../src/stats.ts";
import type { Failure } from "../src/stats.ts";
import { assert, equal } from "./support.ts";

Deno.test("page counters distinguish writes, unique paths, and deduplicated links", () => {
  const stats = new Stats();
  stats.record_page("a.html", false);
  stats.record_page("b.html", false);
  stats.record_page("a.html", false);
  equal(stats.snapshot(), {
    pages: 3,
    page_paths: 2,
    pages_linked: 0,
    assets: 0,
    asset_skipped: 0,
    page_errors: 0,
    asset_errors: 0,
    skipped: 0,
  });
  stats.record_page("a.html", true);
  equal([stats.snapshot().pages, stats.snapshot().page_paths, stats.snapshot().pages_linked], [4, 2, 1]);
});

Deno.test("counter families remain independent", () => {
  const stats = new Stats();
  stats.record_asset();
  stats.record_asset();
  stats.record_asset_skipped();
  stats.record_page_error();
  stats.record_asset_error();
  stats.record_asset_error();
  stats.record_asset_error();
  stats.record_skipped();
  equal(stats.snapshot(), {
    pages: 0,
    page_paths: 0,
    pages_linked: 0,
    assets: 2,
    asset_skipped: 1,
    page_errors: 1,
    asset_errors: 3,
    skipped: 1,
  });
});

Deno.test("progress snapshots do not change after later writes", () => {
  const stats = new Stats();
  stats.record_page("a.html", false);
  const snapshot = stats.snapshot();
  stats.record_page("b.html", false);
  equal(snapshot.pages, 1);
  equal(stats.snapshot().pages, 2);
});

Deno.test("recorded failures stay bounded in insertion order", () => {
  const stats = new Stats();
  for (let index = 0; index < MAX_RECORDED_FAILURES + 25; index += 1) {
    stats.record_failure({
      kind: ErrorKind.PAGE_RENDER,
      url: `https://example.com/${index}`,
      referer: "https://example.com/",
      reason: "boom",
    });
  }
  const failures = stats.recorded_failures();
  equal(failures.length, MAX_RECORDED_FAILURES);
  equal(failures[0]?.url, "https://example.com/0");
});

Deno.test("recorded failures returns a copy", () => {
  const stats = new Stats();
  const failure: Failure = { kind: ErrorKind.TIMEOUT, url: "u", referer: "r", reason: "x" };
  stats.record_failure(failure);
  const failures = stats.recorded_failures();
  failures.length = 0;
  assert(stats.recorded_failures().length === 1);
});
