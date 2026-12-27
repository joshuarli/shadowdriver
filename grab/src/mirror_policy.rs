//! Generic JavaScript-free mirror policy.
//!
//! These transformations are deliberately owned by grab: their purpose is to
//! keep a saved document useful after the HTML rewrite removes page scripts.
//! They run through shadowdriver's typed hook mechanism, but are neither
//! browser-capture behavior nor site-specific policy.

use shadowdriver::{HookFailurePolicy, HookPhase, ScriptHook};

const OFFLINE_REVEAL_SOURCE: &str = include_str!("mirror_policy/offline_reveal.js");

/// The deterministic hook that exposes content-bearing reveal states and
/// staticizes recognized runtime carousels for JavaScript-free output.
pub fn offline_reveal_hook() -> ScriptHook {
    ScriptHook {
        id: "grab.offline-reveal-static-components".to_owned(),
        phase: HookPhase::BeforeCapture,
        source: OFFLINE_REVEAL_SOURCE.to_owned(),
        failure_policy: HookFailurePolicy::FailRender,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reveal_source_is_packaged_and_nonempty() {
        let source = OFFLINE_REVEAL_SOURCE;
        assert!(!source.trim().is_empty());
        assert!(source.contains("data-grab-reveal-finalized"));
        assert!(source.contains("data-grab-static-carousel"));
    }

    #[test]
    fn offline_reveal_hook_is_named_and_capture_bound() {
        let hook = offline_reveal_hook();
        assert_eq!(hook.id, "grab.offline-reveal-static-components");
        assert_eq!(hook.phase, HookPhase::BeforeCapture);
        assert_eq!(hook.failure_policy, HookFailurePolicy::FailRender);
        assert!(hook.source.contains("data-grab-reveal-finalized"));
        assert!(hook.source.contains("data-grab-static-carousel"));
    }
}
