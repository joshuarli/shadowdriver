import { node_listen } from "./support.ts";
import { nativeSitemapFetcher, probeSitemaps } from "../src/sitemap.ts";
import { equal, serve } from "./support.ts";

test("native sitemap fetch preserves status and bounded response bytes", async () => {
  let hostHeader: string | null = null;
  const server = await serve((request) => {
    hostHeader = request.headers.get("host");
    const path = new URL(request.url).pathname;
    if (path === "/unchanged") return new Response(null, { status: 304 });
    if (path === "/missing") return new Response("not found", { status: 404 });
    return new Response("sitemap bytes", { headers: { "content-type": "application/xml" } });
  });
  try {
    const body = await nativeSitemapFetcher.fetch(`${server.origin}/sitemap.xml`);
    const unchanged = await nativeSitemapFetcher.fetch(`${server.origin}/unchanged`);
    const missing = await nativeSitemapFetcher.fetch(`${server.origin}/missing`);
    equal(body === null ? null : [body.status, new TextDecoder().decode(body.body)], [200, "sitemap bytes"]);
    equal(unchanged === null ? null : [unchanged.status, [...unchanged.body]], [304, []]);
    equal(missing === null ? null : [missing.status, new TextDecoder().decode(missing.body)], [404, "not found"]);
    equal(hostHeader, new URL(server.origin).host);
  } finally {
    await server.close();
  }
});

test("native sitemap fetch drives probes with HEAD requests", async () => {
  const requests: Array<[string, string]> = [];
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push([request.method, path]);
    return request.method === "HEAD" && path === "/sitemap.xml"
      ? new Response(null, { status: 200 })
      : new Response(null, { status: 404 });
  });
  try {
    const origin = new URL(server.origin);
    const found = await probeSitemaps(nativeSitemapFetcher, origin.protocol.slice(0, -1), origin.hostname, Number(origin.port), 1, false);
    equal(found, [`${server.origin}/sitemap.xml`]);
    equal(requests.length, 7);
    if (!requests.every(([method]) => method === "HEAD")) throw new Error("sitemap probe sent a non-HEAD request");
  } finally {
    await server.close();
  }
});

test("native sitemap fetch does not replay response cookies", async () => {
  const cookies: Array<string | null> = [];
  const server = await serve((request) => {
    cookies.push(request.headers.get("cookie"));
    return new Response("ok", { headers: { "set-cookie": "sid=secret; Path=/" } });
  });
  try {
    await nativeSitemapFetcher.fetch(`${server.origin}/first`);
    await nativeSitemapFetcher.fetch(`${server.origin}/second`);
    equal(cookies, [null, null]);
  } finally {
    await server.close();
  }
});

test("sitemap probes ignore failed network requests", async () => {
  const listener = await node_listen({ hostname: "127.0.0.1", port: 0 });
  const port = listener.addr.port;
  listener.close();
  const found = await probeSitemaps(nativeSitemapFetcher, "http", "127.0.0.1", port, 1, false);
  equal(found, []);
});
