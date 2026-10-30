# SHD-15: Child target setup failures

Status: implemented

## Summary

Rust releases a paused iframe or worker even when CDP setup of that target failed, and the render still succeeds. TypeScript fails the render when network setup throws, and still ignores identity-override failures. The main frame on both stacks treats the same commands as mandatory.

## Motivation

`RenderPolicy.network_access` is how grab keeps a replay on one origin. `grab-ts/src/verify.ts` sets `block_unmatched_http` and then treats requests recorded with `network_access_policy` as external. A child that never received `Fetch.enable` can load other origins without that marker, so the replay can pass while it used the network.

Emulated mode has the same shape for identity. The main frame fails the render when the user-agent, locale, or timezone override fails. `prepare_child_session` and `Browser._prepareChild` discard those errors. The iframe then runs with Chromium's own headless identity.

## Design

Apply interception, identity overrides, and document-start hooks before `Runtime.runIfWaitingForDebugger`. If the target is still alive and a required command fails, fail the render with a protocol error and close the target. If the target is already gone, treat that as success. It cannot make further requests.

Do this on both stacks. Rust should stop spawning `prepare_child_session` as an ignored task. The render has to observe the child's setup result. TypeScript should stop swallowing identity and stealth errors inside `_prepareChild`. Service-worker interception failure should fail the render too, instead of returning while the worker stays paused.

## Alternatives considered

Keep best-effort setup and document that confinement and identity apply only to the main frame. Renders survive a target that dies during attach. The replay hole stays.

Retry each command once. A dead target still fails, and a live target that rejects the command is the case that must not continue.

## Open questions

Should a child that closes before setup finishes count as success? Recommendation: yes. Only a live target that rejects setup fails the render.

## Decision

Adopted: a required child setup command that fails on a live target fails the
render with a protocol error and closes the target. A target that is already
gone counts as success.
