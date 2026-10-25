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
            for marker in ["browser-pid", "devtools-port"] {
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
#[ignore = "requires the staged native compatibility candidate"]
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
            let session = CrawlerSession::ensure_chromium(options.clone()).await?;
            session.close(false).await;
            drop(session);
            let same = CrawlerSession::ensure_chromium(options.clone()).await?;
            assert!(same.provenance().await?.launch_policy_verified);
            same.close(false).await;
            drop(same);
            options.native_compatibility =
                if initial == shadowdriver::NativeCompatibilityMode::Disabled {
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
            if initial == shadowdriver::NativeCompatibilityMode::Disabled {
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
