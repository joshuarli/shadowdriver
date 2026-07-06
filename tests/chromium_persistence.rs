use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use shadowdriver::{ChromiumSessionOptions, CrawlerSession, DEFAULT_CHROMIUM_BINARY};

#[test]
#[ignore = "requires local Chromium"]
fn persistent_chromium_close_preserves_reconnect_metadata() -> Result<(), Box<dyn std::error::Error>>
{
    futures::executor::block_on(async {
        let profile_dir = temp_profile_dir("shadowdriver-chromium-persistence");
        std::fs::create_dir_all(&profile_dir)?;

        let mut opts = ChromiumSessionOptions::new(
            PathBuf::from(DEFAULT_CHROMIUM_BINARY),
            profile_dir.clone(),
        );
        opts.persistent = true;

        let session = CrawlerSession::ensure_chromium(opts.clone()).await?;
        let devtools_port = profile_dir.join("devtools-port");
        let browser_pid = profile_dir.join("browser-pid");
        assert!(devtools_port.exists());
        assert!(browser_pid.exists());

        session.close(false).await;

        assert!(devtools_port.exists());
        assert!(browser_pid.exists());

        let session = CrawlerSession::ensure_chromium(opts).await?;
        session.close(true).await;
        Ok(())
    })
}

fn temp_profile_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
}
