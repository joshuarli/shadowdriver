import { node_make_temp_dir, node_mkdir, node_read_directory, node_read_text_file, node_remove, node_write_text_file } from "./support.ts";
import { BackendError, BrowserCommonOptions, BrowserError, BrowserOptions, ChromiumBackendOptions, HookFailurePolicy, HookPhase, NetworkAccessPolicy, Pool, ProtocolError, RenderError, RenderPolicy, ScriptHook, sha256HexSync } from "../mod.ts";
import { CdpPeer, assert, equal, rejects } from "./support.ts";
import { nodeProcess } from "../src/node_process.ts";
import type { WebSocket } from "ws";

const scratchDir = new URL("../../.work/tmp/", import.meta.url).pathname;

function options(peer: CdpPeer, workers = 1): BrowserOptions {
  return new BrowserOptions(new BrowserCommonOptions({ workers, settle: 0, scroll: false, load_deferred_before_frames: false }), new ChromiumBackendOptions({ control_url: peer.endpoint }));
}

test("Pool retries an incomplete document navigation with a fresh target", async () => {
  let navigations = 0;
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate" && ++navigations === 1) {
      const sessionId = command.sessionId;
      const url = String(command.params.url);
      peer.event(socket, "Network.requestWillBeSent", {
        requestId: "failed-document", loaderId: "failed-loader", documentURL: url, timestamp: 1, wallTime: 1,
        request: { url, method: "GET", headers: {}, initialPriority: "High", referrerPolicy: "no-referrer" },
        initiator: { type: "other" }, redirectHasExtraInfo: false, type: "Document", frameId: "main",
      }, sessionId);
      peer.event(socket, "Network.loadingFailed", {
        requestId: "failed-document", timestamp: 2, type: "Document", errorText: "net::ERR_CONNECTION_RESET",
      }, sessionId);
      peer.reply(command, socket, { frameId: "main" });
      return;
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  try {
    await pool.render("https://example.com/");
    const createdTargets = peer.commands.filter((command) => command.method === "Target.createTarget");
    const attachedTargets = peer.commands.filter((command) => command.method === "Target.attachToTarget");
    equal(navigations, 2);
    equal(createdTargets.length, 2);
    equal(attachedTargets.length, 2);
    assert(attachedTargets[0]?.params.targetId !== attachedTargets[1]?.params.targetId);
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool bounds incomplete document retries and records each retry", async () => {
  const directory = await node_make_temp_dir({ prefix: "shadowdriver-ts-navigation-retries-" });
  let navigations = 0;
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      const sessionId = command.sessionId;
      const requestId = `failed-document-${++navigations}`;
      const url = String(command.params.url);
      peer.event(socket, "Network.requestWillBeSent", {
        requestId, loaderId: `failed-loader-${navigations}`, documentURL: url, timestamp: 1, wallTime: 1,
        request: { url, method: "GET", headers: {}, initialPriority: "High", referrerPolicy: "no-referrer" },
        initiator: { type: "other" }, redirectHasExtraInfo: false, type: "Document", frameId: "main",
      }, sessionId);
      peer.event(socket, "Network.loadingFailed", { requestId, timestamp: 2, type: "Document", errorText: "net::ERR_CONNECTION_RESET" }, sessionId);
      peer.reply(command, socket, { frameId: "main" });
      return;
    }
    peer.respond(command, socket);
  });
  const config = new BrowserOptions(
    new BrowserCommonOptions({ workers: 1, settle: 0, scroll: false, load_deferred_before_frames: false }),
    new ChromiumBackendOptions({ control_url: peer.endpoint, debug_trace_dir: directory }),
  );
  const pool = await Pool.create(config);
  try {
    const failure = await rejects(() => pool.render("https://example.com/"), (error) => error instanceof RenderError);
    assert(failure instanceof RenderError);
    equal(failure.message, "chromium connection dead: page did not reach a complete HTTP document after navigation");
    equal(navigations, 3);
    equal(peer.commands.filter((command) => command.method === "Target.createTarget").length, 3);
    const traces = [];
    for await (const entry of node_read_directory(directory)) if (entry.name.endsWith(".json")) traces.push(entry.name);
    equal(traces.length, 1);
    const trace = JSON.parse(await node_read_text_file(`${directory}/${traces[0]}`)) as { events: Array<Record<string, unknown>> };
    const retries = trace.events.filter((event) => event.method === "transient_document_retry");
    equal(retries.map((event) => event.attempt), [1, 2]);
    assert(retries.every((event) => event.error === failure.message));
  } finally { await pool.terminate(); await peer.close(); await node_remove(directory, { recursive: true }); }
});

test("Pool retains hook diagnostics on a failed render", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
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

test("Pool waits for network idle after preload and final readiness", async () => {
  let preloadNextAt: number | undefined;
  let preloadFinishedAt: number | undefined;
  let finalReadinessFinishedAt: number | undefined;
  let commandAfterFinalReadinessAt: number | undefined;
  const finishing: Promise<void>[] = [];
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (finalReadinessFinishedAt !== undefined && commandAfterFinalReadinessAt === undefined) {
      commandAfterFinalReadinessAt = performance.now();
    }
    if (command.method === "Runtime.evaluate") {
      const expression = String(command.params.expression);
      if (expression.includes("const FETCH_TIMEOUT = 8000;")) {
        peer.event(socket, "Network.requestWillBeSent", {
          requestId: "preload-request", loaderId: "preload-loader", documentURL: "https://example.com/", timestamp: 1, wallTime: 1,
          request: { url: "https://example.com/preload.png", method: "GET", headers: {}, initialPriority: "High", referrerPolicy: "no-referrer" },
          initiator: { type: "other" }, redirectHasExtraInfo: false, type: "Image", frameId: "main",
        }, command.sessionId);
        peer.respond(command, socket);
        finishing.push(new Promise<void>((resolve) => setTimeout(() => {
          preloadFinishedAt = performance.now();
          peer.event(socket, "Network.loadingFinished", { requestId: "preload-request", timestamp: 2, encodedDataLength: 1 }, command.sessionId);
          resolve();
        }, 50)));
        return;
      }
      if (expression.includes("const readPublicationParam")) preloadNextAt = performance.now();
      if (expression.includes("const ownerHref = (sheet) =>")) {
        peer.event(socket, "Network.requestWillBeSent", {
          requestId: "readiness-request", loaderId: "readiness-loader", documentURL: "https://example.com/", timestamp: 3, wallTime: 3,
          request: { url: "https://example.com/readiness.png", method: "GET", headers: {}, initialPriority: "High", referrerPolicy: "no-referrer" },
          initiator: { type: "other" }, redirectHasExtraInfo: false, type: "Image", frameId: "main",
        }, command.sessionId);
        peer.respond(command, socket);
        finishing.push(new Promise<void>((resolve) => setTimeout(() => {
          finalReadinessFinishedAt = performance.now();
          peer.event(socket, "Network.loadingFinished", { requestId: "readiness-request", timestamp: 4, encodedDataLength: 1 }, command.sessionId);
          resolve();
        }, 50)));
        return;
      }
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  try {
    await pool.render("https://example.com/", new RenderPolicy({ settle: 0, scroll: false, collect_assets: false }));
    await Promise.all(finishing);
    assert(preloadFinishedAt !== undefined && preloadNextAt !== undefined);
    assert(preloadNextAt - preloadFinishedAt >= 180);
    assert(finalReadinessFinishedAt !== undefined && commandAfterFinalReadinessAt !== undefined);
    assert(commandAfterFinalReadinessAt - finalReadinessFinishedAt >= 180);
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool render_timeout bounds a hanging page operation and closes the tab", async () => {
  let navigation: Promise<void> | undefined;
  const peer = await CdpPeer.start((command, peer, socket) => {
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

test("Pool enforces allowed HTTP origins and blocked path prefixes before navigation", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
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
    network_access: new NetworkAccessPolicy(true, ["HTTPS://EXAMPLE.COM:443/"], ["/private"]),
  });
  try {
    const result = await pool.render("https://example.com/", policy);
    assert(peer.commands.findIndex((command) => command.method === "Fetch.enable") < peer.commands.findIndex((command) => command.method === "Page.navigate"));
    equal(peer.commands.filter((command) => command.method === "Fetch.continueRequest").map((command) => command.params.requestId), ["allowed"]);
    equal(peer.commands.filter((command) => command.method === "Fetch.failRequest").map((command) => command.params.requestId).sort(), ["foreign", "prefix"]);
    equal(result.diagnostics.network_observations.filter((observation) => observation.failure_reason === "network_access_policy").length, 2);
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool applies deferred frame loading policy to root and child auto-attach", async () => {
  for (const scenario of [
    { loadDeferredBeforeFrames: false, restricted: false, pause: false },
    { loadDeferredBeforeFrames: true, restricted: false, pause: true },
    { loadDeferredBeforeFrames: false, restricted: true, pause: true },
  ]) {
    const peer = await CdpPeer.start((command, peer, socket) => {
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

test("Pool terminate leaves an externally controlled browser running", async () => {
  const peer = await CdpPeer.start();
  const pool = await Pool.create(options(peer));
  try {
    await pool.terminate();
    assert(!peer.commands.some((command) => command.method === "Browser.close"), "external Chromium was terminated");
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool installs direct and file cookies before rendering", async () => {
  await node_mkdir(scratchDir, { recursive: true });
  const root = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-ts-cookies-" });
  const peer = await CdpPeer.start();
  const pool = await Pool.create(options(peer));
  const cookie = { name: "pool-probe", value: "1", url: "https://example.com/", path: "/" };
  try {
    await pool.set_cookies([cookie]);
    const cookieFile = `${root}/cookies.json`;
    await node_write_text_file(cookieFile, JSON.stringify({ cookies: [cookie] }));
    await pool.set_cookies_file(cookieFile);
    await pool.render("https://example.com/");

    const commands = peer.commands;
    const cookieCommands = commands.filter((command) => command.method === "Storage.setCookies");
    equal(cookieCommands.length, 2);
    assert(cookieCommands.every((command) => JSON.stringify(command.params.cookies).includes('"pool-probe"')));
    const lastCookie = commands.findLastIndex((command) => command.method === "Storage.setCookies");
    const navigation = commands.findIndex((command) => command.method === "Page.navigate");
    assert(lastCookie >= 0 && lastCookie < navigation, "cookies were not installed before navigation");
  } finally { await pool.terminate(); await peer.close(); await node_remove(root, { recursive: true }); }
});

test("Pool classifies a non-HTML document as non-transient", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      peer.event(socket, "Network.responseReceived", {
        requestId: "document",
        type: "Document",
        frameId: "main",
        loaderId: "loader",
        timestamp: 0,
        hasExtraInfo: false,
        response: {
          url: command.params.url ?? "",
          status: 200,
          statusText: "OK",
          mimeType: "application/json",
          charset: "utf-8",
          headers: { "content-type": "application/json" },
          connectionReused: false,
          connectionId: 0,
          encodedDataLength: 10,
          securityState: "secure",
        },
      }, command.sessionId);
      peer.reply(command, socket, { frameId: "main" });
      return;
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  try {
    const failure = await rejects(() => pool.render("https://example.com/data.json"), (error) => error instanceof RenderError);
    assert(failure instanceof RenderError);
    equal(failure.error.kind, "not_html");
    equal(failure.error.status, undefined);
    equal(failure.error.response, undefined);
    equal(failure.error.message, "application/json");
    equal(failure.message, "non-HTML: https://example.com/data.json (application/json)");
    assert(!failure.error.is_transient_render_error());
    assert(!failure.error.is_infrastructure());
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool force_terminate is synchronous and closes the render pool", async () => {
  const peer = await CdpPeer.start();
  const pool = await Pool.create(options(peer));
  try {
    equal(pool.force_terminate(), undefined);
    const failure = await rejects(() => pool.render("https://example.com/"), (error) => error instanceof RenderError);
    assert(failure instanceof RenderError);
    equal(failure.error.kind, "pool_closed");
    assert(!peer.commands.some((command) => command.method === "Browser.close"));
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool provenance exposes reference fields and lookup by generation", async () => {
  const peer = await CdpPeer.start();
  const pool = await Pool.create(options(peer));
  try {
    const result = await pool.render("https://example.com/");
    const provenance = await pool.provenance();
    equal(provenance.generation, result.browser_generation);
    assert(provenance.product.length > 0);
    assert(provenance.protocol_version.length > 0);
    assert(/^[0-9a-f]{64}$/.test(provenance.launch_policy_hash));
    assert(/^[0-9a-f]{64}$/.test(provenance.capture_build_hash));
    assert(Array.isArray(provenance.extensions));
    assert(Array.isArray(provenance.capture_components));
    assert(!("profile_dir" in provenance));
    assert(pool.provenance_for_generation(result.browser_generation) === provenance);
    equal(peer.commands.filter((command) => command.method === "Browser.getVersion").length, 1);
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool snapshots a render policy before the caller can mutate it", async () => {
  const peer = await CdpPeer.start();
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

test("Pool snapshots its common options at creation", async () => {
  const peer = await CdpPeer.start();
  const original = options(peer);
  const pool = await Pool.create(original);
  try {
    original.common.settle = 99;
    equal(pool.default_render_policy().settle, 0);
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool bounds response body collection by body_concurrency_per_tab", async () => {
  let active = 0;
  let highWater = 0;
  const peer = await CdpPeer.start((command, peer, socket) => {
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

test("Pool tracks duplicate URL loading outcomes by request", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      for (const requestId of ["completed", "failed"]) {
        peer.event(socket, "Network.responseReceived", {
          requestId, type: "Image", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
          response: { url: "https://example.com/duplicate.png", status: 200, statusText: "OK", mimeType: "image/png", charset: "", headers: {}, connectionReused: false, connectionId: 0, encodedDataLength: 1, securityState: "secure" },
        }, command.sessionId);
      }
      peer.event(socket, "Network.loadingFinished", { requestId: "completed", timestamp: 1, encodedDataLength: 1 }, command.sessionId);
      peer.event(socket, "Network.loadingFailed", { requestId: "failed", timestamp: 2, type: "Image", errorText: "net::ERR_ABORTED" }, command.sessionId);
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  try {
    const result = await pool.render("https://example.com/");
    const observations = result.diagnostics.network_observations.filter((item) => item.url === "https://example.com/duplicate.png");
    equal(observations.map((item) => [item.failed, item.failure_reason]), [[false, ""], [true, "net::ERR_ABORTED"]]);
  } finally { await pool.terminate(); await peer.close(); }
});

for (const scenario of [
  { name: "CDP retrieval failures", error: "response body retrieval failed" },
  { name: "Chromium discarded bodies", error: "Request content was evicted from inspector cache" },
  { name: "malformed body responses", result: { body: 3, base64Encoded: false } },
  { name: "base64 decoding failures", result: { body: "!invalid!", base64Encoded: true } },
] as const) {
  test(`Pool reports asset body omissions for ${scenario.name}`, async () => {
    const peer = await CdpPeer.start((command, peer, socket) => {
      if (command.method === "Page.navigate") {
        for (const requestId of ["omitted", "collected"]) {
          peer.event(socket, "Network.responseReceived", {
            requestId, type: "Image", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
            response: { url: "https://example.com/asset.png", status: 200, statusText: "OK", mimeType: "image/png", charset: "", headers: {}, connectionReused: false, connectionId: 0, encodedDataLength: 1, securityState: "secure" },
          }, command.sessionId);
          peer.event(socket, "Network.loadingFinished", { requestId, timestamp: 0, encodedDataLength: 1 }, command.sessionId);
        }
      }
      if (command.method === "Network.getResponseBody") {
        if (command.params.requestId === "collected") peer.reply(command, socket, { body: "YQ==", base64Encoded: true });
        else if ("error" in scenario) socket.send(JSON.stringify({ id: command.id, error: { code: -32000, message: scenario.error } }));
        else peer.reply(command, socket, scenario.result);
        return;
      }
      peer.respond(command, socket);
    });
    const pool = await Pool.create(options(peer));
    try {
      const result = await pool.render("https://example.com/");
      equal(result.collected_responses.length, 1);
      const [omitted, collected] = result.diagnostics.network_observations.filter((item) => item.resource_type === "Image");
      assert(omitted !== undefined && collected !== undefined);
      equal([omitted.failed, omitted.failure_reason, omitted.body_collected], [false, "", false]);
      assert("body_collection_error" in omitted);
      assert(typeof omitted.body_collection_error === "string" && omitted.body_collection_error.length > 0);
      if ("error" in scenario) equal(omitted.body_collection_error, scenario.error);
      equal([collected.failed, collected.body_collected], [false, true]);
      assert(!("body_collection_error" in collected));
      equal(result.readiness.network_failed_requests, 0);
    } finally { await pool.terminate(); await peer.close(); }
  });
}

test("Pool cancellation rejects pending and queued asset body reads", async () => {
  let started!: () => void;
  const reading = new Promise<void>((resolve) => { started = resolve; });
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      for (const requestId of ["pending", "queued"]) {
        peer.event(socket, "Network.responseReceived", {
          requestId, type: "Image", loaderId: "loader", timestamp: 0, hasExtraInfo: false,
          response: { url: `https://example.com/${requestId}.png`, status: 200, statusText: "OK", mimeType: "image/png", charset: "", headers: {}, connectionReused: false, connectionId: 0, encodedDataLength: 1, securityState: "secure" },
        }, command.sessionId);
        peer.event(socket, "Network.loadingFinished", { requestId, timestamp: 0, encodedDataLength: 1 }, command.sessionId);
      }
    }
    if (command.method === "Network.getResponseBody") { started(); return; }
    peer.respond(command, socket);
  });
  const config = options(peer);
  config.common.body_concurrency_per_tab = 1;
  const pool = await Pool.create(config);
  const rendering = rejects(() => pool.render("https://example.com/"), (error) => error instanceof RenderError && error.error.kind === "pool_closed");
  try {
    await reading;
    await pool.terminate();
    await rendering;
    equal(peer.commands.filter((command) => command.method === "Network.getResponseBody").length, 1);
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool retrieves a cross-session response body from the response's owning session", async () => {
  let childReady!: () => void;
  const ready = new Promise<void>((resolve) => { childReady = resolve; });
  const peer = await CdpPeer.start(async (command, peer, socket) => {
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

test("Pool classifies structured backend and browser-crash errors without dropping their cause", async () => {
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

test("Pool keeps page protocol errors that mention connections out of infrastructure failures", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.enable") {
      socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "page connection is unavailable" } }));
    } else peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer));
  try {
    const failure = await rejects(() => pool.render("https://example.com/"), (error) => error instanceof RenderError);
    assert(failure instanceof RenderError);
    equal(failure.error.kind, "protocol");
    assert(!failure.error.is_infrastructure());
    assert(failure.error.cause instanceof ProtocolError);
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool classifies a WebSocket close during creation as a dead connection", async () => {
  let versionRequested = false;
  const peer = await CdpPeer.start((command, _peer, socket) => {
    if (command.method === "Browser.getVersion") {
      versionRequested = true;
      socket.close();
    } else peer.respond(command, socket);
  });
  try {
    const failure = await rejects(() => Pool.create(options(peer)), (error) => error instanceof BrowserError);
    assert(failure instanceof BrowserError);
    assert(versionRequested);
    equal(failure.kind, "connection_dead");
    assert(failure.cause instanceof ProtocolError);
    assert(failure.cause.cause instanceof Event);
  } finally { await peer.close(); }
});

test("Pool maps an empty Chromium target id to the backend render category", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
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

test("Pool writes a Chromium debug trace when a render fails", async () => {
  const root = await node_make_temp_dir({ prefix: "shadowdriver-ts-debug-trace-" });
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate") socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "navigation failed" } }));
    else peer.respond(command, socket);
  });
  const config = options(peer);
  config.backend.debug_trace_dir = root;
  const pool = await Pool.create(config);
  try {
    await rejects(() => pool.render("https://example.com/"), (error) => error instanceof RenderError);
    const entries = [];
    for await (const entry of node_read_directory(root)) entries.push(entry.name);
    equal(entries.length, 1);
    const trace = JSON.parse(await node_read_text_file(`${root}/${entries[0]}`));
    equal(trace.backend, "chromium");
    equal(trace.url, "https://example.com/");
    equal(trace.error, "navigation failed");
  } finally { await pool.terminate(); await peer.close(); await node_remove(root, { recursive: true }); }
});

test("Pool waits for a trailing active response before returning collected assets", async () => {
  let finished: Promise<void> | undefined;
  const peer = await CdpPeer.start((command, peer, socket) => {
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

test("Pool surfaces terminal and transient HTTP statuses before capture hooks while allowing other HTML responses", async () => {
  for (const status of [403, 404, 429]) {
    const peer = await CdpPeer.start((command, peer, socket) => {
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
        const failure = await rejects(() => pool.render("https://example.com/", policy), (error) => error instanceof RenderError && error.error.status === status);
        assert(failure instanceof RenderError);
        equal(failure.message, `HTTP ${status}: https://example.com/`);
        assert(!peer.commands.some((command) => command.params.expression === '"capture-hook"'));
      }
    } finally { await pool.terminate(); await peer.close(); }
  }
});

test("Pool applies configured tab jitter within the render deadline", async () => {
  const peer = await CdpPeer.start();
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

test("Pool passes HTTP-only startup configuration to Chromium", async () => {
  const root = await node_make_temp_dir({ prefix: "shadowdriver-ts-launch-" });
  const spawn = nodeProcess.spawn_process;
  let args: readonly string[] = [];
  try {
    nodeProcess.spawn_process = async (binary, argv, stdio) => {
      if (binary === "ps") return spawn(binary, argv, stdio);
      args = argv;
      throw new Error("stop before launching");
    };
    const config = new BrowserOptions(new BrowserCommonOptions({ http_only: true }), new ChromiumBackendOptions({ binary: "chromium", profile_dir: root, fresh_browser: true }));
    await rejects(() => Pool.create(config), (error) => error instanceof Error);
    assert(args.some((value) => value.startsWith("--disable-features=") && value.includes("HttpsUpgrades")));
  } finally { nodeProcess.spawn_process = spawn; await node_remove(root, { recursive: true }); }
});

test("Pool statistics preserve an earlier snapshot when later renders finish", async () => {
  const peer = await CdpPeer.start();
  const pool = await Pool.create(options(peer));
  try {
    const before = await pool.chromium_live_stats();
    await pool.render("https://example.com/");
    equal(before.tab_startup.completed, 0);
    equal((await pool.chromium_live_stats()).tab_startup.completed, 1);
  } finally { await pool.terminate(); await peer.close(); }
});

test("Pool startup telemetry records queue, socket, and target stages", async () => {
  let releasePreparations!: () => void;
  let bothPreparationsStarted!: () => void;
  const preparationGate = new Promise<void>((resolve) => { releasePreparations = resolve; });
  const preparationsStarted = new Promise<void>((resolve) => { bothPreparationsStarted = resolve; });
  let preparationCount = 0;
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.enable" && preparationCount < 2) {
      preparationCount += 1;
      if (preparationCount === 2) bothPreparationsStarted();
      return preparationGate.then(() => peer.respond(command, socket));
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer, 2));
  try {
    const renders = Promise.all([
      pool.render("https://example.com/one"),
      pool.render("https://example.com/two"),
    ]);
    await preparationsStarted;
    releasePreparations();
    await renders;

    const snapshot = await pool.chromium_live_stats();
    const stats = snapshot.tab_startup;
    equal([stats.started, stats.completed, stats.failed], [2, 2, 0]);
    equal([stats.queue_wait_count, stats.target_create_count, stats.websocket_connect_count, stats.target_attach_count, stats.target_preparation_count], [2, 2, 2, 2, 2]);
    assert(stats.queue_wait_ns > 0 && stats.queue_wait_max_ns > 0);
    for (const [total, maximum] of [
      [stats.target_create_ns, stats.target_create_max_ns],
      [stats.websocket_connect_ns, stats.websocket_connect_max_ns],
      [stats.target_attach_ns, stats.target_attach_max_ns],
      [stats.target_preparation_ns, stats.target_preparation_max_ns],
    ] as const) assert(total > 0 && maximum > 0 && maximum <= total);
    equal([snapshot.cdp.connections_created, snapshot.cdp.tab_connections_created, snapshot.cdp.live_connections, snapshot.cdp.live_connections_high_water], [3, 2, 1, 3]);
  } finally { releasePreparations(); await pool.terminate(); await peer.close(); }
});

test("Pool limits tab startup independently and counts only startup attempts", async () => {
  const startupLimitName = "SHADOWDRIVER_TAB_STARTUP_CONCURRENCY";
  const previousStartupLimit = process.env[startupLimitName];
  delete process.env[startupLimitName];
  const blocked: Array<{ command: Parameters<CdpPeer["reply"]>[0]; socket: WebSocket }> = [];
  let releaseEightPreparations!: () => void;
  const eightPreparationsStarted = new Promise<void>((resolve) => { releaseEightPreparations = resolve; });
  let holdPreparation = true;
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.enable" && holdPreparation) {
      blocked.push({ command, socket });
      if (blocked.length === 8) releaseEightPreparations();
      return;
    }
    peer.respond(command, socket);
  });
  let pool: Pool | undefined;
  let renders: Promise<unknown> | undefined;
  let timeout: ReturnType<typeof setTimeout> | undefined;
  try {
    pool = await Pool.create(options(peer, 9));
    renders = Promise.all(Array.from({ length: 9 }, (_, index) => pool!.render(`https://example.com/${index}`)));
    await Promise.race([
      eightPreparationsStarted,
      new Promise<never>((_, reject) => { timeout = setTimeout(() => reject(new Error("eight tab startups did not reach preparation")), 5000); }),
    ]);
    if (timeout !== undefined) clearTimeout(timeout);
    const snapshot = await pool.chromium_live_stats();
    equal(snapshot.tab_startup.concurrency_limit, 8);
    equal([snapshot.tab_startup.started, snapshot.tab_startup.completed, snapshot.tab_startup.failed], [9, 0, 0]);
    equal([snapshot.tab_startup.in_flight, snapshot.tab_startup.in_flight_high_water], [9, 9]);
    equal(snapshot.tab_startup.target_create_count, 8);
    equal(peer.commands.filter((command) => command.method === "Target.createTarget").length, 8);

    holdPreparation = false;
    for (const { command, socket } of blocked) peer.respond(command, socket);
    await renders;
    const completed = await pool.chromium_live_stats();
    equal([completed.tab_startup.started, completed.tab_startup.completed, completed.tab_startup.failed], [9, 9, 0]);
    equal([completed.tab_startup.in_flight, completed.tab_startup.target_create_count], [0, 9]);
  } finally {
    holdPreparation = false;
    for (const { command, socket } of blocked) peer.respond(command, socket);
    await renders?.catch(() => undefined);
    await pool?.terminate();
    await peer.close();
    if (previousStartupLimit !== undefined) process.env[startupLimitName] = previousStartupLimit;
  }
});

test("Pool startup concurrency matches Rust override parsing and worker bounds", async () => {
  const name = "SHADOWDRIVER_TAB_STARTUP_CONCURRENCY";
  const previous = process.env[name];
  const peer = await CdpPeer.start();
  try {
    for (const [override, expected] of [["64", 9], ["0", 8], ["invalid", 8], ["18446744073709551616", 8]] as const) {
      process.env[name] = override;
      const pool = await Pool.create(options(peer, 9));
      try {
        equal((await pool.chromium_live_stats()).tab_startup.concurrency_limit, expected);
      } finally {
        await pool.terminate();
      }
    }
  } finally {
    await peer.close();
    if (previous === undefined) delete process.env[name];
    else process.env[name] = previous;
  }
});


test("attached pool never replaces an unreachable explicit browser", async () => {
  const { Browser, browser_recovery_state } = await import("../src/browser.ts");
  const connect = Browser.connect;
  let connects = 0;
  let attached: Awaited<ReturnType<typeof Browser.connect>> | undefined;
  Browser.connect = async (config) => {
    connects++;
    attached = await connect.call(Browser, config);
    Object.defineProperty(browser_recovery_state(attached), "reconnect", { value: async () => { throw new Error("endpoint unavailable"); } });
    return attached;
  };
  const peer = await CdpPeer.start();
  let pool: Pool | undefined;
  try {
    pool = await Pool.create(options(peer));
    await peer.disconnect();
    await rejects(() => pool!.render("https://example.com/"), (error) => error instanceof RenderError && error.error.kind === "browser_crashed");
    equal(connects, 1);
    assert(attached && !browser_recovery_state(attached).owned);
  } finally { Browser.connect = connect; await pool?.terminate(); await peer.close(); }
});
