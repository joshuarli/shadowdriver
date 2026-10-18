import { Browser, BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, Pool, default_chromium_binary, kill, profile_process_commands } from "../../mod.ts";
import { browser_recovery_state } from "../../src/browser.ts";
import { CdpPeer, assert, equal } from "../support.ts";

function controlServer(endpoint: () => string): { url: string; close(): Promise<void> } {
  const server = Deno.serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, (request) => {
    if (new URL(request.url).pathname !== "/json/version") return new Response("not found", { status: 404 });
    return Response.json({ webSocketDebuggerUrl: endpoint() });
  });
  assert(server.addr.transport === "tcp");
  return { url: `http://127.0.0.1:${server.addr.port}`, close: () => server.shutdown() };
}

async function waitForProcessExit(profile: string, pid: number): Promise<void> {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    const commands = await profile_process_commands(profile);
    if (!commands.some((line) => Number(line.trim().split(/\s+/, 1)[0]) === pid)) return;
  }
  throw new Error(`Chromium process ${pid} remained alive after SIGKILL`);
}

async function profilePid(profile: string): Promise<number> {
  const record = JSON.parse(await Deno.readTextFile(`${profile}/.shadowdriver-session.json`)) as { pid?: unknown };
  assert(typeof record.pid === "number" && Number.isSafeInteger(record.pid) && record.pid > 0);
  return record.pid;
}

Deno.test("Browser saved-profile attachment does not own the launched process", async () => {
  const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-browser-ownership-" });
  const binary = await default_chromium_binary();
  let owner: Browser | undefined;
  let attached: Browser | undefined;
  try {
    owner = await Browser.connect({ binary, profile_dir: profile, persistent: true, fresh_browser: true, stealth: false });
    assert(browser_recovery_state(owner).owned);
    assert(!browser_recovery_state(owner).process_exited);
    attached = await Browser.connect({ binary, profile_dir: profile, persistent: true, fresh_browser: false, stealth: false });
    assert(!browser_recovery_state(attached).owned);
    assert(!browser_recovery_state(attached).process_exited);
  } finally {
    await attached?.close();
    await owner?.close(true);
    await Deno.remove(profile, { recursive: true });
  }
  assert(owner !== undefined && browser_recovery_state(owner).process_exited);
});

Deno.test("Pool reconnects a closed CDP socket to the same endpoint without advancing generation", async () => {
  const peer = new CdpPeer();
  const control = controlServer(() => peer.endpoint);
  let pool: Pool | undefined;
  try {
    pool = await Pool.create(new BrowserOptions(
      new BrowserCommonOptions({ workers: 1, settle: 0, scroll: false, load_deferred_before_frames: false }),
      new ChromiumBackendOptions({ control_url: control.url }),
    ));
    const first = await pool.render("https://example.com/");
    equal(first.browser_generation, 1);
    const commandCount = peer.commands.length;
    await peer.disconnect();

    const second = await pool.render("https://example.com/");
    equal(second.browser_generation, 1);
    assert(peer.commands.length > commandCount, "Pool did not send commands over a reconnected socket");
    equal((await pool.provenance()).generation, 1);
    assert(pool.provenance_for_generation(1) !== undefined);
  } finally {
    await pool?.terminate();
    await peer.close();
    await control.close();
  }
});

Deno.test("Pool advances generation when reconnecting to a changed CDP endpoint", async () => {
  const firstPeer = new CdpPeer();
  const replacementPeer = new CdpPeer();
  let endpoint = firstPeer.endpoint;
  const control = controlServer(() => endpoint);
  let pool: Pool | undefined;
  try {
    pool = await Pool.create(new BrowserOptions(
      new BrowserCommonOptions({ workers: 1, settle: 0, scroll: false, load_deferred_before_frames: false }),
      new ChromiumBackendOptions({ control_url: control.url }),
    ));
    const first = await pool.render("https://example.com/");
    equal(first.browser_generation, 1);
    const firstProvenance = pool.provenance_for_generation(1);
    assert(firstProvenance !== undefined);
    await firstPeer.disconnect();
    endpoint = replacementPeer.endpoint;

    const second = await pool.render("https://example.com/");
    equal(second.browser_generation, 2);
    const current = await pool.provenance();
    equal(current.generation, 2);
    equal(pool.provenance_for_generation(1), firstProvenance);
    equal(pool.provenance_for_generation(2), current);
    assert(replacementPeer.commands.length > 0, "Pool did not connect to the replacement endpoint");
  } finally {
    await pool?.terminate();
    await firstPeer.close();
    await replacementPeer.close();
    await control.close();
  }
});

Deno.test("Pool reattaches through a saved profile after a non-owned control socket fails", async () => {
  const firstPeer = new CdpPeer();
  const replacementPeer = new CdpPeer();
  const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-profile-recovery-" });
  let endpoint = firstPeer.endpoint;
  const directControl = controlServer(() => endpoint);
  const savedProfileControl = controlServer(() => replacementPeer.endpoint);
  let pool: Pool | undefined;
  try {
    pool = await Pool.create(new BrowserOptions(
      new BrowserCommonOptions({ workers: 1, settle: 0, scroll: false, load_deferred_before_frames: false }),
      new ChromiumBackendOptions({ control_url: directControl.url, profile_dir: profile }),
    ));
    const first = await pool.render("https://example.com/");
    equal(first.browser_generation, 1);

    await Deno.writeTextFile(`${profile}/.shadowdriver-session.json`, JSON.stringify({
      pid: Deno.pid,
      port: Number(new URL(savedProfileControl.url).port),
    }));
    await firstPeer.disconnect();
    endpoint = "ws://127.0.0.1:1/devtools/browser/disconnected";

    const second = await pool.render("https://example.com/");
    equal(second.browser_generation, 2);
    equal((await pool.provenance()).generation, 2);
    assert(replacementPeer.commands.length > 0, "Pool did not reattach to the browser saved for the profile");
  } finally {
    await pool?.terminate();
    await firstPeer.close();
    await replacementPeer.close();
    await directControl.close();
    await savedProfileControl.close();
    await Deno.remove(profile, { recursive: true });
  }
});

Deno.test("Pool replaces a dead owned Chromium and advances generation provenance", async () => {
  const profile = await Deno.makeTempDir({ prefix: "shadowdriver-ts-pool-recovery-" });
  const server = Deno.serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, () =>
    new Response("<html><head><title>recovered</title></head><body>recovered</body></html>", { headers: { "content-type": "text/html" } })
  );
  assert(server.addr.transport === "tcp");
  const origin = `http://127.0.0.1:${server.addr.port}`;
  let pool: Pool | undefined;
  try {
    pool = await Pool.create(new BrowserOptions(
      new BrowserCommonOptions({ workers: 1, settle: 0, render_timeout: 10, scroll: false, load_deferred_before_frames: false }),
      new ChromiumBackendOptions({ binary: await default_chromium_binary(), profile_dir: profile, fresh_browser: false, stealth: false }),
    ));
    const first = await pool.render(origin);
    equal(first.browser_generation, 1);
    const firstProvenance = pool.provenance_for_generation(first.browser_generation);
    assert(firstProvenance !== undefined);
    equal(firstProvenance.generation, 1);
    const firstPid = await profilePid(profile);

    Deno.kill(firstPid, "SIGKILL");
    await waitForProcessExit(profile, firstPid);

    const second = await pool.render(origin);
    equal(second.browser_generation, 2);
    const current = await pool.provenance();
    equal(current.generation, 2);
    equal(pool.provenance_for_generation(1), firstProvenance);
    equal(pool.provenance_for_generation(2), current);
    assert(await profilePid(profile) !== firstPid, "the saved profile PID did not advance to a replacement Chromium");
  } finally {
    await pool?.terminate();
    await server.shutdown();
    await kill(profile);
    await Deno.remove(profile, { recursive: true });
  }
});
