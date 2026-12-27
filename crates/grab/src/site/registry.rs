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
