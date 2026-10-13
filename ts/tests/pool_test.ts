import { BackendError, BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, HookFailurePolicy, HookPhase, NetworkAccessPolicy, Pool, RenderError, RenderPolicy, ScriptHook, sha256HexSync } from "../mod.ts";
import { CdpPeer, assert, equal, rejects } from "./support.ts";

function options(peer: CdpPeer, workers = 1): BrowserOptions {
  return new BrowserOptions(new BrowserCommonOptions({ workers, settle: 0, scroll: false, load_deferred_before_frames: false }), new ChromiumBackendOptions({ control_url: peer.endpoint }));
}

Deno.test("Pool retains hook diagnostics on a failed render", async () => {
  const peer = new CdpPeer((command, peer, socket) => {
    if (command.method === "Runtime.evaluate" && String(command.params.expression).includes("throw new Error")) {
      peer.reply(command, socket, { result: { type: "object" }, exceptionDetails: { exceptionId: 1, text: "hook failure", lineNumber: 0, columnNumber: 0, exception: { type: "object", description: "hook failure" } } });
    } else peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  const hook = new ScriptHook("fail", HookPhase.BEFORE_CAPTURE, 'throw new Error("hook failure")', HookFailurePolicy.FAIL_RENDER);
  const policy = new RenderPolicy({ settle: 0, scroll: false, load_deferred_before_frames: false, hooks: [hook] });
  try {
    const error = await rejects(() => pool.render("https://example.com/", policy), (error) => error instanceof RenderError);
    assert(error instanceof RenderError);
    equal(error.diagnostics.hook_results.length, 1);
    equal(error.diagnostics.hook_results[0]?.source_hash, sha256HexSync(hook.source));
    equal(error.diagnostics.hook_results[0]?.outcome, "failed_render");
    assert(error.diagnostics.stage_timings.length > 0);
  } finally { await pool.terminate(); await peer.close(); }
});

Deno.test("Pool render_timeout bounds a hanging page operation and closes the tab", async () => {
  let navigation: Promise<void> | undefined;
  const peer = new CdpPeer((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      navigation = new Promise<void>((resolve) => setTimeout(resolve, 200)).then(() => peer.reply(command, socket, { frameId: "main" }));
      return navigation;
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  const policy = new RenderPolicy({ settle: 0, scroll: false, render_timeout: 0.05 });
  try {
    const error = await rejects(() => pool.render("https://example.com/", policy), (error) => error instanceof RenderError && error.error.kind === "timeout");
    assert(error instanceof RenderError);
    assert(peer.commands.some((command) => command.method === "Target.closeTarget"));
  } finally { await pool.terminate(); await navigation; await peer.close(); }
});

Deno.test("Pool enforces allowed HTTP origins and blocked path prefixes before navigation", async () => {
  const peer = new CdpPeer((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      for (const [requestId, url] of [["allowed", "https://example.com/image.svg"], ["prefix", "https://example.com/private/file"], ["foreign", "https://other.example/image.svg"]]) {
        peer.event(socket, "Fetch.requestPaused", {
          requestId: requestId!, frameId: "main", resourceType: "Image",
          request: { url: url!, method: "GET", headers: {}, initialPriority: "High", referrerPolicy: "no-referrer" },
        }, command.sessionId);
      }
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  const policy = new RenderPolicy({ settle: 0, scroll: false, load_deferred_before_frames: false,
    network_access: new NetworkAccessPolicy(true, ["https://example.com"], ["/private"]),
  });
  try {
    const result = await pool.render("https://example.com/", policy);
    assert(peer.commands.findIndex((command) => command.method === "Fetch.enable") < peer.commands.findIndex((command) => command.method === "Page.navigate"));
    equal(peer.commands.filter((command) => command.method === "Fetch.continueRequest").map((command) => command.params.requestId), ["allowed"]);
    equal(peer.commands.filter((command) => command.method === "Fetch.failRequest").map((command) => command.params.requestId).sort(), ["foreign", "prefix"]);
    equal(result.diagnostics.network_observations.filter((observation) => observation.failure_reason === "network_access_policy").length, 2);
  } finally { await pool.terminate(); await peer.close(); }
});

Deno.test("Pool applies deferred frame loading policy to root and child auto-attach", async () => {
  for (const scenario of [
    { loadDeferredBeforeFrames: false, restricted: false, pause: false },
    { loadDeferredBeforeFrames: true, restricted: false, pause: true },
    { loadDeferredBeforeFrames: false, restricted: true, pause: true },
  ]) {
    const peer = new CdpPeer((command, peer, socket) => {
      if (command.method === "Target.setAutoAttach" && command.sessionId === "session-target-1") {
        peer.reply(command, socket);
        peer.event(socket, "Target.attachedToTarget", {
          sessionId: "frame-session",
          targetInfo: { targetId: "frame-target", type: "iframe", title: "", url: "about:blank", attached: true, canAccessOpener: false },
          waitingForDebugger: command.params.waitForDebuggerOnStart === true,
        }, command.sessionId);
        return;
      }
      peer.respond(command, socket);
    });
    const pool = await Pool.create(options(peer));
    const policy = new RenderPolicy({
      settle: 0,
      scroll: false,
      load_deferred_before_frames: scenario.loadDeferredBeforeFrames,
      ...(scenario.restricted ? { network_access: new NetworkAccessPolicy(true, ["https://example.com"]) } : {}),
    });
    try {
      await pool.render("https://example.com/", policy);
      const attachCommands = peer.commands.filter((command) => command.method === "Target.setAutoAttach");
      equal(attachCommands.map((command) => command.params.waitForDebuggerOnStart), [scenario.pause, scenario.pause]);
      equal(peer.commands.filter((command) => command.method === "Runtime.runIfWaitingForDebugger").length, scenario.pause ? 1 : 0);
    } finally { await pool.terminate(); await peer.close(); }
  }
});

Deno.test("Pool terminate leaves an externally controlled browser running", async () => {
  const peer = new CdpPeer();
  const pool = await Pool.create(options(peer));
  try {
    await pool.terminate();
    assert(!peer.commands.some((command) => command.method === "Browser.close"), "external Chromium was terminated");
  } finally { await pool.terminate(); await peer.close(); }
});

Deno.test("Pool snapshots a render policy before the caller can mutate it", async () => {
  const peer = new CdpPeer();
  const pool = await Pool.create(options(peer));
  const policy = new RenderPolicy({ settle: 0, scroll: false });
  const hash = policy.stable_hash();
  try {
    const render = pool.render("https://example.com/", policy);
    policy.hooks.push(new ScriptHook("late", HookPhase.BEFORE_CAPTURE, '"changed"', HookFailurePolicy.CONTINUE));
    const result = await render;
    equal(result.diagnostics.render_policy_hash, hash);
    equal(result.diagnostics.hook_results, []);
  } finally { await pool.terminate(); await peer.close(); }
});

Deno.test("Pool snapshots its common options at creation", async () => {
  const peer = new CdpPeer();
  const original = options(peer);
  const pool = await Pool.create(original);
  try {
    original.common.settle = 99;
    equal(pool.default_render_policy().settle, 0);
  } finally { await pool.terminate(); await peer.close(); }
});

Deno.test("Pool bounds response body collection by body_concurrency_per_tab", async () => {
  let active = 0;
  let highWater = 0;
  const peer = new CdpPeer((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      for (let index = 0; index < 3; index++) {
        peer.event(socket, "Network.responseReceived", {
          requestId: `asset-${index}`, type: "Image", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
          response: { url: `https://example.com/${index}.png`, status: 200, statusText: "OK", mimeType: "image/png", charset: "", headers: {}, connectionReused: false, connectionId: 0, encodedDataLength: 1, securityState: "secure" },
        }, command.sessionId);
        peer.event(socket, "Network.loadingFinished", { requestId: `asset-${index}`, timestamp: 0, encodedDataLength: 1 }, command.sessionId);
      }
    }
    if (command.method === "Network.getResponseBody") {
      highWater = Math.max(highWater, ++active);
      return new Promise<void>((resolve) => setTimeout(() => { active--; peer.reply(command, socket, { body: "YQ==", base64Encoded: true }); resolve(); }, 40));
    }
    peer.respond(command, socket);
  });
  const config = options(peer);
  config.common.body_concurrency_per_tab = 1;
  const pool = await Pool.create(config);
  try {
    const result = await pool.render("https://example.com/");
    equal(highWater, 1);
    equal(result.collected_responses.length, 3);
  } finally { await pool.terminate(); await peer.close(); }
});

Deno.test("Pool retrieves a cross-session response body from the response's owning session", async () => {
  let childReady!: () => void;
  const ready = new Promise<void>((resolve) => { childReady = resolve; });
  const peer = new CdpPeer(async (command, peer, socket) => {
    if (command.method === "Target.setAutoAttach" && command.sessionId === "session-target-1") {
      peer.reply(command, socket);
      peer.event(socket, "Target.attachedToTarget", {
        sessionId: "frame-session",
        targetInfo: { targetId: "frame-target", type: "iframe", title: "", url: "about:blank", attached: true, canAccessOpener: false },
        waitingForDebugger: command.params.waitForDebuggerOnStart === true,
      }, command.sessionId);
      return;
    }
    if (command.method === "Runtime.runIfWaitingForDebugger" && command.sessionId === "frame-session") {
      childReady();
      peer.respond(command, socket);
      return;
    }
    if (command.method === "Target.setAutoAttach" && command.sessionId === "frame-session") {
      childReady();
      peer.respond(command, socket);
      return;
    }
    if (command.method === "Page.navigate") {
      peer.event(socket, "Network.responseReceived", {
        requestId: "document", type: "Document", frameId: "main", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
        response: { url: "https://example.com/", status: 200, statusText: "OK", mimeType: "text/html", charset: "utf-8", headers: { "Content-Type": "text/html" }, connectionReused: false, connectionId: 0, encodedDataLength: 1, securityState: "secure" },
      }, command.sessionId);
      peer.event(socket, "Network.requestWillBeSent", {
        requestId: "asset", loaderId: "loader", redirectHasExtraInfo: false, documentURL: "https://example.com/", timestamp: 0, wallTime: 0,
        request: { url: "https://example.com/asset.png", method: "GET", headers: {}, initialPriority: "High", referrerPolicy: "no-referrer" }, initiator: { type: "parser" }, type: "Image",
      }, command.sessionId);
      peer.event(socket, "Network.responseReceived", {
        requestId: "asset", type: "Image", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
        response: { url: "https://example.com/asset.png", status: 200, statusText: "OK", mimeType: "image/png", charset: "", headers: {}, connectionReused: false, connectionId: 0, encodedDataLength: 1, securityState: "secure" },
      }, command.sessionId);
      await ready;
      peer.event(socket, "Network.loadingFinished", { requestId: "asset", timestamp: 0, encodedDataLength: 1 }, "frame-session");
      peer.event(socket, "Network.loadingFinished", { requestId: "document", timestamp: 0, encodedDataLength: 1 }, command.sessionId);
      peer.reply(command, socket, { frameId: "main" });
      return;
    }
    if (command.method === "Network.getResponseBody") {
      if (command.sessionId !== "session-target-1") {
        socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "body belongs to the root session" } }));
        return;
      }
      peer.reply(command, socket, { body: "YQ==", base64Encoded: true });
      return;
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  try {
    const result = await pool.render("https://example.com/");
    equal(result.collected_responses.map((response) => response.url), ["https://example.com/asset.png"]);
    equal(new TextDecoder().decode(result.collected_responses[0]?.body), "a");
    equal(peer.commands.filter((command) => command.method === "Network.getResponseBody").map((command) => command.sessionId), ["session-target-1"]);
  } finally { await pool.terminate(); await peer.close(); }
});

Deno.test("Pool classifies structured backend and browser-crash errors without dropping their cause", async () => {
  const { ensureBrowserError } = await import("../src/cdp.ts");
  const { BrowserCrashedError } = await import("../mod.ts");
  const backend = new BackendError("backend connection closed during target setup");
  const backendError = ensureBrowserError(backend, "https://example.com/");
  equal(backendError.kind, "backend");
  assert(backendError.is_infrastructure());
  assert(backendError.cause === backend);

  const crashed = new BrowserCrashedError("Chromium WebSocket connection dropped during startup");
  const crashedError = ensureBrowserError(crashed, "https://example.com/");
  equal(crashedError.kind, "browser_crashed");
  assert(crashedError.is_infrastructure());
  assert(crashedError.cause === crashed);
});

Deno.test("Pool maps an empty Chromium target id to the backend render category", async () => {
  const peer = new CdpPeer((command, peer, socket) => {
    if (command.method === "Target.createTarget") peer.reply(command, socket, { targetId: "" });
    else peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  try {
    const error = await rejects(() => pool.render("https://example.com/"), (error) => error instanceof RenderError);
    assert(error instanceof RenderError);
    equal(error.error.kind, "backend");
    assert(error.error.is_infrastructure());
    assert(error.error.cause instanceof BackendError);
  } finally { await pool.terminate(); await peer.close(); }
});

Deno.test("Pool rejects unsupported debug traces before opening a browser", async () => {
  const peer = new CdpPeer();
  const config = options(peer);
  config.backend.debug_trace_dir = "/tmp/trace";
  try {
    await rejects(() => Pool.create(config), (error) => error instanceof Error && error.message.includes("debug_trace_dir"));
    equal(peer.commands.length, 0);
  } finally { await peer.close(); }
});

Deno.test("Pool waits for a trailing active response before returning collected assets", async () => {
  let finished: Promise<void> | undefined;
  const peer = new CdpPeer((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      peer.event(socket, "Network.requestWillBeSent", {
        requestId: "trailing", loaderId: "loader", redirectHasExtraInfo: false, documentURL: "https://example.com/", timestamp: 0, wallTime: 0,
        request: { url: "https://example.com/late.png", method: "GET", headers: {}, initialPriority: "High", referrerPolicy: "no-referrer" }, initiator: { type: "parser" }, type: "Image",
      }, command.sessionId);
      peer.event(socket, "Network.responseReceived", {
        requestId: "trailing", type: "Image", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
        response: { url: "https://example.com/late.png", status: 200, statusText: "OK", mimeType: "image/png", charset: "", headers: {}, connectionReused: false, connectionId: 0, encodedDataLength: 1, securityState: "secure" },
      }, command.sessionId);
      finished = new Promise<void>((resolve) => setTimeout(() => {
        peer.event(socket, "Network.loadingFinished", { requestId: "trailing", timestamp: 0, encodedDataLength: 1 }, command.sessionId);
        resolve();
      }, 60));
    }
    if (command.method === "Network.getResponseBody") { peer.reply(command, socket, { body: "YQ==", base64Encoded: true }); return; }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  try {
    const result = await pool.render("https://example.com/");
    equal(result.collected_responses.map((response) => response.url), ["https://example.com/late.png"]);
  } finally { await finished; await pool.terminate(); await peer.close(); }
});

Deno.test("Pool surfaces terminal and transient HTTP statuses before capture hooks while allowing other HTML responses", async () => {
  for (const status of [403, 404, 429]) {
    const peer = new CdpPeer((command, peer, socket) => {
      if (command.method === "Page.navigate") {
        peer.event(socket, "Network.responseReceived", {
          requestId: "document", type: "Document", frameId: "main", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
          response: { url: "https://example.com/", status, statusText: "status", mimeType: "text/html", charset: "utf-8", headers: { "Content-Type": "text/html" }, connectionReused: false, connectionId: 0, encodedDataLength: 1, securityState: "secure" },
        }, command.sessionId);
        peer.reply(command, socket, { frameId: "main" });
        return;
      }
      peer.respond(command, socket);
    });
    const pool = await Pool.create(options(peer));
    try {
      const policy = new RenderPolicy({ settle: 0, scroll: false, collect_assets: false, hooks: [new ScriptHook("capture", HookPhase.BEFORE_CAPTURE, '"capture-hook"', HookFailurePolicy.CONTINUE)] });
      if (status === 403) equal((await pool.render("https://example.com/", policy)).document_metadata.status, status);
      else {
        await rejects(() => pool.render("https://example.com/", policy), (error) => error instanceof RenderError && error.error.status === status);
        assert(!peer.commands.some((command) => command.params.expression === '"capture-hook"'));
      }
    } finally { await pool.terminate(); await peer.close(); }
  }
});

Deno.test("Pool applies configured tab jitter within the render deadline", async () => {
  const peer = new CdpPeer();
  const config = options(peer);
  config.common.tab_jitter = 0.05;
  const pool = await Pool.create(config);
  const random = Math.random;
  let rendering: Promise<unknown> | undefined;
  try {
    Math.random = () => 1;
    rendering = pool.render("https://example.com/");
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert(!peer.commands.some((command) => command.method === "Target.createTarget"));
    await rendering;
  } finally { Math.random = random; await rendering; await pool.terminate(); await peer.close(); }
});

Deno.test("Pool passes HTTP-only startup configuration to Chromium", async () => {
  const root = await Deno.makeTempDir({ prefix: "shadowdriver-ts-launch-" });
  const command = Deno.Command;
  let args: readonly string[] = [];
  try {
    Deno.Command = class {
      constructor(_binary: string, options: Deno.CommandOptions) { args = options.args ?? []; }
      spawn() { throw new Error("stop before launching"); }
    } as unknown as typeof Deno.Command;
    const config = new BrowserOptions(new BrowserCommonOptions({ http_only: true }), new ChromiumBackendOptions({ binary: "chromium", profile_dir: root, fresh_browser: true }));
    await rejects(() => Pool.create(config), (error) => error instanceof Error);
    assert(args.some((value) => value.startsWith("--disable-features=") && value.includes("HttpsUpgrades")));
  } finally { Deno.Command = command; await Deno.remove(root, { recursive: true }); }
});

Deno.test("Pool statistics preserve an earlier snapshot when later renders finish", async () => {
  const peer = new CdpPeer();
  const pool = await Pool.create(options(peer));
  try {
    const before = await pool.chromium_live_stats();
    await pool.render("https://example.com/");
    equal(before.tab_startup.completed, 0);
    equal((await pool.chromium_live_stats()).tab_startup.completed, 1);
  } finally { await pool.terminate(); await peer.close(); }
});
