use std::path::PathBuf;
use std::process::Child;
use std::time::{SystemTime, UNIX_EPOCH};

use shadowdriver::{ChromiumStartupEnvironment, ChromiumStartupOptions, DEFAULT_CHROMIUM_BINARY};

pub fn temp_profile_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
}

pub async fn startup_environment(
    profile_root: PathBuf,
    extensions: Vec<PathBuf>,
    ublock: bool,
) -> Result<ChromiumStartupEnvironment, String> {
    startup_environment_with_http_only(profile_root, extensions, ublock, false).await
}

pub async fn startup_environment_with_http_only(
    profile_root: PathBuf,
    extensions: Vec<PathBuf>,
    ublock: bool,
    http_only: bool,
) -> Result<ChromiumStartupEnvironment, String> {
    let mut options = ChromiumStartupOptions::new(profile_root);
    options.binary = PathBuf::from(DEFAULT_CHROMIUM_BINARY);
    options.http_only = http_only;
    options.ublock = ublock;
    options.extensions = extensions;
    options.headless = std::env::var_os("SHADOWDRIVER_HEADFUL")
        .or_else(|| std::env::var_os("SHADOWDRIVER_UBLOCK_HEADFUL"))
        .is_none();
    shadowdriver::chromium_startup_environment(options).await
}

pub struct ManagedChromium {
    pub environment: ChromiumStartupEnvironment,
    child: Option<Child>,
}

impl ManagedChromium {
    pub async fn launch(
        profile_root: PathBuf,
        extensions: Vec<PathBuf>,
        ublock: bool,
    ) -> Result<Self, String> {
        let environment = startup_environment(profile_root, extensions, ublock).await?;
        let child = environment.spawn()?;
        environment
            .wait_for_devtools(std::time::Duration::from_secs(15))
            .await?;
        Ok(Self {
            environment,
            child: Some(child),
        })
    }
}

impl Drop for ManagedChromium {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            shadowdriver::process::kill_process_group(child.id());
        }
    }
}
