import * as publicApi from "../mod.ts";
import {
  BrowserCommonOptions,
  BrowserIdentityMode,
  BrowserError,
  BrowserOptions,
  HookFailurePolicy,
  HookPhase,
  NetworkAccessPolicy,
  ReadinessReason,
  RenderPolicy,
  ScriptHook,
  VisualStabilityMode,
} from "../mod.ts";
import type {
  ActiveNetworkSnapshot,
  BrowserConnectOptions,
  CdpCommandTimeout,
  CdpStats,
  ChromiumLiveStats,
  ChromiumProcessStats,
  ChromiumStats,
  ChromiumTabStartupStats,
  ChromiumTabStats,
  CollectedResponse,
  HiddenContentBounds,
  HookResult,
  JSONScalar,
  JSONValue,
  NetworkObservation,
  PageFingerprint,
  ReadinessSnapshot,
  RenderDiagnostics,
  RenderResult,
  ResponseHeader,
  ResponseMetadata,
  StageTiming,
  StylesheetSnapshot,
} from "../mod.ts";
import { equal, rejects } from "./support.ts";

Deno.test("BrowserError classifies infrastructure separately from transient HTTP failures", () => {
  for (const [kind, status, infrastructure, transient] of [
    ["pool_closed", undefined, true, true], ["timeout", undefined, false, true],
    ["backend", undefined, true, true], ["protocol", undefined, false, true],
    ["http_status", 404, false, false], ["http_status", 429, false, true], ["http_status", 500, false, true],
    ["not_html", undefined, false, false],
  ] as const) {
    const error = new BrowserError(kind, "failure", undefined, status);
    equal([error.is_infrastructure(), error.is_transient_render_error()], [infrastructure, transient]);
  }
});

Deno.test("ReadinessReason.parse returns known reasons and falls back to unknown", () => {
  equal(ReadinessReason.parse("deadline"), ReadinessReason.DEADLINE);
  equal(ReadinessReason.parse("network"), ReadinessReason.NETWORK);
  equal(ReadinessReason.parse("not-a-reason"), ReadinessReason.UNKNOWN);
});

Deno.test("NetworkAccessPolicy rejects URLs that are not HTTP origins", async () => {
  for (const origin of [
    "https://example.com/private", "https://example.com/private/..", "https://example.com//",
    "https://example.com?key=value", "https://example.com?", "https://example.com/#fragment", "https://example.com#",
    "https://user@example.com", "https://user:password@example.com", "https://@example.com",
    "ftp://example.com", "file:///example.com", "data:text/plain,example", "example.com", "https://", "",
    "https://example.com:invalid", "https://[invalid]",
    "https:example.com", "https://example.com\\private", " https://example.com", "https://exam\tple.com",
  ]) {
    await rejects(async () => new NetworkAccessPolicy(true, [origin]), (error) => error instanceof TypeError);
    const policy = new NetworkAccessPolicy(true, ["https://allowed.example"]);
    await rejects(async () => { policy.allowed_http_origins = ["https://replacement.example", origin]; }, (error) => error instanceof TypeError);
    equal(policy.allowed_http_origins, ["https://allowed.example"]);
  }
});

Deno.test("NetworkAccessPolicy accepts HTTP origins with ports and an optional root slash", () => {
  const origins = ["https://example.com", "http://localhost:8080/", "HTTPS://EXAMPLE.COM:443", "http://[::1]:8080"];
  const policy = new NetworkAccessPolicy(true, origins);
  equal(policy.allowed_http_origins, origins);
  policy.allowed_http_origins = ["https://replacement.example/"];
  equal(policy.allowed_http_origins, ["https://replacement.example/"]);
});

Deno.test("option list reads are defensive copies and assignments replace values", () => {
  const hook = new ScriptHook("hook", HookPhase.BEFORE_CAPTURE, "", HookFailurePolicy.CONTINUE);
  const access = new NetworkAccessPolicy(false, ["https://allowed.example"], ["/blocked"]);
  const policy = new RenderPolicy({ ignored_target_url_prefixes: ["/ignored"], network_access: access, hooks: [hook] });
  const common = new BrowserCommonOptions({ document_start_hooks: ["start"], pre_capture_hooks: ["capture"], ignored_target_url_prefixes: ["/common"] });
  const startup = new publicApi.ChromiumStartupEnvironment({ binary: "/chromium", profile_dir: "/profile", port: 9222, headless: true, http_only: false, extensions: ["/extension"], args: ["--flag"] });
  const backend = new publicApi.ChromiumBackendOptions({ extensions: ["/backend-extension"] });

  policy.ignored_target_url_prefixes.push("/mutated");
  policy.hooks.pop();
  access.allowed_http_origins.push("https://mutated.example");
  common.document_start_hooks.push("mutated");
  common.pre_capture_hooks.pop();
  common.ignored_target_url_prefixes.push("/mutated");
  startup.extensions.pop();
  startup.args.push("--mutated");
  backend.extensions.pop();

  equal(policy.ignored_target_url_prefixes, ["/ignored"]);
  equal(policy.hooks, [hook]);
  equal(access.allowed_http_origins, ["https://allowed.example"]);
  equal(common.document_start_hooks, ["start"]);
  equal(common.pre_capture_hooks, ["capture"]);
  equal(common.ignored_target_url_prefixes, ["/common"]);
  equal(startup.extensions, ["/extension"]);
  equal(startup.args, ["--flag"]);
  equal(backend.extensions, ["/backend-extension"]);

  policy.ignored_target_url_prefixes = ["/replacement"];
  equal(policy.ignored_target_url_prefixes, ["/replacement"]);
});

Deno.test("public module exports a versioned typed SDK surface", () => {
  const required = [
    "BackendError", "Browser", "BrowserCommonOptions", "BrowserCrashedError", "BrowserError", "BrowserIdentityMode", "BrowserInUseError",
    "BrowserOptions", "BrowserSessionContext", "ChromiumBackendOptions", "ChromiumStartupEnvironment",
    "DEFAULT_USER_AGENT", "HookFailurePolicy", "HookPhase", "NetworkAccessPolicy", "Pool", "ProtocolError",
    "ReadinessReason", "RenderError", "RenderPolicy", "RenderRequest", "RenderStage", "ScriptHook", "Tab",
    "UBLOCK_ORIGIN_VERSION", "UblockError", "VisualStabilityMode", "__version__", "browser_log_tail",
    "browser_session", "chromium_startup_environment", "default_chromium_binary", "default_profile_dir",
    "ensure_browser", "ensure_ublock_origin", "fetch_bytes", "human_click", "human_scroll", "kill",
    "launch_browser_window", "navigate", "profile_process_commands", "sha256Hex", "sha256HexSync", "sleep",
    "think", "wait_browser_window_exit",
  ];
  for (const name of required) equal(name in publicApi, true);
  equal(publicApi.__version__, "0.1.0");
  const typed: [
    BrowserConnectOptions | undefined,
    JSONScalar | undefined,
    JSONValue | undefined,
    ActiveNetworkSnapshot | undefined,
    CdpCommandTimeout | undefined,
    CdpStats | undefined,
    ChromiumLiveStats | undefined,
    ChromiumProcessStats | undefined,
    ChromiumStats | undefined,
    ChromiumTabStartupStats | undefined,
    ChromiumTabStats | undefined,
    CollectedResponse | undefined,
    HiddenContentBounds | undefined,
    HookResult | undefined,
    NetworkObservation | undefined,
    PageFingerprint | undefined,
    ReadinessSnapshot | undefined,
    RenderDiagnostics | undefined,
    RenderResult | undefined,
    ResponseHeader | undefined,
    ResponseMetadata | undefined,
    StageTiming | undefined,
    StylesheetSnapshot | undefined,
  ] = Array.from({ length: 23 }, () => undefined) as [
    BrowserConnectOptions | undefined,
    JSONScalar | undefined,
    JSONValue | undefined,
    ActiveNetworkSnapshot | undefined,
    CdpCommandTimeout | undefined,
    CdpStats | undefined,
    ChromiumLiveStats | undefined,
    ChromiumProcessStats | undefined,
    ChromiumStats | undefined,
    ChromiumTabStartupStats | undefined,
    ChromiumTabStats | undefined,
    CollectedResponse | undefined,
    HiddenContentBounds | undefined,
    HookResult | undefined,
    NetworkObservation | undefined,
    PageFingerprint | undefined,
    ReadinessSnapshot | undefined,
    RenderDiagnostics | undefined,
    RenderResult | undefined,
    ResponseHeader | undefined,
    ResponseMetadata | undefined,
    StageTiming | undefined,
    StylesheetSnapshot | undefined,
  ];
  equal(typed.length, 23);
});

Deno.test("public duration helpers reject negative and non-finite values", async () => {
  for (const value of [-1, Number.NaN, Number.POSITIVE_INFINITY]) {
    await rejects(() => publicApi.sleep(value), (error) => error instanceof RangeError && error.message.includes("ms"));
    await rejects(() => publicApi.think(value), (error) => error instanceof RangeError && error.message.includes("min_s"));
    await rejects(() => publicApi.think(0, value), (error) => error instanceof RangeError && error.message.includes("max_s"));
    await rejects(() => publicApi.wait_browser_window_exit(undefined, value), (error) => error instanceof RangeError && error.message.includes("poll_interval"));
    await rejects(() => publicApi.wait_browser_window_exit(undefined, 0, value), (error) => error instanceof RangeError && error.message.includes("startup_timeout"));
  }
});

Deno.test("sleep and think stop when their abort signals fire", async () => {
  const sleepController = new AbortController();
  const sleeping = publicApi.sleep(60_000, sleepController.signal);
  sleepController.abort();
  await rejects(() => sleeping, (error) => error instanceof Error && error.name === "AbortError");

  const thinkController = new AbortController();
  const thinking = publicApi.think(60, 60, thinkController.signal);
  thinkController.abort();
  await rejects(() => thinking, (error) => error instanceof Error && error.name === "AbortError");
});

Deno.test("public render and uBlock errors retain their distinct error roles", () => {
  const diagnostics = {
    render_policy_hash: "policy",
    stage_timings: [],
    hook_results: [],
    network_observations: [],
    network_observations_truncated: false,
    total_network_observation_count: 0,
    fingerprint: undefined,
  };
  const render = new publicApi.RenderError(new BrowserError("protocol", "render failed"), 2, diagnostics);
  equal([render instanceof Error, render instanceof BrowserError, render.name, render.browser_generation, render.error.message], [true, false, "RenderError", 2, "render failed"]);
  const ublock = new publicApi.UblockError("download failed");
  equal([ublock instanceof Error, ublock.message], [true, "download failed"]);
});

Deno.test("browser_session retains configured extension paths", () => {
  const session = publicApi.browser_session({ extensions: ["/tmp/mock-extension"] });
  equal(session.options.extensions, ["/tmp/mock-extension"]);
  equal(publicApi.browser_session().options.extensions, undefined);
});

Deno.test("default Chromium lookup honors its environment override", async () => {
  const original = Deno.env.get("SHADOWDRIVER_CHROMIUM_BINARY");
  const override = "/custom/chromium";
  try {
    Deno.env.set("SHADOWDRIVER_CHROMIUM_BINARY", override);
    equal(await publicApi.default_chromium_binary(), override);
  } finally {
    if (original === undefined) Deno.env.delete("SHADOWDRIVER_CHROMIUM_BINARY");
    else Deno.env.set("SHADOWDRIVER_CHROMIUM_BINARY", original);
  }
});

Deno.test("RenderPolicy stable_hash follows the shared schema and ignores prefix and origin ordering", () => {
  const policy = new RenderPolicy({
    settle: 0.1, render_timeout: 30, scroll: false, load_deferred_before_frames: true, collect_assets: true,
    ignored_target_url_prefixes: ["/z", "/a"],
    network_access: new NetworkAccessPolicy(true, ["https://b.example", "https://a.example"], ["/ads", "/tracker"]),
    visual_stability: VisualStabilityMode.LAYOUT_ONLY,
    hooks: [new ScriptHook("h", HookPhase.BEFORE_CAPTURE, 'document.title = "hi";', HookFailurePolicy.CONTINUE)],
  });
  equal(policy.stable_hash(), "f8141582d2fc09ba19b45851613fe796fd632468bfaf520ed669fcf85c3ccaf9");
  const hash = policy.stable_hash();
  policy.ignored_target_url_prefixes.reverse();
  policy.network_access.allowed_http_origins.reverse();
  policy.network_access.blocked_http_url_prefixes.reverse();
  equal(policy.stable_hash(), hash);
});

Deno.test("RenderPolicy stable_hash changes when capture behavior or hook identity changes", () => {
  const baseline = new RenderPolicy();
  const hash = baseline.stable_hash();
  const variants = [
    new RenderPolicy({ settle: 2 }),
    new RenderPolicy({ render_timeout: 121 }),
    new RenderPolicy({ scroll: false }),
    new RenderPolicy({ load_deferred_before_frames: false }),
    new RenderPolicy({ collect_assets: false }),
    new RenderPolicy({ ignored_target_url_prefixes: ["/private"] }),
    new RenderPolicy({ network_access: new NetworkAccessPolicy(true) }),
    new RenderPolicy({ network_access: new NetworkAccessPolicy(false, ["https://allowed.example"]) }),
    new RenderPolicy({ network_access: new NetworkAccessPolicy(false, [], ["https://blocked.example"]) }),
    new RenderPolicy({ visual_stability: VisualStabilityMode.STRICT_SCREENSHOT }),
    new RenderPolicy({ visual_stability_tolerance_bytes: 1 }),
    new RenderPolicy({ hooks: [new ScriptHook("other-id", HookPhase.BEFORE_CAPTURE, "", HookFailurePolicy.CONTINUE)] }),
    new RenderPolicy({ hooks: [new ScriptHook("hook", HookPhase.DOCUMENT_START, "", HookFailurePolicy.CONTINUE)] }),
    new RenderPolicy({ hooks: [new ScriptHook("hook", HookPhase.BEFORE_CAPTURE, "other source", HookFailurePolicy.CONTINUE)] }),
    new RenderPolicy({ hooks: [new ScriptHook("hook", HookPhase.BEFORE_CAPTURE, "", HookFailurePolicy.FAIL_RENDER)] }),
  ];
  for (const variant of variants) equal(variant.stable_hash() === hash, false);
  const hookA = new ScriptHook("a", HookPhase.BEFORE_CAPTURE, "a", HookFailurePolicy.CONTINUE);
  const hookB = new ScriptHook("b", HookPhase.BEFORE_CAPTURE, "b", HookFailurePolicy.CONTINUE);
  equal(new RenderPolicy({ hooks: [hookA, hookB] }).stable_hash() === new RenderPolicy({ hooks: [hookB, hookA] }).stable_hash(), false);
  equal(new BrowserCommonOptions().workers, 1);
  equal(new BrowserCommonOptions().identity_mode, BrowserIdentityMode.EMULATED);
  equal(new BrowserOptions().backend instanceof Object, true);
});
