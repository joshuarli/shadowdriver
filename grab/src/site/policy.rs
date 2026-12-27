//! Deterministic, typed composition for the capture-policy extension boundary.
//!
//! Contributors can only describe capture decisions.  They cannot receive a
//! browser connection, a queue, a database handle, or filesystem access.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;

/// The fixed precedence order for compiled policy contributors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContributorTier {
    Generic,
    Platform,
    Site,
    Cli,
}

impl ContributorTier {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Generic => "generic",
            Self::Platform => "platform",
            Self::Site => "site",
            Self::Cli => "cli",
        }
    }
}

/// A named declarative hook.  Engines map its stable ID to their own named
/// hook implementation; policy code never evaluates browser-side code.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NamedHook {
    pub id: String,
    pub definition: String,
}

/// A declarative full-URL or URL-path prefix to block during a render.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestBlockRule {
    pub id: String,
    pub pattern: String,
}

/// A declarative readiness signal that the engine may ignore.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReadinessIgnoreRule {
    pub id: String,
    pub signal: String,
}

/// A stable page classification decision available to compiled platforms.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageClassifier {
    pub id: String,
    pub definition: String,
}

/// A narrow declarative rewrite operation.  New operations require evidence
/// from a fixture rather than a general-purpose DOM language.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RewriteRule {
    pub id: String,
    pub definition: String,
}

/// Scalar capture settings.  `None` means that contributor leaves the setting
/// unchanged.  Equal same-tier settings agree; differing settings are errors.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptureScalars {
    pub auto_scroll: Option<bool>,
    pub settle_timeout_ms: Option<u64>,
    pub allow_seed_recapture: Option<bool>,
}

/// A typed, side-effect-free policy patch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PolicyPatch {
    pub scalars: CaptureScalars,
    pub document_start_hooks: Vec<NamedHook>,
    pub behavior_hooks: Vec<NamedHook>,
    pub pre_capture_hooks: Vec<NamedHook>,
    pub request_blocks: Vec<RequestBlockRule>,
    pub readiness_ignores: Vec<ReadinessIgnoreRule>,
    pub page_classifiers: Vec<PageClassifier>,
    pub rewrite_rules: Vec<RewriteRule>,
}

/// One statically compiled policy input and its provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyContribution {
    pub id: String,
    pub tier: ContributorTier,
    pub reason: String,
    pub patch: PolicyPatch,
}

impl PolicyContribution {
    /// A stable digest over this contribution's identity, provenance, and patch.
    pub fn contribution_hash(&self) -> String {
        sha256_hex(&contribution_contract(self))
    }
}

/// Fully composed policy together with the ordered provenance that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCapturePolicy {
    pub auto_scroll: Option<bool>,
    pub settle_timeout_ms: Option<u64>,
    pub allow_seed_recapture: Option<bool>,
    pub document_start_hooks: Vec<NamedHook>,
    pub behavior_hooks: Vec<NamedHook>,
    pub pre_capture_hooks: Vec<NamedHook>,
    pub request_blocks: Vec<RequestBlockRule>,
    pub readiness_ignores: Vec<ReadinessIgnoreRule>,
    pub page_classifiers: Vec<PageClassifier>,
    pub rewrite_rules: Vec<RewriteRule>,
    pub contributors: Vec<PolicyContribution>,
}

impl ResolvedCapturePolicy {
    /// The stable digest of the resolved settings, independent of input order.
    pub fn stable_hash(&self) -> String {
        sha256_hex(&resolved_contract(self))
    }
}

/// Explicit composition failures are part of the policy contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    DuplicateContributor {
        tier: ContributorTier,
        id: String,
    },
    ScalarConflict {
        tier: ContributorTier,
        field: &'static str,
        first_contributor: String,
        second_contributor: String,
    },
    DuplicateDefinition {
        category: &'static str,
        id: String,
        first_contributor: String,
        second_contributor: String,
    },
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateContributor { tier, id } => {
                write!(f, "duplicate {} policy contributor {id}", tier.as_str())
            }
            Self::ScalarConflict {
                tier,
                field,
                first_contributor,
                second_contributor,
            } => write!(
                f,
                "conflicting {field} values at {} tier: {first_contributor} and {second_contributor}",
                tier.as_str()
            ),
            Self::DuplicateDefinition {
                category,
                id,
                first_contributor,
                second_contributor,
            } => write!(
                f,
                "conflicting {category} definition for {id}: {first_contributor} and {second_contributor}"
            ),
        }
    }
}

impl std::error::Error for PolicyError {}

/// Compose generic, platform, exact-site, then CLI policy.  Input order is not
/// meaningful: each tier is ordered by contributor ID before it is applied.
pub fn resolve_capture_policy(
    mut contributions: Vec<PolicyContribution>,
) -> Result<ResolvedCapturePolicy, PolicyError> {
    contributions.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.id.cmp(&b.id)));
    for pair in contributions.windows(2) {
        if pair[0].tier == pair[1].tier && pair[0].id == pair[1].id {
            return Err(PolicyError::DuplicateContributor {
                tier: pair[0].tier,
                id: pair[0].id.clone(),
            });
        }
    }

    let mut result = ResolvedCapturePolicy {
        auto_scroll: None,
        settle_timeout_ms: None,
        allow_seed_recapture: None,
        document_start_hooks: Vec::new(),
        behavior_hooks: Vec::new(),
        pre_capture_hooks: Vec::new(),
        request_blocks: Vec::new(),
        readiness_ignores: Vec::new(),
        page_classifiers: Vec::new(),
        rewrite_rules: Vec::new(),
        contributors: contributions.clone(),
    };
    let mut scalars = ScalarOrigins::default();
    let mut definitions = DefinitionOrigins::default();
    for contribution in &contributions {
        apply_scalars(&mut result, &mut scalars, contribution)?;
        merge_definitions(
            &mut result.document_start_hooks,
            &mut definitions.document_start_hooks,
            &contribution.patch.document_start_hooks,
            "document-start hook",
            contribution,
        )?;
        merge_definitions(
            &mut result.behavior_hooks,
            &mut definitions.behavior_hooks,
            &contribution.patch.behavior_hooks,
            "behavior hook",
            contribution,
        )?;
        merge_definitions(
            &mut result.pre_capture_hooks,
            &mut definitions.pre_capture_hooks,
            &contribution.patch.pre_capture_hooks,
            "pre-capture hook",
            contribution,
        )?;
        merge_definitions(
            &mut result.request_blocks,
            &mut definitions.request_blocks,
            &contribution.patch.request_blocks,
            "request block",
            contribution,
        )?;
        merge_definitions(
            &mut result.readiness_ignores,
            &mut definitions.readiness_ignores,
            &contribution.patch.readiness_ignores,
            "readiness ignore",
            contribution,
        )?;
        merge_definitions(
            &mut result.page_classifiers,
            &mut definitions.page_classifiers,
            &contribution.patch.page_classifiers,
            "page classifier",
            contribution,
        )?;
        merge_definitions(
            &mut result.rewrite_rules,
            &mut definitions.rewrite_rules,
            &contribution.patch.rewrite_rules,
            "rewrite rule",
            contribution,
        )?;
    }
    Ok(result)
}

#[derive(Default)]
struct ScalarOrigins {
    auto_scroll: Option<(ContributorTier, bool, String)>,
    settle_timeout_ms: Option<(ContributorTier, u64, String)>,
    allow_seed_recapture: Option<(ContributorTier, bool, String)>,
}

fn apply_scalar<T: Eq + Copy>(
    target: &mut Option<T>,
    origin: &mut Option<(ContributorTier, T, String)>,
    value: Option<T>,
    tier: ContributorTier,
    contributor: &str,
    field: &'static str,
) -> Result<(), PolicyError> {
    let Some(value) = value else {
        return Ok(());
    };
    if let Some((previous_tier, previous_value, previous_contributor)) = origin
        && *previous_tier == tier
        && *previous_value != value
    {
        return Err(PolicyError::ScalarConflict {
            tier,
            field,
            first_contributor: previous_contributor.clone(),
            second_contributor: contributor.into(),
        });
    }
    *target = Some(value);
    *origin = Some((tier, value, contributor.into()));
    Ok(())
}

fn apply_scalars(
    result: &mut ResolvedCapturePolicy,
    origins: &mut ScalarOrigins,
    contribution: &PolicyContribution,
) -> Result<(), PolicyError> {
    apply_scalar(
        &mut result.auto_scroll,
        &mut origins.auto_scroll,
        contribution.patch.scalars.auto_scroll,
        contribution.tier,
        &contribution.id,
        "auto_scroll",
    )?;
    apply_scalar(
        &mut result.settle_timeout_ms,
        &mut origins.settle_timeout_ms,
        contribution.patch.scalars.settle_timeout_ms,
        contribution.tier,
        &contribution.id,
        "settle_timeout_ms",
    )?;
    apply_scalar(
        &mut result.allow_seed_recapture,
        &mut origins.allow_seed_recapture,
        contribution.patch.scalars.allow_seed_recapture,
        contribution.tier,
        &contribution.id,
        "allow_seed_recapture",
    )
}

#[derive(Default)]
struct DefinitionOrigins {
    document_start_hooks: BTreeMap<String, (String, String)>,
    behavior_hooks: BTreeMap<String, (String, String)>,
    pre_capture_hooks: BTreeMap<String, (String, String)>,
    request_blocks: BTreeMap<String, (String, String)>,
    readiness_ignores: BTreeMap<String, (String, String)>,
    page_classifiers: BTreeMap<String, (String, String)>,
    rewrite_rules: BTreeMap<String, (String, String)>,
}

trait StableDefinition: Clone {
    fn id(&self) -> &str;
    fn definition(&self) -> &str;
}
impl StableDefinition for NamedHook {
    fn id(&self) -> &str {
        &self.id
    }
    fn definition(&self) -> &str {
        &self.definition
    }
}
impl StableDefinition for RequestBlockRule {
    fn id(&self) -> &str {
        &self.id
    }
    fn definition(&self) -> &str {
        &self.pattern
    }
}
impl StableDefinition for ReadinessIgnoreRule {
    fn id(&self) -> &str {
        &self.id
    }
    fn definition(&self) -> &str {
        &self.signal
    }
}
impl StableDefinition for PageClassifier {
    fn id(&self) -> &str {
        &self.id
    }
    fn definition(&self) -> &str {
        &self.definition
    }
}
impl StableDefinition for RewriteRule {
    fn id(&self) -> &str {
        &self.id
    }
    fn definition(&self) -> &str {
        &self.definition
    }
}

fn merge_definitions<T: StableDefinition>(
    target: &mut Vec<T>,
    origins: &mut BTreeMap<String, (String, String)>,
    incoming: &[T],
    category: &'static str,
    contributor: &PolicyContribution,
) -> Result<(), PolicyError> {
    for item in incoming {
        if let Some((definition, first_contributor)) = origins.get(item.id()) {
            if definition != item.definition() {
                return Err(PolicyError::DuplicateDefinition {
                    category,
                    id: item.id().into(),
                    first_contributor: first_contributor.clone(),
                    second_contributor: contributor.id.clone(),
                });
            }
            continue;
        }
        origins.insert(
            item.id().into(),
            (item.definition().into(), contributor.id.clone()),
        );
        target.push(item.clone());
    }
    Ok(())
}

fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn atom(out: &mut String, value: &str) {
    out.push_str(&value.len().to_string());
    out.push(':');
    out.push_str(value);
    out.push('|');
}
fn definitions<T: StableDefinition>(out: &mut String, entries: &[T]) {
    for entry in entries {
        atom(out, entry.id());
        atom(out, entry.definition());
    }
}
fn patch_contract(patch: &PolicyPatch) -> String {
    let mut out = String::new();
    atom(&mut out, &format!("{:?}", patch.scalars.auto_scroll));
    atom(&mut out, &format!("{:?}", patch.scalars.settle_timeout_ms));
    atom(
        &mut out,
        &format!("{:?}", patch.scalars.allow_seed_recapture),
    );
    definitions(&mut out, &patch.document_start_hooks);
    definitions(&mut out, &patch.behavior_hooks);
    definitions(&mut out, &patch.pre_capture_hooks);
    definitions(&mut out, &patch.request_blocks);
    definitions(&mut out, &patch.readiness_ignores);
    definitions(&mut out, &patch.page_classifiers);
    definitions(&mut out, &patch.rewrite_rules);
    out
}
fn contribution_contract(c: &PolicyContribution) -> String {
    let mut out = String::new();
    atom(&mut out, c.tier.as_str());
    atom(&mut out, &c.id);
    atom(&mut out, &c.reason);
    atom(&mut out, &patch_contract(&c.patch));
    out
}
fn resolved_contract(p: &ResolvedCapturePolicy) -> String {
    let mut out = String::new();
    atom(&mut out, &format!("{:?}", p.auto_scroll));
    atom(&mut out, &format!("{:?}", p.settle_timeout_ms));
    atom(&mut out, &format!("{:?}", p.allow_seed_recapture));
    definitions(&mut out, &p.document_start_hooks);
    definitions(&mut out, &p.behavior_hooks);
    definitions(&mut out, &p.pre_capture_hooks);
    definitions(&mut out, &p.request_blocks);
    definitions(&mut out, &p.readiness_ignores);
    definitions(&mut out, &p.page_classifiers);
    definitions(&mut out, &p.rewrite_rules);
    for contributor in &p.contributors {
        atom(&mut out, contributor.tier.as_str());
        atom(&mut out, &contributor.id);
        atom(&mut out, &contributor.contribution_hash());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn contribution(id: &str, tier: ContributorTier, patch: PolicyPatch) -> PolicyContribution {
        PolicyContribution {
            id: id.into(),
            tier,
            reason: "test".into(),
            patch,
        }
    }
    #[test]
    fn precedence_is_generic_platform_site_cli() {
        let policies = vec![
            contribution(
                "cli",
                ContributorTier::Cli,
                PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(false),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ),
            contribution(
                "generic",
                ContributorTier::Generic,
                PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(true),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ),
            contribution(
                "site",
                ContributorTier::Site,
                PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(true),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ),
            contribution(
                "platform",
                ContributorTier::Platform,
                PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(false),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ),
        ];
        let resolved = resolve_capture_policy(policies).unwrap();
        assert_eq!(resolved.auto_scroll, Some(false));
        assert_eq!(
            resolved
                .contributors
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["generic", "platform", "site", "cli"]
        );
    }
    #[test]
    fn scalar_conflict_at_same_tier_is_an_error() {
        let patch = |value| PolicyPatch {
            scalars: CaptureScalars {
                auto_scroll: Some(value),
                ..Default::default()
            },
            ..Default::default()
        };
        let error = resolve_capture_policy(vec![
            contribution("a", ContributorTier::Platform, patch(true)),
            contribution("b", ContributorTier::Platform, patch(false)),
        ])
        .unwrap_err();
        let PolicyError::ScalarConflict {
            tier,
            field,
            first_contributor,
            second_contributor,
        } = error
        else {
            panic!("expected scalar conflict");
        };
        assert_eq!(tier, ContributorTier::Platform);
        assert_eq!(field, "auto_scroll");
        assert_eq!(first_contributor, "a");
        assert_eq!(second_contributor, "b");
        assert_eq!(
            PolicyError::ScalarConflict {
                tier,
                field,
                first_contributor,
                second_contributor,
            }
            .to_string(),
            "conflicting auto_scroll values at platform tier: a and b"
        );
    }

    #[test]
    fn test_same_tier_scalars_that_agree_are_accepted() {
        let resolved = resolve_capture_policy(vec![
            contribution(
                "a",
                ContributorTier::Platform,
                PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(true),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ),
            contribution(
                "b",
                ContributorTier::Platform,
                PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(true),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ),
        ])
        .unwrap();
        assert_eq!(resolved.auto_scroll, Some(true));
    }

    #[test]
    fn additive_rules_deduplicate_and_reject_changed_definitions() {
        let hook = |definition: &str| NamedHook {
            id: "platform.ready".into(),
            definition: definition.into(),
        };
        let a = contribution(
            "a",
            ContributorTier::Generic,
            PolicyPatch {
                behavior_hooks: vec![hook("wait")],
                request_blocks: vec![RequestBlockRule {
                    id: "analytics".into(),
                    pattern: "/track".into(),
                }],
                readiness_ignores: vec![ReadinessIgnoreRule {
                    id: "font".into(),
                    signal: "font-load".into(),
                }],
                ..Default::default()
            },
        );
        let b = contribution(
            "b",
            ContributorTier::Platform,
            PolicyPatch {
                behavior_hooks: vec![hook("wait")],
                request_blocks: vec![RequestBlockRule {
                    id: "analytics".into(),
                    pattern: "/track".into(),
                }],
                readiness_ignores: vec![ReadinessIgnoreRule {
                    id: "font".into(),
                    signal: "font-load".into(),
                }],
                ..Default::default()
            },
        );
        let resolved = resolve_capture_policy(vec![a.clone(), b]).unwrap();
        assert_eq!(
            (
                resolved.behavior_hooks.len(),
                resolved.request_blocks.len(),
                resolved.readiness_ignores.len()
            ),
            (1, 1, 1)
        );
        let changed = contribution(
            "b",
            ContributorTier::Platform,
            PolicyPatch {
                behavior_hooks: vec![hook("click")],
                ..Default::default()
            },
        );
        let error = resolve_capture_policy(vec![a, changed]).unwrap_err();
        let PolicyError::DuplicateDefinition {
            category,
            id,
            first_contributor,
            second_contributor,
        } = error
        else {
            panic!("expected duplicate definition");
        };
        assert_eq!(category, "behavior hook");
        assert_eq!(id, "platform.ready");
        assert_eq!(first_contributor, "a");
        assert_eq!(second_contributor, "b");
        assert_eq!(
            PolicyError::DuplicateDefinition {
                category,
                id,
                first_contributor,
                second_contributor,
            }
            .to_string(),
            "conflicting behavior hook definition for platform.ready: a and b"
        );
    }

    #[test]
    fn test_duplicate_contributor_is_an_error() {
        let error = resolve_capture_policy(vec![
            contribution("generic", ContributorTier::Generic, PolicyPatch::default()),
            contribution("generic", ContributorTier::Generic, PolicyPatch::default()),
        ])
        .unwrap_err();
        let PolicyError::DuplicateContributor { tier, id } = error else {
            panic!("expected duplicate contributor");
        };
        assert_eq!(tier, ContributorTier::Generic);
        assert_eq!(id, "generic");
        assert_eq!(
            PolicyError::DuplicateContributor {
                tier,
                id: id.clone()
            }
            .to_string(),
            "duplicate generic policy contributor generic"
        );
    }

    #[test]
    fn resolved_hash_is_stable_across_input_order() {
        let a = contribution(
            "generic",
            ContributorTier::Generic,
            PolicyPatch {
                readiness_ignores: vec![ReadinessIgnoreRule {
                    id: "network.analytics".into(),
                    signal: "analytics".into(),
                }],
                ..Default::default()
            },
        );
        let b = contribution(
            "platform",
            ContributorTier::Platform,
            PolicyPatch {
                scalars: CaptureScalars {
                    settle_timeout_ms: Some(500),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let first = resolve_capture_policy(vec![a.clone(), b.clone()]).unwrap();
        let second = resolve_capture_policy(vec![b, a]).unwrap();
        assert_eq!(first.stable_hash(), second.stable_hash());
        assert_eq!(
            first.stable_hash(),
            "beb2c93b17585ee1bcddc1358faa0a84ccd239bd4c5d78dbec50cc052338eefb"
        );
        assert_eq!(first.contributors, second.contributors);
    }

    const KNOWN_RICH_STABLE_HASH: &str =
        "e11946d989a6bb282e4eef976b874ab1b634528eea20575d87035d8f0298c5e4";
    const KNOWN_RICH_GENERIC_CONTRIBUTION_HASH: &str =
        "7edb9555ac902be56b8e014e6be0017a2878e0e258f19072a80762634ae0a3c4";
    const KNOWN_RICH_PLATFORM_CONTRIBUTION_HASH: &str =
        "c8dfc4fe1b31fcec0203d87693bb1bc4668febe1e71cd0d0ba3b54dc1f4fc5b2";
    const KNOWN_UNICODE_CONTRIBUTION_HASH: &str =
        "872a04d3893fb3434fbe8204602639c768b0f9839ee6425e9f3149ecb06520cc";
    const KNOWN_UNICODE_STABLE_HASH: &str =
        "a2e3138c0286d82124bd27180a73956b90d68c5846a968c14aedf58d4de19ed5";

    fn rich_contributions() -> Vec<PolicyContribution> {
        vec![
            PolicyContribution {
                id: "generic.rich".to_owned(),
                tier: ContributorTier::Generic,
                reason: "generic rich fixture".to_owned(),
                patch: PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(false),
                        ..Default::default()
                    },
                    document_start_hooks: vec![NamedHook {
                        id: "grab.document-start".to_owned(),
                        definition: "window.__grabStart = true;".to_owned(),
                    }],
                    page_classifiers: vec![PageClassifier {
                        id: "grab.soft-404".to_owned(),
                        definition: "title-contains-404".to_owned(),
                    }],
                    ..Default::default()
                },
            },
            PolicyContribution {
                id: "platform.rich".to_owned(),
                tier: ContributorTier::Platform,
                reason: "platform rich fixture".to_owned(),
                patch: PolicyPatch {
                    scalars: CaptureScalars {
                        settle_timeout_ms: Some(750),
                        ..Default::default()
                    },
                    behavior_hooks: vec![NamedHook {
                        id: "grab.settle".to_owned(),
                        definition: "void 0;".to_owned(),
                    }],
                    pre_capture_hooks: vec![NamedHook {
                        id: "grab.reveal".to_owned(),
                        definition: "window.__grabReveal && window.__grabReveal();".to_owned(),
                    }],
                    request_blocks: vec![RequestBlockRule {
                        id: "shopify.checkout-web".to_owned(),
                        pattern: "/cdn/shopifycloud/checkout-web/".to_owned(),
                    }],
                    readiness_ignores: vec![ReadinessIgnoreRule {
                        id: "grab.ignore-fonts".to_owned(),
                        signal: "font-load".to_owned(),
                    }],
                    rewrite_rules: vec![RewriteRule {
                        id: "grab.carousel".to_owned(),
                        definition: "staticize-carousel".to_owned(),
                    }],
                    ..Default::default()
                },
            },
        ]
    }

    #[test]
    fn test_known_rich_policy_hashes_match_rust() {
        let resolved = resolve_capture_policy(rich_contributions()).unwrap();
        assert_eq!(
            resolved
                .contributors
                .iter()
                .map(PolicyContribution::contribution_hash)
                .collect::<Vec<_>>(),
            vec![
                KNOWN_RICH_GENERIC_CONTRIBUTION_HASH.to_owned(),
                KNOWN_RICH_PLATFORM_CONTRIBUTION_HASH.to_owned(),
            ]
        );
        assert_eq!(resolved.stable_hash(), KNOWN_RICH_STABLE_HASH);
        assert_eq!(resolved.auto_scroll, Some(false));
        assert_eq!(resolved.settle_timeout_ms, Some(750));
        assert_eq!(
            resolved
                .document_start_hooks
                .iter()
                .map(|hook| hook.id.as_str())
                .collect::<Vec<_>>(),
            ["grab.document-start"]
        );
        assert_eq!(
            resolved
                .request_blocks
                .iter()
                .map(|rule| rule.pattern.as_str())
                .collect::<Vec<_>>(),
            ["/cdn/shopifycloud/checkout-web/"]
        );
        assert_eq!(
            resolved
                .readiness_ignores
                .iter()
                .map(|rule| rule.signal.as_str())
                .collect::<Vec<_>>(),
            ["font-load"]
        );
    }

    #[test]
    fn test_known_unicode_hashes_match_rust() {
        let unicode_contribution = PolicyContribution {
            id: "unicode.é".to_owned(),
            tier: ContributorTier::Site,
            reason: "café — 500".to_owned(),
            patch: PolicyPatch {
                document_start_hooks: vec![NamedHook {
                    id: "ünïcode.hook".to_owned(),
                    definition: "window.__grabÉ = '✓';".to_owned(),
                }],
                request_blocks: vec![RequestBlockRule {
                    id: "blöck".to_owned(),
                    pattern: "/träck/".to_owned(),
                }],
                ..Default::default()
            },
        };
        assert_eq!(
            unicode_contribution.contribution_hash(),
            KNOWN_UNICODE_CONTRIBUTION_HASH
        );
        assert_eq!(
            resolve_capture_policy(vec![unicode_contribution])
                .unwrap()
                .stable_hash(),
            KNOWN_UNICODE_STABLE_HASH
        );
    }

    #[test]
    fn test_changed_contribution_changes_the_hash() {
        let baseline = resolve_capture_policy(rich_contributions())
            .unwrap()
            .stable_hash();
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(baseline);
        let mutations = vec![
            contribution(
                "generic.rich",
                ContributorTier::Generic,
                PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(false),
                        ..Default::default()
                    },
                    document_start_hooks: vec![NamedHook {
                        id: "grab.document-start".to_owned(),
                        definition: "window.__grabStart = 1;".to_owned(),
                    }],
                    ..Default::default()
                },
            ),
            PolicyContribution {
                id: "generic.rich".to_owned(),
                tier: ContributorTier::Generic,
                reason: "a different reason".to_owned(),
                patch: PolicyPatch {
                    scalars: CaptureScalars {
                        auto_scroll: Some(false),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
            contribution(
                "generic.rich",
                ContributorTier::Generic,
                PolicyPatch {
                    scalars: CaptureScalars::default(),
                    ..Default::default()
                },
            ),
        ];
        for mutation in mutations {
            let digest = resolve_capture_policy(vec![mutation])
                .unwrap()
                .stable_hash();
            assert!(!seen.contains(&digest));
            seen.insert(digest);
        }
    }

    #[test]
    fn test_explicit_false_and_unset_scalars_are_different_decisions() {
        let unset = resolve_capture_policy(vec![contribution(
            "a",
            ContributorTier::Cli,
            PolicyPatch::default(),
        )])
        .unwrap();
        let explicit = resolve_capture_policy(vec![contribution(
            "a",
            ContributorTier::Cli,
            PolicyPatch {
                scalars: CaptureScalars {
                    auto_scroll: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            },
        )])
        .unwrap();
        assert_eq!(unset.auto_scroll, None);
        assert_eq!(explicit.auto_scroll, Some(false));
        assert_ne!(unset.stable_hash(), explicit.stable_hash());
    }

    #[test]
    fn test_contributors_json_escapes_like_rust() {
        let policy = resolve_capture_policy(vec![PolicyContribution {
            id: "id\"with\\slash\nnewline\ttab\rcr é".to_owned(),
            tier: ContributorTier::Cli,
            reason: "r".to_owned(),
            patch: PolicyPatch::default(),
        }])
        .unwrap();
        assert_eq!(
            crate::site::registry::contributors_json(&policy),
            r#"[{"id":"id\"with\\slash\nnewline\ttab\rcr é","tier":"cli","hash":"27e475ecb36ec7f985d600103ebb97a3766c7f082b395f6a24388db291f5bdd0"}]"#
        );
    }
}
