import { offline_reveal_hook, offline_reveal_source } from "../src/mirror_policy.ts";
import { equal } from "./support.ts";

Deno.test("offline reveal hook packages its capture source", () => {
  const hook = offline_reveal_hook();
  equal(hook.id, "grab.offline-reveal-static-components");
  if (!offline_reveal_source().trim()) throw new Error("offline reveal source is empty");
  if (!offline_reveal_source().includes("data-grab-reveal-finalized")) throw new Error("reveal marker missing from source");
  if (!offline_reveal_source().includes("data-grab-static-carousel")) throw new Error("carousel marker missing from source");
  equal(hook.source, offline_reveal_source());
});

Deno.test("offline reveal hook runs before capture and fails the render on errors", () => {
  const hook = offline_reveal_hook();
  equal(hook.phase, "before_capture");
  equal(hook.failure_policy, "fail_render");
  if (!hook.source.includes("data-grab-reveal-finalized")) throw new Error("reveal policy missing from hook");
});
