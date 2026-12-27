//! Typed generic classification of rendered HTML.
//!
//! WAF, browser error, rate-limit, soft-404, and minimum-content checks are
//! web-wide behavior rather than platform policies. The output is deliberately
//! small and stable so attempt evidence can say which generic classifier made
//! a decision without parsing a human error string.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageDisposition {
    Accept,
    Retry { reason: RetryReason },
    NotFound,
    Blocked { challenge: ChallengeKind },
}

impl PageDisposition {
    pub const fn classifier_id(self) -> &'static str {
        match self {
            Self::Accept => "generic.accept",
            Self::Retry { reason } => reason.classifier_id(),
            Self::NotFound => "generic.soft_not_found",
            Self::Blocked { challenge } => challenge.classifier_id(),
        }
    }

    pub const fn decision(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Retry { .. } => "retry",
            Self::NotFound => "not_found",
            Self::Blocked { .. } => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryReason {
    TooSmall,
    BrowserErrorPage,
    RateLimited,
}

impl RetryReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TooSmall => "page_too_small",
            Self::BrowserErrorPage => "browser_error_page",
            Self::RateLimited => "rate_limited",
        }
    }

    pub(crate) const fn classifier_id(self) -> &'static str {
        match self {
            Self::TooSmall => "generic.minimum_content",
            Self::BrowserErrorPage => "generic.browser_error_page",
            Self::RateLimited => "generic.rate_limit",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengeKind {
    Waf,
}

impl ChallengeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Waf => "waf_challenge",
        }
    }

    pub(crate) const fn classifier_id(self) -> &'static str {
        match self {
            Self::Waf => "generic.waf_challenge",
        }
    }
}

pub fn classify_rendered_html(html: &str, minimum_bytes: usize) -> PageDisposition {
    // Rate-limit documents are often deliberately tiny (the historical
    // DigitalFire response was 81 bytes). Classify that semantic marker before
    // the generic size guard so it reaches origin backoff rather than being
    // treated as an ordinary undersized-render retry.
    if looks_like_rate_limit_page(html) {
        return PageDisposition::Retry {
            reason: RetryReason::RateLimited,
        };
    }
    if html.len() < minimum_bytes {
        return PageDisposition::Retry {
            reason: RetryReason::TooSmall,
        };
    }
    if looks_like_browser_error_page(html) {
        return PageDisposition::Retry {
            reason: RetryReason::BrowserErrorPage,
        };
    }
    if looks_like_waf_challenge(html) {
        return PageDisposition::Blocked {
            challenge: ChallengeKind::Waf,
        };
    }
    if looks_like_not_found_page(html) {
        return PageDisposition::NotFound;
    }
    PageDisposition::Accept
}

/// Chromium's own error document has enough bytes to resemble a page but no
/// site content. The class marker is its stable signal.
pub fn looks_like_browser_error_page(html: &str) -> bool {
    html.contains("class=\"neterror\"")
}

/// Generic Cloudflare/DataDome/Turnstile/reCAPTCHA challenge markers. Cap the
/// scan because every rendered page crosses this classifier.
pub fn looks_like_waf_challenge(html: &str) -> bool {
    let head = prefix(html);
    head.contains("<title>Just a moment...</title>")
        || head.contains("challenges.cloudflare.com")
        || head.contains("challenges.cloudflare.com/turnstile")
        || head.contains("cf-turnstile")
        || head.contains("captcha-delivery.com")
        || head.contains("protected by datadome")
        || head.contains("geo.captcha-delivery")
        || head.contains("g-recaptcha")
        || head.contains("recaptcha/api.js")
        || head.contains("google.com/recaptcha")
}

pub fn looks_like_not_found_page(html: &str) -> bool {
    let head = prefix(html);
    head.contains("<title>404 Not")
        || head.contains("<title>404 Page")
        || head.contains("<title>404 -")
        || head.contains("<title>404 |")
        || head.contains("<title>404</title>")
        || head.contains("<title>Page not found")
        || head.contains("<title>Not Found</title>")
        || head.contains("<title>Error 404")
        || head.contains("<hr><center>nginx")
        || head.contains("The requested URL was not found")
}

pub fn looks_like_rate_limit_page(html: &str) -> bool {
    let head = prefix(html);
    head.contains("Too many requests")
        || head.contains("too many requests")
        || head.contains("Rate limit")
        || head.contains("rate limit")
        || head.contains("503 Service Temporarily Unavailable")
        || head.contains("503 Service Unavailable")
        || head.contains("Request was throttled")
        || head.contains("Access Denied - Too Many")
        || head.contains("<title>429 Too Many Requests</title>")
}

fn prefix(html: &str) -> &str {
    let end = html.ceil_char_boundary(html.len().min(2048));
    &html[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifier_precedence_is_explicit() {
        assert_eq!(
            classify_rendered_html("<body class=\"neterror\">x</body>", 1),
            PageDisposition::Retry {
                reason: RetryReason::BrowserErrorPage
            }
        );
        assert_eq!(
            classify_rendered_html("<title>Just a moment...</title>", 1),
            PageDisposition::Blocked {
                challenge: ChallengeKind::Waf
            }
        );
        assert_eq!(
            classify_rendered_html("<title>Not Found</title>", 1),
            PageDisposition::NotFound
        );
    }

    #[test]
    fn minimum_content_and_rate_limit_are_retriable() {
        assert_eq!(
            classify_rendered_html("x", 2),
            PageDisposition::Retry {
                reason: RetryReason::TooSmall
            }
        );
        assert_eq!(
            classify_rendered_html("<p>Too many requests</p>", 1),
            PageDisposition::Retry {
                reason: RetryReason::RateLimited
            }
        );
        assert_eq!(
            classify_rendered_html("Too many requests", 150),
            PageDisposition::Retry {
                reason: RetryReason::RateLimited
            },
            "small rate-limit bodies must not fall through to the generic minimum-byte retry"
        );
        assert_eq!(
            classify_rendered_html("<main>ordinary page</main>", 1),
            PageDisposition::Accept
        );
    }
}
