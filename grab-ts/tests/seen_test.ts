import { node_error, node_is_error, node_make_temp_dir, node_mkdir, node_read_file, node_read_text_file, node_remove, node_write_file, node_write_text_file } from "./support.ts";
import { MAX_ATTEMPT_DIAGNOSTIC_BYTES, SCHEMA_VERSION, Seen, seen_file_system } from "../src/seen.ts";
import { DatabaseSync } from "node:sqlite";
import { assert, equal } from "./support.ts";

test("Seen closes abandoned runs before beginning a replacement", async () => {
  const path = await node_make_temp_dir({ prefix: "grab-run-" });
  const state = new Seen(0);
  try {
    state.open(`${path}/state.db`);
    state.beginRun("crawl");
    state.beginRun("update", { packageVersion: "2.0.0" });
    const check = new DatabaseSync(`${path}/state.db`, { readOnly: true });
    try {
      equal(check.prepare("SELECT status,termination_reason,mode FROM crawl_runs ORDER BY id").all(), [
        { status: "interrupted", termination_reason: "abandoned", mode: "crawl" },
        { status: "running", termination_reason: "", mode: "update" },
      ]);
    } finally { check.close(); }
  } finally { state.close(); await node_remove(path, { recursive: true }); }
});

test("Seen appends capture attempts and points the manifest at the latest", async () => {
  const path = await node_make_temp_dir({ prefix: "grab-attempt-" });
  const state = new Seen(0);
  try {
    state.open(`${path}/state.db`);
    state.beginRun("crawl");
    const key = "https://example.test/";
    assert(state.offerPage(key, key, 0, "", "seed"));
    const first = state.beginCaptureAttempt(key, key, "policy-a", "site-a", "[]");
    state.finishCaptureAttempt(first, "retry", "", 429, "text/html", 12, "fixture retry");
    const second = state.beginCaptureAttempt(key, key, "policy-b", "site-b", "[]");
    state.finishCaptureAttempt(second, "success", key, 200, "text/html", 99);
    let duplicateRejected = false;
    try { state.finishCaptureAttempt(second, "success"); }
    catch { duplicateRejected = true; }
    assert(duplicateRejected, "finalizing an attempt twice must fail");
    state.markVisitedMeta(key, key, {
      localPath: "index.html", contentType: "text/html", contentLength: 99, contentHash: "pagehash",
    });
    equal(state.pageStatus(key), "visited");
    equal(state.pageStatus("https://example.test/missing"), null);
    state.setManifestLatestAttempt(key, second);
    const check = new DatabaseSync(`${path}/state.db`, { readOnly: true });
    try {
      equal(check.prepare("SELECT attempt_index,outcome,failure_kind FROM capture_attempts ORDER BY attempt_index").all(), [
        { attempt_index: 1, outcome: "retry", failure_kind: "render" },
        { attempt_index: 2, outcome: "success", failure_kind: "" },
      ]);
      equal(check.prepare("SELECT latest_attempt_id FROM capture_manifest WHERE kind='page' AND key=?").get(key), { latest_attempt_id: second });
    } finally { check.close(); }
  } finally { state.close(); await node_remove(path, { recursive: true }); }
});

test("bounded evidence truncates on UTF-8 character boundaries", async () => {
  const { boundedEvidenceText } = await import("../src/seen.ts");
  equal(boundedEvidenceText("short", 32), "short");
  equal(boundedEvidenceText("abcdefghij", 4), "abcd…[truncated]");
  equal(boundedEvidenceText("✓✓", 2), "…[truncated]");
  equal(boundedEvidenceText("a✓", 2), "a…[truncated]");
});

test("Seen requires an active run before creating capture evidence", () => {
  const state = new Seen(0);
  try {
    let rejected = false;
    try { state.beginCaptureAttempt("page", "https://example.test/", "", "", ""); }
    catch { rejected = true; }
    assert(rejected, "attempt evidence without a crawl run must fail");
  } finally { state.close(); }
});

test("Seen stores one browser generation and links it to its capture attempt", async () => {
  const path = await node_make_temp_dir({ prefix: "grab-browser-session-" });
  const state = new Seen(0);
  try {
    state.open(`${path}/state.db`);
    state.beginRun("crawl");
    const provenance = {
      generation: 1,
      product: "Chrome/152.0.0.0",
      revision: "r123",
      protocol_version: "1.3",
      user_agent: "fixture-agent",
      js_version: "12.3",
      headless: true,
      identity_mode: "browser_native",
      instrumentation: "instrumented_capture",
      native_compatibility: "disabled",
      launch_policy_verified: true,
      viewport_width: 1280,
      viewport_height: 720,
      locale: "en-US",
      timezone: "America/Los_Angeles",
      launch_policy_hash: "launch",
      capture_build_hash: "capture",
      observed_extension_ids: ["abcdef"],
      extensions: [{ manifest_version: 3, name: "Fixture extension", version: "1.0.0", content_hash: "extension-content" }],
      capture_components: [{ name: "fixture-component", content_hash: "component-content" }],
    } as const;
    const first = state.recordBrowserSession(provenance);
    equal(state.recordBrowserSession(provenance), first);
    const attempt = state.beginCaptureAttempt("page", "https://example.test/", "capture", "site", "[]");
    assert(attempt !== null);
    state.setCaptureAttemptBrowserSession(attempt, first);
    state.finishCaptureAttempt(attempt, "success");
    const db = new DatabaseSync(`${path}/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT generation,product,headless,identity_mode FROM browser_sessions").get(), {
        generation: 1, product: "Chrome/152.0.0.0", headless: 1, identity_mode: "browser_native",
      });
      equal(db.prepare("SELECT browser_session_id FROM capture_attempts").get(), { browser_session_id: first });
      equal(db.prepare("SELECT extension_key,content_hash FROM browser_extensions").get(), { extension_key: "extension-content", content_hash: "extension-content" });
      equal(db.prepare("SELECT extension_id FROM browser_observed_extension_ids").get(), { extension_id: "abcdef" });
      equal(db.prepare("SELECT component_name,component_hash FROM browser_capture_components").get(), { component_name: "fixture-component", component_hash: "component-content" });
    } finally { db.close(); }
  } finally { state.close(); await node_remove(path, { recursive: true }); }
});

test("Seen records verification sessions and bounded page evidence without changing capture rows", async () => {
  const root = await make_root("grab-verification-evidence");
  const path = `${root}/state.db`;
  const capture = new Seen(0);
  try {
    capture.open(path);
    capture.beginRun("crawl");
    const key = "https://example.test/";
    capture.offerPage(key, key, 0, "", "seed");
    capture.markVisitedMeta(key, key, {
      localPath: "index.html", contentType: "text/html", contentLength: 10, contentHash: "source-hash",
    });
    capture.close();

    const audit = new Seen(0);
    audit.openForAudit(path);
    const runId = audit.beginVerificationRun("v".repeat(300));
    const sessionId = audit.recordVerificationBrowserSession(runId, {
      generation: 7,
      product: "Chrome/152.0.0.0",
      revision: "r123",
      protocol_version: "1.3",
      user_agent: "fixture-agent",
      js_version: "12.3",
      headless: true,
      identity_mode: "emulated",
    instrumentation: "instrumented_capture",
    native_compatibility: "disabled",
    launch_policy_verified: true,
      viewport_width: 1280,
      viewport_height: 720,
      locale: "en-US",
      timezone: "America/Los_Angeles",
      launch_policy_hash: "launch",
      capture_build_hash: "capture",
      observed_extension_ids: ["abcdef"],
      extensions: [{ manifest_version: 3, name: "Fixture extension", version: "1.0.0", content_hash: "extension-content" }],
      capture_components: [{ name: "fixture-component", content_hash: "component-content" }],
    });
    audit.setVerificationBrowserSession(runId, sessionId);
    audit.recordVerificationPage(runId, key, key, "index.html", "failed", "offline_load", "first", "first diagnostics");
    const largeDiagnostics = "x".repeat(MAX_ATTEMPT_DIAGNOSTIC_BYTES + 32);
    audit.recordVerificationPage(runId, key, key, "changed-path.html", "passed", null, "", largeDiagnostics);
    audit.finishVerificationRun(runId, 1, 1, 0);
    const abandonedId = audit.beginVerificationRun("next");
    audit.close();

    const nextAudit = new Seen(0);
    nextAudit.openForAudit(path);
    const replacementId = nextAudit.beginVerificationRun("replacement");
    nextAudit.finishVerificationRun(replacementId, 0, 0, 0);
    nextAudit.close();

    const db = new DatabaseSync(path, { readOnly: true });
    try {
      equal(db.prepare("SELECT status,verifier_version,pages_checked,pages_passed,pages_failed,browser_session_id FROM verification_runs ORDER BY id").all(), [
        { status: "completed", verifier_version: "v".repeat(256) + "…[truncated]", pages_checked: 1, pages_passed: 1, pages_failed: 0, browser_session_id: sessionId },
        { status: "failed", verifier_version: "next", pages_checked: 0, pages_passed: 0, pages_failed: 0, browser_session_id: null },
        { status: "completed", verifier_version: "replacement", pages_checked: 0, pages_passed: 0, pages_failed: 0, browser_session_id: null },
      ]);
      const page = db.prepare("SELECT page_key,url,local_path,status,failure_kind,failure_reason,diagnostics_json FROM verification_pages WHERE verification_run_id=?").get(runId);
      equal(page, {
        page_key: key, url: key, local_path: "index.html", status: "passed", failure_kind: "", failure_reason: "",
        diagnostics_json: `${"x".repeat(MAX_ATTEMPT_DIAGNOSTIC_BYTES)}…[truncated]`,
      });
      equal(db.prepare("SELECT generation,run_id,verification_run_id,identity_mode FROM browser_sessions").get(), {
        generation: 7, run_id: null, verification_run_id: runId, identity_mode: "emulated",
      });
      equal(db.prepare("SELECT content_hash,status FROM capture_manifest WHERE kind='page' AND key=?").get(key), {
        content_hash: "source-hash", status: "visited",
      });
      equal(db.prepare("SELECT extension_id FROM browser_observed_extension_ids").get(), { extension_id: "abcdef" });
      equal(db.prepare("SELECT component_name FROM browser_capture_components").get(), { component_name: "fixture-component" });
    } finally { db.close(); }
    assert(abandonedId > runId);
  } finally { capture.close(); await node_remove(root, { recursive: true }); }
});

test("Seen opens audit state without deleting an incompatible schema", async () => {
  const root = await make_root("grab-audit-schema");
  const path = `${root}/state.db`;
  try {
    const db = new DatabaseSync(path);
    db.exec("PRAGMA user_version=99; CREATE TABLE sentinel(value TEXT); INSERT INTO sentinel VALUES('keep');");
    db.close();
    const audit = new Seen(0);
    let failure: unknown;
    try { audit.openForAudit(path); } catch (error) { failure = error; }
    assert(failure instanceof Error && failure.message.includes("unsupported state schema version 99"));
    audit.close();
    const check = new DatabaseSync(path, { readOnly: true });
    try { equal(check.prepare("SELECT value FROM sentinel").get(), { value: "keep" }); }
    finally { check.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen migrates v1 browser sessions and preserves emulated identity", async () => {
  const root = await make_root("grab-v1-browser-session-migration");
  const crawlPath = `${root}/crawl.db`;
  const auditPath = `${root}/audit.db`;
  try {
    seedVersionOneBrowserSession(crawlPath);
    seedVersionOneBrowserSession(auditPath);

    const crawl = new Seen(0);
    equal(crawl.open(crawlPath), { stateFound: true, visitedCount: 0, unseen: [], assetsUnseen: [] });
    crawl.close();
    const audit = new Seen(0);
    audit.openForAudit(auditPath);
    audit.close();

    for (const path of [crawlPath, auditPath]) {
      const check = new DatabaseSync(path, { readOnly: true });
      try {
        equal(check.prepare("PRAGMA user_version").get(), { user_version: SCHEMA_VERSION });
        equal(check.prepare("SELECT generation,product,user_agent,locale,identity_mode FROM browser_sessions").get(), {
          generation: 4, product: "Chromium/old", user_agent: "old-agent", locale: "en-US", identity_mode: "emulated",
        });
      } finally { check.close(); }
    }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen rolls back a malformed v1 provenance migration", async () => {
  const root = await make_root("grab-malformed-v1-migration");
  const path = `${root}/state.db`;
  try {
    const database = new DatabaseSync(path);
    database.exec("PRAGMA user_version=1; CREATE TABLE sentinel(value TEXT); INSERT INTO sentinel VALUES('keep');");
    database.close();

    const audit = new Seen(0);
    let failure: unknown;
    try { audit.openForAudit(path); } catch (error) { failure = error; }
    audit.close();
    assert(failure instanceof Error && failure.message.includes("migrate state schema 1 to 2"));

    const crawl = new Seen(0);
    failure = undefined;
    try { crawl.open(path); } catch (error) { failure = error; }
    crawl.close();
    assert(failure instanceof Error && failure.message.includes("migrate state schema 1 to 2"));

    const check = new DatabaseSync(path, { readOnly: true });
    try {
      equal(check.prepare("PRAGMA user_version").get(), { user_version: 1 });
      equal(check.prepare("SELECT value FROM sentinel").get(), { value: "keep" });
    } finally { check.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen rejects incompatible state when main database removal fails", async () => {
  const root = await make_root("grab-state-removal");
  const path = `${root}/state.db`;
  const state = new Seen(0);
  const removeSync = seen_file_system.removeSync;
  const removalFailure = node_error("EPERM", "main database removal denied");
  try {
    const database = new DatabaseSync(path);
    database.exec("PRAGMA user_version=99; CREATE TABLE sentinel(value TEXT); INSERT INTO sentinel VALUES('keep');");
    database.close();
    seen_file_system.removeSync = (target, options) => {
      if (target === path) throw removalFailure;
      return removeSync(target, options);
    };
    let failure: unknown;
    try { state.open(path); } catch (error) { failure = error; }
    finally { seen_file_system.removeSync = removeSync; state.close(); }
    const check = new DatabaseSync(path, { readOnly: true });
    try {
      const version = check.prepare("PRAGMA user_version").get();
      const sentinel = check.prepare("SELECT value FROM sentinel").get();
      assert(failure === removalFailure,
        `open must propagate failed removal; failure=${String(failure)}, version=${JSON.stringify(version)}, sentinel=${JSON.stringify(sentinel)}`);
      equal(version, { user_version: 99 });
      equal(sentinel, { value: "keep" });
    } finally { check.close(); }
  } finally {
    seen_file_system.removeSync = removeSync;
    state.close();
    await node_remove(root, { recursive: true });
  }
});

for (const suffix of ["wal", "shm"]) {
  test(`Seen rejects state creation when stale ${suffix} removal fails`, async () => {
    const root = await make_root("grab-sidecar-removal");
    const path = `${root}/state.db`;
    const sidecar = `${path}-${suffix}`;
    const state = new Seen(0);
    const removeSync = seen_file_system.removeSync;
    const removalFailure = node_error("EPERM", `stale ${suffix} removal denied`);
    try {
      await node_write_text_file(sidecar, "stale");
      seen_file_system.removeSync = (target, options) => {
        if (target === sidecar) throw removalFailure;
        return removeSync(target, options);
      };
      let failure: unknown;
      try { state.open(path); } catch (error) { failure = error; }
      finally { seen_file_system.removeSync = removeSync; }
      assert(failure === removalFailure);
      equal(await node_read_text_file(sidecar), "stale");
    } finally {
      seen_file_system.removeSync = removeSync;
      state.close();
      await node_remove(root, { recursive: true });
    }
  });
}

test("Seen stores platform evidence against its crawl run", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-platform-" });
  const path = `${root}/state.db`;
  try {
    const state = new Seen(0);
    state.open(path);
    state.beginRun("crawl", { seedOrigin: "https://example.com" });
    state.recordPlatformDetection(
      "https://example.com/",
      "example.com",
      "shopify",
      "shopify.rendered-shell-markers",
      "data-shopify-shell + /shop/theme.css",
    );
    state.finishRun({ pages: 1, assets: 2, page_errors: 3, asset_errors: 4, skipped: 5 });
    state.close();
    const db = new DatabaseSync(path, { readOnly: true });
    try {
      equal(db.prepare("SELECT status,pages,assets,page_errors,asset_errors,skipped,seed_origin FROM crawl_runs").get(), {
        status: "completed",
        pages: 1,
        assets: 2,
        page_errors: 3,
        asset_errors: 4,
        skipped: 5,
        seed_origin: "https://example.com",
      });
      equal(db.prepare("SELECT platform,detector_id FROM platform_detections").get(), {
        platform: "shopify",
        detector_id: "shopify.rendered-shell-markers",
      });
    } finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen rolls repeated discovery decisions into one evidence row", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-discovery-" });
  const state = new Seen(0);
  try {
    state.open(`${root}/state.db`);
    state.beginRun("crawl");
    const decision = {
      kind: "asset" as const, key: "https://example.test/a.png", url: "https://example.test/a.png?size=1",
      depth: 1, source: "html", sourceUrl: "https://example.test/", accepted: true, reason: "",
    };
    state.recordDiscovery(decision);
    state.recordDiscovery({ ...decision, url: "https://example.test/a.png?size=2" });
    state.recordDiscovery({ ...decision, accepted: false, reason: "policy" });
    const db = new DatabaseSync(`${root}/state.db`, { readOnly: true });
    try {
      equal(db.prepare(`SELECT kind,raw_url,canonical_key,source_url,discovery_source,accepted,reason,occurrences
        FROM discovery_events ORDER BY accepted DESC`).all(), [
        { kind: "asset", raw_url: decision.url, canonical_key: decision.key, source_url: decision.sourceUrl,
          discovery_source: decision.source, accepted: 1, reason: "", occurrences: 2 },
        { kind: "asset", raw_url: decision.url, canonical_key: decision.key, source_url: decision.sourceUrl,
          discovery_source: decision.source, accepted: 0, reason: "policy", occurrences: 1 },
      ]);
    } finally { db.close(); }
  } finally { state.close(); await node_remove(root, { recursive: true }); }
});

test("Seen interruption records progress and retries open capture attempts", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-interruption-" });
  const state = new Seen(0);
  try {
    state.open(`${root}/state.db`);
    state.beginRun("crawl");
    const key = "https://example.test/";
    assert(state.offerPage(key, key, 0, "", "seed"));
    const attempt = state.beginCaptureAttempt(key, key, "policy", "site", "[]");
    state.interruptRun({ pages: 11, assets: 12, page_errors: 13, asset_errors: 14, skipped: 15 }, "runtime-budget");
    const db = new DatabaseSync(`${root}/state.db`, { readOnly: true });
    try {
      equal(db.prepare(`SELECT status,termination_reason,pages,assets,page_errors,asset_errors,skipped
        FROM crawl_runs`).get(), {
        status: "interrupted", termination_reason: "runtime-budget", pages: 11, assets: 12,
        page_errors: 13, asset_errors: 14, skipped: 15,
      });
      const closed = db.prepare("SELECT outcome,failure_kind,failure_reason,finished_at FROM capture_attempts WHERE id=?").get(attempt);
      equal({ outcome: closed?.outcome, failure_kind: closed?.failure_kind, failure_reason: closed?.failure_reason }, {
        outcome: "retry", failure_kind: "runtime-budget", failure_reason: "runtime-budget",
      });
      assert(typeof closed?.finished_at === "string" && closed.finished_at.length > 0);
    } finally { db.close(); }
  } finally { state.close(); await node_remove(root, { recursive: true }); }
});

test("Seen requeues a missing asset and its capture manifest together", () => {
  const state = new Seen(0);
  const key = "https://example.com/image.svg";
  try {
    assert(state.offerAssetUrl(key, key, "https://example.com/", "html"));
    state.markAssetDoneMeta(key, { localPath: "_grab/example.com/image.svg", contentType: "image/svg+xml", contentLength: 6, contentHash: "hash" });
    assert(state.prepareAssetForUpdate(key, key, "https://example.com/updated", "update"));
    equal(state.assetAttemptEvidence(key)?.status, "seen");
    equal(state.completedResources(), []);
    assert(!state.prepareAssetForUpdate(key, key, "", "update"), "pending asset was requeued twice");
  } finally { state.close(); }
});

test("Seen preserves pending rows across repeated opens", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-pending-" });
  const path = `${root}/state.db`;
  try {
    const first = new Seen(0);
    first.open(path);
    first.offerPage("parent", "parent", 0, "", "seed");
    first.markVisited("parent");
    assert(first.offerPage("https://example.com/", "https://example.com/", 0, "", "seed"));
    assert(first.offerAssetUrl("https://example.com/image.svg", "https://example.com/image.svg", "https://example.com/", "html"));
    first.close();

    const firstResume = new Seen(0);
    const load = firstResume.open(path);
    equal(load.unseen, [{ url: "https://example.com/", depth: 0, referer: "" }]);
    equal(load.assetsUnseen, [{ url: "https://example.com/image.svg", referer: "https://example.com/" }]);
    const persisted = new DatabaseSync(path, { readOnly: true });
    try {
      equal(persisted.prepare("SELECT COUNT(*) AS count FROM pages WHERE status='seen'").get(), { count: 1 });
      equal(persisted.prepare("SELECT COUNT(*) AS count FROM assets WHERE status='seen'").get(), { count: 1 });
    } finally { persisted.close(); }
    firstResume.close();

    const secondResume = new Seen(0);
    const secondLoad = secondResume.open(path);
    equal(secondLoad.visitedCount, 1);
    equal(secondLoad.unseen, load.unseen);
    equal(secondLoad.assetsUnseen, load.assetsUnseen);
    secondResume.close();
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen recreates state files without a readable SQLite header", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-corrupt-state-" });
  const path = `${root}/state.db`;
  try {
    await node_write_file(path, new TextEncoder().encode("not a database at all".repeat(40)));
    const state = new Seen(0);
    const loaded = state.open(path);
    equal(loaded.stateFound, true);
    state.close();

    const check = new DatabaseSync(path, { readOnly: true });
    try { equal(check.prepare("PRAGMA user_version").get(), { user_version: SCHEMA_VERSION }); }
    finally { check.close(); }

    const resumed = new Seen(0);
    const secondLoad = resumed.open(path);
    equal(secondLoad.unseen, []);
    resumed.close();
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen schema keeps Python-compatible constraints and initializes idempotently", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-schema-" });
  const path = `${root}/state.db`;
  try {
    const state = new Seen(0);
    state.open(path);
    state.close();

    const snapshot = (): string[] => {
      const database = new DatabaseSync(path, { readOnly: true });
      try {
        const rows = database.prepare("SELECT name,sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name").all();
        const created = Object.fromEntries(rows.map((row) => [String(row.name), String(row.sql).replace(/\s+/g, " ")]));
        assert(created.pages?.includes("CHECK(status IN ('seen','visited','failed','not_found','skipped','retry'))"));
        assert(created.assets?.includes("CHECK(status IN ('seen','done','failed','retry'))"));
        assert(created.capture_manifest?.includes("PRIMARY KEY(kind,key)"));
        assert(created.browser_sessions?.includes("CHECK((run_id IS NOT NULL AND verification_run_id IS NULL)"));
        assert(created.browser_sessions?.includes("identity_mode TEXT NOT NULL DEFAULT 'emulated' CHECK(identity_mode IN ('emulated','browser_native'))"));
        assert(created.browser_sessions?.includes("UNIQUE(run_id,generation)"));
        assert(created.browser_sessions?.includes("UNIQUE(verification_run_id,generation)"));
        assert(created.capture_attempts?.includes("CHECK(kind IN ('page','asset'))"));
        assert(created.capture_attempts?.includes("UNIQUE(run_id,kind,key,attempt_index)"));
        assert(created.discovery_events?.includes("PRIMARY KEY(run_id,kind,canonical_key,accepted,reason,policy_id)"));
        assert(created.platform_detections?.includes("PRIMARY KEY(run_id,page_key,platform,detector_id)"));
        assert(created.verification_pages?.includes("UNIQUE(verification_run_id,page_key)"));
        equal(created.capture_manifest_status_idx, "CREATE INDEX capture_manifest_status_idx ON capture_manifest(status,kind)");
        equal(database.prepare("PRAGMA user_version").get(), { user_version: SCHEMA_VERSION });
        return rows.map((row) => `${String(row.name)}:${String(row.sql).replace(/\s+/g, " ")}`);
      } finally { database.close(); }
    };

    const first = snapshot();
    const reopened = new Seen(0);
    reopened.open(path);
    reopened.close();
    equal(snapshot(), first);

    const database = new DatabaseSync(path);
    let rejected = false;
    try {
      database.prepare("INSERT INTO browser_sessions(run_id,generation,identity_mode) VALUES(1,1,'unknown')").run();
    } catch {
      rejected = true;
    } finally { database.close(); }
    assert(rejected, "browser session identity mode must match the public enum");
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen discards stale WAL sidecars when state is missing", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-stale-wal-" });
  const path = `${root}/state.db`;
  const staleSidecar = new Uint8Array(512);
  staleSidecar.fill(7);
  try {
    await node_write_file(`${path}-wal`, staleSidecar);
    await node_write_file(`${path}-shm`, staleSidecar);
    const state = new Seen(0);
    const loaded = state.open(path);
    equal([loaded.stateFound, loaded.visitedCount], [false, 0]);
    assert(state.offerPage("https://example.com/", "https://example.com/", 0, "", "seed"));
    const freshWal = await node_read_file(`${path}-wal`);
    equal(freshWal.every((byte) => byte === 7), false);
    state.close();
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen rolls back scheduler completion when manifest publication fails", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-manifest-" });
  const path = `${root}/state.db`;
  try {
    const state = new Seen(0);
    state.open(path);
    assert(state.offerAssetUrl("https://example.com/a.svg", "https://example.com/a.svg", "", "html"));
    const external = new DatabaseSync(path);
    external.exec("CREATE TRIGGER reject_manifest BEFORE INSERT ON capture_manifest BEGIN SELECT RAISE(ABORT, 'reject manifest'); END;");
    let failed = false;
    try { state.markAssetDoneMeta("https://example.com/a.svg", { localPath: "_grab/example.com/a.svg", contentType: "image/svg+xml", contentLength: 6, contentHash: "hash" }); }
    catch { failed = true; }
    assert(failed, "manifest trigger did not reject completion");
    equal(state.assetLocalPath("https://example.com/a.svg"), null);
    equal(state.completedResources(), []);
    external.close();
    state.close();
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen backfills completed scheduler rows whose manifest write was lost", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-manifest-recovery-" });
  const path = `${root}/state.db`;
  const pageKey = "https://example.com/page";
  const assetKey = "https://example.com/image.svg";
  try {
    const first = new Seen(0);
    first.open(path);
    assert(first.offerPage(pageKey, pageKey, 1, "https://example.com/", "html"));
    first.markVisitedMeta(pageKey, "https://example.com/final", {
      localPath: "example.com/page", contentType: "text/html", contentLength: 120, contentHash: "page-hash",
    });
    assert(first.offerAssetUrl(assetKey, assetKey, pageKey, "html"));
    first.markAssetDoneMeta(assetKey, {
      localPath: "_grab/example.com/image.svg", contentType: "image/svg+xml", contentLength: 6, contentHash: "asset-hash",
    });
    first.close();

    const external = new DatabaseSync(path);
    external.exec("DELETE FROM capture_manifest");
    external.close();

    const recovered = new Seen(0);
    recovered.open(path);
    equal(recovered.completedResources(), [
      { kind: "asset", key: assetKey, localPath: "_grab/example.com/image.svg", contentType: "image/svg+xml" },
      { kind: "page", key: pageKey, localPath: "example.com/page", contentType: "text/html" },
    ]);
    recovered.close();

    const check = new DatabaseSync(path, { readOnly: true });
    try {
      equal(check.prepare("SELECT url,final_url,content_length FROM capture_manifest WHERE kind='page'").get(), {
        url: pageKey, final_url: "https://example.com/final", content_length: 120,
      });
    } finally { check.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Seen keeps exhausted asset failures and only requeues them when requested", () => {
  const state = new Seen(1);
  const key = "https://example.com/a.svg";
  try {
    assert(state.offerAssetUrl(key, key, "", "html"));
    state.markAssetFailed(key, key, "", "offline");
    equal(state.failedAssetsForRetry(false), []);
    equal(state.failedAssetsForRetry(true), [{ url: key, referer: "" }]);
    equal(state.assetAttemptEvidence(key)?.status, "failed");
  } finally { state.close(); }
});

async function make_root(prefix: string): Promise<string> {
  const parent = `${process.cwd()}/../.work/tmp`;
  await node_mkdir(parent, { recursive: true });
  const root = `${parent}/${prefix}-${crypto.randomUUID()}`;
  await node_mkdir(root, { recursive: false });
  return root;
}

function seedVersionOneBrowserSession(path: string): void {
  const database = new DatabaseSync(path);
  database.exec(`PRAGMA user_version=1;
    CREATE TABLE browser_sessions (
      id INTEGER PRIMARY KEY AUTOINCREMENT, run_id INTEGER, verification_run_id INTEGER,
      generation INTEGER NOT NULL, product TEXT NOT NULL DEFAULT '', revision TEXT NOT NULL DEFAULT '',
      protocol_version TEXT NOT NULL DEFAULT '', user_agent TEXT NOT NULL DEFAULT '', js_version TEXT NOT NULL DEFAULT '',
      headless INTEGER NOT NULL DEFAULT 0, viewport_width INTEGER NOT NULL DEFAULT 0, viewport_height INTEGER NOT NULL DEFAULT 0,
      locale TEXT NOT NULL DEFAULT '', timezone TEXT NOT NULL DEFAULT '', launch_policy_hash TEXT NOT NULL DEFAULT '',
      capture_build_hash TEXT NOT NULL DEFAULT '',
      CHECK((run_id IS NOT NULL AND verification_run_id IS NULL) OR (run_id IS NULL AND verification_run_id IS NOT NULL)),
      UNIQUE(run_id,generation), UNIQUE(verification_run_id,generation)
    );
    INSERT INTO browser_sessions(run_id,generation,product,user_agent,locale)
      VALUES(1,4,'Chromium/old','old-agent','en-US');`);
  database.close();
}
