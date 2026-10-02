import { BrowserError, HookFailurePolicy, HookPhase, NetworkAccessPolicy, RenderPolicy, ScriptHook, VisualStabilityMode } from "../mod.ts";
import { equal } from "./support.ts";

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

Deno.test("RenderPolicy stable_hash matches Python and ignores prefix and origin ordering", () => {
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
