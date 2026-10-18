import { fingerprint_warnings, fingerprint_with_browser } from "../src/diagnostics.ts";
import type { BrowserOptions } from "../src/browser.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

function healthy_fingerprint(): Record<string, unknown> {
  return {
    automationGlobals: [], deviceMemory: null, devicePixelRatio: 1, hardwareConcurrency: 8,
    hidden: false, inner: [1920, 1080], language: "en-US", languages: ["en-US", "en"],
    maxTouchPoints: 0, mimeTypes: ["application/pdf"], notificationPermission: "prompt",
    outer: [1920, 1080], platform: "MacIntel", plugins: ["PDF Viewer"],
    screen: [1920, 1080, 1920, 1055, 24, 24],
    userAgent: "Mozilla/5.0 Chrome/120.0.0.0 Safari/537.36", visibilityState: "visible",
    webdriver: null, webgl: { renderer: "Apple M1, or similar", vendor: "Apple" },
  };
}

Deno.test("fingerprint warnings accept the reference Mac Chrome surface", () => {
  assert(fingerprint_warnings(healthy_fingerprint(), { macosArm: true }).length === 0);
});

Deno.test("fingerprint warnings report the core automation and headless mismatches", () => {
  const warnings = fingerprint_warnings({
    ...healthy_fingerprint(), automationGlobals: ["__webdriver_evaluate"], deviceMemory: 2,
    hardwareConcurrency: 1, hidden: true, inner: [800, 600], outer: [0, 0], mimeTypes: [],
    notificationPermission: "denied", plugins: [], screen: [800, 600, 800, 600, 24, 24],
    userAgent: "Mozilla/5.0", visibilityState: "hidden", webdriver: true, webgl: null,
  }, { macosArm: true });
  for (const expected of [
    "navigator.webdriver is exposed", "automation globals are exposed", "document visibility does not look foregrounded",
    "deviceMemory is implausibly low for a Mac laptop", "viewport size is unexpected", "PDF plugin is missing",
    "WebGL renderer surface is unavailable",
  ]) assert(warnings.includes(expected), `missing warning: ${expected}`);
});

Deno.test("fingerprint warnings detect cross-context leaks and non-native plugin surfaces", () => {
  const warnings = fingerprint_warnings({
    ...healthy_fingerprint(), automationGlobals: ["__selenium_evaluate"],
    pluginsClass: "[object Object]", pluginsInstance: false, mimeTypesClass: "[object Object]", mimeTypesInstance: false,
    descriptors: { webdriver: { getterNative: false }, hardwareConcurrency: { getterNative: false } },
    worker: { userAgent: "different", platform: "Linux", hardwareConcurrency: 10, deviceMemory: 8 },
  }, { macosArm: false });
  for (const expected of [
    "automation globals are exposed", "navigator.plugins does not look like a native PluginArray",
    "navigator.mimeTypes does not look like a native MimeTypeArray", "navigator.webdriver getter does not look native",
    "navigator.hardwareConcurrency getter does not look native", "worker navigator.hardwareConcurrency does not match page context",
    "worker navigator.deviceMemory does not match page context",
  ]) assert(warnings.includes(expected), `missing warning: ${expected}`);
});

Deno.test("fingerprint warnings identify unusual Apple Silicon hardware and graphics", () => {
  const warnings = fingerprint_warnings({
    ...healthy_fingerprint(), hardwareConcurrency: 6, mediaDevices: [{ kind: "audioinput" }],
    fonts: { base: { monospace: 100 }, measured: { "-apple-system": 100, "Helvetica Neue": 100 } },
    webgl: { vendor: "Google", renderer: "SwiftShader" },
  }, { macosArm: true });
  for (const expected of [
    "hardwareConcurrency is unusual for Apple Silicon", "media devices do not look like a Mac laptop",
    "Mac system font probes look absent", "WebGL renderer does not look Apple-backed on macOS ARM host",
    "WebGL renderer looks software-backed",
  ]) assert(warnings.includes(expected), `missing warning: ${expected}`);
});

Deno.test("live fingerprint mode reaches the browser session as headful configuration", async () => {
  const options: BrowserOptions = { live: true, extensions: [], ublock: false, verbose: false };
  let received_live: boolean | undefined;
  const stop = new Error("captured browser options");
  let failure: unknown;
  try {
    await fingerprint_with_browser(options, undefined, async (browser_options) => {
      received_live = browser_options.live;
      throw stop;
    });
  } catch (error) { failure = error; }
  assert(received_live === true && failure === stop);
});
