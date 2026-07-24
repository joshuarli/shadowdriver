use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use miniserde::json::{Object, Value};
use shadowdriver::{ChromiumSessionOptions, CrawlerSession, TabOptions};

mod support;
use support::chromium::{ManagedChromium, browser_test_lock, temp_profile_dir};

#[test]
#[ignore = "requires Chromium and public internet access"]
fn ublock_origin_loads_and_affects_adblock_tester() -> Result<(), Box<dyn std::error::Error>> {
    let _browser_lock = browser_test_lock();
    async_io::block_on(async {
        let baseline_browser = ManagedChromium::launch(
            temp_profile_dir("shadowdriver-ublock-baseline"),
            Vec::new(),
            false,
        )
        .await?;
        let mut baseline_opts = options_for(&baseline_browser);
        baseline_opts.persistent = false;
        let baseline_session = CrawlerSession::ensure_chromium(baseline_opts).await?;
        let baseline_text = adblock_tester_text(&baseline_session).await?;
        let baseline_score = adblock_tester_score(&baseline_text)?;
        eprintln!("adblock-tester without uBlock: {baseline_score}/100");
        baseline_session.close(true).await;
        drop(baseline_browser);

        let browser = ManagedChromium::launch(
            temp_profile_dir("shadowdriver-ublock-smoke"),
            Vec::new(),
            true,
        )
        .await?;
        let mut opts = options_for(&browser);
        opts.persistent = true;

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

fn options_for(browser: &ManagedChromium) -> ChromiumSessionOptions {
    let mut options = ChromiumSessionOptions::new(
        browser.environment.binary.clone(),
        browser.environment.profile_dir.clone(),
    );
    options.control_url = Some(browser.environment.control_url());
    options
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

fn obj(pairs: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert((*key).to_owned(), value.clone());
    }
    Value::Object(object)
}
