import { DatabaseSync } from "node:sqlite";
import { join, resolve } from "node:path";
import Vips from "wasm-vips";
import { default_chromium_binary } from "shadowdriver";
import { assert, equal, repository_work_dir, serve } from "../support.ts";

const frozenEpoch = 1_767_225_600_000;
const prelude = `<script data-golden-determinism>(function(){const NativeDate=Date;const epoch=${frozenEpoch};function FrozenDate(...args){if(!new.target){return NativeDate();}return new NativeDate(...(args.length?args:[epoch]));}FrozenDate.prototype=NativeDate.prototype;Object.setPrototypeOf(FrozenDate,NativeDate);FrozenDate.now=()=>epoch;FrozenDate.parse=NativeDate.parse;FrozenDate.UTC=NativeDate.UTC;window.Date=FrozenDate;})();</script>`;
const contentTypes: Record<string, string> = {
  html: "text/html; charset=utf-8", htm: "text/html; charset=utf-8", css: "text/css; charset=utf-8",
  js: "application/javascript; charset=utf-8", mjs: "application/javascript; charset=utf-8",
  xml: "application/xml; charset=utf-8", txt: "text/plain; charset=utf-8", jpg: "image/jpeg",
  jpeg: "image/jpeg", svg: "image/svg+xml", json: "application/json; charset=utf-8",
};
const operational = new Set([
  "_grab/state.db", "_grab/state.db-wal", "_grab/state.db-shm", "_grab/grab.log",
  "_grab/chromium.log", "_grab/chromium-telemetry.meta",
]);
type Snapshot = [string, Uint8Array][];

interface FixtureServer {
  readonly origin: string;
  readonly port: number;
  readonly requests: string[];
  close(): Promise<void>;
}

function fixture_server(originRoot: string, templates: Readonly<Record<string, string>> = {}): FixtureServer {
  const requests: string[] = [];
  const server = serve(async (request) => await serve_fixture(originRoot, templates, requests, request));
  return { origin: server.origin, port: new URL(server.origin).port as unknown as number, requests, close: server.close };
}

async function serve_fixture(
  originRoot: string,
  templates: Readonly<Record<string, string>>,
  requests: string[],
  request: Request,
): Promise<Response> {
  const host = String(request.headers.get("host") ?? "").replace(/:\d+$/, "").toLowerCase();
  const target = request.url;
  const pathname = new URL(target, "http://fixture").pathname;
  requests.push(`${request.method} ${host} ${target}`);
  if (request.method !== "GET" && request.method !== "HEAD") {
    return new Response(request.method === "HEAD" ? null : "method not allowed\n", { status: 405, headers: { "content-type": "text/plain; charset=utf-8", allow: "GET, HEAD" } });
  }
  if (!host.endsWith(".golden.localhost") || pathname.split("/").includes("..")) {
    return response(404, "text/plain; charset=utf-8", new TextEncoder().encode("not found\n"), request.method === "HEAD");
  }
  let relative = pathname.replace(/^\/+/, "");
  if (relative === "" || pathname.endsWith("/")) relative = join(relative, "index.html");
  const hostRoot = resolve(originRoot, "hosts", host);
  let file = resolve(hostRoot, relative);
  if (!relative.split("/").at(-1)?.includes(".")) {
    const directoryIndex = resolve(file, "index.html");
    if (await Deno.stat(directoryIndex).then((info) => info.isFile).catch(() => false)) file = directoryIndex;
  }
  if (!file.startsWith(`${hostRoot}/`)) return response(404, "text/plain; charset=utf-8", new TextEncoder().encode("not found\n"), request.method === "HEAD");
  let bytes: Uint8Array;
  try { bytes = await Deno.readFile(file); }
  catch { return response(404, "text/plain; charset=utf-8", new TextEncoder().encode("not found\n"), request.method === "HEAD"); }
  const extension = file.slice(file.lastIndexOf(".") + 1).toLowerCase();
  const contentType = contentTypes[extension] ?? "application/octet-stream";
  if (contentType.startsWith("text/") || ["application/javascript; charset=utf-8", "application/xml; charset=utf-8", "application/json; charset=utf-8"].includes(contentType)) {
    let text = new TextDecoder().decode(bytes);
    const port = new URL(request.url).port;
    text = text.replaceAll("{{ORIGIN}}", `http://${host}:${port}`);
    for (const [name, templateHost] of Object.entries(templates)) text = text.replaceAll(`{{${name}}}`, `http://${templateHost}:${port}`);
    if (contentType.startsWith("text/html")) {
      const head = /<head\b[^>]*>/i.exec(text);
      text = head ? `${text.slice(0, head.index + head[0].length)}${prelude}${text.slice(head.index + head[0].length)}` : `${prelude}${text}`;
    }
    bytes = new TextEncoder().encode(text);
  }
  return response(200, contentType, bytes, request.method === "HEAD");
}

function response(status: number, contentType: string, bytes: Uint8Array, head: boolean): Response {
  return new Response(head ? null : bytes.slice().buffer as ArrayBuffer, { status, headers: { "content-type": contentType, "content-length": String(bytes.byteLength) } });
}

async function snapshot_user_files(root: string): Promise<Snapshot> {
  const files: Snapshot = [];
  async function collect(directory: string): Promise<void> {
    for await (const entry of Deno.readDir(directory)) {
      const path = join(directory, entry.name);
      const relative = path.slice(root.length + 1).replaceAll("\\", "/");
      if (operational.has(relative) || relative.startsWith("_grab/diagnostics/") || relative.endsWith(".tmp")) continue;
      if (entry.isDirectory) await collect(path);
      else if (entry.isFile) files.push([relative, await Deno.readFile(path)]);
    }
  }
  await collect(root);
  return files.sort(([left], [right]) => left.localeCompare(right));
}

function normalize_banner(snapshot: Snapshot): Snapshot {
  return snapshot.map(([path, bytes]) => {
    if (!path.endsWith(".html")) return [path, bytes];
    const text = new TextDecoder().decode(bytes).replace(/(<!-- cloned by grab from )[^ ]+( -->)/g, "$1{{GRAB_ORIGIN}}$2");
    return [path, new TextEncoder().encode(text)];
  });
}

async function webp_pixels(bytes: Uint8Array): Promise<{ width: number; height: number; bands: number; pixels: Uint8Array }> {
  const vips = await Vips({ dynamicLibraries: [] });
  let image = vips.Image.newFromBuffer(bytes);
  try {
    const rgb = image.colourspace(vips.Interpretation.srgb);
    if (rgb !== image) image.delete();
    image = rgb;
    if (!image.hasAlpha()) {
      const alpha = image.addalpha();
      image.delete();
      image = alpha;
    }
    return { width: image.width, height: image.height, bands: image.bands, pixels: Uint8Array.from(image.writeToMemory()) };
  } finally { image.delete(); }
}

async function compare_snapshots(name: string, expected: Snapshot, actual: Snapshot): Promise<void> {
  const expectedByPath = new Map(expected);
  const actualByPath = new Map(actual);
  const added = [...actualByPath.keys()].filter((path) => !expectedByPath.has(path));
  const removed = [...expectedByPath.keys()].filter((path) => !actualByPath.has(path));
  const changed: string[] = [];
  for (const [path, wanted] of expectedByPath) {
    const found = actualByPath.get(path);
    if (found === undefined || equal_bytes(wanted, found)) continue;
    if (path.endsWith(".webp")) {
      const [left, right] = await Promise.all([webp_pixels(wanted), webp_pixels(found)]);
      if (left.width === right.width && left.height === right.height && left.bands === right.bands && equal_bytes(left.pixels, right.pixels)) continue;
    }
    changed.push(path);
  }
  assert(added.length + removed.length + changed.length === 0,
    `${name} snapshot differs: added=${JSON.stringify(added)} removed=${JSON.stringify(removed)} changed=${JSON.stringify(changed)}\n${changed.map((path) => `${path}\nexpected=${new TextDecoder().decode(expectedByPath.get(path))}\nactual=${new TextDecoder().decode(actualByPath.get(path))}`).join("\n")}`);
}

function equal_bytes(left: Uint8Array, right: Uint8Array): boolean {
  return left.byteLength === right.byteLength && left.every((value, index) => value === right[index]);
}

function manifest_counts(root: string): { pages: number; assets: number; sitemap: number; links: number; failedPages: number; failedAssets: number } {
  const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
  try {
    const count = (sql: string): number => Number((db.prepare(sql).get() as { count: number }).count);
    return {
      pages: count("SELECT COUNT(*) AS count FROM capture_manifest WHERE kind='page' AND status='visited'"),
      assets: count("SELECT COUNT(*) AS count FROM capture_manifest WHERE kind='asset' AND status='done'"),
      sitemap: count("SELECT COUNT(*) AS count FROM capture_manifest WHERE kind='page' AND status='visited' AND discovery_source LIKE '%sitemap%'"),
      links: count("SELECT COUNT(*) AS count FROM capture_manifest WHERE kind='page' AND status='visited' AND discovery_source='html'"),
      failedPages: count("SELECT COUNT(*) AS count FROM capture_manifest WHERE kind='page' AND status NOT IN ('visited','seen')"),
      failedAssets: count("SELECT COUNT(*) AS count FROM capture_manifest WHERE kind='asset' AND status NOT IN ('done','seen')"),
    };
  } finally { db.close(); }
}

async function capture(server: FixtureServer, root: string, host: string, fixture: string, label: string, binary: string): Promise<string> {
  const output = `${root}/${label}`;
  const profile = `${root}/${label}-profile`;
  const result = await new Deno.Command(Deno.execPath(), {
    cwd: new URL("../../", import.meta.url),
    args: ["run", "--allow-read", "--allow-write", "--allow-net", "--allow-env", "--allow-run", "--allow-sys", "src/main.ts",
      "--out", output, "--profile-root", profile, "--binary", binary, "--workers", "1", "--asset-workers", "1",
      "--browser-pages", "1", "--traversal", "bfs", "--http-only", "--no-ublock", "--user-agent", "grab-golden/1.0",
      "--locale", "en-US", "--timezone", "UTC", "--robots", `http://${host}:${server.port}`],
    stdout: "piped", stderr: "piped",
  }).output();
  const stdout = new TextDecoder().decode(result.stdout);
  const stderr = new TextDecoder().decode(result.stderr);
  assert(result.code === 0, `${fixture}/${label} failed (${result.code})\n${stdout}\n${stderr}`);
  return `${output}/${host}`;
}

async function golden_case(
  name: string,
  host: string,
  manifest: { pages: number; assets: number; sitemap: number; links: number },
  templates: Readonly<Record<string, string>> = {},
  finalization?: { minWebp: number; retained: string },
  extra: (root: string, snapshot: Snapshot) => Promise<void> = async () => {},
): Promise<void> {
  const fixtureRoot = new URL(`../fixtures/golden/${name}/`, import.meta.url);
  const originRoot = decodeURIComponent(new URL("origin/", fixtureRoot).pathname);
  const expectedRoot = decodeURIComponent(new URL("expected/", fixtureRoot).pathname);
  const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: `grab-golden-${name}-` });
  const server = fixture_server(originRoot, templates);
  try {
    const binary = await default_chromium_binary();
    const first = await capture(server, root, host, name, "a", binary);
    const second = await capture(server, root, host, name, "b", binary);
    const firstSnapshot = normalize_banner(await snapshot_user_files(first));
    const secondSnapshot = normalize_banner(await snapshot_user_files(second));
    await compare_snapshots(`${name} repeated capture`, firstSnapshot, secondSnapshot);
    const expected: Snapshot = [];
    async function collect(directory: string): Promise<void> {
      for await (const entry of Deno.readDir(directory)) {
        const path = join(directory, entry.name);
        if (entry.isDirectory) await collect(path);
        else if (entry.isFile) expected.push([path.slice(expectedRoot.length).replaceAll("\\", "/"), await Deno.readFile(path)]);
      }
    }
    await collect(expectedRoot);
    expected.sort(([left], [right]) => left.localeCompare(right));
    await compare_snapshots(name, expected, firstSnapshot);
    equal(manifest_counts(first), { ...manifest, failedPages: 0, failedAssets: 0 });
    equal(manifest_counts(second), { ...manifest, failedPages: 0, failedAssets: 0 });
    for (const [path, bytes] of firstSnapshot) {
      if (path.endsWith(".html")) assert(!new TextDecoder().decode(bytes).includes(`http://${host}:${server.port}`), `${name}: live origin remains in ${path}`);
    }
    if (finalization !== undefined) {
      const db = new DatabaseSync(`${first}/_grab/state.db`, { readOnly: true });
      try {
        const rows = db.prepare("SELECT local_path FROM capture_manifest WHERE kind='asset' AND status='done' AND content_type='image/webp'").all() as { local_path: string }[];
        assert(rows.length >= finalization.minWebp, `${name}: only ${rows.length} WebP manifest entries`);
        for (const row of rows) assert(await Deno.stat(`${first}/${row.local_path}`).then((info) => info.isFile), `missing ${row.local_path}`);
      } finally { db.close(); }
      assert((await Deno.stat(`${first}/${finalization.retained}`).then((info) => info.isFile)), `${name}: unsafe source was removed`);
    }
    await extra(first, firstSnapshot);
    assert(server.requests.every((request) => request.includes(".golden.localhost ")), `${name}: fixture received a non-fixture host request`);
  } finally {
    await server.close();
    await Deno.remove(root, { recursive: true });
  }
}

Deno.test({ name: "golden example captures match committed bytes twice", timeout: 300_000, fn: async () => {
  await golden_case("example", "example.golden.localhost", { pages: 1, assets: 0, sitemap: 0, links: 0 }, {}, undefined, async (_root, snapshot) => {
    const index = new TextDecoder().decode(snapshot.find(([path]) => path === "index.html")?.[1]);
    assert(index.includes("https://iana.org/domains/example"));
  });
} });

Deno.test({ name: "golden sitemap capture matches committed bytes twice", timeout: 300_000, fn: async () => {
  await golden_case("sitemap-small", "sitemap.golden.localhost", { pages: 4, assets: 6, sitemap: 1, links: 2 }, {}, undefined, async (_root, snapshot) => {
    const index = new TextDecoder().decode(snapshot.find(([path]) => path === "index.html")?.[1]);
    assert(index.includes("Rendered by fixture JavaScript at 2026-01-01T00:00:00.000Z"));
    assert(!index.includes("<script") && !index.includes("fixture.js"));
  });
} });

Deno.test({ name: "golden Substack capture matches committed bytes and policy evidence", timeout: 300_000, fn: async () => {
  await golden_case("semianalysis", "semianalysis.golden.localhost", { pages: 8, assets: 8, sitemap: 7, links: 0 }, { CDN_ORIGIN: "cdn.semianalysis.golden.localhost" }, undefined, async (root, snapshot) => {
    assert(snapshot.some(([path]) => path === "archive/index.html"));
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { assert(Number((db.prepare("SELECT COUNT(*) AS count FROM platform_detections WHERE platform='substack'").get() as { count: number }).count) > 0); }
    finally { db.close(); }
  });
} });

Deno.test({ name: "golden Shopify capture matches committed bytes and policy evidence", timeout: 300_000, fn: async () => {
  await golden_case("storied-objects", "storied.golden.localhost", { pages: 15, assets: 13, sitemap: 14, links: 0 }, { CDN_ORIGIN: "cdn.storied.golden.localhost" }, undefined, async (root, snapshot) => {
    assert(snapshot.some(([path]) => path === "products/lilith-rockett-egg-tea-cup/index.html"));
    assert(snapshot.some(([path]) => path === "blogs/journal/index.html"));
    const db = new DatabaseSync(`${root}/_grab/state.db`, { readOnly: true });
    try { assert(Number((db.prepare("SELECT COUNT(*) AS count FROM platform_detections WHERE platform='shopify'").get() as { count: number }).count) > 0); }
    finally { db.close(); }
  });
} });

Deno.test({ name: "golden finalization capture matches committed bytes and retained-source evidence", timeout: 300_000, fn: async () => {
  await golden_case("finalization", "finalization.golden.localhost", { pages: 2, assets: 5, sitemap: 0, links: 1 }, {}, { minWebp: 2, retained: "_grab/finalization.golden.localhost/unconvertible.jpg" }, async (_root, snapshot) => {
    const index = new TextDecoder().decode(snapshot.find(([path]) => path === "index.html")?.[1]);
    assert(index.includes(".webp") && index.includes("unconvertible.jpg"));
  });
} });

