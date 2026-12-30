use shadowdriver::{ChromiumSessionOptions, CrawlerSession};

mod support;
use support::chromium::{browser_test_lock, startup_environment, temp_profile_dir};

struct PersistentProfile(std::path::PathBuf);

impl Drop for PersistentProfile {
    fn drop(&mut self) {
        shadowdriver::process::terminate_profile_processes(&self.0);
    }
}

#[test]
#[ignore = "requires local Chromium"]
fn persistent_chromium_close_preserves_reconnect_metadata() -> Result<(), Box<dyn std::error::Error>>
{
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let environment = startup_environment(
            temp_profile_dir("shadowdriver-chromium-persistence"),
            Vec::new(),
            false,
        )
        .await?;
        let _cleanup = PersistentProfile(environment.profile_dir.clone());

        let mut opts =
            ChromiumSessionOptions::new(environment.binary, environment.profile_dir.clone());
        opts.persistent = true;

        let session = CrawlerSession::ensure_chromium(opts.clone()).await?;
        let devtools_port = environment.profile_dir.join("devtools-port");
        let browser_pid = environment.profile_dir.join("browser-pid");
        let port = std::fs::read_to_string(&devtools_port)?;
        let pid = std::fs::read_to_string(&browser_pid)?;
        let process = rustix::process::Pid::from_raw(pid.parse()?).expect("valid browser PID");
        assert!(rustix::process::test_kill_process(process).is_ok());

        session.close(false).await;
        drop(session);

        assert_eq!(std::fs::read_to_string(&devtools_port)?, port);
        assert_eq!(std::fs::read_to_string(&browser_pid)?, pid);
        assert!(rustix::process::test_kill_process(process).is_ok());

        let session = CrawlerSession::ensure_chromium(opts).await?;
        assert_eq!(std::fs::read_to_string(&devtools_port)?, port);
        assert_eq!(std::fs::read_to_string(&browser_pid)?, pid);
        assert!(rustix::process::test_kill_process(process).is_ok());

        session.close(true).await;
        assert_eq!(
            rustix::process::test_kill_process(process),
            Err(rustix::io::Errno::SRCH),
        );
        assert!(!browser_pid.exists());
        assert!(!devtools_port.exists());
        Ok(())
    })
}

#[test]
#[ignore = "requires the staged Chromium executable"]
fn persistent_identity_policy_mismatch_is_rejected() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let binary = std::path::PathBuf::from(std::env::var("SHADOWDRIVER_CHROMIUM_BINARY")?);
        for initial in [
            shadowdriver::BrowserIdentityMode::Emulated,
            shadowdriver::BrowserIdentityMode::BrowserNative,
        ] {
            let profile = temp_profile_dir("shadowdriver-policy-reuse");
            let _cleanup = PersistentProfile(profile.clone());
            let mut options = ChromiumSessionOptions::new(binary.clone(), profile.clone());
            options.identity_mode = initial;
            let session = CrawlerSession::ensure_chromium(options.clone()).await?;
            session.close(false).await;
            drop(session);
            let pid = std::fs::read_to_string(profile.join("browser-pid"))?;
            let same = CrawlerSession::ensure_chromium(options.clone()).await?;
            assert_eq!(std::fs::read_to_string(profile.join("browser-pid"))?, pid);
            same.close(false).await;
            drop(same);
            for marker in ["browser-pid", "devtools-port", "browser-identity"] {
                let path = profile.join(marker);
                let contents = std::fs::read(&path)?;
                std::fs::remove_file(&path)?;
                let missing = CrawlerSession::ensure_chromium(options.clone()).await;
                std::fs::write(&path, &contents)?;
                assert!(
                    missing.is_err(),
                    "missing managed metadata was trusted: {marker}"
                );
                std::fs::write(&path, b"999999999")?;
                let stale = CrawlerSession::ensure_chromium(options.clone()).await;
                std::fs::write(&path, &contents)?;
                assert!(
                    stale.is_err(),
                    "stale managed metadata was trusted: {marker}"
                );
                assert!(shadowdriver::process::browser_pid_alive(&profile));
            }
            let path = profile.join("browser-identity");
            let record = std::fs::read_to_string(&path)?;
            let (owner, mode) = record.split_once(' ').ok_or("missing identity mode")?;
            assert_eq!(owner, pid);
            std::fs::write(&path, format!("{} {mode}", std::process::id()))?;
            let wrong_owner = CrawlerSession::ensure_chromium(options.clone()).await;
            std::fs::write(&path, record)?;
            assert!(wrong_owner.is_err(), "identity from another PID was trusted");
            options.identity_mode = if initial == shadowdriver::BrowserIdentityMode::Emulated {
                shadowdriver::BrowserIdentityMode::BrowserNative
            } else {
                shadowdriver::BrowserIdentityMode::Emulated
            };
            let mismatch = CrawlerSession::ensure_chromium(options.clone()).await;
            assert!(
                mismatch.is_err(),
                "a warm browser was reused with a different launch identity"
            );
            assert!(shadowdriver::process::browser_pid_alive(&profile));
            let port = std::fs::read_to_string(profile.join("devtools-port"))?;
            options.control_url = Some(format!("http://127.0.0.1:{}", port.trim()));
            let external = CrawlerSession::ensure_chromium(options).await?;
            assert!(!external.provenance().await?.launch_policy_verified);
            external.close(false).await;
            assert!(shadowdriver::process::browser_pid_alive(&profile));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires local Chromium"]
fn attached_pool_fails_instead_of_replacing_a_dead_browser()
-> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let root = temp_profile_dir("shadowdriver-attached-dead");
        let environment = startup_environment(root, Vec::new(), false).await?;
        let profile = environment.profile_dir.clone();
        let _cleanup = PersistentProfile(profile.clone());
        let mut child = environment.spawn()?;
        environment
            .wait_for_devtools(std::time::Duration::from_secs(15))
            .await?;
        let control_url = environment.control_url();
        let pid = child.id();
        let port = std::fs::read_to_string(profile.join("devtools-port"))?;

        let pool = shadowdriver::Pool::new(shadowdriver::BrowserOptions {
            common: shadowdriver::BrowserCommonOptions {
                instrumentation: shadowdriver::BrowserInstrumentation::InstrumentedCapture,
                native_compatibility: shadowdriver::NativeCompatibilityMode::Disabled,
                identity_mode: shadowdriver::BrowserIdentityMode::Emulated,
                headless: true,
                workers: 1,
                settle: std::time::Duration::from_millis(50),
                render_timeout: std::time::Duration::from_secs(5),
                scroll: false,
                locale: "en-US".to_string(),
                timezone_id: "America/Los_Angeles".to_string(),
                load_deferred_before_frames: false,
                document_start_hooks: Vec::new(),
                pre_capture_hooks: Vec::new(),
                http_only: true,
                collect_assets: false,
                body_concurrency_per_tab: 1,
                ignored_target_url_prefixes: Vec::new(),
                tab_jitter: std::time::Duration::ZERO,
                visual_stability: shadowdriver::VisualStabilityMode::LayoutOnly,
                visual_stability_tolerance_bytes: 0,
            },
            backend: shadowdriver::ChromiumBackendOptions {
                backend: Some(shadowdriver::BrowserBackend::Native),
                binary: environment.binary.clone(),
                profile_dir: profile.clone(),
                control_url: Some(control_url.clone()),
                fresh_browser: true,
                extensions: Vec::new(),
                stealth: false,
                debug_trace_dir: None,
                user_agent: "shadowdriver-attached-dead/1.0".to_owned(),
                startup_environment: Some(environment.clone()),
            },
        })
        .await?;

        shadowdriver::process::kill_process_group(pid);
        child.wait()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !shadowdriver::process::profile_process_commands(&profile).is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "attached Chromium did not exit"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));

        let error = pool
            .provenance()
            .await
            .expect_err("an attached pool must not replace its dead browser");
        match error {
            shadowdriver::BrowserError::BrowserCrashed { message, .. } => {
                assert!(
                    message.contains(&control_url),
                    "the error must name the dead attached browser and its control URL: {message}"
                );
            }
            other => panic!("expected BrowserCrashed, got {other:?}"),
        }
        assert!(
            shadowdriver::process::profile_process_commands(&profile).is_empty(),
            "a replacement Chromium was launched: {:?}",
            shadowdriver::process::profile_process_commands(&profile)
        );
        assert_eq!(
            std::fs::read_to_string(profile.join("browser-pid"))?,
            pid.to_string()
        );
        assert_eq!(
            std::fs::read_to_string(profile.join("devtools-port"))?,
            port
        );
        pool.terminate().await;
        Ok(())
    })
}

#[test]
#[ignore = "requires local Chromium with the native compatibility overlay on macOS"]
fn persistent_native_compatibility_policy_mismatch_is_rejected()
-> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let binary = std::path::PathBuf::from(std::env::var("SHADOWDRIVER_CHROMIUM_BINARY")?);
        for initial in [
            shadowdriver::NativeCompatibilityMode::Disabled,
            shadowdriver::NativeCompatibilityMode::Enabled,
        ] {
            let profile = temp_profile_dir("shadowdriver-native-policy-reuse");
            let _cleanup = PersistentProfile(profile.clone());
            let mut options = ChromiumSessionOptions::new(binary.clone(), profile.clone());
            options.identity_mode = shadowdriver::BrowserIdentityMode::BrowserNative;
            options.native_compatibility = initial;
            if !cfg!(target_os = "macos") && initial == shadowdriver::NativeCompatibilityMode::Enabled {
                match CrawlerSession::ensure_chromium(options.clone()).await {
                    Err(shadowdriver::CrawlerError::Backend(error)) => {
                        assert_eq!(error.kind, shadowdriver::BackendErrorKind::Startup);
                        assert_eq!(error.message, "native compatibility requires macOS BrowserNative identity");
                    }
                    Err(error) => return Err(error.into()),
                    Ok(_) => return Err("unsupported native compatibility launched a browser".into()),
                }
                assert!(!profile.try_exists()?);
                options.native_compatibility = shadowdriver::NativeCompatibilityMode::Disabled;
            }
            let launched = options.native_compatibility;
            let session = CrawlerSession::ensure_chromium(options.clone()).await?;
            session.close(false).await;
            drop(session);
            let same = CrawlerSession::ensure_chromium(options.clone()).await?;
            assert!(same.provenance().await?.launch_policy_verified);
            same.close(false).await;
            drop(same);
            options.native_compatibility =
                if launched == shadowdriver::NativeCompatibilityMode::Disabled {
                    shadowdriver::NativeCompatibilityMode::Enabled
                } else {
                    shadowdriver::NativeCompatibilityMode::Disabled
                };
            assert!(
                CrawlerSession::ensure_chromium(options.clone())
                    .await
                    .is_err()
            );
            assert!(shadowdriver::process::browser_pid_alive(&profile));
            let port = std::fs::read_to_string(profile.join("devtools-port"))?;
            options.control_url = Some(format!("http://127.0.0.1:{}", port.trim()));
            let external = CrawlerSession::ensure_chromium(options).await;
            if launched == shadowdriver::NativeCompatibilityMode::Disabled {
                assert!(
                    external.is_err(),
                    "an ignored native compatibility request was accepted"
                );
            } else {
                let external = external?;
                assert!(!external.provenance().await?.launch_policy_verified);
                external.close(false).await;
            }
            assert!(shadowdriver::process::browser_pid_alive(&profile));
        }
        Ok(())
    })
}
