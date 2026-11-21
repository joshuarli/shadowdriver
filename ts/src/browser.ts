import { execFile, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { promisify } from "node:util";
import { lstat, mkdir, mkdtemp, open, readFile, readdir, realpath, rename, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { once } from "node:events";
import { createServer } from "node:net";
import type { FileHandle } from "node:fs/promises";
import type { Readable } from "node:stream";
import { resolveEndpointWithRetry } from "./browser_discovery.ts";
import {
  BackendError,
  BrowserCrashedError,
  BrowserError,
  BrowserIdentityMode,
  BrowserInstrumentation,
  NativeCompatibilityMode,
  BrowserInUseError,
  ChromiumStartupEnvironment,
  ProtocolError,
  UblockError,
} from "./types.ts";
import type { BrowserIdentityMode as BrowserIdentityModeType, BrowserProvenance, ChromiumProcessStats, ChromiumTabStats, JSONValue } from "./types.ts";
import { defaultUblockDownloadOptions, ensureUblockOrigin } from "./ublock.ts";
import { captureBuildHash, captureComponent, compareUtf8, extensionProvenance, launchPolicyHash } from "./provenance.ts";
import { SHADOWDRIVER_VERSION } from "./version.ts";
import {
  CdpConnection,
  CdpConnectionRegistry,
  asError,
  delay,
  isRecord,
  jsonArray,
  jsonString,
  validateDuration,
} from "./cdp.ts";
import type { LaunchOptions } from "./cdp.ts";
import { Browser as BrowserProtocol, Emulation, Input, Memory, Network, Page, Runtime, SystemInfo, Target } from "./protocol.generated.ts";
import type { CdpCommand } from "./protocol.ts";
import { DOCUMENT_START, FETCH_BYTES, FINAL_READINESS, FORCE_LAZY, POOL_STEALTH, PRE_CAPTURE, PRELOAD, SCROLL, TAB_READINESS } from "./browser_scripts.generated.ts";
import { nodeProcess } from "./node_process.ts";
import type { ManagedProcess } from "./node_process.ts";

export const DEFAULT_USER_AGENT =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36";

const execFileAsync = promisify(execFile);

async function bctlCommand(...args: string[]): Promise<string> {
  try { return (await execFileAsync("bctl", args, { timeout: 180_000 })).stdout; }
  catch (error) {
    if (typeof error === "object" && error !== null && "code" in error && error.code === "ENOENT") {
      throw new BackendError("cannot run bctl: not found on PATH; run make setup, or set SHADOWDRIVER_CHROMIUM_BINARY to use native Chromium", { cause: error });
    }
    const detail = typeof error === "object" && error !== null && "stdout" in error && typeof error.stdout === "string" ? error.stdout : String(error);
    throw new BackendError(`bctl ${args[0]} failed: ${detail}`, { cause: error });
  }
}

async function stopBctl(name: string): Promise<void> {
  await bctlCommand("down", name, "--json");
  await bctlCommand("rm", name, "--json");
}

const PROFILE_RECORD = ".shadowdriver-session.json";
const EXTENSION_TARGET_TIMEOUT_MS = 5_000;
const EXTENSION_TARGET_POLL_INTERVAL_MS = 100;

function waitTimeoutError(condition: string, timeout: number): BrowserError {
  return new BrowserError("timeout", `${condition} timed out after ${timeout}s`, undefined, undefined, undefined, "chromium");
}

interface ProfileRecord {
  pid: number;
  port: number;
}

export const BROWSER_CHROMIUM_SNAPSHOT = Symbol("browser chromium snapshot");
export const BROWSER_LIVE_SNAPSHOT = Symbol("browser live snapshot");
export const BROWSER_NEW_TAB_WITH_STARTUP_TELEMETRY = Symbol("browser new tab startup telemetry");
const TAB_STATS = Symbol("tab chromium stats");

interface BrowserRecoveryState {
  readonly owned: boolean;
  readonly process_exited: boolean;
  readonly connection_closed: boolean;
  readonly reconnect: () => Promise<boolean>;
}

const browser_recovery_states = new WeakMap<Browser, BrowserRecoveryState>();

export function browser_recovery_state(browser: Browser): BrowserRecoveryState {
  const state = browser_recovery_states.get(browser);
  if (state === undefined) throw new Error("browser recovery state is unavailable");
  return state;
}

type TabStartupStage = "target_create" | "websocket_connect" | "target_attach" | "target_preparation";
type TabStartupTelemetry = (stage: TabStartupStage, elapsedNs: number) => void;

export interface BrowserChromiumSnapshot {
  readonly target_count: number;
  readonly page_target_count: number;
  readonly worker_target_count: number;
  readonly open_fd_count: number | undefined;
  readonly processes: readonly ChromiumProcessStats[];
  readonly tabs: readonly ChromiumTabStats[];
}

export interface BrowserLiveSnapshot {
  readonly browser_pid: number | undefined;
  readonly browser_cpu_seconds: number | undefined;
  readonly browser_rss_bytes: number | undefined;
  readonly browser_process_count: number;
  readonly browser_process_cpu_seconds: number | undefined;
  readonly browser_process_rss_bytes: number | undefined;
}

interface ProcessSnapshot {
  readonly parent_pid: number;
  readonly cpu_seconds: number | undefined;
  readonly rss_bytes: number | undefined;
}

function whole_u64(value: number): number | undefined {
  return Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}

function parse_process_time(value: string): number | undefined {
  const [duration, fractional = "0"] = value.split(".");
  if (duration === undefined) return undefined;
  const daySplit = duration.split("-");
  const days = daySplit.length === 2 ? Number(daySplit[0]) : 0;
  const clock = daySplit.at(-1)?.split(":").map(Number);
  if (clock === undefined || clock.some((part) => !Number.isFinite(part)) || !Number.isFinite(days)) return undefined;
  const seconds = clock.at(-1) ?? 0;
  const minutes = clock.length > 1 ? clock.at(-2)! : 0;
  const hours = clock.length > 2 ? clock.at(-3)! : 0;
  const subsecond = Number(`0.${fractional}`);
  const result = days * 86_400 + hours * 3600 + minutes * 60 + seconds + subsecond;
  return Number.isFinite(result) ? result : undefined;
}

async function process_snapshot(): Promise<Map<number, ProcessSnapshot> | undefined> {
  let output;
  try {
    output = await nodeProcess.command_output("ps", ["ax", "-o", "pid=,ppid=,time=,rss="]);
  } catch (error) {
    if (hasSystemCode(error, ["ENOENT", "EACCES", "EPERM"])) return undefined;
    throw error;
  }
  if (!output.success) return undefined;
  return parse_process_table(new TextDecoder().decode(output.stdout));
}

export function parse_process_table(content: string): Map<number, ProcessSnapshot> {
  const result = new Map<number, ProcessSnapshot>();
  for (const line of content.split("\n")) {
    const fields = line.trim().split(/\s+/);
    if (fields.length !== 4) continue;
    const [rawPid, rawParent, rawCpu, rawRss] = fields;
    const pid = Number(rawPid);
    const parent = Number(rawParent);
    const rss = Number(rawRss);
    if (!Number.isSafeInteger(pid) || pid <= 0 || !Number.isSafeInteger(parent) || parent < 0) continue;
    result.set(pid, {
      parent_pid: parent,
      cpu_seconds: parse_process_time(rawCpu ?? ""),
      rss_bytes: Number.isSafeInteger(rss) && rss >= 0 ? rss * 1024 : undefined,
    });
  }
  return result;
}

export function process_tree(rootPid: number, processes: ReadonlyMap<number, ProcessSnapshot>): Map<number, ProcessSnapshot> {
  const tree = new Map<number, ProcessSnapshot>();
  const pending = [rootPid];
  while (pending.length > 0) {
    const parent = pending.shift();
    if (parent === undefined || tree.has(parent)) continue;
    const process = processes.get(parent);
    if (process === undefined) continue;
    tree.set(parent, process);
    for (const [pid, candidate] of processes) if (candidate.parent_pid === parent && !tree.has(pid)) pending.push(pid);
  }
  return tree;
}

async function open_fd_count(): Promise<number | undefined> {
  let count = 0;
  try {
    count = (await readdir("/dev/fd")).length;
  } catch (error) {
    if (hasSystemCode(error, ["ENOENT", "EACCES", "EPERM"])) return undefined;
    throw error;
  }
  return count;
}

export function rejectBctlFileUrl(url: string): void {
  if (url.toLowerCase().startsWith("file:")) throw new BackendError("bctl cannot access host file URLs; set SHADOWDRIVER_CHROMIUM_BINARY or select the native backend");
}

export function bctlUnsupportedOptions(requested: readonly (readonly [string, boolean])[]): string | undefined {
  const names = requested.filter(([, set]) => set).map(([name]) => name);
  return names.length === 0 ? undefined : `bctl cannot use ${names.join(", ")}; set SHADOWDRIVER_CHROMIUM_BINARY or select the native backend`;
}

export interface BrowserConnectOptions extends LaunchOptions {
  backend?: "bctl" | "native";
  headless?: boolean;
  persistent?: boolean;
  identity_mode?: BrowserIdentityModeType;
  instrumentation?: BrowserInstrumentation;
  native_compatibility?: NativeCompatibilityMode;
  stealth?: boolean;
  extensions?: readonly string[];
  user_agent?: string;
  locale?: string;
  timezone_id?: string;
  load_deferred_before_frames?: boolean;
  collect_assets?: boolean;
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
  return stat(path).then((info) => info.isDirectory()).catch(() => false);
}

function isFile(path: string): Promise<boolean> {
  return stat(path).then((info) => info.isFile()).catch(() => false);
}

function hasSystemCode(error: unknown, codes: readonly string[]): boolean {
  return typeof error === "object" && error !== null && "code" in error && typeof error.code === "string" && codes.includes(error.code);
}

// A child that closed before its setup finished can make no further requests.
// Chromium rejects commands addressed to a destroyed session or target with
// "No session with given id" / "No target with given id"; a closed connection
// fails the render elsewhere, so setup treats it as gone too.
function childTargetGone(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error);
  return /no (session|target) with given id/i.test(message)
    || /CDP (connection is closed|connection closed|WebSocket (closed|failed))/.test(message);
}

function expandHome(path: string): string {
  if (path === "~" || path.startsWith("~/")) {
    const home = process.env.HOME;
    if (home !== undefined) return `${home}${path.slice(1)}`;
  }
  return path;
}

export async function default_chromium_binary(): Promise<string> {
  const explicit = process.env.SHADOWDRIVER_CHROMIUM_BINARY;
  if (explicit !== undefined && explicit !== "") return explicit;
  const candidates = process.platform === "darwin"
    ? [
      "/Applications/Chromium.app/Contents/MacOS/Chromium",
      "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
      "/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary",
      "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ]
    : process.platform === "linux"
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
  const path = process.env.PATH ?? "";
  const names = ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "chrome", "microsoft-edge"];
  for (const directory of path.split(delimiter)) {
    if (directory === "") continue;
    for (const name of names) {
      const candidate = `${directory}/${name}`;
      if (await isFile(candidate)) return candidate;
    }
  }
  return candidates[0] ?? "chromium";
}

export async function default_profile_dir(): Promise<string> {
  const home = process.env.HOME ?? process.cwd();
  return `${home}/.cache/shadowdriver/chromium-profile`;
}

function profileRecordPath(profileDir: string): string {
  return `${profileDir}/${PROFILE_RECORD}`;
}

async function readProfileRecord(profileDir: string): Promise<ProfileRecord | undefined> {
  try {
  const value: unknown = JSON.parse(await readFile(profileRecordPath(profileDir), "utf8"));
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
  await writeFile(tempPath, JSON.stringify(record));
  await rename(tempPath, profileRecordPath(profileDir));
}

async function allocatePort(): Promise<number> {
  const listener = createServer();
  listener.listen(0, "127.0.0.1");
  await once(listener, "listening");
  const address = listener.address();
  const closed = once(listener, "close");
  listener.close();
  await closed;
  if (address === null || typeof address === "string") throw new BackendError("free port lookup returned a non-TCP address");
  return address.port;
}

export function chromium_args(
  profileDir: string,
  port: number,
  headless: boolean,
  httpOnly: boolean,
  extensions: readonly string[],
  keepBrowserExtensions = false,
  identityMode: BrowserIdentityModeType = BrowserIdentityMode.EMULATED,
): string[] {
  const isMacOS = process.platform === "darwin";
  const browserNativeMac = isMacOS && identityMode === BrowserIdentityMode.BROWSER_NATIVE;
  const args: string[] = [];
  if (headless) {
    args.push("--headless=new");
    if (!browserNativeMac) args.push("--disable-gpu");
    args.push(browserNativeMac ? "--window-size=1920,1080" : "--window-size=1680,1050");
  } else {
    args.push("--start-maximized");
  }
  const features = "Translate,DialMediaRouteProvider,MediaRouter,OptimizationHints,GlobalMediaControls,PaintHolding,AvoidUnnecessaryBeforeUnloadCheckSync";
  const extensionDisabledFeatures = keepBrowserExtensions
    ? ""
    : extensions.length === 0
    ? ",ExtensionManifestV2Disabled"
    : ",ExtensionManifestV2Disabled,ExtensionDisableUnsupportedDeveloper";
  const disabledFeatures = `${features}${httpOnly ? ",HttpsUpgrades" : ""}${extensionDisabledFeatures}`;
  args.push(
    `--remote-debugging-port=${port}`,
    "--remote-debugging-address=127.0.0.1",
    `--user-data-dir=${profileDir}`,
    "--no-first-run",
    "--no-default-browser-check",
  );
  if (!browserNativeMac) args.push("--disable-blink-features=AutomationControlled");
  if (isMacOS) args.push("--use-mock-keychain");
  args.push(`--disable-features=${disabledFeatures}`);
  if (!browserNativeMac) args.push("--allow-running-insecure-content");
  args.push(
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
  const rendererLimit = process.env.SHADOWDRIVER_RENDERER_PROCESS_LIMIT;
  if (rendererLimit !== undefined && /^\d+$/.test(rendererLimit) && Number(rendererLimit) > 0) {
    args.push(`--renderer-process-limit=${rendererLimit}`);
  }
  args.push("about:blank");
  return args;
}

function applyNativeCompatibility(args: string[], identity: BrowserIdentityModeType, mode: NativeCompatibilityMode): string[] {
  if (mode === NativeCompatibilityMode.ENABLED) {
    if (process.platform !== "darwin" || identity !== BrowserIdentityMode.BROWSER_NATIVE) throw new BackendError("native compatibility requires macOS BrowserNative identity");
    args.push("--native-automation-compatibility");
  }
  return args;
}

async function verifyNativeCompatibility(connection: CdpConnection, mode: NativeCompatibilityMode): Promise<void> {
  if (mode === NativeCompatibilityMode.DISABLED) return;
  if (process.platform !== "darwin") throw new BackendError("native compatibility requires macOS");
  const target = await connection.send(Target.createTarget({ url: "about:blank" }));
  try {
    const attached = await connection.send(Target.attachToTarget({ targetId: target.targetId, flatten: true }));
    await connection.send(Emulation.setAutomationOverride({ enabled: true }), attached.sessionId);
    const result = await connection.send(Runtime.evaluate({ expression: "navigator.webdriver === false && !navigator.userAgent.includes('Headless')", returnByValue: true }), attached.sessionId);
    if (result.result.value !== true) throw new BackendError("native compatibility is not active: Chromium may not support --native-automation-compatibility");
  } catch (error) {
    try {
      await connection.send(Target.closeTarget({ targetId: target.targetId }));
    } catch (cleanupError) {
      console.error("native compatibility probe target cleanup failed:", cleanupError);
    }
    throw error;
  }
  await connection.send(Target.closeTarget({ targetId: target.targetId }));
}

async function rejectLiveProfile(profile: string): Promise<void> {
  let processes;
  try {
    processes = await process_command_rows();
  } catch (cause) {
    throw new BackendError("cannot verify browser profile ownership before launch", { cause });
  }
  if (processes === undefined) throw new BackendError("cannot verify browser profile ownership before launch");
  if (processes.some(process => is_profile_browser_root(process.command, profile))) {
    throw new BackendError("profile has a live browser without compatible managed reuse; attach explicitly or close it first");
  }
}

async function validateManagedLaunch(record: ProfileRecord, profile: string, binary: string, args: readonly string[]): Promise<void> {
  const expectedBinary = await realpath(binary);
  if ([expectedBinary,...args].some(value=>/\s/.test(value))) throw new BackendError("cannot verify warm browser launch arguments containing whitespace; close it explicitly first");
  const rows = await process_command_rows();
  const process = rows?.find(row=>row.pid===record.pid);
  if (process === undefined || !is_profile_browser_root(process.command,profile) || process.command !== [expectedBinary,...args].join(" ")) {
    throw new BackendError("managed browser executable or launch policy differs or cannot be verified; close the warm browser explicitly before changing policy");
  }
}

export async function chromium_startup_environment(options: {
  profile_root?: string;
  binary?: string;
  headless?: boolean;
  http_only?: boolean;
  identity_mode?: BrowserIdentityModeType;
  native_compatibility?: NativeCompatibilityMode;
  ublock?: boolean;
  keep_browser_extensions?: boolean;
  extensions?: readonly string[];
} = {}): Promise<ChromiumStartupEnvironment> {
  const profileRoot = expandHome(options.profile_root ?? `${process.env.HOME ?? process.cwd()}/.cache/shadowdriver`);
  await mkdir(profileRoot, { recursive: true });
  const profileDir = `${profileRoot}/profile`;
  await mkdir(profileDir, { recursive: true });
  const extensions = [...(options.extensions ?? [])];
  if ((options.ublock ?? true) && !(options.keep_browser_extensions ?? false)) {
    extensions.unshift(await ensure_ublock_origin());
  }
  const port = await allocatePort();
  const headless = options.headless ?? true;
  const httpOnly = options.http_only ?? false;
  const identityMode = options.identity_mode ?? BrowserIdentityMode.EMULATED;
  return new ChromiumStartupEnvironment({
    binary: options.binary ?? await default_chromium_binary(),
    profile_dir: profileDir,
    port,
    headless,
    http_only: httpOnly,
    identity_mode: identityMode,
    native_compatibility: options.native_compatibility ?? NativeCompatibilityMode.DISABLED,
    extensions,
    args: applyNativeCompatibility(chromium_args(profileDir, port, headless, httpOnly, extensions, options.keep_browser_extensions ?? false, identityMode),identityMode,options.native_compatibility ?? NativeCompatibilityMode.DISABLED),
  });
}

export async function ensure_ublock_origin(): Promise<string> {
  const root = process.env.SHADOWDRIVER_CACHE_DIR ??
    (process.env.HOME === undefined ? undefined : `${process.env.HOME}/.cache/shadowdriver`);
  if (root === undefined) throw new UblockError("HOME is not set; cannot locate shadowdriver cache directory");
  return await ensureUblockOrigin(defaultUblockDownloadOptions(root));
}

async function connectToBrowser(controlUrl: string, metrics: CdpConnectionRegistry): Promise<CdpConnection> {
  const endpoint = await resolveEndpointWithRetry(controlUrl, 15_000);
  return await CdpConnection.connect(endpoint, 15_000, metrics);
}

async function extension_has_background_target(extensionPath: string): Promise<boolean> {
  const manifestPath = `${extensionPath}/manifest.json`;
  let manifestText: string;
  try {
    manifestText = await readFile(manifestPath, "utf8");
  } catch (error) {
    throw new BackendError(`read extension manifest ${manifestPath}: ${String(error)}`);
  }
  let manifest: JSONValue;
  try {
    manifest = JSON.parse(manifestText);
  } catch (error) {
    throw new BackendError(`parse extension manifest ${manifestPath}: ${String(error)}`);
  }
  const background = isRecord(manifest) && manifest.background !== undefined && isRecord(manifest.background)
    ? manifest.background
    : undefined;
  return background !== undefined && (
    typeof background.page === "string" && background.page.length > 0 ||
    typeof background.service_worker === "string" && background.service_worker.length > 0 ||
    Array.isArray(background.scripts) && background.scripts.length > 0
  );
}

async function require_extension_target(
  connection: CdpConnection,
  profileDir: string,
  extensions: readonly string[],
): Promise<void> {
  let hasBackgroundTarget = false;
  for (const extensionPath of extensions) {
    if (await extension_has_background_target(extensionPath)) hasBackgroundTarget = true;
  }
  if (!hasBackgroundTarget) return;

  const deadline = performance.now() + EXTENSION_TARGET_TIMEOUT_MS;
  let lastError: unknown;
  while (true) {
    try {
      const remaining = Math.max(1, deadline - performance.now());
      const { targetInfos } = await connection.send(Target.getTargets(), undefined, remaining);
      if (targetInfos.some((target) => target.url.startsWith("chrome-extension://"))) return;
    } catch (error) {
      lastError = error;
    }
    if (performance.now() >= deadline) break;
    await delay(EXTENSION_TARGET_POLL_INTERVAL_MS);
  }
  const detail = lastError === undefined ? "" : ` (${String(lastError)})`;
  throw new BackendError(
    `Chromium started with extensions, but no active chrome-extension target appeared for profile ${profileDir}${detail}`,
  );
}

async function connectToBrowserWithExtensions(
  controlUrl: string,
  profileDir: string,
  extensions: readonly string[],
  metrics: CdpConnectionRegistry,
): Promise<CdpConnection> {
  const connection = await connectToBrowser(controlUrl, metrics);
  try {
    await require_extension_target(connection, profileDir, extensions);
    return connection;
  } catch (error) {
    connection.close();
    throw error;
  }
}

async function record_tab_startup_stage<Result>(telemetry: TabStartupTelemetry | undefined, stage: TabStartupStage, operation: () => Promise<Result>): Promise<Result> {
  const startedAt = performance.now();
  try {
    return await operation();
  } finally {
    if (telemetry !== undefined) telemetry(stage, Math.max(0, Math.round((performance.now() - startedAt) * 1_000_000)));
  }
}

export class Browser {
  readonly profile_dir: string;
  #connection: CdpConnection;
  readonly #cdpMetrics: CdpConnectionRegistry;
  readonly #connections = new Set<CdpConnection>();
  readonly #controlUrl: string;
  readonly #child: ManagedProcess | undefined;
  readonly #bctlName: string | undefined;
  #bctlReleased = false;
  readonly #profile_record: ProfileRecord | undefined;
  readonly #temporaryProfile: boolean;
  readonly #tabs = new Set<Tab>();
  readonly #options: BrowserConnectOptions;
  #childExited = false;
  #closed = false;

  private constructor(
    connection: CdpConnection,
    cdpMetrics: CdpConnectionRegistry,
    profileDir: string,
    options: BrowserConnectOptions,
    controlUrl: string,
    child?: ManagedProcess,
    record?: ProfileRecord,
    temporaryProfile = false,
    bctlName?: string,
  ) {
    this.#connection = connection;
    this.#cdpMetrics = cdpMetrics;
    this.#connections.add(connection);
    this.#controlUrl = controlUrl;
    this.profile_dir = profileDir;
    this.#options = {
      ...options,
      ...(options.startup_environment === undefined ? {} : {
        headless: options.startup_environment.headless,
        http_only: options.startup_environment.http_only,
      }),
      extensions: [...(options.startup_environment?.extensions ?? options.extensions ?? [])],
    };
    this.#child = child;
    this.#bctlName = bctlName;
    this.#profile_record = record;
    this.#temporaryProfile = temporaryProfile;
    if (child !== undefined) {
      void child.status.then(() => { this.#childExited = true; }, () => { this.#childExited = true; });
    }
    const browser = this;
    browser_recovery_states.set(this, {
      get owned() { return browser.#child !== undefined; },
      get process_exited() { return browser.#child !== undefined && browser.#childExited; },
      get connection_closed() { return browser.#connection.closed; },
      reconnect: () => browser.#reconnect(),
    });
  }

  static async connect(options: BrowserConnectOptions = {}): Promise<Browser> {
    const identityMode = options.identity_mode ?? BrowserIdentityMode.EMULATED;
    if (options.startup_environment !== undefined && (options.startup_environment.identity_mode !== identityMode || options.startup_environment.native_compatibility !== (options.native_compatibility ?? NativeCompatibilityMode.DISABLED))) {
      throw new BackendError(
        `Chromium startup identity mode (${options.startup_environment.identity_mode}) does not match connection identity mode (${identityMode})`,
      );
    }
    if (options.instrumentation === BrowserInstrumentation.PASSIVE && identityMode === BrowserIdentityMode.EMULATED && (options.stealth ?? true)) {
      throw new BackendError("passive automation requires BrowserNative identity or stealth=false");
    }
    const cdpMetrics = new CdpConnectionRegistry();
    const backend = options.backend ?? ((options.binary || process.env.SHADOWDRIVER_CHROMIUM_BINARY || options.startup_environment) ? "native" : "bctl");
    const bctl = options.control_url === undefined && backend === "bctl";
    let binary = bctl ? "" : options.binary ?? await default_chromium_binary();
    let profileDir = bctl ? "" : expandHome(options.profile_dir ?? await default_profile_dir());
    let child: ManagedProcess | undefined;
    let record: ProfileRecord | undefined;
    let controlUrl = options.control_url;
    let temporaryProfile = false;
    let bctlName: string | undefined;
    if (bctl) {
      const message = bctlUnsupportedOptions([
        ["a host binary", options.binary !== undefined],
        ["a host startup environment", options.startup_environment !== undefined],
        ["a host profile directory", options.profile_dir !== undefined],
        ["host extensions", (options.extensions?.length ?? 0) > 0],
        ["http_only", options.http_only === true],
        ["SHADOWDRIVER_RENDERER_PROCESS_LIMIT", Boolean(process.env.SHADOWDRIVER_RENDERER_PROCESS_LIMIT)],
        ["native_compatibility", (options.native_compatibility ?? NativeCompatibilityMode.DISABLED) !== NativeCompatibilityMode.DISABLED],
      ]);
      if (message !== undefined) throw new BackendError(message);
    }

    applyNativeCompatibility([],identityMode,options.native_compatibility??NativeCompatibilityMode.DISABLED);

    try {
      if (bctl) {
        bctlName = `sd-${process.pid}-${randomUUID().replaceAll("-", "").slice(0, 16)}`;
        await bctlCommand("up", bctlName, "--profile", bctlName, options.headless === false ? "--headed" : "--headless", "--allow-private", "127.0.0.1/32", "--json");
        const result: unknown = JSON.parse(await bctlCommand("cdp-url", bctlName, "--json"));
        if (typeof result !== "object" || result === null || !("url" in result) || typeof result.url !== "string" || result.url.length === 0) throw new BackendError("bctl cdp-url returned an invalid response");
        controlUrl = result.url;
      }
      if (options.startup_environment !== undefined) {
        const environment = options.startup_environment;
        binary = environment.binary;
        profileDir = environment.profile_dir;
        await mkdir(profileDir, { recursive: true });
        if (environment.args.some((argument) => argument.startsWith("--load-extension="))) {
          await enable_extension_developer_mode(profileDir);
        }
        await rejectLiveProfile(profileDir);
        child = await spawnChromium(binary, [...environment.args]);
        record = { pid: child.pid, port: environment.port };
        controlUrl = environment.control_url;
      } else if (controlUrl === undefined) {
        const persistent = options.persistent ?? true;
        if (!persistent && options.profile_dir === undefined) {
          profileDir = await mkdtemp(join(tmpdir(), "shadowdriver-profile-"));
          temporaryProfile = true;
        }
        await mkdir(profileDir, { recursive: true });
        const saved = persistent && !options.fresh_browser ? await readProfileRecord(profileDir) : undefined;
        if (saved !== undefined) {
          const expectedArgs=applyNativeCompatibility(chromium_args(profileDir,saved.port,options.headless??true,options.http_only??false,options.extensions??[],false,identityMode),identityMode,options.native_compatibility??NativeCompatibilityMode.DISABLED);
          await validateManagedLaunch(saved,profileDir,binary,expectedArgs);
          const savedControlUrl = `http://127.0.0.1:${saved.port}`;
          let connection: CdpConnection | undefined;
          try {
              connection = await connectToBrowser(savedControlUrl, cdpMetrics);
          } catch {
            await rm(profileRecordPath(profileDir), { force: true }).catch(() => undefined);
          }
          if (connection !== undefined) {
            try {
              await require_extension_target(connection, profileDir, options.extensions ?? []);
              await verifyNativeCompatibility(connection, options.native_compatibility ?? NativeCompatibilityMode.DISABLED);
            } catch (error) {
              connection.close();
              throw error;
            }
            return new Browser(connection, cdpMetrics, profileDir, options, savedControlUrl, undefined, saved);
          }
        }

        const port = await allocatePort();
        const extensions = [...(options.extensions ?? [])];
        const args = chromium_args(
          profileDir,
          port,
          options.headless ?? true,
          options.http_only ?? false,
          extensions,
          false,
          identityMode,
        );
        applyNativeCompatibility(args,identityMode,options.native_compatibility??NativeCompatibilityMode.DISABLED);
        if (args.some((argument) => argument.startsWith("--load-extension="))) {
          await enable_extension_developer_mode(profileDir);
        }
        await rejectLiveProfile(profileDir);
        child = await spawnChromium(binary, args);
        record = { pid: child.pid, port };
        controlUrl = `http://127.0.0.1:${port}`;
        if (persistent) await saveProfileRecord(profileDir, record);
      }

      if (controlUrl === undefined) throw new BackendError("a Chromium control URL could not be resolved");
      const extensions = options.startup_environment?.extensions ?? options.extensions ?? [];
      const connection = await connectToBrowserWithExtensions(controlUrl, profileDir, extensions, cdpMetrics);
      try { await verifyNativeCompatibility(connection,options.native_compatibility??NativeCompatibilityMode.DISABLED); } catch(error) { connection.close(); throw error; }
      return new Browser(connection, cdpMetrics, profileDir, options, controlUrl, child, record, temporaryProfile, bctlName);
    } catch (error) {
      if (bctlName !== undefined) {
        try { await stopBctl(bctlName); } catch (cleanup) { console.error(`failed to stop bctl session: ${String(cleanup)}`); }
      }
      if (child !== undefined) await stopChild(child);
      if (temporaryProfile) await rm(profileDir, { recursive: true, force: true }).catch(() => undefined);
      if (record !== undefined) await rm(profileRecordPath(profileDir), { force: true }).catch(() => undefined);
      throw error;
    }
  }

  async provenance(signal?: AbortSignal): Promise<BrowserProvenance> {
    const [version, targetResult] = await Promise.all([
      this.#connection.send(BrowserProtocol.getVersion(), undefined, 30_000, signal),
      this.#connection.send(Target.getTargets(), undefined, 30_000, signal),
    ]);
    const observedExtensionIds = new Set<string>();
    for (const target of targetResult.targetInfos) {
      try {
        const url = new URL(target.url);
        if (url.protocol === "chrome-extension:" && url.hostname !== "") observedExtensionIds.add(url.hostname);
      } catch {
        continue;
      }
    }
    const extensions = await Promise.all((this.#options.extensions ?? []).map(extensionProvenance));
    extensions.sort((left, right) => compareUtf8(left.name, right.name) || compareUtf8(left.version, right.version) || compareUtf8(left.content_hash, right.content_hash));
    const headless = this.#options.headless ?? true;
    const identityMode = this.#options.identity_mode ?? BrowserIdentityMode.EMULATED;
    const emulated = identityMode === BrowserIdentityMode.EMULATED;
    const policy = {
      headless,
      http_only: this.#options.http_only ?? false,
      identity_mode: identityMode,
      instrumentation: this.#options.instrumentation ?? BrowserInstrumentation.INSTRUMENTED_CAPTURE,
      native_compatibility: this.#options.native_compatibility ?? NativeCompatibilityMode.DISABLED,
      stealth: emulated && (this.#options.stealth ?? true),
      user_agent: emulated ? this.#options.user_agent ?? "" : "",
      locale: emulated ? this.#options.locale ?? "" : "",
      timezone_id: emulated ? this.#options.timezone_id ?? "" : "",
      load_deferred_before_frames: this.#options.load_deferred_before_frames ?? true,
      collect_assets: this.#options.collect_assets ?? true,
      viewport_width: 1920,
      viewport_height: headless ? 947 : 1080,
    };
    const policyHash = launchPolicyHash(policy);
    const captureComponents = policy.instrumentation === BrowserInstrumentation.PASSIVE ? [] : [
      captureComponent("auto-scroll", SCROLL),
      captureComponent("document-start", DOCUMENT_START),
      captureComponent("final-readiness", FINAL_READINESS),
      captureComponent("force-lazy-load", FORCE_LAZY),
      captureComponent("pre-capture-fixups", PRE_CAPTURE),
      captureComponent("preload-assets", PRELOAD),
      ...(policy.stealth ? [captureComponent("chromium-stealth", POOL_STEALTH)] : []),
    ].sort((left, right) => compareUtf8(left.name, right.name));
    return {
      instrumentation: policy.instrumentation,
      native_compatibility: policy.native_compatibility,
      launch_policy_verified: this.#options.control_url === undefined,
      generation: 1,
      product: requiredVersionField(version, "product"),
      revision: requiredVersionField(version, "revision"),
      protocol_version: requiredVersionField(version, "protocolVersion"),
      user_agent: requiredVersionField(version, "userAgent"),
      js_version: requiredVersionField(version, "jsVersion"),
      headless,
      identity_mode: identityMode,
      viewport_width: 1920,
      viewport_height: headless ? 947 : 1080,
      locale: policy.locale === "" ? undefined : policy.locale,
      timezone: policy.timezone_id === "" ? undefined : policy.timezone_id,
      launch_policy_hash: policyHash,
      capture_build_hash: captureBuildHash(SHADOWDRIVER_VERSION, policyHash, extensions, captureComponents),
      observed_extension_ids: [...observedExtensionIds].sort(),
      extensions,
      capture_components: captureComponents,
    };
  }

  async [BROWSER_CHROMIUM_SNAPSHOT](): Promise<BrowserChromiumSnapshot> {
    const [targetResult, processResult] = await Promise.all([
      this.#connection.send(Target.getTargets()),
      this.#connection.send(SystemInfo.getProcessInfo()),
    ]);
    const targets = targetResult.targetInfos;
    const processesByPid = await process_snapshot();
    const targetById = new Map(targets.map((target) => [target.targetId, target]));
    const targetUrls = new Map(targets.map((target) => [target.targetId, target.url]));
    const tabs = await Promise.all([...this.#tabs].map((tab) => tab[TAB_STATS](targetUrls)));
    const processes = processResult.processInfo.map((process): ChromiumProcessStats => {
      const operatingSystem = processesByPid?.get(process.id);
      return {
        process_type: process.type,
        pid: process.id,
        memory_bytes: undefined,
        cpu_time_seconds: operatingSystem?.cpu_seconds ?? process.cpuTime,
        rss_bytes: operatingSystem?.rss_bytes,
      };
    });
    return {
      target_count: targets.length,
      page_target_count: targets.filter((target) => target.type === "page").length,
      worker_target_count: targets.filter((target) => ["worker", "service_worker", "shared_worker"].includes(target.type)).length,
      open_fd_count: await open_fd_count(),
      processes,
      tabs,
    };
  }

  async [BROWSER_LIVE_SNAPSHOT](): Promise<BrowserLiveSnapshot> {
    const browserPid = this.#child?.pid;
    if (browserPid === undefined) {
      return {
        browser_pid: undefined,
        browser_cpu_seconds: undefined,
        browser_rss_bytes: undefined,
        browser_process_count: 0,
        browser_process_cpu_seconds: undefined,
        browser_process_rss_bytes: undefined,
      };
    }
    const processes = await process_snapshot();
    const tree = processes === undefined
      ? new Map<number, ProcessSnapshot>([[browserPid, { parent_pid: 0, cpu_seconds: undefined, rss_bytes: undefined }]])
      : process_tree(browserPid, processes);
    const root = tree.get(browserPid);
    const cpuValues = [...tree.values()].flatMap((process) => process.cpu_seconds === undefined ? [] : [process.cpu_seconds]);
    const rssValues = [...tree.values()].flatMap((process) => process.rss_bytes === undefined ? [] : [process.rss_bytes]);
    return {
      browser_pid: browserPid,
      browser_cpu_seconds: root?.cpu_seconds,
      browser_rss_bytes: root?.rss_bytes,
      browser_process_count: tree.size,
      browser_process_cpu_seconds: cpuValues.length === 0 ? undefined : cpuValues.reduce((sum, value) => sum + value, 0),
      browser_process_rss_bytes: rssValues.length === 0 ? undefined : rssValues.reduce((sum, value) => sum + value, 0),
    };
  }

  async new_tab(preload_script?: string, apply_stealth?: boolean, signal?: AbortSignal): Promise<Tab> {
    return await this.#new_tab(preload_script, apply_stealth, signal);
  }

  async [BROWSER_NEW_TAB_WITH_STARTUP_TELEMETRY](signal: AbortSignal, telemetry: TabStartupTelemetry): Promise<Tab> {
    return await this.#new_tab(undefined, undefined, signal, telemetry);
  }

  async #new_tab(preload_script?: string, apply_stealth?: boolean, signal?: AbortSignal, telemetry?: TabStartupTelemetry): Promise<Tab> {
    if (this.#closed) throw new BrowserInUseError("browser session is closed");
    if (this.instrumentation === BrowserInstrumentation.PASSIVE && this.#options.identity_mode !== BrowserIdentityMode.BROWSER_NATIVE && apply_stealth === true) {
      throw new BackendError("passive automation cannot install a stealth script");
    }
    const target = await record_tab_startup_stage(telemetry, "target_create", () =>
      this.#connection.send(Target.createTarget({ url: "about:blank" }), undefined, 30_000, signal, (result) => {
        if (result.targetId !== "") void this.#connection.send(Target.closeTarget({ targetId: result.targetId }), undefined, 3000).catch(() => undefined);
      })
    );
    const targetId = jsonString(target, "targetId");
    if (targetId === "") throw new BackendError("Chromium did not return a page target id");
    let tabConnection: CdpConnection;
    try {
      tabConnection = await record_tab_startup_stage(telemetry, "websocket_connect", () =>
        CdpConnection.connect(this.#connection.endpoint, 15_000, this.#cdpMetrics, "tab")
      );
    } catch (error) {
      await this.#connection.send(Target.closeTarget({ targetId }), undefined, 3000).catch(() => undefined);
      throw error;
    }
    this.#connections.add(tabConnection);
    let sessionId: string;
    try {
      const attached = await record_tab_startup_stage(telemetry, "target_attach", () =>
        tabConnection.send(Target.attachToTarget({ targetId, flatten: true }), undefined, 30_000, signal)
      );
      sessionId = jsonString(attached, "sessionId");
      if (sessionId === "") throw new BackendError("Chromium did not return a target session id");
    } catch (error) {
      await this.#connection.send(Target.closeTarget({ targetId }), undefined, 3000).catch(() => undefined);
      tabConnection.close();
      this.#connections.delete(tabConnection);
      throw error;
    }
    const tab = new Tab(this, tabConnection, targetId, sessionId, signal);
    tabConnection.record_tab_session_opened(sessionId);
    this.#tabs.add(tab);
    try {
      await record_tab_startup_stage(telemetry, "target_preparation", async () => {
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
        const emulated = (this.#options.identity_mode ?? BrowserIdentityMode.EMULATED) === BrowserIdentityMode.EMULATED;
        if (emulated) {
          await tab.send(Emulation.setLocaleOverride({ locale: this.#options.locale ?? "en-US" }));
          await tab.send(Emulation.setTimezoneOverride({ timezoneId: this.#options.timezone_id ?? "America/Los_Angeles" }));
          const userAgent = this.#options.user_agent;
          if (userAgent !== undefined && userAgent !== "") {
            await tab.send(Network.setUserAgentOverride({ userAgent }));
          }
          if (apply_stealth ?? this.#options.stealth ?? true) {
            await tab.send(Page.addScriptToEvaluateOnNewDocument({ source: POOL_STEALTH }));
          }
        }
        if (this.#options.instrumentation !== BrowserInstrumentation.PASSIVE) {
          await tab.send(Page.addScriptToEvaluateOnNewDocument({ source: DOCUMENT_START }));
        }
        if (preload_script !== undefined) {
          await tab.send(Page.addScriptToEvaluateOnNewDocument({ source: preload_script }));
        }
      });
      return tab;
    } catch (error) {
      await tab.close().catch(() => undefined);
      throw error;
    }
  }

  get instrumentation(): BrowserInstrumentation {
    return this.#options.instrumentation ?? BrowserInstrumentation.INSTRUMENTED_CAPTURE;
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
    this.#closeConnections();
    await this.#releaseBctl();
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
    this.#closeConnections();
    if (this.#bctlName !== undefined && !this.#bctlReleased) {
      this.#bctlReleased = true;
      const stopped = spawnSync("bctl", ["down", this.#bctlName, "--json"]);
      if (stopped.status === 0) spawnSync("bctl", ["rm", this.#bctlName, "--json"]);
    }
    if (this.#temporaryProfile && this.#child !== undefined) {
      void this.#child.status.then(() => rm(this.profile_dir, { recursive: true, force: true })).catch(() => undefined);
    }
  }

  async terminate(): Promise<void> {
    if (this.#child === undefined && this.#profile_record === undefined) {
      this.#closeConnections();
      await this.#releaseBctl();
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
      await rm(profileRecordPath(this.profile_dir), { force: true }).catch(() => undefined);
    }
    this.#closeConnections();
    if (this.#temporaryProfile) await rm(this.profile_dir, { recursive: true, force: true }).catch(() => undefined);
  }

  async #releaseBctl(): Promise<void> {
    if (this.#bctlName === undefined || this.#bctlReleased) return;
    this.#bctlReleased = true;
    await stopBctl(this.#bctlName);
  }

  #closeConnections(): void {
    for (const connection of this.#connections) connection.close();
    this.#connections.clear();
  }

  _usesBctl(): boolean { return this.#bctlName !== undefined; }

  _connection(): CdpConnection {
    return this.#connection;
  }

  _cdpStats(): ReturnType<CdpConnection["stats"]> {
    return this.#cdpMetrics.snapshot();
  }

  async _closeTarget(targetId: string): Promise<void> {
    await this.#connection.send(Target.closeTarget({ targetId }), undefined, 3000).catch(() => undefined);
  }

  async #reconnect(): Promise<boolean> {
    if (this.#closed) throw new BrowserInUseError("browser session is closed");
    const previous = this.#connection;
    if (!previous.closed) return false;
    const endpoint = await resolveEndpointWithRetry(this.#controlUrl, 5000);
    const connection = await CdpConnection.connect(endpoint, 5000, this.#cdpMetrics);
    this.#connection = connection;
    this.#connections.delete(previous);
    this.#connections.add(connection);
    previous.close();
    return previous.endpoint !== connection.endpoint;
  }

  async _prepareChild(connection: CdpConnection, sessionId: string, type: string, signal: AbortSignal): Promise<void> {
    const send = <Result>(command: CdpCommand<Result>): Promise<Result> => connection.send(command, sessionId, 30_000, signal);
    // A child that closed before setup finished can make no further requests,
    // so its remaining setup stops successfully instead of failing the render.
    // Chromium rejects commands addressed to a destroyed session or target
    // with "No session with given id" / "No target with given id".
    const setup = async <Result>(command: CdpCommand<Result>): Promise<Result | undefined> => {
      try {
        return await send(command);
      } catch (error) {
        if (childTargetGone(error)) return undefined;
        throw error;
      }
    };
    const emulated = (this.#options.identity_mode ?? BrowserIdentityMode.EMULATED) === BrowserIdentityMode.EMULATED;
    if (type === "service_worker") {
      const runtimeSetup = setup(Runtime.enable());
      const networkSetup = setup(Network.enable({ maxTotalBufferSize: 64 * 1024 * 1024, maxResourceBufferSize: 16 * 1024 * 1024 }));
      const identitySetup = emulated && this.#options.user_agent
        ? setup(Network.setUserAgentOverride({ userAgent: this.#options.user_agent, acceptLanguage: this.#options.locale ?? "en-US" }))
        : Promise.resolve(undefined);
      const release = setup(Runtime.runIfWaitingForDebugger());
      await Promise.all([runtimeSetup, networkSetup, identitySetup, release]);
      return;
    }
    if (await setup(Runtime.enable()) === undefined) return;
    if (await setup(Network.enable({ maxTotalBufferSize: 64 * 1024 * 1024, maxResourceBufferSize: 16 * 1024 * 1024 })) === undefined) return;
    if (emulated && this.#options.user_agent) {
      if (await setup(Network.setUserAgentOverride({ userAgent: this.#options.user_agent, acceptLanguage: this.#options.locale ?? "en-US" })) === undefined) return;
    }
    if (type === "iframe" || type === "page") {
      if (await setup(Page.enable()) === undefined) return;
      if (emulated) {
        if (await setup(Emulation.setLocaleOverride({ locale: this.#options.locale ?? "en-US" })) === undefined) return;
        if (await setup(Emulation.setTimezoneOverride({ timezoneId: this.#options.timezone_id ?? "America/Los_Angeles" })) === undefined) return;
        if ((this.#options.stealth ?? true) && await setup(Page.addScriptToEvaluateOnNewDocument({ source: POOL_STEALTH })) === undefined) return;
      }
      if (this.#options.instrumentation !== BrowserInstrumentation.PASSIVE) {
        await setup(Page.addScriptToEvaluateOnNewDocument({ source: DOCUMENT_START }));
      }
    }
  }

  _forgetTab(tab: Tab, connection: CdpConnection): void {
    this.#tabs.delete(tab);
    this.#connections.delete(connection);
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
    if (this.#browser._usesBctl()) rejectBctlFileUrl(url);
    validateDuration(timeout, "timeout");
    const deadline = wait === "none" ? undefined : performance.now() + timeout * 1000;
    const eventName = wait === "interactive" ? Page.events.domContentEventFired : Page.events.loadEventFired;
    let unsubscribe: (() => void) | undefined;
    const event = wait === "none" ? undefined : new Promise<number>((resolve) => {
      unsubscribe = this.#connection.subscribe(eventName, () => resolve(performance.now()), this.#sessionId);
    });
    try {
      const navigationTimeout = deadline === undefined ? timeout : Math.max(0, (deadline - performance.now()) / 1000);
      const result = await this.send(Page.navigate({ url }), navigationTimeout);
      this.#mainFrameId = result.frameId;
      const errorText = jsonString(result, "errorText");
      if (errorText !== "") throw new ProtocolError(`navigation failed for ${url}: ${errorText}`);
      if (event !== undefined) {
        const controller = new AbortController();
        const abort = (): void => controller.abort(this.#signal?.reason);
        this.#signal?.addEventListener("abort", abort, { once: true });
        const remaining = Math.max(0, deadline! - performance.now());
        try {
          const eventTime = await Promise.race([
            event,
            delay(remaining, controller.signal).then(() => { throw waitTimeoutError("navigation wait", timeout); }),
          ]);
          if (eventTime > deadline!) throw waitTimeoutError("navigation wait", timeout);
        }
        finally { controller.abort(); this.#signal?.removeEventListener("abort", abort); }
      }
      if (wait === "complete") await this.#waitReady(timeout, this.#browser.instrumentation === BrowserInstrumentation.PASSIVE, deadline);
    } finally {
      unsubscribe?.();
    }
  }

  async ready(timeout = 20): Promise<void> {
    if (this.#browser.instrumentation === BrowserInstrumentation.PASSIVE) {
      throw new BackendError("application readiness requires instrumented capture; use document_ready for passive automation");
    }
    await this.#waitReady(timeout, false);
  }

  async document_ready(timeout = 20): Promise<void> {
    await this.#waitReady(timeout, true);
  }

  async _documentReady(timeout: number): Promise<void> {
    await this.#waitReady(timeout, true);
  }

  async #waitReady(timeout: number, documentOnly: boolean, requestedDeadline?: number): Promise<void> {
    validateDuration(timeout, "timeout");
    const deadline = requestedDeadline ?? performance.now() + timeout * 1000;
    while (performance.now() < deadline) {
      try {
        const state = await this.evaluate(documentOnly ? "document.readyState" : TAB_READINESS, Math.max(0, (deadline - performance.now()) / 1000));
        if (performance.now() > deadline) throw waitTimeoutError(documentOnly ? "document readiness" : "tab readiness", timeout);
        if (documentOnly ? state === "complete" : isRecord(state) && state.documentReady === true && ["pendingTimers", "pendingAnimationFrames", "pendingNetwork", "pendingXhr"].every((field) => state[field] === 0)) return;
      } catch (error) {
        this.#signal.throwIfAborted();
        if (error instanceof Error && /execution context|cannot find context/i.test(error.message)) continue;
        if (error instanceof BrowserError && error.kind === "timeout" && performance.now() >= deadline) {
          throw waitTimeoutError(documentOnly ? "document readiness" : "tab readiness", timeout);
        }
        throw error;
      }
      await delay(Math.min(100, Math.max(0, deadline - performance.now())), this.#signal);
    }
    throw waitTimeoutError(documentOnly ? "document readiness" : "tab readiness", timeout);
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
    await this.#browser._closeTarget(this.#targetId);
    this.#browser._forgetTab(this, this.#connection);
    for (const sessionId of this.#sessions) this.#connection.record_tab_session_closed(sessionId);
    this.#sessions.clear();
    await Promise.allSettled(this.#childStarts);
    this.#connection.close();
  }

  async fetch_bytes(url: string): Promise<Uint8Array> {
    if (this.#browser._usesBctl()) rejectBctlFileUrl(url);
    const encodedUrl = JSON.stringify(url);
    const expression = `(() => {\n${FETCH_BYTES}\nreturn __shadowdriverFetchBytes(${encodedUrl});\n})()`;
    const result = await this.evaluate(expression);
    if (typeof result !== "string") throw new ProtocolError(`fetch did not return bytes: ${url}`);
    const binary = atob(result);
    const body = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index++) body[index] = binary.charCodeAt(index);
    return body;
  }

  async response_body(request_id: string, max_bytes: number): Promise<Uint8Array> {
    if (!Number.isSafeInteger(max_bytes) || max_bytes < 1) throw new RangeError("max_bytes must be positive");
    const response = await this.command("Network.getResponseBody", { requestId: request_id });
    if (!isRecord(response) || typeof response.body !== "string" || typeof response.base64Encoded !== "boolean") {
      throw new ProtocolError("decode Network.getResponseBody result: missing body fields");
    }
    if (!response.base64Encoded) {
      const body = new TextEncoder().encode(response.body);
      if (body.length > max_bytes) throw new ProtocolError(`response body exceeds the ${max_bytes}-byte limit`);
      return body;
    }
    const encoded = response.body;
    if (encoded.length % 4 !== 0 || !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(encoded)) {
      throw new ProtocolError("decode Network.getResponseBody result: invalid base64 length or data");
    }
    const padding = encoded.endsWith("==") ? 2 : encoded.endsWith("=") ? 1 : 0;
    const decodedLength = encoded.length / 4 * 3 - padding;
    if (decodedLength > max_bytes) throw new ProtocolError(`response body exceeds the ${max_bytes}-byte limit`);
    const binary = atob(encoded);
    if (btoa(binary) !== encoded) throw new ProtocolError("decode Network.getResponseBody result: invalid base64 data");
    const body = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index++) body[index] = binary.charCodeAt(index);
    return body;
  }

  async get_cookies(): Promise<JSONValue[]> {
    const result = await this.send(Network.getAllCookies());
    return jsonArray(result, "cookies");
  }

  async [TAB_STATS](targetUrls: ReadonlyMap<string, string>): Promise<ChromiumTabStats> {
    const url = targetUrls.get(this.#targetId) ?? "";
    const empty = (): ChromiumTabStats => ({
      target_id: this.#targetId,
      url,
      heap_used_bytes: undefined,
      heap_total_bytes: undefined,
      documents: undefined,
      nodes: undefined,
      js_event_listeners: undefined,
    });
    try {
      const [heap, dom] = await Promise.all([this.send(Runtime.getHeapUsage()), this.send(Memory.getDOMCounters())]);
      return {
        target_id: this.#targetId,
        url,
        heap_used_bytes: whole_u64(heap.usedSize),
        heap_total_bytes: whole_u64(heap.totalSize),
        documents: whole_u64(dom.documents),
        nodes: whole_u64(dom.nodes),
        js_event_listeners: whole_u64(dom.jsEventListeners),
      };
    } catch {
      return empty();
    }
  }

  add_handler(method: string, callback: (params: JSONValue) => unknown): void {
    const mapping = eventMapping(method);
    const handlers = this.#handlers.get(method) ?? new Set();
    handlers.add(callback);
    this.#handlers.set(method, handlers);
    if (handlers.size !== 1) return;
    const unsubscribe = this.#connection.on(mapping.cdpName, (params, sessionId) => {
      const converted = mapping.convert(params, sessionId);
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
    if (!Array.isArray(patterns)) throw new TypeError("request block patterns must be an array");
    const blockedURLs = patterns.map((value: unknown) => {
      if (typeof value !== "object" || value === null || Array.isArray(value)) {
        throw new TypeError("request block pattern must be an object");
      }
      const pattern = value as Record<string, unknown>;
      for (const field of ["protocol", "hostname", "pathname"] as const) {
        if (!Object.hasOwn(pattern, field)) throw new TypeError(`request block pattern missing ${field}`);
        if (typeof pattern[field] !== "string") throw new TypeError(`request block pattern ${field} must be a string`);
      }
      const protocol = pattern.protocol as string;
      const hostname = pattern.hostname as string;
      const pathname = pattern.pathname as string;
      if (protocol === "" || hostname === "") {
        throw new TypeError("request block patterns require protocol and hostname");
      }
      const scheme = protocol.replace(/:$/, "");
      const path = pathname === "" ? "/*" : `${pathname.replace(/^\//, "/")}*`;
      return `${scheme}://${hostname}${path}`;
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

  _targetId(): string {
    return this.#targetId;
  }

  _mainFrame(): string { return this.#mainFrameId; }
  _ownsSession(sessionId: string | undefined): boolean { return sessionId !== undefined && this.#sessions.has(sessionId); }

  async _sendInSession<Result>(sessionId: string, command: CdpCommand<Result>): Promise<Result> {
    return await this.#connection.send(command, sessionId, 30_000, this.#signal);
  }

  /** Child targets stay paused when capture needs setup before their first frame runs. */
  async _trackChildren(options: {
    pauseOnStart: boolean;
    configure(sessionId: string, type: string): Promise<void>;
  }): Promise<void> {
    this.#subscriptions.push(this.#connection.subscribe(Target.events.attachedToTarget, (params, parent) => {
      if (!this._ownsSession(parent)) return;
      const session = params.sessionId;
      this.#sessions.add(session);
      this.#connection.record_child_tab_session_opened(session, this.#sessionId);
      const task = (async () => {
        try {
          const serviceWorker = params.targetInfo.type === "service_worker";
          if (serviceWorker) await options.configure(session, params.targetInfo.type);
          await this.#browser._prepareChild(this.#connection, session, params.targetInfo.type, this.#signal);
          if (!serviceWorker) await options.configure(session, params.targetInfo.type);
          await this._sendInSession(session, Target.setAutoAttach({ autoAttach: true, waitForDebuggerOnStart: options.pauseOnStart, flatten: true }));
          if (options.pauseOnStart) await this._sendInSession(session, Runtime.runIfWaitingForDebugger());
        } catch (error) {
          if (!this.#closed && !this.#signal.aborted && this.#sessions.has(session) && !childTargetGone(error)) this.#childFailure = error;
          await this.#connection.send(Target.closeTarget({ targetId: params.targetInfo.targetId }), undefined, 3000).catch(() => undefined);
        }
      })();
      this.#childStarts.add(task);
      void task.finally(() => this.#childStarts.delete(task));
    }));
    this.#subscriptions.push(this.#connection.subscribe(Target.events.detachedFromTarget, (params, parent) => {
      if (this._ownsSession(parent)) {
        this.#sessions.delete(params.sessionId);
        this.#connection.record_tab_session_closed(params.sessionId);
      }
    }));
    await this.send(Target.setAutoAttach({ autoAttach: true, waitForDebuggerOnStart: options.pauseOnStart, flatten: true }));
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
  convert(params: JSONValue, sessionId?: string): JSONValue;
}

function responseMetadataEvent(params: JSONValue, sessionId?: string): JSONValue {
  const event = isRecord(params) ? params : {};
  const response = event.response !== undefined && isRecord(event.response) ? event.response : {};
  const rawHeaders = response.headers !== undefined && isRecord(response.headers) ? response.headers : {};
  return {
    context: sessionId ?? "",
    request: {
      request: typeof event.requestId === "string" ? event.requestId : "",
      destination: resourceDestination(typeof event.type === "string" ? event.type : ""),
    },
    response: {
      url: typeof response.url === "string" ? response.url : "",
      status: response.status ?? null,
      mimeType: typeof response.mimeType === "string" ? response.mimeType : "",
      headers: Object.entries(rawHeaders).map(([name, value]) => ({
        name,
        value: typeof value === "string" ? value : JSON.stringify(value) ?? "",
      })),
    },
  };
}

function resourceDestination(type: string): string {
  switch (type) {
    case "Image": return "image";
    case "Media": return "video";
    case "Font": return "font";
    case "Stylesheet": return "style";
    case "Script": return "script";
    case "Document": return "document";
    default: return "";
  }
}

async function spawnChromium(binary: string, args: string[]): Promise<ManagedProcess> {
  try {
    return await nodeProcess.spawn_process(binary, args, ["ignore", "ignore", "ignore"]);
  } catch (error) {
    if (hasSystemCode(error, ["ENOENT", "EACCES", "EPERM"])) {
      throw new BackendError(`could not start Chromium binary ${binary}: ${error instanceof Error ? error.message : String(error)}`, { cause: error });
    }
    throw error;
  }
}

async function enable_extension_developer_mode(profileDir: string): Promise<void> {
  const preferencesPath = `${profileDir}/Default/Preferences`;
  await mkdir(`${profileDir}/Default`, { recursive: true });
  let preferences: Record<string, JSONValue> = {};
  try {
    const parsed = JSON.parse(await readFile(preferencesPath, "utf8")) as JSONValue;
    if (isRecord(parsed)) preferences = parsed;
  } catch (error) {
    if (!(hasSystemCode(error, ["ENOENT"]) || error instanceof SyntaxError)) throw error;
  }
  const currentExtensions = preferences.extensions;
  const extensionPreferences = currentExtensions !== undefined && isRecord(currentExtensions) ? currentExtensions : {};
  const currentUi = extensionPreferences.ui;
  const uiPreferences = currentUi !== undefined && isRecord(currentUi) ? currentUi : {};
  uiPreferences.developer_mode = true;
  extensionPreferences.ui = uiPreferences;
  preferences.extensions = extensionPreferences;
  await writeFile(preferencesPath, JSON.stringify(preferences));
}

function eventMapping(name: string): EventMapping {
  switch (name) {
    case "network.beforeRequestSent":
      return {
        cdpName: "Network.requestWillBeSent",
        convert: (params, sessionId) => {
          const event = isRecord(params) ? params : {};
          const request = event.request !== undefined && isRecord(event.request) ? event.request : {};
          return {
            context: sessionId ?? "",
            request: {
              request: typeof event.requestId === "string" ? event.requestId : "",
              url: typeof request.url === "string" ? request.url : "",
              destination: resourceDestination(typeof event.type === "string" ? event.type : ""),
            },
          };
        },
      };
    case "network.responseStarted":
    case "network.responseCompleted":
      return {
        cdpName: "Network.responseReceived",
        convert: responseMetadataEvent,
      };
    case "network.fetchError":
      return {
        cdpName: "Network.loadingFailed",
        convert: (params, sessionId) => ({
          context: sessionId ?? "",
          request: {
            request: isRecord(params) && typeof params.requestId === "string" ? params.requestId : "",
            url: "",
          },
          errorText: isRecord(params) && typeof params.errorText === "string" ? params.errorText : "",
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

export async function think(min_s = 1.5, max_s = 5, signal?: AbortSignal): Promise<void> {
  validateDuration(min_s, "min_s");
  validateDuration(max_s, "max_s");
  const upper = Math.max(min_s, max_s);
  await delay((min_s + Math.random() * (upper - min_s)) * 1000, signal);
}

export async function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  validateDuration(ms, "ms");
  await delay(ms, signal);
}

export async function profile_process_commands(profileDir?: string): Promise<string[]> {
  const profile = expandHome(profileDir ?? await default_profile_dir());
  const rows = await process_command_rows();
  if (rows === undefined) return [];
  return rows.filter((row) => is_profile_browser_root(row.command, profile)).map((row) => `${row.pid} ${row.command}`);
}

export async function browser_log_tail(lines = 40, profileDir?: string): Promise<string> {
  if (!Number.isSafeInteger(lines) || lines < 0) throw new RangeError("lines must be a nonnegative integer");
  const profile = expandHome(profileDir ?? await default_profile_dir());
  const path = `${profile}/chromium.log`;
  let content: string;
  try {
    content = await readFile(path, "utf8");
  } catch (error) {
    return `Browser log unavailable at ${path}: ${error instanceof Error ? error.message : String(error)}`;
  }
  const recent = (lines === 0 ? [] : rust_lines(content).slice(-lines)).map(clip_log_line);
  const body = recent.join("\n") || "(empty log)";
  return `Browser log tail (${path}):\n${body}`;
}

export async function kill(profileDir?: string): Promise<void> {
  const profile = expandHome(profileDir ?? await default_profile_dir());
  const rows = await process_command_rows();
  if (rows === undefined) throw new Error("enumerate Chromium processes failed");
  const roots = rows.filter((row) => is_profile_browser_root(row.command, profile));
  const candidates = new Map<number, ProcessCommandRow>();
  const rootIds = new Set(roots.map((root) => root.pid));
  for (const root of roots) {
    const current = await process_command_rows();
    if (current === undefined) throw new Error("enumerate Chromium processes failed before termination");
    const currentByPid = new Map(current.map((row) => [row.pid, row]));
    const liveRoot = currentByPid.get(root.pid);
    if (liveRoot === undefined || liveRoot.command !== root.command || !is_profile_browser_root(liveRoot.command, profile)) continue;
    const tree = profile_process_tree([liveRoot], current);
    for (const process of tree.values()) {
      const liveProcess = currentByPid.get(process.pid);
      if (liveProcess === undefined || liveProcess.command !== process.command) continue;
      candidates.set(process.pid, process);
      if (process.pid !== root.pid) signal_process(process.pid, "SIGTERM");
    }
    signal_process(root.pid, "SIGTERM");
  }
  const deadline = performance.now() + 2_000;
  let alive = [...candidates.values()];
  while (alive.length > 0 && performance.now() < deadline) {
    const current = await process_command_rows();
    if (current === undefined) throw new Error("enumerate Chromium processes failed while waiting for termination");
    const currentByPid = new Map(current.map((row) => [row.pid, row]));
    alive = alive.filter((process) => currentByPid.get(process.pid)?.command === process.command);
    if (alive.length > 0) await delay(Math.min(100, Math.max(0, deadline - performance.now())));
  }
  if (alive.length > 0) {
    const current = await process_command_rows();
    if (current === undefined) throw new Error("enumerate Chromium processes failed after forced termination");
    const currentByPid = new Map(current.map((row) => [row.pid, row]));
    for (const process of alive) {
      const liveProcess = currentByPid.get(process.pid);
      if (liveProcess?.command !== process.command) continue;
      if (rootIds.has(process.pid) && !is_profile_browser_root(liveProcess.command, profile)) continue;
      signal_process(process.pid, "SIGKILL");
    }
    const afterKill = await process_command_rows();
    if (afterKill === undefined) throw new Error("enumerate Chromium processes failed after forced termination");
    const afterKillByPid = new Map(afterKill.map((row) => [row.pid, row]));
    if (roots.some((root) => {
      const process = afterKillByPid.get(root.pid);
      return process !== undefined && process.command === root.command && is_profile_browser_root(process.command, profile);
    })) return;
  }
  try {
    await rm(profileRecordPath(profile));
  } catch (error) {
    if (!hasSystemCode(error, ["ENOENT"])) throw error;
  }
}

interface ProcessCommandRow {
  readonly pid: number;
  readonly parent_pid: number;
  readonly command: string;
}

const profile_browser_names = new Set([
  "Chromium", "Google Chrome", "Google Chrome for Testing", "Google Chrome Canary", "Microsoft Edge", "Helium",
  "chrome", "chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "microsoft-edge", "helium",
]);

async function process_command_rows(): Promise<ProcessCommandRow[] | undefined> {
  const result = await nodeProcess.command_output("ps", ["ax", "-o", "pid=,ppid=,command="]);
  if (!result.success) return undefined;
  const rows: ProcessCommandRow[] = [];
  for (const line of new TextDecoder().decode(result.stdout).split("\n")) {
    const match = line.trim().match(/^(\d+)\s+(\d+)\s+(.+)$/);
    if (match === null) continue;
    const pid = Number(match[1]);
    const parent_pid = Number(match[2]);
    if (!Number.isSafeInteger(pid) || pid <= 0 || !Number.isSafeInteger(parent_pid) || parent_pid < 0) continue;
    rows.push({ pid, parent_pid, command: match[3]! });
  }
  return rows;
}

function is_profile_browser_root(command: string, profile: string): boolean {
  const binary = command.split(/\s+--/, 1)[0]?.replace(/^['"]|['"]$/g, "") ?? "";
  const name = binary.split(/[\\/]/).at(-1) ?? "";
  if (!profile_browser_names.has(name) || /(?:^|\s)--type(?:=|\s)/.test(command)) return false;
  const escapedProfile = profile.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const argument = new RegExp(`\\s--user-data-dir(?:=|\\s+)(?:${escapedProfile}|"${escapedProfile}"|'${escapedProfile}')(?=$|\\s+--)`);
  return argument.test(command);
}

function profile_process_tree(roots: readonly ProcessCommandRow[], rows: readonly ProcessCommandRow[]): Map<number, ProcessCommandRow> {
  const children = new Map<number, ProcessCommandRow[]>();
  const processes = new Map(rows.map((row) => [row.pid, row]));
  for (const row of rows) {
    const parent = children.get(row.parent_pid) ?? [];
    parent.push(row);
    children.set(row.parent_pid, parent);
  }
  const tree = new Map<number, ProcessCommandRow>();
  const pending = roots.map((root) => root.pid);
  for (let cursor = 0; cursor < pending.length; cursor += 1) {
    const pid = pending[cursor];
    if (pid === undefined || tree.has(pid)) continue;
    const process = processes.get(pid);
    if (process === undefined) continue;
    tree.set(pid, process);
    pending.push(...(children.get(pid) ?? []).map((child) => child.pid));
  }
  return tree;
}

function signal_process(pid: number, signal: NodeJS.Signals): void {
  if (pid === process.pid) return;
  try {
    nodeProcess.kill(pid, signal);
  } catch (error) {
    if (!hasSystemCode(error, ["ESRCH"])) throw error;
  }
}

function rust_lines(content: string): string[] {
  const lines = content.split(/\r?\n/);
  if (content.endsWith("\n")) lines.pop();
  return lines;
}

function clip_log_line(line: string): string {
  const encoded = new TextEncoder().encode(line);
  if (encoded.length <= 1000) return line;
  let head = 700;
  while (head > 0 && (encoded[head]! & 0xc0) === 0x80) head -= 1;
  let tail = encoded.length - 250;
  while (tail < encoded.length && (encoded[tail]! & 0xc0) === 0x80) tail += 1;
  return `${new TextDecoder().decode(encoded.slice(0, head))} ... ${new TextDecoder().decode(encoded.slice(tail))}`;
}

interface InteractiveLaunchPlan {
  readonly command: string;
  readonly args: readonly string[];
}

function interactive_launch_plan(
  profile: string,
  executable: string,
  url: string,
  extraArgs: readonly string[],
): InteractiveLaunchPlan {
  const browserArgs = [
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-hang-monitor",
    "--disable-prompt-on-repost",
    ...extraArgs,
    url,
  ];
  if (process.platform === "darwin") browserArgs.splice(3, 0, "--use-mock-keychain");
  return { command: executable, args: browserArgs };
}

async function pipe_to_log(stream: Readable | null, log: FileHandle): Promise<void> {
  if (stream === null) throw new Error("Chromium output stream was not piped");
  for await (const rawChunk of stream) {
    const chunk = typeof rawChunk === "string" ? Buffer.from(rawChunk) : rawChunk;
    let offset = 0;
    while (offset < chunk.byteLength) {
      const result = await log.write(chunk, offset, chunk.byteLength - offset);
      offset += result.bytesWritten;
    }
  }
}

export async function launch_browser_window(
  profileDir?: string,
  binary?: string,
  url = "about:blank",
  extraArgs: readonly string[] = [],
  _activate = true,
): Promise<void> {
  const profile = expandHome(profileDir ?? await default_profile_dir());
  const executable = binary ?? await default_chromium_binary();
  await kill(profile);
  await mkdir(profile, { recursive: true });
  if (extraArgs.some((argument) => argument === "--load-extension" || argument.startsWith("--load-extension="))) {
    await enable_extension_developer_mode(profile);
  }
  const plan = interactive_launch_plan(profile, executable, url, extraArgs);
  const log = await open(`${profile}/chromium.log`, "a");
  try {
    const child = await nodeProcess.spawn_process(plan.command, [...plan.args], ["ignore", "pipe", "pipe"]);
    child.unref();
    void Promise.all([pipe_to_log(child.stdout, log), pipe_to_log(child.stderr, log)]).then(
      async () => await log.close(),
      async (error) => {
        await log.close();
        console.error(error);
      },
    );
  } catch (error) {
    await log.close();
    throw error;
  }
  await writeFile(`${profile}/browser-launched`, `${Math.floor(Date.now() / 1000)}\n`);
}

export async function wait_browser_window_exit(
  profileDir?: string,
  poll_interval = 1,
  startup_timeout = 20,
): Promise<void> {
  validateDuration(poll_interval, "poll_interval");
  validateDuration(startup_timeout, "startup_timeout");
  const profile = expandHome(profileDir ?? await default_profile_dir());
  await wait_browser_window_exit_with_processes(profile, poll_interval, startup_timeout, profile_process_commands);
}

export async function wait_browser_window_exit_with_processes(
  profile: string,
  poll_interval: number,
  startup_timeout: number,
  listProcesses: (profileDir: string) => Promise<readonly string[]>,
): Promise<void> {
  validateDuration(poll_interval, "poll_interval");
  validateDuration(startup_timeout, "startup_timeout");
  const marker = `${profile}/browser-launched`;
  const launchedAt = await readFile(marker, "utf8").then((content) => {
    const seconds = Number(content.trim());
    return Number.isSafeInteger(seconds) && seconds >= 0 ? seconds * 1000 : undefined;
  }).catch(() => undefined);
  const started = performance.now();
  let observed = false;
  while (true) {
    const processes = await listProcesses(profile);
    if (processes.length > 0) {
      observed = true;
      await delay(Math.max(50, poll_interval * 1000));
      continue;
    }
    const artifacts = await singleton_artifacts(profile);
    if (artifacts.length > 0) {
      await rm(marker, { force: true }).catch(() => undefined);
      const tail = await browser_log_tail(40, profile);
      throw new BrowserCrashedError([
        "Chromium exited unexpectedly; this looks like a crash rather than a manual window close.",
        `Profile: ${profile}`,
        "Evidence:",
        `- leftover singleton lock files: ${artifacts.join(", ")}`,
        tail,
      ].filter(Boolean).join("\n"));
    }
    if (observed) {
      await rm(marker, { force: true }).catch(() => undefined);
      return;
    }
    const markerFresh = launchedAt !== undefined && (Date.now() - launchedAt) / 1000 < startup_timeout;
    if (!markerFresh || performance.now() - started >= startup_timeout * 1000) {
      await rm(marker, { force: true }).catch(() => undefined);
      if (markerFresh) {
        const tail = await browser_log_tail(40, profile);
        throw new BrowserCrashedError([
          `Chromium never came up after launch (waited ${startup_timeout.toFixed(0)}s).`,
          `Profile: ${profile}`,
          "The binary may be missing, the profile may be corrupted, or the app failed to activate.",
          tail,
        ].filter(Boolean).join("\n"));
      }
      return;
    }
    await delay(Math.max(50, poll_interval * 1000));
  }
}

async function singleton_artifacts(profile: string): Promise<string[]> {
  const present: string[] = [];
  for (const name of ["SingletonLock", "SingletonSocket", "SingletonCookie"]) {
    try {
      await lstat(`${profile}/${name}`);
      present.push(name);
    } catch (error) {
      if (!hasSystemCode(error, ["ENOENT"])) throw error;
    }
  }
  return present;
}

function requiredVersionField(version: JSONValue, field: string): string {
  const value = jsonString(version, field);
  if (value === "") throw new BackendError(`Browser.getVersion missing non-empty ${field}`);
  return value;
}

export function isBrowserError(error: unknown): error is BrowserInUseError | BrowserCrashedError {
  return error instanceof BrowserInUseError || error instanceof BrowserCrashedError;
}

export function ignoredBrowserError(error: unknown): Error {
  return asError(error, "browser operation failed");
}

async function stopChild(child: ManagedProcess): Promise<void> {
  try { child.kill("SIGTERM"); } catch { /* The owned process may have already exited. */ }
  const controller = new AbortController();
  try {
    await Promise.race([child.status, delay(3000, controller.signal).then(() => {
      try { child.kill("SIGKILL"); } catch { /* The process may exit before the signal. */ }
    })]);
    await child.status;
  } finally { controller.abort(); }
}
