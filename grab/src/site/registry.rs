//! Compiled registry helpers.  There is no dynamic plugin loading.

use super::overrides::{SiteOverride, exact_site_overrides};
use super::platform::{Detection, Platform, detect};
use super::policy::{
    CaptureScalars, ContributorTier, PolicyContribution, PolicyPatch, ResolvedCapturePolicy,
    resolve_capture_policy,
};
use crate::config::Config;

pub fn detect_platform(html: &str) -> Option<Detection> {
    detect(html)
}
pub fn exact_site_override(host: &str) -> Option<&'static SiteOverride> {
    exact_site_overrides()
        .iter()
        .find(|entry| entry.host.eq_ignore_ascii_case(host))
}

/// Resolve the static policy layers for one URL. `detected_platform` is
/// rendered-site evidence cached by the crawl engine, not hostname folklore.
pub fn resolve_for_page(
    host: &str,
    detected_platform: Option<Platform>,
    cfg: &Config,
) -> Result<ResolvedCapturePolicy, super::policy::PolicyError> {
    let mut contributions = vec![PolicyContribution {
        id: "generic.grab-defaults".to_owned(),
        tier: ContributorTier::Generic,
        reason: "generic offline capture".to_owned(),
        patch: PolicyPatch::default(),
    }];
    if let Some(platform) = detected_platform {
        contributions.push(match platform {
            Platform::Substack => super::platform::substack::contribution(),
            Platform::Shopify => super::platform::shopify::contribution(),
        });
    }
    if let Some(override_policy) = exact_site_override(host) {
        contributions.push(override_policy.contribution.clone());
    }
    contributions.push(PolicyContribution {
        id: "cli.capture-options".to_owned(),
        tier: ContributorTier::Cli,
        reason: "explicit effective CLI/configuration values".to_owned(),
        patch: PolicyPatch {
            scalars: CaptureScalars {
                auto_scroll: Some(cfg.scroll),
                settle_timeout_ms: Some(cfg.settle.as_millis().min(u128::from(u64::MAX)) as u64),
                allow_seed_recapture: Some(true),
            },
            ..PolicyPatch::default()
        },
    });
    resolve_capture_policy(contributions)
}

/// Compact deterministic provenance stored with each capture attempt. Policy
/// source remains in compiled code; the database receives only stable IDs,
/// tiers, and semantic contribution hashes.
pub fn contributors_json(policy: &ResolvedCapturePolicy) -> String {
    let entries = policy
        .contributors
        .iter()
        .map(|contribution| {
            format!(
                "{{\"id\":\"{}\",\"tier\":\"{}\",\"hash\":\"{}\"}}",
                json_escape(&contribution.id),
                contribution.tier.as_str(),
                contribution.contribution_hash(),
            )
        })
        .collect::<Vec<_>>();
    format!("[{}]", entries.join(","))
}

fn json_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::platform::Platform;
    use std::time::Duration;

    const KNOWN_PAGE_HASHES: [(Option<Platform>, &str); 3] = [
        (
            None,
            "586a24d925dc0ab9705f2403a3307c2416544fce4640a25ccf17274f655258a4",
        ),
        (
            Some(Platform::Substack),
            "a934117c320a8039ce1ff661d4f3cd282a1a3a0265210ef668e35ce7246badfe",
        ),
        (
            Some(Platform::Shopify),
            "a033bcf4e9146e8d39a482a726407279329171bb5ce601646098d011c681a656",
        ),
    ];

    const KNOWN_PAGE_CONTRIBUTORS_JSON: [(Option<Platform>, &str); 3] = [
        (
            None,
            r#"[{"id":"generic.grab-defaults","tier":"generic","hash":"4016a0f0cc06afa0b182c054288c68ec7232eb03ab69db94fa450e7555ef4031"},{"id":"cli.capture-options","tier":"cli","hash":"3e1cee50c58a65a33b7465ba1cc0bd94ccc91a5f37af79f03632e95c1b305190"}]"#,
        ),
        (
            Some(Platform::Substack),
            r#"[{"id":"generic.grab-defaults","tier":"generic","hash":"4016a0f0cc06afa0b182c054288c68ec7232eb03ab69db94fa450e7555ef4031"},{"id":"platform.substack","tier":"platform","hash":"4c85cdd00ae6996bee3782ef328cf5e14dfb3337e28c17d47eb80a02a9ea8310"},{"id":"cli.capture-options","tier":"cli","hash":"3e1cee50c58a65a33b7465ba1cc0bd94ccc91a5f37af79f03632e95c1b305190"}]"#,
        ),
        (
            Some(Platform::Shopify),
            r#"[{"id":"generic.grab-defaults","tier":"generic","hash":"4016a0f0cc06afa0b182c054288c68ec7232eb03ab69db94fa450e7555ef4031"},{"id":"platform.shopify","tier":"platform","hash":"156ba4ef0dac1762bebc14465feaa7cfa9b452a6c7e3e2160dbd596dcee08b3d"},{"id":"cli.capture-options","tier":"cli","hash":"3e1cee50c58a65a33b7465ba1cc0bd94ccc91a5f37af79f03632e95c1b305190"}]"#,
        ),
    ];

    fn default_config() -> Config {
        Config {
            scroll: true,
            settle: Duration::from_millis(1500),
            ..Config::default()
        }
    }

    #[test]
    fn test_resolve_for_page_hash_matches_rust() {
        for (platform, known_hash) in KNOWN_PAGE_HASHES {
            let resolved = resolve_for_page("example.com", platform, &default_config()).unwrap();
            assert_eq!(resolved.stable_hash(), known_hash, "{platform:?}");
            let expected = KNOWN_PAGE_CONTRIBUTORS_JSON
                .iter()
                .find(|(candidate, _)| *candidate == platform)
                .unwrap()
                .1;
            assert_eq!(contributors_json(&resolved), expected, "{platform:?}");
        }
    }

    #[test]
    fn test_resolve_for_page_layers_and_scalars() {
        let resolved =
            resolve_for_page("example.com", Some(Platform::Shopify), &default_config()).unwrap();
        assert_eq!(
            resolved
                .contributors
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            [
                "generic.grab-defaults",
                "platform.shopify",
                "cli.capture-options"
            ]
        );
        assert_eq!(resolved.auto_scroll, Some(true));
        assert_eq!(resolved.settle_timeout_ms, Some(1500));
        assert_eq!(resolved.allow_seed_recapture, Some(true));
        assert_eq!(
            resolved
                .request_blocks
                .iter()
                .map(|rule| rule.pattern.as_str())
                .collect::<Vec<_>>(),
            ["/cdn/shopifycloud/checkout-web/"]
        );
        assert_eq!(
            resolved.contributors[1].contribution_hash(),
            "156ba4ef0dac1762bebc14465feaa7cfa9b452a6c7e3e2160dbd596dcee08b3d"
        );
    }

    #[test]
    fn test_resolved_config_values_change_the_page_hash() {
        let base = resolve_for_page("example.com", None, &default_config()).unwrap();
        let other = resolve_for_page(
            "example.com",
            None,
            &Config {
                scroll: false,
                settle: Duration::from_millis(1500),
                ..Config::default()
            },
        )
        .unwrap();
        assert_ne!(base.stable_hash(), other.stable_hash());
        assert_eq!(other.auto_scroll, Some(false));
    }

    #[test]
    fn test_settle_is_milliseconds_and_clamped_to_u64() {
        let resolved = resolve_for_page(
            "example.com",
            None,
            &Config {
                scroll: true,
                settle: Duration::from_millis(1234),
                ..Config::default()
            },
        )
        .unwrap();
        assert_eq!(resolved.settle_timeout_ms, Some(1234));
        let inscribed = resolve_for_page(
            "example.com",
            None,
            &Config {
                scroll: true,
                settle: Duration::ZERO,
                ..Config::default()
            },
        )
        .unwrap();
        assert_eq!(inscribed.settle_timeout_ms, Some(0));
        let clamped = resolve_for_page(
            "example.com",
            None,
            &Config {
                scroll: true,
                settle: Duration::from_secs(u64::MAX),
                ..Config::default()
            },
        )
        .unwrap();
        assert_eq!(clamped.settle_timeout_ms, Some(u64::MAX));
    }

    #[test]
    fn test_exact_site_overrides_are_empty_until_fixture_backed() {
        assert!(crate::site::overrides::exact_site_overrides().is_empty());
        assert!(exact_site_override("example.com").is_none());
    }
}
