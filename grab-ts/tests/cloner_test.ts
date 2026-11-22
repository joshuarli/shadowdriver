import { node_make_temp_dir, node_mkdir, node_read_file, node_read_file_info, node_read_text_file, node_remove, node_symlink, node_write_text_file } from "./support.ts";
import { BrowserError, RenderError, RenderPolicy, RenderStage } from "shadowdriver";
import { DatabaseSync } from "node:sqlite";
import { BrowserCircuit } from "../src/admission.ts";
import { explain, render_explain } from "../src/explain.ts";
import { Cloner, type CrawlBrowser, type CrawlPageCapture } from "../src/cloner.ts";
import { Downloader } from "../src/download.ts";
import { MAX_ROBOTS_BYTES } from "../src/robots.ts";
import { ResponseTooLargeError } from "../src/http_body.ts";
import { Seen } from "../src/seen.ts";
import { Kind, Url, local_path, rel } from "../src/urlx.ts";
import { assert, equal, rejects, serve } from "./support.ts";

function capture(url: string, html: string): CrawlPageCapture {
  const padding = Math.max(0, 512 - new TextEncoder().encode(html).byteLength);
  return {
    html: html + " ".repeat(padding), final_url: url, collected_responses: [], canvas_data_uris: [],
    document_metadata: { status: 200, headers: [], header: () => undefined },
  };
}

test("Cloner downloads and rewrites nested CSS dependencies", async () => {
  const requests: string[] = [];
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    if (path === "/styles/main.css") return new Response('@import "nested.css";body{background:url(../image.svg#icon)}', { headers: { "content-type": "text/css" } });
    if (path === "/styles/nested.css") return new Response(".x{color:red}", { headers: { "content-type": "text/css" } });
    return new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-css-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><head><link rel="stylesheet" href="/styles/main.css"></head><body>page</body></html>')) };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, persist: false, follow_sitemap: false }, browser).run();
    equal(result.failures, []);
    equal(result.assets, 3);
    assert(requests.includes("/styles/nested.css") && requests.includes("/image.svg"));
    const sheet = local_path("127.0.0.1", Url.parse(`${server.origin}/styles/main.css`), Kind.ASSET, "_grab");
    const css = await node_read_text_file(`${root}/${sheet}`);
    assert(css.includes('url("../image.svg#icon")'), css);
    assert(result.finalization.integrity_clean);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner deduplicates repeated page links while workers race", async () => {
  const rendered: string[] = [];
  const root = await node_make_temp_dir({ prefix: "grab-page-dedup-" });
  const browser: CrawlBrowser = { render: async (url) => {
    rendered.push(new URL(url).pathname);
    const html = new URL(url).pathname === "/"
      ? '<html><body><a href="/child">one</a><a href="/child">two</a></body></html>'
      : "<html><body>child</body></html>";
    await new Promise((resolve) => setTimeout(resolve, 5));
    return capture(url, html);
  } };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, workers: 2, follow_sitemap: false }, browser).run();
    equal(result.pages, 2);
    equal(rendered.filter((path) => path === "/child").length, 1);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT reason,accepted FROM discovery_events WHERE canonical_key='https://example.com/child' ORDER BY accepted DESC").all(), [
        { reason: "queued", accepted: 1 }, { reason: "duplicate", accepted: 0 },
      ]);
    } finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner localizes shared asset references after the asset is already queued", async () => {
  const requests: string[] = [];
  const server = await serve((request) => {
    requests.push(new URL(request.url).pathname);
    return new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-shared-asset-" });
  const browser: CrawlBrowser = { render: (url) => {
    const html = new URL(url).pathname === "/"
      ? '<html><body><a href="/child">child</a><img src="/shared.svg"></body></html>'
      : '<html><body><img src="/shared.svg"></body></html>';
    return Promise.resolve(capture(url, html));
  } };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, http_only: true, follow_sitemap: false }, browser).run();
    const pagePath = local_path("127.0.0.1", Url.parse(`${server.origin}/child`), Kind.PAGE, "_grab");
    const assetPath = local_path("127.0.0.1", Url.parse(`${server.origin}/shared.svg`), Kind.ASSET, "_grab");
    const childHtml = await node_read_text_file(`${root}/${pagePath}`);
    equal(result.pages, 2);
    equal(result.assets, 1);
    equal(requests, ["/shared.svg"]);
    assert(childHtml.includes(`src="${rel("child", assetPath)}"`), childHtml);
    assert(!childHtml.includes(`${server.origin}/shared.svg`), childHtml);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner checks the page limit before offering discovered links", async () => {
  const rendered: string[] = [];
  const root = await node_make_temp_dir({ prefix: "grab-page-limit-" });
  const browser: CrawlBrowser = { render: (url) => {
    const path = new URL(url).pathname;
    rendered.push(path);
    return Promise.resolve(capture(url, path === "/" ? '<html><body><a href="/first">first</a><a href="/second">second</a></body></html>' : "<html></html>"));
  } };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, max_pages: 2, follow_sitemap: false }, browser).run();
    equal(result.pages, 2);
    equal(rendered, ["/", "/first"]);
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner persists queued and out-of-scope HTML discovery decisions for explain", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-discovery-explain-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, new URL(url).pathname === "/"
    ? '<html><body><a href="/allowed/child">allowed</a><a href="/outside">outside</a></body></html>'
    : "<html><body>child</body></html>")) };
  try {
    await new Cloner("https://example.com/", { out_dir: root, scope_prefix: "/allowed", follow_sitemap: false }, browser).run();
    const queued = explain(root, "https://example.com/allowed/child");
    const excluded = explain(root, "https://example.com/outside");
    equal(queued.discoveries.map(({ accepted, reason }) => [accepted, reason]), [[true, "queued"]]);
    equal(excluded.discoveries.map(({ accepted, reason }) => [accepted, reason]), [[false, "out-of-scope"]]);
    assert(render_explain(excluded).includes("page rejected (out-of-scope, 1 occurrence)"));
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner persists page and asset run-error counters", async () => {
  const server = await serve(() => new Response("missing", { status: 404 }));
  const root = await node_make_temp_dir({ prefix: "grab-run-counters-" });
  const browser: CrawlBrowser = { render: (url) => {
    const path = new URL(url).pathname;
    const html = path === "/"
      ? '<html><body><a href="/missing-page">missing page</a><img src="/missing-asset.svg"></body></html>'
      : "<html><body>missing</body></html>";
    const result = capture(url, html);
    return Promise.resolve(path === "/missing-page"
      ? { ...result, document_metadata: { ...result.document_metadata, status: 404 } }
      : result);
  } };
  try {
    await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false }, browser).run();
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT pages,assets,page_errors,asset_errors,skipped FROM crawl_runs").get(), {
        pages: 1, assets: 0, page_errors: 1, asset_errors: 1, skipped: 0,
      });
    } finally { db.close(); }
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner records sitemap path-scope rejections and queues in-scope entries", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-sitemap-scope-" });
  let origin = "";
  const server = await serve((request) => {
    const url = new URL(request.url);
    if (url.pathname === "/robots.txt") return new Response(`User-agent: *\nSitemap: ${origin}/sitemap.xml\n`);
    if (url.pathname === "/sitemap.xml") return new Response(`<urlset><url><loc>${origin}/about</loc></url><url><loc>${origin}/docs/public</loc></url><url><loc>${origin}/docs/private/x</loc></url></urlset>`, { headers: { "content-type": "application/xml" } });
    return new Response("not found", { status: 404 });
  });
  origin = server.origin;
  const rendered: string[] = [];
  const browser: CrawlBrowser = { render: (url) => {
    rendered.push(new URL(url).pathname);
    return Promise.resolve(capture(url, "<html><body>page</body></html>"));
  } };
  try {
    await new Cloner(`${origin}/`, { out_dir: root, scope_prefix: "/docs", exclude_paths: ["private"], respect_robots: true }, browser).run();
    equal(rendered, ["/", "/docs/public"]);
    const decisions = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(decisions.prepare("SELECT canonical_key,accepted,reason FROM discovery_events WHERE discovery_source='sitemap' ORDER BY canonical_key").all(), [
        { canonical_key: `${origin}/about`, accepted: 0, reason: "out-of-scope" },
        { canonical_key: `${origin}/docs/private/x`, accepted: 0, reason: "out-of-scope" },
      ]);
    } finally { decisions.close(); }
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner persists successful asset capture evidence and links the manifest", async () => {
  const server = await serve(() => new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } }));
  const root = await node_make_temp_dir({ prefix: "grab-asset-attempt-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, `<html><body><img src="${server.origin}/asset.svg"></body></html>`)) };
  try {
    await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false }, browser).run();
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      const attempt = db.prepare("SELECT id,outcome,capture_policy_hash,content_hash,http_status FROM capture_attempts WHERE kind='asset'").get();
      assert(attempt !== undefined);
      equal(attempt.outcome, "success");
      assert(typeof attempt.capture_policy_hash === "string" && attempt.capture_policy_hash.length === 64);
      assert(typeof attempt.content_hash === "string" && attempt.content_hash.length === 64);
      equal(attempt.http_status, 200);
      equal(db.prepare("SELECT latest_attempt_id FROM capture_manifest WHERE kind='asset'").get()?.latest_attempt_id, attempt.id);
    } finally { db.close(); }
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner uses the browser-selected image source when a width variant is unavailable", async () => {
  const requests: string[] = [];
  const server = await serve((request) => {
    const url = new URL(request.url);
    requests.push(`${url.pathname}${url.search}`);
    return url.searchParams.has("width")
      ? new Response("missing variant", { status: 404 })
      : new Response("source image", { headers: { "content-type": "image/jpeg" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-image-fallback-" });
  const sourceUrl = `${server.origin}/image.jpg`;
  const sourceBytes = new TextEncoder().encode("browser source image");
  const browser: CrawlBrowser = { render: (url) => Promise.resolve({
    ...capture(url, '<html><body><img src="/image.jpg?width=100"></body></html>'),
    collected_responses: [{ url: sourceUrl, body: sourceBytes, content_type: "image/jpeg", source: "cdp", metadata: { status: 200, headers: [], header: () => undefined } }],
  }) };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false }, browser).run();
    const selected = Url.parse(`${server.origin}/image.jpg?width=100`);
    const path = local_path("127.0.0.1", selected, Kind.ASSET, "_grab");
    equal(result.failures, []);
    equal(requests, ["/image.jpg?width=100"]);
    equal(Array.from(await node_read_file(`${root}/${path}`)), Array.from(sourceBytes));
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner skips oversized browser-collected asset bodies", async () => {
  let networkRequests = 0;
  const server = await serve(() => { networkRequests++; return new Response("missing", { status: 404 }); });
  const root = await node_make_temp_dir({ prefix: "grab-collected-oversize-" });
  const url = `${server.origin}/image.jpg`;
  const browser: CrawlBrowser = { render: (pageUrl) => Promise.resolve({
    ...capture(pageUrl, '<html><body><img src="/image.jpg"></body></html>'),
    collected_responses: [{ url, body: new TextEncoder().encode("1234"), content_type: "image/jpeg", source: "cdp", metadata: { status: 200, headers: [], header: () => undefined } }],
  }) };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, max_asset_bytes: 3, follow_sitemap: false }, browser).run();
    equal(networkRequests, 1);
    equal(result.assets, 0);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { equal(db.prepare("SELECT outcome FROM capture_attempts WHERE kind='asset'").get()?.outcome, "failed"); }
    finally { db.close(); }
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner skips an oversized srcset source fallback", async () => {
  const requests: string[] = [];
  const server = await serve((request) => {
    const url = new URL(request.url);
    requests.push(`${url.pathname}${url.search}`);
    return url.searchParams.has("width")
      ? new Response("missing variant", { status: 404 })
      : new Response("1234", { headers: { "content-type": "image/jpeg" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-srcset-oversize-" });
  const sourceUrl = `${server.origin}/image.jpg`;
  const browser: CrawlBrowser = { render: (url) => Promise.resolve({
    ...capture(url, '<html><body><img src="/image.jpg?width=100"></body></html>'),
    collected_responses: [{ url: sourceUrl, body: new TextEncoder().encode("1234"), content_type: "image/jpeg", source: "cdp", metadata: { status: 200, headers: [], header: () => undefined } }],
  }) };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, max_asset_bytes: 3, follow_sitemap: false }, browser).run();
    equal(requests, ["/image.jpg?width=100", "/image.jpg"]);
    equal(result.failures, []);
    equal(result.assets, 0);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { equal(db.prepare("SELECT outcome FROM capture_attempts WHERE kind='asset'").get()?.outcome, "skipped"); }
    finally { db.close(); }
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner persists rendered readiness, diagnostics, and browser generation evidence", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-capture-evidence-" });
  const provenance = {
    generation: 1,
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
    timezone: "UTC",
    launch_policy_hash: "launch",
    capture_build_hash: "capture",
    observed_extension_ids: [],
    extensions: [],
    capture_components: [],
  } as const;
  const browser: CrawlBrowser = {
    render: (url) => Promise.resolve({
      ...capture(url, "<html><body>captured page</body></html>"),
      browser_generation: 1,
      readiness: { termination: "stable" } as NonNullable<CrawlPageCapture["readiness"]>,
      diagnostics: {
        render_policy_hash: "render-policy",
        stage_timings: [{ stage: RenderStage.SERIALIZATION, elapsed_ms: 1 }],
        hook_results: [],
        network_observations: [],
        network_observations_truncated: false,
        total_network_observation_count: 0,
        fingerprint: {
          visible_text_sha256: "visible-hash",
          visible_text_simhash: 5n,
          visible_text_bytes: 13,
          visible_text_words: 2,
          element_count: 2,
          link_count: 0,
          image_count: 0,
          loaded_image_count: 0,
          stylesheet_count: 0,
          control_count: 0,
          document_width: 1280,
          document_height: 720,
          viewport_width: 1280,
          viewport_height: 720,
          text_truncated: false,
        },
      },
    }),
    provenance: () => Promise.resolve(provenance),
  };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(result.failures, []);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT COUNT(*) AS count FROM browser_sessions").get()?.count, 1);
      const attempt = db.prepare(`SELECT a.outcome,a.browser_session_id,a.readiness_termination,a.readiness_json,
        a.stage_timings_json,a.fingerprint_json,s.generation,s.identity_mode FROM capture_attempts a JOIN browser_sessions s ON s.id=a.browser_session_id`).get();
      assert(attempt !== undefined);
      equal(attempt.outcome, "success");
      equal(attempt.readiness_termination, "stable");
      equal(attempt.generation, 1);
      equal(attempt.identity_mode, "emulated");
      assert(typeof attempt.browser_session_id === "number");
      assert(String(attempt.readiness_json).includes('"termination":"stable"'));
      assert(String(attempt.stage_timings_json).includes('"stage":"serialization"'));
      assert(String(attempt.fingerprint_json).includes('"visible_text_sha256":"visible-hash"'));
      equal(JSON.parse(String(attempt.fingerprint_json)).visible_text_simhash, 5);
    } finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner reuses captured assets through the crawler's query and transport canonicalization", async () => {
  let requests = 0;
  const server = await serve(() => { requests++; return new Response("network body"); });
  const root = await node_make_temp_dir({ prefix: "grab-response-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve({
    ...capture(url, '<html><body><img src="/image.svg?z=1&a=2"></body></html>'),
    collected_responses: [{ url: `${server.origin}/image.svg?z=1&a=2`, body: new TextEncoder().encode("<svg/>"), content_type: "image/svg+xml", source: "cdp", metadata: { status: 200, headers: [], header: () => undefined } }],
  }) };
  try {
    const seed = server.origin.replace("http:", "https:");
    const result = await new Cloner(seed, { out_dir: root, persist: false, follow_sitemap: false, http_only: true }, browser).run();
    equal(result.failures, []);
    equal(result.assets, 1);
    equal(requests, 0);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Downloader consumes a collected response once and drops responses outside the needed set", async () => {
  const requests: string[] = [];
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    return new Response(`network ${path}`);
  });
  const firstUrl = `${server.origin}/first.svg`;
  const unusedUrl = `${server.origin}/unused.svg`;
  const downloader = new Downloader({ httpOnly: true });
  const collected = (url: string, body: string) => ({
    url,
    body: new TextEncoder().encode(body),
    content_type: "image/svg+xml",
    source: "cdp" as const,
    metadata: { status: 200, headers: [], header: () => undefined },
  });
  try {
    downloader.remember([collected(firstUrl, "captured first"), collected(unusedUrl, "captured unused")], [firstUrl]);
    equal(new TextDecoder().decode((await downloader.get(firstUrl, "")).bytes), "captured first");
    equal(new TextDecoder().decode((await downloader.get(firstUrl, "")).bytes), "network /first.svg");
    equal(new TextDecoder().decode((await downloader.get(unusedUrl, "")).bytes), "network /unused.svg");
    equal(requests, ["/first.svg", "/unused.svg"]);
  } finally { downloader.close(); await server.close(); }
});

test("Cloner keeps collected responses only when the current page rewrite references them", async () => {
  const requests: string[] = [];
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    return new Response("network asset", { headers: { "content-type": "image/svg+xml" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-collected-reference-filter-" });
  const laterUrl = `${server.origin}/later.svg`;
  const browser: CrawlBrowser = { render: (url) => {
    const page = new URL(url).pathname;
    const result = capture(url, page === "/"
      ? '<html><body><a href="/child">child</a></body></html>'
      : '<html><body><img src="/later.svg"></body></html>');
    return Promise.resolve(page === "/" ? {
      ...result,
      collected_responses: [
        { url: laterUrl, body: new TextEncoder().encode("captured later"), content_type: "image/svg+xml", source: "cdp", metadata: { status: 200, headers: [], header: () => undefined } },
      ],
    } : result);
  } };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, persist: false, http_only: true, follow_sitemap: false }, browser).run();
    equal(result.failures, []);
    equal(result.pages, 2);
    equal(requests, ["/later.svg"]);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner does not request provenance for a render without a browser generation", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-no-generation-" });
  let provenanceCalls = 0;
  const browser: CrawlBrowser = {
    render: (url) => Promise.resolve(capture(url, "<html><body>page without generation</body></html>")),
    provenance: () => { provenanceCalls++; throw new Error("generation-less render must not request provenance"); },
  };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(result.failures, []);
    equal(provenanceCalls, 0);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT COUNT(*) AS count FROM browser_sessions").get()?.count, 0);
      equal(db.prepare("SELECT browser_session_id FROM capture_attempts WHERE kind='page'").get()?.browser_session_id, null);
    } finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner skips rendering and provenance when the site is already cancelled", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-cancelled-site-" });
  const cancellation = new AbortController();
  cancellation.abort("interrupted");
  let renderCalls = 0;
  let provenanceCalls = 0;
  const browser: CrawlBrowser = {
    render: (url) => { renderCalls++; return Promise.resolve(capture(url, "<html></html>")); },
    provenance: () => { provenanceCalls++; throw new Error("cancelled site must not request provenance"); },
  };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser, { cancellation: cancellation.signal }).run();
    equal(result.termination_reason, "interrupted");
    equal([renderCalls, provenanceCalls], [0, 0]);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT COUNT(*) AS count FROM browser_sessions").get()?.count, 0);
      equal(db.prepare("SELECT COUNT(*) AS count FROM capture_attempts").get()?.count, 0);
      equal(db.prepare("SELECT status FROM crawl_runs ORDER BY id DESC LIMIT 1").get()?.status, "interrupted");
      equal(db.prepare("SELECT COUNT(*) AS count FROM pages WHERE status='seen'").get()?.count, 0);
    } finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner does not retry a render error after cancellation", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-cancelled-render-" });
  const cancellation = new AbortController();
  let started!: () => void;
  const renderStarted = new Promise<void>((resolve) => { started = resolve; });
  const browser: CrawlBrowser = {
    render: () => new Promise((_resolve, reject) => {
      started();
      cancellation.signal.addEventListener("abort", () => reject(new Error("render pool is closed")), { once: true });
    }),
  };
  const warnings: string[] = [];
  const originalWarn = console.warn;
  console.warn = (...args) => warnings.push(args.map(String).join(" "));
  try {
    const run = new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser, { cancellation: cancellation.signal }).run();
    await renderStarted;
    cancellation.abort("interrupted");
    const result = await run;
    equal(result.failures, []);
    equal(warnings, []);
  } finally {
    console.warn = originalWarn;
    await node_remove(root, { recursive: true });
  }
});

test("Cloner preserves hidden states only when offline reveal is disabled and retains browser defaults", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-reveal-" });
  const base = new RenderPolicy({ settle: 0.25, scroll: false });
  try {
    for (const reveal of [true, false]) {
      const browser: CrawlBrowser = {
        default_render_policy: () => base,
        render: (url, policy) => {
          equal(policy?.settle, 0.25);
          equal(policy?.hooks.some((hook) => hook.id === "grab.offline-reveal-static-components"), reveal);
          return Promise.resolve(capture(url, '<html><body><div data-grab-hidden style="display:none">Hidden state</div></body></html>'));
        },
      };
      const output = `${root}/${reveal}`;
      await new Cloner("https://example.com/", { out_dir: output, persist: false, follow_sitemap: false, offline_reveal: reveal }, browser).run();
      equal((await node_read_text_file(`${output}/index.html`)).includes("Hidden state"), !reveal);
      equal(base.hooks, []);
    }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner recaptures a Shopify seed with the platform request policy", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-shopify-policy-" });
  const policies: RenderPolicy[] = [];
  const browser: CrawlBrowser = {
    render: (url, policy) => {
      if (policy !== undefined) policies.push(policy);
      return Promise.resolve(capture(url, '<html data-shopify-shell="ready"><link href="/shop/theme.css"></html>'));
    },
  };
  try {
    await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(policies.length, 2);
    assert(!policies[0]!.network_access.blocked_http_url_prefixes.includes("/cdn/shopifycloud/checkout-web/"));
    assert(policies[1]!.network_access.blocked_http_url_prefixes.includes("/cdn/shopifycloud/checkout-web/"));
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      const attempts = db.prepare("SELECT site_policy_hash,policy_contributors_json,outcome FROM capture_attempts ORDER BY attempt_index").all();
      equal(attempts.length, 2);
      assert(attempts[0]!.site_policy_hash !== attempts[1]!.site_policy_hash);
      assert(String(attempts[1]!.policy_contributors_json).includes("platform.shopify"));
      equal(attempts.map((attempt) => attempt.outcome), ["success", "success"]);
      equal(db.prepare("SELECT seed_recaptured FROM platform_detections WHERE platform='shopify'").get()?.seed_recaptured, 1);
      assert(db.prepare("SELECT latest_attempt_id FROM capture_manifest WHERE kind='page'").get()?.latest_attempt_id !== null);
    } finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner preserves a resumable partial mirror when its runtime budget expires", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-runtime-budget-" });
  let entered = false;
  const browser: CrawlBrowser = {
    render: async (url) => {
      entered = true;
      await new Promise((resolve) => setTimeout(resolve, 25));
      return capture(url, "<html><body>partial</body></html>");
    },
  };
  try {
    const result = await new Cloner("https://example.com/", {
      out_dir: root,
      follow_sitemap: false,
      max_runtime: 1,
    }, browser).run();
    assert(entered);
    equal(result.runtime_expired, true);
    equal(result.finalization.infrastructure_error, "skipped: max-runtime");
    assert(!(await node_read_file_info(`${root}/_grab/diagnostics/integrity.json`).catch(() => null)));
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT status,termination_reason FROM crawl_runs ORDER BY id DESC LIMIT 1").get(), {
        status: "interrupted", termination_reason: "runtime-budget",
      });
    }
    finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner treats a shared runtime-budget signal as a bounded partial run", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-shared-runtime-budget-" });
  const budget = new AbortController();
  const browser: CrawlBrowser = {
    render: async (url) => {
      await new Promise((resolve) => setTimeout(resolve, 25));
      return capture(url, "<html><body>partial</body></html>");
    },
  };
  try {
    setTimeout(() => budget.abort("runtime-budget"), 1);
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser, { cancellation: budget.signal }).run();
    equal(result.runtime_expired, true);
    equal(result.finalization.infrastructure_error, "skipped: max-runtime");
    assert(!(await node_read_file_info(`${root}/index.html`).catch(() => null)));
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { equal(db.prepare("SELECT status FROM crawl_runs ORDER BY id DESC LIMIT 1").get()?.status, "interrupted"); }
    finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner preserves explicit interruption separately from a runtime deadline", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-shared-interrupt-" });
  const cancellation = new AbortController();
  const browser: CrawlBrowser = {
    render: async (url) => {
      await new Promise((resolve) => setTimeout(resolve, 25));
      return capture(url, "<html><body>partial</body></html>");
    },
  };
  try {
    setTimeout(() => cancellation.abort("interrupted"), 1);
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser, { cancellation: cancellation.signal }).run();
    equal(result.runtime_expired, false);
    equal(result.termination_reason, "interrupted");
    equal(result.finalization.infrastructure_error, "skipped: interrupted");
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { equal(db.prepare("SELECT status FROM crawl_runs ORDER BY id DESC LIMIT 1").get()?.status, "interrupted"); }
    finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner keeps the requested page path after a redirect and resolves assets against the final URL", async () => {
  const requests: string[] = [];
  const server = await serve((request) => { requests.push(new URL(request.url).pathname); return new Response("<svg/>"); });
  const root = await node_make_temp_dir({ prefix: "grab-redirect-" });
  const browser: CrawlBrowser = { render: () => Promise.resolve(capture(`${server.origin}/nested/final`, '<html><head></head><body><img src="asset.svg"></body></html>')) };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, persist: false, follow_sitemap: false }, browser).run();
    equal(result.failures, []);
    const html = await node_read_text_file(`${root}/index.html`);
    assert(html.includes("nested/asset.svg"), html);
    equal(requests, ["/nested/asset.svg"]);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner unwraps RenderError HTTP 404 into terminal not_found state", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-http-error-" });
  const browser: CrawlBrowser = { render: () => Promise.reject(new RenderError(new BrowserError("http_status", "HTTP 404", "https://example.com/", 404), 1, {
    render_policy_hash: "test", stage_timings: [], hook_results: [], network_observations: [], network_observations_truncated: false,
    total_network_observation_count: 0, fingerprint: undefined,
  })) };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(result.failures, []);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { equal(db.prepare("SELECT status FROM pages").get()?.status, "not_found"); }
    finally { db.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner update reuses completed assets while keeping their HTML references local", async () => {
  let requests = 0;
  const server = await serve(() => { requests++; return new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } }); });
  const root = await node_make_temp_dir({ prefix: "grab-update-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><head></head><body><img src="/image.svg"></body></html>')) };
  try {
    await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false }, browser).run();
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false, update: true }, browser).run();
    equal(result.failures, []);
    equal(requests, 1);
    const html = await node_read_text_file(`${root}/index.html`);
    assert(html.includes(`src="_grab/${new URL(server.origin).hostname}/image.svg"`), html);
    assert(!html.includes(`src="${server.origin}/image.svg"`), html);
    assert(result.finalization.integrity_clean);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner rejects unsafe reserved namespaces at construction", () => {
  const browser: CrawlBrowser = { render: () => Promise.reject(new Error("browser must not run")) };
  for (const reserved of ["../escape", "/absolute", "nested/path", "..", ".", "bad\\name"]) {
    let rejected = false;
    try { new Cloner("https://example.com/", { out_dir: ".work/never", reserved }, browser); }
    catch (error) { rejected = error instanceof TypeError; }
    assert(rejected, `accepted unsafe reserved path ${reserved}`);
  }
});

test("Cloner keeps a failed page write retryable after reopening state", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-page-link-" });
  const victim = `${root}-victim`;
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, "<html><body>replacement</body></html>")) };
  try {
    await node_write_text_file(victim, "keep this file");
    await node_symlink(victim, `${root}/index.html`);
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    assert(result.failures.some((failure) => failure.includes("unsafe mirror-local path")), JSON.stringify(result.failures));
    equal(await node_read_text_file(victim), "keep this file");
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT failure_kind FROM capture_manifest WHERE kind='page'").get()?.failure_kind, "page-write");
      equal(db.prepare("SELECT outcome,failure_kind FROM capture_attempts").get(), { outcome: "rejected", failure_kind: "page-write" });
    } finally { db.close(); }
    const resumed = new Seen(0);
    const loaded = resumed.open(`${root}/_grab/state.db`);
    try {
      equal(loaded.visitedCount, 0);
      equal(loaded.unseen, []);
      equal(resumed.failedEntries(), [["https://example.com/", "https://example.com/"]]);
    } finally { resumed.close(); }
  } finally { await node_remove(root, { recursive: true }); await node_remove(victim); }
});

test("Cloner refuses to publish an asset through an existing symlink", async () => {
  const server = await serve(() => new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } }));
  const root = await node_make_temp_dir({ prefix: "grab-asset-link-" });
  const victim = `${root}-victim`;
  const assetPath = local_path("127.0.0.1", Url.parse(`${server.origin}/image.svg`), Kind.ASSET, "_grab");
  try {
    await node_write_text_file(victim, "keep this asset");
    const slash = assetPath.lastIndexOf("/");
    await node_mkdir(`${root}/${assetPath.slice(0, slash)}`, { recursive: true });
    await node_symlink(victim, `${root}/${assetPath}`);
    const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><body><img src="/image.svg"></body></html>')) };
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, persist: false, follow_sitemap: false }, browser).run();
    assert(result.failures.some((failure) => failure.includes("unsafe mirror-local path")), JSON.stringify(result.failures));
    equal(await node_read_text_file(victim), "keep this asset");
  } finally { await server.close(); await node_remove(root, { recursive: true }); await node_remove(victim); }
});

test("Cloner applies robots rules to pages while preserving asset crawling", async () => {
  const requests: string[] = [];
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    if (path === "/robots.txt") return new Response("User-agent: *\nDisallow: /private/\n");
    return new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-robots-assets-" });
  const rendered: string[] = [];
  const browser: CrawlBrowser = { render: (url) => {
    rendered.push(new URL(url).pathname);
    return Promise.resolve(capture(url, '<html><body><a href="/private/page">private page</a><img src="/private/no.svg"><img src="/public/yes.svg"></body></html>'));
  } };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false, respect_robots: true }, browser).run();
    equal(result.failures, []);
    equal(rendered, ["/"]);
    assert(requests.includes("/private/no.svg"), JSON.stringify(requests));
    assert(requests.includes("/public/yes.svg"), JSON.stringify(requests));
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT status FROM pages WHERE url LIKE '%/private/page'").get()?.status, "skipped");
      equal(db.prepare("SELECT skipped FROM crawl_runs ORDER BY id DESC LIMIT 1").get()?.skipped, 1);
    } finally { db.close(); }
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner does not follow robots redirects", async () => {
  const requests: string[] = [];
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    if (path === "/robots.txt") return new Response(null, { status: 302, headers: { location: "/robots-target.txt" } });
    if (path === "/robots-target.txt") return new Response("User-agent: *\nDisallow: /private/\n");
    return new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-robots-redirect-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><body><img src="/private/no.svg"></body></html>')) };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, persist: false, follow_sitemap: false, respect_robots: true }, browser).run();
    equal(result.failures, []);
    assert(!requests.includes("/robots-target.txt"), JSON.stringify(requests));
    assert(requests.includes("/private/no.svg"), JSON.stringify(requests));
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner rejects an oversized robots response instead of allowing crawling", async () => {
  const requested: string[] = [];
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requested.push(path);
    if (path === "/robots.txt") return new Response(new ReadableStream<Uint8Array>({}), {
      headers: { "content-length": String(MAX_ROBOTS_BYTES + 1) },
    });
    return new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-robots-size-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><body><img src="/image.svg"></body></html>')) };
  try {
    await rejects(
      () => new Cloner(`${server.origin}/`, { out_dir: root, persist: false, follow_sitemap: false, respect_robots: true }, browser).run(),
      (error) => error instanceof ResponseTooLargeError && error.resource === "robots.txt" &&
        error.url === `${server.origin}/robots.txt` && error.limit === MAX_ROBOTS_BYTES &&
        error.received === MAX_ROBOTS_BYTES + 1,
    );
    assert(!requested.includes("/image.svg"), JSON.stringify(requested));
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner rejects an HTTP 200 CloudFront challenge before publishing a page", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-page-classify-" });
  let renders = 0;
  const challenge = '<html><body><h1>403 ERROR</h1><p>The request could not be satisfied.</p><p>Request blocked.</p><footer>Generated by CloudFront (CloudFront)</footer></body></html>';
  const browser: CrawlBrowser = { render: (url) => { renders++; return Promise.resolve(capture(url, challenge)); } };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(renders, 1);
    assert(result.failures.some((failure) => failure.includes("blocked")), JSON.stringify(result.failures));
    let pagePublished = true;
    try { await node_read_file_info(`${root}/index.html`); } catch { pagePublished = false; }
    assert(!pagePublished, "challenge HTML was published as a completed page");
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner retries HTTP 200 rate-limit HTML through the origin backoff path", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-page-throttle-" });
  let renders = 0;
  const browser: CrawlBrowser = { render: (url) => {
    renders++;
    const result = capture(url, '<html><head><title>429 Too Many Requests</title></head><body>Too many requests</body></html>');
    return Promise.resolve({
      ...result,
      document_metadata: { ...result.document_metadata, header: (name: string) => name === "retry-after" ? "0" : undefined },
    });
  } };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(renders, 4);
    assert(result.failures.some((failure) => failure.includes("rate_limited")), JSON.stringify(result.failures));
    let pagePublished = true;
    try { await node_read_file_info(`${root}/index.html`); } catch { pagePublished = false; }
    assert(!pagePublished, "rate-limit HTML was published as a completed page");
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner retries a transient browser render error before failing the page", async () => {
  let calls = 0;
  const root = await node_make_temp_dir({ prefix: "grab-render-retry-" });
  const browser: CrawlBrowser = { render: (url) => {
    calls++;
    return calls === 1 ? Promise.reject(new BrowserError("timeout", "transient timeout")) : Promise.resolve(capture(url, "<html><body>recovered</body></html>"));
  } };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(calls, 2);
    equal(result.pages, 1);
    equal(result.failures, []);
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner does not retry a permanent browser protocol error", async () => {
  let calls = 0;
  const root = await node_make_temp_dir({ prefix: "grab-render-permanent-" });
  const browser: CrawlBrowser = { render: () => { calls++; return Promise.reject(new BrowserError("protocol", "bad protocol")); } };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(calls, 1);
    equal(result.pages, 0);
    equal(result.failures.length, 1);
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner opens the browser circuit after repeated infrastructure RenderErrors", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-render-error-circuit-" });
  const circuitStates: boolean[] = [];
  const observe = BrowserCircuit.prototype.observe;
  BrowserCircuit.prototype.observe = function (infrastructureFailure, now) {
    observe.call(this, infrastructureFailure, now);
    circuitStates.push(this.is_open);
  };
  let calls = 0;
  const browser: CrawlBrowser = { render: (url) => {
    calls++;
    return calls <= 2 ? Promise.reject(new RenderError(new BrowserError("browser_crashed", "browser crashed", url), 1, {
      render_policy_hash: "test", stage_timings: [], hook_results: [], network_observations: [], network_observations_truncated: false,
      total_network_observation_count: 0, fingerprint: undefined,
    })) : Promise.resolve(capture(url, "<html><body>recovered</body></html>"));
  } };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, workers: 1, follow_sitemap: false }, browser).run();
    equal(circuitStates, [false, true, false]);
    equal(calls, 3);
    equal(result.pages, 1);
    equal(result.failures, []);
  } finally {
    BrowserCircuit.prototype.observe = observe;
    await node_remove(root, { recursive: true });
  }
});

test("Cloner gives browser infrastructure failures their own requeue budget", { timeout: 30_000 }, async () => {
  let calls = 0;
  const root = await node_make_temp_dir({ prefix: "grab-browser-infra-requeue-" });
  const browser: CrawlBrowser = { render: (url) => {
    calls++;
    return calls <= 4 ? Promise.reject(new BrowserError("browser_crashed", "browser crashed")) : Promise.resolve(capture(url, "<html><body>recovered</body></html>"));
  } };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, workers: 1, follow_sitemap: false }, browser).run();
    equal(calls, 5);
    equal(result.pages, 1);
    equal(result.failures, []);
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner publishes the final integrity report atomically", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-integrity-report-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, "<html><body>page</body></html>")) };
  try {
    const result = await new Cloner("https://example.com/", { out_dir: root, persist: false, follow_sitemap: false }, browser).run();
    equal(result.finalization.report_path, "_grab/diagnostics/integrity.json");
    const report = await node_read_text_file(`${root}/${result.finalization.report_path}`);
    assert(report.includes('"integrity_clean":true'), report);
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner refuses a symlinked finalizer directory without touching its target", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-integrity-link-" });
  const outside = await node_make_temp_dir({ prefix: "grab-integrity-outside-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, "<html><body>page</body></html>")) };
  try {
    await node_write_text_file(`${outside}/integrity.json`, "preserve this report");
    await node_mkdir(`${root}/_grab`);
    await node_symlink(outside, `${root}/_grab/diagnostics`);
    const result = await new Cloner("https://example.com/", { out_dir: root, persist: false, follow_sitemap: false }, browser).run();
    assert(result.finalization.infrastructure_error?.includes("unsafe mirror-local path"), String(result.finalization.infrastructure_error));
    equal(await node_read_text_file(`${outside}/integrity.json`), "preserve this report");
  } finally { await node_remove(root, { recursive: true }); await node_remove(outside, { recursive: true }); }
});

test("Cloner keeps scoped update candidates completed until admitted", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-scoped-update-" });
  const rendered: string[] = [];
  const browser: CrawlBrowser = { render: (url) => {
    const path = new URL(url).pathname;
    rendered.push(path);
    return Promise.resolve(capture(url, path === "/" ? '<html><body><a href="/other">other</a></body></html>' : "<html><body>other</body></html>"));
  } };
  try {
    await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false, update: true, exclude_paths: ["other"] }, browser).run();
    await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false, update: true }, browser).run();
    equal(rendered.filter((path) => path === "/other").length, 2);
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner reprocesses full-update assets independently of discovery filters", async () => {
  let requests = 0;
  const server = await serve(() => { requests++; return new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } }); });
  const root = await node_make_temp_dir({ prefix: "grab-scoped-asset-update-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><body><img src="/image.svg"></body></html>')) };
  try {
    await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false }, browser).run();
    await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false, update: true, full_update: true, accept_asset_exts: new Set(["png"]) }, browser).run();
    await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false, update: true, full_update: true }, browser).run();
    equal(requests, 3);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner releases asset workers and retries transient failures as a host batch", async () => {
  const requests: string[] = [];
  const attempts = new Map<string, number>();
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    const attempt = (attempts.get(path) ?? 0) + 1;
    attempts.set(path, attempt);
    return attempt === 1
      ? new Response("retry", { status: 500 })
      : new Response("<svg/>", { headers: { "content-type": "image/svg+xml" } });
  });
  const root = await node_make_temp_dir({ prefix: "grab-asset-retry-batch-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><body><img src="/a.svg"><img src="/b.svg"></body></html>')) };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, asset_workers: 1, http_only: true, follow_sitemap: false }, browser).run();
    equal(result.assets, 2);
    equal(result.failures, []);
    equal(requests, ["/a.svg", "/b.svg", "/a.svg", "/b.svg"]);
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT outcome FROM capture_attempts WHERE kind='asset' ORDER BY id").all(), [
        { outcome: "retry" }, { outcome: "retry" }, { outcome: "success" }, { outcome: "success" },
      ]);
    } finally { db.close(); }
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner releases pending host retry claims when interrupted", async () => {
  const cancellation = new AbortController();
  const server = await serve(() => {
    cancellation.abort("interrupted");
    return new Response("retry", { status: 503 });
  });
  const root = await node_make_temp_dir({ prefix: "grab-asset-retry-cancel-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><body><img src="/a.svg"></body></html>')) };
  try {
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, http_only: true, follow_sitemap: false }, browser, { cancellation: cancellation.signal }).run();
    equal(result.termination_reason, "interrupted");
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT status FROM crawl_runs ORDER BY id DESC LIMIT 1").get()?.status, "interrupted");
      equal(db.prepare("SELECT outcome FROM capture_attempts WHERE kind='asset'").get()?.outcome, "retry");
      equal(db.prepare("SELECT status FROM assets").get()?.status, "failed");
    } finally { db.close(); }
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner requeues exhausted assets only when retry_failed is enabled", async () => {
  let assetStatus = 404;
  let assetRequests = 0;
  const server = await serve((request) => {
    if (new URL(request.url).pathname === "/image.svg") {
      assetRequests++;
      return new Response(assetStatus === 200 ? "<svg/>" : "missing", { status: assetStatus, headers: { "content-type": "image/svg+xml" } });
    }
    return new Response("<html></html>");
  });
  const root = await node_make_temp_dir({ prefix: "grab-retry-failed-" });
  const browser: CrawlBrowser = { render: (url) => Promise.resolve(capture(url, '<html><body><img src="/image.svg"></body></html>')) };
  try {
    await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false, max_attempts: 1 }, browser).run();
    equal(assetRequests, 1);
    await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false, max_attempts: 1 }, browser).run();
    equal(assetRequests, 1);
    assetStatus = 200;
    const result = await new Cloner(`${server.origin}/`, { out_dir: root, follow_sitemap: false, max_attempts: 1, retry_failed: true }, browser).run();
    equal(assetRequests, 2);
    equal(result.assets, 1);
    equal(result.failures, []);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});

test("Cloner reports malformed durable queue URLs without replaying or deleting pending rows", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-invalid-queue-url-" });
  const rendered: string[] = [];
  const browser: CrawlBrowser = { render: (url) => {
    rendered.push(url);
    return Promise.resolve(capture(url, "<html><body>seed</body></html>"));
  } };
  try {
    await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(rendered, ["https://example.com/"]);
    rendered.length = 0;
    const db = new DatabaseSync(`${root}/_grab/state.db`);
    db.prepare("INSERT INTO pages(key,url,status) VALUES('bad-page-key','not a URL','seen')").run();
    db.prepare("INSERT INTO assets(key,url,status) VALUES('bad-asset-key','not an absolute URL','seen')").run();
    db.close();

    const result = await new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, browser).run();
    equal(rendered, []);
    equal(result.failures.length, 2);
    assert(result.failures.some((failure) => failure.includes('invalid durable pending page URL "bad-page-key"')));
    assert(result.failures.some((failure) => failure.includes('invalid durable pending asset URL "bad-asset-key"')));

    const check = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      equal(check.prepare("SELECT url,status FROM pages WHERE key='bad-page-key'").get(), { url: "not a URL", status: "seen" });
      equal(check.prepare("SELECT url,status FROM assets WHERE key='bad-asset-key'").get(), { url: "not an absolute URL", status: "seen" });
    } finally { check.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});

test("Cloner rejects invalid direct concurrency counts before running the browser", () => {
  const browser: CrawlBrowser = { render: () => Promise.reject(new Error("browser must not run")) };
  const invalid = [0, -1, 1.5, Number.NaN, Number.POSITIVE_INFINITY, Number.MAX_SAFE_INTEGER + 1];
  for (const field of ["workers", "assetWorkers", "browserPages"] as const) {
    for (const value of invalid) {
      let rejected = false;
      try { new Cloner("https://example.com/", { out_dir: ".work/never", [field]: value }, browser); }
      catch (error) { rejected = error instanceof RangeError; }
      assert(rejected, `${field} accepted ${value}`);
    }
  }
});

test("Cloner waits for every active worker before closing state after one escapes", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-worker-failure-" });
  const statePath = `${root}/_grab/state.db`;
  const initialized = new Cloner("https://example.com/", { out_dir: root, follow_sitemap: false }, { render: (url) => Promise.resolve(capture(url, "<html></html>")) });
  await initialized.run();
  const triggerDb = new DatabaseSync(statePath);
  triggerDb.exec("CREATE TRIGGER reject_failed_page BEFORE INSERT ON capture_manifest WHEN NEW.url LIKE '%/fail' BEGIN SELECT RAISE(ABORT, 'reject failed page'); END;");
  triggerDb.close();

  let slowStarted!: () => void;
  let failReturned!: () => void;
  let releaseSlow!: () => void;
  const slowStartedPromise = new Promise<void>((resolve) => { slowStarted = resolve; });
  const failReturnedPromise = new Promise<void>((resolve) => { failReturned = resolve; });
  const slowRelease = new Promise<void>((resolve) => { releaseSlow = resolve; });
  let slowFinished = false;
  let settled = false;
  const browser: CrawlBrowser = { render: async (url) => {
    const path = new URL(url).pathname;
    if (path === "/") return capture(url, '<html><body><a href="https://example.com:444/slow">slow</a><a href="/fail">fail</a></body></html>');
    if (path === "/slow") { slowStarted(); await slowRelease; slowFinished = true; return capture(url, "<html><body>slow</body></html>"); }
    if (path === "/fail") { failReturned(); return capture(url, "<html><body>failure</body></html>"); }
    return capture(url, "<html></html>");
  } };
  const run = new Cloner("https://example.com/", { out_dir: root, workers: 2, follow_sitemap: false, update: true }, browser).run().then(
    (result) => { settled = true; return result; },
    (error) => { settled = true; throw error; },
  );
  try {
    await Promise.all([slowStartedPromise, failReturnedPromise]);
    for (let turn = 0; turn < 8; turn++) await Promise.resolve();
    assert(!settled, "crawl returned before the held worker completed");
    releaseSlow();
    await rejects(() => run, (error) => String(error).includes("reject failed page"));
    assert(slowFinished, "active sibling was not joined");
  } finally {
    releaseSlow();
    await run.catch(() => undefined);
    await node_remove(root, { recursive: true });
  }
});

test("Cloner closes capture attempts and checkpoints an interrupted run after terminal state failure", async () => {
  const root = await node_make_temp_dir({ prefix: "grab-terminal-state-failure-" });
  let failChild = false;
  const browser: CrawlBrowser = { render: (url) => {
    if (new URL(url).pathname === "/child" && failChild) return Promise.reject(new BrowserError("protocol", "child failed"));
    const html = new URL(url).pathname === "/"
      ? '<html><body><a href="/child">child</a></body></html>'
      : "<html><body>child</body></html>";
    return Promise.resolve(capture(url, html));
  } };
  try {
    await new Cloner("https://example.com/", { out_dir: root, workers: 1, follow_sitemap: false }, browser).run();
    const trigger = new DatabaseSync(`${root}/_grab/state.db`);
    trigger.exec("CREATE TRIGGER reject_failed_child BEFORE UPDATE ON capture_manifest WHEN NEW.url LIKE '%/child' AND NEW.status='failed' BEGIN SELECT RAISE(ABORT, 'reject failed child manifest'); END;");
    trigger.close();
    failChild = true;
    await rejects(
      () => new Cloner("https://example.com/", { out_dir: root, workers: 1, follow_sitemap: false, update: true }, browser).run(),
      (error) => String(error).includes("reject failed child manifest"),
    );

    const saved = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try {
      const run = saved.prepare("SELECT status,termination_reason FROM crawl_runs ORDER BY id DESC LIMIT 1").get();
      equal(run?.status, "interrupted");
      assert(String(run?.termination_reason).includes("reject failed child manifest"));
      equal(saved.prepare("SELECT COUNT(*) AS count FROM capture_attempts WHERE finished_at IS NULL").get()?.count, 0);
      const attempt = saved.prepare("SELECT outcome,finished_at FROM capture_attempts WHERE url LIKE '%/child' ORDER BY id DESC LIMIT 1").get();
      equal(attempt?.outcome, "failed");
      assert(typeof attempt?.finished_at === "string" && attempt.finished_at.length > 0);
      equal(saved.prepare("SELECT status FROM pages WHERE url LIKE '%/child'").get()?.status, "seen");
    } finally { saved.close(); }
  } finally { await node_remove(root, { recursive: true }); }
});
