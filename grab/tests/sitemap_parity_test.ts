import {
  COMMON_SITEMAP_PATHS, MAX_SITEMAP_BYTES, MAX_SITEMAP_FETCHES, SITEMAP_FETCH_ATTEMPTS,
  SITEMAP_FETCH_CHUNK, collectSitemaps, fetchSitemap,
  nativeSitemapFetcher, parseSitemapXml, probeSitemaps, seedFromSitemaps, sitemapHosts, streamSitemaps,
} from "../src/sitemap.ts";
import type { SitemapFetcher, SitemapResponse } from "../src/sitemap.ts";
import { assert, equal, serve } from "./support.ts";

const INDEX = "https://example.com/index.xml";
const CHILD_A = "https://example.com/child-a.xml";
const CHILD_B = "https://example.com/child-b.xml";
const encoder = new TextEncoder();
const WP_INDEX = '<?xml version="1.0" encoding="UTF-8"?><?xml-stylesheet type="text/xsl" href="index.xsl"?><sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-post-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-page-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-product-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-category-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-post_tag-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-post_format-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_cat-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_tag-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_shipping_class-1.xml</loc></sitemap></sitemapindex>';
const WP_PAGES = '<?xml version="1.0" encoding="UTF-8"?><?xml-stylesheet type="text/xsl" href="pages.xsl"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://islandblacksmith.ca/bio/</loc><lastmod>2024-12-15</lastmod></url><url><loc>https://islandblacksmith.ca/news/</loc></url><url><loc>https://islandblacksmith.ca/about/</loc></url><url><loc>https://islandblacksmith.ca/forge/</loc></url><url><loc>https://islandblacksmith.ca/shop/</loc></url><url><loc>https://islandblacksmith.ca/cart/</loc></url><url><loc>https://islandblacksmith.ca/checkout/</loc></url><url><loc>https://islandblacksmith.ca/my-account/</loc></url></urlset>';

function parseXml(xml: string): [string[], string[]] { return parseSitemapXml(xml) ?? [[], []]; }
function urlset(...urls: string[]): string {
  return "<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">" + urls.map((url) => "<url><loc>" + url + "</loc></url>").join("") + "</urlset>";
}
function sitemapIndex(...urls: string[]): string {
  return "<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">" + urls.map((url) => "<sitemap><loc>" + url + "</loc></sitemap>").join("") + "</sitemapindex>";
}

class FakeFetcher implements SitemapFetcher {
  readonly heads = new Map<string, number>();
  readonly gets = new Map<string, SitemapResponse>();
  readonly failures = new Map<string, number>();
  readonly calls: Array<["GET" | "HEAD", string]> = [];
  async fetch(url: string, method: "GET" | "HEAD" = "GET"): Promise<SitemapResponse | null> {
    this.calls.push([method, url]);
    const remaining = this.failures.get(url) ?? 0;
    if (remaining > 0) { this.failures.set(url, remaining - 1); return null; }
    if (method === "HEAD") {
      const status = this.heads.get(url);
      return status === undefined ? null : { status, body: new Uint8Array() };
    }
    return this.gets.get(url) ?? null;
  }
  fetched(method: "GET" | "HEAD"): string[] { return this.calls.filter((call) => call[0] === method).map((call) => call[1]); }
}

class RaisingFetcher implements SitemapFetcher {
  async fetch(url: string, method: "GET" | "HEAD" = "GET"): Promise<SitemapResponse | null> {
    throw new Error("transport error for " + url + " (" + method + ")");
  }
}

class SlowFetcher implements SitemapFetcher {
  async fetch(): Promise<SitemapResponse | null> { return await new Promise(() => {}); }
}

class FakePolicy {
  readonly canonicalizeCalls: string[] = [];
  readonly resolveCalls: string[] = [];
  constructor(readonly site = "example.com") {}
  canonicalize(raw: string): string {
    this.canonicalizeCalls.push(raw);
    try { const url = new URL(raw); url.hash = ""; return url.toString(); }
    catch { return raw; }
  }
  resolvePage(raw: string): URL | null {
    this.resolveCalls.push(raw);
    try {
      const url = new URL(raw);
      return url.hostname === this.site && !url.pathname.endsWith(".pdf") ? url : null;
    } catch { return null; }
  }
}

function serveMap(fetcher: FakeFetcher, url: string, ...locations: string[]): void {
  fetcher.gets.set(url, { status: 200, body: encoder.encode(urlset(...locations)) });
}

Deno.test("sitemap index and page XML preserve reference locations", () => {
  const [urls, children] = parseXml(WP_INDEX);
  equal(urls, []);
  equal(children.length, 9);
  equal(children[0], "https://islandblacksmith.ca/wp-sitemap-posts-post-1.xml");
  equal(new Set(children).size, 9);
  const [pages, nested] = parseXml(WP_PAGES);
  equal(nested, []);
  equal(pages.length, 8);
  for (const page of ["cart", "checkout", "shop"]) assert(pages.includes("https://islandblacksmith.ca/" + page + "/"));
});

Deno.test("sitemap parser handles ampersands, empty documents, truncation and trailing garbage", () => {
  equal(parseXml("<sitemapindex><sitemap><loc>https://example.com/a.xml?from=1&amp;to=2</loc></sitemap></sitemapindex>")[1], ["https://example.com/a.xml?from=1&to=2"]);
  equal(parseSitemapXml(""), null);
  equal(parseSitemapXml("<urlset></urlset>"), null);
  equal(parseSitemapXml("<html><body>not a sitemap</body></html>"), null);
  equal(parseSitemapXml("<urlset><url><loc>https://example.com/a/</loc></url><url><loc>https://example.com/b/"), [["https://example.com/a/"], []]);
  equal(parseSitemapXml("<urlset><url><loc>https://example.com/a/</loc></url></urlset>trailing"), [["https://example.com/a/"], []]);
});

Deno.test("sitemap parser ignores namespace identity and preserves duplicate locations", () => {
  equal(parseSitemapXml('<sm:urlset xmlns:sm="urn:other"><sm:url><sm:loc>https://example.com/a/</sm:loc></sm:url></sm:urlset>'), [["https://example.com/a/"], []]);
  equal(parseSitemapXml('<urlset xmlns="urn:not-the-sitemap"><url><loc>https://example.com/a/</loc></url></urlset>'), [["https://example.com/a/"], []]);
  equal(parseSitemapXml("<urlset><url><loc>https://example.com/a/</loc></url><url><loc>https://example.com/a/</loc></url></urlset>"), [["https://example.com/a/", "https://example.com/a/"], []]);
});

Deno.test("sitemap parser trims locations and ignores unrelated elements", () => {
  equal(parseSitemapXml("<urlset><url><loc>\n   https://example.com/a/ \n</loc></url><url><loc>   </loc></url><url><loc></loc></url></urlset>"), [["https://example.com/a/"], []]);
  equal(parseSitemapXml("<root><loc>https://example.com/a/</loc></root>"), null);
  equal(parseSitemapXml("<urlset><url><loc>https://example.com/a/</loc><lastmod>2024-12-15</lastmod><priority>0.8</priority></url></urlset>"), [["https://example.com/a/"], []]);
  equal(parseSitemapXml("<urlset><url/><url><loc>https://example.com/a/</loc></url></urlset>"), [["https://example.com/a/"], []]);
  equal(parseSitemapXml("<root><sitemap><loc>https://example.com/index.xml</loc></sitemap><url><loc>/relative</loc></url></root>"), [["/relative"], ["https://example.com/index.xml"]]);
});

Deno.test("sitemap parser reads CDATA and refuses external entities", () => {
  equal(parseSitemapXml("<urlset><url><loc><![CDATA[https://example.com/a/]]></loc></url></urlset>"), [["https://example.com/a/"], []]);
  equal(parseSitemapXml('<?xml version="1.0"?><!DOCTYPE r [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><urlset><url><loc>&xxe;</loc></url></urlset>'), null);
});

Deno.test("sitemap constants and host variants match the reference", () => {
  equal([SITEMAP_FETCH_ATTEMPTS, SITEMAP_FETCH_CHUNK, MAX_SITEMAP_FETCHES, COMMON_SITEMAP_PATHS[0], COMMON_SITEMAP_PATHS.includes("/sitemap.xml.gz")], [3, 8, 100, "/sitemap.xml", true]);
  const cases: Array<[string, string[]]> = [
    ["example.com", ["example.com", "www.example.com"]],
    ["www.example.com", ["example.com", "www.example.com"]],
    ["WWW.Example.com", ["Example.com", "WWW.Example.com"]],
    ["shop.example.com", ["shop.example.com"]],
    ["a.b.example.com", ["a.b.example.com"]],
    ["example.com:8080", ["example.com:8080", "www.example.com:8080"]],
    ["localhost", ["localhost"]],
  ];
  for (const [host, expected] of cases) equal(sitemapHosts(host, true), expected);
  equal(sitemapHosts("example.com", false), ["example.com"]);
  equal(sitemapHosts("www.example.com", false), ["www.example.com"]);
  equal(sitemapHosts("::1", false), ["::1"]);
});

Deno.test("fetch_sitemap accepts only status 200 and strict UTF-8 sitemap XML", async () => {
  const fetcher = new FakeFetcher();
  fetcher.gets.set(INDEX, { status: 200, body: encoder.encode(sitemapIndex(CHILD_A)) });
  equal(await fetchSitemap(fetcher, INDEX, 5), [[], [CHILD_A]]);
  equal(fetcher.calls, [["GET", INDEX]]);
  for (const status of [204, 301, 304, 404, 410, 500, 503]) {
    fetcher.gets.set(INDEX, { status, body: encoder.encode(urlset("https://example.com/a/")) });
    equal(await fetchSitemap(fetcher, INDEX, 5), null);
  }
  fetcher.gets.set(INDEX, { status: 200, body: new Uint8Array([0xff, 0xfe, 0x3c]) });
  equal(await fetchSitemap(fetcher, INDEX, 5), null);
  fetcher.gets.set(INDEX, { status: 200, body: new Uint8Array([0x1f, 0x8b, 0x08, 0x00, 0xff]) });
  equal(await fetchSitemap(fetcher, INDEX, 5), null);
  fetcher.gets.set(INDEX, { status: 200, body: encoder.encode("<urlset></urlset>") });
  equal(await fetchSitemap(fetcher, INDEX, 5), null);
});

Deno.test("fetch_sitemap returns null for transport errors and timeouts", async () => {
  equal(await fetchSitemap(new FakeFetcher(), INDEX, 5), null);
  equal(await fetchSitemap(new RaisingFetcher(), INDEX, 5), null);
  equal(await fetchSitemap(new SlowFetcher(), INDEX, 0.01), null);
});

Deno.test("probe_sitemaps preserves host-major order, GET fallbacks and port syntax", async () => {
  const fetcher = new FakeFetcher();
  for (const host of ["example.com", "www.example.com"]) {
    fetcher.heads.set("https://" + host + "/sitemap.xml", 200);
    fetcher.heads.set("https://" + host + "/wp-sitemap.xml", 200);
  }
  equal(await probeSitemaps(fetcher, "https", "example.com", null, 5, true), [
    "https://example.com/sitemap.xml", "https://example.com/wp-sitemap.xml",
    "https://www.example.com/sitemap.xml", "https://www.example.com/wp-sitemap.xml",
  ]);
  const missing = new FakeFetcher();
  missing.heads.set("https://example.com/sitemap.xml", 404);
  missing.heads.set("https://example.com/sitemap_index.xml", 500);
  equal(await probeSitemaps(missing, "https", "example.com", null, 5, false), []);
  const fallback = new FakeFetcher();
  fallback.heads.set("https://example.com/sitemap.xml", 405);
  fallback.heads.set("https://example.com/sitemap.txt", 501);
  fallback.gets.set("https://example.com/sitemap.xml", { status: 200, body: encoder.encode(urlset(CHILD_A)) });
  fallback.gets.set("https://example.com/sitemap.txt", { status: 200, body: encoder.encode(urlset(CHILD_B)) });
  equal(await probeSitemaps(fallback, "https", "example.com", null, 5, false), ["https://example.com/sitemap.xml", "https://example.com/sitemap.txt"]);
  const htmlFallback = new FakeFetcher();
  htmlFallback.heads.set("https://example.com/sitemap.xml", 405);
  htmlFallback.gets.set("https://example.com/sitemap.xml", { status: 200, body: encoder.encode("<html>hello</html>") });
  equal(await probeSitemaps(htmlFallback, "https", "example.com", null, 5, false), []);
  const port = new FakeFetcher();
  await probeSitemaps(port, "http", "example.com", 8080, 5, false);
  equal(port.fetched("HEAD"), COMMON_SITEMAP_PATHS.map((path) => "http://example.com:8080" + path));
  const ipv6 = new FakeFetcher();
  await probeSitemaps(ipv6, "https", "::1", 8080, 5, true);
  equal(ipv6.fetched("HEAD"), COMMON_SITEMAP_PATHS.map((path) => "https://[::1]:8080" + path));
  const www = new FakeFetcher();
  await probeSitemaps(www, "https", "www.example.com", null, 5, false);
  equal(www.fetched("HEAD"), COMMON_SITEMAP_PATHS.map((path) => "https://www.example.com" + path));
});

Deno.test("collect_sitemaps canonicalizes, traverses indexes, retries and deduplicates", async () => {
  const fetcher = new FakeFetcher();
  fetcher.gets.set(INDEX, { status: 200, body: encoder.encode(sitemapIndex(CHILD_A, CHILD_B)) });
  serveMap(fetcher, CHILD_A, "https://example.com/a/", "https://example.com/b/");
  serveMap(fetcher, CHILD_B, "https://example.com/c/");
  equal(await collectSitemaps(fetcher, [INDEX], 5, new FakePolicy()), ["https://example.com/a/", "https://example.com/b/", "https://example.com/c/"]);
  const policy = new FakePolicy();
  const canonical = new FakeFetcher();
  const rawSeed = "HTTPS://example.com/Index.xml#frag";
  const rawChild = "HTTPS://Example.com/Child.xml";
  canonical.gets.set("https://example.com/Index.xml", { status: 200, body: encoder.encode(sitemapIndex(rawChild)) });
  serveMap(canonical, "https://example.com/Child.xml", "https://example.com/a/");
  equal(await collectSitemaps(canonical, [rawSeed], 5, policy), ["https://example.com/a/"]);
  equal(policy.canonicalizeCalls, [rawSeed, rawChild]);
  equal(canonical.fetched("GET"), ["https://example.com/Index.xml", "https://example.com/Child.xml"]);
  const shared = new FakeFetcher();
  const otherIndex = "https://example.com/other-index.xml";
  shared.gets.set(INDEX, { status: 200, body: encoder.encode(sitemapIndex(CHILD_A, CHILD_A)) });
  shared.gets.set(otherIndex, { status: 200, body: encoder.encode(sitemapIndex(CHILD_A)) });
  serveMap(shared, CHILD_A, "https://example.com/a/");
  equal(await collectSitemaps(shared, [INDEX, otherIndex], 5, new FakePolicy()), ["https://example.com/a/"]);
  equal(shared.fetched("GET").filter((url) => url === CHILD_A).length, 1);
  const transient = new FakeFetcher();
  transient.failures.set(INDEX, 1);
  serveMap(transient, INDEX, "https://example.com/a/");
  equal(await collectSitemaps(transient, [INDEX], 5, new FakePolicy()), ["https://example.com/a/"]);
  equal(transient.fetched("GET").filter((url) => url === INDEX).length, 2);
  const exhausted = new FakeFetcher();
  exhausted.failures.set(INDEX, 99);
  equal(await collectSitemaps(exhausted, [INDEX], 5, new FakePolicy()), []);
  equal(exhausted.fetched("GET").filter((url) => url === INDEX).length, SITEMAP_FETCH_ATTEMPTS);
});

Deno.test("collect_sitemaps enforces its total fetch cap and leaves scope filtering to callers", async () => {
  const children = Array.from({ length: MAX_SITEMAP_FETCHES + 1 }, (_, index) => "https://example.com/child-" + index + ".xml");
  const fetcher = new FakeFetcher();
  fetcher.gets.set(INDEX, { status: 200, body: encoder.encode(sitemapIndex(...children)) });
  for (const child of children) fetcher.gets.set(child, { status: 200, body: encoder.encode(urlset("https://example.com/" + child)) });
  const found = await collectSitemaps(fetcher, [INDEX], 5, new FakePolicy());
  equal(found, children.slice(0, MAX_SITEMAP_FETCHES - 1).map((child) => "https://example.com/" + child));
  equal(fetcher.fetched("GET").length, MAX_SITEMAP_FETCHES);
  assert(!fetcher.fetched("GET").includes(children[MAX_SITEMAP_FETCHES - 1]!));
  equal(await collectSitemaps(new FakeFetcher(), [], 5, new FakePolicy()), []);
  const unfiltered = new FakeFetcher();
  serveMap(unfiltered, INDEX, "https://elsewhere.example/x/", "https://example.com/paper.pdf");
  const policy = new FakePolicy();
  equal(await collectSitemaps(unfiltered, [INDEX], 5, policy), ["https://elsewhere.example/x/", "https://example.com/paper.pdf"]);
  equal(policy.resolveCalls, []);
});

Deno.test("stream_sitemaps resolves pages and preserves verbatim robots seeds", async () => {
  const fetcher = new FakeFetcher();
  serveMap(fetcher, INDEX, "https://example.com/a/", "https://elsewhere.example/b/", "https://example.com/c.pdf");
  const enqueued: URL[] = [];
  await streamSitemaps(fetcher, new URL("https://example.com/"), [INDEX], 5, new FakePolicy(), (url) => enqueued.push(url));
  equal(enqueued.map((url) => url.toString()), ["https://example.com/a/"]);
  const cdn = "https://cdn.example/sitemap.xml";
  const robots = new FakeFetcher();
  serveMap(robots, cdn, "https://example.com/a/");
  const robotsPages: URL[] = [];
  await streamSitemaps(robots, new URL("https://example.com/"), [cdn], 5, new FakePolicy(), (url) => robotsPages.push(url));
  equal(robots.fetched("GET"), [cdn]);
  equal(robotsPages.map((url) => url.toString()), ["https://example.com/a/"]);
});

Deno.test("stream_sitemaps does not canonicalize and probes www and seed ports", async () => {
  const policy = new FakePolicy();
  const rawChild = "HTTPS://Example.com/Child.xml";
  const fetcher = new FakeFetcher();
  fetcher.gets.set(INDEX, { status: 200, body: encoder.encode(sitemapIndex(rawChild)) });
  serveMap(fetcher, rawChild, "https://example.com/a/");
  await streamSitemaps(fetcher, new URL("https://example.com/"), [INDEX], 5, policy, () => {});
  equal(policy.canonicalizeCalls, []);
  equal(fetcher.fetched("GET"), [INDEX, rawChild]);
  const probe = new FakeFetcher();
  await streamSitemaps(probe, new URL("https://example.com/"), [], 5, new FakePolicy(), () => {});
  assert(probe.fetched("HEAD").includes("https://www.example.com/sitemap.xml"));
  assert(probe.fetched("HEAD").includes("https://example.com/sitemap.xml"));
  const ports: Array<[string, string]> = [
    ["https://example.com:8443/", "example.com:8443"], ["http://example.com:8000/", "example.com:8000"],
    ["http://example.com:80/", "example.com"], ["https://example.com:443/", "example.com"],
  ];
  for (const [seed, authority] of ports) {
    const current = new FakeFetcher();
    await streamSitemaps(current, new URL(seed), [], 5, new FakePolicy(), () => {});
    const scheme = new URL(seed).protocol.slice(0, -1);
    const probed = current.fetched("HEAD");
    equal(probed.length, 2 * COMMON_SITEMAP_PATHS.length);
    assert(probed.every((url) => url.startsWith(scheme + "://" + authority + "/") || url.startsWith(scheme + "://www." + authority + "/")));
  }
});

Deno.test("stream_sitemaps continues after a failed sitemap and enforces the fetch cap", async () => {
  const continues = new FakeFetcher();
  serveMap(continues, CHILD_A, "https://example.com/a/");
  const pages: URL[] = [];
  await streamSitemaps(continues, new URL("https://example.com/"), [INDEX, CHILD_A], 5, new FakePolicy(), (url) => pages.push(url));
  equal(pages.map((url) => url.toString()), ["https://example.com/a/"]);
  const children = Array.from({ length: MAX_SITEMAP_FETCHES + 1 }, (_, index) => "https://example.com/child-" + index + ".xml");
  const capped = new FakeFetcher();
  capped.gets.set(INDEX, { status: 200, body: encoder.encode(sitemapIndex(...children)) });
  for (const child of children) serveMap(capped, child, "https://example.com/page/");
  const cappedPages: URL[] = [];
  await streamSitemaps(capped, new URL("https://example.com/"), [INDEX], 5, new FakePolicy(), (url) => cappedPages.push(url));
  equal(capped.fetched("GET").length, MAX_SITEMAP_FETCHES);
  equal(cappedPages.length, MAX_SITEMAP_FETCHES - 1);
  assert(!capped.fetched("GET").includes(children[MAX_SITEMAP_FETCHES - 1]!));
});

Deno.test("seed_from_sitemaps filters pages and keeps their source sitemap", async () => {
  const fetcher = new FakeFetcher();
  fetcher.gets.set(INDEX, { status: 200, body: encoder.encode(sitemapIndex(CHILD_A, CHILD_B)) });
  serveMap(fetcher, CHILD_A, "https://example.com/a/");
  serveMap(fetcher, CHILD_B, "https://example.com/b/", "https://elsewhere.example/c/", "https://example.com/d.pdf");
  const entries = await seedFromSitemaps(fetcher, new URL("https://example.com/"), [INDEX], 5, new FakePolicy(), true);
  equal(entries.map((entry) => [entry.url.toString(), entry.sitemap]), [
    ["https://example.com/a/", CHILD_A], ["https://example.com/b/", CHILD_B],
  ]);
});

Deno.test("seed_from_sitemaps canonicalizes robots seeds and honors host variants", async () => {
  const policy = new FakePolicy();
  const rawSeed = "HTTPS://Example.COM/Index.xml#frag";
  const fetcher = new FakeFetcher();
  fetcher.gets.set("https://example.com/Index.xml", { status: 200, body: encoder.encode(urlset("https://example.com/a/")) });
  const entries = await seedFromSitemaps(fetcher, new URL("https://example.com/"), [rawSeed], 5, policy, true);
  equal(policy.canonicalizeCalls, [rawSeed, "https://example.com/Index.xml"]);
  equal(entries.map((entry) => entry.url.toString()), ["https://example.com/a/"]);
  equal(fetcher.fetched("GET"), ["https://example.com/Index.xml"]);
  for (const stripWww of [true, false]) {
    const current = new FakeFetcher();
    await seedFromSitemaps(current, new URL("https://example.com/"), [], 5, new FakePolicy(), stripWww);
    equal(current.fetched("HEAD").includes("https://www.example.com/sitemap.xml"), stripWww);
  }
});

Deno.test("seed_from_sitemaps returns no entries without in-scope pages", async () => {
  const fetcher = new FakeFetcher();
  serveMap(fetcher, INDEX, "https://elsewhere.example/a/");
  equal(await seedFromSitemaps(fetcher, new URL("https://example.com/"), [INDEX], 5, new FakePolicy(), true), []);
});

Deno.test("native sitemap fetch does not follow redirects and maps transport errors to null", async () => {
  let targetRequests = 0;
  const server = serve((request) => {
    if (new URL(request.url).pathname === "/target") targetRequests++;
    return new Response("redirect body", { status: 302, headers: { location: "/target" } });
  });
  try {
    const response = await nativeSitemapFetcher.fetch(server.origin + "/redirect");
    equal(response?.status, 302);
    equal(targetRequests, 0);
  } finally { await server.close(); }
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = listener.addr.transport === "tcp" ? listener.addr.port : 0;
  listener.close();
  equal(await nativeSitemapFetcher.fetch("http://127.0.0.1:" + port + "/sitemap.xml"), null);
});

Deno.test("native sitemap fetch rejects declared oversized response bodies", async () => {
  const server = serve(() => new Response(new ReadableStream<Uint8Array>({}), {
    headers: { "content-length": String(MAX_SITEMAP_BYTES + 1) },
  }));
  try { equal(await nativeSitemapFetcher.fetch(server.origin + "/sitemap.xml"), null); }
  finally { await server.close(); }
});
