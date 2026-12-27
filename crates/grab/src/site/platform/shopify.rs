//! Shopify detection is based on the rendered shell markers in the frozen
//! Storied Objects fixture, not on a shop hostname or URL shape.

use super::{Detection, Platform};
use crate::site::policy::{ContributorTier, PolicyContribution, PolicyPatch, RequestBlockRule};

const SHELL_ATTRIBUTE: &str = "data-shopify-shell=";
const THEME_STYLESHEET: &str = "/shop/theme.css";

/// The fixture's theme script writes a document-level shell marker, while the
/// rendered documents consistently retain the theme stylesheet identity. The
/// pair is stronger than generic product/cart vocabulary and remains visible
/// after a custom domain is rendered.
pub fn detect(html: &str) -> Option<Detection> {
    (html.contains(SHELL_ATTRIBUTE) && html.contains(THEME_STYLESHEET)).then_some(Detection {
        platform: Platform::Shopify,
        detector_id: "shopify.rendered-shell-markers",
        evidence: "data-shopify-shell + /shop/theme.css",
    })
}

/// Shopify storefront pages preload checkout-web bundles for accelerated
/// checkout. Those bundles cannot make a JavaScript-free offline mirror
/// functional, so block the path during browser capture as well as in the
/// generic asset-discovery filter.
pub fn contribution() -> PolicyContribution {
    PolicyContribution {
        id: "platform.shopify".to_owned(),
        tier: ContributorTier::Platform,
        reason: "rendered Shopify shell markers".to_owned(),
        patch: PolicyPatch {
            request_blocks: vec![RequestBlockRule {
                id: "shopify.checkout-web".to_owned(),
                pattern: "/cdn/shopifycloud/checkout-web/".to_owned(),
            }],
            ..PolicyPatch::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_rendered_storied_objects_fixture() {
        let fixture =
            include_str!("../../../tests/fixtures/golden/storied-objects/expected/index.html");
        let detection = detect(fixture).expect("fixture should identify rendered Shopify shell");
        assert_eq!(detection.platform, Platform::Shopify);
        assert_eq!(detection.detector_id, "shopify.rendered-shell-markers");
    }

    #[test]
    fn shopify_rejects_an_individual_weak_marker() {
        assert!(detect("<html data-shopify-shell=\"ready\">").is_none());
        assert!(detect("<link href=\"/shop/theme.css\">").is_none());
    }

    #[test]
    fn contribution_blocks_checkout_web_bundles() {
        let contribution = contribution();
        assert_eq!(contribution.id, "platform.shopify");
        assert_eq!(contribution.reason, "rendered Shopify shell markers");
        assert_eq!(contribution.patch.request_blocks.len(), 1);
        assert_eq!(
            contribution.patch.request_blocks[0].id,
            "shopify.checkout-web"
        );
        assert_eq!(
            contribution.patch.request_blocks[0].pattern,
            "/cdn/shopifycloud/checkout-web/"
        );
    }
}
