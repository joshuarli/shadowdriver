import * as fsSync from "node:fs";
import { is_system_error } from "./system_error.ts";
import { DatabaseSync } from "node:sqlite";
import type { SQLOutputValue } from "node:sqlite";
import { resolve } from "node:path";
import { DB_PATH, init_db, transaction } from "./db.ts";
import { profile_key } from "./media.ts";
import { validate_shortid } from "./types.ts";

type Table = "post" | "media" | "profile_post" | "profile_following" | "profile_scrape" | "profile_failure";
const TABLES: readonly Table[] = ["post", "media", "profile_post", "profile_following", "profile_scrape", "profile_failure"];

export class ImportDbError extends Error {}
export class ImportDbConflictError extends ImportDbError {
  constructor(readonly conflicts: readonly string[]) { super(`import-db preflight failed:\n  ${conflicts.join("\n  ")}`); }
}

function exists(db: DatabaseSync, table: Table): boolean {
  return db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?").get(table) !== undefined;
}

function columns(db: DatabaseSync, table: Table): Set<string> { return new Set(db.prepare(`PRAGMA table_info(${table})`).all().map((row) => String(row.name))); }
function count(db: DatabaseSync, table: Table): number { return Number(db.prepare(`SELECT COUNT(*) AS count FROM ${table}`).get()?.count ?? 0); }

function check_database(db: DatabaseSync, label: string, foreign_keys = true): void {
  const quick = db.prepare("PRAGMA quick_check").get();
  if (!quick || Object.values(quick)[0] !== "ok") throw new ImportDbError(`${label} database failed quick_check`);
  if (foreign_keys && db.prepare("PRAGMA foreign_key_check").all().length > 0) throw new ImportDbError(`${label} database failed foreign_key_check`);
}

function validate_source(source: DatabaseSync): void {
  check_database(source, "source");
  const fields = [
    ["post", "shortid", "shortid"], ["post", "username", "username"],
    ["media", "shortid", "shortid"], ["profile_post", "username", "username"],
    ["profile_post", "shortid", "shortid"], ["profile_following", "username", "username"],
    ["profile_following", "followee_username", "username"], ["profile_failure", "username", "username"],
    ["profile_failure", "shortid", "shortid"], ["profile_scrape", "username", "username"],
    ["profile_scrape", "last_shortid", "shortid"], ["profile_scrape", "current_shortid", "shortid"],
  ] as const;
  for (const [table, column, kind] of fields) {
    if (!exists(source, table) || !columns(source, table).has(column)) continue;
    for (const row of source.prepare(`SELECT ${column} AS value FROM ${table} WHERE ${column} IS NOT NULL`).all()) {
      if (typeof row.value !== "string") throw new ImportDbError(`source database contains invalid ${table}.${column}: ${String(row.value)}`);
      try {
        if (kind === "shortid") validate_shortid(row.value);
        else profile_key(row.value);
      } catch { throw new ImportDbError(`source database contains invalid ${table}.${column}: ${row.value}`); }
    }
  }
  for (const table of ["profile_post", "profile_failure"] as const) {
    if (!exists(source, table)) continue;
    const saved = columns(source, table).has("saved") ? "saved" : "0";
    const invalid = source.prepare(`SELECT ${saved} AS saved FROM ${table}
      WHERE typeof(${saved}) <> 'integer' OR ${saved} NOT IN (0,1) LIMIT 1`).get();
    if (invalid) throw new ImportDbError(`source database contains invalid ${table}.saved value: ${String(invalid.saved)}`);
  }
}

function collections(db: DatabaseSync, table: "profile_post" | "profile_failure"): Set<string> {
  if (!exists(db, table)) return new Set();
  const saved = columns(db, table).has("saved") ? "saved" : "0";
  return new Set(db.prepare(`SELECT DISTINCT username,${saved} AS saved FROM ${table}`).all().map((row) => {
    if (row.saved !== 0 && row.saved !== 1) throw new ImportDbError("collection has an invalid saved scope");
    profile_key(String(row.username));
    return `${String(row.username)}\0${Number(row.saved)}`;
  }));
}

function usernames(db: DatabaseSync, table: "profile_following" | "profile_scrape"): Set<string> {
  return exists(db, table) ? new Set(db.prepare(`SELECT DISTINCT username FROM ${table}`).all().map((row) => String(row.username))) : new Set();
}

function preflight(source: DatabaseSync, target: DatabaseSync): void {
  const conflicts: string[] = [];
  const targetCollections = collections(target, "profile_post");
  for (const table of ["profile_post", "profile_failure"] as const) {
    const overlap = [...collections(source, table)].filter((key) => targetCollections.has(key)).sort();
    if (overlap.length) conflicts.push(`${table === "profile_post" ? "profile collections" : "profile failures for existing collections"}: ${overlap.map((key) => { const [username, saved] = key.split("\0"); return `@${username}${saved === "1" ? " saved" : ""}`; }).join(", ")}`);
  }
  for (const table of ["profile_following", "profile_scrape"] as const) {
    const existing = usernames(target, table);
    const overlap = [...usernames(source, table)].filter((name) => existing.has(name)).sort();
    if (overlap.length) conflicts.push(`${table === "profile_following" ? "following lists" : "legacy scan state"}: ${overlap.map((name) => `@${name}`).join(", ")}`);
  }
  if (conflicts.length) throw new ImportDbConflictError(conflicts);
}

function value(row: Record<string, SQLOutputValue>, key: string): SQLOutputValue { return row[key] ?? null; }

/** The source is opened read-only and snapshotted; every imported row belongs to one target transaction. */
export function import_db(source_path: string, target_path = DB_PATH): Record<Table, number> {
  const sourceFile = resolve(source_path.startsWith("~/") ? `${process.env.HOME ?? ""}/${source_path.slice(2)}` : source_path);
  const targetFile = resolve(target_path);
  if (!fsSync.statSync(sourceFile).isFile()) throw new ImportDbError("source database is not a file");
  let targetReal = targetFile;
  try { targetReal = fsSync.realpathSync(targetFile); } catch (error) { if (!(is_system_error(error, "ENOENT"))) throw error; }
  if (fsSync.realpathSync(sourceFile) === targetReal) throw new ImportDbError("source and target database are the same file");
  const source = new DatabaseSync(sourceFile, { readOnly: true });
  let target: DatabaseSync | null = null;
  try {
    source.exec("BEGIN");
    validate_source(source);
    target = init_db(targetFile);
    const db = target;
    check_database(db, "target");
    const before = Object.fromEntries(TABLES.map((table) => [table, count(db, table)])) as Record<Table, number>;
    transaction(db, () => {
      preflight(source, db);
      if (exists(source, "post")) for (const row of source.prepare("SELECT * FROM post").all()) {
        db.prepare(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES (?,?,?,?,?) ON CONFLICT(shortid) DO UPDATE SET
          username=COALESCE(post.username,excluded.username),caption=COALESCE(post.caption,excluded.caption),
          post_type=COALESCE(post.post_type,excluded.post_type),scraped_at=COALESCE(post.scraped_at,excluded.scraped_at)`)
          .run(value(row, "shortid"), value(row, "username"), value(row, "caption"), value(row, "post_type"), value(row, "scraped_at"));
      }
      if (exists(source, "profile_post")) for (const row of source.prepare("SELECT * FROM profile_post").all()) {
        db.prepare("INSERT OR IGNORE INTO post(shortid) VALUES (?)").run(value(row, "shortid"));
        db.prepare("INSERT OR IGNORE INTO profile_post(username,saved,shortid,seen_at,seq) VALUES (?,?,?,?,?)").run(value(row, "username"), value(row, "saved") ?? 0, value(row, "shortid"), value(row, "seen_at"), value(row, "seq"));
      }
      if (exists(source, "media")) for (const row of source.prepare("SELECT * FROM media").all()) {
        db.prepare("INSERT INTO media(shortid,idx,url) VALUES (?,?,?) ON CONFLICT(shortid,idx) DO UPDATE SET url=COALESCE(media.url,excluded.url)").run(value(row, "shortid"), value(row, "idx"), value(row, "url"));
      }
      if (exists(source, "profile_following")) for (const row of source.prepare("SELECT * FROM profile_following").all()) {
        db.prepare("INSERT INTO profile_following(username,followee_username,followee_id,full_name,is_private,profile_pic_url,first_seen_at,last_seen_at,seq,current) VALUES (?,?,?,?,?,?,?,?,?,?)").run(...["username", "followee_username", "followee_id", "full_name", "is_private", "profile_pic_url", "first_seen_at", "last_seen_at", "seq", "current"].map((key) => value(row, key)));
      }
      if (exists(source, "profile_scrape")) for (const row of source.prepare("SELECT * FROM profile_scrape").all()) {
        db.prepare("INSERT INTO profile_scrape(username,last_shortid,updated_at,current_shortid,current_updated_at) VALUES (?,?,?,?,?)").run(...["username", "last_shortid", "updated_at", "current_shortid", "current_updated_at"].map((key) => value(row, key)));
      }
      if (exists(source, "profile_failure")) for (const row of source.prepare("SELECT * FROM profile_failure ORDER BY id").all()) {
        db.prepare(`INSERT INTO profile_failure(username,saved,shortid,stage,reason,failed_at,resolved_at) VALUES (?,?,?,?,?,?,?)
          ON CONFLICT(username,saved,shortid,stage) WHERE resolved_at IS NULL DO UPDATE SET reason=excluded.reason,failed_at=excluded.failed_at`)
          .run(value(row, "username"), value(row, "saved") ?? 0, value(row, "shortid"), value(row, "stage"), value(row, "reason"), value(row, "failed_at"), value(row, "resolved_at"));
      }
      check_database(db, "target");
    });
    db.exec("PRAGMA wal_checkpoint(PASSIVE)");
    return Object.fromEntries(TABLES.map((table) => [table, count(db, table) - before[table]])) as Record<Table, number>;
  } finally { target?.close(); source.close(); }
}
