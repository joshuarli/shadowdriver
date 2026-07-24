use shadowdriver::{ChromiumSessionOptions, CrawlerSession};

mod support;
use support::chromium::{ManagedChromium, browser_test_lock, temp_profile_dir};

#[test]
#[ignore = "requires local Chromium"]
fn persistent_chromium_close_preserves_reconnect_metadata() -> Result<(), Box<dyn std::error::Error>>
{
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let browser = ManagedChromium::launch(
            temp_profile_dir("shadowdriver-chromium-persistence"),
            Vec::new(),
            false,
        )
        .await?;

        let mut opts = ChromiumSessionOptions::new(
            browser.environment.binary.clone(),
            browser.environment.profile_dir.clone(),
        );
        opts.control_url = Some(browser.environment.control_url());
        opts.persistent = true;

        let session = CrawlerSession::ensure_chromium(opts.clone()).await?;
        let devtools_port = browser.environment.profile_dir.join("devtools-port");
        let browser_pid = browser.environment.profile_dir.join("browser-pid");
        assert!(devtools_port.exists());
        assert!(browser_pid.exists());

        session.close(false).await;

        assert!(devtools_port.exists());
        assert!(browser_pid.exists());

        let session = CrawlerSession::ensure_chromium(opts).await?;
        session.close(true).await;
        assert!(browser_pid.exists());
        Ok(())
    })
}
