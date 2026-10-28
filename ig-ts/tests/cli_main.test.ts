import { node_make_temp_dir, node_remove } from "./support.ts";
import { cli_error_message, dispatch_database_command, dispatch_follow_command, main, run_cli, scan_scopes } from "../src/main.ts";
import type { CommandEffects } from "../src/main.ts";
import { parse_args } from "../src/cli.ts";
import { init_db, save_profile_shortids } from "../src/db.ts";
import { save_following } from "../src/following.ts";
import { RateLimitError } from "../src/errors.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

test("CLI reports rate-limit target and clamped retry delay", () => {
  assert(cli_error_message(new RateLimitError("Db706nYIUZk", 120)) === "rate-limited fetching Db706nYIUZk (retry after 2.0 minutes)");
  assert(cli_error_message(new RateLimitError("", null)) === "rate-limited by Instagram (retry after 15.0 minutes)");
  assert(cli_error_message(new Error("ordinary failure")) === "ordinary failure");
});

test("CLI exits nonzero for rate limits and reserves 130 for cancellation", async () => {
  const reports: string[] = [];
  const status = await run_cli(async () => { throw new RateLimitError("POST1", 120); }, new AbortController().signal, (message) => reports.push(message));
  assert(status === 1 && reports[0] === "rate-limited fetching POST1 (retry after 2.0 minutes)");
  const controller = new AbortController();
  controller.abort(new Error("interrupted"));
  const cancelled_reports: string[] = [];
  const cancelled = await run_cli(async () => { throw controller.signal.reason; }, controller.signal, (message) => cancelled_reports.push(message));
  assert(cancelled === 130 && cancelled_reports.length === 0);
});

test("CLI reports a busy browser to stderr without a traceback and exits nonzero", async () => {
  const reports: string[] = [];
  const original_error = console.error;
  console.error = (...values: unknown[]) => { reports.push(values.join(" ")); };
  let status: number;
  try {
    status = await run_cli(
      async () => { throw new Error("isolated browser is already controlled by another ig command"); },
      new AbortController().signal,
    );
  } finally { console.error = original_error; }
  assert(status === 1);
  assert(JSON.stringify(reports) === JSON.stringify(["isolated browser is already controlled by another ig command"]));
});

test("update handles an empty database without opening a browser", async () => {
  const directory = await node_make_temp_dir();
  const original_directory = process.cwd();
  const logs: string[] = [];
  const original_log = console.log;
  console.log = (...values: unknown[]) => { logs.push(values.join(" ")); };
  try {
    process.chdir(directory);
    await main(["update"]);
    assert(logs.length === 3);
    assert(logs[0]?.includes("no profiles scanned yet"));
    assert(logs[1]?.includes("no profiles scanned yet"));
    assert(logs[2]?.includes("all posts are complete"));
  } finally {
    console.log = original_log;
    process.chdir(original_directory);
    await node_remove(directory, { recursive: true });
  }
});

test("get-following prints cached current usernames without opening a browser", async () => {
  const directory = await node_make_temp_dir();
  const db = init_db(`${directory}/instagram.db`);
  save_following(db, "source", [
    { username: "alice", user_id: "1", full_name: "", is_private: false, profile_pic_url: "" },
    { username: "bob", user_id: "2", full_name: "", is_private: false, profile_pic_url: "" },
  ]);
  save_following(db, "source", [
    { username: "bob", user_id: "2", full_name: "", is_private: false, profile_pic_url: "" },
  ]);
  db.close();
  const original_directory = process.cwd();
  const logs: string[] = [];
  const original_log = console.log;
  console.log = (...values: unknown[]) => { logs.push(values.join(" ")); };
  try {
    process.chdir(directory);
    await main(["get-following", "@source"]);
    assert(JSON.stringify(logs) === JSON.stringify(["bob"]));
    logs.length = 0;
    await main(["get-following", "@source", "--dump"]);
    assert(JSON.stringify(logs) === JSON.stringify(["bob"]));
  } finally {
    console.log = original_log;
    process.chdir(original_directory);
    await node_remove(directory, { recursive: true });
  }
});

test("import-db command imports the named source into the current database", async () => {
  const directory = await node_make_temp_dir();
  const source = init_db(`${directory}/source.db`);
  source.exec(`INSERT INTO post(shortid,username,post_type,scraped_at) VALUES('POST1','alice','image',1);
    INSERT INTO profile_post(username,saved,shortid,seen_at,seq) VALUES('alice',0,'POST1',1,0);`);
  source.close();
  const original_directory = process.cwd();
  const logs: string[] = [];
  const original_log = console.log;
  console.log = (...values: unknown[]) => { logs.push(values.join(" ")); };
  try {
    process.chdir(directory);
    await main(["import-db", `${directory}/source.db`]);
    const imported = init_db(`${directory}/instagram.db`);
    try { assert(imported.prepare("SELECT username FROM profile_post WHERE shortid='POST1'").get()?.username === "alice"); }
    finally { imported.close(); }
    assert(JSON.parse(logs[0] ?? "{}").profile_post === 1);
  } finally {
    console.log = original_log;
    process.chdir(original_directory);
    await node_remove(directory, { recursive: true });
  }
});

test("CLI routes scan, get, get-post, follow, and build to their command handlers", async () => {
  const db = init_db(":memory:");
  const calls: string[] = [];
  const effects: CommandEffects = {
    scan: async (_db, config) => { calls.push(`scan:${config.targets.join(",")}`); },
    get: async (_db, config) => { calls.push(`get:${config.targets.join(",")}:${config.jobs}`); },
    get_post: async (_db, config) => { calls.push(`get-post:${config.targets[0]}`); },
    build: async (_db, config) => { calls.push(`build:${config.media_dir}`); },
  };
  try {
    for (const args of [["scan", "@alice"], ["get", "-j", "3", "@bob"], ["get-post", "Db706nYIUZk"], ["build", "--media-dir", "archive/media"]]) {
      const config = parse_args(args);
      assert(config !== null);
      await dispatch_database_command(db, config, new AbortController().signal, effects);
    }
    const follow_config = parse_args(["follow", "@carol"]);
    assert(follow_config !== null);
    await dispatch_follow_command(follow_config, new AbortController().signal, async (config) => { calls.push(`follow:${config.targets.join(",")}`); });
    assert(JSON.stringify(calls) === JSON.stringify([
      "scan:@alice", "get:@bob:3", "get-post:Db706nYIUZk", "build:archive/media", "follow:@carol",
    ]));
  } finally { db.close(); }
});

test("scan selects the Python reference profile, saved, and update-rescan scopes", () => {
  const db = init_db(":memory:");
  try {
    save_profile_shortids(db, { username: "alice", saved: "profile" }, ["POST1"]);
    save_profile_shortids(db, { username: "alice", saved: "saved" }, ["POST2"]);
    save_profile_shortids(db, { username: "bob", saved: "saved" }, ["POST3"]);
    const normal = parse_args(["scan"]);
    const saved = parse_args(["scan", "--saved"]);
    assert(normal !== null && saved !== null);
    assert(JSON.stringify(scan_scopes(db, normal)) === JSON.stringify([{ username: "alice", saved: "profile" }]));
    assert(JSON.stringify(scan_scopes(db, saved)) === JSON.stringify([{ username: "________emanon________", saved: "saved" }]));
    assert(JSON.stringify(scan_scopes(db, saved, true)) === JSON.stringify([
      { username: "alice", saved: "saved" }, { username: "bob", saved: "saved" },
    ]));
    const explicit = parse_args(["scan", "--saved", "@carol"]);
    assert(explicit !== null && JSON.stringify(scan_scopes(db, explicit, true)) === JSON.stringify([
      { username: "carol", saved: "saved" },
    ]));
  } finally { db.close(); }
});
