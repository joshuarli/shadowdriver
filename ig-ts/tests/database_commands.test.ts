import { node_make_temp_dir, node_mkdir, node_read_file_info, node_remove, node_write_file } from "./support.ts";
import { init_db, save_profile_shortids } from "../src/db.ts";
import { info, remove_profile } from "../src/database_commands.ts";
import { media_path } from "../src/media.ts";
import { dirname, join } from "node:path";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

async function capture<A>(operation: () => A): Promise<{ result: A; lines: string[] }> {
  const lines: string[] = [];
  const original = console.log;
  console.log = (...values: unknown[]) => { lines.push(values.join(" ")); };
  try { return { result: operation(), lines }; }
  finally { console.log = original; }
}

test("info reports rows, media types, following, completion colors, and normal usernames", async () => {
  const db = init_db(":memory:");
  const media_dir = await node_make_temp_dir();
  try {
    save_profile_shortids(db, { username: "alice", saved: "profile" }, ["POST1", "POST2"]);
    db.exec(`UPDATE post SET username='alice',post_type='image',scraped_at=1 WHERE shortid='POST1';
      INSERT INTO media VALUES('POST1',0,'https://cdn/image.jpg'),('POST2',0,'https://cdn/image2.jpg');
      UPDATE post SET username='alice',post_type='image',scraped_at=1 WHERE shortid='POST2';
      INSERT INTO profile_following(username,followee_username,first_seen_at,last_seen_at,seq,current) VALUES('alice','bob',1,1,0,1);`);
    const path = media_path("POST1", "image", 0, 1, media_dir, "https://cdn/image.jpg", "alice");
    await node_mkdir(`${media_dir}/by-profile/alice`, { recursive: true });
    await node_write_file(path, new Uint8Array([1]));
    await node_write_file(media_path("POST2", "image", 0, 1, media_dir, "https://cdn/image2.jpg", "alice"), new Uint8Array([1]));
    const output = await capture(() => info(db, media_dir, true));
    assert(output.lines[0]?.startsWith("profile") && output.lines[0]?.includes("posts") && output.lines[0]?.includes("follow"));
    const completed_row = `\x1b[32m${"@alice".padEnd(24)} ${"2".padStart(6)} ${"2".padStart(6)} ${"1".padStart(7)}  ${"2".padStart(5)} ${"0".padStart(5)} ${"0".padStart(5)}\x1b[0m`;
    assert(output.lines.includes(completed_row));
    const usernames = await capture(() => info(db, media_dir, false, true));
    assert(usernames.lines[0] === "@alice");
    const usernames_with_images = await capture(() => info(db, media_dir, true, true));
    assert(JSON.stringify(usernames_with_images.lines) === JSON.stringify(["@alice"]));
  } finally { db.close(); }
});

test("remove preserves metadata shared by another collection and deletes orphaned saved stubs", async () => {
  const db = init_db(":memory:");
  const media_dir = await node_make_temp_dir();
  try {
    db.exec(`INSERT INTO post VALUES('POST1','owner','caption','image',1);
      INSERT INTO profile_post VALUES('alice',0,'POST1',1,0),('bob',0,'POST1',1,0);
      INSERT INTO media VALUES('POST1',0,'https://cdn/image.jpg');
      INSERT INTO profile_failure(username,saved,shortid,stage,reason,failed_at) VALUES('alice',0,'POST1','scan_direct','failed',1);`);
    const alice_path = media_path("POST1", "image", 0, 1, media_dir, "https://cdn/image.jpg", "alice");
    const legacy_path = media_path("POST1", "image", 0, 1, media_dir, "https://cdn/image.jpg");
    await node_mkdir(`${media_dir}/by-profile/alice`, { recursive: true });
    await node_write_file(alice_path, new Uint8Array([1]));
    await node_mkdir(dirname(legacy_path), { recursive: true });
    await node_write_file(legacy_path, new Uint8Array([1]));
    await remove_profile(db, { username: "alice", saved: "profile" }, media_dir);
    assert(db.prepare("SELECT 1 FROM post WHERE shortid='POST1'").get() !== undefined);
    assert(db.prepare("SELECT COUNT(*) AS count FROM media WHERE shortid='POST1'").get()?.count === 1);
    assert(db.prepare("SELECT 1 FROM profile_failure WHERE username='alice'").get() === undefined);
    assert(await node_read_file_info(alice_path).then(() => false, () => true));
    assert((await node_read_file_info(legacy_path)).isFile, "shared legacy media must survive removal");

    db.exec("INSERT INTO post(shortid) VALUES('STUB1'); INSERT INTO profile_post VALUES('alice',1,'STUB1',1,0)");
    await remove_profile(db, { username: "alice", saved: "saved" }, media_dir);
    assert(db.prepare("SELECT 1 FROM post WHERE shortid='STUB1'").get() === undefined);
  } finally { db.close(); }
});

test("remove dry run leaves membership and media untouched", async () => {
  const db = init_db(":memory:");
  const media_dir = await node_make_temp_dir();
  try {
    save_profile_shortids(db, { username: "alice", saved: "profile" }, ["POST1"]);
    const output = await capture(() => remove_profile(db, { username: "alice", saved: "profile" }, media_dir, true));
    await output.result;
    assert(db.prepare("SELECT 1 FROM profile_post WHERE username='alice'").get() !== undefined);
  } finally { db.close(); }
});

test("remove retries failed media cleanup after reopening the database", async () => {
  const directory = await node_make_temp_dir();
  const database_path = join(directory, "instagram.db");
  const media_dir = join(directory, "media");
  const scope = { username: "alice", saved: "profile" } as const;
  let db = init_db(database_path);
  try {
    save_profile_shortids(db, scope, ["POST1"]);
    db.exec(`UPDATE post SET post_type='image' WHERE shortid='POST1';
      INSERT INTO media VALUES('POST1',0,'https://cdn/image.jpg');`);
    const profile_path = media_path("POST1", "image", 0, 1, media_dir, "https://cdn/image.jpg", "alice");
    const legacy_path = media_path("POST1", "image", 0, 1, media_dir, "https://cdn/image.jpg");
    await node_mkdir(join(media_dir, "by-profile", "alice"), { recursive: true });
    await node_write_file(profile_path, new Uint8Array([1]));
    await node_mkdir(legacy_path, { recursive: true });
    await node_write_file(join(legacy_path, "blocked"), new Uint8Array([1]));
    let failure: unknown;
    try { await remove_profile(db, scope, media_dir); }
    catch (error) { failure = error; }
    assert(failure instanceof Error, "nonempty media directory must fail removal");
    assert(await node_read_file_info(profile_path).then(() => false, () => true), "cleanup must have partially completed");
    db.close();
    db = init_db(database_path);
    assert(db.prepare("SELECT 1 FROM profile_post WHERE username='alice'").get() !== undefined, "failed cleanup must retain durable membership");
    assert(db.prepare("SELECT 1 FROM media WHERE shortid='POST1'").get() !== undefined, "failed cleanup must retain media paths");
    await node_remove(join(legacy_path, "blocked"));
    await remove_profile(db, scope, media_dir);
    assert(await node_read_file_info(legacy_path).then(() => false, () => true), "retry must clean the remaining media path");
    assert(db.prepare("SELECT 1 FROM profile_post WHERE username='alice'").get() === undefined);
    assert(db.prepare("SELECT 1 FROM post WHERE shortid='POST1'").get() === undefined);
    assert(db.prepare("SELECT 1 FROM media WHERE shortid='POST1'").get() === undefined);
  } finally {
    db.close();
    await node_remove(directory, { recursive: true });
  }
});
