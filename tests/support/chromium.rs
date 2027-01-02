use std::path::PathBuf;
use std::process::Child;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use shadowdriver::{
    BrowserCommonOptions, BrowserIdentityMode, BrowserOptions, ChromiumBackendOptions,
    ChromiumStartupEnvironment, ChromiumStartupOptions, Pool, VisualStabilityMode,
    default_chromium_binary,
};

static BROWSER_TEST_LOCK: Mutex<()> = Mutex::new(());

pub fn browser_test_lock() -> MutexGuard<'static, ()> {
    BROWSER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn temp_profile_dir(prefix: &str) -> PathBuf {
    let root = super::configure_rust_test_cache().join("profiles");
    std::fs::create_dir_all(&root).expect("create Rust test profiles directory");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    root.join(format!("{prefix}-{}-{nanos}", std::process::id()))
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
    startup_environment_with_identity_mode(
        profile_root,
        extensions,
        ublock,
        http_only,
        BrowserIdentityMode::Emulated,
    )
    .await
}

pub async fn startup_environment_with_identity_mode(
    profile_root: PathBuf,
    extensions: Vec<PathBuf>,
    ublock: bool,
    http_only: bool,
    identity_mode: BrowserIdentityMode,
) -> Result<ChromiumStartupEnvironment, String> {
    let mut options = ChromiumStartupOptions::new(profile_root);
    options.binary = default_chromium_binary();
    options.http_only = http_only;
    options.identity_mode = identity_mode;
    options.ublock = ublock;
    options.extensions = extensions;
    options.headless = std::env::var_os("SHADOWDRIVER_HEADFUL")
        .or_else(|| std::env::var_os("SHADOWDRIVER_UBLOCK_HEADFUL"))
        .is_none();
    shadowdriver::chromium_startup_environment(options).await
}

pub async fn render_pool(
    profile_root: PathBuf,
    settle: std::time::Duration,
    scroll: bool,
    visual_stability: VisualStabilityMode,
) -> Result<Pool, shadowdriver::BrowserError> {
    let environment =
        startup_environment_with_http_only(profile_root.clone(), Vec::new(), false, true)
            .await
            .map_err(|message| shadowdriver::BrowserError::Backend {
                backend: "chromium",
                message,
            })?;
    Pool::new(BrowserOptions {
        common: BrowserCommonOptions {
            instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
            native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
            identity_mode: shadowdriver::BrowserIdentityMode::Emulated,
            headless: true,
            workers: 4,
            settle,
            render_timeout: std::time::Duration::from_secs(30),
            scroll,
            locale: "en-US".to_string(),
            timezone_id: "America/Los_Angeles".to_string(),
            load_deferred_before_frames: true,
            document_start_hooks: Vec::new(),
            pre_capture_hooks: Vec::new(),
            http_only: true,
            collect_assets: true,
            body_concurrency_per_tab: 2,
            ignored_target_url_prefixes: Vec::new(),
            tab_jitter: std::time::Duration::ZERO,
            visual_stability,
            visual_stability_tolerance_bytes: 0,
        },
        backend: ChromiumBackendOptions {
            backend: Some(shadowdriver::BrowserBackend::Native),
            binary: environment.binary.clone(),
            profile_dir: environment.profile_dir.clone(),
            control_url: None,
            fresh_browser: true,
            extensions: environment.extensions.clone(),
            stealth: false,
            debug_trace_dir: None,
            user_agent: "shadowdriver-coverage/1.0".to_owned(),
            startup_environment: Some(environment),
        },
    })
    .await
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
        // Helium can deadlock in a fork while it starts, so launch a second
        // time, as the library does for the browsers it manages.
        let mut attempts = 2;
        loop {
            attempts -= 1;
            let browser = Self {
                environment: environment.clone(),
                child: Some(environment.spawn()?),
            };
            let started = environment
                .wait_for_devtools(std::time::Duration::from_secs(15))
                .await;
            match started {
                Ok(_) => return Ok(browser),
                Err(error) if attempts == 0 => return Err(error),
                Err(error) => eprintln!("relaunching Chromium: {error}"),
            }
        }
    }
}

impl Drop for ManagedChromium {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            shadowdriver::process::kill_process_group(child.id());
        }
    }
}
