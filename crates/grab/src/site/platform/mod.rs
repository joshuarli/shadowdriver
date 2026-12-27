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

    #[test]
    fn generic_markup_does_not_select_a_platform() {
        assert!(detect("<html><body><main>ordinary article</main></body></html>").is_none());
    }
}
