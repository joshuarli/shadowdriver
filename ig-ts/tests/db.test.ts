import { node_make_temp_dir, node_mkdir, node_remove, node_write_file } from "./support.ts";
import { DatabaseSync } from "node:sqlite";
import { clear_failure, init_db, is_done, record_failure, save_profile_shortids, stored_post, upsert_post } from "../src/db.ts";
import { media_path } from "../src/media.ts";
import type { ProfileScope } from "../src/types.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

function equal<T>(actual: T, expected: T): void {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw new Error(`expected ${JSON.stringify(expected)}, received ${JSON.stringify(actual)}`);
}

async function temp_path(): Promise<string> {
  const directory = await node_make_temp_dir();
  return `${directory}/instagram.db`;
}

test("database schema supports scoped membership and migrations from the legacy schema", async () => {
  const path = await temp_path();
  const old = new DatabaseSync(path);
  old.exec(`CREATE TABLE post(shortid TEXT PRIMARY KEY,username TEXT,caption TEXT,post_type TEXT,scraped_at INTEGER) WITHOUT ROWID;
    INSERT INTO post VALUES('POST1','alice',NULL,'image',1);
    CREATE TABLE profile_post(username TEXT NOT NULL,shortid TEXT NOT NULL REFERENCES post(shortid),seen_at INTEGER NOT NULL,seq INTEGER NOT NULL,PRIMARY KEY(username,shortid)) WITHOUT ROWID;
    INSERT INTO profile_post VALUES('alice','POST1',10,3);`);
  old.close();
  const db = init_db(path);
  try {
    equal(db.prepare("SELECT username,saved,shortid,seen_at,seq FROM profile_post").all().map((row) => Object.values(row)), [["alice", 0, "POST1", 10, 3]]);
    assert(String(db.prepare("SELECT sql FROM sqlite_master WHERE name='profile_post'").get()?.sql).includes("CHECK(saved IN (0,1))"));
    assert(db.prepare("SELECT 1 FROM sqlite_master WHERE name='profile_post_old'").get() === undefined);
    db.prepare("INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES ('alice',2,'POST1',11,4)").run();
    throw new Error("saved scope accepted an invalid value");
  } catch (error) {
    assert(!(error instanceof Error && error.message === "saved scope accepted an invalid value"));
  } finally { db.close(); }
});

test("database migration recovers memberships from a stranded old table", async () => {
  const path = await temp_path();
  const old = new DatabaseSync(path);
  old.exec(`CREATE TABLE post(shortid TEXT PRIMARY KEY,username TEXT,caption TEXT,post_type TEXT,scraped_at INTEGER) WITHOUT ROWID;
    INSERT INTO post VALUES('POST1','alice',NULL,'image',1);
    CREATE TABLE profile_post(username TEXT NOT NULL,saved INTEGER NOT NULL DEFAULT 0,shortid TEXT NOT NULL REFERENCES post(shortid),seen_at INTEGER NOT NULL,seq INTEGER NOT NULL,PRIMARY KEY(username,saved,shortid)) WITHOUT ROWID;
    INSERT INTO profile_post VALUES('alice',0,'POST1',11,4);
    CREATE TABLE profile_post_old(username TEXT NOT NULL,saved INTEGER NOT NULL DEFAULT 0,shortid TEXT NOT NULL REFERENCES post(shortid),seen_at INTEGER NOT NULL,seq INTEGER NOT NULL,PRIMARY KEY(username,shortid)) WITHOUT ROWID;
    INSERT INTO profile_post_old VALUES('alice',1,'POST1',10,3);`);
  old.close();
  const db = init_db(path);
  try {
    equal(db.prepare("SELECT username,saved,shortid,seen_at,seq FROM profile_post ORDER BY saved").all().map((row) => Object.values(row)), [
      ["alice", 0, "POST1", 11, 4], ["alice", 1, "POST1", 10, 3],
    ]);
    assert(db.prepare("SELECT 1 FROM sqlite_master WHERE name IN ('profile_post_old','profile_post_rebuild')").get() === undefined);
  } finally { db.close(); }
});

test("invalid saved scope aborts migration without changing the old table", async () => {
  const path = await temp_path();
  const old = new DatabaseSync(path);
  old.exec(`CREATE TABLE post(shortid TEXT PRIMARY KEY,username TEXT,caption TEXT,post_type TEXT,scraped_at INTEGER) WITHOUT ROWID;
    INSERT INTO post VALUES('POST1','alice',NULL,'image',1);
    CREATE TABLE profile_post(username TEXT NOT NULL,saved INTEGER NOT NULL DEFAULT 0,shortid TEXT NOT NULL REFERENCES post(shortid),seen_at INTEGER NOT NULL,seq INTEGER NOT NULL,PRIMARY KEY(username,saved,shortid)) WITHOUT ROWID;
    INSERT INTO profile_post VALUES('alice',2,'POST1',10,3);`);
  old.close();
  let rejected = false;
  try { init_db(path).close(); }
  catch (error) { rejected = String(error).includes("invalid saved membership"); }
  assert(rejected, "invalid saved scope was not rejected");
  const check = new DatabaseSync(path);
  try {
    equal(check.prepare("SELECT username,saved,shortid FROM profile_post").all().map((row) => Object.values(row)), [["alice", 2, "POST1"]]);
    assert(check.prepare("SELECT 1 FROM sqlite_master WHERE name='profile_post_old'").get() === undefined);
  } finally { check.close(); }
});

test("foreign-key copy failure rolls the membership migration back", async () => {
  const path = await temp_path();
  const old = new DatabaseSync(path);
  old.exec(`PRAGMA foreign_keys=OFF;
    CREATE TABLE post(shortid TEXT PRIMARY KEY,username TEXT,caption TEXT,post_type TEXT,scraped_at INTEGER) WITHOUT ROWID;
    CREATE TABLE profile_post(username TEXT NOT NULL,shortid TEXT NOT NULL REFERENCES post(shortid),seen_at INTEGER NOT NULL,seq INTEGER NOT NULL,PRIMARY KEY(username,shortid)) WITHOUT ROWID;
    INSERT INTO profile_post VALUES('alice','MISSING1',10,3);`);
  old.close();
  let rejected = false;
  try { init_db(path).close(); } catch { rejected = true; }
  assert(rejected);
  const check = new DatabaseSync(path);
  try {
    equal(check.prepare("SELECT username,shortid FROM profile_post").all().map((row) => Object.values(row)), [["alice", "MISSING1"]]);
    assert(check.prepare("SELECT 1 FROM sqlite_master WHERE name='profile_post_old'").get() === undefined);
  } finally { check.close(); }
});

test("failure migration validates scope and consolidates unresolved duplicates", async () => {
  const path = await temp_path();
  const old = new DatabaseSync(path);
  old.exec(`CREATE TABLE post(shortid TEXT PRIMARY KEY) WITHOUT ROWID;
    CREATE TABLE profile_failure(id INTEGER PRIMARY KEY,username TEXT NOT NULL,saved INTEGER NOT NULL DEFAULT 0,shortid TEXT NOT NULL,stage TEXT NOT NULL,reason TEXT NOT NULL,failed_at INTEGER NOT NULL,resolved_at INTEGER);
    INSERT INTO profile_failure VALUES(1,'alice',0,'POST1','scan','old',10,NULL);
    INSERT INTO profile_failure VALUES(2,'alice',0,'POST1','scan','new',20,NULL);`);
  old.close();
  const db = init_db(path);
  try {
    equal(db.prepare("SELECT id,resolved_at FROM profile_failure ORDER BY id").all().map((row) => Object.values(row)), [[1, 10], [2, null]]);
    let invalid_rejected = false;
    try { db.prepare("INSERT INTO profile_failure(username,saved,shortid,stage,reason,failed_at) VALUES('alice',2,'POST1','scan','bad',30)").run(); }
    catch { invalid_rejected = true; }
    assert(invalid_rejected, "profile_failure accepted an invalid saved scope");
  } finally { db.close(); }
});

test("invalid failure scope aborts migration without changing the old table", async () => {
  const path = await temp_path();
  const old = new DatabaseSync(path);
  old.exec(`CREATE TABLE post(shortid TEXT PRIMARY KEY) WITHOUT ROWID;
    CREATE TABLE profile_failure(id INTEGER PRIMARY KEY,username TEXT NOT NULL,saved INTEGER NOT NULL,shortid TEXT NOT NULL,stage TEXT NOT NULL,reason TEXT NOT NULL,failed_at INTEGER NOT NULL,resolved_at INTEGER);
    INSERT INTO profile_failure VALUES(1,'alice',2,'POST1','scan','bad',10,NULL);`);
  old.close();
  let rejected = false;
  try { init_db(path).close(); } catch { rejected = true; }
  assert(rejected);
  const check = new DatabaseSync(path);
  try {
    equal(check.prepare("SELECT username,saved,shortid FROM profile_failure").all().map((row) => Object.values(row)), [["alice", 2, "POST1"]]);
    assert(check.prepare("SELECT 1 FROM sqlite_master WHERE name='profile_failure_old'").get() === undefined);
  } finally { check.close(); }
});

test("completion checks metadata presence and nonempty files while accepting sparse rows and legacy paths", async () => {
  const db = init_db(":memory:");
  const directory = await node_make_temp_dir();
  const scope: ProfileScope = { username: "alice", saved: "profile" };
  try {
    db.exec("INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('POST1','alice','carousel',NULL)");
    db.exec("INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0)");
    db.prepare("INSERT INTO media(shortid,idx,url) VALUES('POST1',2,'https://cdn/image.jpg')").run();
    const file = media_path("POST1", "carousel", 2, 1, directory, "https://cdn/image.jpg", "alice");
    await node_mkdir(`${directory}/by-profile/alice`, { recursive: true });
    await node_write_file(file, new Uint8Array([1]));
    assert(is_done(db, "POST1", directory, scope));
    await node_remove(file);
    const legacy = media_path("POST1", "carousel", 2, 1, directory, "https://cdn/image.jpg");
    await node_mkdir(`${directory}/t1`, { recursive: true });
    await node_write_file(legacy, new Uint8Array([1]));
    assert(is_done(db, "POST1", directory, scope));
    await node_write_file(legacy, new Uint8Array());
    assert(!is_done(db, "POST1", directory, scope));
    db.exec(`INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('LEGACY1','alice','legacy',NULL);
      INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'LEGACY1',1,1);
      INSERT INTO media VALUES('LEGACY1',0,'https://cdn/video.mp4');`);
    const inferred_video = media_path("LEGACY1", null, 0, 1, directory, "https://cdn/video.mp4", "alice");
    await node_write_file(inferred_video, new Uint8Array([1]));
    assert(is_done(db, "LEGACY1", directory, scope));
  } finally { db.close(); }
});

test("profile scopes preserve saved membership and scan order", () => {
  const db = init_db(":memory:");
  try {
    equal(save_profile_shortids(db, { username: "alice", saved: "profile" }, ["POST1", "POST2"]), 2);
    equal(save_profile_shortids(db, { username: "alice", saved: "saved" }, ["POST2"]), 1);
    equal(db.prepare("SELECT username,saved,shortid,seq FROM profile_post ORDER BY saved,seq").all().map((row) => Object.values(row)), [
      ["alice", 0, "POST1", 0], ["alice", 0, "POST2", 1], ["alice", 1, "POST2", 0],
    ]);
  } finally { db.close(); }
});

test("repeated failures update one open record and cleared failures remain historical", () => {
  const db = init_db(":memory:");
  const scope: ProfileScope = { username: "alice", saved: "profile" };
  try {
    record_failure(db, scope, "POST1", new Error("first attempt"));
    const first = Number(db.prepare("SELECT failed_at FROM profile_failure WHERE shortid='POST1'").get()?.failed_at);
    record_failure(db, scope, "POST1", new Error("second attempt"));
    const open = db.prepare("SELECT id,reason,failed_at,resolved_at FROM profile_failure WHERE shortid='POST1'").all();
    assert(open.length === 1 && open[0]?.reason === "Error: second attempt" && Number(open[0]?.failed_at) >= first && open[0]?.resolved_at === null);
    clear_failure(db, scope, "POST1");
    record_failure(db, scope, "POST1", new Error("third attempt"));
    assert(db.prepare("SELECT COUNT(*) AS count FROM profile_failure WHERE shortid='POST1'").get()?.count === 2);
    assert(db.prepare("SELECT COUNT(*) AS count FROM profile_failure WHERE shortid='POST1' AND resolved_at IS NULL").get()?.count === 1);
  } finally { db.close(); }
});

test("post upsert replaces metadata, removes excess media rows, and rejects placeholders", () => {
  const db = init_db(":memory:");
  try {
    upsert_post(db, { shortid: "POST1", username: "alice", caption: "first", post_type: "carousel", media_urls: ["https://cdn/one.jpg", "https://cdn/two.mp4"] });
    assert(stored_post(db, "POST1")?.media_urls.length === 2);
    upsert_post(db, { shortid: "POST1", username: "owner", caption: "updated", post_type: "image", media_urls: ["https://cdn/new.jpg"] });
    assert(db.prepare("SELECT username,caption,post_type FROM post WHERE shortid='POST1'").get()?.caption === "updated");
    assert(db.prepare("SELECT COUNT(*) AS count FROM media WHERE shortid='POST1'").get()?.count === 1);
    assert(stored_post(db, "POST1")?.post_type === "image");
    db.prepare("UPDATE media SET url='https://cdn/rsrc.php?x=1' WHERE shortid='POST1'").run();
    assert(stored_post(db, "POST1") === null);
    assert(stored_post(db, "MISSING") === null);
  } finally { db.close(); }
});
