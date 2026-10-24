import * as fsSync from "node:fs";
import { DatabaseSync, type SQLOutputValue } from "node:sqlite";
import { join } from "node:path";
import { key, parse_seed, UrlxError } from "./urlx.ts";

export class ExplainError extends Error {
  override name = "ExplainError";
}

export interface ManifestExplanation {
  kind: string;
  status: string;
  final_url: string;
  local_path: string;
  latest_attempt_id: number | null;
  failure_kind: string;
  failure_reason: string;
}

export interface AttemptExplanation {
  id: number;
  run_id: number;
  attempt_index: number;
  outcome: string;
  browser_generation: number | null;
  capture_policy_hash: string;
  site_policy_hash: string;
  policy_contributors_json: string;
  failure_kind: string;
  failure_reason: string;
  classifier_id: string;
  classification_decision: string;
  readiness_termination: string;
  started_at: string;
  finished_at: string | null;
}

export interface DiscoveryExplanation {
  kind: string;
  accepted: boolean;
  reason: string;
  source_url: string;
  source: string;
  occurrences: number;
  first_seen_at: string;
  last_seen_at: string;
}

export interface PlatformDetectionExplanation {
  platform: string;
  detector_id: string;
  evidence: string;
  seed_recaptured: boolean;
}

export interface ExplainReport {
  target: string;
  canonical_key: string;
  manifest: ManifestExplanation | null;
  attempts: AttemptExplanation[];
  discoveries: DiscoveryExplanation[];
  platform_detections: PlatformDetectionExplanation[];
}

const MANIFEST_SQL = `SELECT key,kind,status,final_url,local_path,latest_attempt_id,failure_kind,failure_reason
  FROM capture_manifest
  WHERE key=? OR key=? OR local_path=? OR url=?
  ORDER BY CASE WHEN key=? THEN 0 WHEN local_path=? THEN 1 ELSE 2 END, kind
  LIMIT 1`;

function text(value: SQLOutputValue | undefined): string {
  return value === null || value === undefined ? "" : String(value);
}

function number(value: SQLOutputValue | undefined): number {
  if (typeof value === "number" || typeof value === "bigint") return Number(value);
  if (typeof value === "string") return Number(value);
  return 0;
}

function nullable_number(value: SQLOutputValue | undefined): number | null {
  return value === null || value === undefined ? null : number(value);
}

export function canonical_key_for(target: string): string {
  try {
    return key(parse_seed(target, true, true, false));
  } catch (error) {
    if (error instanceof UrlxError) return target;
    throw error;
  }
}

export function explain(root: string, target: string): ExplainReport {
  const statePath = join(root, "_grab", "state.db");
  try {
    if (!fsSync.statSync(statePath).isFile()) throw new Error();
  } catch {
    throw new ExplainError(`${root}: no state.db found at '${statePath}'`);
  }
  let database: DatabaseSync;
  try {
    database = new DatabaseSync(statePath, { readOnly: true });
  } catch (error) {
    throw new ExplainError(`${root}: failed to open state.db: ${error instanceof Error ? error.message : String(error)}`);
  }
  try {
    return explain_with(database, target);
  } finally {
    database.close();
  }
}

export function explain_with(database: DatabaseSync, target: string): ExplainReport {
  let canonical_key = canonical_key_for(target);
  let manifest: ManifestExplanation | null = null;
  let row: Record<string, SQLOutputValue> | undefined;
  try {
    row = database.prepare(MANIFEST_SQL).get(canonical_key, target, target, target, canonical_key, target);
  } catch {
    row = undefined;
  }
  if (row !== undefined && ["key", "kind", "status", "final_url", "local_path", "failure_kind", "failure_reason"]
    .every((field) => row[field] !== null && row[field] !== undefined)) {
    canonical_key = text(row.key);
    manifest = {
      kind: text(row.kind),
      status: text(row.status),
      final_url: text(row.final_url),
      local_path: text(row.local_path),
      latest_attempt_id: nullable_number(row.latest_attempt_id),
      failure_kind: text(row.failure_kind),
      failure_reason: text(row.failure_reason),
    };
  }
  return {
    target,
    canonical_key,
    manifest,
    attempts: load_attempts(database, canonical_key),
    discoveries: load_discoveries(database, canonical_key),
    platform_detections: load_platform_detections(database, canonical_key),
  };
}

export function load_attempts(database: DatabaseSync, key: string): AttemptExplanation[] {
  let rows: Record<string, SQLOutputValue>[];
  try {
    rows = database.prepare(`SELECT a.id,a.run_id,a.attempt_index,a.outcome,b.generation,a.capture_policy_hash,
      a.site_policy_hash,a.policy_contributors_json,a.failure_kind,a.failure_reason,
      a.classifier_id,a.classification_decision,a.readiness_termination,a.started_at,a.finished_at
      FROM capture_attempts a LEFT JOIN browser_sessions b ON b.id=a.browser_session_id
      WHERE a.key=? ORDER BY a.run_id,a.attempt_index`).all(key);
  } catch (error) {
    throw new ExplainError(`query attempts: ${error instanceof Error ? error.message : String(error)}`);
  }
  return rows.map((row) => ({
    id: number(row.id),
    run_id: number(row.run_id),
    attempt_index: number(row.attempt_index),
    outcome: text(row.outcome),
    browser_generation: nullable_number(row.generation),
    capture_policy_hash: text(row.capture_policy_hash),
    site_policy_hash: text(row.site_policy_hash),
    policy_contributors_json: text(row.policy_contributors_json),
    failure_kind: text(row.failure_kind),
    failure_reason: text(row.failure_reason),
    classifier_id: text(row.classifier_id),
    classification_decision: text(row.classification_decision),
    readiness_termination: text(row.readiness_termination),
    started_at: text(row.started_at),
    finished_at: row.finished_at === null ? null : text(row.finished_at),
  }));
}

export function load_discoveries(database: DatabaseSync, key: string): DiscoveryExplanation[] {
  let rows: Record<string, SQLOutputValue>[];
  try {
    rows = database.prepare(`SELECT kind,accepted,reason,source_url,discovery_source,occurrences,first_seen_at,last_seen_at
      FROM discovery_events WHERE canonical_key=? ORDER BY accepted,kind,reason,source_url`).all(key);
  } catch (error) {
    throw new ExplainError(`query discovery events: ${error instanceof Error ? error.message : String(error)}`);
  }
  return rows.map((row) => ({
    kind: text(row.kind),
    accepted: number(row.accepted) !== 0,
    reason: text(row.reason),
    source_url: text(row.source_url),
    source: text(row.discovery_source),
    occurrences: number(row.occurrences),
    first_seen_at: text(row.first_seen_at),
    last_seen_at: text(row.last_seen_at),
  }));
}

export function load_platform_detections(database: DatabaseSync, key: string): PlatformDetectionExplanation[] {
  let rows: Record<string, SQLOutputValue>[];
  try {
    rows = database.prepare(`SELECT platform,detector_id,evidence,seed_recaptured FROM platform_detections
      WHERE page_key=? ORDER BY platform,detector_id`).all(key);
  } catch (error) {
    throw new ExplainError(`query platform detections: ${error instanceof Error ? error.message : String(error)}`);
  }
  return rows.map((row) => ({
    platform: text(row.platform),
    detector_id: text(row.detector_id),
    evidence: text(row.evidence),
    seed_recaptured: number(row.seed_recaptured) !== 0,
  }));
}

export function nonempty_suffix(value: string): string {
  return value ? `: ${value}` : "";
}

export function display_or_dash(value: string): string {
  return value || "-";
}

export function render_explain(report: ExplainReport): string {
  const lines = [`Explain: ${report.target}`, `Canonical key: ${report.canonical_key}`];
  const manifest = report.manifest;
  if (manifest !== null) {
    const latest = manifest.latest_attempt_id === null ? "" : ` (latest attempt ${manifest.latest_attempt_id})`;
    lines.push(`Current state: ${manifest.kind} ${manifest.status}${latest}`);
    if (manifest.final_url) lines.push(`Final URL: ${manifest.final_url}`);
    if (manifest.local_path) lines.push(`Local path: ${manifest.local_path}`);
    if (manifest.failure_kind) lines.push(`Current failure: ${manifest.failure_kind}${nonempty_suffix(manifest.failure_reason)}`);
  } else lines.push("Current state: no manifest row");
  if (!report.attempts.length) lines.push("Attempts: none");
  else {
    lines.push("Attempts:");
    for (const attempt of report.attempts) {
      const browser = attempt.browser_generation === null ? "" : `, browser generation ${attempt.browser_generation}`;
      lines.push(`  run ${attempt.run_id} attempt ${attempt.attempt_index}: ${attempt.outcome}${browser}`);
      lines.push(`    started: ${attempt.started_at}`);
      if (attempt.finished_at !== null) lines.push(`    finished: ${attempt.finished_at}`);
      if (attempt.capture_policy_hash) lines.push(`    capture policy: ${attempt.capture_policy_hash}`);
      if (attempt.site_policy_hash) lines.push(`    site policy: ${attempt.site_policy_hash}`);
      if (attempt.policy_contributors_json && attempt.policy_contributors_json !== "[]") lines.push(`    policy contributors: ${attempt.policy_contributors_json}`);
      if (attempt.readiness_termination) lines.push(`    readiness: ${attempt.readiness_termination}`);
      if (attempt.failure_kind) lines.push(`    failure: ${attempt.failure_kind}${nonempty_suffix(attempt.failure_reason)}`);
      if (attempt.classifier_id) lines.push(`    classification: ${attempt.classification_decision} (${attempt.classifier_id})`);
    }
  }
  if (!report.discoveries.length) lines.push("Discovery decisions: none recorded");
  else {
    lines.push("Discovery decisions:");
    for (const discovery of report.discoveries) {
      const decision = discovery.accepted ? "accepted" : "rejected";
      const plural = discovery.occurrences === 1 ? "" : "s";
      lines.push(`  ${discovery.kind} ${decision} (${discovery.reason}, ${discovery.occurrences} occurrence${plural})`);
      if (discovery.source_url || discovery.source) {
        lines.push(`    from ${display_or_dash(discovery.source_url)} via ${display_or_dash(discovery.source)}`);
      }
      lines.push(`    first seen: ${discovery.first_seen_at}; last seen: ${discovery.last_seen_at}`);
    }
  }
  if (report.platform_detections.length) {
    lines.push("Platform detection:");
    for (const detection of report.platform_detections) {
      const recaptured = detection.seed_recaptured ? "; seed recaptured" : "";
      lines.push(`  ${detection.platform} via ${detection.detector_id} (${detection.evidence})${recaptured}`);
    }
  }
  return lines.join("\n");
}

export function print_explain(report: ExplainReport, write: (text: string) => void = console.log): void {
  write(render_explain(report));
}
