import type { HookResult, PageFingerprint, RenderDiagnostics, StageTiming } from "shadowdriver";
import { fingerprintJson, hookResultsJson, MAX_JSON_BYTES, MAX_PERSISTED_HOOKS, MAX_RESULT_BYTES, stageTimingsJson, truncateUtf8 } from "../src/evidence.ts";
import { assert, equal } from "./support.ts";

function hook(index: number, result = "ok"): HookResult {
  return {
    id: `hook-${index}`,
    phase: "before_capture",
    source_hash: "source",
    elapsed_ms: 1,
    outcome: "ok",
    result,
    result_truncated: false,
    error: "",
  };
}

function hookDiagnostics(hookResults: readonly HookResult[]): Pick<RenderDiagnostics, "hook_results"> {
  return { hook_results: hookResults };
}

Deno.test("hook evidence stays bounded and structurally complete", () => {
  const encoded = hookResultsJson(hookDiagnostics(Array.from({ length: 80 }, (_, index) => hook(index, '\\"\n'.repeat(8 * 1024)))));
  const parsed = JSON.parse(encoded) as Array<Record<string, unknown>>;
  assert(new TextEncoder().encode(encoded).length <= MAX_JSON_BYTES);
  assert(encoded.startsWith("[") && encoded.endsWith("]"));
  equal(parsed.at(-1), { outcome: "truncated", omitted: 80 - (parsed.length - 1) });
  assert(parsed.length < 80);
  for (const entry of parsed.slice(0, -1)) {
    equal(entry.result_truncated, true);
    assert(new TextEncoder().encode(String(entry.result)).length <= MAX_RESULT_BYTES);
  }
});

Deno.test("hook evidence caps persisted hooks and reports the omitted count", () => {
  const hooks = Array.from({ length: MAX_PERSISTED_HOOKS + 16 }, (_, index) => hook(index));
  const parsed = JSON.parse(hookResultsJson(hookDiagnostics(hooks))) as Array<Record<string, unknown>>;
  equal(parsed.length, MAX_PERSISTED_HOOKS + 1);
  equal(parsed.at(-1), { outcome: "truncated", omitted: 16 });
});

Deno.test("hook evidence omits the sentinel when every hook fits", () => {
  const parsed = JSON.parse(hookResultsJson(hookDiagnostics([hook(0), hook(1)]))) as Array<Record<string, unknown>>;
  equal(parsed.map((entry) => entry.id), ["hook-0", "hook-1"]);
});

Deno.test("hook evidence remains valid within its byte budget for multibyte results", () => {
  const hooks = Array.from({ length: 64 }, (_, index) => hook(index, "😀中".repeat(1024)));
  const encoded = hookResultsJson(hookDiagnostics(hooks));
  assert(new TextEncoder().encode(encoded).length <= MAX_JSON_BYTES);
  equal((JSON.parse(encoded) as Array<Record<string, unknown>>).at(-1)?.outcome, "truncated");
});

Deno.test("UTF-8 truncation stops on a character boundary", () => {
  const value = "a".repeat(MAX_RESULT_BYTES - 1) + "€" + "b".repeat(8);
  const [truncated, wasTruncated] = truncateUtf8(value, MAX_RESULT_BYTES);
  equal(wasTruncated, true);
  equal(truncated, "a".repeat(MAX_RESULT_BYTES - 1));
  assert(new TextEncoder().encode(truncated).length <= MAX_RESULT_BYTES);
  equal(new TextDecoder().decode(new TextEncoder().encode(truncated)), truncated);
});

Deno.test("UTF-8 truncation preserves values that fit", () => {
  equal(truncateUtf8("short", MAX_RESULT_BYTES), ["short", false]);
});

Deno.test("empty render evidence has the same compact JSON values", () => {
  const timings: readonly StageTiming[] = [];
  const diagnostics = { stage_timings: timings } satisfies Pick<RenderDiagnostics, "stage_timings">;
  equal(stageTimingsJson(diagnostics), "[]");
  equal(hookResultsJson(hookDiagnostics([])), "[]");
  equal(fingerprintJson(undefined), "null");
});

Deno.test("hook and fingerprint evidence preserve JSON escaping and typed fields", () => {
  const value = '\\b"c\nd\re\tf';
  const parsed = JSON.parse(hookResultsJson(hookDiagnostics([{ ...hook(0), result: value }]))) as Array<Record<string, unknown>>;
  equal(parsed[0]?.result, value);
  equal(parsed[0]?.result_truncated, false);
  const fingerprint: PageFingerprint = {
    visible_text_sha256: value,
    visible_text_simhash: 42n,
    visible_text_bytes: 1,
    visible_text_words: 2,
    element_count: 3,
    link_count: 4,
    image_count: 5,
    loaded_image_count: 6,
    stylesheet_count: 7,
    control_count: 8,
    document_width: 9,
    document_height: 10,
    viewport_width: 11,
    viewport_height: 12,
    text_truncated: true,
  };
  const encoded = fingerprintJson(fingerprint);
  equal(JSON.parse(encoded), { ...fingerprint, visible_text_simhash: 42 });
  assert(encoded.includes('"visible_text_simhash":42'));
});
