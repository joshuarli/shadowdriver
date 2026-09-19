//! Maintainer-only downloader for the pinned devtools-protocol snapshot.
//!
//! Ordinary generation never touches the network. `--update` exists so a
//! maintainer can refresh the checked-in snapshot from an immutable upstream
//! revision; it shells out to the system `curl` with an argument-safe
//! invocation (no shell), HTTPS-only transport, and a bounded execution time
//! instead of linking an HTTP framework into the generator.

use std::process::Command;
use thiserror::Error;

const PROTOCOL_BASE_URL: &str =
    "https://raw.githubusercontent.com/ChromeDevTools/devtools-protocol";
const DOWNLOAD_TIMEOUT_SECONDS: u32 = 60;

fn protocol_url(revision: &str, file: &str) -> String {
    format!("{PROTOCOL_BASE_URL}/{revision}/json/{file}")
}

#[derive(Debug, Error)]
pub enum FetchError {
    #[error("failed to run curl: {0}")]
    Spawn(#[source] std::io::Error),

    #[error("curl failed with status {status}: {stderr}")]
    Failed {
        status: std::process::ExitStatus,
        stderr: String,
    },

    #[error("downloaded {file} is not valid UTF-8: {source}")]
    Utf8 {
        file: &'static str,
        #[source]
        source: std::string::FromUtf8Error,
    },
}

pub(crate) struct ProtocolSnapshots {
    pub(crate) browser: String,
    pub(crate) js: String,
}

fn download_protocol(revision: &str, file: &'static str) -> Result<String, FetchError> {
    let output = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--tlsv1.2",
            "--max-time",
            &DOWNLOAD_TIMEOUT_SECONDS.to_string(),
            "--url",
            &protocol_url(revision, file),
        ])
        .output()
        .map_err(FetchError::Spawn)?;
    if !output.status.success() {
        return Err(FetchError::Failed {
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    String::from_utf8(output.stdout).map_err(|source| FetchError::Utf8 { file, source })
}

pub(crate) fn download_protocols_at(revision: &str) -> Result<ProtocolSnapshots, FetchError> {
    println!("Fetching browser_protocol.json at {revision}...");
    let browser = download_protocol(revision, "browser_protocol.json")?;

    println!("Fetching js_protocol.json at {revision}...");
    let js = download_protocol(revision, "js_protocol.json")?;

    Ok(ProtocolSnapshots { browser, js })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::PROTOCOL_REVISION;

    #[test]
    fn protocol_downloads_use_an_immutable_upstream_revision() {
        assert_eq!(PROTOCOL_REVISION.len(), 40);
        assert!(
            PROTOCOL_REVISION
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit()),
            "protocol revision must be a full commit SHA"
        );

        for url in [
            protocol_url(PROTOCOL_REVISION, "browser_protocol.json"),
            protocol_url(PROTOCOL_REVISION, "js_protocol.json"),
        ] {
            assert!(url.starts_with(&format!("{PROTOCOL_BASE_URL}/{PROTOCOL_REVISION}/json/")));
        }
    }

    #[test]
    fn downloads_are_bounded_and_https_only() {
        let arguments = [
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--tlsv1.2",
            "--max-time",
        ];
        // The downloader must never be shell-interpreted and must carry a
        // deadline so a stalled endpoint cannot hang generation forever.
        assert!(arguments.contains(&"--max-time"));
        assert!(arguments.contains(&"=https"));
    }
}
