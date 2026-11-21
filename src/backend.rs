use std::ffi::OsStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserBackend {
    Bctl,
    Native,
}

pub(crate) fn select_backend(
    selected: Option<BrowserBackend>,
    binary: Option<&std::path::Path>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn selection_respects_explicit_backend_and_binary() {
        assert_eq!(select_backend(None, None, None), BrowserBackend::Bctl);
        assert_eq!(select_backend(None, Some(Path::new("/chromium")), None), BrowserBackend::Native);
        assert_eq!(select_backend(None, None, Some(OsStr::new("/chromium"))), BrowserBackend::Native);
        assert_eq!(select_backend(None, None, Some(OsStr::new(""))), BrowserBackend::Bctl);
        assert_eq!(select_backend(Some(BrowserBackend::Bctl), Some(Path::new("/chromium")), None), BrowserBackend::Bctl);
        assert_eq!(select_backend(Some(BrowserBackend::Native), None, None), BrowserBackend::Native);
    }
}

pub(crate) fn host_file_url(url: &str) -> bool {
    url.to_ascii_lowercase().starts_with("file:")
}

pub(crate) struct BctlSession {
    name: String,
}

impl BctlSession {
    pub(crate) fn start(headless: bool) -> Result<(Self, String), String> {
        let name = format!("shadowdriver-{}-{:016x}", std::process::id(), fastrand::u64(..));
        let session = Self { name };
        session.command(&["up", &session.name, "--profile", &session.name,
            if headless { "--headless" } else { "--headed" },
            "--allow-private", "127.0.0.1/32", "--json"])?;
        let output = session.command(&["cdp-url", &session.name, "--json"])?;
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

    fn command(&self, args: &[&str]) -> Result<String, String> {
        let output = std::process::Command::new("bctl").args(args).output()
            .map_err(|error| format!("cannot run bctl: {error}; run make setup"))?;
        if !output.status.success() {
            let detail = if output.stderr.is_empty() { &output.stdout } else { &output.stderr };
            return Err(format!("bctl {} failed: {}", args[0], String::from_utf8_lossy(detail)));
        }
        String::from_utf8(output.stdout).map_err(|error| format!("bctl output is not UTF-8: {error}"))
    }
}

impl Drop for BctlSession {
    fn drop(&mut self) {
        match self.command(&["down", &self.name, "--json"]) {
            Ok(_) => if let Err(error) = self.command(&["rm", &self.name, "--json"]) {
                tracing::error!(%error, "failed to remove bctl session");
            },
            Err(error) => tracing::error!(%error, "failed to stop bctl session"),
        }
    }
}

#[cfg(test)]
mod option_tests {
    use crate::{ChromiumSessionOptions, CrawlerSession, NativeCompatibilityMode};
    use std::path::PathBuf;

    #[test]
    fn host_file_urls_are_detected() {
        assert!(super::host_file_url("FILE:///host/path"));
        assert!(!super::host_file_url("https://example.com/"));
    }

    #[test]
    fn bctl_rejects_native_options_before_start() {
        let mut cases = Vec::new();
        let mut binary = ChromiumSessionOptions::bctl();
        binary.binary = PathBuf::from("/host/chromium");
        cases.push(binary);
        let mut profile = ChromiumSessionOptions::bctl();
        profile.profile_dir = PathBuf::from("/host/profile");
        cases.push(profile);
        let mut extensions = ChromiumSessionOptions::bctl();
        extensions.extensions.push(PathBuf::from("/host/extension"));
        cases.push(extensions);
        let mut sandbox = ChromiumSessionOptions::bctl();
        sandbox.no_sandbox = true;
        cases.push(sandbox);
        let mut compatibility = ChromiumSessionOptions::bctl();
        compatibility.native_compatibility = NativeCompatibilityMode::Enabled;
        cases.push(compatibility);
        for options in cases {
            let error = match async_io::block_on(CrawlerSession::ensure_chromium(options)) {
                Ok(_) => panic!("native option was accepted"),
                Err(error) => error,
            };
            assert!(error.to_string().contains("SHADOWDRIVER_CHROMIUM_BINARY"));
        }
    }
}
