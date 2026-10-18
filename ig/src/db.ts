import { DatabaseSync } from "node:sqlite";
import { media_path, nonempty_file, profile_key, MEDIA_DIR } from "./media.ts";
import type { ProfileScope, ScrapedPost } from "./types.ts";
import { is_post_type, now, text, validate_shortid } from "./types.ts";

export const DB_PATH = "instagram.db";

function table_exists(db: DatabaseSync, name: string): boolean {
  return db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?").get(name) !== undefined;
}

function table_columns(db: DatabaseSync, name: string): Array<Record<string, unknown>> {
  return db.prepare(`PRAGMA table_info(${name})`).all();
}

function compact_table_sql(db: DatabaseSync, name: string): string {
  const sql = db.prepare("SELECT sql FROM sqlite_master WHERE type='table' AND name=?").get(name)?.sql;
  return typeof sql === "string" ? sql.toLowerCase().replace(/[\s\"`\[\]]/g, "") : "";
}

function copy_profile_post(db: DatabaseSync, table: "profile_post_old" | "profile_post_rebuild"): void {
  const cols = new Set(table_columns(db, table).map((row) => String(row.name)));
  const saved = cols.has("saved") ? "saved" : "0";
  const invalid = db.prepare(`SELECT ${saved} AS saved FROM ${table}
    WHERE typeof(${saved}) <> 'integer' OR ${saved} NOT IN (0,1) LIMIT 1`).get();
  if (invalid) throw new Error(`${table} has invalid saved membership: ${String(invalid.saved)}`);
  db.exec(`INSERT INTO profile_post(username,saved,shortid,seen_at,seq)
    SELECT username,${saved},shortid,seen_at,seq FROM ${table}
    WHERE true ORDER BY username,seq,shortid
    ON CONFLICT(username,saved,shortid) DO NOTHING`);
}

function migrate_profile_post(db: DatabaseSync): void {
  const cols = table_columns(db, "profile_post");
  const primary_key = cols.filter((row) => Number(row.pk) > 0)
    .sort((left, right) => Number(left.pk) - Number(right.pk)).map((row) => String(row.name));
  const needs_migration = !cols.some((row) => row.name === "saved") || primary_key.join(",") !== "username,saved,shortid" ||
    !compact_table_sql(db, "profile_post").includes("check(savedin(0,1))");
  const old_table_exists = table_exists(db, "profile_post_old");
  if (!old_table_exists && !needs_migration) return;

  db.exec("BEGIN IMMEDIATE");
  try {
    if (needs_migration) {
      if (old_table_exists) {
        if (table_exists(db, "profile_post_rebuild")) throw new Error("cannot rebuild profile_post while profile_post_rebuild exists");
        db.exec("ALTER TABLE profile_post RENAME TO profile_post_rebuild");
      } else {
        db.exec("ALTER TABLE profile_post RENAME TO profile_post_old");
      }
      db.exec(`CREATE TABLE profile_post (
        username TEXT NOT NULL, saved INTEGER NOT NULL DEFAULT 0 CHECK(saved IN (0,1)),
        shortid TEXT NOT NULL REFERENCES post(shortid), seen_at INTEGER NOT NULL, seq INTEGER NOT NULL,
        PRIMARY KEY(username,saved,shortid)
      ) WITHOUT ROWID`);
      if (old_table_exists) {
        copy_profile_post(db, "profile_post_rebuild");
        copy_profile_post(db, "profile_post_old");
        db.exec("DROP TABLE profile_post_old; DROP TABLE profile_post_rebuild");
      } else {
        copy_profile_post(db, "profile_post_old");
        db.exec("DROP TABLE profile_post_old");
      }
    } else {
      copy_profile_post(db, "profile_post_old");
      db.exec("DROP TABLE profile_post_old");
    }
    db.exec("COMMIT");
  } catch (error) {
    db.exec("ROLLBACK");
    throw error;
  }
}

function migrate_profile_failure(db: DatabaseSync): void {
  if (compact_table_sql(db, "profile_failure").includes("check(savedin(0,1))")) return;
  if (table_exists(db, "profile_failure_old")) throw new Error("cannot migrate profile_failure while profile_failure_old exists");
  const cols = new Set(table_columns(db, "profile_failure").map((row) => String(row.name)));
  const saved = cols.has("saved") ? "saved" : "0";
  const invalid = db.prepare(`SELECT ${saved} AS saved FROM profile_failure
    WHERE typeof(${saved}) <> 'integer' OR ${saved} NOT IN (0,1) LIMIT 1`).get();
  if (invalid) throw new Error(`profile_failure has invalid saved membership: ${String(invalid.saved)}`);
  db.exec("BEGIN IMMEDIATE");
  try {
    db.exec("ALTER TABLE profile_failure RENAME TO profile_failure_old");
    db.exec(`CREATE TABLE profile_failure (
      id INTEGER PRIMARY KEY, username TEXT NOT NULL, saved INTEGER NOT NULL DEFAULT 0 CHECK(saved IN (0,1)),
      shortid TEXT NOT NULL, stage TEXT NOT NULL, reason TEXT NOT NULL, failed_at INTEGER NOT NULL, resolved_at INTEGER
    )`);
    db.exec(`INSERT INTO profile_failure(id,username,saved,shortid,stage,reason,failed_at,resolved_at)
      SELECT id,username,${saved},shortid,stage,reason,failed_at,resolved_at FROM profile_failure_old`);
    db.exec("DROP TABLE profile_failure_old; COMMIT");
  } catch (error) {
    db.exec("ROLLBACK");
    throw error;
  }
}

export function init_db(path = DB_PATH): DatabaseSync {
  const db = new DatabaseSync(path);
  try {
    db.exec(`PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;
      CREATE TABLE IF NOT EXISTS post (
        shortid TEXT PRIMARY KEY, username TEXT, caption TEXT, post_type TEXT, scraped_at INTEGER
      ) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS profile_post (
        username TEXT NOT NULL, saved INTEGER NOT NULL DEFAULT 0 CHECK(saved IN (0,1)),
        shortid TEXT NOT NULL REFERENCES post(shortid), seen_at INTEGER NOT NULL, seq INTEGER NOT NULL,
        PRIMARY KEY(username, saved, shortid)
      ) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS media (
        shortid TEXT NOT NULL REFERENCES post(shortid), idx INTEGER NOT NULL, url TEXT,
        PRIMARY KEY(shortid, idx)
      ) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS profile_following (
        username TEXT NOT NULL, followee_username TEXT NOT NULL, followee_id TEXT, full_name TEXT,
        is_private INTEGER NOT NULL DEFAULT 0, profile_pic_url TEXT, first_seen_at INTEGER NOT NULL,
        last_seen_at INTEGER NOT NULL, seq INTEGER NOT NULL, current INTEGER NOT NULL DEFAULT 1,
        PRIMARY KEY(username, followee_username)
      ) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS profile_scrape (
        username TEXT PRIMARY KEY, last_shortid TEXT, updated_at INTEGER,
        current_shortid TEXT, current_updated_at INTEGER
      );
      CREATE TABLE IF NOT EXISTS profile_failure (
        id INTEGER PRIMARY KEY, username TEXT NOT NULL, saved INTEGER NOT NULL DEFAULT 0 CHECK(saved IN (0,1)),
        shortid TEXT NOT NULL, stage TEXT NOT NULL, reason TEXT NOT NULL,
        failed_at INTEGER NOT NULL, resolved_at INTEGER
      );`);
    migrate_profile_post(db);
    migrate_profile_failure(db);
    db.exec(`UPDATE profile_failure SET resolved_at=failed_at WHERE resolved_at IS NULL AND id NOT IN (
        SELECT MAX(id) FROM profile_failure WHERE resolved_at IS NULL GROUP BY username,saved,shortid,stage
      );
      DROP INDEX IF EXISTS profile_failure_pending_idx;
      CREATE INDEX profile_failure_pending_idx ON profile_failure(username,saved,shortid,resolved_at);
      DROP INDEX IF EXISTS profile_failure_open_unique_idx;
      CREATE UNIQUE INDEX profile_failure_open_unique_idx
        ON profile_failure(username,saved,shortid,stage) WHERE resolved_at IS NULL;`);
    return db;
  } catch (error) { db.close(); throw error; }
}

/** All writes within a transaction are synchronous, so concurrent jobs cannot interleave them. */
export function transaction<A>(db: DatabaseSync, operation: () => A & (A extends PromiseLike<unknown> ? never : unknown)): A {
  db.exec("BEGIN IMMEDIATE");
  try { const result = operation(); db.exec("COMMIT"); return result; }
  catch (error) { db.exec("ROLLBACK"); throw error; }
}

export function saved_int(scope: ProfileScope): 0 | 1 { return scope.saved === "saved" ? 1 : 0; }

export function scanned_shortids(db: DatabaseSync, scope: ProfileScope): string[] {
  return db.prepare("SELECT shortid FROM profile_post WHERE username=? AND saved=? ORDER BY seq,shortid")
    .all(scope.username, saved_int(scope)).map((row) => String(row.shortid));
}

export function collection_scopes(db: DatabaseSync, saved_only = false): ProfileScope[] {
  return db.prepare(`SELECT DISTINCT username,saved FROM profile_post ${saved_only ? "WHERE saved=1" : ""} ORDER BY username,saved`)
    .all().map((row) => {
      if (row.saved !== 0 && row.saved !== 1) throw new Error("stored collection has an invalid saved scope");
      return { username: String(row.username), saved: row.saved === 1 ? "saved" : "profile" };
    });
}

export function is_done(db: DatabaseSync, shortid: string, media_dir = MEDIA_DIR, scope: ProfileScope | null = null): boolean {
  const row = scope === null
    ? db.prepare("SELECT username,post_type FROM post WHERE shortid=?").get(shortid)
    : db.prepare(`SELECT p.username,p.post_type FROM post p JOIN profile_post pp ON pp.shortid=p.shortid
        WHERE p.shortid=? AND pp.username=? AND pp.saved=?`).get(shortid, scope.username, saved_int(scope));
  if (!row || row.post_type === null || row.post_type === undefined) return false;
  const post_type = is_post_type(row.post_type) ? row.post_type : null;
  const media = db.prepare("SELECT idx,url FROM media WHERE shortid=? ORDER BY idx").all(shortid);
  if (media.length === 0) return false;
  const key = scope === null ? text(row.username) : profile_key(scope.username, scope.saved);
  return media.every((item) => {
    const path = media_path(shortid, post_type, Number(item.idx), media.length, media_dir, text(item.url), key);
    const legacy = media_path(shortid, post_type, Number(item.idx), media.length, media_dir, text(item.url));
    return nonempty_file(path) || nonempty_file(legacy);
  });
}

export function stored_post(db: DatabaseSync, shortid: string): ScrapedPost | null {
  const row = db.prepare("SELECT username,caption,post_type FROM post WHERE shortid=?").get(shortid);
  if (!row || !is_post_type(row.post_type)) return null;
  const rows = db.prepare("SELECT idx,url FROM media WHERE shortid=? ORDER BY idx").all(shortid);
  if (rows.length === 0 || rows.some((item, index) => Number(item.idx) !== index || typeof item.url !== "string" || !item.url || /(?:rsrc\.php|\/null\.(?:jpg|png|gif|webp))(?:$|[?#])/.test(item.url))) return null;
  return { shortid, username: text(row.username), caption: text(row.caption), post_type: row.post_type, media_urls: rows.map((item) => String(item.url)) };
}

export function upsert_post(db: DatabaseSync, post: ScrapedPost): void {
  validate_shortid(post.shortid);
  db.prepare(`INSERT INTO post(shortid,username,caption,post_type,scraped_at) VALUES (?,?,?,?,?) ON CONFLICT(shortid) DO UPDATE SET
      username=excluded.username,caption=excluded.caption,post_type=excluded.post_type,scraped_at=excluded.scraped_at`)
    .run(post.shortid, post.username, post.caption, post.post_type, now());
  db.prepare("DELETE FROM media WHERE shortid=? AND idx>=?").run(post.shortid, post.media_urls.length);
  const insert = db.prepare(`INSERT INTO media(shortid,idx,url) VALUES (?,?,?) ON CONFLICT(shortid,idx) DO UPDATE SET url=excluded.url`);
  post.media_urls.forEach((url, idx) => insert.run(post.shortid, idx, url));
}

export function add_profile_post(db: DatabaseSync, scope: ProfileScope, shortid: string, seq?: number): number {
  const order = seq ?? Number(db.prepare("SELECT COALESCE(MAX(seq)+1,0) AS seq FROM profile_post WHERE username=? AND saved=?").get(scope.username, saved_int(scope))?.seq);
  return Number(db.prepare("INSERT OR IGNORE INTO profile_post(username,saved,shortid,seen_at,seq) VALUES (?,?,?,?,?)").run(scope.username, saved_int(scope), shortid, now(), order).changes);
}

export function save_profile_shortids(db: DatabaseSync, scope: ProfileScope, shortids: readonly string[]): number {
  return transaction(db, () => {
    let inserted = 0;
    for (const shortid of shortids) {
      validate_shortid(shortid);
      db.prepare("INSERT OR IGNORE INTO post(shortid) VALUES (?)").run(shortid);
      inserted += add_profile_post(db, scope, shortid);
    }
    return inserted;
  });
}

export function save_profile_metadata(db: DatabaseSync, scope: ProfileScope, posts: readonly ScrapedPost[]): number {
  return transaction(db, () => {
    let inserted = 0;
    for (const post of posts) {
      upsert_post(db, { ...post, username: post.username ?? scope.username });
      inserted += add_profile_post(db, scope, post.shortid);
    }
    return inserted;
  });
}

export function record_failure(db: DatabaseSync, scope: ProfileScope, shortid: string, error: unknown): void {
  const reason = (error instanceof Error ? `${error.name}: ${error.message}` : String(error)).slice(0, 4000);
  db.prepare(`INSERT INTO profile_failure(username,saved,shortid,stage,reason,failed_at) VALUES (?,?,?,'scan_direct',?,?)
    ON CONFLICT(username,saved,shortid,stage) WHERE resolved_at IS NULL
    DO UPDATE SET reason=excluded.reason,failed_at=excluded.failed_at`).run(scope.username, saved_int(scope), shortid, reason, now());
}

export function clear_failure(db: DatabaseSync, scope: ProfileScope, shortid: string): void {
  db.prepare("UPDATE profile_failure SET resolved_at=? WHERE username=? AND saved=? AND shortid=? AND resolved_at IS NULL")
    .run(now(), scope.username, saved_int(scope), shortid);
}
