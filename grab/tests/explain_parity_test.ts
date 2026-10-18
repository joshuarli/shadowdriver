import { DatabaseSync } from "node:sqlite";
import {
  canonical_key_for,
  display_or_dash,
  explain,
  ExplainError,
  load_attempts,
  nonempty_suffix,
  render_explain,
  type ExplainReport,
  type ManifestExplanation,
} from "../src/explain.ts";
import { assert, equal, repository_work_dir } from "./support.ts";

const work = repository_work_dir();
const key = "https://example.test/about";

Deno.test({
  name: "explain parity: joins manifest, attempts, browser generations, and discovery rollups",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    await createExplainDatabase(root);
    const report = explain(root, key);
    equal(report.canonical_key, key);
    assert(report.manifest !== null);
    equal([report.manifest.kind, report.manifest.status, report.manifest.latest_attempt_id], ["page", "failed", 1]);
    equal([report.attempts.length, report.attempts[0]?.failure_kind, report.attempts[0]?.browser_generation], [1, "page-render", 3]);
    equal([report.discoveries.length, report.discoveries[0]?.reason], [1, "duplicate"]);
    const byLocalPath = explain(root, "about/index.html");
    equal([byLocalPath.canonical_key, byLocalPath.attempts.length], [key, 1]);
  }),
});

Deno.test({
  name: "explain parity: printed joined evidence includes failures and detections",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    await createExplainDatabase(root);
    const report = explain(root, key);
    const output = render_explain(report);
    assert(output.includes(`Current state: page failed (latest attempt 1)`));
    assert(output.includes("Local path: about/index.html"));
    assert(output.includes("Current failure: page-render: fixture failure"));
    assert(output.includes("run 1 attempt 1: failed, browser generation 3"));
    assert(output.includes("capture policy: capture-policy"));
    assert(output.includes("site policy: site-policy"));
    assert(output.includes("readiness: deadline"));
    assert(output.includes("classification: failed (fixture)"));
    assert(output.includes("page rejected (duplicate, 1 occurrence)"));
    assert(output.includes("shopify via meta-generator (substack.com)"));
    assert(output.includes("woocommerce via script-src (cdn.example); seed recaptured"));
  }),
});

Deno.test({
  name: "explain parity: unknown targets report an empty explanation and prefer matched row keys",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    await createExplainDatabase(root);
    const unknown = explain(root, "https://example.test/never-crawled");
    equal([unknown.manifest, unknown.attempts, unknown.discoveries, unknown.platform_detections], [null, [], [], []]);
    assert(render_explain(unknown).includes("Current state: no manifest row\nAttempts: none\nDiscovery decisions: none recorded"));
    equal(explain(root, "about/index.html").canonical_key, key);
  }),
});

Deno.test({
  name: "explain parity: missing state databases are reported without being created",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    let failure: unknown;
    try { explain(root, key); } catch (error) { failure = error; }
    assert(failure instanceof ExplainError && failure.message.includes("no state.db found at"));
    let exists = true;
    try { await Deno.stat(`${root}/_grab/state.db`); } catch { exists = false; }
    assert(!exists);
  }),
});

Deno.test({
  name: "explain parity: attempts fail clearly when a database has no evidence tables",
  permissions: { read: true, write: true },
  fn: () => {
    const database = new DatabaseSync(":memory:");
    database.exec("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL)");
    let failure: unknown;
    try { load_attempts(database, key); } catch (error) { failure = error; }
    assert(failure instanceof ExplainError && failure.message.includes("query attempts"));
    database.close();
  },
});

Deno.test({
  name: "explain parity: rejected discovery decisions sort before accepted decisions",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    await createExplainDatabase(root, true);
    const discoveries = explain(root, key).discoveries;
    equal(discoveries.map(({ accepted, reason }) => [accepted, reason]), [[false, "duplicate"], [true, "linked"]]);
    equal(discoveries[1]?.occurrences, 3);
  }),
});

Deno.test({
  name: "explain parity: URL canonical keys fall back to raw targets and formatting helpers match",
  fn: () => {
    equal(canonical_key_for(key), key);
    equal(canonical_key_for("not a url"), "not a url");
    equal(nonempty_suffix(""), "");
    equal(nonempty_suffix("boom"), ": boom");
    equal(display_or_dash(""), "-");
    equal(display_or_dash("html"), "html");
    const manifest: ManifestExplanation = {
      kind: "page", status: "visited", final_url: "", local_path: "", latest_attempt_id: null,
      failure_kind: "", failure_reason: "",
    };
    equal([manifest.failure_kind, manifest.latest_attempt_id], ["", null]);
  },
});

async function createExplainDatabase(root: string, includeAccepted = false): Promise<void> {
  await Deno.mkdir(`${root}/_grab`, { recursive: true });
  const database = new DatabaseSync(`${root}/_grab/state.db`);
  try {
    database.exec(`
      CREATE TABLE capture_manifest (
        kind TEXT NOT NULL, key TEXT NOT NULL, url TEXT NOT NULL DEFAULT '', final_url TEXT NOT NULL DEFAULT '',
        local_path TEXT NOT NULL DEFAULT '', latest_attempt_id INTEGER, failure_kind TEXT NOT NULL DEFAULT '',
        failure_reason TEXT NOT NULL DEFAULT '', status TEXT NOT NULL
      );
      CREATE TABLE browser_sessions(id INTEGER PRIMARY KEY, generation INTEGER NOT NULL);
      CREATE TABLE capture_attempts (
        id INTEGER PRIMARY KEY, run_id INTEGER NOT NULL, attempt_index INTEGER NOT NULL, outcome TEXT NOT NULL,
        browser_session_id INTEGER, key TEXT NOT NULL, capture_policy_hash TEXT NOT NULL DEFAULT '',
        site_policy_hash TEXT NOT NULL DEFAULT '', policy_contributors_json TEXT NOT NULL DEFAULT '',
        failure_kind TEXT NOT NULL DEFAULT '', failure_reason TEXT NOT NULL DEFAULT '',
        classifier_id TEXT NOT NULL DEFAULT '', classification_decision TEXT NOT NULL DEFAULT '',
        readiness_termination TEXT NOT NULL DEFAULT '', started_at TEXT NOT NULL, finished_at TEXT
      );
      CREATE TABLE discovery_events (
        kind TEXT NOT NULL, accepted INTEGER NOT NULL, reason TEXT NOT NULL, source_url TEXT NOT NULL,
        discovery_source TEXT NOT NULL, occurrences INTEGER NOT NULL, first_seen_at TEXT NOT NULL,
        last_seen_at TEXT NOT NULL, canonical_key TEXT NOT NULL
      );
      CREATE TABLE platform_detections (
        platform TEXT NOT NULL, detector_id TEXT NOT NULL, evidence TEXT NOT NULL,
        seed_recaptured INTEGER NOT NULL, page_key TEXT NOT NULL
      );
    `);
    database.prepare(`INSERT INTO capture_manifest(kind,key,url,final_url,local_path,latest_attempt_id,failure_kind,failure_reason,status)
      VALUES('page',?,?,?,?,1,'page-render','fixture failure','failed')`)
      .run(key, key, "", "about/index.html");
    database.exec("INSERT INTO browser_sessions(id,generation) VALUES(1,3)");
    database.prepare(`INSERT INTO capture_attempts(id,run_id,attempt_index,outcome,browser_session_id,key,capture_policy_hash,
      site_policy_hash,policy_contributors_json,failure_kind,failure_reason,classifier_id,classification_decision,
      readiness_termination,started_at,finished_at)
      VALUES(1,1,1,'failed',1,?,'capture-policy','site-policy','[]','page-render','fixture failure','fixture','failed',
      'deadline','2024-01-01T00:00:00.000Z','2024-01-01T00:00:01.000Z')`).run(key);
    database.prepare(`INSERT INTO discovery_events(kind,accepted,reason,source_url,discovery_source,occurrences,
      first_seen_at,last_seen_at,canonical_key) VALUES('page',0,'duplicate','https://example.test/','html',1,'first','last',?)`).run(key);
    if (includeAccepted) {
      database.prepare(`INSERT INTO discovery_events(kind,accepted,reason,source_url,discovery_source,occurrences,
        first_seen_at,last_seen_at,canonical_key) VALUES('page',1,'linked','https://example.test/','html',3,'first','last',?)`).run(key);
    }
    database.prepare("INSERT INTO platform_detections VALUES('shopify','meta-generator','substack.com',0,?)").run(key);
    database.prepare("INSERT INTO platform_detections VALUES('woocommerce','script-src','cdn.example',1,?)").run(key);
  } finally {
    database.close();
  }
}

async function withRoot(run: (root: string) => Promise<void>): Promise<void> {
  await Deno.mkdir(work, { recursive: true });
  const root = `${work}/explain-${crypto.randomUUID()}`;
  await Deno.mkdir(root, { recursive: true });
  try { await run(root); }
  finally { await Deno.remove(root, { recursive: true }); }
}
