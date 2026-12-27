//! Machine-readable crawl events for `--events PATH`.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::Mutex;

use crate::json::quote;

pub const OUTCOME_SUCCEEDED: &str = "succeeded";
pub const OUTCOME_FAILED: &str = "failed";
pub const OUTCOME_CANCELLED: &str = "cancelled";
pub const OUTCOME_INTERRUPTED: &str = "interrupted";

pub const INTERACTION_LOGIN: &str = "login";
pub const INTERACTION_CHALLENGE: &str = "challenge";

pub struct EventWriter {
    handle: Mutex<BufWriter<File>>,
}

impl EventWriter {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::create(path)?;
        Ok(Self {
            handle: Mutex::new(BufWriter::new(file)),
        })
    }

    pub fn close(&self) -> io::Result<()> {
        let mut handle = self.handle.lock().unwrap();
        handle.flush()
    }

    fn emit(&self, line: &str) -> io::Result<()> {
        let mut handle = self.handle.lock().unwrap();
        handle.write_all(line.as_bytes())?;
        handle.write_all(b"\n")?;
        handle.flush()
    }

    pub fn started(&self, urls: &[String], out: &Path) -> io::Result<()> {
        let urls = urls
            .iter()
            .map(|url| quote(url))
            .collect::<Vec<_>>()
            .join(",");
        self.emit(&format!(
            "{{\"type\":\"started\",\"version\":1,\"urls\":[{urls}],\"out\":{}}}",
            quote(&out.to_string_lossy())
        ))
    }

    pub fn progress(
        &self,
        pages_done: i64,
        pages_queued: usize,
        assets_done: i64,
        browser_failures: i64,
        rate_limit_waits: i64,
    ) -> io::Result<()> {
        self.emit(&format!(
            "{{\"type\":\"progress\",\"pages_done\":{pages_done},\"pages_queued\":{pages_queued},\"assets_done\":{assets_done},\"browser_failures\":{browser_failures},\"rate_limit_waits\":{rate_limit_waits}}}"
        ))
    }

    pub fn needs_interaction(&self, reason: &str, url: &str) -> io::Result<()> {
        self.emit(&format!(
            "{{\"type\":\"needs_interaction\",\"reason\":{},\"url\":{}}}",
            quote(reason),
            quote(url)
        ))
    }

    pub fn resumed(&self) -> io::Result<()> {
        self.emit("{\"type\":\"resumed\"}")
    }

    pub fn finished(&self, outcome: &str, detail: &str) -> io::Result<()> {
        self.emit(&format!(
            "{{\"type\":\"finished\",\"outcome\":{},\"detail\":{}}}",
            quote(outcome),
            quote(detail)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_parses_the_events_and_control_paths() {
        use crate::{ParseEnvironment, ParseResult, parse_config_from_with_env};
        use std::path::PathBuf;

        let parsed = parse_config_from_with_env(
            [
                "--events",
                "/tmp/grab-events.jsonl",
                "--control",
                "/tmp/grab-control",
                "https://example.com",
            ],
            ParseEnvironment {
                grab_home: None,
                home: Some(PathBuf::from("/tmp/grab-home")),
            },
        )
        .unwrap();
        let ParseResult::Run { browser, .. } = parsed else {
            panic!("expected run");
        };
        assert_eq!(browser.events, Some(PathBuf::from("/tmp/grab-events.jsonl")));
        assert_eq!(browser.control, Some(PathBuf::from("/tmp/grab-control")));
    }

    #[test]
    fn test_event_writer_emits_the_documented_jsonl_schema() {
        let path = std::env::temp_dir().join(format!(
            "grab-events-{}-{}.jsonl",
            std::process::id(),
            fastrand::u64(..)
        ));
        let writer = EventWriter::open(&path).unwrap();
        writer.started(&["https://example.com/".into()], Path::new("/tmp/mirrors")).unwrap();
        writer.progress(2, 3, 4, 5, 1).unwrap();
        writer.needs_interaction("challenge", "https://example.com/login").unwrap();
        writer.resumed().unwrap();
        writer.finished("succeeded", "crawl completed").unwrap();
        writer.close().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            vec![
                "{\"type\":\"started\",\"version\":1,\"urls\":[\"https://example.com/\"],\"out\":\"/tmp/mirrors\"}",
                "{\"type\":\"progress\",\"pages_done\":2,\"pages_queued\":3,\"assets_done\":4,\"browser_failures\":5,\"rate_limit_waits\":1}",
                "{\"type\":\"needs_interaction\",\"reason\":\"challenge\",\"url\":\"https://example.com/login\"}",
                "{\"type\":\"resumed\"}",
                "{\"type\":\"finished\",\"outcome\":\"succeeded\",\"detail\":\"crawl completed\"}",
            ]
        );
        let _ = std::fs::remove_file(path);
    }
}
