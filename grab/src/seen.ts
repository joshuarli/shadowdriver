import * as fsSync from "node:fs";
import { is_system_error } from "./system_error.ts";
import { DatabaseSync, type SQLOutputValue } from "node:sqlite";
import { BrowserIdentityMode, type BrowserProvenance } from "shadowdriver";
import type { Progress } from "./stats.ts";

export const SCHEMA_VERSION = 2;
export const seen_file_system = { removeSync: fsSync.rmSync };
export const MAX_DISCOVERY_EVIDENCE_BYTES = 2048;
export const MAX_ATTEMPT_DIAGNOSTIC_BYTES = 256 * 1024;

const IDENTITY_MODE_DEFAULT = BrowserIdentityMode.EMULATED;
const IDENTITY_MODE_CHECK = `CHECK(identity_mode IN ('${BrowserIdentityMode.EMULATED}','${BrowserIdentityMode.BROWSER_NATIVE}'))`;
const SQLITE_BUSY_TIMEOUT_MS = 5000;

export type PageStatus = "seen" | "visited" | "failed" | "not_found" | "skipped" | "retry";
export type AssetStatus = "seen" | "done" | "failed" | "retry";
export type ResourceKind = "page" | "asset";
export type SqlScalar = string | number | bigint | null | Uint8Array;
export type VerificationPageStatus = "passed" | "failed" | "skipped";
export type VerificationFailureKind =
  | "source_fingerprint_missing"
  | "offline_load"
  | "external_request"
  | "local_resource"
  | "visible_content_loss";

export interface PageOffer {
  key: string;
  url: string;
  depth: number;
  referer: string;
  discoverySource: string;
}
export interface PageResumeEntry { url: string; depth: number; referer: string }
export interface AssetResumeEntry { url: string; referer: string }
export interface LoadResult {
  stateFound: boolean;
  visitedCount: number;
  unseen: PageResumeEntry[];
  assetsUnseen: AssetResumeEntry[];
}
export interface ResourceMeta {
  localPath: string;
  contentType: string;
  contentLength: number | null;
  contentHash: string;
  etag?: string;
  lastModified?: string;
  httpStatus?: number | null;
}
export interface CapturedResource {
  kind: ResourceKind;
  key: string;
  localPath: string;
  contentType: string;
}
export interface AssetAttemptEvidence {
  status: string;
  finalUrl: string;
  contentType: string;
  contentLength: number | null;
  contentHash: string;
  httpStatus: number | null;
  failureKind: string;
  failureReason: string;
}
export interface CaptureAttemptDetails {
  readonly readinessTermination?: string;
  readonly readinessJson?: string;
  readonly stageTimingsJson?: string;
  readonly hookResultsJson?: string;
  readonly fingerprintJson?: string;
  readonly networkObservationsTruncated?: boolean;
  readonly classifierId?: string;
  readonly classificationDecision?: string;
}
export interface CrawlRunProvenance {
  packageVersion?: string;
  configHash?: string;
  configSnapshot?: string;
  seedOrigin?: string;
}
export type RunProgress = Pick<Progress, "pages" | "assets" | "page_errors" | "asset_errors" | "skipped">;
export interface DiscoveryDecision {
  kind: ResourceKind;
  key: string;
  url: string;
  depth: number | null;
  source: string;
  sourceUrl: string;
  accepted: boolean;
  reason: string;
}

export class SeenError extends Error {
  override name = "SeenError";
}

const CORE_SCHEMA = `
PRAGMA journal_mode=WAL;
PRAGMA synchronous=NORMAL;
PRAGMA busy_timeout=${SQLITE_BUSY_TIMEOUT_MS};
PRAGMA user_version=${SCHEMA_VERSION};
CREATE TABLE IF NOT EXISTS pages (
 key TEXT PRIMARY KEY, url TEXT NOT NULL DEFAULT '',
 status TEXT NOT NULL CHECK(status IN ('seen','visited','failed','not_found','skipped','retry')),
 attempts INTEGER NOT NULL DEFAULT 0, depth INTEGER NOT NULL DEFAULT 0,
 referer TEXT NOT NULL DEFAULT '', discovery_source TEXT NOT NULL DEFAULT '',
 local_path TEXT NOT NULL DEFAULT '', final_url TEXT NOT NULL DEFAULT '',
 content_type TEXT NOT NULL DEFAULT '', content_length INTEGER,
 etag TEXT NOT NULL DEFAULT '', last_modified TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS assets (
 key TEXT PRIMARY KEY, url TEXT NOT NULL DEFAULT '', referer TEXT NOT NULL DEFAULT '',
 discovery_source TEXT NOT NULL DEFAULT '',
 status TEXT NOT NULL CHECK(status IN ('seen','done','failed','retry')),
 attempts INTEGER NOT NULL DEFAULT 0, local_path TEXT NOT NULL DEFAULT '',
 content_type TEXT NOT NULL DEFAULT '', content_length INTEGER,
 etag TEXT NOT NULL DEFAULT '', last_modified TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS capture_manifest (
 kind TEXT NOT NULL CHECK(kind IN ('page','asset')), key TEXT NOT NULL,
 url TEXT NOT NULL DEFAULT '', final_url TEXT NOT NULL DEFAULT '', local_path TEXT NOT NULL DEFAULT '',
 status TEXT NOT NULL, referer TEXT NOT NULL DEFAULT '', discovery_source TEXT NOT NULL DEFAULT '',
 depth INTEGER, attempts INTEGER NOT NULL DEFAULT 0, content_type TEXT NOT NULL DEFAULT '',
 content_length INTEGER, content_hash TEXT NOT NULL DEFAULT '', etag TEXT NOT NULL DEFAULT '',
 last_modified TEXT NOT NULL DEFAULT '', http_status INTEGER, render_backend TEXT NOT NULL DEFAULT '',
 failure_kind TEXT NOT NULL DEFAULT '', failure_reason TEXT NOT NULL DEFAULT '',
 readiness_termination TEXT NOT NULL DEFAULT '', readiness_json TEXT NOT NULL DEFAULT '',
 latest_attempt_id INTEGER, fetched_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 link_set_hash TEXT NOT NULL DEFAULT '', PRIMARY KEY(kind,key)
);
CREATE INDEX IF NOT EXISTS capture_manifest_status_idx ON capture_manifest(status,kind);
CREATE INDEX IF NOT EXISTS capture_manifest_local_path_idx ON capture_manifest(local_path);
CREATE INDEX IF NOT EXISTS capture_manifest_referer_idx ON capture_manifest(referer);
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS crawl_runs (
 id INTEGER PRIMARY KEY AUTOINCREMENT, started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 finished_at TEXT, status TEXT NOT NULL DEFAULT 'running' CHECK(status IN ('running','completed','interrupted')),
 mode TEXT NOT NULL DEFAULT 'crawl', max_attempts INTEGER NOT NULL DEFAULT 0,
 pages INTEGER NOT NULL DEFAULT 0, assets INTEGER NOT NULL DEFAULT 0,
 page_errors INTEGER NOT NULL DEFAULT 0, asset_errors INTEGER NOT NULL DEFAULT 0,
 skipped INTEGER NOT NULL DEFAULT 0, package_version TEXT NOT NULL DEFAULT '',
 config_hash TEXT NOT NULL DEFAULT '', config_snapshot TEXT NOT NULL DEFAULT '',
 seed_origin TEXT NOT NULL DEFAULT '', termination_reason TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS crawl_runs_started_idx ON crawl_runs(started_at);
`;

const EVIDENCE_SCHEMA = `
CREATE TABLE IF NOT EXISTS browser_sessions (
 id INTEGER PRIMARY KEY AUTOINCREMENT, run_id INTEGER, verification_run_id INTEGER,
 generation INTEGER NOT NULL, product TEXT NOT NULL DEFAULT '', revision TEXT NOT NULL DEFAULT '',
 protocol_version TEXT NOT NULL DEFAULT '', user_agent TEXT NOT NULL DEFAULT '', js_version TEXT NOT NULL DEFAULT '',
 headless INTEGER NOT NULL DEFAULT 0, identity_mode TEXT NOT NULL DEFAULT '${IDENTITY_MODE_DEFAULT}' ${IDENTITY_MODE_CHECK},
 viewport_width INTEGER NOT NULL DEFAULT 0, viewport_height INTEGER NOT NULL DEFAULT 0,
 locale TEXT NOT NULL DEFAULT '', timezone TEXT NOT NULL DEFAULT '', launch_policy_hash TEXT NOT NULL DEFAULT '',
 capture_build_hash TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 CHECK((run_id IS NOT NULL AND verification_run_id IS NULL) OR (run_id IS NULL AND verification_run_id IS NOT NULL)),
 UNIQUE(run_id,generation), UNIQUE(verification_run_id,generation)
);
CREATE TABLE IF NOT EXISTS browser_extensions (
 id INTEGER PRIMARY KEY AUTOINCREMENT, browser_session_id INTEGER NOT NULL, extension_key TEXT NOT NULL,
 manifest_version INTEGER NOT NULL DEFAULT 0, name TEXT NOT NULL DEFAULT '', version TEXT NOT NULL DEFAULT '',
 content_hash TEXT NOT NULL DEFAULT '', enabled INTEGER NOT NULL DEFAULT 1, UNIQUE(browser_session_id,extension_key)
);
CREATE TABLE IF NOT EXISTS browser_observed_extension_ids (
 browser_session_id INTEGER NOT NULL, extension_id TEXT NOT NULL, UNIQUE(browser_session_id,extension_id)
);
CREATE TABLE IF NOT EXISTS browser_capture_components (
 id INTEGER PRIMARY KEY AUTOINCREMENT, browser_session_id INTEGER NOT NULL, component_name TEXT NOT NULL,
 component_version TEXT NOT NULL DEFAULT '', component_hash TEXT NOT NULL DEFAULT '', UNIQUE(browser_session_id,component_name)
);
CREATE TABLE IF NOT EXISTS capture_attempts (
 id INTEGER PRIMARY KEY AUTOINCREMENT, run_id INTEGER NOT NULL,
 kind TEXT NOT NULL CHECK(kind IN ('page','asset')), key TEXT NOT NULL, url TEXT NOT NULL DEFAULT '',
 attempt_index INTEGER NOT NULL, started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 finished_at TEXT, browser_session_id INTEGER, capture_policy_hash TEXT NOT NULL DEFAULT '',
 site_policy_hash TEXT NOT NULL DEFAULT '', policy_contributors_json TEXT NOT NULL DEFAULT '', outcome TEXT NOT NULL DEFAULT '',
 final_url TEXT NOT NULL DEFAULT '', http_status INTEGER, content_type TEXT NOT NULL DEFAULT '', content_length INTEGER,
 content_hash TEXT NOT NULL DEFAULT '', failure_kind TEXT NOT NULL DEFAULT '', failure_reason TEXT NOT NULL DEFAULT '',
 readiness_termination TEXT NOT NULL DEFAULT '', readiness_json TEXT NOT NULL DEFAULT '', stage_timings_json TEXT NOT NULL DEFAULT '',
 hook_results_json TEXT NOT NULL DEFAULT '', fingerprint_json TEXT NOT NULL DEFAULT '',
 network_observations_truncated INTEGER NOT NULL DEFAULT 0, classifier_id TEXT NOT NULL DEFAULT '',
 classification_decision TEXT NOT NULL DEFAULT '', UNIQUE(run_id,kind,key,attempt_index)
);
CREATE INDEX IF NOT EXISTS capture_attempts_current_idx ON capture_attempts(run_id,kind,key,attempt_index);
CREATE TABLE IF NOT EXISTS discovery_events (
 run_id INTEGER NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('page','asset')), raw_url TEXT NOT NULL,
 canonical_key TEXT NOT NULL DEFAULT '', source_url TEXT NOT NULL DEFAULT '', discovery_source TEXT NOT NULL DEFAULT '',
 accepted INTEGER NOT NULL, reason TEXT NOT NULL DEFAULT '', policy_id TEXT NOT NULL DEFAULT '', occurrences INTEGER NOT NULL DEFAULT 1,
 first_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 last_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 PRIMARY KEY(run_id,kind,canonical_key,accepted,reason,policy_id)
);
CREATE INDEX IF NOT EXISTS discovery_events_key_idx ON discovery_events(canonical_key);
CREATE TABLE IF NOT EXISTS platform_detections (
 run_id INTEGER NOT NULL,page_key TEXT NOT NULL,host TEXT NOT NULL DEFAULT '',platform TEXT NOT NULL,detector_id TEXT NOT NULL,
 evidence TEXT NOT NULL DEFAULT '',seed_recaptured INTEGER NOT NULL DEFAULT 0,
 detected_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 PRIMARY KEY(run_id,page_key,platform,detector_id)
);
CREATE INDEX IF NOT EXISTS platform_detections_run_idx ON platform_detections(run_id,host);
CREATE TABLE IF NOT EXISTS verification_runs (
 id INTEGER PRIMARY KEY AUTOINCREMENT, started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 finished_at TEXT,status TEXT NOT NULL DEFAULT 'running' CHECK(status IN ('running','completed','failed')),
 browser_session_id INTEGER,verifier_version TEXT NOT NULL DEFAULT '',pages_checked INTEGER NOT NULL DEFAULT 0,
 pages_passed INTEGER NOT NULL DEFAULT 0,pages_failed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS verification_pages (
 id INTEGER PRIMARY KEY AUTOINCREMENT,verification_run_id INTEGER NOT NULL,page_key TEXT NOT NULL DEFAULT '',
 url TEXT NOT NULL DEFAULT '',local_path TEXT NOT NULL DEFAULT '',status TEXT NOT NULL DEFAULT '',
 failure_kind TEXT NOT NULL DEFAULT '',failure_reason TEXT NOT NULL DEFAULT '',diagnostics_json TEXT NOT NULL DEFAULT '',
 verified_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 UNIQUE(verification_run_id,page_key)
);
CREATE INDEX IF NOT EXISTS verification_pages_status_idx ON verification_pages(verification_run_id,status);
`;

function initialize(db: DatabaseSync): void {
  db.exec(CORE_SCHEMA);
  db.exec(EVIDENCE_SCHEMA);
}

function migrateSchema(db: DatabaseSync): number {
  db.exec(`PRAGMA busy_timeout=${SQLITE_BUSY_TIMEOUT_MS}`);
  db.exec("BEGIN IMMEDIATE");
  try {
    const version = userVersion(db);
    if (version === 1) {
      db.exec(`ALTER TABLE browser_sessions ADD COLUMN identity_mode TEXT NOT NULL DEFAULT '${IDENTITY_MODE_DEFAULT}' ${IDENTITY_MODE_CHECK}`);
      db.exec(`PRAGMA user_version=${SCHEMA_VERSION}`);
    } else if (version !== SCHEMA_VERSION) {
      throw new SeenError(`unsupported state schema version ${version} during migration`);
    }
    db.exec("COMMIT");
    return SCHEMA_VERSION;
  } catch (error) {
    try { db.exec("ROLLBACK"); }
    catch (rollbackError) { throw new AggregateError([error, rollbackError], "browser provenance migration rollback failed"); }
    throw new SeenError(`migrate state schema 1 to ${SCHEMA_VERSION}: ${errorText(error)}`);
  }
}
/** Repair completions written by older runs that committed scheduler state before manifest state. */
function recoverMissingCompletionManifest(db: DatabaseSync): void {
  db.exec("BEGIN");
  try {
    db.exec(`INSERT OR IGNORE INTO capture_manifest(kind,key,url,final_url,local_path,status,referer,discovery_source,depth,attempts,
      content_type,content_length,content_hash,etag,last_modified,http_status,render_backend,failure_kind,failure_reason)
      SELECT 'page',p.key,COALESCE(NULLIF(p.url,''),p.key),p.final_url,p.local_path,p.status,p.referer,p.discovery_source,p.depth,p.attempts,
        p.content_type,p.content_length,'',p.etag,p.last_modified,200,'browser','',''
      FROM pages AS p WHERE p.status='visited' AND NOT EXISTS (
        SELECT 1 FROM capture_manifest AS m WHERE m.kind='page' AND m.key=p.key
      )`);
    db.exec(`INSERT OR IGNORE INTO capture_manifest(kind,key,url,final_url,local_path,status,referer,discovery_source,depth,attempts,
      content_type,content_length,content_hash,etag,last_modified,http_status,render_backend,failure_kind,failure_reason)
      SELECT 'asset',a.key,COALESCE(NULLIF(a.url,''),a.key),COALESCE(NULLIF(a.url,''),a.key),a.local_path,a.status,a.referer,a.discovery_source,NULL,a.attempts,
        a.content_type,a.content_length,'',a.etag,a.last_modified,NULL,'','',''
      FROM assets AS a WHERE a.status='done' AND NOT EXISTS (
        SELECT 1 FROM capture_manifest AS m WHERE m.kind='asset' AND m.key=a.key
      )`);
    db.exec("COMMIT");
  } catch (error) {
    try { db.exec("ROLLBACK"); }
    catch (rollbackError) { throw new AggregateError([error, rollbackError], "crawl state recovery rollback failed"); }
    throw new SeenError(`recover completed resources: ${errorText(error)}`);
  }
}
function changed(result: { changes: number | bigint }): boolean { return Number(result.changes) > 0 }
function int(row: Record<string, SQLOutputValue> | undefined, key: string): number {
  const value = row?.[key];
  return typeof value === "number" || typeof value === "bigint" ? Number(value) : 0;
}
function str(row: Record<string, SQLOutputValue> | undefined, key: string): string {
  const value = row?.[key];
  return typeof value === "string" ? value : "";
}

export function boundedEvidenceText(value: string, limit: number): string {
  if (!Number.isSafeInteger(limit) || limit < 0) throw new RangeError("limit must be a non-negative safe integer");
  const bytes = new TextEncoder().encode(value);
  if (bytes.byteLength <= limit) return value;
  let end = limit;
  while (end > 0 && (bytes[end]! & 0xc0) === 0x80) end--;
  return new TextDecoder().decode(bytes.subarray(0, end)) + "…[truncated]";
}

export class Seen {
  #db: DatabaseSync;
  #maxAttempts: number;
  #runId: number | null = null;
  #closed = false;

  constructor(maxAttempts: number) {
    if (!Number.isSafeInteger(maxAttempts) || maxAttempts < 0) throw new RangeError("maxAttempts must be non-negative");
    this.#maxAttempts = maxAttempts;
    this.#db = new DatabaseSync(":memory:");
    initialize(this.#db);
  }

  #assertOpen(): void { if (this.#closed) throw new SeenError("state database is closed"); }

  beginRun(mode: string, provenance: CrawlRunProvenance = {}): void {
    this.#assertOpen();
    this.#db.prepare(`UPDATE crawl_runs SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),status='interrupted',
      termination_reason='abandoned' WHERE status='running'`).run();
    const result = this.#db.prepare(`INSERT INTO crawl_runs(mode,max_attempts,package_version,config_hash,config_snapshot,seed_origin)
      VALUES(?,?,?,?,?,?)`).run(
      mode,
      this.#maxAttempts,
      provenance.packageVersion ?? "",
      provenance.configHash ?? "",
      provenance.configSnapshot ?? "",
      provenance.seedOrigin ?? "",
    );
    this.#runId = Number(result.lastInsertRowid);
  }

  finishRun(progress: RunProgress): void {
    this.#assertOpen();
    if (this.#runId === null) return;
    this.#db.prepare(`UPDATE crawl_runs SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),status='completed',
      pages=?,assets=?,page_errors=?,asset_errors=?,skipped=? WHERE id=?`)
      .run(progress.pages, progress.assets, progress.page_errors, progress.asset_errors, progress.skipped, this.#runId);
  }

  interruptRun(progress: RunProgress, terminationReason: string): void {
    this.#assertOpen();
    if (this.#runId === null) return;
    this.#transaction(() => {
      const reason = boundedEvidenceText(terminationReason, 128);
      this.#db.prepare(`UPDATE capture_attempts SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
        outcome='retry',failure_kind=?,failure_reason=? WHERE run_id=? AND finished_at IS NULL`)
        .run(reason, reason, this.#runId);
      this.#db.prepare(`UPDATE crawl_runs SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),status='interrupted',
        termination_reason=?,pages=?,assets=?,page_errors=?,asset_errors=?,skipped=? WHERE id=?`)
        .run(reason, progress.pages, progress.assets, progress.page_errors, progress.asset_errors, progress.skipped, this.#runId);
    });
  }

  recordDiscovery(decision: DiscoveryDecision): void {
    this.#assertOpen();
    if (this.#runId === null) return;
    this.#db.prepare(`INSERT INTO discovery_events(run_id,kind,raw_url,canonical_key,source_url,discovery_source,accepted,reason)
      VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(run_id,kind,canonical_key,accepted,reason,policy_id)
      DO UPDATE SET occurrences=occurrences+1,last_seen_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')`)
      .run(this.#runId, decision.kind,
        boundedEvidenceText(decision.url, MAX_DISCOVERY_EVIDENCE_BYTES),
        boundedEvidenceText(decision.key, MAX_DISCOVERY_EVIDENCE_BYTES),
        boundedEvidenceText(decision.sourceUrl, MAX_DISCOVERY_EVIDENCE_BYTES),
        boundedEvidenceText(decision.source, 128), decision.accepted ? 1 : 0,
        boundedEvidenceText(decision.reason, 128));
  }

  /** Open persistent state and drain pending scheduler rows into the returned load. */
  open(path: string): LoadResult {
    this.#assertOpen();
    const stateFound = exists(path);
    ensureParent(path);
    if (!stateFound) {
      removeIfPresent(`${path}-wal`);
      removeIfPresent(`${path}-shm`);
    }
    let db = new DatabaseSync(path);
    if (stateFound) {
      let version = userVersion(db);
      if (version === 1) {
        try { version = migrateSchema(db); }
        catch (error) { db.close(); throw error; }
      }
      if (version !== SCHEMA_VERSION) {
        db.close();
        seen_file_system.removeSync(path);
        removeIfPresent(`${path}-wal`);
        removeIfPresent(`${path}-shm`);
        db = new DatabaseSync(path);
      }
    }
    try {
      initialize(db);
      recoverMissingCompletionManifest(db);
    } catch (error) { db.close(); throw new SeenError(`init or recover schema: ${errorText(error)}`); }
    const visitedCount = int(db.prepare("SELECT COUNT(*) AS count FROM pages WHERE status='visited'").get(), "count");
    let unseen: PageResumeEntry[];
    let assetsUnseen: AssetResumeEntry[];
    db.exec("BEGIN IMMEDIATE");
    try {
      unseen = db.prepare("SELECT key,depth,referer FROM pages WHERE status='seen'").all().map((row) => ({
        url: str(row, "key"), depth: Math.max(0, int(row, "depth")), referer: str(row, "referer"),
      }));
      assetsUnseen = db.prepare("SELECT key,referer FROM assets WHERE status='seen'").all().map((row) => ({
        url: str(row, "key"), referer: str(row, "referer"),
      }));
      db.exec("DELETE FROM pages WHERE status='seen'; DELETE FROM assets WHERE status='seen'; COMMIT");
    } catch (error) {
      try { db.exec("ROLLBACK"); }
      catch (rollbackError) { throw new AggregateError([error, rollbackError], "crawl state resume rollback failed"); }
      throw new SeenError(`finish resume cleanup: ${errorText(error)}`);
    }
    this.#db.close();
    this.#db = db;
    return { stateFound, visitedCount, unseen, assetsUnseen };
  }

  openForAudit(path: string): void {
    this.#assertOpen();
    if (!exists(path)) throw new SeenError(`state database does not exist at ${path}`);
    const database = new DatabaseSync(path);
    let version: number;
    try {
      version = userVersion(database);
    } catch (error) {
      database.close();
      throw new SeenError(`read state schema version: ${errorText(error)}`);
    }
    if (version === 1) {
      try { version = migrateSchema(database); }
      catch (error) {
        database.close();
        throw error;
      }
    }
    if (version !== SCHEMA_VERSION) {
      database.close();
      throw new SeenError(`unsupported state schema version ${version}`);
    }
    try { initialize(database); }
    catch (error) {
      database.close();
      throw new SeenError(`init state schema: ${errorText(error)}`);
    }
    this.#db.close();
    this.#db = database;
    this.#runId = null;
  }

  /** Bulk queue admission returns the accepted input indexes in original order. */
  offerPagesBulk(entries: readonly PageOffer[]): number[] {
    this.#assertOpen();
    const accepted: number[] = [];
    this.#db.exec("BEGIN");
    try {
      const retry = this.#db.prepare("UPDATE pages SET status='seen',url=?,depth=?,referer=?,discovery_source=? WHERE key=? AND status='retry'");
      const insert = this.#db.prepare("INSERT OR IGNORE INTO pages(key,url,status,attempts,depth,referer,discovery_source) VALUES(?,?,'seen',0,?,?,?)");
      entries.forEach((entry, index) => {
        const reactivated = changed(retry.run(entry.url, entry.depth, entry.referer, entry.discoverySource, entry.key));
        const inserted = reactivated || changed(insert.run(entry.key, entry.url, entry.depth, entry.referer, entry.discoverySource));
        if (inserted) accepted.push(index);
      });
      this.#db.exec("COMMIT");
      return accepted;
    } catch (error) { this.#db.exec("ROLLBACK"); throw new SeenError(errorText(error)); }
  }

  offerPage(key: string, url: string, depth: number, referer: string, discoverySource: string): boolean {
    this.#assertOpen();
    const reactivated = this.#db.prepare("UPDATE pages SET status='seen',url=?,depth=?,referer=?,discovery_source=? WHERE key=? AND status='retry'")
      .run(url, depth, referer, discoverySource, key);
    if (changed(reactivated)) return true;
    const inserted = this.#db.prepare("INSERT OR IGNORE INTO pages(key,url,status,attempts,depth,referer,discovery_source) VALUES(?,?,'seen',0,?,?,?)")
      .run(key, url, depth, referer, discoverySource);
    return changed(inserted);
  }

  offer(key: string): boolean { return this.offerPage(key, "", 0, "", ""); }

  pageStatus(key: string): string | null {
    this.#assertOpen();
    const row = this.#db.prepare("SELECT status FROM pages WHERE key=?").get(key);
    return row === undefined ? null : str(row, "status");
  }

  restorePages(entries: readonly PageResumeEntry[]): PageResumeEntry[] {
    this.#assertOpen();
    const restored: PageResumeEntry[] = [];
    const insert = this.#db.prepare("INSERT OR IGNORE INTO pages(key,url,status,attempts,depth,referer,discovery_source) VALUES(?,?,'seen',0,?,?,'resume')");
    this.#db.exec("BEGIN");
    try {
      for (const entry of entries) if (changed(insert.run(entry.url, entry.url, entry.depth, entry.referer))) restored.push(entry);
      this.#db.exec("COMMIT");
      return restored;
    } catch (error) { this.#db.exec("ROLLBACK"); throw new SeenError(errorText(error)); }
  }

  /** Record a visited page and publish the current state row in capture_manifest. */
  markVisitedMeta(key: string, finalUrl: string, meta: ResourceMeta): void {
    this.#assertOpen();
    this.#transaction(() => {
      this.#db.prepare(`INSERT INTO pages(key,url,status,local_path,final_url,content_type,content_length,etag,last_modified)
        VALUES(?,'','visited',?,?,?,?,?,?) ON CONFLICT(key) DO UPDATE SET status='visited',local_path=excluded.local_path,
        final_url=excluded.final_url,content_type=excluded.content_type,content_length=excluded.content_length,
        etag=excluded.etag,last_modified=excluded.last_modified`).run(
        key, meta.localPath, finalUrl, meta.contentType, meta.contentLength, meta.etag ?? "", meta.lastModified ?? "",
      );
      const page = this.#db.prepare("SELECT url,depth,referer,discovery_source FROM pages WHERE key=?").get(key);
      this.#upsertManifest({
        kind: "page", key, url: str(page, "url") || key, finalUrl, localPath: meta.localPath, status: "visited",
        referer: str(page, "referer"), discoverySource: str(page, "discovery_source"), depth: int(page, "depth"),
        attempts: null, contentType: meta.contentType, contentLength: meta.contentLength, contentHash: meta.contentHash,
        etag: meta.etag ?? "", lastModified: meta.lastModified ?? "", httpStatus: 200, renderBackend: "browser",
        failureKind: "", failureReason: "",
      });
    });
  }
  markVisited(key: string): void { this.markVisitedMeta(key, "", EMPTY_META); }

  setLinkSetHash(key: string, hash: string): void {
    this.#assertOpen();
    this.#db.prepare("UPDATE capture_manifest SET link_set_hash=?,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE kind='page' AND key=?")
      .run(hash, key);
  }

  /** Preserve HTTP 404 as a distinct crawl outcome without publishing a file. */
  markPageNotFound(key: string, status: number): void {
    this.#assertOpen();
    this.#transaction(() => {
      this.#db.prepare("UPDATE pages SET status='not_found' WHERE key=?").run(key);
      const page = this.#db.prepare("SELECT url,depth,referer,discovery_source,attempts FROM pages WHERE key=?").get(key);
      this.#upsertManifest({
        kind: "page", key, url: str(page, "url") || key, finalUrl: "", localPath: "", status: "not_found",
        referer: str(page, "referer"), discoverySource: str(page, "discovery_source"), depth: int(page, "depth"),
        attempts: int(page, "attempts"), contentType: "", contentLength: null, contentHash: "", etag: "", lastModified: "",
        httpStatus: status, renderBackend: "browser", failureKind: "http_status", failureReason: `HTTP ${status}`,
      });
    });
  }

  markPageSkipped(key: string, url: string, failureKind: string, reason: string): void {
    this.#assertOpen();
    this.#transaction(() => {
      this.#db.prepare(`INSERT INTO pages(key,url,status) VALUES(?,?,'skipped')
        ON CONFLICT(key) DO UPDATE SET url=excluded.url,status='skipped'`).run(key, url);
      const page = this.#db.prepare("SELECT url,depth,referer,discovery_source,attempts FROM pages WHERE key=?").get(key);
      this.#upsertManifest({
        kind: "page", key, url: str(page, "url") || url, finalUrl: "", localPath: "", status: "skipped",
        referer: str(page, "referer"), discoverySource: str(page, "discovery_source"), depth: int(page, "depth"),
        attempts: null, contentType: "", contentLength: null, contentHash: "", etag: "", lastModified: "",
        httpStatus: null, renderBackend: "", failureKind,
        failureReason: boundedEvidenceText(reason, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
      });
    });
  }

  /** Keep a failed page in the manifest so a later run can explain the outcome. */
  markPageFailed(key: string, reason: string, failureKind = "render"): void {
    this.#assertOpen();
    this.#transaction(() => {
      this.#db.prepare("UPDATE pages SET status='failed',attempts=attempts+1 WHERE key=?").run(key);
      const page = this.#db.prepare("SELECT url,depth,referer,discovery_source,attempts FROM pages WHERE key=?").get(key);
      this.#upsertManifest({
        kind: "page", key, url: str(page, "url") || key, finalUrl: "", localPath: "", status: "failed",
        referer: str(page, "referer"), discoverySource: str(page, "discovery_source"), depth: int(page, "depth"),
        attempts: int(page, "attempts"), contentType: "", contentLength: null, contentHash: "", etag: "", lastModified: "",
        httpStatus: null, renderBackend: "browser", failureKind, failureReason: boundedEvidenceText(reason, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
      });
    });
  }

  prepareUpdate(): PageResumeEntry[] {
    this.#assertOpen();
    return this.#db.prepare("SELECT key,depth,referer FROM pages WHERE status='not_found' OR (status='visited' AND content_type LIKE 'text/html%')")
      .all().map((row) => ({ url: str(row, "key"), depth: Math.max(0, int(row, "depth")), referer: str(row, "referer") }));
  }

  /** Move one admitted completed page into the durable pending state. */
  preparePageForUpdate(key: string): boolean {
    this.#assertOpen();
    return this.#transaction(() => {
      const queued = changed(this.#db.prepare("UPDATE pages SET status='seen',discovery_source='update' WHERE key=? AND (status='not_found' OR (status='visited' AND content_type LIKE 'text/html%'))").run(key));
      if (queued) this.#db.prepare("UPDATE capture_manifest SET status='seen',discovery_source='update',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE kind='page' AND key=?").run(key);
      return queued;
    });
  }

  /** Admit one failed page for retry without changing rows rejected by crawl scope. */
  preparePageRetry(key: string): boolean {
    this.#assertOpen();
    return changed(this.#db.prepare("UPDATE pages SET status='seen',attempts=attempts+1,discovery_source='retry' WHERE key=? AND status='failed' AND (?=0 OR attempts<?)")
      .run(key, this.#maxAttempts, this.#maxAttempts));
  }

  /** Mark every completed asset pending for a full update pass. */
  prepareAssetUpdate(): AssetResumeEntry[] {
    this.#assertOpen();
    return this.#db.prepare("SELECT key,url,referer FROM assets WHERE status='done'").all()
      .map((row) => ({ url: str(row, "url") || str(row, "key"), referer: str(row, "referer") }));
  }

  /** Queue a completed asset again when its artifact is missing during update. */
  prepareAssetForUpdate(key: string, url: string, referer: string, discoverySource: string): boolean {
    this.#assertOpen();
    return this.#transaction(() => {
      const queued = changed(this.#db.prepare("UPDATE assets SET status='seen',url=?,referer=?,discovery_source=? WHERE key=? AND status='done'")
        .run(url, referer, discoverySource, key));
      if (queued) this.#db.prepare("UPDATE capture_manifest SET status='seen',url=?,referer=?,discovery_source=?,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE kind='asset' AND key=?")
        .run(url, referer, discoverySource, key);
      return queued;
    });
  }

  offerAsset(key: string, referer: string): boolean { return this.offerAssetUrl(key, key, referer, ""); }

  offerAssetUrl(key: string, url: string, referer: string, discoverySource: string): boolean {
    this.#assertOpen();
    const retry = this.#db.prepare("UPDATE assets SET status='seen',url=?,referer=?,discovery_source=? WHERE key=? AND status='retry'")
      .run(url, referer, discoverySource, key);
    if (changed(retry)) return true;
    const inserted = this.#db.prepare("INSERT OR IGNORE INTO assets(key,url,referer,discovery_source,status,attempts) VALUES(?,?,?,?,'seen',0)")
      .run(key, url, referer, discoverySource);
    return changed(inserted);
  }

  /** Return failed items for retry, retaining attempt counts across the run boundary. */
  failedEntries(): Array<[string, string]> {
    return this.#failedEntries("pages", "url");
  }

  assetFailedEntries(): Array<[string, string]> {
    return this.#failedEntries("assets", "referer");
  }

  /** Requeue prior asset failures while retaining their durable retry count. */
  failedAssetsForRetry(retryFailed = false): AssetResumeEntry[] {
    this.#assertOpen();
    const rows = this.#db.prepare("SELECT key,url,referer FROM assets WHERE status='failed' AND (?=1 OR ?=0 OR attempts<?)")
      .all(retryFailed ? 1 : 0, this.#maxAttempts, this.#maxAttempts);
    return rows.map((row) => ({ url: str(row, "url") || str(row, "key"), referer: str(row, "referer") }));
  }

  /** Admit one failed asset for retry without changing rows rejected by crawl policy. */
  prepareAssetRetry(key: string, discoverySource: string, retryFailed: boolean): boolean {
    this.#assertOpen();
    return changed(this.#db.prepare("UPDATE assets SET status='seen',attempts=attempts+1,discovery_source=? WHERE key=? AND status='failed' AND (?=1 OR ?=0 OR attempts<?)")
      .run(discoverySource, key, retryFailed ? 1 : 0, this.#maxAttempts, this.#maxAttempts));
  }

  #failedEntries(table: "pages" | "assets", secondColumn: "url" | "referer"): Array<[string, string]> {
    this.#assertOpen();
    const rows = this.#db.prepare(`SELECT key,${secondColumn} AS value FROM ${table} WHERE status='failed' AND (?=0 OR attempts<?)`)
      .all(this.#maxAttempts, this.#maxAttempts);
    return rows.map((row) => [str(row, "key"), str(row, "value")]);
  }

  markAssetDoneMeta(key: string, meta: ResourceMeta): void {
    this.#assertOpen();
    this.#transaction(() => {
      this.#db.prepare(`INSERT INTO assets(key,url,referer,status,local_path,content_type,content_length,etag,last_modified)
        VALUES(?,'','','done',?,?,?,?,?) ON CONFLICT(key) DO UPDATE SET status='done',local_path=excluded.local_path,
        content_type=excluded.content_type,content_length=excluded.content_length,etag=excluded.etag,last_modified=excluded.last_modified`)
        .run(key, meta.localPath, meta.contentType, meta.contentLength, meta.etag ?? "", meta.lastModified ?? "");
      const asset = this.#db.prepare("SELECT url,referer,discovery_source FROM assets WHERE key=?").get(key);
      this.#upsertManifest({
        kind: "asset", key, url: str(asset, "url"), finalUrl: str(asset, "url"), localPath: meta.localPath,
        status: "done", referer: str(asset, "referer"), discoverySource: str(asset, "discovery_source"),
        depth: null, attempts: null, contentType: meta.contentType, contentLength: meta.contentLength,
        contentHash: meta.contentHash, etag: meta.etag ?? "", lastModified: meta.lastModified ?? "",
        httpStatus: meta.httpStatus ?? 200, renderBackend: "", failureKind: "", failureReason: "",
      });
    });
  }
  markAssetDone(key: string): void { this.markAssetDoneMeta(key, EMPTY_META); }

  markAssetSkipped(key: string, failureKind: string, reason: string): void {
    this.#assertOpen();
    this.#transaction(() => {
      this.#db.prepare("INSERT INTO assets(key,url,referer,status) VALUES(?,'','','done') ON CONFLICT(key) DO UPDATE SET status='done'").run(key);
      const asset = this.#db.prepare("SELECT url,referer,discovery_source FROM assets WHERE key=?").get(key);
      this.#upsertManifest({
        kind: "asset", key, url: str(asset, "url"), finalUrl: "", localPath: "", status: "skipped",
        referer: str(asset, "referer"), discoverySource: str(asset, "discovery_source"), depth: null,
        attempts: null, contentType: "", contentLength: null, contentHash: "", etag: "", lastModified: "",
        httpStatus: null, renderBackend: "", failureKind, failureReason: boundedEvidenceText(reason, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
      });
    });
  }

  markAssetFailed(key: string, url: string, referer: string, reason: string, failureKind = "download"): void {
    this.#assertOpen();
    this.#transaction(() => {
      this.#db.prepare(`INSERT INTO assets(key,url,referer,status,attempts) VALUES(?,?,?,'failed',1)
        ON CONFLICT(key) DO UPDATE SET url=excluded.url,referer=excluded.referer,status='failed',attempts=assets.attempts+1`)
        .run(key, url, referer);
      const asset = this.#db.prepare("SELECT url,referer,discovery_source,attempts FROM assets WHERE key=?").get(key);
      this.#upsertManifest({
        kind: "asset", key, url: str(asset, "url"), finalUrl: "", localPath: "", status: "failed",
        referer: str(asset, "referer"), discoverySource: str(asset, "discovery_source"), depth: null,
        attempts: int(asset, "attempts"), contentType: "", contentLength: null, contentHash: "", etag: "", lastModified: "",
        httpStatus: null, renderBackend: "", failureKind, failureReason: boundedEvidenceText(reason, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
      });
    });
  }

  retryAsset(key: string): boolean {
    this.#assertOpen();
    return changed(this.#db.prepare("DELETE FROM assets WHERE key=? AND status='failed'").run(key));
  }

  /** Capture manifest rows are the sole finalized-resource inventory. */
  completedResources(): CapturedResource[] {
    this.#assertOpen();
    return this.#db.prepare(`SELECT kind,key,local_path,content_type FROM capture_manifest
      WHERE local_path!='' AND ((kind='page' AND status='visited') OR (kind='asset' AND status='done')) ORDER BY kind,key`)
      .all().map((row) => ({
        kind: str(row, "kind") as ResourceKind, key: str(row, "key"), localPath: str(row, "local_path"), contentType: str(row, "content_type"),
      }));
  }

  assetLocalPath(key: string): string | null {
    this.#assertOpen();
    const row = this.#db.prepare("SELECT local_path FROM assets WHERE key=? AND status='done' AND local_path!=''").get(key);
    return row === undefined ? null : str(row, "local_path");
  }

  assetAttemptEvidence(key: string): AssetAttemptEvidence | null {
    this.#assertOpen();
    const row = this.#db.prepare(`SELECT status,final_url,content_type,content_length,content_hash,http_status,failure_kind,failure_reason
      FROM capture_manifest WHERE kind='asset' AND key=?`).get(key);
    if (row === undefined) return null;
    const rawLength = row.content_length;
    const rawStatus = row.http_status;
    const status = typeof rawStatus === "number" || typeof rawStatus === "bigint" ? Number(rawStatus) : -1;
    return {
      status: str(row, "status"), finalUrl: str(row, "final_url"), contentType: str(row, "content_type"),
      contentLength: typeof rawLength === "number" || typeof rawLength === "bigint" ? Math.max(0, Number(rawLength)) : null,
      contentHash: str(row, "content_hash"), httpStatus: status >= 0 && status <= 65535 ? status : null,
      failureKind: str(row, "failure_kind"), failureReason: str(row, "failure_reason"),
    };
  }

  storeMeta(key: string, value: string): void {
    this.#assertOpen();
    this.#db.prepare("INSERT OR REPLACE INTO meta(key,value) VALUES(?,?)").run(key, value);
  }
  loadMeta(key: string): string | null {
    this.#assertOpen();
    const row = this.#db.prepare("SELECT value FROM meta WHERE key=?").get(key);
    return row === undefined ? null : str(row, "value");
  }

  recordPlatformDetection(pageKey: string, host: string, platform: string, detectorId: string, evidence: string): void {
    this.#assertOpen();
    if (this.#runId === null) throw new SeenError("platform detection requires an active crawl run");
    this.#db.prepare(`INSERT OR REPLACE INTO platform_detections(run_id,page_key,host,platform,detector_id,evidence)
      VALUES(?,?,?,?,?,?)`).run(this.#runId, pageKey, host, platform, detectorId, evidence);
  }

  recordBrowserSession(provenance: BrowserProvenance): number {
    this.#assertOpen();
    if (this.#runId === null) throw new SeenError("browser session requires an active crawl run");
    return this.#recordBrowserSessionOwned(provenance, this.#runId, null);
  }

  recordVerificationBrowserSession(verificationRunId: number, provenance: BrowserProvenance): number {
    this.#assertOpen();
    return this.#recordBrowserSessionOwned(provenance, null, verificationRunId);
  }

  #recordBrowserSessionOwned(
    provenance: BrowserProvenance,
    runId: number | null,
    verificationRunId: number | null,
  ): number {
    if ((runId === null) === (verificationRunId === null)) throw new SeenError("exactly one browser session owner is required");
    this.#db.exec("BEGIN");
    try {
      this.#db.prepare(`INSERT OR IGNORE INTO browser_sessions(run_id,generation,product,revision,protocol_version,user_agent,js_version,
        headless,identity_mode,viewport_width,viewport_height,locale,timezone,launch_policy_hash,capture_build_hash,verification_run_id)
        VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)`).run(
        runId, provenance.generation, provenance.product, provenance.revision, provenance.protocol_version,
        provenance.user_agent, provenance.js_version, provenance.headless ? 1 : 0, provenance.identity_mode, provenance.viewport_width,
        provenance.viewport_height, provenance.locale ?? "", provenance.timezone ?? "", provenance.launch_policy_hash,
        provenance.capture_build_hash, verificationRunId,
      );
      const row = this.#db.prepare("SELECT id FROM browser_sessions WHERE run_id IS ? AND verification_run_id IS ? AND generation=?")
        .get(runId, verificationRunId, provenance.generation);
      const sessionId = int(row, "id");
      for (const extension of provenance.extensions) this.#db.prepare(`INSERT OR IGNORE INTO browser_extensions(
        browser_session_id,extension_key,manifest_version,name,version,content_hash,enabled) VALUES(?,?,?,?,?,?,1)`)
        .run(sessionId, extension.content_hash, extension.manifest_version, extension.name, extension.version, extension.content_hash);
      for (const extensionId of provenance.observed_extension_ids) this.#db.prepare(
        "INSERT OR IGNORE INTO browser_observed_extension_ids(browser_session_id,extension_id) VALUES(?,?)",
      ).run(sessionId, extensionId);
      for (const component of provenance.capture_components) this.#db.prepare(`INSERT OR IGNORE INTO browser_capture_components(
        browser_session_id,component_name,component_hash) VALUES(?,?,?)`)
        .run(sessionId, component.name, component.content_hash);
      this.#db.exec("COMMIT");
      return sessionId;
    } catch (error) {
      try { this.#db.exec("ROLLBACK"); }
      catch (rollbackError) { throw new AggregateError([error, rollbackError], "browser session transaction rollback failed"); }
      throw new SeenError(`record browser session: ${errorText(error)}`);
    }
  }

  beginVerificationRun(verifierVersion: string): number {
    this.#assertOpen();
    try {
      this.#db.prepare(`UPDATE verification_runs SET status='failed',finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
        WHERE status='running'`).run();
    } catch (error) {
      throw new SeenError(`close abandoned verification runs: ${errorText(error)}`);
    }
    try {
      const result = this.#db.prepare("INSERT INTO verification_runs(verifier_version) VALUES(?)")
        .run(boundedEvidenceText(verifierVersion, 256));
      return Number(result.lastInsertRowid);
    } catch (error) {
      throw new SeenError(`begin verification run: ${errorText(error)}`);
    }
  }

  setVerificationBrowserSession(verificationRunId: number, browserSessionId: number): void {
    this.#assertOpen();
    let changes = 0;
    try {
      changes = Number(this.#db.prepare("UPDATE verification_runs SET browser_session_id=? WHERE id=? AND status='running'")
        .run(browserSessionId, verificationRunId).changes);
    } catch (error) {
      throw new SeenError(`link verification browser session: ${errorText(error)}`);
    }
    if (changes !== 1) throw new SeenError(`verification run ${verificationRunId} is not running or is missing`);
  }

  recordVerificationPage(
    verificationRunId: number,
    pageKey: string,
    url: string,
    localPath: string,
    status: VerificationPageStatus,
    failureKind: VerificationFailureKind | null,
    failureReason: string,
    diagnosticsJson: string,
  ): void {
    this.#assertOpen();
    try {
      this.#db.prepare(`INSERT INTO verification_pages(
        verification_run_id,page_key,url,local_path,status,failure_kind,failure_reason,diagnostics_json)
        VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(verification_run_id,page_key) DO UPDATE SET
          status=excluded.status,failure_kind=excluded.failure_kind,failure_reason=excluded.failure_reason,
          diagnostics_json=excluded.diagnostics_json,verified_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')`).run(
        verificationRunId,
        boundedEvidenceText(pageKey, MAX_DISCOVERY_EVIDENCE_BYTES),
        boundedEvidenceText(url, MAX_DISCOVERY_EVIDENCE_BYTES),
        boundedEvidenceText(localPath, MAX_DISCOVERY_EVIDENCE_BYTES),
        status,
        failureKind ?? "",
        boundedEvidenceText(failureReason, MAX_DISCOVERY_EVIDENCE_BYTES),
        boundedEvidenceText(diagnosticsJson, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
      );
    } catch (error) {
      throw new SeenError(`record verification page: ${errorText(error)}`);
    }
  }

  finishVerificationRun(verificationRunId: number, pagesChecked: number, pagesPassed: number, pagesFailed: number): void {
    this.#assertOpen();
    const status = pagesFailed === 0 ? "completed" : "failed";
    let changes = 0;
    try {
      changes = Number(this.#db.prepare(`UPDATE verification_runs SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
        status=?,pages_checked=?,pages_passed=?,pages_failed=? WHERE id=? AND status='running'`)
        .run(status, pagesChecked, pagesPassed, pagesFailed, verificationRunId).changes);
    } catch (error) {
      throw new SeenError(`finish verification run: ${errorText(error)}`);
    }
    if (changes !== 1) throw new SeenError(`verification run ${verificationRunId} is not running or is missing`);
  }

  setCaptureAttemptBrowserSession(attemptId: number, browserSessionId: number): void {
    this.#assertOpen();
    const result = this.#db.prepare("UPDATE capture_attempts SET browser_session_id=? WHERE id=? AND finished_at IS NULL")
      .run(browserSessionId, attemptId);
    if (!changed(result)) throw new SeenError(`capture attempt ${attemptId} was already finalized or is missing`);
  }

  beginCaptureAttempt(pageKey: string, url: string, capturePolicyHash: string, sitePolicyHash: string, contributors: string): number | null {
    return this.beginResourceCaptureAttempt("page", pageKey, url, capturePolicyHash, sitePolicyHash, contributors);
  }

  beginAssetCaptureAttempt(assetKey: string, url: string, capturePolicyHash: string): number | null {
    return this.beginResourceCaptureAttempt("asset", assetKey, url, capturePolicyHash, "", "[]");
  }

  beginResourceCaptureAttempt(kind: ResourceKind, resourceKey: string, url: string, capturePolicyHash: string, sitePolicyHash: string, contributors: string): number | null {
    this.#assertOpen();
    if (this.#runId === null) throw new SeenError("capture attempt requires an active crawl run");
    const attemptIndex = int(this.#db.prepare("SELECT COALESCE(MAX(attempt_index),0)+1 AS next FROM capture_attempts WHERE run_id=? AND kind=? AND key=?")
      .get(this.#runId, kind, resourceKey), "next");
    const result = this.#db.prepare(`INSERT INTO capture_attempts(run_id,kind,key,url,attempt_index,capture_policy_hash,site_policy_hash,policy_contributors_json)
      VALUES(?,?,?,?,?,?,?,?)`).run(this.#runId, kind, resourceKey, boundedEvidenceText(url, MAX_DISCOVERY_EVIDENCE_BYTES), attemptIndex,
      boundedEvidenceText(capturePolicyHash, 256), boundedEvidenceText(sitePolicyHash, 256), boundedEvidenceText(contributors, MAX_ATTEMPT_DIAGNOSTIC_BYTES));
    return Number(result.lastInsertRowid);
  }

  finishCaptureAttempt(id: number | null, outcome: string, finalUrl = "", status: number | null = null, contentType = "", contentLength: number | null = null, failure = "", details: CaptureAttemptDetails = {}, failureKind = "render", contentHash = ""): void {
    this.#assertOpen();
    if (id === null) return;
    const result = this.#db.prepare(`UPDATE capture_attempts SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),outcome=?,final_url=?,http_status=?,
      content_type=?,content_length=?,content_hash=?,failure_kind=CASE WHEN ?='' THEN '' ELSE ? END,failure_reason=?,readiness_termination=?,
      readiness_json=?,stage_timings_json=?,hook_results_json=?,fingerprint_json=?,network_observations_truncated=?,classifier_id=?,
      classification_decision=? WHERE id=? AND finished_at IS NULL`)
      .run(outcome, boundedEvidenceText(finalUrl, MAX_DISCOVERY_EVIDENCE_BYTES), status,
        boundedEvidenceText(contentType, 256), contentLength, boundedEvidenceText(contentHash, 256), failure, failureKind, boundedEvidenceText(failure, MAX_DISCOVERY_EVIDENCE_BYTES),
        boundedEvidenceText(details.readinessTermination ?? "", 128), boundedEvidenceText(details.readinessJson ?? "", MAX_ATTEMPT_DIAGNOSTIC_BYTES),
        boundedEvidenceText(details.stageTimingsJson ?? "", MAX_ATTEMPT_DIAGNOSTIC_BYTES), boundedEvidenceText(details.hookResultsJson ?? "", MAX_ATTEMPT_DIAGNOSTIC_BYTES),
        boundedEvidenceText(details.fingerprintJson ?? "", MAX_ATTEMPT_DIAGNOSTIC_BYTES), details.networkObservationsTruncated ? 1 : 0,
        boundedEvidenceText(details.classifierId ?? "", 128), boundedEvidenceText(details.classificationDecision ?? "", 128), id);
    if (!changed(result)) throw new SeenError(`capture attempt ${id} was already finalized or is missing`);
  }

  setManifestLatestAttempt(pageKey: string, attemptId: number | null): void {
    this.setResourceManifestLatestAttempt("page", pageKey, attemptId);
  }

  setResourceManifestLatestAttempt(kind: ResourceKind, resourceKey: string, attemptId: number | null): void {
    this.#assertOpen();
    if (attemptId === null) return;
    this.#db.prepare(`UPDATE capture_manifest SET latest_attempt_id=?,readiness_termination=(SELECT readiness_termination FROM capture_attempts WHERE id=?),
      readiness_json=(SELECT readiness_json FROM capture_attempts WHERE id=?),updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE kind=? AND key=?`)
      .run(attemptId, attemptId, attemptId, kind, resourceKey);
  }

  markPlatformSeedRecaptured(pageKey: string, platform: string): void {
    this.#assertOpen();
    if (this.#runId === null) return;
    this.#db.prepare("UPDATE platform_detections SET seed_recaptured=1 WHERE run_id=? AND page_key=? AND platform=?")
      .run(this.#runId, pageKey, platform);
  }

  save(): void { this.#assertOpen(); this.#db.exec("PRAGMA wal_checkpoint(TRUNCATE)"); }
  close(): void { if (!this.#closed) { this.#db.close(); this.#closed = true; } }

  #upsertManifest(row: ManifestRow): void {
    this.#db.prepare(`INSERT INTO capture_manifest(kind,key,url,final_url,local_path,status,referer,discovery_source,depth,attempts,
      content_type,content_length,content_hash,etag,last_modified,http_status,render_backend,failure_kind,failure_reason)
      VALUES(?,?,?,?,?,?,?,?,?,COALESCE(?,0),?,?,?,?,?,?,?,?,?)
      ON CONFLICT(kind,key) DO UPDATE SET
      url=CASE WHEN excluded.url!='' THEN excluded.url ELSE capture_manifest.url END,
      final_url=CASE WHEN excluded.final_url!='' THEN excluded.final_url ELSE capture_manifest.final_url END,
      local_path=CASE WHEN excluded.local_path!='' THEN excluded.local_path ELSE capture_manifest.local_path END,
      status=excluded.status,referer=CASE WHEN excluded.referer!='' THEN excluded.referer ELSE capture_manifest.referer END,
      discovery_source=CASE WHEN excluded.discovery_source!='' THEN excluded.discovery_source ELSE capture_manifest.discovery_source END,
      depth=COALESCE(excluded.depth,capture_manifest.depth),attempts=COALESCE(?,capture_manifest.attempts),
      content_type=CASE WHEN excluded.content_type!='' THEN excluded.content_type ELSE capture_manifest.content_type END,
      content_length=COALESCE(excluded.content_length,capture_manifest.content_length),
      content_hash=CASE WHEN excluded.content_hash!='' THEN excluded.content_hash ELSE capture_manifest.content_hash END,
      etag=CASE WHEN excluded.etag!='' THEN excluded.etag ELSE capture_manifest.etag END,
      last_modified=CASE WHEN excluded.last_modified!='' THEN excluded.last_modified ELSE capture_manifest.last_modified END,
      http_status=COALESCE(excluded.http_status,capture_manifest.http_status),
      render_backend=CASE WHEN excluded.render_backend!='' THEN excluded.render_backend ELSE capture_manifest.render_backend END,
      failure_kind=excluded.failure_kind,failure_reason=excluded.failure_reason,
      fetched_at=CASE WHEN excluded.content_hash!='' THEN strftime('%Y-%m-%dT%H:%M:%fZ','now') ELSE capture_manifest.fetched_at END,
      updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')`).run(
      row.kind, row.key, row.url, row.finalUrl, row.localPath, row.status, row.referer, row.discoverySource,
      row.depth, row.attempts, row.contentType, row.contentLength, row.contentHash, row.etag, row.lastModified,
      row.httpStatus, row.renderBackend, row.failureKind, row.failureReason, row.attempts,
    );
  }

  #transaction<T>(operation: () => T): T {
    this.#db.exec("BEGIN");
    try {
      const result = operation();
      this.#db.exec("COMMIT");
      return result;
    } catch (error) {
      try { this.#db.exec("ROLLBACK"); }
      catch (rollbackError) { throw new AggregateError([error, rollbackError], "crawl state rollback failed"); }
      throw new SeenError(errorText(error));
    }
  }
}

interface ManifestRow {
  kind: ResourceKind; key: string; url: string; finalUrl: string; localPath: string; status: string;
  referer: string; discoverySource: string; depth: number | null; attempts: number | null;
  contentType: string; contentLength: number | null; contentHash: string; etag: string; lastModified: string;
  httpStatus: number | null; renderBackend: string; failureKind: string; failureReason: string;
}
const EMPTY_META: ResourceMeta = { localPath: "", contentType: "", contentLength: null, contentHash: "" };
function errorText(error: unknown): string { return error instanceof Error ? error.message : String(error); }
function userVersion(db: DatabaseSync): number {
  try { const row = db.prepare("PRAGMA user_version").get(); return int(row, "user_version"); }
  catch { return 0; }
}
function exists(path: string): boolean {
  try { fsSync.statSync(path); return true; } catch { return false; }
}
function ensureParent(path: string): void {
  const parent = path.replace(/[\\/][^\\/]*$/, "") || ".";
  fsSync.mkdirSync(parent, { recursive: true });
}
function removeIfPresent(path: string): void {
  try { seen_file_system.removeSync(path); }
  catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
}
