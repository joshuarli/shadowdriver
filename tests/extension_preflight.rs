use std::fs;
use std::path::PathBuf;

use shadowdriver::{ChromiumSessionOptions, CrawlerSession};

mod support;
use support::chromium::{ManagedChromium, browser_test_lock, temp_profile_dir};

#[test]
#[ignore = "requires Chromium"]
fn startup_rejects_a_browser_without_requested_extensions() -> Result<(), Box<dyn std::error::Error>>
{
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let browser = ManagedChromium::launch(
            temp_profile_dir("shadowdriver-extension-preflight"),
            Vec::new(),
            false,
        )
        .await?;
        let extension_dir = temp_profile_dir("shadowdriver-extension-fixture");
        fs::create_dir_all(&extension_dir)?;
        fs::write(
            extension_dir.join("manifest.json"),
            r#"{"manifest_version":3,"name":"Preflight fixture","version":"1.0","background":{"service_worker":"background.js"}}"#,
        )?;
        fs::write(
            extension_dir.join("background.js"),
            "self.postMessage('ready');",
        )?;

        let mut options = ChromiumSessionOptions::new(
            browser.environment.binary.clone(),
            browser.environment.profile_dir.clone(),
        );
        options.control_url = Some(browser.environment.control_url());
        options.extensions = vec![PathBuf::from(&extension_dir)];
        let error = match CrawlerSession::ensure_chromium(options).await {
            Ok(_) => panic!("startup must reject a browser with no active extension target"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("no active chrome-extension target appeared")
        );

        fs::remove_dir_all(extension_dir).ok();
        drop(browser);
        Ok(())
    })
}
