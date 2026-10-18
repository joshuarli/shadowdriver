import { MAX_SITEMAP_BYTES, nativeSitemapFetcher, parseSitemapXml } from "../src/sitemap.ts";
import { equal, serve } from "./support.ts";

Deno.test("Sitemap parser accepts stylesheet instructions and namespace prefixes", () => {
  equal(parseSitemapXml('<?xml version="1.0"?><?xml-stylesheet type="text/xsl" href="style.xsl"?><sm:urlset xmlns:sm="urn:sitemap"><sm:url><sm:loc>https://example.com/a?a=1&amp;b=2</sm:loc></sm:url></sm:urlset>'), [["https://example.com/a?a=1&b=2"], []]);
});

Deno.test("Sitemap parser preserves complete entries before malformed XML and skips commented entries", () => {
  equal(parseSitemapXml('<urlset><!--<url><loc>https://example.com/comment</loc></url>--><url><loc>https://example.com/ok</loc></url><url><loc>&unknown;</loc></url></urlset>'), [["https://example.com/ok"], []]);
  equal(parseSitemapXml('<urlset><url><loc>https://example.com/ok</loc></url><url><loc>truncated'), [["https://example.com/ok"], []]);
});

Deno.test("Sitemap parser reads literal CDATA ampersands and both location kinds", () => {
  equal(parseSitemapXml('<root><sitemap><loc>https://example.com/index.xml</loc></sitemap><url><loc><![CDATA[https://example.com/a?a=1&b=2]]></loc></url></root>'), [["https://example.com/a?a=1&b=2"], ["https://example.com/index.xml"]]);
});

Deno.test("Sitemap parser never resolves external entity declarations", () => {
  equal(parseSitemapXml('<!DOCTYPE r [<!ENTITY xxe SYSTEM "file:///does-not-exist">]><urlset><url><loc>&xxe;</loc></url></urlset>'), null);
});

Deno.test("native sitemap fetch rejects a declared oversized body", async () => {
  const server = serve(() => new Response(new ReadableStream<Uint8Array>({}), {
    headers: { "content-length": String(MAX_SITEMAP_BYTES + 1) },
  }));
  try {
    equal(await nativeSitemapFetcher.fetch(`${server.origin}/sitemap.xml`), null);
  } finally { await server.close(); }
});
