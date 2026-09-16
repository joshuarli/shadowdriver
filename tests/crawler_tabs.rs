use std::time::Duration;

use miniserde::json::Value;
use shadowdriver::{ChromiumSessionOptions, CrawlerSession, TabOptions};

mod support;
use support::chromium::{ManagedChromium, browser_test_lock, temp_profile_dir};

#[test]
#[ignore = "requires Chromium"]
fn newly_created_blank_tabs_are_independent() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let browser = ManagedChromium::launch(
            temp_profile_dir("shadowdriver-crawler-tabs"),
            Vec::new(),
            false,
        )
        .await?;
        let mut options = ChromiumSessionOptions::new(
            browser.environment.binary.clone(),
            browser.environment.profile_dir.clone(),
        );
        options.control_url = Some(browser.environment.control_url());
        let session = CrawlerSession::ensure_chromium(options).await?;

        let startup = session.new_tab(TabOptions::default()).await?;
        let second = session.new_tab(TabOptions::default()).await?;
        let third = session.new_tab(TabOptions::default()).await?;
        second
            .navigate(
                "about:blank#second",
                "none",
                Duration::from_secs(5),
            )
            .await?;
        third
            .navigate(
                "about:blank#third",
                "none",
                Duration::from_secs(5),
            )
            .await?;

        let Value::String(second_url) = second.evaluate("location.href").await? else {
            return Err("second tab location.href was not a string".into());
        };
        let Value::String(third_url) = third.evaluate("location.href").await? else {
            return Err("third tab location.href was not a string".into());
        };
        assert_eq!(second_url, "about:blank#second");
        assert_eq!(third_url, "about:blank#third");

        startup.close().await?;
        second.close().await?;
        third.close().await?;
        session.close(true).await;
        Ok(())
    })
}
