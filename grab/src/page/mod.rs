//! Generic rendered-page decisions.
//!
//! This module owns interpretation of a rendered document. The crawl
//! scheduler decides retries and queue actions from these typed decisions;
//! classifiers themselves have no queue, browser, filesystem, or database
//! access.

pub mod classify;
