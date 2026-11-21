import { node_is_error, node_make_temp_dir, node_mkdir, node_read_file_info, node_read_text_file, node_remove, node_write_text_file } from "./support.ts";
import { BackendError, Browser, BrowserCrashedError, BrowserError, BrowserIdentityMode, BrowserInstrumentation, NativeCompatibilityMode, ChromiumStartupEnvironment, ProtocolError, browser_session, chromium_startup_environment, ensure_browser } from "../mod.ts";
import { POOL_STEALTH } from "../src/browser_scripts.generated.ts";
import { bctlUnsupportedOptions, rejectBctlFileUrl, wait_browser_window_exit_with_processes } from "../src/browser.ts";
import { browser_recovery_state } from "../src/browser.ts";
import { CdpPeer, assert, equal, rejects } from "./support.ts";
import * as publicApi from "../mod.ts";

const scratchDir = new URL("../../.work/tmp/", import.meta.url).pathname;

async function identityTargetCommands(identity_mode: BrowserIdentityMode, instrumentation = BrowserInstrumentation.INSTRUMENTED_CAPTURE as BrowserInstrumentation) {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Target.setAutoAttach" && command.sessionId === "session-target-1") {
      peer.event(socket, "Target.attachedToTarget", {
        sessionId: "child-session",
        targetInfo: { targetId: "child-target", type: "iframe", title: "", url: "https://child.example/", attached: true, canAccessOpener: false },
        waitingForDebugger: false,
      }, command.sessionId);
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({
    control_url: peer.endpoint,
    identity_mode,
    instrumentation,
    stealth: true,
    user_agent: "legacy-agent",
    locale: "fr-FR",
    timezone_id: "Europe/Paris",
  });
  try {
    const tab = await browser.new_tab("window.callerPreload = true;", true);
    await tab._trackChildren({ pauseOnStart: false, configure: async () => {} });
    await tab._childrenReady();
    return { commands: [...peer.commands], provenance: await browser.provenance() };
  } finally { await browser.close(); await peer.close(); }
}

test("BrowserNative skips identity and stealth overrides on page and attached child targets", async () => {
  const { commands, provenance } = await identityTargetCommands(BrowserIdentityMode.BROWSER_NATIVE);
  const identityMethods = new Set([
    "Network.setUserAgentOverride",
    "Emulation.setLocaleOverride",
    "Emulation.setTimezoneOverride",
  ]);
  assert(!commands.some((command) => identityMethods.has(command.method)), "browser-native identity was overridden");
  assert(!commands.some((command) => command.method === "Page.addScriptToEvaluateOnNewDocument" && command.params["source"] === POOL_STEALTH), "stealth script was installed");
  assert(commands.some((command) => command.method === "Emulation.setDeviceMetricsOverride"), "capture viewport was removed");
  assert(commands.some((command) => command.method === "Page.addScriptToEvaluateOnNewDocument" && command.params["source"] !== POOL_STEALTH), "document-start capture script was removed");
  assert(commands.some((command) => command.sessionId === "child-session" && command.method === "Network.enable"), "attached child was not prepared");
  equal(provenance.identity_mode, BrowserIdentityMode.BROWSER_NATIVE);
  equal(provenance.locale, undefined);
  equal(provenance.timezone, undefined);
});

test("passive automation installs only explicit caller scripts on main and child targets", async () => {
  const {commands,provenance} = await identityTargetCommands(BrowserIdentityMode.BROWSER_NATIVE,BrowserInstrumentation.PASSIVE);
  const scripts = commands.filter(command=>command.method === "Page.addScriptToEvaluateOnNewDocument");
  equal(scripts.length,1);
  equal(scripts[0]!.params.source,"window.callerPreload = true;");
  equal(provenance.instrumentation,BrowserInstrumentation.PASSIVE);
  equal(provenance.capture_components,[]);
  equal(provenance.launch_policy_verified,false);
});

test("paused service worker releases startup after queuing runtime, network and identity setup", async () => {
  const pending:Array<{command:Parameters<CdpPeer["respond"]>[0];socket:Parameters<CdpPeer["respond"]>[1]}>=[];
  let attached=false;
  const peer=await CdpPeer.start((command,peer,socket)=>{
    if(command.sessionId==="paused-worker"&&["Runtime.enable","Network.enable","Network.setUserAgentOverride"].includes(command.method)){
      pending.push({command,socket});return;
    }
    if(command.sessionId==="paused-worker"&&command.method==="Runtime.runIfWaitingForDebugger"){
      for(const queued of pending.splice(0))peer.respond(queued.command,queued.socket);
    }
    if(!attached&&command.method==="Target.setAutoAttach"&&command.sessionId==="session-target-1"){
      attached=true;peer.event(socket,"Target.attachedToTarget",{sessionId:"paused-worker",targetInfo:{targetId:"worker",type:"service_worker",title:"",url:"https://example.test/sw.js",attached:true,canAccessOpener:false},waitingForDebugger:true},command.sessionId);
    }
    peer.respond(command,socket);
  });
  const browser=await Browser.connect({control_url:peer.endpoint,user_agent:"legacy-agent"});
  let timer:ReturnType<typeof setTimeout>|undefined;
  try{
    const tab=await browser.new_tab();
    await tab._trackChildren({pauseOnStart:true,configure:async()=>{}});
    await Promise.race([tab._childrenReady(),new Promise((_,reject)=>{timer=setTimeout(()=>reject(new Error("service worker startup deadlock")),1000)})]);
    const methods=peer.commands.filter(command=>command.sessionId==="paused-worker").map(command=>command.method);
    const release=methods.indexOf("Runtime.runIfWaitingForDebugger");
    for(const method of ["Runtime.enable","Network.enable","Network.setUserAgentOverride"])assert(methods.indexOf(method)>=0&&methods.indexOf(method)<release,`${method} was not queued before startup release: ${JSON.stringify(methods)}`);
  }finally{clearTimeout(timer);await browser.close();await peer.close();}
});

test("native compatibility rejects an unsupported browser without terminating an external process", async () => {
  for (const cleanupFails of [false, true]) {
    const peer = await CdpPeer.start((command, peer, socket) => {
      if (cleanupFails && command.method === "Target.closeTarget") {
        socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "probe target cleanup failed" } }));
      } else peer.respond(command, socket);
    });
    try {
      await rejects(() => Browser.connect({ control_url: peer.endpoint, identity_mode: BrowserIdentityMode.BROWSER_NATIVE, native_compatibility: NativeCompatibilityMode.ENABLED }), error => error instanceof BackendError);
      if (process.platform === "darwin") assert(peer.commands.some(command => command.method === "Target.closeTarget"));
      assert(!peer.commands.some(command => command.method === "Browser.close"));
    } finally { await peer.close(); }
  }
});

test("Emulated keeps identity and stealth overrides on page and attached child targets", async () => {
  const { commands, provenance } = await identityTargetCommands(BrowserIdentityMode.EMULATED);
  for (const method of [
    "Network.setUserAgentOverride",
    "Emulation.setLocaleOverride",
    "Emulation.setTimezoneOverride",
  ]) {
    assert(commands.some((command) => command.method === method), `${method} was removed from Emulated mode`);
    assert(commands.some((command) => command.sessionId === "child-session" && command.method === method), `${method} was removed from attached targets`);
  }
  assert(commands.some((command) => command.method === "Page.addScriptToEvaluateOnNewDocument" && command.params["source"] === POOL_STEALTH), "stealth script was removed from Emulated mode");
  equal(provenance.identity_mode, BrowserIdentityMode.EMULATED);
  equal(provenance.locale, "fr-FR");
  equal(provenance.timezone, "Europe/Paris");
});

test("child setup failure on a live target fails the render", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.sessionId === "child-session" && command.method === "Network.setUserAgentOverride") {
      socket.send(JSON.stringify({ id: command.id, error: { code: -32000, message: "boom" } }));
      return;
    }
    if (command.method === "Target.setAutoAttach" && command.sessionId === "session-target-1") {
      peer.event(socket, "Target.attachedToTarget", {
        sessionId: "child-session",
        targetInfo: { targetId: "child-target", type: "iframe", title: "", url: "https://child.example/", attached: true, canAccessOpener: false },
        waitingForDebugger: false,
      }, command.sessionId);
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint, user_agent: "legacy-agent" });
  try {
    const tab = await browser.new_tab();
    await tab._trackChildren({ pauseOnStart: false, configure: async () => {} });
    await rejects(() => tab._childrenReady(), (error) => error instanceof ProtocolError && error.message.includes("boom"));
    assert(peer.commands.some((command) => command.method === "Target.closeTarget" && command.params["targetId"] === "child-target"), "failed child was not closed");
  } finally { await browser.close(); await peer.close(); }
});

test("child setup on a destroyed target succeeds", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.sessionId === "child-session") {
      socket.send(JSON.stringify({ id: command.id, error: { code: -32000, message: "No session with given id" } }));
      return;
    }
    if (command.method === "Target.setAutoAttach" && command.sessionId === "session-target-1") {
      peer.event(socket, "Target.attachedToTarget", {
        sessionId: "child-session",
        targetInfo: { targetId: "child-target", type: "iframe", title: "", url: "https://child.example/", attached: true, canAccessOpener: false },
        waitingForDebugger: false,
      }, command.sessionId);
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint, user_agent: "legacy-agent" });
  try {
    const tab = await browser.new_tab();
    await tab._trackChildren({ pauseOnStart: false, configure: async () => {} });
    await tab._childrenReady();
  } finally { await browser.close(); await peer.close(); }
});

test("managed launch arguments use Chromium's mock keychain only on macOS", async () => {
  const root = `${scratchDir}browser-native-launch-${crypto.randomUUID()}`;
  await node_mkdir(scratchDir, { recursive: true });
  try {
    const native = await chromium_startup_environment({
      profile_root: root,
      identity_mode: BrowserIdentityMode.BROWSER_NATIVE,
      ublock: false,
    });
    const emulated = await chromium_startup_environment({
      profile_root: `${root}-emulated`,
      identity_mode: BrowserIdentityMode.EMULATED,
      ublock: false,
    });
    const nativeOmissions = [
      "--disable-gpu",
      "--disable-blink-features=AutomationControlled",
      "--allow-running-insecure-content",
    ];
    equal(nativeOmissions.map((flag) => native.args.includes(flag)), nativeOmissions.map(() => process.platform !== "darwin"));
    equal(native.args.includes("--use-mock-keychain"), process.platform === "darwin");
    equal(emulated.args.includes("--use-mock-keychain"), process.platform === "darwin");
    assert(native.args.includes(process.platform === "darwin" ? "--window-size=1920,1080" : "--window-size=1680,1050"));
  } finally { await node_remove(root, { recursive: true }); await node_remove(`${root}-emulated`, { recursive: true }); }
});

test("Browser rejects a startup environment with a different identity mode", async () => {
  const environment = new ChromiumStartupEnvironment({
    binary: "unused",
    profile_dir: `${scratchDir}identity-mismatch`,
    port: 9222,
    headless: true,
    http_only: false,
    identity_mode: BrowserIdentityMode.BROWSER_NATIVE,
  });
  const error = await rejects(
    () => Browser.connect({ startup_environment: environment }),
    (value) => value instanceof BackendError,
  );
  assert(error instanceof BackendError);
  assert(error.message.includes("does not match connection identity mode"));
});

async function writeExtensionManifest(root: string, name: string, manifest: unknown): Promise<string> {
  const extensionPath = `${root}/${name}`;
  await node_mkdir(extensionPath, { recursive: true });
  await node_write_text_file(`${extensionPath}/manifest.json`, JSON.stringify(manifest));
  return extensionPath;
}

test("Browser new_tab closes a target when attachment fails", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Target.attachToTarget") socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "attachment failed" } }));
    else peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  try {
    await rejects(() => browser.new_tab(), (error) => error instanceof ProtocolError);
    assert(peer.commands.some((command) => command.method === "Target.closeTarget"), "unattached page target leaked");
  } finally { await browser.close(); await peer.close(); }
});

test("Tab validates command timeouts and all block pattern fields before sending", async () => {
  const peer = await CdpPeer.start();
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  try {
    for (const timeout of [-1, Number.NaN, Number.POSITIVE_INFINITY]) {
      await rejects(() => tab.command("Page.getFrameTree", {}, timeout), (error) => error instanceof RangeError && error.message.includes("timeout"));
    }
    await rejects(
      () => tab.block_requests([{ hostname: "x", pathname: "/" } as unknown as { protocol: string; hostname: string; pathname: string }]),
      (error) => error instanceof TypeError && error.message.includes("protocol"),
    );
    await rejects(
      () => tab.block_requests(["not-an-object"] as unknown as readonly { protocol: string; hostname: string; pathname: string }[]),
      (error) => error instanceof TypeError,
    );
    equal(peer.commands.filter((command) => command.method === "Page.getFrameTree" || command.method === "Network.setBlockedURLs"), []);
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("Tab.ready rejects when readiness is not reached before its deadline", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Runtime.evaluate") {
      peer.reply(command, socket, { result: { type: "object", value: { documentReady: false, pendingTimers: 0, pendingAnimationFrames: 0, pendingNetwork: 0, pendingXhr: 0 } } });
      return;
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  try {
    await rejects(() => tab.ready(0.02), (error) => error instanceof BrowserError && error.kind === "timeout");
    assert(peer.commands.some((command) => command.method === "Runtime.evaluate"));
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("Tab.navigate rejects when the requested load event misses its deadline", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      peer.reply(command, socket, { frameId: "main" });
      return;
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  try {
    await rejects(() => tab.navigate("https://example.com", "complete", 0.02), (error) => error instanceof BrowserError && error.kind === "timeout");
    equal(peer.commands.filter((command) => command.method === "Runtime.evaluate").length, 0);
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("Tab.navigate shares one deadline across load and readiness waits", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Page.navigate") {
      setTimeout(() => peer.event(socket, "Page.loadEventFired", { timestamp: 1 }, command.sessionId), 150);
      peer.reply(command, socket, { frameId: "main" });
      return;
    }
    if (command.method === "Runtime.evaluate") {
      peer.reply(command, socket, { result: { type: "object", value: { documentReady: false, pendingTimers: 0, pendingAnimationFrames: 0, pendingNetwork: 0, pendingXhr: 0 } } });
      return;
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  try {
    const started = performance.now();
    await rejects(() => tab.navigate("https://example.com", "complete", 0.3), (error) => error instanceof BrowserError && error.kind === "timeout");
    assert(performance.now() - started < 390, "navigation exceeded its shared load/readiness deadline");
    assert(peer.commands.some((command) => command.method === "Runtime.evaluate"), "readiness was not checked after the load event");
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("a throwing tab event handler does not break protocol routing", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Test.emitEvent") peer.event(socket, "Network.loadingFinished", { requestId: "request" }, command.sessionId);
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  try {
    let asyncHandlerCalled = false;
    tab.add_handler("Network.loadingFinished", () => { throw new Error("handler failed"); });
    tab.add_handler("Network.loadingFinished", async () => {
      asyncHandlerCalled = true;
      throw new Error("async handler failed");
    });
    await tab.command("Test.emitEvent");
    await tab.command("Page.getFrameTree");
    await new Promise<void>((resolve) => setTimeout(resolve, 0));
    assert(asyncHandlerCalled);
    equal(peer.commands.filter((command) => command.method === "Page.getFrameTree").length, 1);
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("cancelling an independent sleep leaves the browser session usable", async () => {
  const peer = await CdpPeer.start();
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const controller = new AbortController();
  const sleeping = publicApi.sleep(60_000, controller.signal);
  controller.abort();
  try {
    await rejects(() => sleeping, (error) => error instanceof Error && error.name === "AbortError");
    const provenance = await browser.provenance();
    assert(provenance.generation >= 1);
  } finally { await browser.close(); await peer.close(); }
});

test("Browser network response aliases share metadata and remain scoped to their tab session", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Test.emitNetworkEvents") {
      const params = {
        requestId: "req-2",
        type: "Media",
        response: {
          url: "https://example.com/v.mp4",
          status: 206,
          mimeType: "video/mp4",
          headers: { "content-range": "bytes 0-9/100", "x-count": 2 },
        },
      };
      peer.event(socket, "Network.responseReceived", params, command.sessionId);
      peer.event(socket, "Network.responseReceived", params, "other-session");
      peer.event(socket, "Network.loadingFinished", { requestId: "req-2", timestamp: 9 }, command.sessionId);
      peer.event(socket, "Network.loadingFinished", { requestId: "req-2", timestamp: 9 }, "other-session");
      peer.reply(command, socket);
      return;
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  const started: unknown[] = [];
  const completed: unknown[] = [];
  const loadingFinished: unknown[] = [];
  try {
    tab.add_handler("network.responseStarted", (params) => started.push(params));
    tab.add_handler("network.responseCompleted", (params) => completed.push(params));
    tab.add_handler("Network.loadingFinished", (params) => loadingFinished.push(params));
    await tab.command("Test.emitNetworkEvents");

    const expected = [{
      context: tab.context,
      request: { request: "req-2", destination: "video" },
      response: {
        url: "https://example.com/v.mp4",
        status: 206,
        mimeType: "video/mp4",
        headers: [{ name: "content-range", value: "bytes 0-9/100" }, { name: "x-count", value: "2" }],
      },
    }];
    equal(started, expected);
    equal(completed, expected);
    equal(loadingFinished, [{ requestId: "req-2", timestamp: 9 }]);
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("Browser request and fetch-error aliases match the generic network payload shape", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Test.emitNetworkEvents") {
      const request = {
        requestId: "req-1",
        type: "Image",
        request: { url: "https://example.com/a.jpg", method: "GET", headers: {} },
      };
      const failure = { requestId: "req-3", errorText: "net::ERR_ABORTED", canceled: true };
      peer.event(socket, "Network.requestWillBeSent", request, command.sessionId);
      peer.event(socket, "Network.requestWillBeSent", request, "other-session");
      peer.event(socket, "Network.loadingFailed", failure, command.sessionId);
      peer.event(socket, "Network.loadingFailed", failure, "other-session");
      peer.reply(command, socket);
      return;
    }
    peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  const requests: unknown[] = [];
  const failures: unknown[] = [];
  try {
    tab.add_handler("network.beforeRequestSent", (params) => requests.push(params));
    tab.add_handler("network.fetchError", (params) => failures.push(params));
    await tab.command("Test.emitNetworkEvents");

    equal(requests, [{
      context: tab.context,
      request: { request: "req-1", url: "https://example.com/a.jpg", destination: "image" },
    }]);
    equal(failures, [{
      context: tab.context,
      request: { request: "req-3", url: "" },
      errorText: "net::ERR_ABORTED",
    }]);
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("Browser startup maps a missing executable to BackendError for direct sessions", async () => {
  await node_mkdir(scratchDir, { recursive: true });
  const root = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-ts-startup-error-" });
  const binary = `${root}/missing-chromium`;
  try {
    const direct = await rejects(
      () => ensure_browser({ binary, profile_dir: `${root}/direct`, persistent: false }),
      (error) => error instanceof BackendError,
    );
    assert(direct instanceof BackendError);
    assert(node_is_error(direct.cause, "ENOENT") || node_is_error(direct.cause, "EPERM"));

    const session = browser_session({ binary, profile_dir: `${root}/session`, persistent: false });
    const sessionError = await rejects(() => session.enter(), (error) => error instanceof BackendError);
    assert(sessionError instanceof BackendError);
    assert(node_is_error(sessionError.cause, "ENOENT") || node_is_error(sessionError.cause, "EPERM"));
  } finally { await node_remove(root, { recursive: true }); }
});

test("managed extension launches enable developer mode and preserve profile preferences", async () => {
  await node_mkdir(scratchDir, { recursive: true });
  const root = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-ts-extension-preferences-" });
  const binary = `${root}/missing-chromium`;
  const extension = `${root}/extension`;
  const directProfile = `${root}/direct`;
  const directPreferences = `${directProfile}/Default/Preferences`;
  try {
    const generatedEnvironment = await chromium_startup_environment({
      binary,
      profile_root: `${root}/environment-builder`,
      ublock: false,
      extensions: [extension],
    });
    const features = generatedEnvironment.args.find((argument) => argument.startsWith("--disable-features=")) ?? "";
    assert(features.includes("ExtensionManifestV2Disabled,ExtensionDisableUnsupportedDeveloper"), features);

    await node_mkdir(`${directProfile}/Default`, { recursive: true });
    await node_write_text_file(directPreferences, JSON.stringify({
      browser: { checked: true },
      extensions: { settings: { fixture: { state: 1 } }, ui: { color: "blue", developer_mode: false } },
    }));
    await rejects(
      () => Browser.connect({ binary, profile_dir: directProfile, persistent: false, extensions: [extension] }),
      (error) => error instanceof BackendError,
    );
    const direct = JSON.parse(await node_read_text_file(directPreferences)) as {
      browser: { checked: boolean };
      extensions: { settings: { fixture: { state: number } }; ui: { color: string; developer_mode: boolean } };
    };
    equal(direct, {
      browser: { checked: true },
      extensions: { settings: { fixture: { state: 1 } }, ui: { color: "blue", developer_mode: true } },
    });

    const startupProfile = `${root}/startup`;
    const environment = new ChromiumStartupEnvironment({
      binary,
      profile_dir: startupProfile,
      port: 9222,
      headless: true,
      http_only: false,
      extensions: [extension],
      args: [`--user-data-dir=${startupProfile}`, `--load-extension=${extension}`],
    });
    await rejects(() => Browser.connect({ startup_environment: environment }), (error) => error instanceof BackendError);
    const startup = JSON.parse(await node_read_text_file(`${startupProfile}/Default/Preferences`)) as {
      extensions: { ui: { developer_mode: boolean } };
    };
    equal(startup, { extensions: { ui: { developer_mode: true } } });
  } finally { await node_remove(root, { recursive: true }); }
});

test("Browser.connect waits for a declared extension background target", async () => {
  await node_mkdir(scratchDir, { recursive: true });
  const root = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-ts-extension-target-" });
  const extension = await writeExtensionManifest(root, "background-extension", {
    manifest_version: 3,
    name: "background extension",
    version: "1.0",
    background: { service_worker: "background.js" },
  });
  let observations = 0;
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Target.getTargets") {
      observations += 1;
      peer.reply(command, socket, {
        targetInfos: observations === 1 ? [] : [{
          targetId: "extension-worker",
          type: "service_worker",
          title: "background",
          url: "chrome-extension://extension-id/background.js",
          attached: false,
          canAccessOpener: false,
        }],
      });
    } else peer.respond(command, socket);
  });
  try {
    const browser = await Browser.connect({
      control_url: peer.endpoint,
      profile_dir: `${root}/profile`,
      extensions: [extension],
    });
    try {
      equal(observations, 2);
    } finally { await browser.close(); }
  } finally {
    await peer.close();
    await node_remove(root, { recursive: true });
  }
});

test("Browser.connect does not wait for a content-script-only extension", async () => {
  await node_mkdir(scratchDir, { recursive: true });
  const root = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-ts-content-extension-" });
  const extension = await writeExtensionManifest(root, "content-extension", {
    manifest_version: 3,
    name: "content extension",
    version: "1.0",
    content_scripts: [{ matches: ["https://example.com/*"], js: ["content.js"] }],
  });
  const peer = await CdpPeer.start();
  try {
    const browser = await Browser.connect({
      control_url: peer.endpoint,
      profile_dir: `${root}/profile`,
      extensions: [extension],
    });
    try {
      assert(!peer.commands.some((command) => command.method === "Target.getTargets"));
    } finally { await browser.close(); }
  } finally {
    await peer.close();
    await node_remove(root, { recursive: true });
  }
});

test("Browser.connect times out when a background extension is disabled", async () => {
  await node_mkdir(scratchDir, { recursive: true });
  const root = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-ts-disabled-extension-" });
  const profile = `${root}/profile`;
  const extension = await writeExtensionManifest(root, "disabled-extension", {
    manifest_version: 3,
    name: "disabled extension",
    version: "1.0",
    background: { service_worker: "background.js" },
  });
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Target.getTargets") peer.reply(command, socket, { targetInfos: [] });
    else peer.respond(command, socket);
  });
  const started = performance.now();
  try {
    const error = await rejects(
      () => Browser.connect({ control_url: peer.endpoint, profile_dir: profile, extensions: [extension] }),
      (value) => value instanceof BackendError,
    );
    assert(error instanceof BackendError);
    assert(error.message.includes("no active chrome-extension target appeared"), error.message);
    assert(error.message.includes(profile), error.message);
    assert(performance.now() - started >= 4_900, "extension readiness did not wait for the startup deadline");
    assert(peer.commands.filter((command) => command.method === "Target.getTargets").length >= 40);
  } finally {
    await peer.close();
    await node_remove(root, { recursive: true });
  }
});

test("Browser provenance exposes non-secret startup and capture fields", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Browser.getVersion") {
      peer.reply(command, socket, {
        product: "Chromium/test",
        revision: "revision-test",
        protocolVersion: "1.3",
        userAgent: "test-agent",
        jsVersion: "test-js",
      });
    } else if (command.method === "Target.getTargets") {
      peer.reply(command, socket, {
        targetInfos: [
          { targetId: "extension-a", type: "background_page", title: "a", url: "chrome-extension://extension-a/background.html", attached: false, canAccessOpener: false },
          { targetId: "extension-b", type: "service_worker", title: "b", url: "chrome-extension://extension-b/background.js", attached: false, canAccessOpener: false },
          { targetId: "page", type: "page", title: "page", url: "https://example.com/", attached: true, canAccessOpener: false },
        ],
      });
    } else peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  try {
    const provenance = await browser.provenance();
    equal(provenance.generation, 1);
    equal(provenance.product, "Chromium/test");
    equal(provenance.revision, "revision-test");
    equal(provenance.protocol_version, "1.3");
    equal(provenance.user_agent, "test-agent");
    equal(provenance.js_version, "test-js");
    equal(provenance.headless, true);
    equal([provenance.viewport_width, provenance.viewport_height], [1920, 947]);
    assert(/^[0-9a-f]{64}$/.test(provenance.launch_policy_hash));
    assert(/^[0-9a-f]{64}$/.test(provenance.capture_build_hash));
    assert(Array.isArray(provenance.extensions));
    assert(Array.isArray(provenance.capture_components));
    equal(provenance.observed_extension_ids, ["extension-a", "extension-b"]);
    assert(!("profile_dir" in provenance));
  } finally { await browser.close(); await peer.close(); }
});

test("Tab response_body validates limits and decodes bounded response bytes", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method !== "Network.getResponseBody") {
      peer.respond(command, socket);
      return;
    }
    const requestId = command.params.requestId;
    if (requestId === "binary") peer.reply(command, socket, { body: "AP8B", base64Encoded: true });
    else if (requestId === "unicode") peer.reply(command, socket, { body: "hé", base64Encoded: false });
    else if (requestId === "large") peer.reply(command, socket, { body: "four", base64Encoded: false });
    else if (requestId === "malformed") peer.reply(command, socket, { body: "AA=A", base64Encoded: true });
    else socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "body unavailable" } }));
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  try {
    for (const maxBytes of [0, -1, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      await rejects(() => tab.response_body("binary", maxBytes), (error) => error instanceof RangeError && error.message === "max_bytes must be positive");
    }
    equal(peer.commands.filter((command) => command.method === "Network.getResponseBody").length, 0);
    equal([...await tab.response_body("binary", 3)], [0, 255, 1]);
    equal([...await tab.response_body("unicode", 3)], [104, 195, 169]);
    await rejects(() => tab.response_body("large", 3), (error) => error instanceof ProtocolError && error.message.includes("exceeds the 3-byte limit"));
    await rejects(() => tab.response_body("malformed", 3), (error) => error instanceof ProtocolError && error.message.includes("invalid base64"));
    await rejects(() => tab.response_body("failed", 3), (error) => error instanceof ProtocolError && error.message === "body unavailable");
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("child locale override failure on a live target fails the render", async () => {
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Target.setAutoAttach" && command.sessionId === "session-target-1") {
      peer.event(socket, "Target.attachedToTarget", {
        sessionId: "child-session",
        targetInfo: { targetId: "child-target", type: "iframe", title: "", url: "https://example.com/", attached: true, canAccessOpener: false },
        waitingForDebugger: false,
      }, command.sessionId);
      peer.respond(command, socket);
    } else if (command.method === "Emulation.setLocaleOverride" && command.sessionId === "child-session") {
      socket.send(JSON.stringify({ id: command.id, error: { code: -1, message: "Another locale override is already in effect" } }));
    } else peer.respond(command, socket);
  });
  const browser = await Browser.connect({ control_url: peer.endpoint });
  const tab = await browser.new_tab();
  try {
    await tab._trackChildren({ pauseOnStart: false, configure: async () => {} });
    await rejects(() => tab._childrenReady(), (error) => error instanceof ProtocolError && error.message.includes("Another locale override is already in effect"));
    assert(peer.commands.some((command) => command.method === "Target.closeTarget" && command.params.targetId === "child-target"));
  } finally { await tab.close(); await browser.close(); await peer.close(); }
});

test("window wait returns for a stale clean launch and reports singleton crash artifacts", async () => {
  const clean = await node_make_temp_dir({ prefix: "shadowdriver-ts-window-clean-" });
  const crashed = await node_make_temp_dir({ prefix: "shadowdriver-ts-window-crash-" });
  try {
    await node_write_text_file(`${clean}/browser-launched`, "1\n");
    await wait_browser_window_exit_with_processes(clean, 0.05, 0.1, async () => []);
    await rejects(
      () => node_read_file_info(`${clean}/browser-launched`),
      (error) => node_is_error(error, "ENOENT"),
    );

    await node_write_text_file(`${crashed}/browser-launched`, "1\n");
    await node_write_text_file(`${crashed}/SingletonLock`, "owned");
    const error = await rejects(() => wait_browser_window_exit_with_processes(crashed, 0.05, 0.1, async () => []), (error) => error instanceof BrowserCrashedError);
    assert(error instanceof BrowserCrashedError);
    assert(error.message.toLowerCase().includes("singleton lock"));
    await rejects(
      () => node_read_file_info(`${crashed}/browser-launched`),
      (error) => node_is_error(error, "ENOENT"),
    );
  } finally {
    await node_remove(clean, { recursive: true });
    await node_remove(crashed, { recursive: true });
  }
});

test("window wait treats an observed process that exits cleanly as a normal close", async () => {
  const profile = await node_make_temp_dir({ prefix: "shadowdriver-ts-window-observed-clean-" });
  let polls = 0;
  try {
    await node_write_text_file(`${profile}/browser-launched`, `${Math.floor(Date.now() / 1000)}\n`);
    await wait_browser_window_exit_with_processes(profile, 0.01, 2, async () => {
      polls += 1;
      return polls === 1 ? ["fixture process with the exact profile"] : [];
    });
    assert(polls >= 2);
    await rejects(
      () => node_read_file_info(`${profile}/browser-launched`),
      (error) => node_is_error(error, "ENOENT"),
    );
  } finally { await node_remove(profile, { recursive: true }); }
});

test("window wait reports a fresh launch marker with no process as a crash", async () => {
  await node_mkdir(scratchDir, { recursive: true });
  const profile = await node_make_temp_dir({ dir: scratchDir, prefix: "shadowdriver-ts-window-never-started-" });
  try {
    await node_write_text_file(`${profile}/browser-launched`, `${Math.ceil(Date.now() / 1000)}\n`);
    const error = await rejects(
      () => wait_browser_window_exit_with_processes(profile, 0.01, 0.05, async () => []),
      (error) => error instanceof BrowserCrashedError,
    );
    assert(error instanceof BrowserCrashedError);
    assert(error.message.includes(profile));
    await rejects(
      () => node_read_file_info(`${profile}/browser-launched`),
      (error) => node_is_error(error, "ENOENT"),
    );
  } finally { await node_remove(profile, { recursive: true }); }
});

test("BrowserSessionContext shares one acquisition across concurrent enter calls", async () => {
  const peer = await CdpPeer.start();
  const context = browser_session({ control_url: peer.endpoint });
  try {
    const [first, second] = await Promise.all([context.enter(), context.enter()]);
    assert(first[0] === second[0] && first[1] === second[1]);
    equal(peer.commands.filter((command) => command.method === "Target.createTarget").length, 1);
  } finally { await context.close(); await peer.close(); }
});

test("BrowserSessionContext waits for an ongoing close before acquiring another browser", async () => {
  let finishClose: (() => void) | undefined;
  const peer = await CdpPeer.start((command, peer, socket) => {
    if (command.method === "Target.closeTarget" && finishClose === undefined) {
      return new Promise<void>((resolve) => { finishClose = () => { peer.respond(command, socket); resolve(); }; });
    }
    peer.respond(command, socket);
  });
  const context = browser_session({ control_url: peer.endpoint });
  try {
    await context.enter();
    const closing = context.close();
    while (finishClose === undefined) await new Promise((resolve) => setTimeout(resolve, 1));
    const entering = context.enter();
    await new Promise((resolve) => setTimeout(resolve, 10));
    equal(peer.commands.filter((command) => command.method === "Target.createTarget").length, 1);
    finishClose();
    await closing;
    await entering;
  } finally { finishClose?.(); await context.close(); await peer.close(); }
});

test("Browser force_terminate disconnects an external browser and forbids further tabs", async () => {
  const peer = await CdpPeer.start();
  const browser = await Browser.connect({ control_url: peer.endpoint });
  try {
    assert(!browser_recovery_state(browser).owned);
    assert(!browser_recovery_state(browser).process_exited);
    browser.force_terminate();
    await rejects(() => browser.new_tab(), (error) => error instanceof Error);
    assert(!peer.commands.some((command) => command.method === "Browser.close"));
  } finally { await browser.close(); await peer.close(); }
});

test("bctl rejects host-only launch settings before starting", async () => {
  const cases: [string, Record<string, unknown>][] = [
    ["a host binary", { binary: "/host/chromium" }],
    ["a host profile directory", { profile_dir: "/host/profile" }],
    ["host extensions", { extensions: ["/host/extension"] }],
    ["http_only", { http_only: true }],
    ["native_compatibility", { native_compatibility: NativeCompatibilityMode.ENABLED }],
  ];
  for (const [name, options] of cases) {
    await rejects(() => Browser.connect({ ...options, backend: "bctl" }), error => error instanceof BackendError && error.message.includes(name) && error.message.includes("SHADOWDRIVER_CHROMIUM_BINARY"));
  }
});

test("bctl rejects host file URLs", () => {
  rejectBctlFileUrl("https://example.com/");
  try { rejectBctlFileUrl("FILE:///host/path"); throw new Error("expected failure"); }
  catch (error) { assert(error instanceof BackendError && error.message.includes("SHADOWDRIVER_CHROMIUM_BINARY")); }
});

test("bctl rejects the native renderer limit", async () => {
  const previous = process.env.SHADOWDRIVER_RENDERER_PROCESS_LIMIT;
  process.env.SHADOWDRIVER_RENDERER_PROCESS_LIMIT = "2";
  try {
    await rejects(() => Browser.connect({ backend: "bctl" }), error => error instanceof BackendError && error.message.includes("SHADOWDRIVER_RENDERER_PROCESS_LIMIT"));
  } finally {
    if (previous === undefined) delete process.env.SHADOWDRIVER_RENDERER_PROCESS_LIMIT;
    else process.env.SHADOWDRIVER_RENDERER_PROCESS_LIMIT = previous;
  }
});

test("bctlUnsupportedOptions names every requested option", () => {
  equal(bctlUnsupportedOptions([["a", false], ["b", false]]), undefined);
  const message = bctlUnsupportedOptions([["a", true], ["b", false], ["c", true]]);
  assert(message?.includes("a, c") === true && message.includes("SHADOWDRIVER_CHROMIUM_BINARY"));
});

test("a missing bctl executable names the native alternative", async () => {
  const previous = process.env.PATH;
  const binary = process.env.SHADOWDRIVER_CHROMIUM_BINARY;
  process.env.PATH = "";
  delete process.env.SHADOWDRIVER_CHROMIUM_BINARY;
  try {
    await rejects(() => Browser.connect({ backend: "bctl" }), error => error instanceof BackendError && error.message.includes("make setup") && error.message.includes("SHADOWDRIVER_CHROMIUM_BINARY"));
  } finally {
    process.env.PATH = previous;
    if (binary !== undefined) process.env.SHADOWDRIVER_CHROMIUM_BINARY = binary;
  }
});
