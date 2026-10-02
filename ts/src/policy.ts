import { Schema } from "effect";
import { HookFailurePolicy, HookPhase, NetworkAccessPolicy, RenderPolicy, ScriptHook, VisualStabilityMode } from "./types.ts";

const Duration = Schema.Finite.check(Schema.isGreaterThanOrEqualTo(0));
const Strings = Schema.Array(Schema.String);
const PolicySchema = Schema.Struct({
  settle: Duration, render_timeout: Duration, scroll: Schema.Boolean,
  load_deferred_before_frames: Schema.Boolean, collect_assets: Schema.Boolean,
  ignored_target_url_prefixes: Strings,
  network_access: Schema.Struct({ block_unmatched_http: Schema.Boolean, allowed_http_origins: Strings, blocked_http_url_prefixes: Strings }),
  visual_stability: Schema.Literals(Object.values(VisualStabilityMode)),
  visual_stability_tolerance_bytes: Schema.Int.check(Schema.isGreaterThanOrEqualTo(0)),
  hooks: Schema.Array(Schema.Struct({ id: Schema.String, phase: Schema.Literals(Object.values(HookPhase)), source: Schema.String, failure_policy: Schema.Literals(Object.values(HookFailurePolicy)) })),
});

/** Capture behavior and its identity must describe the same immutable input throughout a queued render. */
export function snapshotPolicy(input: RenderPolicy): RenderPolicy {
  const policy = Schema.decodeUnknownSync(PolicySchema)(input);
  return new RenderPolicy({
    ...policy, ignored_target_url_prefixes: [...policy.ignored_target_url_prefixes],
    network_access: new NetworkAccessPolicy(policy.network_access.block_unmatched_http, policy.network_access.allowed_http_origins, policy.network_access.blocked_http_url_prefixes),
    hooks: policy.hooks.map((hook) => new ScriptHook(hook.id, hook.phase, hook.source, hook.failure_policy)),
  });
}
