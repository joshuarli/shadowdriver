//! Substack detection is based on the rendered shell markers in the frozen
//! SemiAnalysis fixture, not on a custom-domain hostname.

use super::{Detection, Platform};
use crate::site::policy::{ContributorTier, PolicyContribution, PolicyPatch};

const SHELL_ATTRIBUTE: &str = "data-substack-shell=";
const SHELL_HEADER_CLASS: &str = "substack-shell-ready";

/// The fixture's publication script leaves both a document-level state marker
/// and a header class. Requiring the pair avoids treating editorial wording or
/// a lone CSS class as a platform assertion.
pub fn detect(html: &str) -> Option<Detection> {
    (html.contains(SHELL_ATTRIBUTE) && html.contains(SHELL_HEADER_CLASS)).then_some(Detection {
        platform: Platform::Substack,
        detector_id: "substack.rendered-shell-markers",
        evidence: "data-substack-shell + substack-shell-ready",
    })
}

/// The fixture-proven rendered shell currently needs no capture override.
/// Keeping a no-op contributor is intentional: provenance records that the
/// platform was selected without inventing a quirk generic capture handles.
pub fn contribution() -> PolicyContribution {
    PolicyContribution {
        id: "platform.substack".to_owned(),
        tier: ContributorTier::Platform,
        reason: "rendered Substack shell markers".to_owned(),
        patch: PolicyPatch::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_rendered_semianalysis_fixture() {
        let fixture =
            include_str!("../../../tests/fixtures/golden/semianalysis/expected/index.html");
        let detection = detect(fixture).expect("fixture should identify rendered Substack shell");
        assert_eq!(detection.platform, Platform::Substack);
        assert_eq!(detection.detector_id, "substack.rendered-shell-markers");
    }

    #[test]
    fn substack_rejects_an_individual_weak_marker() {
        assert!(detect("<html data-substack-shell=\"ready\">").is_none());
        assert!(detect("<header class=\"substack-shell-ready\">").is_none());
    }

    #[test]
    fn test_substack_contribution_is_a_deliberate_no_op() {
        let contribution = contribution();
        assert_eq!(contribution.id, "platform.substack");
        assert_eq!(contribution.reason, "rendered Substack shell markers");
        assert_eq!(contribution.patch, PolicyPatch::default());
    }
}
