// Sitemap XML fetching and parsing.

use std::time::Duration;

use http_body_util::BodyExt;
use hyper::{Method, Request};
use quick_xml::Reader;
use quick_xml::events::Event;
use url::Url;

use crate::config::SITEMAP_FETCH_CHUNK;
use crate::http::{HttpClient, RequestBody};
use crate::runtime;
use crate::urlx;

pub const COMMON_SITEMAP_PATHS: &[&str] = &[
    "/sitemap.xml",
    "/sitemap_index.xml",
    "/sitemap-index.xml",
    "/wp-sitemap.xml",
    "/sitemap.php",
    "/sitemap.txt",
    "/sitemap.xml.gz",
];

const SITEMAP_FETCH_ATTEMPTS: usize = 3;

#[derive(Debug, Clone)]
pub struct SitemapEntry {
    pub url: Url,
    pub sitemap: String,
}

/// Probe common sitemap paths against a scheme+host.
/// All paths are probed concurrently so one slow/non-responding path
/// doesn't delay the others.
pub async fn probe_sitemaps(
    client: &HttpClient,
    ua: &str,
    scheme: &str,
    host: &str,
    port: Option<u16>,
    timeout: Duration,
    strip_www: bool,
) -> Vec<String> {
    let mut candidates = Vec::new();
    for probe_host in sitemap_hosts(host, strip_www) {
        let authority = match port {
            Some(port) if probe_host.contains(':') => format!("[{probe_host}]:{port}"),
            Some(port) => format!("{probe_host}:{port}"),
            None => probe_host,
        };
        for path in COMMON_SITEMAP_PATHS {
            candidates.push(format!("{scheme}://{authority}{path}"));
        }
    }
    let candidate_count = candidates.len();
    let started = std::time::Instant::now();
    let futures: Vec<_> = candidates
        .into_iter()
        .map(|url| {
            let client = client.clone();
            let ua = ua.to_owned();
            async move {
                if is_valid_sitemap(&client, &ua, &url, timeout).await {
                    Some(url)
                } else {
                    None
                }
            }
        })
        .collect();
    let found: Vec<String> = shadowdriver::rt::join_all(futures)
        .await
        .into_iter()
        .flatten()
        .collect();
    tracing::info!(
        "sitemap: probed {} candidate URLs in {:.3}s ({} valid)",
        candidate_count,
        started.elapsed().as_secs_f64(),
        found.len(),
    );
    for url in &found {
        tracing::info!("sitemap: valid: {url}");
    }
    found
}

async fn is_valid_sitemap(client: &HttpClient, ua: &str, url: &str, timeout: Duration) -> bool {
    let req = match Request::builder()
        .method(Method::HEAD)
        .uri(url)
        .header("User-Agent", ua)
        .body(RequestBody::new())
    {
        Ok(req) => req,
        Err(_) => return false,
    };
    let status = runtime::time::timeout(timeout, client.request(req))
        .await
        .ok()
        .and_then(Result::ok)
        .map(|resp| resp.status());
    match status {
        Some(status) if status.is_success() => true,
        Some(status) if status.as_u16() == 405 || status.as_u16() == 501 => {
            fetch_sitemap(client, ua, url, timeout).await.is_some()
        }
        _ => false,
    }
}

fn sitemap_hosts(host: &str, strip_www: bool) -> Vec<String> {
    let mut hosts = vec![host.to_string()];
    if !strip_www {
        return hosts;
    }
    let labels: Vec<_> = host.split('.').collect();
    if labels.len() == 2 {
        hosts.push(format!("www.{host}"));
    } else if labels.len() == 3 && labels[0].eq_ignore_ascii_case("www") {
        hosts.push(labels[1..].join("."));
    }
    hosts.sort_unstable();
    hosts.dedup();
    hosts
}

async fn fetch_sitemap_with_retries(
    client: &HttpClient,
    ua: &str,
    url: &str,
    timeout: Duration,
) -> Option<(Vec<String>, Vec<String>)> {
    for attempt in 0..SITEMAP_FETCH_ATTEMPTS {
        let started = std::time::Instant::now();
        if let Some(result) = fetch_sitemap(client, ua, url, timeout).await {
            return Some(result);
        }
        if attempt + 1 < SITEMAP_FETCH_ATTEMPTS {
            let retry_delay = Duration::from_millis(200 * (attempt as u64 + 1));
            tracing::warn!(
                sitemap = %url,
                attempt = attempt + 1,
                elapsed = format_args!("{:.3}s", started.elapsed().as_secs_f64()),
                retry_delay = format_args!("{:.3}s", retry_delay.as_secs_f64()),
                "sitemap fetch failed; retrying"
            );
            runtime::time::sleep(retry_delay).await;
        } else {
            tracing::warn!(
                sitemap = %url,
                attempt = attempt + 1,
                elapsed = format_args!("{:.3}s", started.elapsed().as_secs_f64()),
                "sitemap fetch failed; no retries remaining"
            );
        }
    }
    None
}

/// fetch_sitemap downloads and parses one sitemap, returning page locations
/// and child sitemap URLs. Each HTTP request is bounded by `timeout`.
pub async fn fetch_sitemap(
    client: &HttpClient,
    ua: &str,
    url: &str,
    timeout: Duration,
) -> Option<(Vec<String>, Vec<String>)> {
    let req = Request::builder()
        .uri(url)
        .header("User-Agent", ua)
        .body(RequestBody::new())
        .ok()?;

    let resp = runtime::time::timeout(timeout, client.request(req))
        .await
        .ok()?
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }

    let body = runtime::time::timeout(timeout, resp.into_body().collect())
        .await
        .ok()?
        .ok()?
        .to_bytes();
    let text = std::str::from_utf8(&body).ok()?;
    parse_sitemap_xml(text)
}

pub fn parse_sitemap_xml(text: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut locs = Vec::new();
    let mut children = Vec::new();
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);

    let mut buf = Vec::new();
    let mut in_url = false;
    let mut in_sitemap = false;
    let mut in_loc = false;
    let mut loc_text = String::new();
    let mut current_loc: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.local_name();
                if name.as_ref() == b"url" {
                    in_url = true;
                    current_loc = None;
                } else if name.as_ref() == b"sitemap" {
                    in_sitemap = true;
                    current_loc = None;
                } else if name.as_ref() == b"loc" && (in_url || in_sitemap) {
                    in_loc = true;
                    loc_text.clear();
                }
            }
            Ok(Event::End(e)) => {
                let name = e.local_name();
                if name.as_ref() == b"loc" && in_loc {
                    in_loc = false;
                    if let Ok(loc) = quick_xml::escape::unescape(&loc_text) {
                        let loc = loc.trim();
                        if !loc.is_empty() {
                            current_loc = Some(loc.to_string());
                        }
                    }
                } else if name.as_ref() == b"url" {
                    if let Some(loc) = current_loc.take() {
                        locs.push(loc);
                    }
                    in_url = false;
                    current_loc = None;
                } else if name.as_ref() == b"sitemap" {
                    if let Some(loc) = current_loc.take() {
                        children.push(loc);
                    }
                    in_sitemap = false;
                    current_loc = None;
                }
            }
            Ok(Event::Empty(e)) => {
                // Self-closing element, ignore for now.
                _ = e;
            }
            Ok(Event::Text(e)) if in_loc => {
                if let Ok(txt) = e.decode() {
                    loc_text.push_str(&txt);
                }
            }
            Ok(Event::GeneralRef(e)) if in_loc => {
                if let Ok(reference) = e.decode() {
                    loc_text.push('&');
                    loc_text.push_str(&reference);
                    loc_text.push(';');
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    if locs.is_empty() && children.is_empty() {
        return None;
    }

    Some((locs, children))
}

/// Walk sitemap seeds (following index files one level deep) and return all
/// discovered page locations. Sitemaps at each level are fetched concurrently
/// in chunks so one slow host doesn't delay others.
pub async fn collect_sitemaps(
    client: &HttpClient,
    ua: &str,
    seeds: &[String],
    timeout: Duration,
    sort_query: bool,
    strip_www: bool,
) -> Vec<String> {
    collect_sitemaps_with_sources(client, ua, seeds, timeout, sort_query, strip_www)
        .await
        .into_iter()
        .map(|(url, _)| url)
        .collect()
}

async fn collect_sitemaps_with_sources(
    client: &HttpClient,
    ua: &str,
    seeds: &[String],
    timeout: Duration,
    sort_query: bool,
    strip_www: bool,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = rustc_hash::FxHashSet::default();
    let mut current: Vec<String> = seeds
        .iter()
        .map(|s| canonical_sitemap_url(s, sort_query, strip_www))
        .collect();
    let mut total = 0;

    while !current.is_empty() && total < 100 {
        current.retain(|sm| seen.insert(sm.clone()));
        if current.is_empty() {
            break;
        }

        let level_count = current.len();
        let mut next = Vec::new();
        let level_started = std::time::Instant::now();
        for chunk in current.chunks(SITEMAP_FETCH_CHUNK) {
            let results = shadowdriver::rt::join_all(chunk.iter().map(|sm| {
                let client = client.clone();
                let ua = ua.to_owned();
                let sm = sm.clone();
                async move { fetch_sitemap_with_retries(&client, &ua, &sm, timeout).await }
            }))
            .await;
            for (sm, result) in chunk.iter().zip(results) {
                total += 1;
                if let Some((locs, children)) = result {
                    out.extend(locs.into_iter().map(|loc| (loc, sm.clone())));
                    for c in children {
                        if !seen.contains(&c) {
                            next.push(canonical_sitemap_url(&c, sort_query, strip_www));
                        }
                    }
                }
            }
        }
        tracing::info!(
            "sitemap: fetched {} files in {:.3}s; found {} page URLs and {} child sitemaps",
            level_count,
            level_started.elapsed().as_secs_f64(),
            out.len(),
            next.len(),
        );
        current = next;
    }

    out
}

/// Walk sitemaps and call `enqueue` for each discovered page URL as it's
/// found, rather than collecting everything before returning. This lets
/// workers start on sitemap URLs while deeper sitemap levels are still
/// being fetched.
pub async fn stream_sitemaps(
    client: &HttpClient,
    ua: &str,
    seed: &Url,
    robots_sitemaps: &[String],
    timeout: Duration,
    subdomains: &urlx::Subdomains,
    enqueue: &(dyn Fn(Url) + Sync),
) {
    let scheme = seed.scheme();
    let host = seed.host_str().unwrap_or("");

    let mut seeds: Vec<String> = robots_sitemaps.to_vec();
    seeds.extend(probe_sitemaps(client, ua, scheme, host, seed.port(), timeout, true).await);

    let scope = urlx::ScopeConfig {
        subdomains: subdomains.clone(),
        scope_prefix: String::new(),
        exclude_paths: vec![],
    };

    let filter = |raw: String| -> Option<Url> {
        let u = Url::parse(&raw).ok()?;
        if urlx::in_scope(seed, &u, &scope) && urlx::likely_page(&u) {
            Some(u)
        } else {
            None
        }
    };

    let mut seen = rustc_hash::FxHashSet::default();
    let mut current: Vec<String> = seeds;
    let mut total = 0;

    while !current.is_empty() && total < 100 {
        current.retain(|sm| seen.insert(sm.clone()));
        if current.is_empty() {
            break;
        }

        let mut next = Vec::new();
        for chunk in current.chunks(SITEMAP_FETCH_CHUNK) {
            let results = shadowdriver::rt::join_all(chunk.iter().map(|sm| {
                let client = client.clone();
                let ua = ua.to_owned();
                let sm = sm.clone();
                async move { fetch_sitemap_with_retries(&client, &ua, &sm, timeout).await }
            }))
            .await;
            for (sm, result) in chunk.iter().zip(results) {
                total += 1;
                if let Some((locs, children)) = result {
                    for raw in locs {
                        if let Some(u) = filter(raw) {
                            enqueue(u);
                        }
                    }
                    for c in children {
                        if !seen.contains(&c) {
                            next.push(c);
                        }
                    }
                } else {
                    tracing::debug!(sitemap = %sm, "sitemap fetch failed or empty");
                }
            }
        }
        current = next;
    }
}

/// Enqueue URLs discovered from sitemaps into the crawl.
#[allow(clippy::too_many_arguments)]
pub async fn seed_from_sitemaps(
    client: &HttpClient,
    ua: &str,
    seed: &Url,
    robots_sitemaps: &[String],
    timeout: Duration,
    subdomains: &urlx::Subdomains,
    sort_query: bool,
    strip_www: bool,
) -> Vec<SitemapEntry> {
    let scheme = seed.scheme();
    let host = seed.host_str().unwrap_or("");

    let mut seeds: Vec<String> = robots_sitemaps
        .iter()
        .map(|s| canonical_sitemap_url(s, sort_query, strip_www))
        .collect();
    seeds.extend(probe_sitemaps(client, ua, scheme, host, seed.port(), timeout, strip_www).await);

    let raw_urls =
        collect_sitemaps_with_sources(client, ua, &seeds, timeout, sort_query, strip_www).await;

    let scope = urlx::ScopeConfig {
        subdomains: subdomains.clone(),
        scope_prefix: String::new(),
        exclude_paths: vec![],
    };

    raw_urls
        .into_iter()
        .filter_map(|(raw, sitemap)| {
            let u = Url::parse(&raw).ok()?;
            if urlx::in_scope(seed, &u, &scope) && urlx::likely_page(&u) {
                Some(SitemapEntry { url: u, sitemap })
            } else {
                None
            }
        })
        .collect()
}

fn canonical_sitemap_url(raw: &str, sort_query: bool, strip_www: bool) -> String {
    Url::parse(raw)
        .map(|u| urlx::canonicalize(u, sort_query, strip_www).to_string())
        .unwrap_or_else(|_| raw.to_string())
}

#[cfg(test)]
mod tests {
    use super::sitemap_hosts;

    // Real XML from islandblacksmith.ca WordPress sitemaps (single-line).
    const WP_SITEMAP_INDEX: &str = r#"<?xml version="1.0" encoding="UTF-8"?><?xml-stylesheet type="text/xsl" href="https://islandblacksmith.ca/wp-sitemap-index.xsl" ?><sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-post-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-page-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-product-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-category-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-post_tag-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-post_format-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_cat-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_tag-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_shipping_class-1.xml</loc></sitemap></sitemapindex>"#;

    // First few entries of the /wp-sitemap-posts-page-1.xml child sitemap.
    const WP_PAGES_SITEMAP: &str = r#"<?xml version="1.0" encoding="UTF-8"?><?xml-stylesheet type="text/xsl" href="https://islandblacksmith.ca/wp-sitemap.xsl" ?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://islandblacksmith.ca/bio/</loc><lastmod>2024-12-15T16:28:20-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/news/</loc><lastmod>2015-01-28T19:18:06-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/about/</loc><lastmod>2024-12-15T16:06:44-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/forge/</loc><lastmod>2023-07-11T19:44:18-07:00</lastmod></url><url><loc>https://islandblacksmith.ca/shop/</loc><lastmod>2020-12-22T19:38:00-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/cart/</loc><lastmod>2023-01-07T17:23:53-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/checkout/</loc><lastmod>2024-12-08T19:13:59-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/my-account/</loc><lastmod>2015-11-11T12:08:26-08:00</lastmod></url></urlset>"#;

    /// Parse using the same function as fetch_sitemap.
    fn parse_xml(xml: &str) -> (Vec<String>, Vec<String>) {
        super::parse_sitemap_xml(xml).unwrap_or_default()
    }

    #[test]
    fn test_parse_sitemap_index() {
        let (locs, children) = parse_xml(WP_SITEMAP_INDEX);
        assert!(locs.is_empty(), "sitemap index has no <url> entries");
        assert_eq!(children.len(), 9, "9 child sitemaps");
    }

    #[test]
    fn test_parse_sitemap_index_preserves_ampersand_query_parameters() {
        let xml = r#"<sitemapindex>
            <sitemap><loc>https://example.com/sitemap_products_1.xml?from=1&amp;to=2</loc></sitemap>
        </sitemapindex>"#;
        let (_, children) = parse_xml(xml);
        assert_eq!(
            children,
            vec!["https://example.com/sitemap_products_1.xml?from=1&to=2"]
        );
    }

    #[test]
    fn test_parse_sitemap_pages() {
        let (locs, children) = parse_xml(WP_PAGES_SITEMAP);
        assert!(children.is_empty(), "child sitemap has no nested sitemaps");
        assert_eq!(locs.len(), 8, "8 page URLs");
        assert!(locs.contains(&"https://islandblacksmith.ca/cart/".to_string()));
        assert!(locs.contains(&"https://islandblacksmith.ca/checkout/".to_string()));
        assert!(locs.contains(&"https://islandblacksmith.ca/shop/".to_string()));
    }

    #[test]
    fn test_sitemap_hosts_include_www_equivalent() {
        assert_eq!(
            sitemap_hosts("example.com", true),
            vec!["example.com", "www.example.com"]
        );
        assert_eq!(
            sitemap_hosts("www.example.com", true),
            vec!["example.com", "www.example.com"]
        );
        assert_eq!(sitemap_hosts("example.com", false), vec!["example.com"]);
    }
}
