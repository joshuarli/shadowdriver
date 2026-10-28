import * as fs from "node:fs/promises";
import { arch, cpus, platform, release, version } from "node:os";
import { join } from "node:path";
import { browser_log_tail, default_chromium_binary, kill, launch_browser_window, profile_process_commands, wait_browser_window_exit } from "shadowdriver";
import { browser_extensions, profile_dir, read_script, with_browser } from "./browser.ts";
import type { BrowserOptions } from "./browser.ts";
import { instagram_cookie_values } from "./web_api.ts";
import { array, number, object, strings } from "./types.ts";
import { check_abort } from "./errors.ts";

export async function login(options: BrowserOptions, signal?: AbortSignal): Promise<void> {
  check_abort(signal);
  const profile = profile_dir();
  console.log(`Profile: ${profile}\nLog in to Instagram, then close the window.`);
  const extensions = await browser_extensions(options);
  let closing: Promise<void> | null = null;
  const abort = () => { closing = kill(profile); void closing.catch(() => undefined); };
  signal?.addEventListener("abort", abort, { once: true });
  try {
    check_abort(signal);
    await launch_browser_window(profile, undefined, "https://www.instagram.com/", extensions.length === 0 ? [] : [`--load-extension=${extensions.join(",")}`]);
    check_abort(signal);
    await wait_browser_window_exit(profile);
  } finally { signal?.removeEventListener("abort", abort); if (closing !== null) await closing; await kill(profile); }
  check_abort(signal);
  await with_browser({ ...options, live: false }, async (_browser, tab) => {
    const cookies = await instagram_cookie_values(tab);
    if (cookies.sessionid) console.log(`login verified${cookies.ds_user_id ? ` (account id ${cookies.ds_user_id})` : ""}: session cookie is present`);
    else throw new Error("login did not persist: no Instagram session cookie found; log in again and complete any checkpoint before closing the window");
  }, signal);
}

export async function doctor(): Promise<void> {
  const binary = await default_chromium_binary();
  const profile = profile_dir();
  const read = async (name: string): Promise<string> => await fs.readFile(join(profile, name), "utf8").then((value) => value.trim()).catch(() => "(missing)");
  const exists = async (path: string): Promise<boolean> => await fs.lstat(path).then(() => true).catch(() => false);
  console.log(`browser: chromium\nexecutable: ${binary}\nexists: ${await exists(binary)}\nprofile: ${profile}`);
  console.log(`port file: ${await read("devtools-port")}`);
  for (const name of ["SingletonLock", "SingletonSocket"]) console.log(`${name}: ${await exists(join(profile, name)) ? "present" : "missing"}`);
  const processes = await profile_process_commands(profile);
  console.log(`profile processes: ${processes.length}`);
  processes.slice(0, 10).forEach((command) => console.log(`  ${command}`));
  console.log(`log: ${join(profile, "chromium.log")}\n${await browser_log_tail(20, profile)}`);
}

export function host_fingerprint(): Record<string, unknown> {
  return { system: platform(), machine: arch(), processor: cpus()[0]?.model ?? "", release: release(), version: version(), macosArm: platform() === "darwin" && arch() === "arm64" };
}

/** Probe warnings describe inconsistencies; they do not claim that compatibility overrides establish a native hardware identity. */
export function fingerprint_warnings(fp: Record<string, unknown>, host: Record<string, unknown>): string[] {
  const warnings: string[] = [];
  const warn = (condition: boolean, message: string) => { if (condition) warnings.push(message); };
  warn(!host.macosArm, "host is not macOS ARM; Mac laptop fingerprint is not a trusted baseline");
  warn(fp.webdriver !== null && fp.webdriver !== undefined, "navigator.webdriver is exposed");
  warn(array(fp.automationGlobals).length > 0, "automation globals are exposed");
  warn(fp.hidden !== false || fp.visibilityState !== "visible", "document visibility does not look foregrounded");
  const languages = strings(fp.languages);
  warn(fp.language !== "en-US" || languages[0] !== "en-US" || languages[1] !== "en", "navigator language surface is unexpected");
  warn(fp.platform !== "MacIntel", "navigator.platform is unexpected");
  warn(number(fp.hardwareConcurrency) < 2, "hardwareConcurrency is implausibly low");
  warn(Boolean(host.macosArm) && number(fp.hardwareConcurrency) >= 2 && ![8, 10, 12, 14, 16, 20, 24].includes(number(fp.hardwareConcurrency)), "hardwareConcurrency is unusual for Apple Silicon");
  warn(fp.deviceMemory !== null && fp.deviceMemory !== undefined && number(fp.deviceMemory) < 4, "deviceMemory is implausibly low for a Mac laptop");
  warn(fp.maxTouchPoints !== 0, "maxTouchPoints is unexpected for desktop Chrome");
  warn(!strings(fp.plugins).includes("PDF Viewer"), "PDF plugin is missing");
  warn(!strings(fp.mimeTypes).includes("application/pdf"), "PDF mimeType is missing");
  warn(fp.pluginsInstance === false || (fp.pluginsClass !== undefined && fp.pluginsClass !== null && fp.pluginsClass !== "[object PluginArray]"), "navigator.plugins does not look like a native PluginArray");
  warn(fp.mimeTypesInstance === false || (fp.mimeTypesClass !== undefined && fp.mimeTypesClass !== null && fp.mimeTypesClass !== "[object MimeTypeArray]"), "navigator.mimeTypes does not look like a native MimeTypeArray");
  warn(fp.notificationPermission !== "default" && fp.notificationPermission !== "prompt", "notification permission surface is unexpected");
  const inner = array(fp.inner); const outer = array(fp.outer); const screen = array(fp.screen);
  warn(inner[0] !== 1920 || inner[1] !== 1080, "viewport size is unexpected");
  warn(outer.length < 2 || number(outer[0]) < number(inner[0]) || number(outer[1]) < number(inner[1]), "outer window size is smaller than viewport");
  warn(screen.length < 6 || screen[0] !== 1920 || screen[1] !== 1080 || screen[4] !== 24 || screen[5] !== 24, "screen metrics are unexpected");
  warn(fp.devicePixelRatio !== 1, "devicePixelRatio is unexpected");
  const descriptors = object(fp.descriptors);
  for (const property of ["webdriver", "language", "languages", "platform", "hardwareConcurrency", "deviceMemory", "plugins", "mimeTypes"]) warn(object(descriptors[property]).getterNative === false, `navigator.${property} getter does not look native`);
  const ua = String(fp.userAgent ?? "");
  warn(!ua.includes("Chrome/"), "userAgent does not look Chrome-family");
  const headers = object(object(fp.headers).headers);
  warn(typeof headers["User-Agent"] === "string" && headers["User-Agent"] !== ua, "request User-Agent does not match navigator.userAgent");
  warn(typeof headers["Accept-Language"] === "string" && !headers["Accept-Language"].startsWith("en-US"), "request Accept-Language does not match navigator.languages");
  const worker = object(fp.worker);
  if (worker.error) warnings.push("worker fingerprint probe failed");
  else {
    for (const key of ["userAgent", "platform", "language", "hardwareConcurrency", "deviceMemory", "maxTouchPoints", "languages"]) {
      if (worker[key] !== undefined && worker[key] !== null && fp[key] !== undefined && JSON.stringify(worker[key]) !== JSON.stringify(fp[key])) warnings.push(`worker navigator.${key} does not match page context`);
    }
  }
  for (const key of ["canvas", "audio", "mediaDevices"]) warn(Boolean(object(fp[key]).error), `${key} fingerprint probe failed`);
  if (host.macosArm && Array.isArray(fp.mediaDevices)) {
    const kinds = fp.mediaDevices.map((device) => object(device).kind);
    warn(!kinds.includes("audioinput") || !kinds.includes("videoinput"), "media devices do not look like a Mac laptop");
  }
  const fonts = object(fp.fonts); const measured = object(fonts.measured); const base = object(fonts.base);
  warn(Boolean(host.macosArm) && base.monospace !== undefined && [measured["-apple-system"], measured["Helvetica Neue"]].every((width) => width === base.monospace), "Mac system font probes look absent");
  const webgl = object(fp.webgl);
  warn(Boolean(webgl.error) || !webgl.vendor || !webgl.renderer, "WebGL renderer surface is unavailable");
  if (host.macosArm && webgl.vendor && webgl.renderer) {
    const renderer = `${String(webgl.vendor)} ${String(webgl.renderer)}`.toLowerCase();
    warn(!renderer.includes("apple"), "WebGL renderer does not look Apple-backed on macOS ARM host");
    warn(/software|swiftshader|llvmpipe/.test(renderer), "WebGL renderer looks software-backed");
  }
  return warnings;
}

export async function fingerprint_with_browser(
  options: BrowserOptions,
  signal: AbortSignal | undefined,
  run_browser: typeof with_browser,
): Promise<void> {
  await run_browser(options, async (_browser, tab) => {
    await tab.activate();
    await tab.navigate("https://example.com/", "complete");
    const fp = object(await tab.evaluate(read_script("fingerprint")));
    const host = host_fingerprint();
    console.log(JSON.stringify({ ...fp, host, mode: options.live ? "headful" : "headless" }, null, 2));
    fingerprint_warnings(fp, host).forEach((warning) => console.error(`warning: ${warning}`));
  }, signal);
}

export async function fingerprint(options: BrowserOptions, signal?: AbortSignal): Promise<void> {
  await fingerprint_with_browser(options, signal, with_browser);
}
