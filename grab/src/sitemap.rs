// Sitemap XML fetching and parsing.

use std::io::Read as _;
use std::time::Duration;

use http_body_util::{BodyExt, Limited};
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
pub const MAX_SITEMAP_FETCHES: usize = 100;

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
    let candidates = sitemap_candidates(scheme, host, port, strip_www);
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

fn sitemap_candidates(scheme: &str, host: &str, port: Option<u16>, strip_www: bool) -> Vec<String> {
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
    candidates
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
    fetch_document_with_retries(client, ua, url, timeout)
        .await
        .ok()
        .map(SitemapDocument::into_locations)
}

pub async fn fetch_document_with_retries(
    client: &HttpClient,
    ua: &str,
    url: &str,
    timeout: Duration,
) -> Result<SitemapDocument, String> {
    let mut last_error = String::new();
    for attempt in 0..SITEMAP_FETCH_ATTEMPTS {
        let started = std::time::Instant::now();
        match fetch_document(client, ua, url, timeout).await {
            Ok(document) => return Ok(document),
            Err(error) => last_error = error,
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
    Err(last_error)
}

/// The sitemap protocol's limit for one document.
const MAX_SITEMAP_BODY_BYTES: usize = 50 * 1024 * 1024;

/// One `<url>` entry. `fields` holds the text of every other leaf element in
/// document order, named as written, such as `lastmod` or `video:title`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitemapUrl {
    pub loc: String,
    pub fields: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SitemapDocument {
    pub urls: Vec<SitemapUrl>,
    pub children: Vec<String>,
    /// The document was well formed to its end.
    pub complete: bool,
}

impl SitemapDocument {
    fn into_locations(self) -> (Vec<String>, Vec<String>) {
        (
            self.urls.into_iter().map(|url| url.loc).collect(),
            self.children,
        )
    }
}

/// fetch_sitemap downloads and parses one sitemap, returning page locations
/// and child sitemap URLs. Each HTTP request is bounded by `timeout`.
pub async fn fetch_sitemap(
    client: &HttpClient,
    ua: &str,
    url: &str,
    timeout: Duration,
) -> Option<(Vec<String>, Vec<String>)> {
    fetch_document(client, ua, url, timeout)
        .await
        .ok()
        .map(SitemapDocument::into_locations)
}

async fn fetch_document(
    client: &HttpClient,
    ua: &str,
    url: &str,
    timeout: Duration,
) -> Result<SitemapDocument, String> {
    let req = Request::builder()
        .uri(url)
        .header("User-Agent", ua)
        .body(RequestBody::new())
        .map_err(|error| format!("invalid sitemap URL: {error}"))?;

    let resp = runtime::time::timeout(timeout, client.request(req))
        .await
        .map_err(|()| "request timed out".to_string())?
        .map_err(|error| format!("request failed: {error}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }

    let body = Limited::new(resp.into_body(), MAX_SITEMAP_BODY_BYTES).collect();
    let body = runtime::time::timeout(timeout, body)
        .await
        .map_err(|()| "body timed out".to_string())?
        .map_err(|error| format!("body failed: {error}"))?
        .to_bytes();
    let document = parse_sitemap(&sitemap_text(&body)?);
    if document.urls.is_empty() && document.children.is_empty() {
        return Err("no sitemap entries".into());
    }
    Ok(document)
}

/// A `.xml.gz` sitemap is a gzip file, not a content coding, so it is
/// recognized by its magic bytes. The protocol limit applies to decoded bytes.
fn sitemap_text(body: &[u8]) -> Result<String, String> {
    let decoded = if body.starts_with(&[0x1f, 0x8b]) {
        let mut decoded = Vec::new();
        flate2::read::MultiGzDecoder::new(body)
            .take(MAX_SITEMAP_BODY_BYTES as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|error| format!("invalid gzip body: {error}"))?;
        if decoded.len() > MAX_SITEMAP_BODY_BYTES {
            return Err("decoded sitemap exceeds 50 MiB".into());
        }
        decoded
    } else {
        body.to_vec()
    };
    String::from_utf8(decoded).map_err(|_| "sitemap is not UTF-8".into())
}

pub fn parse_sitemap_xml(text: &str) -> Option<(Vec<String>, Vec<String>)> {
    let document = parse_sitemap(text);
    if document.urls.is_empty() && document.children.is_empty() {
        return None;
    }
    Some(document.into_locations())
}

struct OpenEntry {
    is_url: bool,
    depth: usize,
    loc: Option<String>,
    fields: Vec<(String, String)>,
}

fn parse_sitemap(text: &str) -> SitemapDocument {
    let mut document = SitemapDocument::default();
    let mut reader = Reader::from_str(text);
    let mut buf = Vec::new();
    let mut depth = 0;
    let mut seen_root = false;
    let mut entry: Option<OpenEntry> = None;
    let mut leaf = false;
    let mut leaf_text = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                depth += 1;
                seen_root = true;
                leaf = true;
                leaf_text.clear();
                let name = e.local_name();
                let is_url = name.as_ref() == b"url";
                if entry.is_none() && (is_url || name.as_ref() == b"sitemap") {
                    entry = Some(OpenEntry {
                        is_url,
                        depth,
                        loc: None,
                        fields: Vec::new(),
                    });
                }
            }
            Ok(Event::End(e)) => {
                if entry.as_ref().is_some_and(|open| open.depth == depth) {
                    let closed = entry.take().expect("an entry is open");
                    if let Some(loc) = closed.loc {
                        if closed.is_url {
                            document.urls.push(SitemapUrl {
                                loc,
                                fields: closed.fields,
                            });
                        } else {
                            document.children.push(loc);
                        }
                    }
                } else if let Some(open) = entry.as_mut()
                    && leaf
                    && let Ok(value) = quick_xml::escape::unescape(&leaf_text)
                    && !value.trim().is_empty()
                {
                    let value = value.trim().to_string();
                    if depth == open.depth + 1 && e.local_name().as_ref() == b"loc" {
                        open.loc = Some(value);
                    } else {
                        let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                        open.fields.push((name, value));
                    }
                }
                leaf = false;
                depth -= 1;
            }
            Ok(Event::Text(e)) if leaf && entry.is_some() => {
                if let Ok(txt) = e.decode() {
                    leaf_text.push_str(&txt);
                }
            }
            Ok(Event::CData(e)) if leaf && entry.is_some() => {
                if let Ok(txt) = e.decode() {
                    leaf_text.push_str(&txt);
                }
            }
            Ok(Event::GeneralRef(e)) if leaf && entry.is_some() => {
                if let Ok(reference) = e.decode() {
                    leaf_text.push('&');
                    leaf_text.push_str(&reference);
                    leaf_text.push(';');
                }
            }
            Ok(Event::Eof) => {
                document.complete = seen_root && depth == 0;
                break;
            }
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    document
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
    collect_sitemaps_with_sources_limited(
        client,
        ua,
        seeds,
        timeout,
        sort_query,
        strip_www,
        MAX_SITEMAP_FETCHES,
    )
    .await
}

async fn collect_sitemaps_with_sources_limited(
    client: &HttpClient,
    ua: &str,
    seeds: &[String],
    timeout: Duration,
    sort_query: bool,
    strip_www: bool,
    max_fetches: usize,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = rustc_hash::FxHashSet::default();
    let mut current: Vec<String> = seeds
        .iter()
        .map(|s| canonical_sitemap_url(s, sort_query, strip_www))
        .collect();
    let mut total = 0;

    while !current.is_empty() && total < max_fetches {
        current.retain(|sm| seen.insert(sm.clone()));
        if current.is_empty() {
            break;
        }
        current.truncate(max_fetches - total);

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
    stream_sitemaps_limited(
        client,
        ua,
        seed,
        robots_sitemaps,
        timeout,
        subdomains,
        enqueue,
        MAX_SITEMAP_FETCHES,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn stream_sitemaps_limited(
    client: &HttpClient,
    ua: &str,
    seed: &Url,
    robots_sitemaps: &[String],
    timeout: Duration,
    subdomains: &urlx::Subdomains,
    enqueue: &(dyn Fn(Url) + Sync),
    max_fetches: usize,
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

    while !current.is_empty() && total < max_fetches {
        current.retain(|sm| seen.insert(sm.clone()));
        if current.is_empty() {
            break;
        }
        current.truncate(max_fetches - total);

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
    use super::*;

    // Real XML from islandblacksmith.ca WordPress sitemaps (single-line).
    const WP_SITEMAP_INDEX: &str = r#"<?xml version="1.0" encoding="UTF-8"?><?xml-stylesheet type="text/xsl" href="https://islandblacksmith.ca/wp-sitemap-index.xsl" ?><sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-post-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-page-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-posts-product-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-category-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-post_tag-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-post_format-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_cat-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_tag-1.xml</loc></sitemap><sitemap><loc>https://islandblacksmith.ca/wp-sitemap-taxonomies-product_shipping_class-1.xml</loc></sitemap></sitemapindex>"#;

    // First few entries of the /wp-sitemap-posts-page-1.xml child sitemap.
    const WP_PAGES_SITEMAP: &str = r#"<?xml version="1.0" encoding="UTF-8"?><?xml-stylesheet type="text/xsl" href="https://islandblacksmith.ca/wp-sitemap.xsl" ?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://islandblacksmith.ca/bio/</loc><lastmod>2024-12-15T16:28:20-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/news/</loc><lastmod>2015-01-28T19:18:06-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/about/</loc><lastmod>2024-12-15T16:06:44-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/forge/</loc><lastmod>2023-07-11T19:44:18-07:00</lastmod></url><url><loc>https://islandblacksmith.ca/shop/</loc><lastmod>2020-12-22T19:38:00-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/cart/</loc><lastmod>2023-01-07T17:23:53-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/checkout/</loc><lastmod>2024-12-08T19:13:59-08:00</lastmod></url><url><loc>https://islandblacksmith.ca/my-account/</loc><lastmod>2015-11-11T12:08:26-08:00</lastmod></url></urlset>"#;

    /// Parse using the same function as fetch_sitemap.
    fn parse_xml(xml: &str) -> (Vec<String>, Vec<String>) {
        super::parse_sitemap_xml(xml).unwrap_or_default()
    }

    #[test]
    fn a_sitemap_over_the_protocol_limit_is_rejected() {
        let server = TestServer::start("127.0.0.1");
        let sitemap = "<urlset><url><loc>https://example.com/a</loc></url></urlset>";
        let padded = |size: usize| {
            let mut body = sitemap.as_bytes().to_vec();
            body.resize(size, b'\n');
            body
        };
        server.route("GET", "/fits.xml", 200, &padded(MAX_SITEMAP_BODY_BYTES));
        server.route("GET", "/over.xml", 200, &padded(MAX_SITEMAP_BODY_BYTES + 1));
        let client = HttpClient::new(Duration::from_secs(60));
        let fetch = |path: &str| {
            let url = format!("http://127.0.0.1:{}{path}", server.port);
            async_io::block_on(fetch_sitemap(&client, "ua", &url, Duration::from_secs(60)))
        };
        assert_eq!(fetch("/fits.xml").unwrap().0, ["https://example.com/a"]);
        assert!(fetch("/over.xml").is_none());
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

    use std::collections::{HashMap, VecDeque};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;

    const UA: &str = "grab-test/0.1";

    fn http_client() -> HttpClient {
        HttpClient::new(Duration::from_secs(5))
    }

    fn urlset(urls: &[&str]) -> Vec<u8> {
        let body: String = urls
            .iter()
            .map(|url| format!("<url><loc>{url}</loc></url>"))
            .collect();
        format!(
            "<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">{body}</urlset>"
        )
        .into_bytes()
    }

    fn sitemapindex(children: &[&str]) -> Vec<u8> {
        let body: String = children
            .iter()
            .map(|url| format!("<sitemap><loc>{url}</loc></sitemap>"))
            .collect();
        format!(
            "<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">{body}</sitemapindex>"
        )
        .into_bytes()
    }

    #[derive(Clone)]
    struct ResponseSpec {
        status: u16,
        body: Vec<u8>,
        delay: Option<Duration>,
        persistent: bool,
    }

    #[derive(Debug, Clone)]
    struct Hit {
        method: String,
        target: String,
        host: String,
    }

    struct TestServer {
        port: u16,
        hits: Arc<Mutex<Vec<Hit>>>,
        stop: Arc<AtomicBool>,
        routes: Arc<Mutex<HashMap<(String, String), VecDeque<ResponseSpec>>>>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl TestServer {
        fn start(bind: &str) -> Self {
            let listener = TcpListener::bind((bind, 0)).expect("bind test server");
            let port = listener.local_addr().expect("test addr").port();
            listener.set_nonblocking(true).expect("nonblocking");
            let hits = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let routes: Arc<Mutex<HashMap<(String, String), VecDeque<ResponseSpec>>>> =
                Arc::new(Mutex::new(HashMap::new()));
            let thread_hits = Arc::clone(&hits);
            let thread_stop = Arc::clone(&stop);
            let thread_routes = Arc::clone(&routes);
            let handle = thread::spawn(move || {
                while !thread_stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let hits = Arc::clone(&thread_hits);
                            let routes = Arc::clone(&thread_routes);
                            thread::spawn(move || handle_connection(stream, routes, hits));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(1));
                        }
                        Err(_) => break,
                    }
                }
            });
            TestServer {
                port,
                hits,
                stop,
                routes,
                handle: Some(handle),
            }
        }

        fn base(&self, host: &str) -> String {
            format!("http://{host}:{}", self.port)
        }

        fn route(&self, method: &str, path: &str, status: u16, body: &[u8]) {
            self.push_route(method, path, status, body, None, true);
        }

        fn route_once(&self, method: &str, path: &str, status: u16, body: &[u8]) {
            self.push_route(method, path, status, body, None, false);
        }

        fn route_delay(
            &self,
            method: &str,
            path: &str,
            status: u16,
            body: &[u8],
            delay: Option<Duration>,
        ) {
            self.push_route(method, path, status, body, delay, true);
        }

        fn push_route(
            &self,
            method: &str,
            path: &str,
            status: u16,
            body: &[u8],
            delay: Option<Duration>,
            persistent: bool,
        ) {
            self.routes
                .lock()
                .unwrap()
                .entry((method.to_string(), path.to_string()))
                .or_default()
                .push_back(ResponseSpec {
                    status,
                    body: body.to_vec(),
                    delay,
                    persistent,
                });
        }

        fn hits(&self, method: &str) -> Vec<String> {
            self.hits
                .lock()
                .unwrap()
                .iter()
                .filter(|hit| hit.method == method)
                .map(|hit| hit.target.clone())
                .collect()
        }

        fn hosts(&self, method: &str) -> Vec<String> {
            self.hits
                .lock()
                .unwrap()
                .iter()
                .filter(|hit| hit.method == method)
                .map(|hit| hit.host.clone())
                .collect()
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn handle_connection(
        mut stream: TcpStream,
        routes: Arc<Mutex<HashMap<(String, String), VecDeque<ResponseSpec>>>>,
        hits: Arc<Mutex<Vec<Hit>>>,
    ) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) => return,
                    Ok(count) => buffer.extend_from_slice(&chunk[..count]),
                    Err(_) => return,
                }
            }
            let header_end = buffer
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .unwrap()
                + 4;
            let header_bytes: Vec<u8> = buffer.drain(..header_end).collect();
            let text = String::from_utf8_lossy(&header_bytes);
            let mut lines = text.split("\r\n");
            let request_line = lines.next().unwrap_or("");
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let target = parts.next().unwrap_or("/").to_string();
            let host = lines
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("host")
                        .then(|| value.trim().to_string())
                })
                .unwrap_or_default();
            hits.lock().unwrap().push(Hit {
                method: method.clone(),
                target: target.clone(),
                host,
            });
            let response = {
                let mut routes = routes.lock().unwrap();
                match routes.get_mut(&(method.clone(), target.clone())) {
                    Some(queue) if !queue.is_empty() => {
                        if queue.len() > 1 || !queue.front().unwrap().persistent {
                            queue.pop_front().unwrap()
                        } else {
                            queue.front().unwrap().clone()
                        }
                    }
                    _ => ResponseSpec {
                        status: 404,
                        body: b"not found".to_vec(),
                        delay: None,
                        persistent: false,
                    },
                }
            };
            if response.status == 0 {
                return;
            }
            if let Some(delay) = response.delay {
                thread::sleep(delay);
            }
            let sends_body = method != "HEAD" && !matches!(response.status, 204 | 304);
            let content_length = if sends_body { response.body.len() } else { 0 };
            let head = format!(
                "HTTP/1.1 {} OK\r\nContent-Length: {content_length}\r\n\r\n",
                response.status
            );
            let _ = stream.write_all(head.as_bytes());
            if sends_body {
                let _ = stream.write_all(&response.body);
            }
            let _ = stream.flush();
        }
    }

    #[test]
    fn test_sitemap_hosts() {
        let cases: &[(&str, bool, &[&str])] = &[
            ("example.com", true, &["example.com", "www.example.com"]),
            ("www.example.com", true, &["example.com", "www.example.com"]),
            ("WWW.Example.com", true, &["Example.com", "WWW.Example.com"]),
            ("shop.example.com", true, &["shop.example.com"]),
            ("a.b.example.com", true, &["a.b.example.com"]),
            (
                "example.com:8080",
                true,
                &["example.com:8080", "www.example.com:8080"],
            ),
            ("localhost", true, &["localhost"]),
            ("www.example.com", false, &["www.example.com"]),
            ("::1", false, &["::1"]),
        ];
        for (host, strip_www, expected) in cases {
            assert_eq!(sitemap_hosts(host, *strip_www), *expected, "{host}");
        }
    }

    #[test]
    fn test_parse_empty_document_returns_none() {
        assert!(parse_sitemap_xml("").is_none());
        assert!(parse_sitemap_xml("<urlset></urlset>").is_none());
        assert!(parse_sitemap_xml("<html><body>not a sitemap</body></html>").is_none());
    }

    #[test]
    fn test_parse_truncated_document_keeps_complete_entries() {
        let truncated =
            "<urlset><url><loc>https://example.com/a/</loc></url><url><loc>https://example.com/b/";
        assert_eq!(
            parse_sitemap_xml(truncated),
            Some((vec!["https://example.com/a/".to_string()], vec![]))
        );
    }

    #[test]
    fn test_parse_trailing_garbage_keeps_entries() {
        let xml = "<urlset><url><loc>https://example.com/a/</loc></url></urlset>trailing";
        assert_eq!(
            parse_sitemap_xml(xml),
            Some((vec!["https://example.com/a/".to_string()], vec![]))
        );
    }

    #[test]
    fn test_parse_ignores_namespaces() {
        let prefixed = "<sm:urlset xmlns:sm=\"http://www.sitemaps.org/schemas/sitemap/0.9\"><sm:url><sm:loc>https://example.com/a/</sm:loc></sm:url></sm:urlset>";
        let wrong = "<urlset xmlns=\"urn:not-the-sitemap-namespace\"><url><loc>https://example.com/a/</loc></url></urlset>";
        assert_eq!(
            parse_sitemap_xml(prefixed),
            Some((vec!["https://example.com/a/".to_string()], vec![]))
        );
        assert_eq!(
            parse_sitemap_xml(wrong),
            Some((vec!["https://example.com/a/".to_string()], vec![]))
        );
    }

    #[test]
    fn test_parse_preserves_duplicate_locations() {
        let xml = "<urlset><url><loc>https://example.com/a/</loc></url><url><loc>https://example.com/a/</loc></url></urlset>";
        assert_eq!(
            parse_sitemap_xml(xml),
            Some((
                vec![
                    "https://example.com/a/".to_string(),
                    "https://example.com/a/".to_string()
                ],
                vec![]
            ))
        );
    }

    #[test]
    fn test_parse_trims_whitespace_and_drops_empty_locations() {
        let xml = "<urlset><url><loc>\n   https://example.com/a/ \n</loc></url><url><loc>   </loc></url><url><loc></loc></url></urlset>";
        assert_eq!(
            parse_sitemap_xml(xml),
            Some((vec!["https://example.com/a/".to_string()], vec![]))
        );
    }

    #[test]
    fn test_parse_ignores_loc_outside_url_and_sitemap() {
        assert!(parse_sitemap_xml("<root><loc>https://example.com/a/</loc></root>").is_none());
    }

    #[test]
    fn test_parse_ignores_lastmod_and_other_children() {
        let xml = "<urlset><url><loc>https://example.com/a/</loc><lastmod>2024-12-15T16:28:20-08:00</lastmod><priority>0.8</priority></url></urlset>";
        assert_eq!(
            parse_sitemap_xml(xml),
            Some((vec!["https://example.com/a/".to_string()], vec![]))
        );
    }

    #[test]
    fn test_parse_keeps_self_closing_url_out_of_the_results() {
        let xml = "<urlset><url/><url><loc>https://example.com/a/</loc></url></urlset>";
        assert_eq!(
            parse_sitemap_xml(xml),
            Some((vec!["https://example.com/a/".to_string()], vec![]))
        );
    }

    #[test]
    fn test_parse_reads_cdata_locations() {
        let xml =
            "<urlset><url><loc><![CDATA[https://example.com/a/]]></loc></url></urlset>";
        assert_eq!(
            parse_sitemap_xml(xml),
            Some((vec!["https://example.com/a/".to_string()], vec![]))
        );
    }

    #[test]
    fn test_parse_url_and_sitemap_entries_together() {
        let xml = "<root><sitemap><loc>https://example.com/index.xml</loc></sitemap><url><loc>https://example.com/a/</loc></url></root>";
        assert_eq!(
            parse_sitemap_xml(xml),
            Some((
                vec!["https://example.com/a/".to_string()],
                vec!["https://example.com/index.xml".to_string()]
            ))
        );
    }

    #[test]
    fn test_parse_does_not_resolve_external_entities() {
        let xxe = "<?xml version=\"1.0\"?><!DOCTYPE r [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><urlset><url><loc>&xxe;</loc></url></urlset>";
        assert!(parse_sitemap_xml(xxe).is_none());
    }

    #[test]
    fn test_parse_does_not_validate_urls() {
        assert_eq!(
            parse_sitemap_xml("<urlset><url><loc>/relative</loc></url></urlset>"),
            Some((vec!["/relative".to_string()], vec![]))
        );
    }

    #[test]
    fn test_fetch_sitemap_returns_locations_and_children() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        let child = format!("{base}/child-a.xml");
        server.route_once("GET", "/index.xml", 200, &sitemapindex(&[&child]));
        server.route_once(
            "GET",
            "/index.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        let client = http_client();
        let timeout = Duration::from_secs(5);
        assert_eq!(
            async_io::block_on(fetch_sitemap(&client, UA, &index, timeout)),
            Some((vec![], vec![child]))
        );
        assert_eq!(
            async_io::block_on(fetch_sitemap(&client, UA, &index, timeout)),
            Some((vec![format!("{base}/a/")], vec![]))
        );
        assert_eq!(server.hits("GET"), ["/index.xml", "/index.xml"]);
    }

    #[test]
    fn test_fetch_sitemap_rejects_anything_but_200() {
        let client = http_client();
        let timeout = Duration::from_secs(5);
        for status in [204, 301, 304, 404, 410, 500, 503] {
            let server = TestServer::start("127.0.0.1");
            let base = server.base("127.0.0.1");
            server.route(
                "GET",
                "/index.xml",
                status,
                &urlset(&[&format!("{base}/child-a.xml")]),
            );
            let result = async_io::block_on(fetch_sitemap(
                &client,
                UA,
                &format!("{base}/index.xml"),
                timeout,
            ));
            assert_eq!(result, None, "status {status}");
        }
    }

    #[test]
    fn test_fetch_sitemap_rejects_invalid_utf8() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        server.route("GET", "/index.xml", 200, b"\xff\xfe<urlset/>");
        let result = async_io::block_on(fetch_sitemap(
            &http_client(),
            UA,
            &format!("{base}/index.xml"),
            Duration::from_secs(5),
        ));
        assert_eq!(result, None);
    }

    pub(crate) fn gzip(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write as _;
        let mut encoder =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn test_gzip_sitemaps_on_another_host_seed_pages_of_the_site() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let storage = server.base("storage.localhost");
        let index = format!("{storage}/sitemap.xml.gz");
        let child = format!("{storage}/sitemap1.xml.gz");
        server.route("GET", "/sitemap.xml.gz", 200, &gzip(&sitemapindex(&[&child])));
        server.route(
            "GET",
            "/sitemap1.xml.gz",
            200,
            &gzip(&urlset(&[&format!("{base}/a/"), &format!("{storage}/b/")])),
        );
        let entries = async_io::block_on(seed_from_sitemaps(
            &http_client(),
            UA,
            &Url::parse(&base).unwrap(),
            &[index],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            true,
            true,
        ));
        assert_eq!(
            entries.iter().map(|e| e.url.as_str()).collect::<Vec<_>>(),
            [format!("{base}/a/")]
        );
        assert_eq!(entries[0].sitemap, child);
    }

    #[test]
    fn test_damaged_and_oversized_gzip_bodies_are_rejected() {
        let whole = gzip(&urlset(&["https://example.com/a/"]));
        assert!(sitemap_text(&whole[..whole.len() - 9]).unwrap_err().contains("gzip"));
        let bomb = gzip(&vec![b' '; MAX_SITEMAP_BODY_BYTES + 1]);
        assert!(bomb.len() < 1024 * 1024);
        assert!(sitemap_text(&bomb).unwrap_err().contains("exceeds"));
    }

    #[test]
    fn test_parse_keeps_extension_fields_apart_from_the_page_location() {
        let document = parse_sitemap(
            "<urlset><url><loc>https://example.com/a/</loc><lastmod>2026-01-02</lastmod>\
             <image:image><image:loc>https://cdn.example/a.jpg</image:loc></image:image>\
             <video:video><video:title>Salt &amp; water</video:title><video:tag>a</video:tag>\
             <video:tag>b</video:tag></video:video></url></urlset>",
        );
        let fields = [
            ("lastmod", "2026-01-02"),
            ("image:loc", "https://cdn.example/a.jpg"),
            ("video:title", "Salt & water"),
            ("video:tag", "a"),
            ("video:tag", "b"),
        ];
        assert!(document.complete);
        assert_eq!(document.urls.len(), 1);
        assert_eq!(document.urls[0].loc, "https://example.com/a/");
        assert_eq!(
            document.urls[0].fields,
            fields.map(|(name, value)| (name.to_string(), value.to_string()))
        );
    }

    #[test]
    fn test_fetch_sitemap_returns_none_when_the_request_fails() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        server.route("GET", "/index.xml", 0, b"");
        let client = http_client();
        let timeout = Duration::from_secs(5);
        assert_eq!(
            async_io::block_on(fetch_sitemap(
                &client,
                UA,
                &format!("{base}/index.xml"),
                timeout
            )),
            None
        );
        let closed = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        assert_eq!(
            async_io::block_on(fetch_sitemap(
                &client,
                UA,
                &format!("http://127.0.0.1:{port}/index.xml"),
                Duration::from_secs(1)
            )),
            None
        );
    }

    #[test]
    fn test_fetch_sitemap_returns_none_on_timeout() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        server.route_delay(
            "GET",
            "/index.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
            Some(Duration::from_millis(200)),
        );
        let result = async_io::block_on(fetch_sitemap(
            &http_client(),
            UA,
            &format!("{base}/index.xml"),
            Duration::from_millis(50),
        ));
        assert_eq!(result, None);
    }

    #[test]
    fn test_fetch_sitemap_returns_none_for_an_empty_sitemap() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        server.route("GET", "/index.xml", 200, b"<urlset></urlset>");
        let result = async_io::block_on(fetch_sitemap(
            &http_client(),
            UA,
            &format!("{base}/index.xml"),
            Duration::from_secs(5),
        ));
        assert_eq!(result, None);
    }

    #[test]
    fn test_probe_sitemaps_returns_valid_candidates_in_order() {
        let candidates = sitemap_candidates("https", "example.com", None, true);
        let selected: Vec<_> = candidates
            .iter()
            .filter(|url| url.ends_with("/sitemap.xml") || url.ends_with("/wp-sitemap.xml"))
            .cloned()
            .collect();
        assert_eq!(
            selected,
            [
                "https://example.com/sitemap.xml",
                "https://example.com/wp-sitemap.xml",
                "https://www.example.com/sitemap.xml",
                "https://www.example.com/wp-sitemap.xml",
            ]
        );
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        server.route("HEAD", "/sitemap.xml", 200, b"");
        server.route("HEAD", "/wp-sitemap.xml", 200, b"");
        let found = async_io::block_on(probe_sitemaps(
            &http_client(),
            UA,
            "http",
            "127.0.0.1",
            Some(server.port),
            Duration::from_secs(5),
            false,
        ));
        assert_eq!(
            found,
            [format!("{base}/sitemap.xml"), format!("{base}/wp-sitemap.xml")]
        );
    }

    #[test]
    fn test_probe_sitemaps_ignores_missing_and_erroring_paths() {
        let server = TestServer::start("127.0.0.1");
        server.route("HEAD", "/sitemap.xml", 404, b"");
        server.route("HEAD", "/sitemap_index.xml", 500, b"");
        let found = async_io::block_on(probe_sitemaps(
            &http_client(),
            UA,
            "http",
            "127.0.0.1",
            Some(server.port),
            Duration::from_secs(5),
            false,
        ));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn test_probe_sitemaps_falls_back_to_get_on_405_and_501() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        server.route("HEAD", "/sitemap.xml", 405, b"");
        server.route("HEAD", "/sitemap.txt", 501, b"");
        server.route(
            "GET",
            "/sitemap.xml",
            200,
            &urlset(&[&format!("{base}/child-a.xml")]),
        );
        server.route(
            "GET",
            "/sitemap.txt",
            200,
            &urlset(&[&format!("{base}/child-b.xml")]),
        );
        let found = async_io::block_on(probe_sitemaps(
            &http_client(),
            UA,
            "http",
            "127.0.0.1",
            Some(server.port),
            Duration::from_secs(5),
            false,
        ));
        assert_eq!(
            found,
            [format!("{base}/sitemap.xml"), format!("{base}/sitemap.txt")]
        );
    }

    #[test]
    fn test_probe_sitemaps_rejects_the_get_fallback_when_it_is_not_a_sitemap() {
        let server = TestServer::start("127.0.0.1");
        server.route("HEAD", "/sitemap.xml", 405, b"");
        server.route("GET", "/sitemap.xml", 200, b"<html>hello</html>");
        let found = async_io::block_on(probe_sitemaps(
            &http_client(),
            UA,
            "http",
            "127.0.0.1",
            Some(server.port),
            Duration::from_secs(5),
            false,
        ));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn test_probe_sitemaps_includes_the_port() {
        let server = TestServer::start("127.0.0.1");
        async_io::block_on(probe_sitemaps(
            &http_client(),
            UA,
            "http",
            "127.0.0.1",
            Some(server.port),
            Duration::from_secs(5),
            false,
        ));
        let mut paths = server.hits("HEAD");
        paths.sort();
        let mut expected: Vec<String> =
            COMMON_SITEMAP_PATHS.iter().map(|p| (*p).to_string()).collect();
        expected.sort();
        assert_eq!(paths, expected);
        let hosts = server.hosts("HEAD");
        assert_eq!(hosts.len(), COMMON_SITEMAP_PATHS.len());
        assert!(
            hosts
                .iter()
                .all(|host| host == &format!("127.0.0.1:{}", server.port))
        );
    }

    #[test]
    fn test_probe_sitemaps_brackets_ipv6_hosts() {
        let server = TestServer::start("::1");
        async_io::block_on(probe_sitemaps(
            &http_client(),
            UA,
            "http",
            "::1",
            Some(server.port),
            Duration::from_secs(5),
            false,
        ));
        let mut paths = server.hits("HEAD");
        paths.sort();
        let mut expected: Vec<String> =
            COMMON_SITEMAP_PATHS.iter().map(|p| (*p).to_string()).collect();
        expected.sort();
        assert_eq!(paths, expected);
    }

    #[test]
    fn test_probe_sitemaps_without_strip_www_probes_one_host() {
        let candidates = sitemap_candidates("https", "www.example.com", None, false);
        assert_eq!(
            candidates,
            COMMON_SITEMAP_PATHS
                .iter()
                .map(|path| format!("https://www.example.com{path}"))
                .collect::<Vec<_>>()
        );
        let server = TestServer::start("127.0.0.1");
        async_io::block_on(probe_sitemaps(
            &http_client(),
            UA,
            "http",
            "127.0.0.1",
            Some(server.port),
            Duration::from_secs(5),
            false,
        ));
        assert_eq!(server.hits("HEAD").len(), COMMON_SITEMAP_PATHS.len());
    }

    #[test]
    fn test_collect_sitemaps_walks_an_index_into_children() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        let child_a = format!("{base}/child-a.xml");
        let child_b = format!("{base}/child-b.xml");
        server.route(
            "GET",
            "/index.xml",
            200,
            &sitemapindex(&[&child_a, &child_b]),
        );
        server.route(
            "GET",
            "/child-a.xml",
            200,
            &urlset(&[&format!("{base}/a/"), &format!("{base}/b/")]),
        );
        server.route(
            "GET",
            "/child-b.xml",
            200,
            &urlset(&[&format!("{base}/c/")]),
        );
        let found = async_io::block_on(collect_sitemaps(
            &http_client(),
            UA,
            &[index],
            Duration::from_secs(5),
            true,
            true,
        ));
        assert_eq!(
            found,
            [
                format!("{base}/a/"),
                format!("{base}/b/"),
                format!("{base}/c/")
            ]
        );
    }

    #[test]
    fn test_collect_sitemaps_canonicalizes_seeds_and_children() {
        assert_eq!(
            canonical_sitemap_url("HTTPS://example.com/Index.xml#frag", true, true),
            "https://example.com/Index.xml"
        );
        assert_eq!(
            canonical_sitemap_url("HTTPS://Example.com/Child.xml", true, true),
            "https://example.com/Child.xml"
        );
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let raw_seed = format!("HTTP://127.0.0.1:{}/Index.xml#frag", server.port);
        let raw_child = format!("HTTP://127.0.0.1:{}/Child.xml", server.port);
        server.route(
            "GET",
            "/Index.xml",
            200,
            &sitemapindex(&[&raw_child]),
        );
        server.route(
            "GET",
            "/Child.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        let found = async_io::block_on(collect_sitemaps(
            &http_client(),
            UA,
            &[raw_seed],
            Duration::from_secs(5),
            true,
            true,
        ));
        assert_eq!(found, [format!("{base}/a/")]);
        assert_eq!(server.hits("GET"), ["/Index.xml", "/Child.xml"]);
    }

    #[test]
    fn test_collect_sitemaps_fetches_each_sitemap_once() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        let other = format!("{base}/other-index.xml");
        let child = format!("{base}/child-a.xml");
        server.route(
            "GET",
            "/index.xml",
            200,
            &sitemapindex(&[&child, &child]),
        );
        server.route(
            "GET",
            "/other-index.xml",
            200,
            &sitemapindex(&[&child]),
        );
        server.route(
            "GET",
            "/child-a.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        let found = async_io::block_on(collect_sitemaps(
            &http_client(),
            UA,
            &[index, other],
            Duration::from_secs(5),
            true,
            true,
        ));
        assert_eq!(found, [format!("{base}/a/")]);
        assert_eq!(
            server
                .hits("GET")
                .iter()
                .filter(|path| *path == "/child-a.xml")
                .count(),
            1
        );
    }

    #[test]
    fn test_collect_sitemaps_retries_a_transient_failure() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        server.route_once("GET", "/index.xml", 500, b"");
        server.route("GET", "/index.xml", 200, &urlset(&[&format!("{base}/a/")]));
        let found = async_io::block_on(collect_sitemaps(
            &http_client(),
            UA,
            &[index],
            Duration::from_secs(5),
            true,
            true,
        ));
        assert_eq!(found, [format!("{base}/a/")]);
        assert_eq!(
            server
                .hits("GET")
                .iter()
                .filter(|path| *path == "/index.xml")
                .count(),
            2
        );
    }

    #[test]
    fn test_collect_sitemaps_gives_up_after_three_attempts() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        server.route("GET", "/index.xml", 500, b"");
        let found = async_io::block_on(collect_sitemaps(
            &http_client(),
            UA,
            &[index],
            Duration::from_secs(5),
            true,
            true,
        ));
        assert!(found.is_empty());
        assert_eq!(
            server
                .hits("GET")
                .iter()
                .filter(|path| *path == "/index.xml")
                .count(),
            SITEMAP_FETCH_ATTEMPTS
        );
    }

    #[test]
    fn test_collect_sitemaps_stops_at_the_fetch_cap() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        let child_a = format!("{base}/child-a.xml");
        let child_b = format!("{base}/child-b.xml");
        let deep = format!("{base}/deep.xml");
        server.route(
            "GET",
            "/index.xml",
            200,
            &sitemapindex(&[&child_a, &child_b]),
        );
        server.route(
            "GET",
            "/child-a.xml",
            200,
            &sitemapindex(&[&deep]),
        );
        server.route(
            "GET",
            "/child-b.xml",
            200,
            &urlset(&[&format!("{base}/c/")]),
        );
        server.route(
            "GET",
            "/deep.xml",
            200,
            &urlset(&[&format!("{base}/d/")]),
        );
        let found = async_io::block_on(collect_sitemaps_with_sources_limited(
            &http_client(),
            UA,
            &[index],
            Duration::from_secs(5),
            true,
            true,
            2,
        ));
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(server.hits("GET"), ["/index.xml", "/child-a.xml"]);
    }

    #[test]
    fn test_stream_sitemaps_stops_at_the_fetch_cap_across_children() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        let child_a = format!("{base}/child-a.xml");
        let child_b = format!("{base}/child-b.xml");
        server.route(
            "GET",
            "/index.xml",
            200,
            &sitemapindex(&[&child_a, &child_b]),
        );
        server.route(
            "GET",
            "/child-a.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        server.route(
            "GET",
            "/child-b.xml",
            200,
            &urlset(&[&format!("{base}/b/")]),
        );
        let seed = Url::parse(&base).unwrap();
        let enqueued = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&enqueued);
        let enqueue = move |url: Url| {
            recorded.lock().unwrap().push(url);
        };
        async_io::block_on(stream_sitemaps_limited(
            &http_client(),
            UA,
            &seed,
            &[index],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            &enqueue,
            2,
        ));
        assert_eq!(server.hits("GET"), ["/index.xml", "/child-a.xml"]);
        assert_eq!(
            enqueued
                .lock()
                .unwrap()
                .iter()
                .map(Url::as_str)
                .collect::<Vec<_>>(),
            [format!("{base}/a/")]
        );
    }

    #[test]
    fn test_collect_sitemaps_without_seeds_returns_nothing() {
        let found = async_io::block_on(collect_sitemaps(
            &http_client(),
            UA,
            &[],
            Duration::from_secs(5),
            true,
            true,
        ));
        assert!(found.is_empty());
    }

    #[test]
    fn test_collect_sitemaps_returns_locations_unfiltered() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        server.route(
            "GET",
            "/index.xml",
            200,
            &urlset(&[
                "https://elsewhere.example/x/",
                "https://example.com/paper.pdf",
            ]),
        );
        let found = async_io::block_on(collect_sitemaps(
            &http_client(),
            UA,
            &[index],
            Duration::from_secs(5),
            true,
            true,
        ));
        assert_eq!(
            found,
            [
                "https://elsewhere.example/x/".to_string(),
                "https://example.com/paper.pdf".to_string()
            ]
        );
    }

    #[test]
    fn test_stream_sitemaps_enqueues_resolved_pages() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        server.route(
            "GET",
            "/index.xml",
            200,
            &urlset(&[
                &format!("{base}/a/"),
                "https://elsewhere.example/b/",
                &format!("{base}/c.pdf"),
            ]),
        );
        let seed = Url::parse(&base).unwrap();
        let enqueued = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&enqueued);
        let enqueue = move |url: Url| {
            recorded.lock().unwrap().push(url);
        };
        async_io::block_on(stream_sitemaps(
            &http_client(),
            UA,
            &seed,
            &[index],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            &enqueue,
        ));
        assert_eq!(
            enqueued
                .lock()
                .unwrap()
                .iter()
                .map(Url::as_str)
                .collect::<Vec<_>>(),
            [format!("{base}/a/")]
        );
    }

    #[test]
    fn test_stream_sitemaps_uses_robots_sitemaps_as_seeds() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let robots_sitemap = format!("http://localhost:{}/cdn/sitemap.xml", server.port);
        server.route(
            "GET",
            "/cdn/sitemap.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        let seed = Url::parse(&base).unwrap();
        let enqueued = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&enqueued);
        let enqueue = move |url: Url| {
            recorded.lock().unwrap().push(url);
        };
        async_io::block_on(stream_sitemaps(
            &http_client(),
            UA,
            &seed,
            &[robots_sitemap],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            &enqueue,
        ));
        assert_eq!(server.hits("GET"), ["/cdn/sitemap.xml"]);
        assert_eq!(
            enqueued
                .lock()
                .unwrap()
                .iter()
                .map(Url::as_str)
                .collect::<Vec<_>>(),
            [format!("{base}/a/")]
        );
    }

    #[test]
    fn test_stream_sitemaps_never_canonicalizes() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        let raw_child = format!("http://127.0.0.1:{}/a/../Child.xml", server.port);
        assert_ne!(canonical_sitemap_url(&raw_child, true, true), raw_child);
        server.route(
            "GET",
            "/index.xml",
            200,
            &sitemapindex(&[&raw_child]),
        );
        server.route(
            "GET",
            "/a/../Child.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        let seed = Url::parse(&base).unwrap();
        let enqueued = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&enqueued);
        let enqueue = move |url: Url| {
            recorded.lock().unwrap().push(url);
        };
        async_io::block_on(stream_sitemaps(
            &http_client(),
            UA,
            &seed,
            &[index],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            &enqueue,
        ));
        assert_eq!(server.hits("GET"), ["/index.xml", "/a/../Child.xml"]);
        assert_eq!(
            enqueued
                .lock()
                .unwrap()
                .iter()
                .map(Url::as_str)
                .collect::<Vec<_>>(),
            [format!("{base}/a/")]
        );
    }

    #[test]
    fn test_stream_sitemaps_probes_the_www_variant_unconditionally() {
        let server = TestServer::start("127.0.0.1");
        let seed = Url::parse(&format!("http://foo.localhost:{}/", server.port)).unwrap();
        async_io::block_on(stream_sitemaps(
            &http_client(),
            UA,
            &seed,
            &[],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            &|_| {},
        ));
        let hosts = server.hosts("HEAD");
        assert!(
            hosts
                .iter()
                .any(|host| host == &format!("foo.localhost:{}", server.port)),
            "{hosts:?}"
        );
        assert!(
            hosts
                .iter()
                .any(|host| host == &format!("www.foo.localhost:{}", server.port)),
            "{hosts:?}"
        );
    }

    #[test]
    fn test_stream_sitemaps_probes_the_seed_port() {
        for (seed, authority) in [
            ("https://example.com:8443/", "example.com:8443"),
            ("http://example.com:8000/", "example.com:8000"),
            ("http://example.com:80/", "example.com"),
            ("https://example.com:443/", "example.com"),
        ] {
            let url = Url::parse(seed).unwrap();
            let candidates =
                sitemap_candidates(url.scheme(), url.host_str().unwrap(), url.port(), true);
            assert_eq!(candidates.len(), 2 * COMMON_SITEMAP_PATHS.len());
            for candidate in candidates {
                let scheme = url.scheme();
                assert!(
                    candidate.starts_with(&format!("{scheme}://{authority}/"))
                        || candidate.starts_with(&format!("{scheme}://www.{authority}/")),
                    "{candidate}"
                );
            }
        }
    }

    #[test]
    fn test_stream_sitemaps_continues_after_a_failed_sitemap() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        let child_a = format!("{base}/child-a.xml");
        server.route(
            "GET",
            "/child-a.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        server.route("GET", "/index.xml", 404, b"");
        let seed = Url::parse(&base).unwrap();
        let enqueued = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&enqueued);
        let enqueue = move |url: Url| {
            recorded.lock().unwrap().push(url);
        };
        async_io::block_on(stream_sitemaps(
            &http_client(),
            UA,
            &seed,
            &[index, child_a],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            &enqueue,
        ));
        assert_eq!(
            enqueued
                .lock()
                .unwrap()
                .iter()
                .map(Url::as_str)
                .collect::<Vec<_>>(),
            [format!("{base}/a/")]
        );
    }

    #[test]
    fn test_seed_from_sitemaps_pairs_pages_with_their_sitemap() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        let child_a = format!("{base}/child-a.xml");
        let child_b = format!("{base}/child-b.xml");
        server.route(
            "GET",
            "/index.xml",
            200,
            &sitemapindex(&[&child_a, &child_b]),
        );
        server.route(
            "GET",
            "/child-a.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        server.route(
            "GET",
            "/child-b.xml",
            200,
            &urlset(&[
                &format!("{base}/b/"),
                "https://elsewhere.example/c/",
                &format!("{base}/d.pdf"),
            ]),
        );
        let seed = Url::parse(&base).unwrap();
        let entries = async_io::block_on(seed_from_sitemaps(
            &http_client(),
            UA,
            &seed,
            &[index],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            true,
            true,
        ));
        assert_eq!(entries.len(), 2, "{entries:?}");
        assert_eq!(entries[0].url.as_str(), format!("{base}/a/"));
        assert_eq!(entries[0].sitemap, child_a);
        assert_eq!(entries[1].url.as_str(), format!("{base}/b/"));
        assert_eq!(entries[1].sitemap, child_b);
    }

    #[test]
    fn test_seed_from_sitemaps_canonicalizes_robots_sitemaps() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let raw_seed = format!("HTTP://127.0.0.1:{}/Index.xml#frag", server.port);
        assert_eq!(
            canonical_sitemap_url(&raw_seed, true, true),
            format!("http://127.0.0.1:{}/Index.xml", server.port)
        );
        server.route(
            "GET",
            "/Index.xml",
            200,
            &urlset(&[&format!("{base}/a/")]),
        );
        let seed = Url::parse(&base).unwrap();
        let entries = async_io::block_on(seed_from_sitemaps(
            &http_client(),
            UA,
            &seed,
            &[raw_seed],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            true,
            true,
        ));
        assert_eq!(
            entries.iter().map(|e| e.url.as_str()).collect::<Vec<_>>(),
            [format!("{base}/a/")]
        );
        assert_eq!(server.hits("GET"), ["/Index.xml"]);
    }

    #[test]
    fn test_seed_from_sitemaps_probes_the_host_variants() {
        for strip_www in [true, false] {
            let server = TestServer::start("127.0.0.1");
            let seed =
                Url::parse(&format!("http://foo.localhost:{}/", server.port)).unwrap();
            let entries = async_io::block_on(seed_from_sitemaps(
                &http_client(),
                UA,
                &seed,
                &[],
                Duration::from_secs(5),
                &urlx::Subdomains::All,
                true,
                strip_www,
            ));
            assert!(entries.is_empty());
            let hosts = server.hosts("HEAD");
            let has_www = hosts
                .iter()
                .any(|host| host.starts_with("www.foo.localhost:"));
            assert_eq!(has_www, strip_www, "{hosts:?}");
        }
    }

    #[test]
    fn test_seed_from_sitemaps_returns_nothing_without_discoverable_pages() {
        let server = TestServer::start("127.0.0.1");
        let base = server.base("127.0.0.1");
        let index = format!("{base}/index.xml");
        server.route(
            "GET",
            "/index.xml",
            200,
            &urlset(&["https://elsewhere.example/a/"]),
        );
        let seed = Url::parse(&base).unwrap();
        let entries = async_io::block_on(seed_from_sitemaps(
            &http_client(),
            UA,
            &seed,
            &[index],
            Duration::from_secs(5),
            &urlx::Subdomains::All,
            true,
            true,
        ));
        assert!(entries.is_empty(), "{entries:?}");
    }
}
