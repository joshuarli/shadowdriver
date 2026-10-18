import { DatabaseSync } from "node:sqlite";
import {
  BLOCKED_BY_RENDER_NETWORK_POLICY,
  blocked_external_requests,
  classify_replay,
  content_type_for,
  fingerprint_from_json,
  gross_visible_content_loss,
  is_loopback_address,
  load_source_pages,
  local_resource_failures,
  MirrorServer,
  mirror_response,
  NotServedError,
  normalized_target_key,
  replay_url,
  render_verification,
  safe_mirror_relative,
  simhash_similarity,
  type Fingerprint,
  type NetworkObservation,
  type PageVerification,
  unique_limited,
  VerifyError,
  verification_json,
} from "../src/verify.ts";
import { assert, equal, repository_work_dir } from "./support.ts";

const work = repository_work_dir();
const origin = "http://127.0.0.1:30000";
const key = "https://source.example.test/about";

Deno.test({
  name: "verify parity: failure classification prioritizes egress, local resources, then visible loss",
  fn: () => {
    const source = fingerprint(1000);
    const replay = fingerprint(100);
    equal(classify_replay(source, fingerprint(800), [], []), { failure_kind: null, failure_reason: "" });
    equal(classify_replay(source, replay, [], []).failure_kind, "visible_content_loss");
    equal(classify_replay(source, source, [], ["/main.css (HTTP 404)"]).failure_kind, "local_resource");
    equal(classify_replay(source, source, ["https://outside.test/a"], ["/main.css (HTTP 404)"]).failure_kind, "external_request");
    equal(classify_replay(source, replay, ["https://outside.test/a"], []).failure_reason, "1 external HTTP(S) request blocked");
    equal(classify_replay(source, source, [], ["a", "b"]).failure_reason, "2 local stylesheet/image requests failed");
  },
});

Deno.test({
  name: "verify parity: missing local resources exclude remote and non-rendering failures",
  fn: () => {
    const failures = local_resource_failures(origin, [
      observation(`${origin}/ok.css`, "Stylesheet", 200),
      observation("https://cdn.example.test/a.css", "Stylesheet", null, true, "net::ERR_FAILED"),
      observation(`${origin}/app.js`, "Script", 500),
      observation(`${origin}/logo.png`, "Image", 500),
      observation(`${origin}:not-a-url`, "Image", 500),
    ]);
    equal(failures, [`${origin}/logo.png (HTTP 500)`]);
  },
});

Deno.test({
  name: "verify parity: blocked external requests are deduplicated, sorted, and bounded",
  fn: () => {
    const observations = [
      blocked("https://b.example.test/"),
      blocked("https://a.example.test/"),
      blocked("https://a.example.test/"),
      observation("https://c.example.test/", "Image", null, true, "net::ERR_FAILED"),
      observation("https://d.example.test/", "Image", 200),
    ];
    equal(blocked_external_requests(observations), ["https://a.example.test/", "https://b.example.test/"]);
    equal(unique_limited(["b", "a", "b"]), ["a", "b"]);
    equal(blocked_external_requests(Array.from({ length: 30 }, (_, index) => blocked(`https://host.test/${index}`))).length, 20);
  },
});

Deno.test({
  name: "verify parity: visible text loss uses a strict 40 percent threshold and ignores small pages",
  fn: () => {
    assert(!gross_visible_content_loss(fingerprint(199), fingerprint(0)));
    assert(gross_visible_content_loss(fingerprint(200), fingerprint(119)));
    assert(!gross_visible_content_loss(fingerprint(200), fingerprint(120)));
    equal(simhash_similarity(0n, 0n), 1);
    equal(simhash_similarity(0n, 1n), 1 - 1 / 64);
    equal(simhash_similarity(0n, 0xffff_ffff_ffff_ffffn), 0);
  },
});

Deno.test({
  name: "verify parity: mirror paths decode once and reject traversal or malformed escapes",
  fn: () => {
    equal(safe_mirror_relative("folder/a%20b.html"), "folder/a b.html");
    equal(safe_mirror_relative("folder/a%252Fb.html"), "folder/a%2Fb.html");
    equal(safe_mirror_relative("/index.html"), "index.html");
    equal(safe_mirror_relative("/"), "");
    for (const path of ["../state.db", "%2e%2e/state.db", "folder/../state.db", "bad%zz.html", "%F0%80%80%80"]) {
      let failure: unknown;
      try { safe_mirror_relative(path); } catch (error) { failure = error; }
      assert(failure instanceof NotServedError, `expected unsafe path to fail: ${path}`);
    }
  },
});

Deno.test({
  name: "verify parity: persisted fingerprints require every valid field",
  fn: () => {
    const encoded = fingerprint_json();
    const parsed = fingerprint_from_json(encoded);
    assert(parsed !== null);
    equal([parsed.visible_text_sha256, parsed.document_height, parsed.text_truncated], ["hash", 11, false]);
    assert(parsed.visible_text_simhash === 1n);
    equal([fingerprint_from_json("null"), fingerprint_from_json("")], [null, null]);
    assert(fingerprint_from_json(encoded.replace('"link_count":5,', "")) === null);
    assert(fingerprint_from_json(encoded.replace('"link_count":5', '"link_count":-5')) === null);
    assert(fingerprint_from_json(encoded.replace('"link_count":5', '"link_count":18446744073709551616')) === null);
  },
});

Deno.test({
  name: "verify parity: replay URLs preserve captured escapes and encode plain spaces once",
  fn: () => {
    equal(replay_url(origin, ""), `${origin}/index.html`);
    equal(replay_url(origin, "index.html"), `${origin}/index.html`);
    equal(replay_url(origin, "nested/page.html"), `${origin}/nested/page.html`);
    equal(replay_url(origin, "a%20b.html"), `${origin}/a%20b.html`);
    equal(replay_url(origin, "a b.html"), `${origin}/a%20b.html`);
    equal(normalized_target_key("source.example.test/about"), key);
    equal(normalized_target_key("not a url"), null);
    let failure: unknown;
    try { replay_url("not a url", "index.html"); } catch (error) { failure = error; }
    assert(failure instanceof VerifyError && failure.message.startsWith("invalid replay origin:"));
  },
});

Deno.test({
  name: "verify parity: diagnostics JSON is compact and escapes the same persisted fields",
  fn: () => {
    const source = fingerprint(1000);
    const verification: PageVerification = {
      key,
      local_path: "index.html",
      status: "failed",
      failure_kind: "external_request",
      failure_reason: "1 external HTTP(S) request blocked",
      text_exact: true,
      text_similarity: 1,
      source,
      replay: source,
      external_requests: ['https://outside.test/a"b'],
      local_resource_failures: [],
    };
    const encoded = verification_json(verification);
    const summary = '{"visible_text_sha256":"source","visible_text_simhash":0,"visible_text_bytes":1000,' +
      '"element_count":10,"link_count":1,"image_count":1,"loaded_image_count":1,"stylesheet_count":1,"document_height":100}';
    equal(encoded, `{"text_exact":true,"text_similarity":1.000000,"source":${summary},"replay":${summary},` +
      `"external_requests":["https://outside.test/a\\"b"],"local_resource_failures":[]}`);
    const empty = verification_json({ ...verification, text_exact: null, text_similarity: null, source: null, replay: null, external_requests: [] });
    equal(empty, '{"text_exact":null,"text_similarity":null,"source":null,"replay":null,"external_requests":[],"local_resource_failures":[]}');
  },
});

Deno.test({
  name: "verify parity: page report prints page evidence and summary",
  fn: () => {
    const source = fingerprint(1000);
    const passed: PageVerification = {
      key, local_path: "index.html", status: "passed", failure_kind: null, failure_reason: "",
      text_exact: true, text_similarity: 1, source, replay: source, external_requests: [], local_resource_failures: [],
    };
    const failed: PageVerification = {
      key, local_path: "about/index.html", status: "failed", failure_kind: "external_request",
      failure_reason: "1 external HTTP(S) request blocked", text_exact: null, text_similarity: null,
      source: null, replay: null, external_requests: ["https://outside.test/"],
      local_resource_failures: [`${origin}/missing.css (HTTP 404)`],
    };
    const output = render_verification({ pages_checked: 2, pages_passed: 1, pages_failed: 1, pages: [passed, failed] });
    equal(output, "index.html\nPASS\ntext                 exact\ntext similarity      1.000\nelements             10 -> 10\n" +
      "images loaded        1 -> 1\nstylesheets          1 -> 1\ndocument height      100 -> 100\n\n" +
      "about/index.html\nFAIL\nfailure              external_request: 1 external HTTP(S) request blocked\n" +
      "external request     https://outside.test/\n" +
      `local resource       ${origin}/missing.css (HTTP 404)\n\nVerification: 2 checked, 1 passed, 1 failed`);
  },
});

Deno.test({
  name: "verify parity: source pages select by canonical key, local path, or URL and retain missing fingerprints",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    const statePath = await createSourceState(root);
    const all = load_source_pages(statePath, null);
    equal(all.map((page) => page.key), ["https://source.example.test/", key, "https://source.example.test/failed"]);
    equal(all.map((page) => page.local_path), ["index.html", "about/index.html", "failed/index.html"]);
    equal(all[0]?.fingerprint?.visible_text_bytes, 999);
    equal(all[2]?.fingerprint, null);
    for (const target of [key, "about/index.html", "source.example.test/about"]) {
      equal(load_source_pages(statePath, target).map((page) => page.local_path), ["about/index.html"]);
    }
    equal(load_source_pages(statePath, "https://missing.test/"), []);
  }),
});

Deno.test({
  name: "verify parity: source databases in URI metacharacter paths are read without creating siblings",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    const special = `${root}/mirror%61?x`;
    const statePath = await createSourceState(special);
    equal(load_source_pages(statePath, null).map((page) => page.local_path), ["index.html", "about/index.html", "failed/index.html"]);
    let siblingExists = true;
    try { await Deno.stat(`${root}/mirrora`); } catch { siblingExists = false; }
    assert(!siblingExists);
  }),
});

Deno.test({
  name: "verify parity: missing source state is reported without creating a database",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    let failure: unknown;
    try { load_source_pages(`${root}/_grab/state.db`, null); } catch (error) { failure = error; }
    assert(failure instanceof VerifyError && failure.message.includes("no state.db found at"));
    let created = true;
    try { await Deno.stat(`${root}/_grab/state.db`); } catch { created = false; }
    assert(!created);
  }),
});

Deno.test({
  name: "verify parity: mirror server serves local files, index paths, HEAD, and safe 404s on loopback",
  permissions: { read: true, write: true, net: true },
  fn: async () => withRoot(async (root) => {
    await Deno.writeTextFile(`${root}/index.html`, "<html>root</html>");
    await Deno.mkdir(`${root}/nested`, { recursive: true });
    await Deno.writeTextFile(`${root}/nested/index.html`, "<html>nested</html>");
    await Deno.writeTextFile(`${root}/app.css`, "body{}");
    await Deno.writeFile(`${root}/photo.bin`, new Uint8Array([0, 1]));
    const direct = await mirror_response(root, "GET", "/app.css?v=2");
    assert(direct !== null);
    equal([direct.content_type, new TextDecoder().decode(direct.body)], ["text/css; charset=utf-8", "body{}"]);
    const server = MirrorServer.start(root);
    try {
      assert(server.origin.startsWith("http://127.0.0.1:"));
      equal(await request(server.origin, "/"), [200, "<html>root</html>", "text/html; charset=utf-8"]);
      equal(await request(server.origin, "/nested"), [200, "<html>nested</html>", "text/html; charset=utf-8"]);
      equal((await request(server.origin, "/nested/"))[0], 404);
      equal(await request(server.origin, "/app.css?v=2"), [200, "body{}", "text/css; charset=utf-8"]);
      equal(await request(server.origin, "/app.css", "HEAD"), [200, "", "text/css; charset=utf-8"]);
      equal(await request(server.origin, "/photo.bin"), [200, "\u0000\u0001", "application/octet-stream"]);
      equal((await request(server.origin, "/../state.db"))[0], 404);
      equal((await request(server.origin, "/%2e%2e/state.db"))[0], 404);
      equal((await request(server.origin, "/nested//index.html"))[0], 404);
      equal((await request(server.origin, "/%00"))[0], 404);
      equal((await request(server.origin, "/", "POST"))[0], 404);
    } finally {
      await server.stop();
      await server.stop();
    }
  }),
});

Deno.test({
  name: "verify parity: mirror server allows only loopback address forms",
  fn: () => {
    assert(is_loopback_address("127.0.0.1"));
    assert(is_loopback_address("127.4.5.6"));
    assert(is_loopback_address("::1"));
    assert(is_loopback_address("0:0:0:0:0:0:0:1"));
    assert(!is_loopback_address("0.0.0.0"));
    assert(!is_loopback_address("10.0.0.1"));
    assert(!is_loopback_address("example.test"));
  },
});

Deno.test({
  name: "verify parity: mirror response content types match known extensions",
  fn: () => {
    equal([content_type_for("main.css"), content_type_for("app.mjs"), content_type_for("page.html"), content_type_for("image.webp")],
      ["text/css; charset=utf-8", "text/javascript; charset=utf-8", "text/html; charset=utf-8", "image/webp"]);
    equal([content_type_for("README"), content_type_for(".css")], ["application/octet-stream", "text/css; charset=utf-8"]);
  },
});

Deno.test({
  name: "verify mirror server rejects file symlinks instead of reading outside the mirror",
  permissions: { read: true, write: true },
  fn: async () => withRoot(async (root) => {
    const outside = `${root}-outside.html`;
    try {
      await Deno.writeTextFile(outside, "outside mirror");
      await Deno.symlink(outside, `${root}/linked.html`);
      equal(await mirror_response(root, "GET", "/linked.html"), null);
    } finally {
      await Deno.remove(outside);
    }
  }),
});

function fingerprint(bytes: number): Fingerprint {
  return {
    visible_text_sha256: "source", visible_text_simhash: 0n, visible_text_bytes: bytes, visible_text_words: 20,
    element_count: 10, link_count: 1, image_count: 1, loaded_image_count: 1, stylesheet_count: 1,
    control_count: 0, document_width: 100, document_height: 100, viewport_width: 100, viewport_height: 100,
    text_truncated: false,
  };
}

function fingerprint_json(): string {
  return '{"visible_text_sha256":"hash","visible_text_simhash":1,"visible_text_bytes":2,' +
    '"visible_text_words":3,"element_count":4,"link_count":5,"image_count":6,' +
    '"loaded_image_count":7,"stylesheet_count":8,"control_count":9,"document_width":10,' +
    '"document_height":11,"viewport_width":12,"viewport_height":13,"text_truncated":false}';
}

function observation(url: string, resource_type: string, status: number | null, failed = false, failure_reason = ""): NetworkObservation {
  return { url, resource_type, status: status ?? undefined, failed, failure_reason, from_cache: false, body_collected: false };
}

function blocked(url: string): NetworkObservation {
  return observation(url, "Image", null, true, BLOCKED_BY_RENDER_NETWORK_POLICY);
}

async function createSourceState(root: string): Promise<string> {
  await Deno.mkdir(`${root}/_grab`, { recursive: true });
  const path = `${root}/_grab/state.db`;
  const database = new DatabaseSync(path);
  try {
    database.exec(`CREATE TABLE capture_manifest (
      kind TEXT NOT NULL, key TEXT NOT NULL, url TEXT NOT NULL, local_path TEXT NOT NULL, status TEXT NOT NULL
    );
    CREATE TABLE capture_attempts (
      id INTEGER NOT NULL, kind TEXT NOT NULL, key TEXT NOT NULL, outcome TEXT NOT NULL, fingerprint_json TEXT NOT NULL
    )`);
    const insertPage = database.prepare("INSERT INTO capture_manifest(kind,key,url,local_path,status) VALUES('page',?,?,?,'visited')");
    insertPage.run("https://source.example.test/", "https://source.example.test/", "index.html");
    insertPage.run(key, key, "about/index.html");
    insertPage.run("https://source.example.test/failed", "https://source.example.test/failed", "failed/index.html");
    const insertAttempt = database.prepare("INSERT INTO capture_attempts(id,kind,key,outcome,fingerprint_json) VALUES(?,?,?,?,?)");
    insertAttempt.run(1, "page", "https://source.example.test/", "success", fingerprint_json());
    insertAttempt.run(4, "page", "https://source.example.test/", "success", fingerprint_json().replace('"visible_text_bytes":2', '"visible_text_bytes":999'));
    insertAttempt.run(2, "page", key, "success", fingerprint_json());
    insertAttempt.run(3, "page", "https://source.example.test/failed", "failed", "null");
  } finally {
    database.close();
  }
  return path;
}

async function request(origin: string, path: string, method = "GET"): Promise<[number, string, string | null]> {
  const response = await fetch(`${origin}${path}`, { method });
  return [response.status, new TextDecoder().decode(await response.arrayBuffer()), response.headers.get("content-type")];
}

async function withRoot(run: (root: string) => Promise<void>): Promise<void> {
  await Deno.mkdir(work, { recursive: true });
  const root = `${work}/verify-${crypto.randomUUID()}`;
  await Deno.mkdir(root, { recursive: true });
  try { await run(root); }
  finally { await Deno.remove(root, { recursive: true }); }
}
