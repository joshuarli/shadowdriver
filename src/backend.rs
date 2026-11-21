use std::ffi::OsStr;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserBackend {
    Bctl,
    Native,
}

impl BrowserBackend {
    /// Resolves an unspecified backend: native when a binary path or `SHADOWDRIVER_CHROMIUM_BINARY` is supplied, bctl otherwise.
    pub fn resolve(selected: Option<BrowserBackend>, binary: Option<&Path>) -> BrowserBackend {
        select_backend(selected, binary, environment_binary().as_deref())
    }

    pub fn parse(name: &str) -> Option<BrowserBackend> {
        match name {
            "bctl" => Some(BrowserBackend::Bctl),
            "native" => Some(BrowserBackend::Native),
            _ => None,
        }
    }
}

pub(crate) const RENDERER_PROCESS_LIMIT_ENV: &str = "SHADOWDRIVER_RENDERER_PROCESS_LIMIT";

pub(crate) fn select_backend(
    selected: Option<BrowserBackend>,
    binary: Option<&Path>,
    environment_binary: Option<&OsStr>,
) -> BrowserBackend {
    selected.unwrap_or_else(|| {
        if binary.is_some_and(|path| !path.as_os_str().is_empty())
            || environment_binary.is_some_and(|value| !value.is_empty())
        {
            BrowserBackend::Native
        } else {
            BrowserBackend::Bctl
        }
    })
}

pub(crate) fn environment_binary() -> Option<std::ffi::OsString> {
    std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY").filter(|value| !value.is_empty())
}

pub(crate) fn renderer_process_limit_set() -> bool {
    std::env::var_os(RENDERER_PROCESS_LIMIT_ENV).is_some_and(|value| !value.is_empty())
}

pub(crate) fn host_file_url(url: &str) -> bool {
    url.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
}

pub(crate) const FILE_URL_ERROR: &str = "bctl cannot access host file URLs; set SHADOWDRIVER_CHROMIUM_BINARY or select the native backend";

/// Names every host-only option that was requested, or `None` when bctl can serve the request.
pub(crate) fn unsupported_options(requested: &[(&str, bool)]) -> Option<String> {
    let names: Vec<&str> = requested
        .iter()
        .filter_map(|(name, set)| set.then_some(*name))
        .collect();
    if names.is_empty() {
        return None;
    }
    Some(format!(
        "bctl cannot use {}; set SHADOWDRIVER_CHROMIUM_BINARY or select the native backend",
        names.join(", ")
    ))
}

pub(crate) struct BctlSession {
    name: String,
}

impl BctlSession {
    pub(crate) fn start(headless: bool) -> Result<(Self, String), String> {
        let name = format!("shadowdriver-{}-{:016x}", std::process::id(), fastrand::u64(..));
        let session = Self { name };
        session.run(&[
            "up",
            &session.name,
            "--profile",
            &session.name,
            if headless { "--headless" } else { "--headed" },
            "--allow-private",
            "127.0.0.1/32",
            "--json",
        ])?;
        let output = session.run(&["cdp-url", &session.name, "--json"])?;
        let value = miniserde::json::from_str::<miniserde::json::Value>(&output)
            .map_err(|_| "bctl cdp-url returned invalid JSON".to_string())?;
        let url = match value {
            miniserde::json::Value::Object(fields) => match fields.get("url") {
                Some(miniserde::json::Value::String(url)) if !url.is_empty() => url.clone(),
                _ => return Err("bctl cdp-url did not return a URL".into()),
            },
            _ => return Err("bctl cdp-url returned invalid JSON".into()),
        };
        Ok((session, url))
    }

    fn run(&self, args: &[&str]) -> Result<String, String> {
        let output = std::process::Command::new("bctl")
            .args(args)
            .output()
            .map_err(|error| format!("cannot run bctl: {error}; run make setup, or set SHADOWDRIVER_CHROMIUM_BINARY to use native Chromium"))?;
        if !output.status.success() {
            let detail = if output.stderr.is_empty() { &output.stdout } else { &output.stderr };
            return Err(format!("bctl {} failed: {}", args[0], String::from_utf8_lossy(detail)));
        }
        String::from_utf8(output.stdout).map_err(|error| format!("bctl output is not UTF-8: {error}"))
    }
}

impl Drop for BctlSession {
    fn drop(&mut self) {
        match self.run(&["down", &self.name, "--json"]) {
            Ok(_) => {
                if let Err(error) = self.run(&["rm", &self.name, "--json"]) {
                    tracing::error!(%error, "failed to remove bctl session");
                }
            }
            Err(error) => tracing::error!(%error, "failed to stop bctl session"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChromiumSessionOptions, CrawlerSession, NativeCompatibilityMode};
    use std::path::PathBuf;

    #[test]
    fn selection_respects_explicit_backend_and_binary() {
        assert_eq!(select_backend(None, None, None), BrowserBackend::Bctl);
        assert_eq!(select_backend(None, Some(Path::new("/chromium")), None), BrowserBackend::Native);
        assert_eq!(select_backend(None, None, Some(OsStr::new("/chromium"))), BrowserBackend::Native);
        assert_eq!(select_backend(None, None, Some(OsStr::new(""))), BrowserBackend::Bctl);
        assert_eq!(select_backend(Some(BrowserBackend::Bctl), Some(Path::new("/chromium")), None), BrowserBackend::Bctl);
        assert_eq!(select_backend(Some(BrowserBackend::Native), None, None), BrowserBackend::Native);
    }

    #[test]
    fn host_file_urls_are_detected() {
        assert!(host_file_url("FILE:///host/path"));
        assert!(!host_file_url("https://example.com/"));
        assert!(!host_file_url("fil"));
    }

    #[test]
    fn unsupported_options_name_each_requested_option() {
        assert_eq!(unsupported_options(&[("a", false), ("b", false)]), None);
        let message = unsupported_options(&[("a", true), ("b", false), ("c", true)]).unwrap();
        assert!(message.contains("a, c") && message.contains("SHADOWDRIVER_CHROMIUM_BINARY"));
    }

    #[test]
    fn crawler_session_rejects_host_options_on_bctl_before_start() {
        let mut cases: Vec<(&str, ChromiumSessionOptions)> = Vec::new();
        let mut binary = ChromiumSessionOptions::bctl();
        binary.binary = PathBuf::from("/host/chromium");
        cases.push(("a host binary", binary));
        let mut profile = ChromiumSessionOptions::bctl();
        profile.profile_dir = PathBuf::from("/host/profile");
        cases.push(("a host profile directory", profile));
        let mut extensions = ChromiumSessionOptions::bctl();
        extensions.extensions.push(PathBuf::from("/host/extension"));
        cases.push(("host extensions", extensions));
        let mut sandbox = ChromiumSessionOptions::bctl();
        sandbox.no_sandbox = true;
        cases.push(("no_sandbox", sandbox));
        let mut compatibility = ChromiumSessionOptions::bctl();
        compatibility.native_compatibility = NativeCompatibilityMode::Enabled;
        cases.push(("native_compatibility", compatibility));
        for (name, options) in cases {
            let error = match async_io::block_on(CrawlerSession::ensure_chromium(options)) {
                Ok(_) => panic!("{name} was accepted on bctl"),
                Err(error) => error.to_string(),
            };
            assert!(error.contains(name), "{error}");
            assert!(error.contains("SHADOWDRIVER_CHROMIUM_BINARY"), "{error}");
        }
    }
}
