use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use miniserde::json::{Object, Value};
use shadowdriver::{ChromiumSessionOptions, CrawlerSession, DEFAULT_CHROMIUM_BINARY, TabOptions};

#[test]
#[ignore = "requires SHADOWDRIVER_UBLOCK_DIR and public internet access"]
fn ublock_origin_loads_and_affects_adblock_tester() -> Result<(), Box<dyn std::error::Error>> {
    futures::executor::block_on(async {
        let ublock_dir = std::env::var_os("SHADOWDRIVER_UBLOCK_DIR")
            .map(PathBuf::from)
            .ok_or("set SHADOWDRIVER_UBLOCK_DIR to an unpacked uBlock Origin Chromium directory")?;
        if !ublock_dir.join("manifest.json").exists() {
            return Err(format!("{} does not contain manifest.json", ublock_dir.display()).into());
        }

        let baseline_profile_dir = temp_profile_dir("shadowdriver-ublock-baseline");
        std::fs::create_dir_all(&baseline_profile_dir)?;
        let mut baseline_opts = ChromiumSessionOptions::new(
            PathBuf::from(DEFAULT_CHROMIUM_BINARY),
            baseline_profile_dir,
        );
        baseline_opts.persistent = false;
        baseline_opts.headless = std::env::var_os("SHADOWDRIVER_UBLOCK_HEADFUL").is_none();
        let baseline_session = CrawlerSession::ensure_chromium(baseline_opts).await?;
        let baseline_text = adblock_tester_text(&baseline_session).await?;
        let baseline_score = adblock_tester_score(&baseline_text)?;
        eprintln!("adblock-tester without uBlock: {baseline_score}/100");
        baseline_session.close(true).await;

        let profile_dir = temp_profile_dir("shadowdriver-ublock-smoke");
        std::fs::create_dir_all(&profile_dir)?;

        let mut opts = ChromiumSessionOptions::new(
            PathBuf::from(DEFAULT_CHROMIUM_BINARY),
            profile_dir.clone(),
        );
        opts.persistent = true;
        opts.extensions = vec![ublock_dir.canonicalize()?];
        opts.headless = std::env::var_os("SHADOWDRIVER_UBLOCK_HEADFUL").is_none();

        let session = CrawlerSession::ensure_chromium(opts.clone()).await?;
        assert!(
            has_extension_target(&session).await?,
            "Chromium did not expose a chrome-extension:// target for uBlock"
        );
        wait_for_extension_warmup();

        let first_score_text = adblock_tester_text(&session).await?;
        let first_score = adblock_tester_score(&first_score_text)?;
        eprintln!("adblock-tester with uBlock:\n{first_score_text}");
        session.close(false).await;

        let session = CrawlerSession::ensure_chromium(opts).await?;
        assert!(
            has_extension_target(&session).await?,
            "uBlock was not visible after reconnecting to the persistent profile"
        );
        wait_for_extension_warmup();
        let second_score_text =
            adblock_tester_text_after_delay(&session, Duration::from_secs(5)).await?;
        let second_score = adblock_tester_score(&second_score_text)?;
        eprintln!("adblock-tester after persistent reconnect:\n{second_score_text}");
        session.close(true).await;

        assert!(
            first_score > baseline_score,
            "uBlock did not improve adblock-tester score: baseline {baseline_score}, uBlock {first_score}"
        );
        assert!(
            second_score > baseline_score,
            "uBlock did not improve adblock-tester score after persistent reconnect: baseline {baseline_score}, reconnect {second_score}"
        );
        eprintln!("adblock-tester persistent reconnect score: {second_score}/100");
        Ok(())
    })
}

fn wait_for_extension_warmup() {
    sleep(Duration::from_secs(10));
}

async fn has_extension_target(
    session: &CrawlerSession,
) -> Result<bool, Box<dyn std::error::Error>> {
    sleep(Duration::from_secs(2));
    let targets = session.command("Target.getTargets", obj(&[])).await?;
    Ok(format!("{targets:?}").contains("chrome-extension://"))
}

async fn adblock_tester_text(
    session: &CrawlerSession,
) -> Result<String, Box<dyn std::error::Error>> {
    adblock_tester_text_after_delay(session, Duration::ZERO).await
}

async fn adblock_tester_text_after_delay(
    session: &CrawlerSession,
    delay: Duration,
) -> Result<String, Box<dyn std::error::Error>> {
    let tab = session.new_tab(TabOptions::default()).await?;
    if !delay.is_zero() {
        sleep(delay);
    }
    tab.command(
        "Network.setCacheDisabled",
        obj(&[("cacheDisabled", Value::Bool(true))]),
    )
    .await?;
    let cache_buster = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    tab.navigate(
        &format!("https://adblock-tester.com/?shadowdriver={cache_buster}"),
        "complete",
        Duration::from_secs(60),
    )
    .await?;
    sleep(Duration::from_secs(8));
    let text = tab.evaluate("document.body.innerText").await?;
    let Value::String(text) = text else {
        return Err("document.body.innerText did not evaluate to a string".into());
    };
    tab.close().await.ok();
    Ok(text)
}

fn adblock_tester_score(text: &str) -> Result<u64, Box<dyn std::error::Error>> {
    let Some(index) = text.find(" points out of 100") else {
        return Err("adblock-tester score text not found".into());
    };
    let prefix = &text[..index];
    let score = prefix
        .split_whitespace()
        .last()
        .ok_or("adblock-tester score number not found")?
        .parse()?;
    Ok(score)
}

fn temp_profile_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
}

fn obj(pairs: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert((*key).to_owned(), value.clone());
    }
    Value::Object(object)
}
