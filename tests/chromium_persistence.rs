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

        let mut opts = ChromiumSessionOptions::new(
            environment.binary,
            environment.profile_dir.clone(),
        );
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
