//! Exact-site overrides are deliberately opt-in and empty until fixture-backed.

use crate::site::policy::PolicyContribution;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteOverride {
    pub host: &'static str,
    pub contribution: PolicyContribution,
}

/// Registry hook for exact hosts.  Platform policy remains the preferred path.
pub fn exact_site_overrides() -> &'static [SiteOverride] {
    &[]
}
