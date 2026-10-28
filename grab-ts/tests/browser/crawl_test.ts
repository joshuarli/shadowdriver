import { NodeCommand, node_make_temp_dir, node_read_file_info, node_read_text_file, node_remove } from "../support.ts";
import { DatabaseSync } from "node:sqlite";
import { default_chromium_binary } from "shadowdriver";
import { assert, equal, serve } from "../support.ts";

test("CLI mirrors a local site with robots, sitemap discovery, CSS dependencies and durable capture state", async () => {
  const requests: string[] = [];
  let origin = "";
  const server = await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    if (path === "/robots.txt") return new Response("User-agent: *\nDisallow: /blocked\n");
    if (path === "/sitemap.xml") return new Response(`<?xml version="1.0"?><?xml-stylesheet href="style.xsl"?><urlset><url><loc>${origin}/sitemap-only</loc></url><url><loc>${origin}/blocked</loc></url></urlset>`, { headers: { "content-type": "application/xml" } });
    if (path === "/site.css") return new Response('@import "nested.css";body{background-image:url(image.svg)}', { headers: { "content-type": "text/css" } });
    if (path === "/nested.css") return new Response("body{color:rgb(30,30,30)}", { headers: { "content-type": "text/css" } });
    if (path === "/image.svg") return new Response('<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="red"/></svg>', { headers: { "content-type": "image/svg+xml" } });
    if (["/", "/linked", "/sitemap-only"].includes(path)) return new Response('<html><head><title>local mirror</title><link rel="stylesheet" href="/site.css"></head><body><div class="fade-in" style="opacity:0">Reveal content</div><input id="live"><a href="/linked">linked</a><a href="/blocked">blocked</a><script>document.getElementById("live").value="live value"</script></body></html>', { headers: { "content-type": "text/html" } });
    return new Response("missing", { status: 404 });
  });
  origin = server.origin;
  const root = await node_make_temp_dir({ prefix: "grab-browser-" });
  try {
    const command = new NodeCommand(process.execPath, {
      cwd: new URL("../../", import.meta.url),
      args: ["dist/main.js", "--out", `${root}/mirror`, "--profile-root", `${root}/browser`, "--binary", await default_chromium_binary(), "--no-ublock", "--no-stealth", "--no-scroll", "--robots", "--settle", "0.05", "--render-timeout", "15", origin],
      stdout: "piped", stderr: "piped",
    });
    const result = await command.output();
    const output = new TextDecoder().decode(result.stdout) + new TextDecoder().decode(result.stderr);
    assert(result.success, output);
    const mirror = `${root}/mirror/${new URL(origin).hostname}`;
    const html = await node_read_text_file(`${mirror}/index.html`);
    assert(html.includes('value="live value"'), html);
    assert(!html.includes("<script"));
    assert(html.includes("data-grab-reveal-finalized"), html);
    assert(html.includes("data-grab-offline-policy"), html);
    assert(requests.includes("/robots.txt"));
    assert((await node_read_file_info(`${mirror}/sitemap-only/index.html`)).isFile);
    const db = new DatabaseSync(`${mirror}/_grab/state.db`, { readOnly: true });
    try {
      equal(db.prepare("SELECT COUNT(*) AS count FROM pages WHERE status='visited'").get()?.count, 3);
      equal(db.prepare("SELECT COUNT(*) AS count FROM assets WHERE status='done'").get()?.count, 3);
      equal(db.prepare("SELECT COUNT(*) AS count FROM pages WHERE url LIKE '%/blocked'").get()?.count, 0);
    } finally { db.close(); }
    assert(output.includes("integrity clean"), output);
  } finally { await server.close(); await node_remove(root, { recursive: true }); }
});
