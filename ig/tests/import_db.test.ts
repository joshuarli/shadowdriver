import { node_make_temp_dir, node_read_file_info, node_remove } from "./support.ts";
import { DatabaseSync } from "node:sqlite";
import { init_db } from "../src/db.ts";
import { ImportDbConflictError, ImportDbError, import_db } from "../src/import_db.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

test("database import copies memberships, media, failures, following, and scan state in one transaction", async () => {
  const directory = await node_make_temp_dir();
  const source_path = `${directory}/source.db`;
  const target_path = `${directory}/target.db`;
  const source = init_db(source_path);
  source.exec(`INSERT INTO post VALUES('POST1','alice','caption','image',10);
    INSERT INTO profile_post VALUES('alice',0,'POST1',1,0);
    INSERT INTO media VALUES('POST1',0,'https://cdn/image.jpg');
    INSERT INTO profile_following VALUES('alice','bob','1','Bob',0,'',1,2,0,1);
    INSERT INTO profile_scrape VALUES('alice','POST1',11,'POST2',22);
    INSERT INTO profile_failure(username,saved,shortid,stage,reason,failed_at) VALUES('alice',0,'POST1','scan_direct','failed',1);`);
  source.close();
  const counts = import_db(source_path, target_path);
  assert(counts.post === 1 && counts.media === 1 && counts.profile_post === 1);
  assert(counts.profile_following === 1 && counts.profile_scrape === 1 && counts.profile_failure === 1);
  const target = init_db(target_path);
  try {
    assert(target.prepare("SELECT caption FROM post WHERE shortid='POST1'").get()?.caption === "caption");
    assert(target.prepare("SELECT username,saved FROM profile_post").get()?.saved === 0);
    assert(target.prepare("SELECT followee_username FROM profile_following").get()?.followee_username === "bob");
    assert(JSON.stringify(target.prepare("SELECT username,last_shortid,updated_at,current_shortid,current_updated_at FROM profile_scrape").get()) === JSON.stringify({ username: "alice", last_shortid: "POST1", updated_at: 11, current_shortid: "POST2", current_updated_at: 22 }));
    assert(target.prepare("SELECT stage FROM profile_failure").get()?.stage === "scan_direct");
  } finally { target.close(); }
});

test("database import rejects collection conflicts before copying and preserves target metadata", async () => {
  const directory = await node_make_temp_dir();
  const source_path = `${directory}/source.db`;
  const target_path = `${directory}/target.db`;
  const source = init_db(source_path);
  source.exec("INSERT INTO post VALUES('POST1','alice','source','image',10); INSERT INTO profile_post VALUES('alice',0,'POST1',1,0)");
  source.close();
  const target = init_db(target_path);
  target.exec("INSERT INTO post VALUES('POST1','alice','target','image',20); INSERT INTO profile_post VALUES('alice',0,'POST1',2,0)");
  target.close();
  let rejected = false;
  try { import_db(source_path, target_path); }
  catch (error) { rejected = error instanceof ImportDbConflictError; }
  assert(rejected);
  const check = init_db(target_path);
  try { assert(check.prepare("SELECT caption FROM post WHERE shortid='POST1'").get()?.caption === "target"); }
  finally { check.close(); }
});

test("database import validates identifiers and saved values before creating the target", async () => {
  for (const setup of [
    `CREATE TABLE post(shortid TEXT PRIMARY KEY,username TEXT,caption TEXT,post_type TEXT,scraped_at INTEGER);
     INSERT INTO post VALUES('../bad','alice',NULL,'image',1);`,
    `CREATE TABLE post(shortid TEXT PRIMARY KEY,username TEXT,caption TEXT,post_type TEXT,scraped_at INTEGER);
     CREATE TABLE profile_post(username TEXT,saved INTEGER,shortid TEXT,seen_at INTEGER,seq INTEGER);
     INSERT INTO profile_post VALUES('alice',2,'POST1',1,0);`,
  ]) {
    const directory = await node_make_temp_dir();
    const source_path = `${directory}/source.db`;
    const target_path = `${directory}/target.db`;
    const source = new DatabaseSync(source_path);
    source.exec(setup);
    source.close();
    let rejected = false;
    try { import_db(source_path, target_path); }
    catch (error) { rejected = error instanceof ImportDbError; }
    assert(rejected);
    assert(await node_read_file_info(target_path).then(() => false, () => true), "invalid source created the target database");
  }
});

test("database import rejects damaged foreign keys and identical source and target", async () => {
  const directory = await node_make_temp_dir();
  const path = `${directory}/source.db`;
  const source = new DatabaseSync(path);
  source.exec("PRAGMA foreign_keys=OFF; CREATE TABLE post(shortid TEXT PRIMARY KEY); CREATE TABLE media(shortid TEXT REFERENCES post(shortid),idx INTEGER,url TEXT); INSERT INTO media VALUES('MISSING',0,'x');");
  source.close();
  let foreign_key_rejected = false;
  try { import_db(path, `${directory}/target.db`); }
  catch (error) { foreign_key_rejected = error instanceof ImportDbError; }
  assert(foreign_key_rejected);
  let same_file_rejected = false;
  try { import_db(path, path); }
  catch (error) { same_file_rejected = error instanceof ImportDbError; }
  assert(same_file_rejected);
});

test("database import keeps target state unchanged when saved scope is invalid in its source snapshot", async () => {
  const directory = await node_make_temp_dir();
  const source_path = `${directory}/source.db`;
  const target_path = `${directory}/target.db`;
  const source = new DatabaseSync(source_path);
  source.exec(`CREATE TABLE post(shortid TEXT PRIMARY KEY,username TEXT,caption TEXT,post_type TEXT,scraped_at INTEGER);
    CREATE TABLE profile_post(username TEXT,saved INTEGER,shortid TEXT,seen_at INTEGER,seq INTEGER);
    INSERT INTO post VALUES('POST1','alice','source','image',1);
    INSERT INTO profile_post VALUES('alice',2,'POST1',1,0);`);
  source.close();
  const target = init_db(target_path);
  target.exec("INSERT INTO post VALUES('KEEP1','owner','keep','image',1)");
  target.close();
  let rejected = false;
  try { import_db(source_path, target_path); }
  catch (error) { rejected = error instanceof ImportDbError; }
  assert(rejected);
  const check = init_db(target_path);
  try {
    assert(JSON.stringify(check.prepare("SELECT shortid,caption FROM post ORDER BY shortid").all()) === JSON.stringify([{ shortid: "KEEP1", caption: "keep" }]));
    assert(check.prepare("SELECT COUNT(*) AS count FROM profile_post").get()?.count === 0);
  } finally { check.close(); await node_remove(directory, { recursive: true }); }
});
