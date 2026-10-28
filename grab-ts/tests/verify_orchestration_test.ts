import { node_mkdir, node_read_file_info, node_remove, node_write_text_file } from "./support.ts";
import { DatabaseSync } from "node:sqlite";
import { BrowserError, HookFailurePolicy, HookPhase, Pool, RenderError, RenderPolicy, ScriptHook, VisualStabilityMode } from "shadowdriver";
import type { NetworkObservation, PageFingerprint } from "shadowdriver";
import * as verify from "../src/verify.ts";
import { Seen } from "../src/seen.ts";
import { assert, equal, rejects } from "./support.ts";

const pageKey = "https://source.example.test/";
const fingerprint: PageFingerprint = {
  visible_text_sha256: "source",
  visible_text_simhash: 0n,
  visible_text_bytes: 1000,
  visible_text_words: 10,
  element_count: 10,
  link_count: 1,
  image_count: 1,
  loaded_image_count: 1,
  stylesheet_count: 1,
  control_count: 0,
  document_width: 100,
  document_height: 100,
  viewport_width: 100,
  viewport_height: 100,
  text_truncated: false,
};

test("verification fingerprint parsing preserves u64 simhash and rejects incomplete or out-of-range values", () => {
  const encoded = fingerprint_json({ ...fingerprint, visible_text_simhash: 18_446_744_073_709_551_615n });
  const parsed = verify.fingerprint_from_json(encoded);
  assert(parsed !== null);
  equal(parsed.visible_text_sha256, "source");
  assert(parsed.visible_text_simhash === 18_446_744_073_709_551_615n);
  equal(parsed.document_height, 100);
  equal(parsed.text_truncated, false);
  equal(verify.fingerprint_from_json("null"), null);
  equal(verify.fingerprint_from_json(""), null);
  equal(verify.fingerprint_from_json(encoded.replace('"link_count":1,', "")), null);
  equal(verify.fingerprint_from_json(encoded.replace('"link_count":1', '"link_count":18446744073709551616')), null);
});

test("verification classification ranks external requests and local rendering failures", () => {
  equal(verify.classify_replay(fingerprint, { ...fingerprint, visible_text_bytes: 800 }, [], []), {
    failure_kind: null, failure_reason: "",
  });
  equal(verify.classify_replay(fingerprint, { ...fingerprint, visible_text_bytes: 500 }, [], []), {
    failure_kind: "visible_content_loss", failure_reason: "visible text shrank from 1000 to 500 bytes",
  });
  equal(verify.classify_replay(fingerprint, fingerprint, ["https://outside.test/a"], ["/a.css (HTTP 404)"]).failure_kind, "external_request");
  equal(verify.classify_replay(fingerprint, fingerprint, [], ["/a.css (HTTP 404)"]).failure_kind, "local_resource");
  equal(verify.gross_visible_content_loss({ ...fingerprint, visible_text_bytes: 199 }, { ...fingerprint, visible_text_bytes: 0 }), false);
  equal(verify.gross_visible_content_loss({ ...fingerprint, visible_text_bytes: 200 }, { ...fingerprint, visible_text_bytes: 119 }), true);
  equal(verify.gross_visible_content_loss({ ...fingerprint, visible_text_bytes: 200 }, { ...fingerprint, visible_text_bytes: 120 }), false);
});

test("verification egress and local-resource evidence is sorted, deduplicated, and bounded", () => {
  const observations = [
    network("https://b.example.test/", "Image", null, true, "network_access_policy"),
    network("https://a.example.test/", "Image", null, true, "network_access_policy"),
    network("https://a.example.test/", "Image", null, true, "network_access_policy"),
    network("https://c.example.test/", "Image", null, true, "net::ERR_FAILED"),
    network("https://d.example.test/", "Image", 200, false, ""),
  ];
  equal(verify.blocked_external_requests(observations), ["https://a.example.test/", "https://b.example.test/"]);
  equal(verify.local_resource_failures("http://127.0.0.1:9", [
    network("http://127.0.0.1:9/ok.css", "Stylesheet", 200, false, ""),
    network("https://cdn.example/a.css", "Stylesheet", null, true, "net::ERR_FAILED"),
    network("http://127.0.0.1:9/app.js", "Script", 500, true, ""),
    network("http://127.0.0.1:9/logo.png", "Image", 500, true, ""),
  ]), ["http://127.0.0.1:9/logo.png (HTTP 500)"]);
  equal(verify.blocked_external_requests(Array.from({ length: 30 }, (_, index) =>
    network(`https://host.test/${index}`, "Image", null, true, "network_access_policy"))).length, verify.MAX_ISSUE_SAMPLES);
  equal(verify.unique_limited(["b", "a", "b"]), ["a", "b"]);
});

test("verification mirror paths decode once and reject traversal", async () => {
  equal(verify.safe_mirror_relative("folder/a%20b.html"), "folder/a b.html");
  equal(verify.safe_mirror_relative("folder/a%252Fb.html"), "folder/a%2Fb.html");
  equal(verify.safe_mirror_relative("/index.html"), "index.html");
  equal(verify.safe_mirror_relative("/"), "");
  for (const target of ["../state.db", "%2e%2e/state.db", "folder/../state.db", "bad%zz.html"]) {
    await rejects(async () => verify.safe_mirror_relative(target), (error) => error instanceof verify.VerifyError);
  }
  equal(verify.content_type_for("app.css"), "text/css; charset=utf-8");
  equal(verify.content_type_for("photo.bin"), "application/octet-stream");
});

test("verification replay URLs, simhash, diagnostics JSON, and printed report match the CLI contract", () => {
  const origin = "http://127.0.0.1:9";
  equal(verify.replay_url(origin, ""), `${origin}/index.html`);
  equal(verify.replay_url(origin, "nested/page.html"), `${origin}/nested/page.html`);
  equal(verify.replay_url(origin, "a b.html"), `${origin}/a%20b.html`);
  equal(verify.simhash_similarity(0n, 0n), 1);
  equal(verify.simhash_similarity(0n, 1n), 1 - 1 / 64);
  equal(verify.simhash_similarity(0n, 0xffff_ffff_ffff_ffffn), 0);
  const failed: verify.VerificationPage = {
    key: pageKey, local_path: "index.html", status: "failed", failure_kind: "external_request",
    failure_reason: "1 external HTTP(S) request blocked", text_exact: true, text_similarity: 1,
    source: fingerprint, replay: fingerprint, external_requests: ['https://outside.test/a"b'],
    local_resource_failures: [],
  };
  assert(verify.verification_json(failed).includes('"text_similarity":1.000000'));
  assert(verify.verification_json(failed).includes('https://outside.test/a\\"b'));
  const lines: string[] = [];
  const original = console.log;
  console.log = (...values) => lines.push(values.join(" "));
  try { verify.print_verification({ pages_checked: 1, pages_passed: 0, pages_failed: 1, pages: [failed] }); }
  finally { console.log = original; }
  assert(lines.includes("FAIL"));
  assert(lines.includes("failure              external_request: 1 external HTTP(S) request blocked"));
  assert(lines.at(-1) === "Verification: 1 checked, 0 passed, 1 failed");
});

test("verify replays captured pages, stores browser evidence, and reports blocked requests", async () => {
  const root = await make_root("grab-verify-parity");
  const originalCreate = Pool.create;
  const defaultHook = new ScriptHook("pool-default", HookPhase.DOCUMENT_START, "1;", HookFailurePolicy.CONTINUE);
  const pool = new FakePool(
    fingerprint,
    [
      network("https://outside.test/image.png", "Image", null, true, "network_access_policy"),
      network("http://127.0.0.1:9/missing.css", "Stylesheet", 404, true, "HTTP 404"),
    ],
    [defaultHook],
  );
  const options: import("shadowdriver").BrowserOptions[] = [];
  try {
    await seed_page(root, "index.html", fingerprint_json(fingerprint));
    Pool.create = (configuration) => { options.push(configuration); return Promise.resolve(pool.asPool()); };
    const report = await verify.verify(root, null);
    equal([report.pages_checked, report.pages_passed, report.pages_failed], [1, 0, 1]);
    equal(report.pages[0]?.failure_kind, "external_request");
    equal(report.pages[0]?.external_requests, ["https://outside.test/image.png"]);
    assert(report.pages[0]?.local_resource_failures.some((failure) => failure.includes("missing.css (HTTP 404)")));
    assert(pool.rendered.length === 1 && /^http:\/\/127\.0\.0\.1:\d+\/index\.html$/.test(pool.rendered[0]!));
    equal(pool.terminated, true);
    equal(options[0]?.common.headless, true);
    equal(options[0]?.common.workers, 1);
    equal(options[0]?.common.collect_assets, false);
    equal(options[0]?.common.http_only, true);
    equal(options[0]?.common.settle, 1.5);
    equal(options[0]?.common.render_timeout, 120);
    equal(options[0]?.common.visual_stability, VisualStabilityMode.LAYOUT_ONLY);
    equal(options[0]?.backend.stealth, true);
    assert(options[0]?.backend.profile_dir !== root);
    assert(!(await node_read_file_info(String(options[0]?.backend.profile_dir)).then(() => true).catch(() => false)));
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT status,pages_checked,pages_passed,pages_failed FROM verification_runs").get(), {
        status: "failed", pages_checked: 1, pages_passed: 0, pages_failed: 1,
      });
      const row = db.prepare("SELECT status,failure_kind,diagnostics_json FROM verification_pages").get();
      equal(row?.status, "failed");
      equal(row?.failure_kind, "external_request");
      assert(String(row?.diagnostics_json).includes('"text_exact":true'));
      equal(db.prepare("SELECT generation,verification_run_id FROM browser_sessions").get(), { generation: 1, verification_run_id: 1 });
    } finally { db.close(); }
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("verify records pages without fingerprints without replaying them", async () => {
  const root = await make_root("grab-verify-no-fingerprint");
  const originalCreate = Pool.create;
  const pool = new FakePool(fingerprint, []);
  try {
    await seed_page(root, "index.html", "null");
    Pool.create = () => Promise.resolve(pool.asPool());
    const report = await verify.verify(root, null);
    equal([report.pages_checked, report.pages_passed, report.pages_failed], [1, 0, 1]);
    equal(report.pages[0]?.failure_kind, "source_fingerprint_missing");
    equal(report.pages[0]?.failure_reason, "no successful source fingerprint is available");
    equal([pool.rendered.length, pool.terminated], [0, true]);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT status,pages_checked,pages_failed,browser_session_id FROM verification_runs").get(), {
        status: "failed", pages_checked: 1, pages_failed: 1, browser_session_id: 1,
      });
    }
    finally { db.close(); }
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("verify closes a failed run when Chromium cannot start", async () => {
  const root = await make_root("grab-verify-startup-failure");
  const originalCreate = Pool.create;
  try {
    await seed_page(root, "index.html", fingerprint_json(fingerprint));
    Pool.create = () => Promise.reject(new Error("profile launch failed"));
    await rejects(
      () => verify.verify(root, null),
      (error) => error instanceof verify.VerifyError && error.message === "start replay browser: profile launch failed",
    );
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT status,pages_checked,pages_passed,pages_failed FROM verification_runs").get(), {
        status: "failed", pages_checked: 0, pages_passed: 0, pages_failed: 1,
      });
    } finally { db.close(); }
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("verify keeps diagnostics from a failed render and closes the run", async () => {
  const root = await make_root("grab-verify-render-error");
  const originalCreate = Pool.create;
  const blockedUrl = "https://outside.test/pixel.png";
  const diagnostics = {
    render_policy_hash: "fixture", stage_timings: [], hook_results: [],
    network_observations: [network(blockedUrl, "Image", null, true, "network_access_policy")],
    network_observations_truncated: false, total_network_observation_count: 1, fingerprint,
  };
  const failure = new RenderError(new BrowserError("backend", "net::ERR_CONNECTION_REFUSED"), undefined, diagnostics);
  const pool = new FakePool(fingerprint, [], [], failure);
  try {
    await seed_page(root, "index.html", fingerprint_json(fingerprint));
    Pool.create = () => Promise.resolve(pool.asPool());
    const report = await verify.verify(root, null);
    equal(report.pages[0]?.status, "failed");
    equal(report.pages[0]?.failure_kind, "offline_load");
    equal(report.pages[0]?.failure_reason, "net::ERR_CONNECTION_REFUSED");
    equal(report.pages[0]?.external_requests, [blockedUrl]);
    equal(report.pages[0]?.replay?.visible_text_bytes, 1000);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { equal(db.prepare("SELECT status,pages_failed FROM verification_runs").get(), { status: "failed", pages_failed: 1 }); }
    finally { db.close(); }
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("verify errors on missing captured pages without creating state", async () => {
  const root = await make_root("grab-verify-empty");
  try {
    await rejects(() => verify.verify(root, null), (error) => error instanceof verify.VerifyError && error.message.includes("no state.db found"));
    await node_mkdir(`${root}/_grab`, { recursive: true });
    const state = new Seen(0);
    state.open(`${root}/_grab/state.db`);
    state.close();
    await rejects(() => verify.verify(root, "https://missing.test/"), (error) => error instanceof verify.VerifyError && error.message.includes("no captured page matches"));
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { equal(db.prepare("SELECT COUNT(*) AS count FROM verification_runs").get(), { count: 0 }); }
    finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("verify selects captured pages by canonical URL, mirror path, and bare host URL", async () => {
  const root = await make_root("grab-verify-selection");
  const originalCreate = Pool.create;
  const requested: string[] = [];
  const pool = new FakePool(fingerprint, []);
  try {
    await seed_page(root, "index.html", fingerprint_json(fingerprint));
    await seed_page(root, "about/index.html", fingerprint_json(fingerprint), "https://source.example.test/about");
    Pool.create = () => Promise.resolve(pool.asPool());
    for (const target of [
      "https://source.example.test/about",
      "about/index.html",
      "source.example.test/about",
    ]) {
      const report = await verify.verify(root, target);
      equal(report.pages_checked, 1);
      equal(report.pages[0]?.local_path, "about/index.html");
      requested.push(report.pages[0]!.local_path);
    }
    equal(requested, ["about/index.html", "about/index.html", "about/index.html"]);
    equal(pool.rendered.length, 3);
  } finally { Pool.create = originalCreate; await node_remove(root, { recursive: true }); }
});

test("verify replay server is loopback only, serves mirror files, and stops cleanly", async () => {
  const root = await make_root("grab-verify-server");
  try {
    await node_write_text_file(`${root}/index.html`, "<html>root</html>");
    await node_mkdir(`${root}/nested`);
    await node_write_text_file(`${root}/nested/index.html`, "<html>nested</html>");
    await node_write_text_file(`${root}/app.css`, "body{}");
    const server = await verify.MirrorServer.start(root);
    assert(server.origin.startsWith("http://127.0.0.1:"));
    try {
      equal(await (await fetch(`${server.origin}/`)).text(), "<html>root</html>");
      equal(await (await fetch(`${server.origin}/nested`)).text(), "<html>nested</html>");
      equal((await fetch(`${server.origin}/app.css`)).headers.get("content-type"), "text/css; charset=utf-8");
      equal(await (await fetch(`${server.origin}/app.css?v=2`)).text(), "body{}");
      equal((await fetch(`${server.origin}/missing.html`)).status, 404);
      equal((await fetch(`${server.origin}/%2e%2e/state.db`)).status, 404);
      equal((await fetch(`${server.origin}/_grab/state.db`)).status, 404);
      equal((await fetch(`${server.origin}/app.css`, { method: "HEAD" })).status, 200);
      const head = await fetch(`${server.origin}/app.css`, { method: "HEAD" });
      equal(await head.text(), "");
    } finally { await server.stop(); await server.stop(); }
  } finally { await node_remove(root, { recursive: true }); }
});

class FakePool {
  readonly rendered: string[] = [];
  readonly policies: RenderPolicy[] = [];
  terminated = false;

  constructor(
    private readonly replay: PageFingerprint,
    private readonly observations: readonly NetworkObservation[],
    private readonly baseHooks: readonly ScriptHook[] = [],
    private readonly renderError: Error | undefined = undefined,
  ) {}

  asPool(): Pool {
    return {
      default_render_policy: () => new RenderPolicy({ hooks: [...this.baseHooks] }),
      render: async (url: string, policy?: RenderPolicy) => {
        this.rendered.push(url);
        assert(policy !== undefined);
        this.policies.push(policy);
        if (this.renderError !== undefined) throw this.renderError;
        equal(policy.collect_assets, false);
        equal(policy.network_access.block_unmatched_http, true);
        equal(policy.network_access.allowed_http_origins.length, 1);
        equal(policy.network_access.allowed_http_origins[0], new URL(url).origin);
        equal(policy.hooks.map((hook) => hook.id), ["pool-default", verify.NEUTRALIZE_REMOTE_NAVIGATION_HOOK_ID]);
        equal(policy.hooks[0]?.phase, HookPhase.DOCUMENT_START);
        equal(policy.hooks[1]?.phase, HookPhase.AFTER_INITIAL_SETTLE);
        equal(policy.hooks[1]?.failure_policy, HookFailurePolicy.CONTINUE);
        assert(policy.hooks[1]?.source.includes("a[href], area[href]"));
        const origin = new URL(url).origin;
        const observations = this.observations.map((item) => item.url.startsWith("http://127.0.0.1:9/")
          ? { ...item, url: `${origin}${new URL(item.url).pathname}` }
          : item);
        return { diagnostics: { fingerprint: this.replay, network_observations: observations } };
      },
      provenance: async () => ({ generation: 1, product: "Chrome/0", revision: "fixture", protocol_version: "1.3",
        user_agent: "fixture", js_version: "0", headless: true, viewport_width: 100, viewport_height: 100,
        identity_mode: "emulated",
    instrumentation: "instrumented_capture",
    native_compatibility: "disabled",
    launch_policy_verified: true,
        locale: "en-US", timezone: "America/Los_Angeles", launch_policy_hash: "fixture", capture_build_hash: "fixture",
        extensions: [], observed_extension_ids: [], capture_components: [] }),
      terminate: async () => { this.terminated = true; },
    } as unknown as Pool;
  }
}

function fingerprint_json(value: PageFingerprint): string {
  return JSON.stringify({ ...value, visible_text_simhash: value.visible_text_simhash.toString() });
}

async function make_root(prefix: string): Promise<string> {
  const parent = `${process.cwd()}/../.work/tmp`;
  await node_mkdir(parent, { recursive: true });
  const root = `${parent}/${prefix}-${crypto.randomUUID()}`;
  await node_mkdir(root, { recursive: false });
  return root;
}

function network(url: string, resource_type: string, status: number | null, failed: boolean, failure_reason: string): NetworkObservation {
  return { url, resource_type, status, failed, failure_reason, from_cache: false, body_collected: false } as NetworkObservation;
}

async function seed_page(root: string, localPath: string, fingerprintJson: string, key = pageKey): Promise<void> {
  const path = `${root}/_grab/state.db`;
  const state = new Seen(0);
  state.open(path);
  state.beginRun("crawl");
  state.offerPage(key, key, 0, "", "seed");
  state.markVisitedMeta(key, key, { localPath, contentType: "text/html", contentLength: 100, contentHash: "fixture" });
  state.close();
  const database = new DatabaseSync(path);
  try {
    database.prepare(`INSERT INTO capture_attempts(run_id,kind,key,attempt_index,outcome,fingerprint_json)
      VALUES((SELECT MAX(id) FROM crawl_runs),'page',?,1,'success',?)`).run(key, fingerprintJson);
  } finally { database.close(); }
}
