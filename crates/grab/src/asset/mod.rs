pub mod css;
pub mod download;
pub mod html;
pub mod webp;

use std::sync::Arc;
use url::Url;

use crate::urlx;

/// RefSink is a callback that maps a normalized URL to its local filesystem path.
/// The cloner provides one closure that enqueues pages or assets as a side effect.
pub type RefSink = Arc<dyn Fn(Url, urlx::Kind) -> String + Send + Sync>;
