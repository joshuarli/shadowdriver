import * as fsSync from "node:fs";
import { is_system_error } from "./system_error.ts";
import * as fs from "node:fs/promises";
import { DatabaseSync, type SQLOutputValue } from "node:sqlite";
import {
  BrowserCommonOptions,
  BrowserOptions,
  ChromiumBackendOptions,
  chromium_startup_environment,
} from "shadowdriver";
import { auditCodec } from "./audit_codec.ts";
import { parse_config, HELP, UsageError, resolve_keep_browser_extensions } from "./cli.ts";
import type { Run } from "./cli.ts";
import { CoordinatorInterruptedError, run as run_crawl } from "./coordinator.ts";
import { check_with_options, type Violation } from "./check.ts";
import { status_command } from "./stats.ts";
import { key as url_key, parse_seed, UrlxError } from "./urlx.ts";
import { print_verification, verify } from "./verify.ts";

interface ManifestRow {
  readonly kind: string;
  readonly key: string;
  readonly status: string;
  readonly content_hash: string;
  readonly local_path: string;
}

interface FileRow {
  readonly size: number;
  readonly hash: string;
}

interface DiffCounts {
  readonly same: number;
  readonly added: number;
  readonly removed: number;
  readonly changed: number;
}

async function main(): Promise<void> {
  try {
    const result = parse_config();
    switch (result.kind) {
      case "help":
        console.log(HELP);
        return;
      case "run":
        await run_command(result);
        return;
      case "diff":
        await diff_command(result.root1, result.root2, result.check);
        return;
      case "check":
        await check_command(result.root, result.verbose, result.include_remote_links, result.visual_only);
        return;
      case "status":
        status_command(result.root, result.cpu);
        return;
      case "explain":
        explain_command(result.root, result.target);
        return;
      case "verify":
        const report = await verify(result.root, result.page);
        print_verification(report);
        if (report.pages_failed > 0) process.exitCode = 1;
        return;
    }
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    console.error(error instanceof UsageError ? `grab: ${message}` : message);
    process.exitCode = error instanceof CoordinatorInterruptedError
      ? error.signal === "SIGTERM" ? 143 : 130
      : 1;
  }
}

async function run_command(command: Run): Promise<void> {
  const { cfg, browser } = command;

  const seeds = command.seeds.map((seed) => seed.toString());
  const outputRoots = new Map<string, string>();
  for (const seed of seeds) {
    const root = `${cfg.out_dir.replace(/\/$/, "")}/${new URL(seed).hostname.toLowerCase()}`;
    const previous = outputRoots.get(root);
    if (previous !== undefined) throw new Error(`website seeds share output directory: ${previous} and ${seed}`);
    outputRoots.set(root, seed);
  }
  if (cfg.retry_failed) {
    if (!cfg.persist) throw new Error("--retry-failed requires persistent state");
    if (cfg.force) throw new Error("--retry-failed cannot be combined with --force");
    for (const root of outputRoots.keys()) {
      const statePath = `${root.replace(/\/$/, "")}/_grab/state.db`;
      try { if (!fsSync.statSync(statePath).isFile()) throw new Error(); }
      catch { throw new Error(`--retry-failed requires an existing state database at ${statePath}`); }
    }
  }
  if (cfg.update) {
    if (!cfg.persist) throw new Error("--update requires persistent state");
    const missing = [...outputRoots].flatMap(([root, seed]) => {
      const statePath = `${root.replace(/\/$/, "")}/_grab/state.db`;
      try {
        if (fsSync.statSync(statePath).isFile()) return [];
      } catch (error) {
        if (!(is_system_error(error, "ENOENT"))) throw error;
      }
      return [`${seed} (${statePath})`];
    });
    if (missing.length > 0) {
      throw new Error(`--update requires an existing state database for every website:\n  ${missing.join("\n  ")}`);
    }
  }
  await fs.mkdir(cfg.out_dir, { recursive: true });
  if (cfg.force) {
    for (const root of outputRoots.keys()) await fs.rm(root, { recursive: true }).catch((error) => {
      if (!(is_system_error(error, "ENOENT"))) throw error;
    });
  }

  const startupOptions: Parameters<typeof chromium_startup_environment>[0] = {};
  if (browser.profile_root !== null) startupOptions.profile_root = browser.profile_root;
  if (browser.binary !== null) startupOptions.binary = browser.binary;
  if (browser.control_url === null) {
    startupOptions.headless = cfg.headless;
    startupOptions.http_only = cfg.http_only;
    startupOptions.ublock = browser.ublock;
  startupOptions.keep_browser_extensions = resolve_keep_browser_extensions(browser);
    startupOptions.extensions = browser.extensions;
  }
  const startupEnvironment = browser.control_url === null
    ? await chromium_startup_environment(startupOptions)
    : undefined;
  const common = new BrowserCommonOptions({
    headless: cfg.headless,
    workers: cfg.browser_pages,
    settle: cfg.settle / 1000,
    render_timeout: cfg.render_timeout / 1000,
    scroll: cfg.scroll,
    locale: cfg.browser_locale,
    timezone_id: cfg.browser_timezone,
    load_deferred_before_frames: cfg.offline_reveal,
    http_only: cfg.http_only,
    collect_assets: !cfg.no_cdp_assets,
    ignored_target_url_prefixes: cfg.ignored_target_url_prefixes,
  });
  const backend = new ChromiumBackendOptions({
    binary: browser.binary ?? "",
    control_url: browser.control_url ?? undefined,
    stealth: browser.stealth,
    user_agent: cfg.user_agent,
    extensions: browser.extensions,
    startup_environment: startupEnvironment,
  });
  const browserOptions = new BrowserOptions(common, backend);
  const crawl = {
    out_dir: cfg.out_dir,
    workers: cfg.workers,
    asset_workers: cfg.asset_workers,
    browser_pages: cfg.browser_pages,
    max_pages: cfg.max_pages,
    max_depth: cfg.max_depth,
    max_asset_bytes: cfg.max_asset_bytes,
    min_asset_bytes: cfg.min_asset_bytes,
    timeout: cfg.timeout,
    user_agent: cfg.user_agent,
    asset_same_domain: cfg.asset_same_domain,
    ban_threshold: cfg.ban_threshold,
    subdomains: cfg.subdomains,
    scope_prefix: cfg.scope_prefix,
    exclude_paths: cfg.exclude_paths,
    crawl_up: cfg.crawl_up,
    crawl_down: cfg.crawl_down,
    crawl_same: cfg.crawl_same,
    sort_query: cfg.sort_query,
    strip_www: cfg.strip_www,
    reserved: cfg.reserved,
    accept_asset_exts: cfg.accept_asset_exts,
    keep_noscript: cfg.keep_noscript,
    offline_reveal: cfg.offline_reveal,
    single: cfg.single,
    follow_sitemap: cfg.follow_sitemap,
    respect_robots: cfg.respect_robots,
    persist: cfg.persist,
    traversal: cfg.traversal,
    http_only: cfg.http_only,
    retry_failed: cfg.retry_failed,
    max_attempts: cfg.max_attempts,
    update: cfg.update,
    full_update: cfg.full_update,
    max_runtime: cfg.max_runtime,
    ...(browser.debug_trace_dir === null ? {} : { debug_trace_dir: browser.debug_trace_dir }),
  };
  const coordinatorOptions = {
    seeds,
    crawl,
    browser: browserOptions,
    quiet: command.quiet,
    logLevel: cfg.log_level,
    resume: cfg.resume,
    refresh: cfg.refresh,
  };
  if (cfg.cookies !== null) {
    const results = await run_crawl({ ...coordinatorOptions, cookiesFile: cfg.cookies });
    print_results(results);
    return;
  }
  const results = await run_crawl(coordinatorOptions);
  print_results(results);
}

function print_results(results: Awaited<ReturnType<typeof run_crawl>>): void {
  for (const result of results) {
    console.log(`${result.seed}: ${result.pages} pages, ${result.assets} assets, ${result.failures.length} failures (${result.outDir})`);
    console.log(
      `Finalization: ${result.finalization.images_converted} images converted, ${result.finalization.images_skipped} skipped; ` +
        `${result.finalization.integrity_clean ? "integrity clean" : "integrity findings"} (${result.finalization.report_path || result.finalization.infrastructure_error || "no report"})`,
    );
    for (const failure of result.failures) console.error(failure);
  }
}

async function check_command(root: string, verbose: boolean, includeRemote: boolean, visualOnly: boolean): Promise<void> {
  const report = await check_with_options(root, auditCodec, includeRemote, visualOnly);
  const { broken, remote_resources, external_navigation } = report.inventory;
  console.log(
    `Check${visualOnly ? " (visual only)" : ""}: ${report.files_checked} files checked, ` +
      `${broken.length} broken local ${count_label(broken.length, "reference", "references")}, ` +
      `${remote_resources.length} remote resource ${count_label(remote_resources.length, "dependency", "dependencies")}, ` +
      `${external_navigation.length} remote navigation ${count_label(external_navigation.length, "link", "links")}`,
  );
  if (verbose) {
    print_violations("Broken local references", broken);
    print_violations("Remote resource dependencies", remote_resources);
    print_violations("Remote navigation links", external_navigation);
  }
  if (broken.length + remote_resources.length + external_navigation.length > 0) process.exitCode = 1;
}

function count_label(count: number, singular: string, plural: string): string {
  return count === 1 ? singular : plural;
}

function print_violations(title: string, violations: readonly Violation[]): void {
  if (violations.length === 0) return;
  console.log(`${title}:`);
  for (const violation of violations) {
    console.log(`  ${violation.containing_file}: ${violation.raw_reference} (${violation.reason})`);
  }
}

function explain_command(root: string, target: string): void {
  const database = open_state(root);
  try {
    print_explain(load_explanation(database, target));
  } finally {
    database.close();
  }
}

interface ExplainReport {
  target: string;
  canonical_key: string;
  manifest: Record<string, SQLOutputValue> | undefined;
  attempts: Record<string, SQLOutputValue>[];
  discoveries: Record<string, SQLOutputValue>[];
  platform_detections: Record<string, SQLOutputValue>[];
}

function load_explanation(database: DatabaseSync, target: string): ExplainReport {
  let canonicalKey = target;
  try { canonicalKey = url_key(parse_seed(target, true, true, false)); }
  catch (error) { if (!(error instanceof UrlxError)) throw error; }
  let manifest: Record<string, SQLOutputValue> | undefined;
  try {
    manifest = database.prepare(`SELECT key,kind,status,final_url,local_path,latest_attempt_id,failure_kind,failure_reason
      FROM capture_manifest WHERE key=? OR key=? OR local_path=? OR url=?
      ORDER BY CASE WHEN key=? THEN 0 WHEN local_path=? THEN 1 ELSE 2 END,kind LIMIT 1`)
      .get(canonicalKey, target, target, target, canonicalKey, target);
  } catch { manifest = undefined; }
  if (manifest !== undefined && manifest.key !== null) canonicalKey = text_value(manifest, "key");
  let attempts: Record<string, SQLOutputValue>[];
  try {
    attempts = database.prepare(`SELECT a.id,a.run_id,a.attempt_index,a.outcome,b.generation,a.capture_policy_hash,
      a.site_policy_hash,a.policy_contributors_json,a.failure_kind,a.failure_reason,a.classifier_id,
      a.classification_decision,a.readiness_termination,a.started_at,a.finished_at
      FROM capture_attempts a LEFT JOIN browser_sessions b ON b.id=a.browser_session_id
      WHERE a.key=? ORDER BY a.run_id,a.attempt_index`).all(canonicalKey);
  } catch (error) {
    throw new Error(`query attempts: ${error instanceof Error ? error.message : String(error)}`);
  }
  const discoveries = database.prepare(`SELECT kind,accepted,reason,source_url,discovery_source,occurrences,first_seen_at,last_seen_at
    FROM discovery_events WHERE canonical_key=? ORDER BY accepted,kind,reason,source_url`).all(canonicalKey);
  const platformDetections = database.prepare(`SELECT platform,detector_id,evidence,seed_recaptured
    FROM platform_detections WHERE page_key=? ORDER BY platform,detector_id`).all(canonicalKey);
  return { target, canonical_key: canonicalKey, manifest, attempts, discoveries, platform_detections: platformDetections };
}

function print_explain(report: ExplainReport): void {
  console.log(`Explain: ${report.target}`);
  console.log(`Canonical key: ${report.canonical_key}`);
  const manifest = report.manifest;
  if (manifest === undefined) console.log("Current state: no manifest row");
  else {
    const latest = manifest.latest_attempt_id === null ? "" : ` (latest attempt ${String(manifest.latest_attempt_id)})`;
    console.log(`Current state: ${text_value(manifest, "kind")} ${text_value(manifest, "status")}${latest}`);
    const finalUrl = text_value(manifest, "final_url");
    const localPath = text_value(manifest, "local_path");
    if (finalUrl !== "") console.log(`Final URL: ${finalUrl}`);
    if (localPath !== "") console.log(`Local path: ${localPath}`);
    const failureKind = text_value(manifest, "failure_kind");
    if (failureKind !== "") console.log(`Current failure: ${failureKind}${explain_suffix(text_value(manifest, "failure_reason"))}`);
  }
  if (report.attempts.length === 0) console.log("Attempts: none");
  else {
    console.log("Attempts:");
    for (const attempt of report.attempts) {
      const browser = attempt.generation === null ? "" : `, browser generation ${String(attempt.generation)}`;
      console.log(`  run ${text_value(attempt, "run_id")} attempt ${text_value(attempt, "attempt_index")}: ${text_value(attempt, "outcome")}${browser}`);
      console.log(`    started: ${text_value(attempt, "started_at")}`);
      if (attempt.finished_at !== null) console.log(`    finished: ${text_value(attempt, "finished_at")}`);
      for (const [column, label] of [["capture_policy_hash", "capture policy"], ["site_policy_hash", "site policy"]] as const) {
        const value = text_value(attempt, column);
        if (value !== "") console.log(`    ${label}: ${value}`);
      }
      const contributors = text_value(attempt, "policy_contributors_json");
      if (contributors !== "" && contributors !== "[]") console.log(`    policy contributors: ${contributors}`);
      const readiness = text_value(attempt, "readiness_termination");
      if (readiness !== "") console.log(`    readiness: ${readiness}`);
      const failureKind = text_value(attempt, "failure_kind");
      if (failureKind !== "") console.log(`    failure: ${failureKind}${explain_suffix(text_value(attempt, "failure_reason"))}`);
      const classifier = text_value(attempt, "classifier_id");
      if (classifier !== "") console.log(`    classification: ${text_value(attempt, "classification_decision")} (${classifier})`);
    }
  }
  if (report.discoveries.length === 0) console.log("Discovery decisions: none recorded");
  else {
    console.log("Discovery decisions:");
    for (const discovery of report.discoveries) {
      const accepted = Number(discovery.accepted) !== 0;
      const occurrences = Number(discovery.occurrences ?? 0);
      console.log(`  ${text_value(discovery, "kind")} ${accepted ? "accepted" : "rejected"} (${text_value(discovery, "reason")}, ${occurrences} occurrence${occurrences === 1 ? "" : "s"})`);
      const sourceUrl = text_value(discovery, "source_url");
      const source = text_value(discovery, "discovery_source");
      if (sourceUrl !== "" || source !== "") console.log(`    from ${sourceUrl || "-"} via ${source || "-"}`);
      console.log(`    first seen: ${text_value(discovery, "first_seen_at")}; last seen: ${text_value(discovery, "last_seen_at")}`);
    }
  }
  if (report.platform_detections.length > 0) {
    console.log("Platform detection:");
    for (const detection of report.platform_detections) {
      const recaptured = Number(detection.seed_recaptured ?? 0) !== 0 ? "; seed recaptured" : "";
      console.log(`  ${text_value(detection, "platform")} via ${text_value(detection, "detector_id")} (${text_value(detection, "evidence")})${recaptured}`);
    }
  }
}

function explain_suffix(reason: string): string {
  return reason === "" ? "" : `: ${reason}`;
}

async function diff_command(root1: string, root2: string, check: boolean): Promise<void> {
  const leftManifest = load_manifest(root1);
  const rightManifest = load_manifest(root2);
  const leftFiles = await collect_visible_files(root1);
  const rightFiles = await collect_visible_files(root2);
  const pageCounts = compare_rows(leftManifest, rightManifest, "page");
  const assetCounts = compare_asset_rows(leftManifest, rightManifest, leftFiles, rightFiles);
  const fileCounts = compare_files(leftFiles, rightFiles);
  const pageChanges = compare_page_keys(leftManifest, rightManifest);
  console.log(`Pages: ${format_counts(pageCounts)}`);
  console.log(`Assets: ${format_counts(assetCounts)}`);
  console.log(`Files: ${format_counts(fileCounts)}`);
  print_diff_keys("Changed pages", pageChanges.changed);
  print_diff_keys("New pages", pageChanges.added);
  print_diff_keys("Gone pages", pageChanges.removed);
  if (check && [pageCounts, assetCounts, fileCounts].some(has_differences)) {
    process.exitCode = 1;
  }
}

function compare_page_keys(
  left: ReadonlyMap<string, ManifestRow>,
  right: ReadonlyMap<string, ManifestRow>,
): { changed: string[]; added: string[]; removed: string[] } {
  const leftPages = new Map([...left].filter(([, row]) => row.kind === "page"));
  const rightPages = new Map([...right].filter(([, row]) => row.kind === "page"));
  const changed: string[] = [];
  const added: string[] = [];
  const removed: string[] = [];
  for (const key of new Set([...leftPages.keys(), ...rightPages.keys()])) {
    const before = leftPages.get(key);
    const after = rightPages.get(key);
    if (before === undefined) added.push(after!.key);
    else if (after === undefined) removed.push(before.key);
    else if (is_success(before) !== is_success(after) ||
      (is_success(before) && is_success(after) && (before.content_hash === "" || before.content_hash !== after.content_hash))) {
      changed.push(after.key);
    }
  }
  return { changed: changed.sort(), added: added.sort(), removed: removed.sort() };
}

function print_diff_keys(label: string, keys: readonly string[]): void {
  console.log(`${label} (${keys.length}):`);
  if (keys.length === 0) console.log("  (none)");
  else for (const key of keys) console.log(`  ${key}`);
}

function load_manifest(root: string): Map<string, ManifestRow> {
  const database = open_state(root);
  try {
    const rows = database.prepare("SELECT kind,key,status,content_hash,local_path FROM capture_manifest").all();
    return new Map(rows.map((row) => {
      const value: ManifestRow = {
        kind: text_value(row, "kind"),
        key: text_value(row, "key"),
        status: text_value(row, "status"),
        content_hash: text_value(row, "content_hash"),
        local_path: text_value(row, "local_path"),
      };
      return [`${value.kind}\0${value.key}`, value];
    }));
  } finally {
    database.close();
  }
}

function compare_rows(left: ReadonlyMap<string, ManifestRow>, right: ReadonlyMap<string, ManifestRow>, kind: string): DiffCounts {
  const counts = { same: 0, added: 0, removed: 0, changed: 0 };
  const keys = new Set([...left.keys(), ...right.keys()]);
  for (const key of keys) {
    const a = left.get(key);
    const b = right.get(key);
    if ((a?.kind ?? b?.kind) !== kind) continue;
    if (a === undefined) counts.added += 1;
    else if (b === undefined) counts.removed += 1;
    else if (is_success(a) && is_success(b) && a.content_hash !== "" && a.content_hash === b.content_hash) counts.same += 1;
    else if (!is_success(a) && !is_success(b)) counts.same += 1;
    else counts.changed += 1;
  }
  return counts;
}

function compare_asset_rows(
  left: ReadonlyMap<string, ManifestRow>,
  right: ReadonlyMap<string, ManifestRow>,
  leftFiles: ReadonlyMap<string, FileRow>,
  rightFiles: ReadonlyMap<string, FileRow>,
): DiffCounts {
  const counts = { same: 0, added: 0, removed: 0, changed: 0 };
  const keys = new Set([...left.keys(), ...right.keys()]);
  for (const key of keys) {
    const a = left.get(key);
    const b = right.get(key);
    if ((a?.kind ?? b?.kind) !== "asset") continue;
    if (a === undefined) counts.added += 1;
    else if (b === undefined) counts.removed += 1;
    else if (!is_success(a) && !is_success(b)) counts.same += 1;
    else if (!is_success(a) || !is_success(b)) counts.changed += 1;
    else {
      const leftFile = leftFiles.get(a.local_path);
      const rightFile = rightFiles.get(b.local_path);
      if (leftFile === undefined || rightFile === undefined) {
        if (leftFile === undefined && rightFile === undefined && a.content_hash === b.content_hash) counts.same += 1;
        else counts.changed += 1;
      } else if (leftFile.size === rightFile.size && leftFile.hash === rightFile.hash) counts.same += 1;
      else counts.changed += 1;
    }
  }
  return counts;
}

function is_success(row: ManifestRow): boolean {
  return row.kind === "page" ? row.status === "visited" : row.kind === "asset" && row.status === "done";
}

async function collect_visible_files(root: string): Promise<Map<string, FileRow>> {
  const files = new Map<string, FileRow>();
  const internalFiles = new Set([
    "_grab/state.db",
    "_grab/state.db-wal",
    "_grab/state.db-shm",
    "_grab/state.db-journal",
    "_grab/diagnostics/integrity.json",
  ]);
  const visit = async (directory: string, prefix: string): Promise<void> => {
    for (const entry of await fs.readdir(directory, { withFileTypes: true })) {
      const relative = prefix === "" ? entry.name : `${prefix}/${entry.name}`;
      if (entry.isSymbolicLink()) continue;
      const path = `${directory}/${entry.name}`;
      if (entry.isDirectory()) await visit(path, relative);
      else if (entry.isFile()) {
        if (internalFiles.has(relative) || relative.startsWith("_grab/logs/")) continue;
        const bytes = await fs.readFile(path);
        const digest = await crypto.subtle.digest("SHA-256", new Uint8Array(bytes));
        files.set(relative, { size: bytes.byteLength, hash: hex(new Uint8Array(digest)) });
      }
    }
  };
  await visit(root, "");
  return files;
}

function compare_files(left: ReadonlyMap<string, FileRow>, right: ReadonlyMap<string, FileRow>): DiffCounts {
  const counts = { same: 0, added: 0, removed: 0, changed: 0 };
  const paths = new Set([...left.keys(), ...right.keys()]);
  for (const path of paths) {
    const a = left.get(path);
    const b = right.get(path);
    if (a === undefined) counts.added += 1;
    else if (b === undefined) counts.removed += 1;
    else if (a.size === b.size && a.hash === b.hash) counts.same += 1;
    else counts.changed += 1;
  }
  return counts;
}

function format_counts(counts: DiffCounts): string {
  return `same ${counts.same}, added ${counts.added}, removed ${counts.removed}, changed ${counts.changed}`;
}

function has_differences(counts: DiffCounts): boolean {
  return counts.added > 0 || counts.removed > 0 || counts.changed > 0;
}

function open_state(root: string): DatabaseSync {
  const path = `${root.replace(/\/$/, "")}/_grab/state.db`;
  try {
    if (!fsSync.statSync(path).isFile()) throw new Error(`${root}: no state.db found at '${path}'`);
  } catch (error) {
    if (error instanceof Error && !(is_system_error(error, "ENOENT"))) throw error;
    throw new Error(`${root}: no state.db found at '${path}'`);
  }
  try {
    return new DatabaseSync(path, { readOnly: true });
  } catch (error) {
    throw new Error(`${root}: failed to open state.db: ${String(error)}`);
  }
}

function text_value(row: Record<string, SQLOutputValue>, key: string): string {
  const value = row[key];
  return typeof value === "string" || typeof value === "number" || typeof value === "bigint" ? String(value) : "";
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

if (import.meta.main) await main();
