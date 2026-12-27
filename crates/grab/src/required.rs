//! Required-resource preservation, decided after assets are published.

use crate::cloner::collected_cache_key;
use crate::seen::{BodyOmissionRecord, OmittedBodies, OmittedBodyRow};

pub const MAX_SAMPLES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OmissionOutcome {
    Unreferenced,
    Published,
    Missing,
}

impl OmissionOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unreferenced => "unreferenced",
            Self::Published => "published",
            Self::Missing => "missing",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequiredResourcesConclusion {
    Complete,
    Recovered,
    Incomplete,
}

impl RequiredResourcesConclusion {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Recovered => "recovered",
            Self::Incomplete => "incomplete",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssessedOmission {
    pub row: OmittedBodyRow,
    pub outcome: OmissionOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredResourcesSummary {
    pub conclusion: RequiredResourcesConclusion,
    pub pages_assessed: i64,
    pub pages_unassessed: i64,
    pub pages_truncated: i64,
    pub omitted: i64,
    pub published: i64,
    pub missing: i64,
    pub unreferenced: i64,
    pub missing_samples: Vec<String>,
}

impl RequiredResourcesSummary {
    pub fn describe(&self) -> String {
        let mut text = format!(
            "{} — {} omitted browser bodies: {} published, {} missing, {} unreferenced",
            self.conclusion.as_str(),
            self.omitted,
            self.published,
            self.missing,
            self.unreferenced
        );
        if self.pages_unassessed != 0 {
            text.push_str(&format!(
                "; {} pages not assessed",
                self.pages_unassessed
            ));
        }
        if self.pages_truncated != 0 {
            text.push_str(&format!(
                "; {} pages with truncated omission lists",
                self.pages_truncated
            ));
        }
        text
    }
}

pub(crate) fn omission_records(
    diagnostics: &shadowdriver::RenderDiagnostics,
    sort_query: bool,
    strip_www: bool,
) -> (Vec<BodyOmissionRecord>, i64, bool) {
    let records = diagnostics
        .body_omissions
        .iter()
        .map(|omission| BodyOmissionRecord {
            url: omission.url.clone(),
            asset_key: collected_cache_key(&omission.url, sort_query, strip_www)
                .unwrap_or_default(),
            resource_type: omission.resource_type.clone(),
            reason: omission.reason.as_str().to_string(),
            detail: omission.detail.clone(),
        })
        .collect();
    (
        records,
        diagnostics.total_body_omission_count as i64,
        diagnostics.body_omissions_truncated,
    )
}

pub(crate) fn assess_omission(row: OmittedBodyRow) -> AssessedOmission {
    let outcome = match row.asset_status.as_deref() {
        None => OmissionOutcome::Unreferenced,
        Some("done") => OmissionOutcome::Published,
        Some(_) => OmissionOutcome::Missing,
    };
    AssessedOmission { row, outcome }
}

pub(crate) fn summarize(omitted: &OmittedBodies) -> RequiredResourcesSummary {
    let assessed: Vec<AssessedOmission> = omitted
        .rows
        .iter()
        .cloned()
        .map(assess_omission)
        .collect();
    let mut summary = RequiredResourcesSummary {
        conclusion: RequiredResourcesConclusion::Complete,
        pages_assessed: omitted.pages_assessed,
        pages_unassessed: (omitted.pages_visited - omitted.pages_assessed).max(0),
        pages_truncated: omitted.pages_truncated,
        omitted: assessed.len() as i64,
        published: 0,
        missing: 0,
        unreferenced: 0,
        missing_samples: Vec::new(),
    };
    for item in assessed {
        match item.outcome {
            OmissionOutcome::Published => summary.published += 1,
            OmissionOutcome::Missing => {
                summary.missing += 1;
                if !summary.missing_samples.contains(&item.row.url)
                    && summary.missing_samples.len() < MAX_SAMPLES
                {
                    summary.missing_samples.push(item.row.url);
                }
            }
            OmissionOutcome::Unreferenced => summary.unreferenced += 1,
        }
    }
    if summary.missing > 0 {
        summary.conclusion = RequiredResourcesConclusion::Incomplete;
    } else if summary.published > 0 {
        summary.conclusion = RequiredResourcesConclusion::Recovered;
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(url: &str, status: Option<&str>) -> OmittedBodyRow {
        OmittedBodyRow {
            page_key: "page".into(),
            url: url.into(),
            resource_type: "Image".into(),
            reason: "backlog".into(),
            detail: String::new(),
            asset_status: status.map(str::to_string),
        }
    }

    fn omitted(rows: Vec<OmittedBodyRow>, assessed: i64, visited: i64) -> OmittedBodies {
        OmittedBodies {
            rows,
            pages_assessed: assessed,
            pages_visited: visited,
            pages_truncated: 0,
        }
    }

    #[test]
    fn summarize_distinguishes_complete_recovered_and_incomplete() {
        let complete = summarize(&omitted(
            vec![row("https://ex.com/a.png", None)],
            1,
            1,
        ));
        assert_eq!(complete.conclusion, RequiredResourcesConclusion::Complete);
        assert_eq!(complete.unreferenced, 1);
        assert_eq!(
            complete.describe(),
            "complete — 1 omitted browser bodies: 0 published, 0 missing, 1 unreferenced"
        );

        let recovered = summarize(&omitted(
            vec![row("https://ex.com/a.png", Some("done"))],
            1,
            1,
        ));
        assert_eq!(recovered.conclusion, RequiredResourcesConclusion::Recovered);
        assert_eq!(recovered.published, 1);

        let missing = summarize(&omitted(
            vec![
                row("https://ex.com/a.png", Some("failed")),
                row("https://ex.com/b.png", Some("failed")),
                row("https://ex.com/c.png", Some("failed")),
                row("https://ex.com/d.png", Some("failed")),
                row("https://ex.com/e.png", Some("failed")),
                row("https://ex.com/f.png", Some("failed")),
            ],
            1,
            2,
        ));
        assert_eq!(missing.conclusion, RequiredResourcesConclusion::Incomplete);
        assert_eq!(missing.missing, 6);
        assert_eq!(missing.missing_samples.len(), 5);
        assert_eq!(missing.pages_unassessed, 1);
        assert!(missing.describe().contains("1 pages not assessed"));
    }

    #[test]
    fn summary_line_reports_truncated_omission_lists() {
        let omitted = OmittedBodies {
            rows: vec![row("https://ex.com/a.css", Some("done"))],
            pages_assessed: 2,
            pages_visited: 5,
            pages_truncated: 1,
        };
        let summary = summarize(&omitted);
        assert_eq!(summary.pages_unassessed, 3);
        assert_eq!(
            summary.describe(),
            "recovered — 1 omitted browser bodies: 1 published, 0 missing, 0 unreferenced; 3 pages not assessed; 1 pages with truncated omission lists"
        );
    }
}
