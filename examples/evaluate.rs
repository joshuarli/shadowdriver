use std::error::Error;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use miniserde::json;
use shadowdriver::{ChromiumSessionOptions, CrawlerSession, TabOptions};

fn main() -> Result<(), Box<dyn Error>> {
    let [_, directory, url]: [String; 3] = std::env::args().collect::<Vec<_>>()
        .try_into().map_err(|_| "usage: evaluate NEW_PROFILE_DIR URL < expression.js")?;
    let expression = io::read_to_string(io::stdin())?;
    let profile_dir = PathBuf::from(directory);
    std::fs::create_dir(&profile_dir)?;
    let session = CrawlerSession::ensure_chromium_blocking(ChromiumSessionOptions {
        profile_dir,
        persistent: false,
        stealth: false,
        ..ChromiumSessionOptions::native()
    })?;
    let result = (|| {
        let tab = session.new_tab_blocking(TabOptions {
            apply_stealth: false,
            ..TabOptions::default()
        })?;
        tab.navigate_blocking(&url, "complete", Duration::from_secs(30))?;
        tab.evaluate_blocking(&expression)
    })();
    let terminate_browser = true;
    session.close_blocking(terminate_browser);
    println!("{}", json::to_string(&result?));
    Ok(())
}
