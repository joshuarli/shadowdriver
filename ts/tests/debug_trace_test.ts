import { node_make_temp_dir, node_read_directory, node_read_file, node_read_text_file, node_remove } from "./support.ts";
import { BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions, Pool, RenderError, RenderPolicy, VisualStabilityMode } from "../mod.ts";
import { RenderTrace } from "../src/debug_trace.ts";
import { CdpPeer, assert, equal, rejects } from "./support.ts";

function options(peer: CdpPeer, traceDir: string): BrowserOptions {
  return new BrowserOptions(
    new BrowserCommonOptions({ settle: 0, scroll: false, load_deferred_before_frames: false }),
    new ChromiumBackendOptions({ control_url: peer.endpoint, debug_trace_dir: traceDir }),
  );
}

async function trace_file(directory: string): Promise<{ path: string; trace: Record<string, unknown> }> {
  const entries = [];
  for await (const entry of node_read_directory(directory)) if (entry.name.endsWith(".json")) entries.push(entry.name);
  assert(entries.length === 1);
  const path = `${directory}/${entries[0]}`;
  return { path, trace: JSON.parse(await node_read_text_file(path)) as Record<string, unknown> };
}

test("RenderTrace bounds events and records elapsed time and phase context", () => {
  const trace = new RenderTrace();
  trace.bindTarget("target", "session");
  trace.phase("navigation");
  for (let index = 0; index < 1005; index++) trace.record("event", "session", { index });
  const data = trace.toJSON("https://example.com/", "failed", {} as never, "policy");
  assert(Array.isArray(data.events) && data.events.length === 1000);
  const context = data.context as Record<string, unknown>;
  assert(context.phase === "navigation" && context.targetId === "target" && context.sessionId === "session");
  assert(typeof data.elapsedMs === "number" && data.elapsedMs >= 0);
});

test("RenderTrace records transient navigation retry details", () => {
  const trace = new RenderTrace();
  trace.retry(1, "chromium", "page did not reach a complete HTTP document after navigation");
  const events = trace.toJSON("https://example.com/", "", {} as never, "policy").events as Array<Record<string, unknown>>;
  equal(events, [{
    tsMs: events[0]?.tsMs,
    method: "transient_document_retry",
    attempt: 1,
    error: "chromium connection dead: page did not reach a complete HTTP document after navigation",
  }]);
});

test("failed render trace preserves CDP event data and browser context", async () => {
  const directory = await node_make_temp_dir({ prefix: "shadowdriver-ts-trace-events-" });
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      const session = command.sessionId;
      const url = String(command.params.url);
      peer.event(socket, "Network.requestWillBeSent", {
        requestId: "doc-1", loaderId: "loader-1", documentURL: url, timestamp: 1, wallTime: 1,
        request: { url, method: "GET", headers: {}, initialPriority: "High", referrerPolicy: "no-referrer" },
        initiator: { type: "other" }, redirectHasExtraInfo: false, type: "Document", frameId: "frame-1",
      }, session);
      peer.event(socket, "Network.responseReceived", {
        requestId: "doc-1", loaderId: "loader-1", timestamp: 2, type: "Document", hasExtraInfo: false, frameId: "frame-1",
        response: {
          url, status: 200, statusText: "OK", mimeType: "text/html", charset: "utf-8", headers: { "Content-Type": "text/html" },
          connectionReused: false, connectionId: 0, encodedDataLength: 10, securityState: "secure",
        },
      }, session);
      peer.event(socket, "Network.loadingFinished", { requestId: "asset-finished", timestamp: 2, encodedDataLength: 3 }, session);
      peer.event(socket, "Page.frameNavigated", {
        frame: {
          id: "frame-1", loaderId: "loader-1", url, domainAndRegistry: "example.com", securityOrigin: "https://example.com",
          mimeType: "text/html", secureContextType: "Secure", crossOriginIsolatedContextType: "NotIsolated", gatedAPIFeatures: [],
        },
        type: "Navigation",
      }, session);
      peer.event(socket, "Page.loadEventFired", { timestamp: 3 }, session);
      peer.event(socket, "Page.lifecycleEvent", { frameId: "frame-1", loaderId: "loader-1", name: "load", timestamp: 3 }, session);
      peer.event(socket, "Network.loadingFailed", { requestId: "doc-1", timestamp: 4, type: "Document", errorText: "net::ERR_FAILED" }, session);
      socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "navigation failed" } }));
      return;
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer, directory));
  try {
    await rejects(() => pool.render("https://example.com/"), (error) => error instanceof RenderError);
    const { trace } = await trace_file(directory);
    const context = trace.context as Record<string, unknown>;
    const events = trace.events as Array<Record<string, unknown>>;
    assert(context.phase === "navigation_started");
    assert(context.targetId === "target-1" && context.sessionId === "session-target-1");
    assert(context.lastFrameUrl === "https://example.com/" && context.loadEvents === 1 && context.rootDocumentSeen === true);
    assert(events.some((event) => event.method === "Network.requestWillBeSent" && event.requestId === "doc-1" && event.url === "https://example.com/"));
    assert(events.some((event) => event.method === "Network.responseReceived" && event.status === 200 && event.mimeType === "text/html"));
    assert(events.some((event) => event.method === "Network.loadingFinished" && event.requestId === "asset-finished"));
    assert(events.some((event) => event.method === "Network.loadingFailed" && event.errorText === "net::ERR_FAILED"));
    assert(events.some((event) => event.method === "Page.lifecycleEvent.load" && event.loaderId === "loader-1"));
    const frameNavigations = events.filter((event) => event.method === "Page.frameNavigated");
    equal(frameNavigations.length, 1);
    equal(frameNavigations[0]?.url, "https://example.com/");
    assert(events.every((event) => typeof event.tsMs === "number" && event.tsMs >= 0));
  } finally { await pool.terminate(); await peer.close(); await node_remove(directory, { recursive: true }); }
});

test("strict visual screenshots are persisted when a later capture step fails", async () => {
  const directory = await node_make_temp_dir({ prefix: "shadowdriver-ts-trace-screenshots-" });
  const screenshot = new Uint8Array(24);
  screenshot.set([137, 80, 78, 71, 13, 10, 26, 10]);
  screenshot.set([73, 72, 68, 82], 12);
  new DataView(screenshot.buffer).setUint32(16, 1);
  new DataView(screenshot.buffer).setUint32(20, 1);
  const encodedScreenshot = btoa(String.fromCharCode(...screenshot));
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.captureScreenshot") {
      peer.reply(command, socket, { data: encodedScreenshot });
      return;
    }
    if (command.method === "Runtime.evaluate" && String(command.params.expression).includes("__shadowdriverPageFingerprint")) {
      peer.reply(command, socket, { result: { type: "object" }, exceptionDetails: { exceptionId: 1, text: "fingerprint failed", lineNumber: 0, columnNumber: 0 } });
      return;
    }
    peer.respond(command, socket);
  });
  const pool = await Pool.create(options(peer, directory));
  const policy = new RenderPolicy({ settle: 0, scroll: false, visual_stability: VisualStabilityMode.STRICT_SCREENSHOT });
  try {
    await rejects(() => pool.render("https://example.com/", policy), (error) => error instanceof RenderError);
    assert((await node_read_file(`${directory}/screenshot-0.png`)).join(",") === screenshot.join(","));
    assert((await node_read_file(`${directory}/screenshot-1.png`)).join(",") === screenshot.join(","));
    const { trace } = await trace_file(directory);
    assert((trace.events as Array<Record<string, unknown>>).some((event) => event.method === "visual_stability_checked"));
  } finally { await pool.terminate(); await peer.close(); await node_remove(directory, { recursive: true }); }
});
