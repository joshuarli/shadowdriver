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
