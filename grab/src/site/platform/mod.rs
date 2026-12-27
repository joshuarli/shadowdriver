//! Evidence-only platform detection from rendered markup.

pub mod shopify;
pub mod substack;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Platform {
    Substack,
    Shopify,
}

impl Platform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Substack => "substack",
            Self::Shopify => "shopify",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    pub platform: Platform,
    pub detector_id: &'static str,
    pub evidence: &'static str,
}

/// Detect a platform from rendered, fixture-proven shell markers only.
pub fn detect(html: &str) -> Option<Detection> {
    substack::detect(html).or_else(|| shopify::detect(html))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden_html(fixture: &str) -> &'static str {
        match fixture {
            "semianalysis" => include_str!(
                "../../../tests/fixtures/golden/semianalysis/expected/index.html"
            ),
            "storied-objects" => include_str!(
                "../../../tests/fixtures/golden/storied-objects/expected/index.html"
            ),
            other => panic!("unknown fixture: {other}"),
        }
    }

    #[test]
    fn generic_markup_does_not_select_a_platform() {
        assert!(detect("<html><body><main>ordinary article</main></body></html>").is_none());
    }

    #[test]
    fn test_each_fixture_selects_exactly_one_platform() {
        let semianalysis = golden_html("semianalysis");
        let storied_objects = golden_html("storied-objects");

        assert!(substack::detect(semianalysis).is_some());
        assert!(shopify::detect(semianalysis).is_none());
        assert!(shopify::detect(storied_objects).is_some());
        assert!(substack::detect(storied_objects).is_none());
    }

    #[test]
    fn test_detection_reports_its_evidence() {
        assert_eq!(
            substack::detect(golden_html("semianalysis")),
            Some(Detection {
                platform: Platform::Substack,
                detector_id: "substack.rendered-shell-markers",
                evidence: "data-substack-shell + substack-shell-ready",
            })
        );
        assert_eq!(
            shopify::detect(golden_html("storied-objects")),
            Some(Detection {
                platform: Platform::Shopify,
                detector_id: "shopify.rendered-shell-markers",
                evidence: "data-shopify-shell + /shop/theme.css",
            })
        );
    }

    #[test]
    fn test_platform_wire_spelling_is_the_detection_evidence_value() {
        assert_eq!(Platform::Substack.as_str(), "substack");
        assert_eq!(Platform::Shopify.as_str(), "shopify");
    }
}
