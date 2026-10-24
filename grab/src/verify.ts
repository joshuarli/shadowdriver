import * as fsSync from "node:fs";
import { is_system_error } from "./system_error.ts";
import * as fs from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { once } from "node:events";
import { DatabaseSync, type SQLOutputValue } from "node:sqlite";
import {
  BrowserCommonOptions,
  BrowserOptions,
  ChromiumBackendOptions,
  HookFailurePolicy,
  HookPhase,
  NetworkAccessPolicy,
  Pool,
  RenderError,
  RenderPolicy,
  ScriptHook,
  VisualStabilityMode,
} from "shadowdriver";
import type { NetworkObservation, PageFingerprint } from "shadowdriver";
import { isIP } from "node:net";
import { DEFAULT_USER_AGENT } from "./config.ts";
import { mirrorPath } from "./mirror_fs.ts";
import { Seen } from "./seen.ts";
import { key as url_key, parse_seed, UrlxError } from "./urlx.ts";

export const MAX_ISSUE_SAMPLES = 20;
export const VERIFIER_VERSION = "grab/0.1.0";
export const NEUTRALIZE_REMOTE_NAVIGATION_HOOK_ID = "verification-neutralize-remote-navigation";
export const BLOCKED_BY_RENDER_NETWORK_POLICY = "network_access_policy";
export type { NetworkObservation, PageFingerprint } from "shadowdriver";
export type Fingerprint = PageFingerprint;

const NEUTRALIZE_REMOTE_NAVIGATION_SOURCE = `(() => {
  for (const anchor of document.querySelectorAll('a[href], area[href]')) {
    try {
      const target = new URL(anchor.getAttribute('href'), location.href);
      if ((target.protocol === 'http:' || target.protocol === 'https:') && target.origin !== location.origin) {
        anchor.setAttribute('href', '#');
      }
    } catch (_) {}
  }
})();`;

export type VerificationFailureKind =
  | "source_fingerprint_missing"
  | "offline_load"
  | "external_request"
  | "local_resource"
  | "visible_content_loss";

export interface VerificationPage {
  readonly key: string;
  readonly local_path: string;
  readonly status: "passed" | "failed";
  readonly failure_kind: VerificationFailureKind | null;
  readonly failure_reason: string;
  readonly text_exact: boolean | null;
  readonly text_similarity: number | null;
  readonly source: PageFingerprint | null;
  readonly replay: PageFingerprint | null;
  readonly external_requests: readonly string[];
  readonly local_resource_failures: readonly string[];
}
export type PageVerification = VerificationPage;
export type VerificationPageStatus = "passed" | "failed" | "skipped";

export interface VerificationReport {
  readonly pages_checked: number;
  readonly pages_passed: number;
  readonly pages_failed: number;
  readonly pages: readonly VerificationPage[];
}

export interface SourcePage {
  readonly key: string;
  readonly url: string;
  readonly local_path: string;
  readonly fingerprint: PageFingerprint | null;
}

export class VerifyError extends Error {
  override name = "VerifyError";
}

export class NotServedError extends VerifyError {
  override name = "NotServedError";
}

export function normalized_target_key(target: string): string | null {
  try { return url_key(parse_seed(target, true, true, false)); }
  catch (error) { if (error instanceof UrlxError) return null; throw error; }
}

export function replay_url(origin: string, local_path: string): string {
  let base: URL;
  try {
    base = new URL(`${origin.replace(/\/$/, "")}/`);
  } catch (error) {
    throw new VerifyError(`invalid replay origin: ${String(error)}`);
  }
  try {
    return new URL(local_path || "index.html", base).href;
  } catch (error) {
    throw new VerifyError(`invalid mirror-local path ${JSON.stringify(local_path)}: ${String(error)}`);
  }
}

export function safe_mirror_relative(target: string): string {
  const decoded = percent_decode_once(target.replace(/^\/+/, ""));
  if (decoded !== "" && decoded.split("/").some((part) => part === "" || part === "." || part === "..")) throw new NotServedError("unsafe mirror path");
  if (decoded.includes("\\") || decoded.includes("\0") || decoded.startsWith("/")) throw new NotServedError("unsafe mirror path");
  return decoded;
}

function percent_decode_once(value: string): string {
  const bytes: number[] = [];
  const input = new TextEncoder().encode(value);
  for (let index = 0; index < input.length;) {
    if (input[index] !== 0x25) { bytes.push(input[index]!); index++; continue; }
    if (index + 2 >= input.length) throw new NotServedError("malformed escape");
    const high = hex_value(input[index + 1]!);
    const low = hex_value(input[index + 2]!);
    if (high === null || low === null) throw new NotServedError("malformed escape");
    bytes.push(high * 16 + low);
    index += 3;
  }
  try { return new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array(bytes)); }
  catch { throw new NotServedError("invalid UTF-8 path"); }
}

function hex_value(value: number): number | null {
  if (value >= 48 && value <= 57) return value - 48;
  if (value >= 65 && value <= 70) return value - 65 + 10;
  if (value >= 97 && value <= 102) return value - 97 + 10;
  return null;
}

export function content_type_for(path: string): string {
  switch (path.split(".").at(-1)?.toLowerCase() ?? "") {
    case "css": return "text/css; charset=utf-8";
    case "js": case "mjs": return "text/javascript; charset=utf-8";
    case "json": return "application/json";
    case "svg": return "image/svg+xml";
    case "png": return "image/png";
    case "jpg": case "jpeg": return "image/jpeg";
    case "gif": return "image/gif";
    case "webp": return "image/webp";
    case "ico": return "image/x-icon";
    case "woff": return "font/woff";
    case "woff2": return "font/woff2";
    case "html": case "htm": case "": return "text/html; charset=utf-8";
    default: return "application/octet-stream";
  }
}

export async function mirror_response(root: string, method: string, target: string): Promise<{ content_type: string; body: Uint8Array } | null> {
  if (method !== "GET" && method !== "HEAD") return null;
  let relative: string;
  try { relative = safe_mirror_relative(target.split("?", 1)[0]!); }
  catch (error) { if (error instanceof VerifyError) return null; throw error; }
  if (relative === "" || relative.endsWith("/")) relative = `${relative}index.html`;
  if (relative === "_grab" || relative.startsWith("_grab/")) return null;
  const candidates = [relative, `${relative.replace(/\/$/, "")}/index.html`];
  for (const local of candidates) {
    try {
      const path = await mirrorPath(root, local);
      const info = await fs.lstat(path);
      if (!info.isFile() || info.isSymbolicLink()) continue;
      const body = await fs.readFile(path);
      return { content_type: content_type_for(local), body };
    } catch (error) {
      if (error instanceof VerifyError || is_system_error(error, "ENOENT") || is_system_error(error, "EISDIR")) continue;
      if (error instanceof Error && error.name === "UnsafeMirrorPathError") continue;
      throw error;
    }
  }
  return null;
}

export function is_loopback_address(host: string): boolean {
  const family = isIP(host);
  if (family === 4) return Number(host.split(".")[0]) === 127;
  if (family !== 6) return false;
  const normalized = host.toLowerCase();
  if (!normalized.includes("::")) return normalized === "0:0:0:0:0:0:0:1";
  const [before, after] = normalized.split("::");
  const left = before ? before.split(":") : [];
  const right = after ? after.split(":") : [];
  const groups = [...left, ...Array<string>(8 - left.length - right.length).fill("0"), ...right];
  return groups.length === 8 && groups.slice(0, 7).every((group) => group === "0") && groups[7] === "1";
}

export class MirrorServer {
  readonly origin: string;
  readonly #server: Server;
  #stopPromise: Promise<void> | undefined;

  private constructor(server: Server) {
    this.#server = server;
    const address = server.address();
    if (address === null || typeof address === "string") throw new VerifyError("replay server did not bind TCP");
    this.origin = `http://127.0.0.1:${address.port}`;
  }

  static async start(root: string): Promise<MirrorServer> {
    const server = createServer((incoming, outgoing) => { void (async () => {
      const request = new Request(`http://${incoming.headers.host ?? "127.0.0.1"}${incoming.url ?? "/"}`, { method: incoming.method ?? "GET" });
      const served = await mirror_response(root, request.method, new URL(request.url).pathname);
      if (served === null) { outgoing.writeHead(404, { "content-type": "text/plain; charset=utf-8" }); outgoing.end("not found\n"); return; }
      const body = request.method === "HEAD" ? null : new Uint8Array(served.body);
      outgoing.writeHead(200, { "content-type": served.content_type, "content-length": String(served.body.byteLength) });
      if (body === null) { outgoing.end(); return; }
      outgoing.end(body);
    })().catch((error) => { outgoing.statusCode = 500; outgoing.end(error instanceof Error ? error.message : String(error)); }); });
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    return new MirrorServer(server);
  }

  stop(): Promise<void> {
    this.#stopPromise ??= new Promise<void>((resolve, reject) => this.#server.close((error) => error === undefined ? resolve() : reject(error)));
    return this.#stopPromise;
  }
}

export function classify_replay(
  source: PageFingerprint,
  replay: PageFingerprint,
  external_requests: readonly string[],
  local_resource_failures: readonly string[],
): { failure_kind: VerificationFailureKind | null; failure_reason: string } {
  if (external_requests.length > 0) return {
    failure_kind: "external_request",
    failure_reason: `${external_requests.length} external HTTP(S) request${external_requests.length === 1 ? "" : "s"} blocked`,
  };
  if (local_resource_failures.length > 0) return {
    failure_kind: "local_resource",
    failure_reason: `${local_resource_failures.length} local stylesheet/image request${local_resource_failures.length === 1 ? "" : "s"} failed`,
  };
  if (gross_visible_content_loss(source, replay)) return {
    failure_kind: "visible_content_loss",
    failure_reason: `visible text shrank from ${source.visible_text_bytes} to ${replay.visible_text_bytes} bytes`,
  };
  return { failure_kind: null, failure_reason: "" };
}

export function gross_visible_content_loss(source: PageFingerprint, replay: PageFingerprint): boolean {
  return source.visible_text_bytes >= 200 && replay.visible_text_bytes * 100 < source.visible_text_bytes * 60;
}

export function blocked_external_requests(observations: readonly NetworkObservation[]): string[] {
  return unique_limited(observations.filter((observation) => observation.failed &&
    (observation.failure_reason === BLOCKED_BY_RENDER_NETWORK_POLICY || observation.failure_reason === "blocked by render network policy"))
    .map((observation) => observation.url));
}

export function local_resource_failures(origin: string, observations: readonly NetworkObservation[]): string[] {
  return unique_limited(observations.flatMap((observation) => {
    if (observation.resource_type !== "Stylesheet" && observation.resource_type !== "Image") return [];
    if (!has_origin(observation.url, origin)) return [];
    if (!observation.failed && (observation.status === undefined || observation.status < 400)) return [];
    const result = observation.status === undefined ? observation.failure_reason : `HTTP ${observation.status}`;
    return [`${observation.url} (${result})`];
  }));
}

function has_origin(value: string, origin: string): boolean {
  try { return new URL(value).origin === new URL(origin).origin; }
  catch { return false; }
}

export function unique_limited(values: Iterable<string>): string[] {
  return [...new Set(values)].sort(compare_utf8).slice(0, MAX_ISSUE_SAMPLES);
}

function compare_utf8(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

export function simhash_similarity(source: bigint | number, replay: bigint | number): number {
  const left = BigInt(source);
  const right = BigInt(replay);
  let bits = left ^ right;
  let count = 0;
  while (bits !== 0n) { count += Number(bits & 1n); bits >>= 1n; }
  return 1 - count / 64;
}

function number_field(source: Record<string, unknown>, key: keyof PageFingerprint): number | null {
  const value = source[key];
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0 ? value : null;
}

export function fingerprint_from_json(value: string): PageFingerprint | null {
  if (value === "" || value === "null") return null;
  let parsed: Record<string, unknown>;
  try {
    const result: unknown = JSON.parse(value);
    if (typeof result !== "object" || result === null || Array.isArray(result)) return null;
    parsed = result as Record<string, unknown>;
  } catch { return null; }
  const sha = parsed.visible_text_sha256;
  const simhashMatch = /"visible_text_simhash"\s*:\s*(?:"([0-9]+)"|([0-9]+))/.exec(value);
  const simhashText = simhashMatch?.[1] ?? simhashMatch?.[2] ?? "";
  if (typeof sha !== "string" || !/^[0-9]+$/.test(simhashText)) return null;
  let simhashBig: bigint;
  try { simhashBig = BigInt(simhashText); } catch { return null; }
  if (simhashBig > ((1n << 64n) - 1n)) return null;
  const fields = ["visible_text_bytes", "visible_text_words", "element_count", "link_count", "image_count", "loaded_image_count", "stylesheet_count", "control_count", "document_width", "document_height", "viewport_width", "viewport_height"] as const;
  const numbers = fields.map((field) => number_field(parsed, field));
  if (numbers.some((item) => item === null) || typeof parsed.text_truncated !== "boolean") return null;
  return {
    visible_text_sha256: sha,
    visible_text_simhash: simhashBig,
    visible_text_bytes: numbers[0]!, visible_text_words: numbers[1]!, element_count: numbers[2]!,
    link_count: numbers[3]!, image_count: numbers[4]!, loaded_image_count: numbers[5]!,
    stylesheet_count: numbers[6]!, control_count: numbers[7]!, document_width: numbers[8]!,
    document_height: numbers[9]!, viewport_width: numbers[10]!, viewport_height: numbers[11]!,
    text_truncated: parsed.text_truncated,
  };
}

function json_escape(value: string): string {
  return value.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("\n", "\\n").replaceAll("\r", "\\r").replaceAll("\t", "\\t");
}

function fingerprint_summary(value: PageFingerprint): string {
  return `{"visible_text_sha256":"${json_escape(value.visible_text_sha256)}","visible_text_simhash":${value.visible_text_simhash.toString()},` +
    `"visible_text_bytes":${value.visible_text_bytes},"element_count":${value.element_count},"link_count":${value.link_count},` +
    `"image_count":${value.image_count},"loaded_image_count":${value.loaded_image_count},"stylesheet_count":${value.stylesheet_count},` +
    `"document_height":${value.document_height}}`;
}

export function verification_json(page: VerificationPage): string {
  const source = page.source === null ? "null" : fingerprint_summary(page.source);
  const replay = page.replay === null ? "null" : fingerprint_summary(page.replay);
  const textExact = page.text_exact === null ? "null" : String(page.text_exact);
  const similarity = page.text_similarity === null ? "null" : page.text_similarity.toFixed(6);
  const strings = (values: readonly string[]) => `[${values.map((item) => `"${json_escape(item)}"`).join(",")}]`;
  return `{"text_exact":${textExact},"text_similarity":${similarity},"source":${source},"replay":${replay},` +
    `"external_requests":${strings(page.external_requests)},"local_resource_failures":${strings(page.local_resource_failures)}}`;
}

export function render_verification(report: VerificationReport): string {
  const lines: string[] = [];
  for (const page of report.pages) {
    lines.push(page.local_path, page.status === "passed" ? "PASS" : page.status === "failed" ? "FAIL" : "SKIP");
    if (page.source !== null && page.replay !== null) {
      lines.push(`text                 ${page.text_exact === true ? "exact" : "different"}`);
      if (page.text_similarity !== null) lines.push(`text similarity      ${page.text_similarity.toFixed(3)}`);
      lines.push(`elements             ${page.source.element_count} -> ${page.replay.element_count}`);
      lines.push(`images loaded        ${page.source.loaded_image_count} -> ${page.replay.loaded_image_count}`);
      lines.push(`stylesheets          ${page.source.stylesheet_count} -> ${page.replay.stylesheet_count}`);
      lines.push(`document height      ${page.source.document_height} -> ${page.replay.document_height}`);
    }
    if (page.failure_kind !== null) lines.push(`failure              ${page.failure_kind}: ${page.failure_reason}`);
    for (const request of page.external_requests) lines.push(`external request     ${request}`);
    for (const failure of page.local_resource_failures) lines.push(`local resource       ${failure}`);
    lines.push("");
  }
  lines.push(`Verification: ${report.pages_checked} checked, ${report.pages_passed} passed, ${report.pages_failed} failed`);
  return lines.join("\n");
}

export function print_verification(report: VerificationReport, write: (text: string) => void = console.log): void {
  for (const line of render_verification(report).split("\n")) write(line);
}

export async function verify(root: string, target: string | null): Promise<VerificationReport> {
  const statePath = `${root.replace(/\/$/, "")}/_grab/state.db`;
  const pages = load_source_pages(statePath, target);
  if (pages.length === 0) throw new VerifyError(target === null ? "no captured pages available for verification" : `no captured page matches ${JSON.stringify(target)}`);
  const audit = new Seen(0);
  audit.openForAudit(statePath);
  const runId = audit.beginVerificationRun(VERIFIER_VERSION);
  let pool: Pool | null = null;
  let server: MirrorServer | null = null;
  let profile: string | null = null;
  let report: VerificationReport;
  try {
    try {
      server = await MirrorServer.start(root);
      profile = await verification_profile_dir();
      try {
        pool = await Pool.create(verification_browser_options(profile));
      } catch (error) {
        try { audit.finishVerificationRun(runId, 0, 0, 1); } catch { }
        throw new VerifyError(`start replay browser: ${error instanceof Error ? error.message : String(error)}`);
      }
      await record_replay_browser_session(audit, runId, pool);
      report = await verify_pages(pool, server.origin, pages, runId, audit);
    } finally {
      if (pool !== null) await pool.terminate().catch(() => {});
      if (profile !== null) await fs.rm(profile, { recursive: true }).catch((error) => {
        if (!(is_system_error(error, "ENOENT"))) return;
      });
      if (server !== null) await server.stop();
    }
    audit.finishVerificationRun(runId, report.pages_checked, report.pages_passed, report.pages_failed);
    return report;
  } finally {
    audit.close();
  }
}

export function verification_browser_options(profile_dir: string): BrowserOptions {
  return new BrowserOptions(
    new BrowserCommonOptions({
      headless: true, workers: 1, settle: 1.5, render_timeout: 120, scroll: true,
      locale: "en-US", timezone_id: "America/Los_Angeles", load_deferred_before_frames: true,
      http_only: true, collect_assets: false, body_concurrency_per_tab: 1, ignored_target_url_prefixes: [],
      tab_jitter: 0, visual_stability: VisualStabilityMode.LAYOUT_ONLY, visual_stability_tolerance_bytes: 0,
    }),
    new ChromiumBackendOptions({ profile_dir, fresh_browser: true, user_agent: DEFAULT_USER_AGENT, stealth: true }),
  );
}

export async function verification_profile_dir(): Promise<string> {
  const tempRoot = process.env.TMPDIR ?? `${process.cwd()}/.work/tmp`;
  await fs.mkdir(tempRoot, { recursive: true });
  return `${tempRoot}/grab-verify-profile-${process.pid}-${crypto.randomUUID()}`;
}

export function load_source_pages(statePath: string, target: string | null): SourcePage[] {
  try { if (!fsSync.statSync(statePath).isFile()) throw new Error(); }
  catch { throw new VerifyError(`no state.db found at '${statePath}'`); }
  let database: DatabaseSync;
  try { database = new DatabaseSync(statePath, { readOnly: true }); }
  catch (error) { throw new VerifyError(`open ${statePath}: ${String(error)}`); }
  try {
    const normalized = target === null ? null : normalized_target_key(target);
    const rows = database.prepare(`SELECT m.key,m.url,m.local_path,a.fingerprint_json FROM capture_manifest m
      LEFT JOIN capture_attempts a ON a.id=(SELECT candidate.id FROM capture_attempts candidate
        WHERE candidate.kind='page' AND candidate.key=m.key AND candidate.outcome='success' AND candidate.fingerprint_json!='null'
        ORDER BY candidate.id DESC LIMIT 1)
      WHERE m.kind='page' AND m.status='visited' AND (? IS NULL OR m.key=? OR m.key=? OR m.local_path=? OR m.url=?)
      ORDER BY m.key`).all(normalized, normalized, target, target, target);
    return rows.map((row) => ({
      key: row_text(row, "key"), url: row_text(row, "url"), local_path: row_text(row, "local_path"),
      fingerprint: row.fingerprint_json === null ? null : fingerprint_from_json(String(row.fingerprint_json)),
    }));
  } catch (error) {
    throw new VerifyError(`prepare captured pages: ${String(error)}`);
  } finally { database.close(); }
}

async function record_replay_browser_session(audit: Seen, runId: number, pool: Pool): Promise<void> {
  let provenance: Awaited<ReturnType<Pool["provenance"]>>;
  try { provenance = await pool.provenance(); }
  catch { return; }
  let browserSessionId: number;
  try { browserSessionId = audit.recordVerificationBrowserSession(runId, provenance); }
  catch { return; }
  try { audit.setVerificationBrowserSession(runId, browserSessionId); }
  catch { }
}

export async function verify_pages(
  pool: Pool,
  origin: string,
  pages: readonly SourcePage[],
  runId: number,
  audit: Seen,
): Promise<VerificationReport> {
  const results: VerificationPage[] = [];
  for (const page of pages) {
    const result = page.fingerprint === null
      ? failed_verification(page, "source_fingerprint_missing", "no successful source fingerprint is available", null, [], [])
      : await replay_page(pool, origin, page, page.fingerprint);
    audit.recordVerificationPage(runId, page.key, page.url, result.local_path, result.status, result.failure_kind, result.failure_reason, verification_json(result));
    results.push(result);
  }
  const pages_passed = results.filter((page) => page.status === "passed").length;
  return { pages_checked: results.length, pages_passed, pages_failed: results.length - pages_passed, pages: results };
}

export async function replay_page(pool: Pool, origin: string, page: SourcePage, source: PageFingerprint): Promise<VerificationPage> {
  let target: string;
  try { target = replay_url(origin, page.local_path); }
  catch (error) { return failed_verification(page, "offline_load", String(error), source, [], []); }
  const policy = pool.default_render_policy();
  policy.collect_assets = false;
  policy.hooks = [...policy.hooks, new ScriptHook(NEUTRALIZE_REMOTE_NAVIGATION_HOOK_ID, HookPhase.AFTER_INITIAL_SETTLE,
    NEUTRALIZE_REMOTE_NAVIGATION_SOURCE, HookFailurePolicy.CONTINUE)];
  policy.network_access = new NetworkAccessPolicy(true, [origin], []);
  let render;
  try { render = await pool.render(target, policy); }
  catch (error) {
    const observations = error instanceof RenderError ? error.diagnostics.network_observations : [];
    const failed = failed_verification(page, "offline_load", error instanceof Error ? error.message : String(error), source,
      blocked_external_requests(observations), []);
    return { ...failed, replay: error instanceof RenderError ? error.diagnostics.fingerprint ?? null : null };
  }
  const observations = render.diagnostics.network_observations;
  const external = blocked_external_requests(observations);
  const local = local_resource_failures(origin, observations);
  const replay = render.diagnostics.fingerprint ?? null;
  if (replay === null) return failed_verification(page, "offline_load", "offline render did not return a page fingerprint", source, external, local);
  const failure = classify_replay(source, replay, external, local);
  return {
    key: page.key, local_path: page.local_path, status: failure.failure_kind === null ? "passed" : "failed",
    failure_kind: failure.failure_kind, failure_reason: failure.failure_reason,
    text_exact: source.visible_text_sha256 === replay.visible_text_sha256,
    text_similarity: simhash_similarity(source.visible_text_simhash, replay.visible_text_simhash),
    source, replay, external_requests: external, local_resource_failures: local,
  };
}

function failed_verification(
  page: SourcePage,
  failure_kind: VerificationFailureKind,
  reason: string,
  source: PageFingerprint | null,
  external: readonly string[],
  local: readonly string[],
): VerificationPage {
  return {
    key: page.key, local_path: page.local_path, status: "failed", failure_kind, failure_reason: reason,
    text_exact: null, text_similarity: null, source, replay: null, external_requests: external, local_resource_failures: local,
  };
}

function row_text(row: Record<string, SQLOutputValue>, key: string): string {
  const value = row[key];
  return typeof value === "string" || typeof value === "number" || typeof value === "bigint" ? String(value) : "";
}
