import { Browser, BrowserCommonOptions, BrowserIdentityMode, BrowserOptions, ChromiumBackendOptions, NetworkAccessPolicy, Pool, RenderError, VisualStabilityMode, default_chromium_binary } from "../../mod.ts";
import { assert, equal, rejects, tempProfileDirectory } from "../support.ts";

async function withPool(run: (pool: Pool) => Promise<void>): Promise<void> {
  const root = await tempProfileDirectory("shadowdriver-ts-browser-");
  const pool = await Pool.create(new BrowserOptions(
    new BrowserCommonOptions({ workers: 2, settle: 0.05, render_timeout: 10, scroll: false }),
    new ChromiumBackendOptions({ binary: await default_chromium_binary(), profile_dir: root, fresh_browser: true, stealth: false }),
  ));
  try { await run(pool); }
  finally { await pool.terminate(); await Deno.remove(root, { recursive: true }); }
}

function serve(handler: (request: Request) => Response): { origin: string; close(): Promise<void> } {
  const server = Deno.serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, handler);
  assert(server.addr.transport === "tcp");
  return { origin: `http://127.0.0.1:${server.addr.port}`, close: () => server.shutdown() };
}

Deno.test("BrowserNative keeps Chromium identity and capture setup on the staged candidate", async () => {
  const override = Deno.env.get("SHADOWDRIVER_CHROMIUM_BINARY");
  assert(override !== undefined && override !== "", "SHADOWDRIVER_CHROMIUM_BINARY must point to the staged candidate");
  assert(override.includes("/.work/") && !override.startsWith("/Applications/"), "browser smoke must use the local staged candidate");
  const binary = await default_chromium_binary();
  equal(binary, override);
  const profile = await tempProfileDirectory("shadowdriver-ts-browser-native-");
  let requestUserAgent: string | null = null;
  const server = serve((request) => {
    requestUserAgent = request.headers.get("user-agent");
    return new Response(`<html><head><script>document.title = JSON.stringify({ userAgent: navigator.userAgent, webdriver: navigator.webdriver, documentStart: window.__shadowdriverHook });</script></head><body>native identity</body></html>`, { headers: { "content-type": "text/html" } });
  });
  let pool: Pool | undefined;
  try {
    pool = await Pool.create(new BrowserOptions(
      new BrowserCommonOptions({
        identity_mode: BrowserIdentityMode.BROWSER_NATIVE,
        workers: 1,
        settle: 0.05,
        render_timeout: 10,
        scroll: false,
        visual_stability: VisualStabilityMode.STRICT_SCREENSHOT,
        locale: "fr-FR",
        timezone_id: "Pacific/Kiritimati",
        http_only: true,
        document_start_hooks: ["window.__shadowdriverHook = 'document-start';"],
      }),
      new ChromiumBackendOptions({
        binary,
        profile_dir: profile,
        fresh_browser: true,
        stealth: true,
        user_agent: "shadowdriver-emulated-agent/1.0",
      }),
    ));
    const result = await pool.render(server.origin);
    const identity = JSON.parse(result.title) as { userAgent: string; webdriver: boolean; documentStart: string };
    equal(identity.userAgent, requestUserAgent);
    assert(identity.userAgent !== "shadowdriver-emulated-agent/1.0");
    assert(typeof identity.webdriver === "boolean");
    equal(identity.documentStart, "document-start");
    equal(result.readiness.visual_layout_width, 1920);
    const provenance = await pool.provenance();
    equal(provenance.identity_mode, BrowserIdentityMode.BROWSER_NATIVE);
    equal(provenance.locale, undefined);
    equal(provenance.timezone, undefined);
    equal(provenance.user_agent, identity.userAgent);
  } finally {
    await pool?.terminate();
    await server.close();
    await Deno.remove(profile, { recursive: true });
  }
});

Deno.test("capture preserves form values, shadow DOM and canvas artifacts with measured readiness", async () => {
  const server = serve(() => new Response(`<html><head><title>capture</title></head><body>
    <div id="shadow"></div><input id="value"><canvas width="4" height="4"></canvas>
    <script>
      const child = document.createElement('span'); child.dataset.fromShadow = ''; child.textContent = 'shadow content';
      document.getElementById('shadow').attachShadow({mode:'open'}).append(child);
      document.getElementById('value').value = 'typed value';
      document.querySelector('canvas').getContext('2d').fillRect(0,0,4,4);
      new MutationObserver(()=>{}).observe(document.body,{attributes:true});
      addEventListener('DOMContentLoaded',()=>setTimeout(()=>document.body.dataset.mutated='yes',20));
    </script></body></html>`, { headers: { "content-type": "text/html" } }));
  try {
    await withPool(async (pool) => {
      const result = await pool.render(server.origin);
      assert(result.html.includes('value="typed value"'), "live form value was lost");
      assert(result.html.includes('<span data-from-shadow="">shadow content</span>'), "shadow DOM was lost");
      assert(result.html.includes('data-grab-canvas="0"'), "canvas artifact was not indexed in the document");
      equal(result.canvas_data_uris.length, 1);
      assert(result.readiness.dom_mutations > 0 && result.readiness.stable_frames >= 3, `readiness: mutations=${result.readiness.dom_mutations}, frames=${result.readiness.stable_frames}, termination=${result.readiness.termination}`);
    });
  } finally { await server.close(); }
});

Deno.test("capture strict visual stability records two screenshots and their measured dimensions", async () => {
  const server = serve(() => new Response("<html><head><title>stable</title></head><body>Stable visual content.</body></html>", { headers: { "content-type": "text/html" } }));
  try {
    await withPool(async (pool) => {
      const policy = pool.default_render_policy();
      policy.visual_stability = VisualStabilityMode.STRICT_SCREENSHOT;
      const result = await pool.render(server.origin, policy);
      equal(result.readiness.visual_capture_count, 2);
      equal(result.readiness.visual_hashes.length, 2);
      assert(result.readiness.visual_stable && result.readiness.visual_layout_stable);
      assert(result.readiness.visual_width > 0 && result.readiness.visual_height > 0);
    });
  } finally { await server.close(); }
});

Deno.test("capture takes redirect status and headers from the final main document", async () => {
  const server = serve((request) => new URL(request.url).pathname === "/start"
    ? new Response(null, { status: 302, headers: { location: "/gone" } })
    : new Response("<html><head><title>gone</title></head><body>gone</body></html>", { status: 404, headers: { "content-type": "text/html", "x-final-document": "yes" } }));
  try {
    await withPool(async (pool) => {
      const error = await rejects(() => pool.render(`${server.origin}/start`), (error) => error instanceof RenderError && error.error.status === 404);
      assert(error instanceof RenderError);
      equal(error.error.response?.header("x-final-document"), "yes");
    });
  } finally { await server.close(); }
});

Deno.test("capture enforces HTTP network policy in the page, workers and cross-site iframe", async () => {
  let blockedRequests = 0;
  const blocked = serve(() => { blockedRequests++; return new Response("blocked"); });
  let privateRequests = 0;
  let rootOrigin = "";
  const server = serve((request) => {
    const path = new URL(request.url).pathname;
    if (path === "/worker.js") return new Response(`fetch('${blocked.origin}/worker').catch(() => null).then(() => postMessage('done'));`, { headers: { "content-type": "application/javascript" } });
    if (path === "/service-worker.js") return new Response(`oninstall=()=>self.skipWaiting();onactivate=e=>e.waitUntil(clients.claim());onmessage=e=>e.waitUntil(fetch('${blocked.origin}/service-worker').catch(()=>null).then(()=>e.ports[0].postMessage('done')));`,{headers:{"content-type":"application/javascript"}});
    if (path === "/private/image.svg") { privateRequests++; return new Response("<svg/>"); }
    if (path === "/frame") return new Response(`<html><body>child<script>fetch('${blocked.origin}/iframe').catch(() => null).then(() => parent.postMessage('done','*'));</script></body></html>`, { headers: { "content-type": "text/html" } });
    return new Response(`<html><head><title>network policy</title></head><body>
      <img src="${blocked.origin}/image.svg"><img src="/private/image.svg"><iframe src="${rootOrigin.replace("127.0.0.1", "localhost")}/frame"></iframe>
      <script>const w=new Worker('/worker.js');w.onmessage=()=>document.body.dataset.worker='done';onmessage=()=>document.body.dataset.frame='done';navigator.serviceWorker.register('/service-worker.js').then(()=>navigator.serviceWorker.ready).then(registration=>{const channel=new MessageChannel();channel.port1.onmessage=()=>document.body.dataset.serviceWorker='done';registration.active.postMessage('start',[channel.port2]);});</script>
      </body></html>`, { headers: { "content-type": "text/html" } });
  });
  rootOrigin = server.origin;
  try {
    await withPool(async (pool) => {
      const policy = pool.default_render_policy();
      policy.network_access = new NetworkAccessPolicy(true, [server.origin, server.origin.replace("127.0.0.1", "localhost")], ["/private"]);
      const result = await pool.render(server.origin, policy);
      equal(blockedRequests, 0);
      equal(privateRequests, 0);
      assert(result.html.includes('data-worker="done"'), "worker did not reach its request");
      assert(result.html.includes('data-frame="done"'), "iframe did not reach its request");
      assert(result.html.includes('data-service-worker="done"'), "service worker did not reach its request");
      assert(result.diagnostics.network_observations.filter((entry) => entry.failure_reason === "network_access_policy").length >= 4);
    });
  } finally { await server.close(); await blocked.close(); }
});

Deno.test("Browser removes its temporary profile after termination and fetch_bytes rejects HTTP failures", async () => {
  const server = serve((request) => new Response("missing", { status: new URL(request.url).pathname === "/gone" ? 404 : 200 }));
  const browser = await Browser.connect({ binary: await default_chromium_binary(), persistent: false, stealth: false });
  try {
    const tab = await browser.new_tab();
    await tab.navigate(server.origin);
    equal(new TextDecoder().decode(await tab.fetch_bytes(server.origin)), "missing");
    await rejects(() => tab.fetch_bytes(`${server.origin}/gone`), (error) => error instanceof Error && error.message.includes("404"));
    await browser.close(true);
    await rejects(() => Deno.stat(browser.profile_dir), (error) => error instanceof Deno.errors.NotFound);
  } finally { await browser.close(true); await server.close(); }
});
