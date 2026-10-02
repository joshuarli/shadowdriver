import {
  BackendError,
  BrowserCrashedError,
  BrowserInUseError,
  ChromiumStartupEnvironment,
  ProtocolError,
  UblockError,
} from "./types.ts";
import type { BrowserProvenance, ExtensionProvenance, JSONValue } from "./types.ts";
import { sha256Hex } from "./hash.ts";
import {
  CdpConnection,
  asError,
  delay,
  isRecord,
  jsonArray,
  jsonString,
  validateDuration,
} from "./cdp.ts";
import type { LaunchOptions } from "./cdp.ts";
import { Browser as BrowserProtocol, Emulation, Input, Network, Page, Runtime, Target } from "./protocol.generated.ts";
import type { CdpCommand } from "./protocol.ts";
import { CAPTURE_BUILD_HASH, CAPTURE_COMPONENTS, DOCUMENT_START, FETCH_BYTES, STEALTH, TAB_READINESS } from "./browser_scripts.generated.ts";

export const DEFAULT_USER_AGENT =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36";

const PROFILE_RECORD = ".shadowdriver-session.json";
const UBLOCK_SHA256 = "c2900bbe9a783e645389cdeb19be632a033ad11d8bee7a94b0d0c316a20a2b05";
const UBLOCK_URL =
  "https://github.com/gorhill/uBlock/releases/download/1.72.0/uBlock0_1.72.0.chromium.zip";

interface ProfileRecord {
  pid: number;
  port: number;
}

export interface BrowserConnectOptions extends LaunchOptions {
  headless?: boolean;
  persistent?: boolean;
  stealth?: boolean;
  extensions?: readonly string[];
  user_agent?: string;
  locale?: string;
  timezone_id?: string;
  fresh_browser?: boolean;
}

export interface TabOptions {
  preload_script?: string;
  apply_stealth?: boolean;
  locale?: string;
  timezone_id?: string;
  user_agent?: string;
}

function isDirectory(path: string): Promise<boolean> {
  return Deno.stat(path).then((info) => info.isDirectory).catch(() => false);
}

function isFile(path: string): Promise<boolean> {
  return Deno.stat(path).then((info) => info.isFile).catch(() => false);
}

function expandHome(path: string): string {
  if (path === "~" || path.startsWith("~/")) {
    const home = Deno.env.get("HOME");
    if (home !== undefined) return `${home}${path.slice(1)}`;
  }
  return path;
}

export async function default_chromium_binary(): Promise<string> {
  const explicit = Deno.env.get("SHADOWDRIVER_CHROMIUM_BINARY");
  if (explicit !== undefined && explicit !== "") return explicit;
  const candidates = Deno.build.os === "darwin"
    ? [
      "/Applications/Chromium.app/Contents/MacOS/Chromium",
      "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
      "/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary",
      "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ]
    : Deno.build.os === "linux"
    ? [
      "/usr/bin/chromium",
      "/usr/bin/chromium-browser",
      "/usr/bin/google-chrome",
      "/usr/bin/google-chrome-stable",
      "/snap/bin/chromium",
    ]
    : ["chromium"];
  for (const candidate of candidates) {
    if (await isFile(candidate)) return candidate;
  }
  const path = Deno.env.get("PATH") ?? "";
  const names = ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "chrome", "microsoft-edge"];
  for (const directory of path.split(Deno.build.os === "windows" ? ";" : ":")) {
    if (directory === "") continue;
    for (const name of names) {
      const candidate = `${directory}/${name}`;
      if (await isFile(candidate)) return candidate;
    }
  }
  return candidates[0] ?? "chromium";
}

export async function default_profile_dir(): Promise<string> {
  const home = Deno.env.get("HOME") ?? Deno.cwd();
  return `${home}/.cache/shadowdriver/chromium-profile`;
}

function profileRecordPath(profileDir: string): string {
  return `${profileDir}/${PROFILE_RECORD}`;
}

async function readProfileRecord(profileDir: string): Promise<ProfileRecord | undefined> {
  try {
    const value: unknown = JSON.parse(await Deno.readTextFile(profileRecordPath(profileDir)));
    if (typeof value === "object" && value !== null) {
      const record = value as Record<string, unknown>;
      if (typeof record.pid === "number" && typeof record.port === "number") {
        return { pid: record.pid, port: record.port };
      }
    }
  } catch {
    return undefined;
  }
  return undefined;
}

async function saveProfileRecord(profileDir: string, record: ProfileRecord): Promise<void> {
  const tempPath = `${profileRecordPath(profileDir)}.${crypto.randomUUID()}.tmp`;
  await Deno.writeTextFile(tempPath, JSON.stringify(record));
  await Deno.rename(tempPath, profileRecordPath(profileDir));
}

async function allocatePort(): Promise<number> {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const address = listener.addr;
  listener.close();
  if (address.transport !== "tcp") throw new BackendError("free port lookup returned a non-TCP address");
  return address.port;
}

function chromium_args(
  profileDir: string,
  port: number,
  headless: boolean,
  httpOnly: boolean,
  extensions: readonly string[],
  keepBrowserExtensions = false,
): string[] {
  const args: string[] = [];
  if (headless) {
    args.push("--headless=new", "--disable-gpu", "--window-size=1680,1050");
  } else {
    args.push("--start-maximized");
  }
  const features = "Translate,DialMediaRouteProvider,MediaRouter,OptimizationHints,GlobalMediaControls,PaintHolding,AvoidUnnecessaryBeforeUnloadCheckSync";
  const disabledFeatures = `${features}${httpOnly ? ",HttpsUpgrades" : ""}${keepBrowserExtensions ? "" : ",ExtensionManifestV2Disabled"}`;
  args.push(
    `--remote-debugging-port=${port}`,
    "--remote-debugging-address=127.0.0.1",
    `--user-data-dir=${profileDir}`,
    "--disable-blink-features=AutomationControlled",
    "--no-first-run",
    "--no-default-browser-check",
    "--use-mock-keychain",
    `--disable-features=${disabledFeatures}`,
    "--allow-running-insecure-content",
    "--disable-hang-monitor",
    "--disable-prompt-on-repost",
    "--disable-background-timer-throttling",
    "--disable-renderer-backgrounding",
    "--disable-infobars",
    "--disable-field-trial-config",
    "--disable-client-side-phishing-detection",
    "--disable-default-apps",
    "--disable-breakpad",
    "--disable-sync",
    "--force-webrtc-ip-handling-policy=default_public_interface_only",
    "--disable-dev-shm-usage",
  );
  if (extensions.length > 0) {
    args.push(`--load-extension=${extensions.join(",")}`);
  } else if (!keepBrowserExtensions) {
    args.push(
      "--disable-background-networking",
      "--disable-component-extensions-with-background-pages",
      "--disable-component-update",
      "--disable-extensions",
    );
  }
  const rendererLimit = Deno.env.get("SHADOWDRIVER_RENDERER_PROCESS_LIMIT");
  if (rendererLimit !== undefined && /^\d+$/.test(rendererLimit) && Number(rendererLimit) > 0) {
    args.push(`--renderer-process-limit=${rendererLimit}`);
  }
  args.push("about:blank");
  return args;
}

export async function chromium_startup_environment(options: {
  profile_root?: string;
  binary?: string;
  headless?: boolean;
  http_only?: boolean;
  ublock?: boolean;
  keep_browser_extensions?: boolean;
  extensions?: readonly string[];
} = {}): Promise<ChromiumStartupEnvironment> {
  const profileRoot = expandHome(options.profile_root ?? `${Deno.env.get("HOME") ?? Deno.cwd()}/.cache/shadowdriver`);
  await Deno.mkdir(profileRoot, { recursive: true });
  const profileDir = `${profileRoot}/profile`;
  await Deno.mkdir(profileDir, { recursive: true });
  const extensions = [...(options.extensions ?? [])];
  if ((options.ublock ?? true) && !(options.keep_browser_extensions ?? false)) {
    extensions.unshift(await ensure_ublock_origin());
  }
  const port = await allocatePort();
  const headless = options.headless ?? true;
  const httpOnly = options.http_only ?? false;
  return new ChromiumStartupEnvironment({
    binary: options.binary ?? await default_chromium_binary(),
    profile_dir: profileDir,
    port,
    headless,
    http_only: httpOnly,
    extensions,
    args: chromium_args(profileDir, port, headless, httpOnly, extensions, options.keep_browser_extensions ?? false),
  });
}

export async function ensure_ublock_origin(): Promise<string> {
  const root = Deno.env.get("SHADOWDRIVER_CACHE_DIR") ??
    (Deno.env.get("HOME") === undefined ? undefined : `${Deno.env.get("HOME")}/.cache/shadowdriver`);
  if (root === undefined) throw new UblockError("HOME is not set; cannot locate shadowdriver cache directory");
  const extensionDir = `${root}/extensions/ublock-origin/1.72.0/chromium`;
  if (await isFile(`${extensionDir}/manifest.json`)) return extensionDir;

  const parent = `${root}/extensions/ublock-origin/1.72.0`;
  const tempDir = `${parent}/.chromium.tmp-${Deno.pid}-${crypto.randomUUID()}`;
  await Deno.mkdir(parent, { recursive: true });
  await Deno.remove(extensionDir, { recursive: true }).catch(() => undefined);
  await Deno.mkdir(tempDir, { recursive: true });
  try {
    const response = await fetch(UBLOCK_URL);
    if (!response.ok) throw new UblockError(`uBlock Origin download returned HTTP ${response.status}`);
    const archive = new Uint8Array(await response.arrayBuffer());
    const digest = await sha256Hex(archive);
    if (digest !== UBLOCK_SHA256) {
      throw new UblockError(`uBlock Origin checksum mismatch: expected ${UBLOCK_SHA256}, got ${digest}`);
    }
    const zipPath = `${tempDir}/ublock-origin.zip`;
    await Deno.writeFile(zipPath, archive);
    const unzip = await new Deno.Command("unzip", {
      args: ["-q", zipPath, "-d", tempDir],
      stdout: "null",
      stderr: "piped",
    }).output();
    if (!unzip.success) throw new UblockError(`unzip failed: ${new TextDecoder().decode(unzip.stderr).trim()}`);
    let manifestDir: string | undefined;
    for await (const entry of Deno.readDir(tempDir)) {
      const child = `${tempDir}/${entry.name}`;
      if (entry.isFile && entry.name === "manifest.json") manifestDir = tempDir;
      if (entry.isDirectory && await isFile(`${child}/manifest.json`)) manifestDir = child;
    }
    if (manifestDir === undefined) throw new UblockError("uBlock Origin archive did not contain manifest.json");
    await Deno.remove(extensionDir, { recursive: true }).catch(() => undefined);
    await Deno.rename(manifestDir, extensionDir);
    return extensionDir;
  } finally {
    await Deno.remove(tempDir, { recursive: true }).catch(() => undefined);
  }
}

async function connectToBrowser(controlUrl: string): Promise<CdpConnection> {
  const endpoint = await resolveEndpointWithRetry(controlUrl, 15_000);
  return await CdpConnection.connect(endpoint);
}

async function resolveEndpointWithRetry(controlUrl: string, timeoutMs: number): Promise<string> {
  if (controlUrl.startsWith("ws://") || controlUrl.startsWith("wss://")) return controlUrl;
  const deadline = Date.now() + timeoutMs;
  let lastError: unknown;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`${controlUrl.replace(/\/$/, "")}/json/version`);
      if (response.ok) {
        const payload: unknown = await response.json();
        if (typeof payload === "object" && payload !== null) {
          const endpoint = (payload as Record<string, unknown>).webSocketDebuggerUrl;
          if (typeof endpoint === "string") return endpoint;
        }
        throw new BackendError("DevTools endpoint did not return a WebSocket URL");
      }
      lastError = new BackendError(`DevTools endpoint returned HTTP ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await delay(100);
  }
  throw new BackendError(`Chromium did not become ready: ${String(lastError ?? "timed out")}`);
}

export class Browser {
  readonly profile_dir: string;
  readonly #connection: CdpConnection;
  readonly #child: Deno.ChildProcess | undefined;
  readonly #profile_record: ProfileRecord | undefined;
  readonly #temporaryProfile: boolean;
  readonly #tabs = new Set<Tab>();
  readonly #options: BrowserConnectOptions;
  #closed = false;

  private constructor(
    connection: CdpConnection,
    profileDir: string,
    options: BrowserConnectOptions,
    child?: Deno.ChildProcess,
    record?: ProfileRecord,
    temporaryProfile = false,
  ) {
    this.#connection = connection;
    this.profile_dir = profileDir;
    this.#options = {
      ...options,
      ...(options.startup_environment === undefined ? {} : { headless: options.startup_environment.headless }),
      extensions: [...(options.startup_environment?.extensions ?? options.extensions ?? [])],
    };
    this.#child = child;
    this.#profile_record = record;
    this.#temporaryProfile = temporaryProfile;
  }

  static async connect(options: BrowserConnectOptions = {}): Promise<Browser> {
    let binary = options.binary ?? await default_chromium_binary();
    let profileDir = expandHome(options.profile_dir ?? await default_profile_dir());
    let child: Deno.ChildProcess | undefined;
    let record: ProfileRecord | undefined;
    let controlUrl = options.control_url;
    let temporaryProfile = false;

    try {
      if (options.startup_environment !== undefined) {
        const environment = options.startup_environment;
        binary = environment.binary;
        profileDir = environment.profile_dir;
        await Deno.mkdir(profileDir, { recursive: true });
        child = new Deno.Command(binary, {
          args: environment.args,
          stdin: "null",
          stdout: "null",
          stderr: "null",
        }).spawn();
        record = { pid: child.pid, port: environment.port };
        controlUrl = environment.control_url;
      } else if (controlUrl === undefined) {
        const persistent = options.persistent ?? true;
        if (!persistent && options.profile_dir === undefined) {
          profileDir = await Deno.makeTempDir({ prefix: "shadowdriver-profile-" });
          temporaryProfile = true;
        }
        await Deno.mkdir(profileDir, { recursive: true });
        const saved = persistent && !options.fresh_browser ? await readProfileRecord(profileDir) : undefined;
        if (saved !== undefined) {
          try {
            const connection = await connectToBrowser(`http://127.0.0.1:${saved.port}`);
            return new Browser(connection, profileDir, options, undefined, saved);
          } catch {
            await Deno.remove(profileRecordPath(profileDir)).catch(() => undefined);
          }
        }

        const port = await allocatePort();
        const extensions = [...(options.extensions ?? [])];
        const args = chromium_args(profileDir, port, options.headless ?? true, options.http_only ?? false, extensions);
        child = new Deno.Command(binary, {
          args,
          stdin: "null",
          stdout: "null",
          stderr: "null",
        }).spawn();
        record = { pid: child.pid, port };
        controlUrl = `http://127.0.0.1:${port}`;
        if (persistent) await saveProfileRecord(profileDir, record);
      }

      if (controlUrl === undefined) throw new BackendError("a Chromium control URL could not be resolved");
      const connection = await connectToBrowser(controlUrl);
      return new Browser(connection, profileDir, options, child, record, temporaryProfile);
    } catch (error) {
      if (child !== undefined) await stopChild(child);
      if (temporaryProfile) await Deno.remove(profileDir, { recursive: true }).catch(() => undefined);
      if (record !== undefined) await Deno.remove(profileRecordPath(profileDir)).catch(() => undefined);
      throw error;
    }
  }

  async provenance(signal?: AbortSignal): Promise<BrowserProvenance> {
    const version = await this.#connection.send(BrowserProtocol.getVersion(), undefined, 30_000, signal);
    const extensions: ExtensionProvenance[] = [];
    for (const extensionPath of this.#options.extensions ?? []) {
      try {
        const manifest = JSON.parse(await Deno.readTextFile(`${extensionPath}/manifest.json`)) as Record<string, unknown>;
        const contentHash = await hashDirectory(extensionPath);
        extensions.push({
          manifest_version: typeof manifest.manifest_version === "number" ? manifest.manifest_version : 0,
          name: typeof manifest.name === "string" ? manifest.name : "",
          version: typeof manifest.version === "string" ? manifest.version : "",
          content_hash: contentHash,
        });
      } catch {
        // Missing optional extension provenance does not prevent browser use.
      }
    }
    return {
      generation: 1,
      product: jsonString(version, "product"),
      revision: jsonString(version, "revision"),
      protocol_version: jsonString(version, "protocolVersion"),
      user_agent: this.#options.user_agent ?? jsonString(version, "userAgent"),
      js_version: jsonString(version, "jsVersion"),
      headless: this.#options.headless ?? true,
      viewport_width: 1920,
      viewport_height: (this.#options.headless ?? true) ? 947 : 1080,
      locale: this.#options.locale,
      timezone: this.#options.timezone_id,
      launch_policy_hash: await sha256Hex(JSON.stringify({
        headless: this.#options.headless ?? true,
        stealth: this.#options.stealth ?? true,
        locale: this.#options.locale ?? "en-US",
        timezone_id: this.#options.timezone_id ?? "America/Los_Angeles",
        user_agent: this.#options.user_agent ?? "",
      })),
      capture_build_hash: CAPTURE_BUILD_HASH,
      observed_extension_ids: [],
      extensions,
      capture_components: CAPTURE_COMPONENTS,
    };
  }

  async new_tab(preload_script?: string, apply_stealth?: boolean, signal?: AbortSignal): Promise<Tab> {
    if (this.#closed) throw new BrowserInUseError("browser session is closed");
    const target = await this.#connection.send(Target.createTarget({ url: "about:blank" }), undefined, 30_000, signal, (result) => {
      if (result.targetId !== "") void this.#connection.send(Target.closeTarget({ targetId: result.targetId }), undefined, 3000).catch(() => undefined);
    });
    const targetId = jsonString(target, "targetId");
    if (targetId === "") throw new BackendError("Chromium did not return a page target id");
    let sessionId: string;
    try {
      const attached = await this.#connection.send(Target.attachToTarget({ targetId, flatten: true }), undefined, 30_000, signal);
      sessionId = jsonString(attached, "sessionId");
      if (sessionId === "") throw new BackendError("Chromium did not return a target session id");
    } catch (error) {
      await this.#connection.send(Target.closeTarget({ targetId }), undefined, 3000).catch(() => undefined);
      throw error;
    }
    const tab = new Tab(this, this.#connection, targetId, sessionId, signal);
    this.#tabs.add(tab);
    try {
      await tab.send(Page.enable());
      await tab.send(Runtime.enable());
      await tab.send(Network.enable({ maxTotalBufferSize: 64 * 1024 * 1024, maxResourceBufferSize: 16 * 1024 * 1024 }));
      await tab.send(Page.setLifecycleEventsEnabled({ enabled: true }));
      await tab.send(Emulation.setDeviceMetricsOverride({
        width: 1920,
        height: (this.#options.headless ?? true) ? 947 : 1080,
        deviceScaleFactor: 1,
        mobile: false,
      }));
      await tab.send(Emulation.setLocaleOverride({ locale: this.#options.locale ?? "en-US" }));
      await tab.send(Emulation.setTimezoneOverride({ timezoneId: this.#options.timezone_id ?? "America/Los_Angeles" }));
      const userAgent = this.#options.user_agent;
      if (userAgent !== undefined && userAgent !== "") {
        await tab.send(Network.setUserAgentOverride({ userAgent }));
      }
      if (apply_stealth ?? this.#options.stealth ?? true) {
        await tab.send(Page.addScriptToEvaluateOnNewDocument({ source: STEALTH }));
      }
      await tab.send(Page.addScriptToEvaluateOnNewDocument({ source: DOCUMENT_START }));
      if (preload_script !== undefined) {
        await tab.send(Page.addScriptToEvaluateOnNewDocument({ source: preload_script }));
      }
      return tab;
    } catch (error) {
      await tab.close().catch(() => undefined);
      throw error;
    }
  }

  async command(method: string, params: JSONValue = {}, timeout = 30): Promise<JSONValue> {
    return await this.#connection.command(method, params, undefined, timeout * 1000);
  }

  async send<Result>(command: CdpCommand<Result>, timeout = 30): Promise<Result> {
    return await this.#connection.send(command, undefined, timeout * 1000);
  }

  async close(terminate = false): Promise<void> {
    if (this.#closed) return;
    for (const tab of [...this.#tabs]) await tab.close().catch(() => undefined);
    this.#closed = true;
    if (terminate) await this.terminate();
    this.#connection.close();
  }

  force_terminate(): void {
    this.#closed = true;
    try {
      this.#child?.kill("SIGKILL");
    } catch {
      // A process that has already exited needs no further action.
    }
    if (this.#profile_record !== undefined && this.#child === undefined) {
      // A saved PID can be reused; the connected browser is the verified process identity.
      void this.#connection.send(BrowserProtocol.close(), undefined, 1000).catch(() => undefined);
    }
    this.#connection.close();
    if (this.#temporaryProfile && this.#child !== undefined) {
      void this.#child.status.then(() => Deno.remove(this.profile_dir, { recursive: true })).catch(() => undefined);
    }
  }

  async terminate(): Promise<void> {
    if (this.#child === undefined && this.#profile_record === undefined) {
      this.#connection.close();
      return;
    }
    try {
      if (this.#child !== undefined) {
        await stopChild(this.#child);
      }
      else await this.#connection.send(BrowserProtocol.close(), undefined, 3000);
    } catch {
      this.force_terminate();
    }
    if (this.#profile_record !== undefined) {
      await Deno.remove(profileRecordPath(this.profile_dir)).catch(() => undefined);
    }
    this.#connection.close();
    if (this.#temporaryProfile) await Deno.remove(this.profile_dir, { recursive: true }).catch(() => undefined);
  }

  _connection(): CdpConnection {
    return this.#connection;
  }

  async _prepareChild(sessionId: string, type: string, signal: AbortSignal): Promise<void> {
    const send = <Result>(command: CdpCommand<Result>): Promise<Result> => this.#connection.send(command, sessionId, 30_000, signal);
    await send(Runtime.enable());
    await send(Network.enable({ maxTotalBufferSize: 64 * 1024 * 1024, maxResourceBufferSize: 16 * 1024 * 1024 }));
    if (this.#options.user_agent) await send(Network.setUserAgentOverride({ userAgent: this.#options.user_agent, acceptLanguage: this.#options.locale ?? "en-US" }));
    if (type === "iframe" || type === "page") {
      await send(Page.enable());
      await send(Emulation.setLocaleOverride({ locale: this.#options.locale ?? "en-US" }));
      await send(Emulation.setTimezoneOverride({ timezoneId: this.#options.timezone_id ?? "America/Los_Angeles" }));
      if (this.#options.stealth ?? true) await send(Page.addScriptToEvaluateOnNewDocument({ source: STEALTH }));
      await send(Page.addScriptToEvaluateOnNewDocument({ source: DOCUMENT_START }));
    }
  }

  _forgetTab(tab: Tab): void {
    this.#tabs.delete(tab);
  }
}

export class Tab {
  readonly context: string;
  readonly #browser: Browser;
  readonly #connection: CdpConnection;
  readonly #targetId: string;
  readonly #sessionId: string;
  readonly #signal: AbortSignal;
  readonly #lifetime = new AbortController();
  readonly #sessions = new Set<string>();
  readonly #childStarts = new Set<Promise<void>>();
  #childFailure: unknown;
  #mainFrameId = "";
  readonly #subscriptions: Array<() => void> = [];
  readonly #handlers = new Map<string, Set<(params: JSONValue) => unknown>>();
  #closed = false;

  constructor(browser: Browser, connection: CdpConnection, targetId: string, sessionId: string, signal?: AbortSignal) {
    this.#browser = browser;
    this.#connection = connection;
    this.#targetId = targetId;
    this.#sessionId = sessionId;
    this.#signal = signal === undefined ? this.#lifetime.signal : AbortSignal.any([signal, this.#lifetime.signal]);
    this.#sessions.add(sessionId);
    this.context = sessionId;
  }

  async command(method: string, params: JSONValue = {}, timeout = 30): Promise<JSONValue> {
    if (this.#closed) throw new BrowserInUseError("tab is closed");
    return await this.#connection.command(method, params, this.#sessionId, timeout * 1000, this.#signal);
  }

  async send<Result>(command: CdpCommand<Result>, timeout = 30): Promise<Result> {
    if (this.#closed) throw new BrowserInUseError("tab is closed");
    if (this.#childFailure !== undefined) throw this.#childFailure;
    return await this.#connection.send(command, this.#sessionId, timeout * 1000, this.#signal);
  }

  async navigate(url: string, wait: "none" | "interactive" | "complete" = "none", timeout = 15): Promise<void> {
    validateDuration(timeout, "timeout");
    const eventName = wait === "interactive" ? Page.events.domContentEventFired : Page.events.loadEventFired;
    let unsubscribe: (() => void) | undefined;
    const event = wait === "none" ? undefined : new Promise<void>((resolve) => {
      unsubscribe = this.#connection.subscribe(eventName, () => resolve(), this.#sessionId);
    });
    try {
      const result = await this.send(Page.navigate({ url }), timeout);
      this.#mainFrameId = result.frameId;
      const errorText = jsonString(result, "errorText");
      if (errorText !== "") throw new ProtocolError(`navigation failed for ${url}: ${errorText}`);
      if (event !== undefined) {
        const controller = new AbortController();
        const abort = (): void => controller.abort(this.#signal?.reason);
        this.#signal?.addEventListener("abort", abort, { once: true });
        try { await Promise.race([event, delay(timeout * 1000, controller.signal)]); }
        finally { controller.abort(); this.#signal?.removeEventListener("abort", abort); }
      }
      if (wait === "complete") await this.ready(timeout);
    } finally {
      unsubscribe?.();
    }
  }

  async ready(timeout = 20): Promise<void> {
    await this.#waitReady(timeout, false);
  }

  async _documentReady(timeout: number): Promise<void> {
    await this.#waitReady(timeout, true);
  }

  async #waitReady(timeout: number, documentOnly: boolean): Promise<void> {
    validateDuration(timeout, "timeout");
    const deadline = performance.now() + timeout * 1000;
    while (performance.now() < deadline) {
      try {
        const state = await this.evaluate(documentOnly ? "document.readyState" : TAB_READINESS, Math.max(0, (deadline - performance.now()) / 1000));
        if (documentOnly ? state === "complete" : isRecord(state) && state.documentReady === true && ["pendingTimers", "pendingAnimationFrames", "pendingNetwork", "pendingXhr"].every((field) => state[field] === 0)) return;
      } catch (error) {
        this.#signal.throwIfAborted();
        if (error instanceof Error && /execution context|cannot find context/i.test(error.message)) continue;
        if (error instanceof Error && /timed out/i.test(error.message)) return;
        throw error;
      }
      await delay(Math.min(100, Math.max(0, deadline - performance.now())), this.#signal);
    }
  }

  async evaluate(js: string, timeout = 30): Promise<JSONValue> {
    const response = await this.send(Runtime.evaluate({
      expression: js,
      awaitPromise: true,
      returnByValue: true,
      userGesture: true,
    }), timeout);
    if (!isRecord(response)) return null;
    const details = response.exceptionDetails;
    if (details !== undefined) {
      const exception = isRecord(details) ? details.exception : undefined;
      const description = exception !== undefined && isRecord(exception) ? exception.description : undefined;
      const text = typeof description === "string" ? description : "JavaScript evaluation failed";
      throw new ProtocolError(text);
    }
    const remote = response.result;
    return remote !== undefined && isRecord(remote) && "value" in remote ? remote.value : null;
  }

  async activate(): Promise<void> {
    await this.#connection.send(Target.activateTarget({ targetId: this.#targetId }));
  }

  async close(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    this.#lifetime.abort(new BrowserInUseError("tab is closed"));
    this.clear_handlers();
    await this.#connection.send(Target.closeTarget({ targetId: this.#targetId }), undefined, 3000).catch(() => undefined);
    this.#browser._forgetTab(this);
    await Promise.allSettled(this.#childStarts);
  }

  async fetch_bytes(url: string): Promise<Uint8Array> {
    const encodedUrl = JSON.stringify(url);
    const expression = `(() => {\n${FETCH_BYTES}\nreturn __shadowdriverFetchBytes(${encodedUrl});\n})()`;
    const result = await this.evaluate(expression);
    if (typeof result !== "string") throw new ProtocolError(`fetch did not return bytes: ${url}`);
    const binary = atob(result);
    const body = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index++) body[index] = binary.charCodeAt(index);
    return body;
  }

  async get_cookies(): Promise<JSONValue[]> {
    const result = await this.send(Network.getAllCookies());
    return jsonArray(result, "cookies");
  }

  add_handler(method: string, callback: (params: JSONValue) => unknown): void {
    const mapping = eventMapping(method);
    const handlers = this.#handlers.get(method) ?? new Set();
    handlers.add(callback);
    this.#handlers.set(method, handlers);
    if (handlers.size !== 1) return;
    const unsubscribe = this.#connection.on(mapping.cdpName, (params) => {
      const converted = mapping.convert(params);
      for (const handler of [...(this.#handlers.get(method) ?? [])]) {
        try {
          const result = handler(converted);
          if (result instanceof Promise) result.catch(() => undefined);
        } catch {
          // User callbacks are isolated from protocol routing.
        }
      }
    }, this.#sessionId);
    this.#subscriptions.push(unsubscribe);
  }

  clear_handlers(): void {
    for (const unsubscribe of this.#subscriptions.splice(0)) unsubscribe();
    this.#handlers.clear();
  }

  async block_requests(patterns: readonly { protocol: string; hostname: string; pathname: string }[]): Promise<void> {
    const blockedURLs = patterns.map((pattern) => {
      if (pattern.protocol === "" || pattern.hostname === "") {
        throw new TypeError("request block patterns require protocol and hostname");
      }
      const protocol = pattern.protocol.replace(/:$/, "");
      const path = pattern.pathname === "" ? "/*" : `${pattern.pathname.replace(/^\//, "/")}*`;
      return `${protocol}://${pattern.hostname}${path}`;
    });
    await this.send(Network.setBlockedURLs({ urls: blockedURLs }));
  }

  async human_click(x: number, y: number): Promise<void> {
    await this.send(Input.dispatchMouseEvent({ type: "mouseMoved", x, y }));
    await delay(45 + Math.random() * 90);
    await this.send(Input.dispatchMouseEvent({ type: "mousePressed", x, y, button: "left", clickCount: 1 }));
    await delay(35 + Math.random() * 70);
    await this.send(Input.dispatchMouseEvent({ type: "mouseReleased", x, y, button: "left", clickCount: 1 }));
  }

  async human_scroll(target_y: number): Promise<void> {
    if (!Number.isFinite(target_y)) throw new RangeError("target_y must be finite");
    const current = await this.evaluate("window.scrollY");
    const from = typeof current === "number" ? current : 0;
    const distance = target_y - from;
    const steps = Math.max(1, Math.min(20, Math.ceil(Math.abs(distance) / 240)));
    for (let step = 1; step <= steps; step++) {
      const dy = distance / steps;
      await this.send(Input.dispatchMouseEvent({
        type: "mouseWheel",
        x: 400,
        y: 300,
        deltaX: 0,
        deltaY: dy,
      }));
      await delay(12 + Math.random() * 28);
    }
  }

  _sessionId(): string {
    return this.#sessionId;
  }

  _mainFrame(): string { return this.#mainFrameId; }
  _ownsSession(sessionId: string | undefined): boolean { return sessionId !== undefined && this.#sessions.has(sessionId); }

  async _sendInSession<Result>(sessionId: string, command: CdpCommand<Result>): Promise<Result> {
    return await this.#connection.send(command, sessionId, 30_000, this.#signal);
  }

  /** Child targets stay paused until their identity, instrumentation and request policy are installed. */
  async _trackChildren(configure: (sessionId: string, type: string) => Promise<void>): Promise<void> {
    this.#subscriptions.push(this.#connection.subscribe(Target.events.attachedToTarget, (params, parent) => {
      if (!this._ownsSession(parent)) return;
      const session = params.sessionId;
      this.#sessions.add(session);
      const task = (async () => {
        try {
          await this.#browser._prepareChild(session, params.targetInfo.type, this.#signal);
          await configure(session, params.targetInfo.type);
          await this._sendInSession(session, Target.setAutoAttach({ autoAttach: true, waitForDebuggerOnStart: true, flatten: true }));
          await this._sendInSession(session, Runtime.runIfWaitingForDebugger());
        } catch (error) {
          if (!this.#closed && !this.#signal.aborted && this.#sessions.has(session)) this.#childFailure = error;
          await this.#connection.send(Target.closeTarget({ targetId: params.targetInfo.targetId }), undefined, 3000).catch(() => undefined);
        }
      })();
      this.#childStarts.add(task);
      void task.finally(() => this.#childStarts.delete(task));
    }));
    this.#subscriptions.push(this.#connection.subscribe(Target.events.detachedFromTarget, (params, parent) => {
      if (this._ownsSession(parent)) this.#sessions.delete(params.sessionId);
    }));
    await this.send(Target.setAutoAttach({ autoAttach: true, waitForDebuggerOnStart: true, flatten: true }));
  }

  async _childrenReady(): Promise<void> {
    await Promise.all(this.#childStarts);
    if (this.#childFailure !== undefined) throw this.#childFailure;
  }

  _connection(): CdpConnection {
    return this.#connection;
  }
}

interface EventMapping {
  cdpName: string;
  convert(params: JSONValue): JSONValue;
}

function eventMapping(name: string): EventMapping {
  switch (name) {
    case "network.beforeRequestSent":
      return {
        cdpName: "Network.requestWillBeSent",
        convert: (params) => ({
          request: isRecord(params) ? params.request ?? {} : {},
          initiator: isRecord(params) ? params.initiator ?? {} : {},
          timestamp: isRecord(params) ? params.timestamp ?? 0 : 0,
        }),
      };
    case "network.responseStarted":
      return {
        cdpName: "Network.responseReceived",
        convert: (params) => ({
          request: isRecord(params) ? params.request ?? {} : {},
          response: isRecord(params) ? params.response ?? {} : {},
          resourceType: isRecord(params) ? params.type ?? "" : "",
        }),
      };
    case "network.responseCompleted":
      return {
        cdpName: "Network.loadingFinished",
        convert: (params) => ({
          request: isRecord(params) ? { requestId: params.requestId ?? "" } : {},
          timestamp: isRecord(params) ? params.timestamp ?? 0 : 0,
        }),
      };
    case "network.fetchError":
      return {
        cdpName: "Network.loadingFailed",
        convert: (params) => ({
          request: isRecord(params) ? { requestId: params.requestId ?? "" } : {},
          error: isRecord(params) ? params.errorText ?? "" : "",
          canceled: isRecord(params) ? params.canceled ?? false : false,
        }),
      };
    default:
      return { cdpName: name, convert: (params) => params };
  }
}

export class BrowserSessionContext {
  #pair: [Browser, Tab] | undefined;
  #opening: Promise<[Browser, Tab]> | undefined;
  #closing: Promise<void> | undefined;

  constructor(readonly options: BrowserConnectOptions = {}, readonly terminate = true) {}

  async enter(): Promise<[Browser, Tab]> {
    await this.#closing;
    if (this.#pair !== undefined) return this.#pair;
    this.#opening ??= ensure_browser(this.options);
    try { this.#pair = await this.#opening; return this.#pair; }
    finally { this.#opening = undefined; }
  }

  async close(): Promise<void> {
    if (this.#closing !== undefined) return await this.#closing;
    this.#closing = this.#close();
    try { await this.#closing; }
    finally { this.#closing = undefined; }
  }

  async #close(): Promise<void> {
    await this.#opening?.catch(() => undefined);
    const pair = this.#pair;
    this.#pair = undefined;
    if (pair === undefined) return;
    await pair[1].close();
    await pair[0].close(this.terminate);
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }
}

export async function ensure_browser(options: BrowserConnectOptions = {}): Promise<[Browser, Tab]> {
  const browser = await Browser.connect(options);
  try { return [browser, await browser.new_tab(undefined, options.stealth ?? true)]; }
  catch (error) { await browser.close(true); throw error; }
}

export function browser_session(options: BrowserConnectOptions & { terminate?: boolean } = {}): BrowserSessionContext {
  const { terminate = true, ...browserOptions } = options;
  return new BrowserSessionContext(browserOptions, terminate);
}

export async function navigate(tab: Tab, url: string, timeout = 15): Promise<void> {
  await tab.navigate(url, "none", timeout);
}

export async function fetch_bytes(tab: Tab, url: string): Promise<Uint8Array> {
  return await tab.fetch_bytes(url);
}

export async function human_click(tab: Tab, x: number, y: number): Promise<void> {
  await tab.human_click(x, y);
}

export async function human_scroll(tab: Tab, target_y: number): Promise<void> {
  await tab.human_scroll(target_y);
}

export async function think(min_s = 1.5, max_s = 5): Promise<void> {
  validateDuration(min_s, "min_s");
  validateDuration(max_s, "max_s");
  const upper = Math.max(min_s, max_s);
  await delay((min_s + Math.random() * (upper - min_s)) * 1000);
}

export async function sleep(ms: number): Promise<void> {
  validateDuration(ms, "ms");
  await delay(ms);
}

export async function profile_process_commands(profileDir?: string): Promise<string[]> {
  const profile = expandHome(profileDir ?? await default_profile_dir());
  if (Deno.build.os === "windows") return [];
  const result = await new Deno.Command("ps", { args: ["ax", "-o", "pid=,command="], stdout: "piped", stderr: "null" }).output();
  if (!result.success) return [];
  const text = new TextDecoder().decode(result.stdout);
  const escapedProfile = profile.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const argument = new RegExp(`\\s--user-data-dir(?:=|\\s+)(?:${escapedProfile}|"${escapedProfile}"|'${escapedProfile}')(?=$|\\s+--)`);
  return text.split("\n").filter((line) => {
    const command = line.trim().replace(/^\d+\s+/, "");
    const binary = command.split(/\s+--/, 1)[0] ?? "";
    return /(?:^|\/)(?:google chrome|chrome|chromium)(?: helper(?: \([^)]*\))?)?"?$/i.test(binary) && argument.test(command);
  });
}

export async function browser_log_tail(lines = 40, profileDir?: string): Promise<string> {
  if (!Number.isSafeInteger(lines) || lines < 0) throw new RangeError("lines must be a nonnegative integer");
  const profile = expandHome(profileDir ?? await default_profile_dir());
  for (const name of ["chromium.log", "chrome_debug.log", "chrome.log"]) {
    const path = `${profile}/${name}`;
    try {
      const content = await Deno.readTextFile(path);
      return content.split("\n").slice(-lines).join("\n");
    } catch {
      // Try the next known Chromium log name.
    }
  }
  return "";
}

export async function kill(profileDir?: string): Promise<void> {
  const profile = expandHome(profileDir ?? await default_profile_dir());
  for (const line of await profile_process_commands(profile)) {
    const pid = Number(line.trim().split(/\s+/, 1)[0]);
    if (Number.isSafeInteger(pid) && pid > 0 && pid !== Deno.pid) {
      try {
        Deno.kill(pid, "SIGTERM");
      } catch {
        // The process may exit between the process listing and signal.
      }
    }
  }
  await Deno.remove(profileRecordPath(profile)).catch(() => undefined);
}

export async function launch_browser_window(
  profileDir?: string,
  binary?: string,
  url = "about:blank",
  extraArgs: readonly string[] = [],
  activate = true,
): Promise<void> {
  const profile = expandHome(profileDir ?? await default_profile_dir());
  const executable = binary ?? await default_chromium_binary();
  await Deno.mkdir(profile, { recursive: true });
  const args = [
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    ...extraArgs,
    url,
  ];
  new Deno.Command(executable, { args, stdin: "null", stdout: "null", stderr: "null" }).spawn();
  await Deno.writeTextFile(`${profile}/browser-launched`, `${Date.now()}\n`);
  if (activate && Deno.build.os === "darwin") {
    await new Deno.Command("open", { args: ["-a", executable], stdout: "null", stderr: "null" }).output();
  }
}

export async function wait_browser_window_exit(
  profileDir?: string,
  poll_interval = 1,
  startup_timeout = 20,
): Promise<void> {
  validateDuration(poll_interval, "poll_interval");
  validateDuration(startup_timeout, "startup_timeout");
  const profile = expandHome(profileDir ?? await default_profile_dir());
  const launchedAt = await Deno.stat(`${profile}/browser-launched`).then((info) => info.mtime?.getTime() ?? Date.now()).catch(() => undefined);
  const started = Date.now();
  let observed = false;
  while (true) {
    const processes = await profile_process_commands(profile);
    observed ||= processes.length > 0;
    if (observed && processes.length === 0) return;
    if (!observed && Date.now() - started > startup_timeout * 1000) {
      throw new BrowserCrashedError("browser window did not start before the startup timeout");
    }
    if (launchedAt !== undefined && !observed && Date.now() - launchedAt > startup_timeout * 1000) {
      throw new BrowserCrashedError("browser window exited before it could be observed");
    }
    await delay(Math.max(10, poll_interval * 1000));
  }
}

async function hashDirectory(root: string): Promise<string> {
  const entries: Array<{ path: string; bytes: Uint8Array }> = [];
  async function walk(dir: string): Promise<void> {
    for await (const entry of Deno.readDir(dir)) {
      const path = `${dir}/${entry.name}`;
      if (entry.isDirectory) await walk(path);
      else if (entry.isFile) entries.push({ path: path.slice(root.length + 1), bytes: await Deno.readFile(path) });
    }
  }
  await walk(root);
  entries.sort((left, right) => left.path.localeCompare(right.path));
  const encoder = new TextEncoder();
  const parts: Uint8Array[] = [];
  for (const entry of entries) {
    parts.push(encoder.encode(`${entry.path}\0`), entry.bytes, new Uint8Array([0]));
  }
  const length = parts.reduce((total, part) => total + part.length, 0);
  const joined = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) {
    joined.set(part, offset);
    offset += part.length;
  }
  return await sha256Hex(joined);
}

export function isBrowserError(error: unknown): error is BrowserInUseError | BrowserCrashedError {
  return error instanceof BrowserInUseError || error instanceof BrowserCrashedError;
}

export function ignoredBrowserError(error: unknown): Error {
  return asError(error, "browser operation failed");
}

async function stopChild(child: Deno.ChildProcess): Promise<void> {
  try { child.kill("SIGTERM"); } catch { /* The owned process may have already exited. */ }
  const controller = new AbortController();
  try {
    await Promise.race([child.status, delay(3000, controller.signal).then(() => {
      try { child.kill("SIGKILL"); } catch { /* The process may exit before the signal. */ }
    })]);
    await child.status;
  } finally { controller.abort(); }
}
