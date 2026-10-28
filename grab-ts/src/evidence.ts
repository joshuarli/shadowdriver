import type { HookResult, PageFingerprint, RenderDiagnostics, StageTiming } from "shadowdriver";

export const MAX_PERSISTED_HOOKS = 64;
export const MAX_JSON_BYTES = 128 * 1024;
export const MAX_RESULT_BYTES = 4 * 1024;

export function stageTimingsJson(diagnostics: Pick<RenderDiagnostics, "stage_timings">): string {
  return JSON.stringify(diagnostics.stage_timings.map(stageTimingValue));
}

export function hookResultsJson(diagnostics: Pick<RenderDiagnostics, "hook_results">): string {
  const hooks = diagnostics.hook_results;
  const values: string[] = [];
  let used = 2;
  const cappedLength = Math.min(hooks.length, MAX_PERSISTED_HOOKS);
  for (let index = 0; index < cappedLength; index++) {
    const hook = hooks[index]!;
    const [result, valueTruncated] = truncateUtf8(hook.result, MAX_RESULT_BYTES);
    const value = hookJson(hook, result, hook.result_truncated || valueTruncated);
    const hasMore = index + 1 < hooks.length;
    const marker = hasMore ? truncatedHooksJson(hooks.length - index - 1) : null;
    const separator = values.length === 0 ? 0 : 1;
    const markerSpace = marker === null ? 0 : 1 + byteLength(marker);
    if (used + separator + byteLength(value) + markerSpace > MAX_JSON_BYTES) break;
    used += separator + byteLength(value);
    values.push(value);
  }
  const omitted = hooks.length - values.length;
  if (omitted > 0) values.push(truncatedHooksJson(omitted));
  return `[${values.join(",")}]`;
}

export function truncateUtf8(value: string, limit: number): readonly [string, boolean] {
  const encoded = new TextEncoder().encode(value);
  if (encoded.length <= limit) return [value, false];
  let end = Math.max(0, Math.min(limit, encoded.length));
  const decoder = new TextDecoder("utf-8", { fatal: true });
  while (end > 0) {
    try {
      return [decoder.decode(encoded.subarray(0, end)), true];
    } catch {
      end--;
    }
  }
  return ["", true];
}

export function fingerprintJson(fingerprint: PageFingerprint | undefined): string {
  if (fingerprint === undefined) return "null";
  return `{"visible_text_sha256":"${jsonEscape(fingerprint.visible_text_sha256)}",` +
    `"visible_text_simhash":${fingerprint.visible_text_simhash},` +
    `"visible_text_bytes":${fingerprint.visible_text_bytes},` +
    `"visible_text_words":${fingerprint.visible_text_words},` +
    `"element_count":${fingerprint.element_count},` +
    `"link_count":${fingerprint.link_count},` +
    `"image_count":${fingerprint.image_count},` +
    `"loaded_image_count":${fingerprint.loaded_image_count},` +
    `"stylesheet_count":${fingerprint.stylesheet_count},` +
    `"control_count":${fingerprint.control_count},` +
    `"document_width":${fingerprint.document_width},` +
    `"document_height":${fingerprint.document_height},` +
    `"viewport_width":${fingerprint.viewport_width},` +
    `"viewport_height":${fingerprint.viewport_height},` +
    `"text_truncated":${fingerprint.text_truncated}}`;
}

function stageTimingValue(timing: StageTiming): StageTiming {
  return { stage: timing.stage, elapsed_ms: timing.elapsed_ms };
}

function hookJson(hook: HookResult, result: string, truncated: boolean): string {
  return `{"id":"${jsonEscape(hook.id)}","phase":"${hook.phase}",` +
    `"source_hash":"${jsonEscape(hook.source_hash)}","elapsed_ms":${hook.elapsed_ms},` +
    `"outcome":"${jsonEscape(hook.outcome)}","result":"${jsonEscape(result)}",` +
    `"result_truncated":${truncated},"error":"${jsonEscape(hook.error)}"}`;
}

function truncatedHooksJson(omitted: number): string {
  return `{"outcome":"truncated","omitted":${omitted}}`;
}

function jsonEscape(value: string): string {
  return value.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("\n", "\\n").replaceAll("\r", "\\r").replaceAll("\t", "\\t");
}

function byteLength(value: string): number {
  return new TextEncoder().encode(value).length;
}
