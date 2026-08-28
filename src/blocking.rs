use std::time::Duration;

use futures_lite::future::block_on;

use crate::crawler::{CrawlerError, CrawlerSession, CrawlerTab, TabOptions};
use crate::ublock::UblockError;
use crate::{BrowserError, ChromiumSessionOptions, Pool, RenderResult};
use miniserde::json;

pub use crate::crawler::{BlockPattern, CrawlerEventHandlerGuard, SegmentCapture};

impl Pool {
    pub fn new_blocking(opts: crate::BrowserOptions) -> Result<Self, BrowserError> {
        block_on(Pool::new(opts))
    }

    pub fn render_blocking(&self, url: &str) -> Result<RenderResult, BrowserError> {
        block_on(self.render(url))
    }

    pub fn provenance_blocking(&self) -> Result<crate::BrowserSessionProvenance, BrowserError> {
        block_on(self.provenance())
    }

    pub fn terminate_blocking(&self) {
        block_on(self.terminate())
    }
}

impl CrawlerSession {
    pub fn ensure_chromium_blocking(opts: ChromiumSessionOptions) -> Result<Self, CrawlerError> {
        block_on(CrawlerSession::ensure_chromium(opts))
    }

    pub fn new_tab_blocking(&self, opts: TabOptions) -> Result<CrawlerTab, CrawlerError> {
        block_on(self.new_tab(opts))
    }

    pub fn command_blocking(
        &self,
        method: &str,
        params: json::Value,
    ) -> Result<json::Value, CrawlerError> {
        block_on(self.command(method, params))
    }

    pub fn close_blocking(&self, terminate_browser: bool) {
        block_on(self.close(terminate_browser))
    }

    pub fn profile_dir_blocking(&self) -> &std::path::Path {
        self.profile_dir()
    }

    pub fn provenance_blocking(&self) -> Result<crate::BrowserSessionProvenance, CrawlerError> {
        block_on(self.provenance())
    }
}

impl CrawlerTab {
    pub fn navigate_blocking(
        &self,
        url: &str,
        wait: &str,
        timeout: Duration,
    ) -> Result<(), CrawlerError> {
        block_on(self.navigate(url, wait, timeout))
    }

    pub fn evaluate_blocking(&self, expression: &str) -> Result<json::Value, CrawlerError> {
        block_on(self.evaluate(expression))
    }

    pub fn command_blocking(
        &self,
        method: &str,
        params: json::Value,
    ) -> Result<json::Value, CrawlerError> {
        block_on(self.command(method, params))
    }

    pub fn close_blocking(&self) -> Result<(), CrawlerError> {
        block_on(self.close())
    }
}

pub fn ensure_ublock_origin_blocking() -> Result<std::path::PathBuf, UblockError> {
    block_on(crate::ublock::ensure_ublock_origin())
}

pub fn kill_all_managed_browsers_blocking() {
    crate::process::kill_all_managed_browsers();
}

pub fn force_lazy_load_js_blocking() -> &'static str {
    crate::force_lazy_load_js()
}

pub fn pre_capture_fixups_js_blocking() -> &'static str {
    crate::pre_capture_fixups_js()
}
