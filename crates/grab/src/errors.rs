use crate::asset::download::{DownloadError, NetworkErrorKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    AssetHttp,
    AssetNetwork,
    AssetTooLarge,
    AssetTooSmall,
    AssetWrite,
    BrowserInfrastructure,
    Finalization,
    HostBanned,
    OutOfScope,
    PageNotFound,
    PageRender,
    PageUnreachable,
    PageRewrite,
    PageWrite,
    RateLimited,
    RobotsDenied,
    Timeout,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::AssetHttp => "asset-http",
            ErrorKind::AssetNetwork => "asset-network",
            ErrorKind::AssetTooLarge => "asset-too-large",
            ErrorKind::AssetTooSmall => "asset-too-small",
            ErrorKind::AssetWrite => "asset-write",
            ErrorKind::BrowserInfrastructure => "browser-infrastructure",
            ErrorKind::Finalization => "finalization",
            ErrorKind::HostBanned => "host-banned",
            ErrorKind::OutOfScope => "out-of-scope",
            ErrorKind::PageNotFound => "page-not-found",
            ErrorKind::PageRender => "page-render",
            ErrorKind::PageUnreachable => "page-unreachable",
            ErrorKind::PageRewrite => "page-rewrite",
            ErrorKind::PageWrite => "page-write",
            ErrorKind::RateLimited => "rate-limited",
            ErrorKind::RobotsDenied => "robots-denied",
            ErrorKind::Timeout => "timeout",
        }
    }

    pub fn from_download_error(error: &DownloadError) -> Self {
        match error {
            DownloadError::Http(_) => ErrorKind::AssetHttp,
            DownloadError::TooLarge => ErrorKind::AssetTooLarge,
            DownloadError::TooSmall => ErrorKind::AssetTooSmall,
            DownloadError::Network {
                kind: NetworkErrorKind::Write,
                ..
            } => ErrorKind::AssetWrite,
            DownloadError::Network { .. } => ErrorKind::AssetNetwork,
            DownloadError::Timeout => ErrorKind::Timeout,
            DownloadError::HostBanned => ErrorKind::HostBanned,
        }
    }
}

impl std::fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct CrawlError {
    pub kind: ErrorKind,
    pub reason: String,
    pub http_status: Option<u16>,
}

impl CrawlError {
    pub fn new(kind: ErrorKind, reason: impl Into<String>) -> Self {
        CrawlError {
            kind,
            reason: reason.into(),
            http_status: None,
        }
    }

    pub fn with_status(kind: ErrorKind, reason: impl Into<String>, http_status: u16) -> Self {
        CrawlError {
            kind,
            reason: reason.into(),
            http_status: Some(http_status),
        }
    }

    pub fn from_download_error(error: &DownloadError) -> Self {
        let status = match error {
            DownloadError::Http(status) => Some(status.code),
            _ => None,
        };
        CrawlError {
            kind: ErrorKind::from_download_error(error),
            reason: error.to_string(),
            http_status: status,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kind_strings_are_stable_wire_values() {
        let kinds = [
            (ErrorKind::AssetHttp, "asset-http"),
            (ErrorKind::AssetNetwork, "asset-network"),
            (ErrorKind::AssetTooLarge, "asset-too-large"),
            (ErrorKind::AssetTooSmall, "asset-too-small"),
            (ErrorKind::AssetWrite, "asset-write"),
            (ErrorKind::BrowserInfrastructure, "browser-infrastructure"),
            (ErrorKind::Finalization, "finalization"),
            (ErrorKind::HostBanned, "host-banned"),
            (ErrorKind::OutOfScope, "out-of-scope"),
            (ErrorKind::PageNotFound, "page-not-found"),
            (ErrorKind::PageRender, "page-render"),
            (ErrorKind::PageUnreachable, "page-unreachable"),
            (ErrorKind::PageRewrite, "page-rewrite"),
            (ErrorKind::PageWrite, "page-write"),
            (ErrorKind::RateLimited, "rate-limited"),
            (ErrorKind::RobotsDenied, "robots-denied"),
            (ErrorKind::Timeout, "timeout"),
        ];
        assert_eq!(kinds.len(), 17);
        for (kind, expected) in kinds {
            assert_eq!(kind.as_str(), expected);
            assert_eq!(kind.to_string(), expected);
        }
    }

    #[test]
    fn test_crawl_error_carries_optional_status() {
        let plain = CrawlError::new(ErrorKind::PageRender, "no body");
        assert_eq!(plain.kind, ErrorKind::PageRender);
        assert_eq!(plain.reason, "no body");
        assert_eq!(plain.http_status, None);

        let with_status = CrawlError::with_status(ErrorKind::AssetHttp, "404", 404);
        assert_eq!(with_status.http_status, Some(404));
    }
}
