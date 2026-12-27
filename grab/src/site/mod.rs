//! Statically compiled site and platform policy contracts.
//!
//! This module deliberately describes policy only.  Crawl engines remain the
//! owners of browser, scheduler, filesystem, and persistence operations.

pub mod overrides;
pub mod platform;
pub mod policy;
pub mod registry;
