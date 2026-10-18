import { DatabaseSync } from "node:sqlite";
import { join } from "node:path";
import { chromium_startup_environment, default_chromium_binary } from "shadowdriver";
import { assert, equal, repository_work_dir, serve } from "../support.ts";

async function crawl(url: string, out: string, profile: string, flags: readonly string[] = []): Promise<void> {
  const binary = await default_chromium_binary();
  const result = await new Deno.Command(Deno.execPath(), {
    cwd: new URL("../../", import.meta.url),
    args: ["run", "--allow-read", "--allow-write", "--allow-net", "--allow-env", "--allow-run", "--allow-sys", "src/main.ts",
      "--out", out, "--profile-root", profile, "--binary", binary, "--http-only", "--no-ublock", "--workers", "1",
      "--asset-workers", "1", "--browser-pages", "1", "--settle", "1.5", "--robots", ...flags, url],
    stdout: "piped", stderr: "piped",
  }).output();
  const stdout = new TextDecoder().decode(result.stdout);
  const stderr = new TextDecoder().decode(result.stderr);
  assert(result.code === 0, `crawl failed (${result.code})\n${stdout}\n${stderr}`);
}

async function fixture_crawl(name: string, flags: readonly string[] = []): Promise<{ readonly root: string; readonly mirror: string }> {
  const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: `grab-local-${name}-` });
  const site = new URL(`../fixtures/${name}/`, import.meta.url);
  const files = new Map<string, Uint8Array>();
  async function collect(directory: URL, prefix: string): Promise<void> {
    for await (const entry of Deno.readDir(directory)) {
      const path = new URL(entry.name, directory);
      const relative = `${prefix}${entry.name}`;
      if (entry.isDirectory) await collect(path, `${relative}/`);
      else if (entry.isFile) files.set(`/${relative}`, await Deno.readFile(path));
    }
  }
  await collect(site, "");
  const requests: string[] = [];
  const server = serve((request) => {
    const pathname = new URL(request.url).pathname;
    requests.push(`${request.method} ${request.headers.get("host")} ${pathname}`);
    const body = files.get(pathname === "/" ? "/index.html" : pathname);
    if (body === undefined) return new Response("not found", { status: 404 });
    const type = pathname === "/" || pathname.endsWith(".html") ? "text/html" : pathname.endsWith(".css") ? "text/css" : "application/octet-stream";
    return new Response(new TextDecoder().decode(body), { headers: { "content-type": type } });
  });
  try {
    await crawl(`${server.origin}/`, `${root}/mirror`, `${root}/profile`, ["--no-sitemap", ...flags]);
  } catch (error) {
    await server.close();
    await Deno.remove(root, { recursive: true });
    throw error;
  }
  await server.close();
  const mirror = `${root}/mirror/127.0.0.1`;
  assert(await Deno.stat(mirror).then(() => true).catch(() => false), `mirror root missing; requests=${JSON.stringify(requests)}`);
  const entries: string[] = [];
  for await (const entry of Deno.readDir(mirror)) entries.push(entry.name);
  const db = new DatabaseSync(`${mirror}/_grab/state.db`, { readOnly: true });
  let pages: unknown;
  try { pages = db.prepare("SELECT url,status,failure_kind,failure_reason FROM capture_manifest WHERE kind='page'").all(); }
  finally { db.close(); }
  assert(entries.includes("index.html"), `captured page missing; files=${JSON.stringify(entries)} pages=${JSON.stringify(pages)} requests=${JSON.stringify(requests)}`);
  return { root, mirror };
}

function read_readiness(root: string): { termination: string; json: string; content_hash: string; link_set_hash: string } {
  const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
  try {
    return db.prepare(`SELECT readiness_termination AS termination,readiness_json AS json,content_hash,link_set_hash
      FROM capture_manifest WHERE kind='page' LIMIT 1`).get() as { termination: string; json: string; content_hash: string; link_set_hash: string };
  } finally { db.close(); }
}

Deno.test({ name: "local reveal capture preserves rendered content and closed UI while removing executable markup", timeout: 180_000, fn: async () => {
  const { root: parent, mirror: root } = await fixture_crawl("capture-reveal");
  try {
    const html = await Deno.readTextFile(`${root}/index.html`);
    assert(html.includes("Rendered reveal content"));
    assert(html.includes("Reveal content remains readable offline"));
    assert(html.includes('id="closed-dialog"'));
    assert(!html.includes("<script") && !html.includes("setTimeout"));
    assert(!html.includes("open=\"\""));
    equal([html.split('id="revealed"').length - 1, html.split('id="closed-dialog"').length - 1], [1, 1]);
  } finally { await Deno.remove(parent, { recursive: true }); }
} });

Deno.test({ name: "local deadline capture preserves its page and pending custom-element evidence", timeout: 180_000, fn: async () => {
  const { root: parent, mirror: root } = await fixture_crawl("capture-deadline", ["--settle", "0", "--render-timeout", "8"]);
  try {
    const html = await Deno.readTextFile(`${root}/index.html`);
    const readiness = read_readiness(root);
    assert(html.includes("Deadline capture") && html.includes('id="marker"'));
    assert(!html.includes("<script") && !html.includes("setInterval"));
    equal(readiness.termination, "deadline");
    assert(readiness.json.includes('"pending_custom_elements":1'), readiness.json);
    assert(readiness.content_hash && readiness.link_set_hash, JSON.stringify(readiness));
  } finally { await Deno.remove(parent, { recursive: true }); }
} });

Deno.test({ name: "meta robots nofollow persists an empty page-link hash", timeout: 180_000, fn: async () => {
  const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-nofollow-" });
  const server = serve((request) => {
    const path = new URL(request.url).pathname;
    if (path === "/") return new Response(`<!doctype html><html><head><meta name="robots" content="noindex,nofollow"><title>nofollow</title></head><body><h1>${"A nofollow page with enough content for a local capture. ".repeat(12)}</h1><a href="/child.html">child</a></body></html>`, { headers: { "content-type": "text/html" } });
    if (path === "/robots.txt") return new Response("", { status: 404 });
    if (path === "/child.html") return new Response(`<!doctype html><html><body><p>${"child content ".repeat(40)}</p></body></html>`, { headers: { "content-type": "text/html" } });
    return new Response("missing", { status: 404 });
  });
  try {
    await crawl(server.origin, `${root}/mirror`, `${root}/profile`, ["--no-sitemap"]);
    const mirror = `${root}/mirror/127.0.0.1`;
    const readiness = read_readiness(mirror);
    equal(readiness.link_set_hash, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    const db = new DatabaseSync(`${mirror}/_grab/state.db`, { readOnly: true });
    let pages: unknown;
    try { pages = db.prepare("SELECT url FROM pages ORDER BY url").all(); }
    finally { db.close(); }
    equal(pages, [{ url: `${server.origin}/` }]);
  } finally { await server.close(); await Deno.remove(root, { recursive: true }); }
} });

Deno.test({ name: "local geometry capture is repeatable at the platform viewport", timeout: 180_000, fn: async () => {
  const { root: parent, mirror } = await fixture_crawl("capture-geometry", ["--no-sitemap"]);
  try {
    const html = await Deno.readTextFile(`${mirror}/index.html`);
    assert(html.includes("Selected slide"));
    assert(html.includes("data-grab-static-carousel"));
    assert(!html.includes("translate3d(-240px") && !html.includes('aria-hidden="true"'));
    const screenshot = `${parent}/capture-geometry.png`;
    const repeat = `${parent}/capture-geometry-repeat.png`;
    for (const [index, output] of [screenshot, repeat].entries()) {
      const startup = await chromium_startup_environment({ profile_root: `${parent}/screenshot-profile-${index}`, headless: true, ublock: false });
      assert(startup.args.includes("--use-mock-keychain"));
      const args = startup.args.filter((argument) => !argument.startsWith("--window-size=") && argument !== "about:blank");
      const child = new Deno.Command(startup.binary, {
        args: [...args, "--hide-scrollbars", "--run-all-compositor-stages-before-draw", "--virtual-time-budget=1000", "--window-size=1280,1000", `--screenshot=${output}`, `file://${mirror}/index.html`],
        stdout: "null", stderr: "null",
      }).spawn();
      const deadline = Date.now() + 15_000;
      let finished = false;
      while (Date.now() < deadline) {
        const status = await Promise.race([child.status, new Promise<null>((resolve) => setTimeout(() => resolve(null), 100))]);
        if (status !== null) { assert(status.success, `Chromium screenshot exited with ${status.code}`); finished = true; break; }
        if (await Deno.stat(output).then((info) => info.isFile).catch(() => false)) {
          child.kill("SIGKILL");
          await child.status;
          finished = true;
          break;
        }
      }
      if (!finished) { child.kill("SIGKILL"); await child.status; throw new Error("Chromium screenshot timed out"); }
      assert(await Deno.stat(output).then((info) => info.isFile), `Chromium did not write ${output}`);
    }
    const png = await Deno.readFile(screenshot);
    const repeated = await Deno.readFile(repeat);
    equal([new DataView(png.buffer, png.byteOffset, png.byteLength).getUint32(16), new DataView(png.buffer, png.byteOffset, png.byteLength).getUint32(20)], [1280, 1000]);
    equal(png, repeated);
  } finally { await Deno.remove(parent, { recursive: true }); }
} });

Deno.test({ name: "local srcset capture retains only Chromium's highest-resolution candidate", timeout: 180_000, fn: async () => {
  const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-local-srcset-" });
  const requests: string[] = [];
  const server = serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    if (path === "/") return new Response(`<!doctype html><title>srcset fixture</title><img srcset="/small.png 320w, /large.png 1280w" alt="srcset fixture"><p>${"A deterministic capture above the render-content floor. ".repeat(16)}</p>`, { headers: { "content-type": "text/html" } });
    if (path.endsWith(".png")) return new Response("fixture image bytes", { headers: { "content-type": "image/png" } });
    return new Response("missing", { status: 404 });
  });
  try {
    await crawl(server.origin, `${root}/mirror`, `${root}/profile`, ["--no-sitemap", "--robots"]);
    const mirror = `${root}/mirror/127.0.0.1`;
    const html = await Deno.readTextFile(`${mirror}/index.html`);
    assert(html.includes("large.png"), html);
    assert(!html.includes("small.png"), html);
    assert(await Deno.stat(`${mirror}/_grab/127.0.0.1/large.png`).then((info) => info.isFile));
    assert(!(await Deno.stat(`${mirror}/_grab/127.0.0.1/small.png`).then(() => true).catch(() => false)));
    assert(requests.some((request) => request.endsWith("/large.png")), JSON.stringify(requests));
  } finally { await server.close(); await Deno.remove(root, { recursive: true }); }
} });

Deno.test({ name: "local capture mirror is stable across worker counts", timeout: 240_000, fn: async () => {
  const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-local-concurrency-" });
  const requests: string[] = [];
  const server = serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    if (path === "/robots.txt") return new Response("User-agent: *\n");
    if (path === "/") return new Response(`<!doctype html><link rel="stylesheet" href="/shared.css"><a href="/alpha.html">alpha</a><a href="/beta.html">beta</a><a href="/gamma.html">gamma</a><p>${"deterministic concurrency index content ".repeat(24)}</p>`, { headers: { "content-type": "text/html" } });
    if (["/alpha.html", "/beta.html", "/gamma.html"].includes(path)) {
      const marker = path.slice(1, -5);
      return new Response(`<html><body data-marker="${marker}"><main>${marker} ${"deterministic mirror page content ".repeat(50)}</main></body></html>`, { headers: { "content-type": "text/html" } });
    }
    if (path === "/shared.css") return new Response("main { color: #123; }");
    return new Response("missing", { status: 404 });
  });
  try {
    const binary = await default_chromium_binary();
    const snapshots: [string, Uint8Array][][] = [];
    for (const workers of [1, 8]) {
      const output = `${root}/mirror-${workers}`;
      const profile = `${root}/profile-${workers}`;
      const result = await new Deno.Command(Deno.execPath(), {
        cwd: new URL("../../", import.meta.url),
        args: ["run", "--allow-read", "--allow-write", "--allow-net", "--allow-env", "--allow-run", "--allow-sys", "src/main.ts",
          "--out", output, "--profile-root", profile, "--binary", binary, "--http-only", "--no-ublock", "--workers", "1",
          "--asset-workers", "1", "--browser-pages", "1", "--settle", "0.05", "--robots", "--no-sitemap",
          "--workers", String(workers), "--asset-workers", String(workers), "--browser-pages", String(workers), server.origin],
        stdout: "piped", stderr: "piped",
      }).output();
      assert(result.code === 0, `${new TextDecoder().decode(result.stdout)}\n${new TextDecoder().decode(result.stderr)}`);
      const mirror = `${output}/127.0.0.1`;
      for (const page of ["alpha", "beta", "gamma"]) {
        const htmlPath = `${mirror}/${page}.html/index.html`;
        const html = await Deno.readTextFile(htmlPath).catch(async () => {
          const entries: string[] = [];
          for await (const entry of Deno.readDir(mirror)) entries.push(entry.name);
          throw new Error(`missing ${htmlPath}; mirror=${JSON.stringify(entries)} requests=${JSON.stringify(requests)}`);
        });
        assert(html.includes(`data-marker="${page}"`) && !html.includes("<script"), html);
      }
      assert(await Deno.stat(`${mirror}/_grab/127.0.0.1/shared.css`).then((info) => info.isFile));
      snapshots.push(await local_snapshot(mirror));
    }
    equal(snapshots[0], snapshots[1]);
    assert(requests.includes("/shared.css"));
  } finally { await server.close(); await Deno.remove(root, { recursive: true }); }
} });

Deno.test({ name: "resume canonicalizes a raw www page identity without refetching or changing mirror files", timeout: 240_000, fn: async () => {
  const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-resume-www-" });
  const requests: string[] = [];
  const longText = "A local resume fixture page long enough to pass browser capture admission. ".repeat(10);
  let origin = "";
  const server = serve((request) => {
    const url = new URL(request.url);
    requests.push(`${request.method} ${request.headers.get("host")} ${url.pathname}`);
    if (url.pathname === "/robots.txt") return new Response(`User-agent: *\nSitemap: ${origin}/sitemap.xml\n`);
    if (url.pathname === "/sitemap.xml") return new Response(`<?xml version="1.0"?><urlset><url><loc>http://www.grab-test.localhost:${url.port}/www-page.html</loc></url></urlset>`, { headers: { "content-type": "application/xml" } });
    if (url.pathname === "/") return new Response(`<!doctype html><title>resume</title><a href="http://www.grab-test.localhost:${url.port}/www-page.html">www page</a><img src="/image.png"><p>${longText}</p>` , { headers: { "content-type": "text/html" } });
    if (url.pathname === "/www-page.html") return new Response(`<!doctype html><title>www page</title><p>${longText}</p>`, { headers: { "content-type": "text/html" } });
    if (url.pathname === "/image.png") return new Response("local image", { headers: { "content-type": "image/png" } });
    return new Response("missing", { status: 404 });
  });
  origin = server.origin.replace("127.0.0.1", "grab-test.localhost");
  const output = `${root}/mirror`;
  const profile = `${root}/profile`;
  const seed = `${origin}/`;
  try {
    await crawl(seed, output, profile, ["--robots"]);
    const mirror = `${output}/grab-test.localhost`;
    const snapshot = await local_snapshot(mirror);
    assert(requests.some((request) => request.endsWith("/www-page.html")), JSON.stringify(requests));
    const port = new URL(origin).port;
    const statePath = `${mirror}/_grab/state.db`;
    const db = new DatabaseSync(statePath);
    try {
      const rows = db.prepare("SELECT key,url FROM pages").all() as { key: string; url: string }[];
      assert(rows.every((row) => !row.key.includes("www.grab-test.localhost") && !row.url.includes("www.grab-test.localhost")), JSON.stringify(rows));
      const canonical = `http://grab-test.localhost:${port}/www-page.html`;
      assert(rows.some((row) => row.key === canonical && row.url === canonical), JSON.stringify(rows));
      const raw = `http://www.grab-test.localhost:${port}/www-page.html`;
      db.prepare(`INSERT OR REPLACE INTO pages(key,url,status,depth,referer,discovery_source)
        VALUES (?1,?2,'seen',1,'','sitemap-regression')`).run(raw, raw);
    } finally { db.close(); }
    const beforeResume = requests.length;
    const firstFetchCount = requests.filter((request) => request.endsWith("/www-page.html")).length;
    await crawl(seed, output, profile, ["--robots"]);
    equal(await local_snapshot(mirror), snapshot);
    const added = requests.slice(beforeResume);
    assert(added.length > 0, "resume did not repeat discovery requests");
    assert(added.every((request) => request.includes("/robots.txt") || request.includes("sitemap")), JSON.stringify(added));
    const fetches = requests.filter((request) => request.endsWith("/www-page.html"));
    assert(firstFetchCount > 0 && fetches.length === firstFetchCount, `resume refetched www page: ${JSON.stringify(requests)}`);
  } finally { await server.close(); await Deno.remove(root, { recursive: true }); }
} });

async function local_snapshot(root: string): Promise<[string, Uint8Array][]> {
  const files: [string, Uint8Array][] = [];
  async function collect(directory: string): Promise<void> {
    for await (const entry of Deno.readDir(directory)) {
      const path = join(directory, entry.name);
      const relative = path.slice(root.length + 1).replaceAll("\\", "/");
      if (relative.startsWith("_grab/")) continue;
      if (entry.isDirectory) await collect(path);
      else if (entry.isFile) files.push([relative, await Deno.readFile(path)]);
    }
  }
  await collect(root);
  return files.sort(([left], [right]) => left.localeCompare(right));
}
