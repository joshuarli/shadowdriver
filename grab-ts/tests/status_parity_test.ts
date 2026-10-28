import { node_make_temp_dir, node_mkdir, node_read_file_info, node_remove, node_write_text_file } from "./support.ts";
import { DatabaseSync } from "node:sqlite";
import { status_command } from "../src/stats.ts";
import { Seen } from "../src/seen.ts";
import { assert, equal } from "./support.ts";

const chromiumHeader = [
  "timestamp_ms", "kind", "targets", "page_targets", "worker_targets", "active_tabs",
  "processes", "open_fds", "process_rss_bytes", "js_heap_used_bytes", "documents", "nodes",
  "js_event_listeners", "cpu_time_seconds", "cpu_delta_seconds", "cpu_percent",
].join("\t");

test("status reports manifest queues, run history, logs, and finalization evidence", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-status-parity-" });
  const statePath = `${root}/_grab/state.db`;
  try {
    await node_mkdir(`${root}/_grab`, { recursive: true });
    const state = new Seen(0);
    state.open(statePath);
    state.beginRun("crawl");
    assert(state.offerPage("https://example.test/", "https://example.test/", 0, "", "seed"));
    state.markVisitedMeta("https://example.test/", "https://example.test/", {
      localPath: "index.html", contentType: "text/html", contentLength: 100, contentHash: "hash",
    });
    state.finishRun({ pages: 0, assets: 0, page_errors: 0, asset_errors: 0, skipped: 0 });
    state.close();

    const database = new DatabaseSync(statePath);
    try {
      database.prepare("INSERT INTO capture_manifest(kind,key,status) VALUES('page','https://example.test/bad','failed')").run();
      database.prepare("INSERT INTO capture_manifest(kind,key,status) VALUES('asset','https://example.test/a.css','done')").run();
      database.prepare("INSERT INTO pages(key,status,attempts) VALUES('https://example.test/pending','seen',0)").run();
      database.prepare("INSERT INTO pages(key,status,attempts) VALUES('https://example.test/retry','retry',3)").run();
      database.prepare("INSERT INTO pages(key,status,attempts) VALUES('https://example.test/failed','failed',2)").run();
      database.prepare("INSERT INTO assets(key,status,attempts) VALUES('https://example.test/a.css','done',1)").run();
      database.prepare("INSERT INTO meta(key,value) VALUES('workers','4'),('asset_workers','8'),('asset_per_host','2'),('browser_pages','3')").run();
      database.prepare(`INSERT INTO crawl_runs(status,mode,pages,assets,page_errors,asset_errors,skipped,termination_reason)
        VALUES('interrupted','crawl',1,2,3,4,5,'runtime-budget')`).run();
    } finally { database.close(); }
    await node_write_text_file(`${root}/_grab/grab.log`, [
      "+0.0s INFO grab: starting",
      "+2.0s INFO cloner::progress:   index.html",
      "+3.0s INFO cloner::progress:   _grab/image.png (1 KB) (fallback)",
      "+4.0s INFO grab::cloner: sitemap: 12 URLs collected, all enqueued",
    ].join("\n") + "\n");
    await node_mkdir(`${root}/_grab/diagnostics`, { recursive: true });
    await node_write_text_file(`${root}/_grab/diagnostics/integrity.json`,
      '{"images_converted":2,"images_kept_original":1,"images_skipped":1,"bytes_saved":42,"broken_local_references":0,"remote_resource_dependencies":0,"integrity_clean":true}');

    const output = capture_status(root, false);
    for (const line of [
      `Crawl status: ${root}`,
      "Workers: 4 page, 8 asset, 2 per host, 3 browser pages",
      "Crawl runs: 1 completed, 0 active, 1 interrupted",
      "Bounded runs: 1 stopped by runtime budget (partial mirrors were not finalized)",
      "Cumulative run work: 1 pages, 2 assets, 5 skipped, 3 page errors, 4 asset errors",
      "Pages: 1 visited, 1 failed",
      "Assets: 1 done",
      "Retries (pages): 1 queued, 1 failed; 5 recorded attempts (max 3)",
      "Pending (pages): 1 queued",
      "Finalization: 2 converted, 1 kept, 1 skipped, 42 bytes saved",
      "Integrity: clean — 0 broken local refs, 0 remote resource dependencies",
      "Latest run: 4s",
      "Sitemap URLs collected: 12",
    ]) assert(output.includes(line), `missing status line: ${line}\n${output}`);
  } finally { await node_remove(root, { recursive: true }); }
});

test("status CPU reads the frozen header by name and leaves CPU output disabled by default", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-status-cpu-" });
  const state = new Seen(0);
  try {
    state.open(`${root}/_grab/state.db`);
    state.close();
    await node_write_text_file(`${root}/_grab/grab.log`, "");
    const first = ["1000", "snapshot", "2", "1", "0", "1", "7", "20", "4096", "2048", "2", "3", "4", "1.5", "0", "10"].join("\t");
    const second = ["31000", "snapshot", "4", "2", "1", "2", "7", "22", "8192", "4096", "5", "6", "7", "7.5", "6", "20"].join("\t");
    await node_write_text_file(`${root}/_grab/chromium.log`, `${chromiumHeader}\n${first}\n${second}\n`);
    await node_write_text_file(`${root}/_grab/chromium-telemetry.meta`, "mode=shared-process\n");
    const withoutCpu = capture_status(root, false);
    assert(!withoutCpu.includes("Chromium"));
    const withCpu = capture_status(root, true);
    for (const line of [
      "Chromium log: 2 snapshots over 30s",
      "final recorded shared-process sample 4 total",
      "Chromium CPU distribution: 2 samples, weighted average 20.0%",
      "Chromium CPU bucket: 30s-60s 20.0%",
      "Chromium memory: peak 8.0 KiB RSS, 4.0 KiB JS heap",
    ]) assert(withCpu.includes(line), `missing CPU line: ${line}\n${withCpu}`);

    const samples = [
      ["1000", "snapshot", "2", "1", "0", "1", "7", "20", "4096", "2048", "2", "3", "4", "0", "0", "0"],
      ["11000", "snapshot", "2", "1", "0", "1", "7", "20", "4096", "2048", "2", "3", "4", "1", "1", "10"],
      ["41000", "snapshot", "2", "1", "0", "1", "7", "20", "4096", "2048", "2", "3", "4", "4", "3", "10"],
    ].map((sample) => sample.join("\t"));
    await node_write_text_file(`${root}/_grab/chromium.log`, `${chromiumHeader}\n${samples.join("\n")}\n`);
    const weighted = capture_status(root, true);
    for (const line of [
      "Chromium CPU distribution: 3 samples, weighted average 10.0%, mean 6.7%, median 10.0%",
      "Chromium CPU bursts: 2 samples >=10%, 0 >=50%, 0 >=100%",
      "Chromium CPU bucket: 0s-30s 10.0%",
      "Chromium CPU bucket: 30s-60s 10.0%",
    ]) assert(weighted.includes(line), `missing weighted CPU line: ${line}\n${weighted}`);
  } finally { await node_remove(root, { recursive: true }); }
});

test("status rejects a missing database or log without creating state", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-status-missing-" });
  try {
    await node_mkdir(`${root}/_grab`);
    let missingDb = "";
    try { status_command(root); } catch (error) { missingDb = String(error); }
    assert(missingDb.includes("no state.db found"));
    assert(!(await node_read_file_info(`${root}/_grab/state.db`).then(() => true).catch(() => false)));
    let missingOutput = "";
    try { status_command(`${root}/absent`); } catch (error) { missingOutput = String(error); }
    assert(missingOutput.includes("no state.db found"));
    assert(!(await node_read_file_info(`${root}/absent`).then(() => true).catch(() => false)));
    const state = new Seen(0);
    state.open(`${root}/_grab/state.db`);
    state.close();
    let missingLog = "";
    try { status_command(root); } catch (error) { missingLog = String(error); }
    assert(missingLog.includes("failed to read grab.log"));
  } finally { await node_remove(root, { recursive: true }); }
});

test("status and CPU parsing preserve URI metacharacters in mirror roots", async () => {
  const parent = await node_make_temp_dir({ prefix: "grab-status-uri-" });
  const root = `${parent}/ex%61mple.test?x`;
  const state = new Seen(0);
  try {
    state.open(`${root}/_grab/state.db`);
    state.close();
    await node_write_text_file(`${root}/_grab/grab.log`, "");
    const output = capture_status(root, false);
    assert(output.includes(`Crawl status: ${root}`));
    assert(!(await node_read_file_info(`${parent}/example.test`).then(() => true).catch(() => false)));
  } finally { await node_remove(parent, { recursive: true }); }
});

test("status parses only the latest log run and labels an empty log", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-status-log-runs-" });
  const state = new Seen(0);
  try {
    state.open(`${root}/_grab/state.db`);
    state.close();
    const path = `${root}/_grab/grab.log`;
    await node_write_text_file(path, [
      "+10.0s INFO cloner::progress:   old.html",
      "+0.0s INFO grab: starting",
      "+1.0s INFO cloner::progress:   index.html",
      "+2.0s INFO cloner::progress:   _grab/original.png (1 MB) (fallback original)",
      "+2.5s INFO cloner::conn: server does not support HTTP/2; requests will serialise per-host version=HTTP/1.1",
      "+3.0s INFO grab::cloner: sitemap: 12 URLs collected, all enqueued",
    ].join("\n") + "\n");
    const latest = capture_status(root, false);
    for (const line of [
      "Latest run: 3s",
      "Page completions: 1 over 0s",
      "Asset completions: 1 over 0s",
      "Asset sources: 0 browser-captured, 1 HTTP fallback (1 fallback original)",
      "HTTP fallback protocols: HTTP/1.1 (1 hosts)",
      "Asset tail after last page: 1s",
      "Sitemap URLs collected: 12",
    ]) assert(latest.includes(line), `missing latest-log line: ${line}\n${latest}`);
    assert(!latest.includes("old.html"));
    await node_write_text_file(path, "");
    const empty = capture_status(root, false);
    assert(empty.includes("Latest run: 0s"));
    assert(!empty.includes("Page completions:"));
  } finally { await node_remove(root, { recursive: true }); }
});

test("status reads legacy run schemas and optional older Chromium logs", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-status-legacy-" });
  const state = new Seen(0);
  try {
    state.open(`${root}/_grab/state.db`);
    state.beginRun("crawl");
    state.finishRun({ pages: 1, assets: 2, page_errors: 0, asset_errors: 0, skipped: 0 });
    state.close();
    const database = new DatabaseSync(`${root}/_grab/state.db`);
    database.exec("ALTER TABLE crawl_runs DROP COLUMN termination_reason");
    database.close();
    await node_write_text_file(`${root}/_grab/grab.log`, "");
    const log = [
      "timestamp_ms", "kind", "targets", "page_targets", "worker_targets", "active_tabs", "processes", "open_fds",
      "process_rss_bytes", "js_heap_used_bytes", "cpu_percent",
    ].join("\t");
    await node_write_text_file(`${root}/_grab/chromium.log`, `${log}\n1000\tsnapshot\t2\t1\t0\t1\t3\t20\t1024\t512\t10\n2000\tsnapshot\t4\t2\t1\t0\t4\t24\t2048\t1024\t20\n`);
    await node_write_text_file(`${root}/_grab/chromium-telemetry.meta`, "mode=single-site-process\n");
    const output = capture_status(root, true);
    assert(output.includes("Crawl runs: 1 completed, 0 active, 0 interrupted"));
    assert(!output.includes("Bounded runs:"));
    assert(output.includes("Chromium log: 2 snapshots over 1s"));
    assert(output.includes("shutdown 4 total"));
    assert(output.includes("Chromium memory: peak 2.0 KiB RSS, 1.0 KiB JS heap"));

    await node_remove(`${root}/_grab/chromium.log`);
    const absent = capture_status(root, true);
    assert(!absent.includes("Chromium log:"));
    await node_write_text_file(`${root}/_grab/chromium-telemetry.meta`, "mode=unknown\n");
  } finally { await node_remove(root, { recursive: true }); }
});

test("status requires compact integrity counts and keeps queue labels when the manifest is empty", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-status-empty-manifest-" });
  const state = new Seen(0);
  try {
    state.open(`${root}/_grab/state.db`);
    state.offerPage("https://example.test/pending", "https://example.test/pending", 0, "", "seed");
    state.close();
    const database = new DatabaseSync(`${root}/_grab/state.db`);
    database.exec("DELETE FROM capture_manifest");
    database.close();
    await node_write_text_file(`${root}/_grab/grab.log`, "");
    await node_mkdir(`${root}/_grab/diagnostics`, { recursive: true });
    await node_write_text_file(`${root}/_grab/diagnostics/integrity.json`, '{"images_converted":2,"bytes_saved": 42,"integrity_clean": true}');
    const output = capture_status(root, false);
    assert(output.includes("Pages: none"));
    assert(output.includes("Assets: none"));
    assert(output.includes("Retries (pages): 0 queued, 0 failed; 0 recorded attempts (max 0)"));
    assert(output.includes("Pending (pages): 1 queued"));
    assert(output.includes("Finalization: 2 converted, 0 kept, 0 skipped, 0 bytes saved"));
    assert(output.includes("Integrity: clean — 0 broken local refs, 0 remote resource dependencies"));
    await node_write_text_file(`${root}/_grab/diagnostics/integrity.json`,
      '{"images_converted":2,"broken_local_references":3,"remote_resource_dependencies":1,"integrity_clean":false}');
    const incomplete = capture_status(root, false);
    assert(incomplete.includes("Integrity: incomplete — 3 broken local refs, 1 remote resource dependencies"));
    await node_write_text_file(`${root}/_grab/diagnostics/integrity.json`, '{"images_converted":1}');
    assert(!capture_status(root, false).includes("Finalization:"));
  } finally { await node_remove(root, { recursive: true }); }
});

test("status joins capture policy, platform, verification, and browser evidence", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-status-evidence-" });
  const state = new Seen(0);
  try {
    state.open(`${root}/_grab/state.db`);
    state.beginRun("crawl");
    state.close();
    await node_write_text_file(`${root}/_grab/grab.log`, "");
    const database = new DatabaseSync(`${root}/_grab/state.db`);
    try {
      database.prepare("INSERT INTO browser_sessions(run_id,generation,product) VALUES(1,7,'Chrome/140')").run();
      for (const [kind, url, outcome] of [
        ["page", "https://example.test/page-failed", "failed"],
        ["page", "https://example.test/page-retry", "retry"],
        ["asset", "https://example.test/a.css", "success"],
      ] as const) {
        database.prepare(`INSERT INTO capture_attempts(run_id,kind,key,attempt_index,outcome,site_policy_hash,policy_contributors_json)
          VALUES(1,?,?,1,?,'site-policy','[{"id":"shopify"},{"id":"substack"}]')`).run(kind, url, outcome);
      }
      database.prepare(`INSERT INTO platform_detections(run_id,page_key,host,platform,detector_id,evidence)
        VALUES(1,'https://example.test/','example.test','substack','meta-generator','substack.com')`).run();
      database.prepare(`INSERT INTO verification_runs(id,status,browser_session_id,pages_checked,pages_passed,pages_failed)
        VALUES(1,'failed',1,3,2,1)`).run();
      database.prepare(`INSERT INTO verification_pages(verification_run_id,page_key,status,failure_kind)
        VALUES(1,'https://example.test/','failed','external_request')`).run();
    } finally { database.close(); }
    const output = capture_status(root, false);
    for (const line of [
      "Capture evidence: 2 page attempts, 1 asset attempts, 1 browser generations",
      "Attempt outcomes: 1 failed, 1 retry records",
      "Site policy: site-policy",
      "Policy contributors: shopify, substack",
      "Detected platforms: substack",
      "Latest verification: failed — 3 checked, 2 passed, 1 failed, 1 external dependency failure",
      "Verification browser: generation 7 (Chrome/140)",
    ]) assert(output.includes(line), `missing evidence status line: ${line}\n${output}`);
  } finally { await node_remove(root, { recursive: true }); }
});

function capture_status(root: string, cpu: boolean): string {
  const lines: string[] = [];
  const original = console.log;
  console.log = (...values) => lines.push(values.join(" "));
  try { status_command(root, cpu); }
  finally { console.log = original; }
  return lines.join("\n");
}
