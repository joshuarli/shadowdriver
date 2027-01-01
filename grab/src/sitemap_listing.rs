//! `grab sitemap`: lists the URLs a website declares, without capturing pages.

use std::io::{self, Write};

use rustc_hash::FxHashSet;
use url::Url;

use crate::config::Config;
use crate::http::HttpClient;
use crate::json::quote;
use crate::robots::{self, Fetched, Matcher};
use crate::sitemap::{self, MAX_SITEMAP_FETCHES, SitemapDocument, SitemapUrl};
use crate::urlx;

/// Writes one JSON object per line and returns whether every declared sitemap
/// and the robots policy were read to the end.
pub(crate) async fn list(website: &str, out: &mut impl Write) -> Result<bool, String> {
    let cfg = Config::default();
    let seed = urlx::parse_seed(website, cfg.sort_query, false, false)
        .map_err(|error| format!("invalid website '{website}': {error}"))?;
    let client = HttpClient::new(cfg.timeout);
    let written = |error: io::Error| format!("write output: {error}");

    // Unlike a crawl, a listing keeps the scheme it was given.
    let candidates = robots::candidates(&seed, seed.scheme() == "http");
    let policy = robots::fetch(candidates, false, &cfg.user_agent, cfg.timeout).await?;
    writeln!(out, "{}", robots_record(&policy)).map_err(written)?;
    let (matcher, mut complete) = match policy {
        Fetched::Found { matcher, .. } => (Some(matcher), true),
        Fetched::Missing { status, .. } if status < 500 => (Some(robots::allow_all()), true),
        Fetched::Missing { .. } | Fetched::Failed { .. } => (None, false),
    };

    let mut pending = matcher.as_ref().map_or_else(Vec::new, |m| m.sitemaps.clone());
    if pending.is_empty() {
        pending = sitemap::probe_sitemaps(
            &client,
            &cfg.user_agent,
            seed.scheme(),
            seed.host_str().unwrap_or(""),
            seed.port(),
            cfg.timeout,
            false,
        )
        .await;
    }
    let mut pending: std::collections::VecDeque<(String, Option<String>)> =
        pending.into_iter().map(|url| (url, None)).collect();
    let mut seen = FxHashSet::default();
    let mut urls = 0;
    while let Some((url, parent)) = pending.pop_front() {
        if !seen.insert(url.clone()) {
            continue;
        }
        let fetched = if seen.len() > MAX_SITEMAP_FETCHES {
            Err(format!("not fetched: over the limit of {MAX_SITEMAP_FETCHES} sitemaps"))
        } else {
            sitemap::fetch_document_with_retries(&client, &cfg.user_agent, &url, cfg.timeout).await
        };
        complete &= fetched.as_ref().is_ok_and(|document| document.complete);
        writeln!(out, "{}", sitemap_record(&url, parent.as_deref(), &fetched)).map_err(written)?;
        let Ok(document) = fetched else { continue };
        urls += document.urls.len();
        for entry in &document.urls {
            writeln!(out, "{}", url_record(entry, &url, matcher.as_ref())).map_err(written)?;
        }
        pending.extend(
            document
                .children
                .into_iter()
                .map(|child| (child, Some(url.clone()))),
        );
    }
    writeln!(
        out,
        "{{\"type\":\"finished\",\"version\":1,\"complete\":{complete},\"sitemaps\":{},\"urls\":{urls}}}",
        seen.len()
    )
    .map_err(written)?;
    out.flush().map_err(written)?;
    Ok(complete)
}

fn robots_record(policy: &Fetched) -> String {
    let (url, status, error) = match policy {
        Fetched::Found { url, .. } => (url, "found", None),
        Fetched::Missing { url, status } => (url, "missing", Some(format!("HTTP {status}"))),
        Fetched::Failed { url, error } => (url, "failed", Some(error.clone())),
    };
    format!(
        "{{\"type\":\"robots\",\"url\":{},\"status\":\"{status}\",\"error\":{}}}",
        quote(url.as_str()),
        quote_option(error.as_deref())
    )
}

fn sitemap_record(
    url: &str,
    parent: Option<&str>,
    fetched: &Result<SitemapDocument, String>,
) -> String {
    let (status, urls, children, error) = match fetched {
        Ok(document) if document.complete => {
            ("read", document.urls.len(), document.children.len(), None)
        }
        Ok(document) => (
            "truncated",
            document.urls.len(),
            document.children.len(),
            Some("the XML is not well formed to its end"),
        ),
        Err(error) => ("failed", 0, 0, Some(error.as_str())),
    };
    format!(
        "{{\"type\":\"sitemap\",\"url\":{},\"parent\":{},\"status\":\"{status}\",\"urls\":{urls},\"sitemaps\":{children},\"error\":{}}}",
        quote(url),
        quote_option(parent),
        quote_option(error)
    )
}

fn url_record(entry: &SitemapUrl, sitemap: &str, matcher: Option<&Matcher>) -> String {
    let allowed = match (matcher, Url::parse(&entry.loc)) {
        (Some(matcher), Ok(url)) => robots::allowed(matcher, url.path()).to_string(),
        _ => "null".into(),
    };
    let fields = entry
        .fields
        .iter()
        .map(|(name, value)| format!("[{},{}]", quote(name), quote(value)))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"type\":\"url\",\"url\":{},\"sitemap\":{},\"robots_allowed\":{allowed},\"fields\":[{fields}]}}",
        quote(&entry.loc),
        quote(sitemap)
    )
}

fn quote_option(value: Option<&str>) -> String {
    value.map_or_else(|| "null".into(), quote)
}
