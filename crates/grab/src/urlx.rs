// URL ⇄ filesystem contract at the heart of grab.
//
// Every reference grab meets — a page link, a stylesheet, an image, a font —
// is funnelled through normalize so that two different-looking URLs that point
// at the same resource collapse to one canonical key. A bare www prefix is
// removed only for hosts such as www.example.com. local_path then maps that
// canonical URL to a deterministic path on disk, and rel turns two such paths
// into the relative link that goes back into the rewritten HTML or CSS.
//
// This module is pure: no network, no filesystem, no clock.

use rustc_hash::FxHashSet;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

/// Distinguishes a crawlable page from a downloadable asset; the two map to
/// different places on disk (pages mirror the URL path, assets live under the
/// reserved prefix).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Page,
    Asset,
}

/// The directory under the mirror root where every asset and grab's own state
/// live. Deliberately unlikely to collide with a real URL path segment.
pub const DEFAULT_RESERVED: &str = "_grab";

/// binary_exts are extensions that, when seen on an <a href>, mean the link
/// points at a file to download rather than a page to render.
pub fn binary_exts() -> FxHashSet<&'static str> {
    [
        ".pdf", ".zip", ".gz", ".tar", ".tgz", ".rar", ".7z", ".dmg", ".exe", ".msi", ".png",
        ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".ico", ".bmp", ".avif", ".mp3", ".mp4", ".webm",
        ".mov", ".avi", ".wav", ".ogg", ".flac", ".woff", ".woff2", ".ttf", ".otf", ".eot", ".css",
        ".js", ".json", ".xml", ".rss", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".csv",
        ".txt",
    ]
    .into_iter()
    .collect()
}

/// ParseSeed turns a command-line argument like "example.com",
/// "https://example.com/docs" or "http://ex.com" into a canonical absolute URL.
/// A bare host (no scheme) is assumed to be https, or http when http_only is set.
pub fn parse_seed(
    arg: &str,
    sort_query: bool,
    strip_www: bool,
    http_only: bool,
) -> Result<url::Url, String> {
    let s = arg.trim();
    if s.is_empty() {
        return Err("empty seed".into());
    }
    let default_scheme = if http_only { "http" } else { "https" };
    let s = if !s.contains("://") {
        format!("{default_scheme}://{}", s)
    } else {
        s.to_string()
    };
    let u = url::Url::parse(&s).map_err(|e| format!("parse seed {arg:?}: {e}"))?;
    if u.host_str().is_none() {
        return Err(format!("seed {arg:?} has no host"));
    }
    Ok(canonical(u, true, sort_query, strip_www))
}

/// Normalize resolves ref against base and canonicalises the result. It returns
/// an error for references grab cannot crawl or download: empty, fragment-only,
/// or a non-http(s) scheme.
pub fn normalize(
    base: Option<&url::Url>,
    reference: &str,
    sort_query: bool,
    strip_www: bool,
) -> Result<url::Url, String> {
    let reference = reference.trim();
    if reference.is_empty() {
        return Err("empty reference".into());
    }
    if reference.starts_with('#') {
        return Err("fragment-only reference".into());
    }
    let low = reference.to_lowercase();
    for bad in &[
        "javascript:",
        "mailto:",
        "tel:",
        "data:",
        "blob:",
        "about:",
        "ftp:",
        "sms:",
    ] {
        if low.starts_with(bad) {
            return Err(format!("non-crawlable scheme: {bad}"));
        }
    }
    // Url::options().base_url handles both absolute URLs (ignoring base) and
    // relative URLs (resolving against base), matching Go's url.Parse + ResolveReference.
    let abs = url::Url::options()
        .base_url(base)
        .parse(reference)
        .map_err(|e| format!("parse ref {reference:?}: {e}"))?;
    if abs.scheme() != "http" && abs.scheme() != "https" {
        return Err(format!("non-http scheme: {:?}", abs.scheme()));
    }
    if abs.host_str().is_none() {
        return Err("reference has no host".into());
    }
    Ok(canonical(abs, false, sort_query, strip_www))
}

/// Canonicalize an already parsed absolute URL at a boundary that did not
/// produce it through `normalize`, such as a sitemap parser or browser result.
pub fn canonicalize(u: url::Url, sort_query: bool, strip_www: bool) -> url::Url {
    canonical(u, false, sort_query, strip_www)
}

/// Return the untransformed URL for an image CDN width variant.
///
/// Many image CDNs expose resized derivatives with a `width=` query
/// parameter. Removing that parameter requests the source image while
/// retaining cache-busting and other transformation parameters. Shopify's
/// `amp;width=` form uses `;` as a query separator, so accept both separators.
pub fn original_image(u: &url::Url) -> Option<url::Url> {
    let query = u.query()?;
    if !query
        .split(['&', ';'])
        .filter_map(|part| part.split_once('=').map(|(key, _)| key))
        .any(|key| key == "width")
    {
        return None;
    }
    let mut original = u.clone();
    let query = query
        .split(['&', ';'])
        .filter(|part| part.split_once('=').is_none_or(|(key, _)| key != "width"))
        .collect::<Vec<_>>()
        .join("&");
    original.set_query((!query.is_empty()).then_some(query.as_str()));
    Some(original)
}

/// canonical lower-cases scheme/host, drops the fragment and any default port,
/// and cleans the path while preserving a meaningful trailing slash. When root
/// is true an empty path becomes "/".
///
/// When strip_www is true, a `www.` prefix is stripped only from a three-label
/// host such as `www.example.com`. Hosts with another subdomain, such as
/// `www.foo.example.com`, are left alone.
///
/// When sort_query is true, &-delimited query parameters are sorted by key so
/// that ?b=2&a=1 and ?a=1&b=2 produce the same canonical URL.
///
/// For Substack CDN (substackcdn.com/image/fetch/…) URLs, the Imgix transform
/// parameters are stripped so that all size/format variants of the same source
/// image collapse to a single canonical form.
fn canonical(mut u: url::Url, root: bool, sort_query: bool, strip_www: bool) -> url::Url {
    u.set_scheme(&u.scheme().to_lowercase()).ok();
    if let Some(host) = u.host_str() {
        u.set_host(Some(&host.to_lowercase())).ok();
    }
    u.set_fragment(None);
    // Strip default ports.
    match (u.scheme(), u.port()) {
        ("http", Some(80)) | ("https", Some(443)) => {
            let host = u.host_str().map(|h| h.to_string());
            u.set_port(None).ok();
            if let Some(h) = host {
                u.set_host(Some(&h)).ok();
            }
        }
        _ => {}
    }
    // Strip www. only when it is the sole subdomain. A host such as
    // www.foo.example.com is a distinct subdomain and must be fetched as-is.
    if strip_www && let Some(host) = u.host_str() {
        let lower = host.to_lowercase();
        let labels: Vec<_> = lower.split('.').collect();
        if labels.len() == 3 && labels[0] == "www" {
            u.set_host(Some(&labels[1..].join("."))).ok();
        }
    }
    let path = u.path().to_string();
    let new_path = if path.is_empty() {
        if root { "/".into() } else { String::new() }
    } else {
        let trailing = path.ends_with('/');
        let cleaned = clean_path(&path);
        let cleaned = if cleaned == "." { "/".into() } else { cleaned };
        if trailing && cleaned != "/" {
            format!("{cleaned}/")
        } else {
            cleaned
        }
    };
    u.set_path(&new_path);
    {
        let raw = u.query().unwrap_or("").to_string();
        let sorted = if sort_query && !raw.is_empty() {
            sort_query_pairs(&raw)
        } else {
            raw
        };
        let safe = safe_raw_query(&sorted);
        u.set_query(if safe.is_empty() { None } else { Some(&safe) });
    }
    // Strip Substack CDN transform parameters so all variants of the same
    // source image collapse to one canonical URL for dedup purposes.
    u = canonical_substack_cdn(u);
    u
}

/// Strip Imgix/Substack CDN transform parameters from a URL, keeping only
/// the source image URL. Different size/format variants of the same image
/// (e.g. w_1456 vs w_320) collapse to the same canonical form, so the
/// seen-set naturally deduplicates them.
///
/// Only applies to `substackcdn.com/image/fetch/…` URLs.
fn canonical_substack_cdn(mut u: url::Url) -> url::Url {
    let host = u.host_str().unwrap_or("");
    if host != "substackcdn.com" {
        return u;
    }
    let path = u.path();
    if !path.starts_with("/image/fetch/") {
        return u;
    }
    // The path has the form:
    //   /image/fetch/param1,param2,...,paramN/https%3A%2F%2Fsource...
    // Find the start of the source URL (the last occurrence of "http"
    // in the path, which marks the encoded source URL).
    if let Some(pos) = path.rfind("http") {
        let new_path = format!("/image/fetch/{}", &path[pos..]);
        u.set_path(&new_path);
    }
    u
}

fn clean_path(p: &str) -> String {
    // Simple path cleaning: collapse multiple slashes, resolve . and ..
    let mut out: Vec<&str> = vec![];
    for seg in p.split('/') {
        match seg {
            "" | "." => continue,
            ".." => {
                out.pop();
            }
            _ => out.push(seg),
        }
    }
    if out.is_empty() {
        if p.starts_with('/') {
            "/".into()
        } else {
            ".".into()
        }
    } else {
        let mut s = String::new();
        if p.starts_with('/') {
            s.push('/');
        }
        s.push_str(&out.join("/"));
        s
    }
}

/// safe_raw_query percent-encodes the characters a query string is not allowed
/// to carry on the wire (a space, a control byte, a non-ASCII byte) while
/// leaving everything already legal untouched, including existing %XX escapes
/// and the query sub-delimiters a cache-buster relies on.
fn safe_raw_query(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        if ch == b'%' && i + 2 < bytes.len() && is_hex(bytes[i + 1]) && is_hex(bytes[i + 2]) {
            out.push_str(&raw[i..i + 3]);
            i += 3;
        } else if query_byte_allowed(ch) {
            out.push(ch as char);
            i += 1;
        } else {
            out.push('%');
            const HEX: &[u8] = b"0123456789ABCDEF";
            out.push(HEX[(ch >> 4) as usize] as char);
            out.push(HEX[(ch & 0x0f) as usize] as char);
            i += 1;
        }
    }
    out
}

fn query_byte_allowed(ch: u8) -> bool {
    matches!(ch, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9') || b"-._~!$&'()*+,;=:@/?".contains(&ch)
}

fn is_hex(ch: u8) -> bool {
    ch.is_ascii_hexdigit()
}

/// sort_query_pairs sorts &-delimited key=value pairs by key so that URLs
/// differing only in parameter order produce the same canonical form. Duplicate
/// keys preserve their relative order (stable sort). Pairs without '=' are
/// treated as having an empty value with the full string as the key.
fn sort_query_pairs(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let pairs: Vec<&str> = raw.split('&').collect();
    if pairs.len() <= 1 {
        return raw.to_string();
    }
    let mut indexed: Vec<(usize, &str)> = pairs.into_iter().enumerate().collect();
    indexed.sort_by(|(ia, a), (ib, b)| {
        let ka = a.split('=').next().unwrap_or("");
        let kb = b.split('=').next().unwrap_or("");
        ka.cmp(kb).then_with(|| ia.cmp(ib))
    });
    let mut out = String::with_capacity(raw.len());
    for (i, (_, pair)) in indexed.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(pair);
    }
    out
}

/// TraversalDirection describes how a candidate URL's path relates to a
/// referrer page's path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraversalDirection {
    /// Candidate is in the same directory as the referrer (sibling).
    Same,
    /// Candidate is in a subdirectory of the referrer.
    Down,
    /// Candidate requires going up one or more directory levels.
    Up,
}

/// Determine whether `candidate` goes up, down, or stays at the same directory
/// level relative to `referrer`. The direction is computed solely from URL
/// paths; scheme/host differences must be checked separately.
pub fn traversal_direction(referrer: &url::Url, candidate: &url::Url) -> TraversalDirection {
    let ref_segs: Vec<&str> = referrer
        .path()
        .trim_end_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let cand_segs: Vec<&str> = candidate
        .path()
        .trim_end_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let common = ref_segs
        .iter()
        .zip(cand_segs.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let ref_remaining = ref_segs.len() - common;
    let cand_remaining = cand_segs.len() - common;
    if ref_remaining == 0 && cand_remaining > 0 {
        TraversalDirection::Down
    } else if ref_remaining == 0 && cand_remaining == 0 {
        TraversalDirection::Same
    } else {
        TraversalDirection::Up
    }
}

/// Key is the canonical string form used to dedup pages and assets.
/// Trailing slashes are stripped from non-root paths so that /page and
/// /page/ collapse to the same key — the two almost always serve identical
/// content, and failing to dedup them causes every sitemap URL to be
/// re-rendered on resume.
pub fn key(u: &url::Url) -> String {
    let path = u.path();
    if path.len() > 1 && path.ends_with('/') {
        let mut u = u.clone();
        u.set_path(&path[..path.len() - 1]);
        u.to_string()
    } else {
        u.to_string()
    }
}

/// Which subdomains of the seed host are in scope for page crawling.
/// The seed host itself is always in scope; this controls what else is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subdomains {
    /// Exact host match only — no subdomains are in scope.
    None,
    /// All subdomains of the seed host are in scope (go down, never up).
    All,
    /// Only the listed subdomain prefixes (and their own subdomains) are in scope.
    Some(Vec<String>),
}

/// ScopeConfig controls which page URLs are in scope for crawling.
#[derive(Debug, Clone)]
pub struct ScopeConfig {
    pub subdomains: Subdomains,
    pub scope_prefix: String,
    pub exclude_paths: Vec<String>,
}

/// SameSite reports whether u belongs to the seed's site: the same host, or a
/// subdomain of it as governed by `sub`.
pub fn same_site(seed: &url::Url, u: &url::Url, sub: &Subdomains) -> bool {
    let sh = seed.host_str().unwrap_or("");
    let uh = u.host_str().unwrap_or("");
    if sh == uh {
        return true;
    }
    match sub {
        Subdomains::None => false,
        Subdomains::All => {
            let suffix = format!(".{sh}");
            uh.ends_with(&suffix)
        }
        Subdomains::Some(list) => list.iter().any(|prefix| {
            let target = format!("{prefix}.{sh}");
            uh == target || uh.ends_with(&format!(".{target}"))
        }),
    }
}

/// SameRegistrableDomain reports whether u shares the seed's registrable
/// domain (its eTLD+1). Falls back to exact host match since we avoid the PSL
/// crate dependency. Sites using subdomain CDNs will need --all-asset-hosts.
pub fn same_registrable_domain(seed: &url::Url, u: &url::Url) -> bool {
    let sh = seed.host_str().unwrap_or("");
    let uh = u.host_str().unwrap_or("");
    sh == uh
}

/// Ext returns the file extension of a URL's last path segment, including the
/// leading dot (".pdf", ".PDF"), or "" when there is none. The case of the
/// original URL path is preserved; callers must do their own lowercasing when
/// comparing against a normalised set.
pub fn ext(u: &url::Url) -> String {
    let seg = last_segment(u.path());
    match seg.rfind('.') {
        Some(i) => seg[i..].to_string(),
        None => String::new(),
    }
}

/// InScope reports whether u should be crawled as a page given the seed and cfg.
pub fn in_scope(seed: &url::Url, u: &url::Url, cfg: &ScopeConfig) -> bool {
    if !same_site(seed, u, &cfg.subdomains) {
        return false;
    }
    if !cfg.scope_prefix.is_empty() && !u.path().starts_with(&cfg.scope_prefix) {
        return false;
    }
    for ex in &cfg.exclude_paths {
        if !ex.is_empty() && u.path().contains(ex.as_str()) {
            return false;
        }
    }
    true
}

/// LikelyPage reports whether an <a href> target should be rendered as a page
/// rather than downloaded as a file.
pub fn likely_page(u: &url::Url) -> bool {
    let exts = binary_exts();
    let e = ext(u).to_lowercase();
    !exts.contains(e.as_str())
}

/// URL path patterns that should never be crawled — shopping carts, auth
/// flows, search pages, admin panels, and other non-archivable content.
/// Patterns use `*` as a wildcard matching any sequence of characters.
/// An unanchored pattern matches any path that starts with it (robots.txt
/// prefix semantics, not segment boundaries).
const PAGE_DISALLOW: &[&str] = &[
    // ## begin shopify
    "/admin",
    "/*/admin",
    "/cart",
    "/*/cart",
    "/checkout",
    "/*/checkout",
    "/checkouts",
    "/*/checkouts",
    "/orders",
    "/*/orders",
    "/account",
    "/*/account",
    "/accounts",
    "/*/accounts",
    "/services",
    "/*/services",
    "/sf_*",
    "/recommendations/products",
    "/*/recommendations/products",
    // web-pixels sandbox scripts (tracking/analytics)
    "/web-pixels@",
    "/*/web-pixels@",
    // customer authentication (Shopify login flow)
    "/customer_authentication",
    "/*/customer_authentication",
    // crawl traps: sort, filter, and pagination variations
    "/collections/*sort_by*",
    "/*/collections/*sort_by*",
    "/collections/*+*",
    "/*/collections/*+*",
    "/blogs/*+*",
    "/*/blogs/*+*",
    // ## end shopify
    // ## begin generic
    "/basket",
    "/*/basket",
    "/login",
    "/*/login",
    "/signin",
    "/*/signin",
    "/signup",
    "/*/signup",
    "/register",
    "/*/register",
    "/wishlist",
    "/*/wishlist",
    "/search",
    "/*/search",
    "/cdn-cgi",
    "/*/cdn-cgi",
    // ## end generic
];

/// Plain prefix patterns (no wildcard) — checked via starts_with in a tight loop.
/// Extracted from PAGE_DISALLOW at init so we never re-split or branch on `*` at match time.
static DISALLOW_PLAIN: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    PAGE_DISALLOW
        .iter()
        .copied()
        .filter(|p| !p.contains('*'))
        .collect()
});

/// Wildcard patterns — pre-split on `*` once so every match is just segment
/// scanning with no allocation.
static DISALLOW_GLOB: LazyLock<Vec<Vec<&'static str>>> = LazyLock::new(|| {
    PAGE_DISALLOW
        .iter()
        .copied()
        .filter(|p| p.contains('*'))
        .map(|p| p.split('*').collect())
        .collect()
});

/// Substack /archive pages are paginated post directories, not real content.
/// Crawling them wastes time — they're just noisy index pages with no unique content.
pub fn substack_archive_page(u: &url::Url) -> bool {
    let host = u.host_str().unwrap_or("");
    if !host.ends_with("substack.com") {
        return false;
    }
    let path = u.path();
    path == "/archive" || path.starts_with("/archive/")
}

/// DisallowedPage reports whether u matches a built‑in page disallow pattern.
/// These pages are never enqueued — not even for the seed URL.
pub fn disallowed_page(u: &url::Url) -> bool {
    let path = u.path().to_lowercase();

    // Fast path: plain prefix matches. A single starts_with per pattern,
    // no branching, no allocation.
    for p in DISALLOW_PLAIN.iter() {
        if path.starts_with(p) {
            return true;
        }
    }

    // Slower path: patterns with * wildcards.  Segments are pre-split;
    // every call avoids the split() allocation that match_pattern needs.
    DISALLOW_GLOB.iter().any(|segs| {
        let mut pos = 0;
        for (i, seg) in segs.iter().enumerate() {
            if seg.is_empty() {
                continue;
            }
            if i == 0 {
                if !path[pos..].starts_with(seg) {
                    return false;
                }
                pos += seg.len();
            } else {
                match path[pos..].find(seg) {
                    Some(idx) => pos += idx + seg.len(),
                    None => return false,
                }
            }
        }
        true
    })
}

/// Check whether a hostname has `pixel` as one of its dot-separated components.
/// Catches `pixel.wp.com`, `pixel.facebook.com`, `pixel.<anything>.com`.
/// A subdomain literally named `pixel` is overwhelmingly a tracking endpoint.
pub fn is_tracking_subdomain(host: &str) -> bool {
    host.to_lowercase().split('.').any(|part| part == "pixel")
}

/// Well-known asset paths the browser auto-fetches on every page load.
/// These have no archival value and waste a request.
const BROWSER_AUTO_FETCH_PATHS: &[&str] = &["favicon.ico"];

/// Path substrings that disqualify an asset — these match across all hosts
/// and are checked via `.contains()` against the URL path.
const ASSET_PATH_BLACKLIST: &[&str] = &["/web-pixels@"];

/// Hosts that serve Imgix-style CDN transform URLs. We allow these through
/// (they serve real images) but filter the same patterns on other hosts.
const CDN_ORIGIN_HOSTS: &[&str] = &["substackcdn.com"];

/// Shopify's checkout-web bundles are preloaded on storefront pages for
/// accelerated checkout. They cannot make a JavaScript-free offline mirror
/// functional, so they are excluded from asset capture and browser requests.
pub fn is_shopify_checkout_web(u: &url::Url) -> bool {
    let path = u.path().trim_end_matches('/');
    path == "/cdn/shopifycloud/checkout-web" || path.starts_with("/cdn/shopifycloud/checkout-web/")
}

/// BlacklistedAsset reports whether u is a well-known browser auto-fetch
/// path or a CDN fragment URL that should never be enqueued for download.
pub fn blacklisted_asset(u: &url::Url) -> bool {
    if is_shopify_checkout_web(u) {
        return true;
    }
    let path = u.path().trim_end_matches('/');
    let last = last_segment(path);
    if BROWSER_AUTO_FETCH_PATHS.contains(&last) {
        return true;
    }
    for pat in ASSET_PATH_BLACKLIST {
        if path.contains(pat) {
            return true;
        }
    }
    is_cdn_fragment_url(u)
}

/// Check whether a URL is a CDN transform fragment — a path segment that
/// is a standalone Imgix/Substack CDN parameter rather than a real resource.
///
/// On non-CDN hosts (like the publication domain), these are always 404s
/// caused by misparsed srcset values. On CDN hosts, the bare `$s_` signature
/// fragments (without a source URL) are also garbage.
///
/// CDN parameter patterns detected:
/// - `w_\d+`, `h_\d+` — width/height constraints
/// - `c_\w+` — crop mode (c_limit, c_fill, etc.)
/// - `f_\w+` — format (f_auto, f_webp, etc.)
/// - `q_\w+` — quality (q_auto:good, q_auto:best, etc.)
/// - `fl_\w+` — flags (fl_progressive:steep, etc.)
/// - `$s_!...!` — Imgix signature tokens
fn is_cdn_fragment_url(u: &url::Url) -> bool {
    let host = u.host_str().unwrap_or("");
    let is_cdn_host = CDN_ORIGIN_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{}", h)));

    let path = u.path();
    let has_source_url = path.contains("http"); // encoded source URL in path

    for seg in path.split('/').filter(|s| !s.is_empty()) {
        if !is_cdn_param_segment(seg) {
            continue;
        }
        // On a non-CDN host, any CDN param segment means the URL is garbage.
        if !is_cdn_host {
            return true;
        }
        // On a CDN host, reject only if the URL is a bare fragment
        // (no source image URL embedded in the path).
        if is_cdn_host && !has_source_url {
            return true;
        }
    }
    false
}

/// Returns true when the path segment looks like an Imgix/Substack CDN
/// transform parameter — never a real resource on its own.
///
/// Also checks comma-separated sub-parts within the segment, since CDN URLs
/// can embed multiple comma-separated transforms in one path segment.
fn is_cdn_param_segment(seg: &str) -> bool {
    // Check the segment as a whole first.
    if is_single_cdn_param(seg) {
        return true;
    }
    // Check each comma-separated sub-part — a segment like
    // "w_424,c_limit,f_webp" is composed entirely of CDN params.
    if seg.contains(',') {
        let parts: Vec<&str> = seg.split(',').collect();
        if parts.len() >= 2 && parts.iter().all(|p| is_single_cdn_param(p)) {
            return true;
        }
    }
    false
}

fn is_single_cdn_param(seg: &str) -> bool {
    // $s_!...! — Imgix signature fragment.
    if seg.starts_with("$s_!") && seg.ends_with('!') {
        return true;
    }
    // w_\d+, h_\d+ — width/height constraints.
    if let Some(rest) = seg.strip_prefix("w_")
        && rest.bytes().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    if let Some(rest) = seg.strip_prefix("h_")
        && rest.bytes().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    // c_\w+ — crop/fit mode.
    if let Some(rest) = seg.strip_prefix("c_")
        && !rest.is_empty()
        && rest.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return true;
    }
    // f_\w+ — format.
    if let Some(rest) = seg.strip_prefix("f_")
        && !rest.is_empty()
        && rest.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return true;
    }
    // q_\w+ — quality.
    if let Some(rest) = seg.strip_prefix("q_")
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b':')
    {
        return true;
    }
    // fl_\w+ — flags.
    if let Some(rest) = seg.strip_prefix("fl_")
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b':')
    {
        return true;
    }
    false
}

/// LocalPath maps a canonical URL to a slash-separated path relative to the
/// mirror root (out/<seedHost>/).
pub fn local_path(seed_host: &str, u: &url::Url, kind: Kind, reserved: &str) -> String {
    let reserved = if reserved.is_empty() {
        DEFAULT_RESERVED
    } else {
        reserved
    };
    let host = u.host_str().unwrap_or("");
    match kind {
        Kind::Asset => {
            let (dir, base) = split_asset(u);
            let base = apply_query(&base, u);
            let base = truncate_name(&base);
            join_clean(&[reserved, host, &dir, &base])
        }
        Kind::Page => {
            let dir = collapse_index(u.path().trim_matches('/'));
            let leaf = apply_query("index.html", u);
            if host.eq_ignore_ascii_case(seed_host) {
                join_clean(&[&dir, &leaf])
            } else {
                join_clean(&[host, &dir, &leaf])
            }
        }
    }
}

fn collapse_index(p: &str) -> String {
    for idx in &["index.html", "index.htm"] {
        if p == *idx {
            return String::new();
        }
        if let Some(rest) = p.strip_suffix(&format!("/{idx}")) {
            return rest.to_string();
        }
    }
    p.to_string()
}

fn split_asset(u: &url::Url) -> (String, String) {
    let clean = u.path().trim_matches('/');
    if clean.is_empty() {
        return (String::new(), "index".into());
    }
    if u.path().ends_with('/') {
        return (clean.to_string(), "index".into());
    }
    match clean.rfind('/') {
        Some(i) => (clean[..i].to_string(), clean[i + 1..].to_string()),
        None => (String::new(), clean.to_string()),
    }
}

/// Returns the file extension implied by a Content-Type header, including the
/// leading dot. Returns None when the type is unknown or the URL already has a
/// matching extension.
pub fn mime_to_ext(content_type: &str) -> Option<&'static str> {
    let ct = content_type.split(';').next().unwrap_or("").trim();
    match ct {
        "image/png" => Some(".png"),
        "image/jpeg" => Some(".jpg"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        "image/svg+xml" => Some(".svg"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some(".ico"),
        "image/bmp" => Some(".bmp"),
        "image/tiff" => Some(".tiff"),
        "text/css" => Some(".css"),
        "text/javascript" | "application/javascript" => Some(".js"),
        "text/html" => Some(".html"),
        "text/plain" => Some(".txt"),
        "application/json" => Some(".json"),
        "application/xml" | "text/xml" => Some(".xml"),
        "application/pdf" => Some(".pdf"),
        "application/zip" => Some(".zip"),
        "application/gzip" | "application/x-gzip" => Some(".gz"),
        "font/woff" => Some(".woff"),
        "font/woff2" => Some(".woff2"),
        "font/ttf" | "application/x-font-ttf" | "font/sfnt" => Some(".ttf"),
        "font/otf" | "application/x-font-opentype" => Some(".otf"),
        "video/mp4" => Some(".mp4"),
        "video/webm" => Some(".webm"),
        "audio/mpeg" => Some(".mp3"),
        "audio/ogg" => Some(".oga"),
        _ => None,
    }
}

/// apply_query folds a URL's query string into a filename as "__q-<hash>",
/// inserting it before the extension so the file keeps a sensible suffix.
fn apply_query(name: &str, u: &url::Url) -> String {
    let raw = u.query().unwrap_or("");
    if raw.is_empty() {
        return name.to_string();
    }
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let hash = format!("{:x}", hasher.finalize());
    let suffix = format!("__q-{}", &hash[..6]);
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{}{}{}", &name[..dot], suffix, &name[dot..]),
        _ => format!("{name}{suffix}"),
    }
}

/// Maximum number of bytes allowed in a single path component (filename) on
/// virtually every modern filesystem (NAME_MAX on Linux/macOS).
const NAME_MAX: usize = 255;

/// truncate_name clamps a leaf filename to at most NAME_MAX bytes while
/// preserving its extension and appending a short hash of the original name
/// (`__t-<hash>`) so that two distinct long names that would otherwise truncate
/// to the same stem still map to different files. Because this runs inside
/// local_path — the single contract shared by the asset writer and the HTML/CSS
/// rewriter — both sides agree on the truncated path automatically.
fn truncate_name(name: &str) -> String {
    if name.len() <= NAME_MAX {
        return name.to_string();
    }
    let mut hasher = Sha256::new();
    hasher.update(name.as_bytes());
    let hash = format!("{:x}", hasher.finalize());
    let tag = format!("__t-{}", &hash[..8]);

    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };

    // If the extension alone is absurdly long, drop it and keep only the tag so
    // the result still fits.
    if tag.len() + ext.len() >= NAME_MAX {
        let keep = NAME_MAX.saturating_sub(tag.len());
        let stem_kept = take_char_prefix(stem, keep);
        return format!("{stem_kept}{tag}");
    }

    let budget = NAME_MAX - tag.len() - ext.len();
    let stem_kept = take_char_prefix(stem, budget);
    format!("{stem_kept}{tag}{ext}")
}

/// Return the longest prefix of `s` that is at most `max` bytes and ends on a
/// UTF-8 char boundary.
fn take_char_prefix(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Rel returns the relative link from the directory of from_file to to_file,
/// both slash paths relative to the mirror root. The result always uses '/'.
///
/// Each path segment is percent-encoded per RFC 3986 so that any byte outside
/// the pchar set (e.g. %, space, non-ASCII) survives HTTP percent-decoding
/// when the browser fetches the rewritten URL from a plain file server.
pub fn rel(from_dir: &str, to_file: &str) -> String {
    let from_dir = clean_path(&format!("/{}", from_dir.trim_start_matches('/')));
    let to_file = clean_path(&format!("/{}", to_file.trim_start_matches('/')));
    let r = rel_path(&from_dir, &to_file);
    if r.is_empty() {
        return ".".into();
    }
    r.split('/')
        .map(encode_path_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// Percent-encode bytes in a URL path segment that are not valid pchar.
/// Fast-path: returns the segment unchanged when every byte is already valid.
fn encode_path_segment(seg: &str) -> std::borrow::Cow<'_, str> {
    let bytes = seg.as_bytes();
    if bytes.iter().all(|&b| is_pchar(b)) {
        return std::borrow::Cow::Borrowed(seg);
    }
    let mut out = String::with_capacity(seg.len());
    for &b in bytes {
        if is_pchar(b) {
            out.push(b as char);
        } else {
            out.push('%');
            const HEX: &[u8] = b"0123456789ABCDEF";
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    std::borrow::Cow::Owned(out)
}

/// RFC 3986 pchar: unreserved / pct-encoded / sub-delims / ":" / "@"
fn is_pchar(b: u8) -> bool {
    matches!(
        b,
        b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b'!'
            | b'$'
            | b'&'
            | b'\''
            | b'('
            | b')'
            | b'*'
            | b'+'
            | b','
            | b';'
            | b'='
            | b':'
            | b'@'
    )
}

fn rel_path(from_dir: &str, to_file: &str) -> String {
    let from: Vec<&str> = from_dir.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = to_file.split('/').filter(|s| !s.is_empty()).collect();
    let mut i = 0;
    while i < from.len() && i < to.len() && from[i] == to[i] {
        i += 1;
    }
    let mut out: Vec<&str> = vec![];
    out.extend(std::iter::repeat_n("..", from.len().saturating_sub(i)));
    out.extend(&to[i..]);
    out.join("/")
}

/// Dir returns the directory portion of a slash file path.
pub fn dir(file: &str) -> String {
    match file.rfind('/') {
        Some(i) => file[..i].to_string(),
        None => String::new(),
    }
}

/// join_clean joins path elements with '/', dropping empties.
fn join_clean(elems: &[&str]) -> String {
    let parts: Vec<&str> = elems
        .iter()
        .map(|e| e.trim_matches('/'))
        .filter(|e| !e.is_empty())
        .collect();
    parts.join("/")
}

fn last_segment(p: &str) -> &str {
    let p = p.trim_end_matches('/');
    match p.rfind('/') {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    /// Simulate an HTTP server's percent-decoding (matches srv's behavior).
    /// Decodes %XX → byte; passes non-% characters through; leaves invalid
    /// sequences (trailing %, % not followed by two hex digits) as-is.
    fn percent_decode_str(s: &str) -> String {
        if !s.contains('%') {
            return s.to_string();
        }
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%'
                && i + 2 < b.len()
                && let (Some(h), Some(l)) = (hex_val(b[i + 1]), hex_val(b[i + 2]))
            {
                out.push((h << 4) | l);
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(out)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }

    fn hex_val(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }

    #[test]
    fn test_parse_seed_bare_host() {
        let u = parse_seed("example.com", true, true, false).unwrap();
        assert_eq!(u.scheme(), "https");
        assert_eq!(u.host_str().unwrap(), "example.com");
        assert_eq!(u.path(), "/");
    }

    #[test]
    fn test_parse_seed_full_url() {
        let u = parse_seed("https://example.com/docs", true, true, false).unwrap();
        assert_eq!(u.scheme(), "https");
        assert_eq!(u.path(), "/docs");
    }

    #[test]
    fn test_strip_www_only_when_it_is_the_sole_subdomain() {
        let root = parse_seed("www.example.com", true, true, false).unwrap();
        assert_eq!(root.host_str(), Some("example.com"));

        let nested = parse_seed("www.foo.example.com", true, true, false).unwrap();
        assert_eq!(nested.host_str(), Some("www.foo.example.com"));
    }

    #[test]
    fn test_parse_seed_empty() {
        assert!(parse_seed("", true, true, false).is_err());
    }

    #[test]
    fn test_canonical_lowercases() {
        let u = parse_seed("HTTPS://Example.COM/Path", true, true, false).unwrap();
        assert_eq!(u.scheme(), "https");
        assert_eq!(u.host_str().unwrap(), "example.com");
        assert_eq!(u.path(), "/Path");
    }

    #[test]
    fn test_canonical_strips_fragment() {
        let u = parse_seed("https://example.com/page#section", true, true, false).unwrap();
        assert!(u.fragment().is_none());
    }

    #[test]
    fn test_canonical_strips_default_port() {
        let u = parse_seed("https://example.com:443/foo", true, true, false).unwrap();
        assert_eq!(u.port(), None);
    }

    #[test]
    fn test_normalize_rejects_javascript() {
        let base = parse_seed("https://example.com", true, true, false).unwrap();
        assert!(normalize(Some(&base), "javascript:void(0)", true, true).is_err());
    }

    #[test]
    fn test_normalize_rejects_fragment_only() {
        let base = parse_seed("https://example.com", true, true, false).unwrap();
        assert!(normalize(Some(&base), "#top", true, true).is_err());
    }

    #[test]
    fn test_normalize_absolute_url() {
        let base = parse_seed("https://example.com", true, true, false).unwrap();
        let u = normalize(Some(&base), "https://other.com/page", true, true).unwrap();
        assert_eq!(u.host_str().unwrap(), "other.com");
    }

    #[test]
    fn test_same_site_exact() {
        let seed = parse_seed("https://example.com", true, true, false).unwrap();
        let u = parse_seed("https://example.com/foo", true, true, false).unwrap();
        assert!(same_site(&seed, &u, &Subdomains::None));
        assert!(same_site(&seed, &u, &Subdomains::All));
    }

    #[test]
    fn test_same_site_different() {
        let seed = parse_seed("https://example.com", true, true, false).unwrap();
        let u = parse_seed("https://other.com", true, true, false).unwrap();
        assert!(!same_site(&seed, &u, &Subdomains::None));
        assert!(!same_site(&seed, &u, &Subdomains::All));
    }

    #[test]
    fn test_same_site_subdomain_allowed() {
        let seed = parse_seed("https://example.com", true, true, false).unwrap();
        let u = parse_seed("https://sub.example.com", true, true, false).unwrap();
        assert!(same_site(&seed, &u, &Subdomains::All));
    }

    #[test]
    fn test_same_site_subdomain_denied() {
        let seed = parse_seed("https://example.com", true, true, false).unwrap();
        let u = parse_seed("https://sub.example.com", true, true, false).unwrap();
        assert!(!same_site(&seed, &u, &Subdomains::None));
    }

    #[test]
    fn test_same_site_subdomain_some() {
        let seed = parse_seed("https://example.com", true, true, false).unwrap();
        let foo = parse_seed("https://foo.example.com", true, true, false).unwrap();
        let bar = parse_seed("https://bar.example.com", true, true, false).unwrap();
        let subfoo = parse_seed("https://sub.foo.example.com", true, true, false).unwrap();
        let other = parse_seed("https://other.example.com", true, true, false).unwrap();

        let list = Subdomains::Some(vec!["foo".into(), "bar".into()]);
        assert!(same_site(&seed, &foo, &list));
        assert!(same_site(&seed, &bar, &list));
        assert!(same_site(&seed, &subfoo, &list)); // subdomain of a listed prefix
        assert!(!same_site(&seed, &other, &list));
    }

    #[test]
    fn test_same_site_subdomain_never_goes_up() {
        // Seed is a subdomain — parent and sibling subdomains must never match.
        let seed = parse_seed("https://library.example.com", true, true, false).unwrap();
        let parent = parse_seed("https://example.com", true, true, false).unwrap();
        let sibling = parse_seed("https://blog.example.com", true, true, false).unwrap();
        let child = parse_seed("https://sub.library.example.com", true, true, false).unwrap();

        assert!(!same_site(&seed, &parent, &Subdomains::All));
        assert!(!same_site(&seed, &sibling, &Subdomains::All));
        assert!(same_site(&seed, &child, &Subdomains::All));
        assert!(same_site(&seed, &seed, &Subdomains::All));
    }

    #[test]
    fn test_ext() {
        let cases = [
            ("https://example.com/file.pdf?v=2", ".pdf"),
            ("https://example.com/a.PDF", ".PDF"),
            ("https://example.com/file", ""),
            ("https://example.com/a.b/file", ""),
            ("https://example.com/a.b/file.", "."),
            ("https://example.com/dir/", ""),
        ];
        for (url, expected) in cases {
            let u = url::Url::parse(url).unwrap();
            assert_eq!(ext(&u), expected, "ext({url})");
        }
    }

    #[test]
    fn test_ext_none() {
        let u = url::Url::parse("https://example.com/file").unwrap();
        assert_eq!(ext(&u), "");
    }

    #[test]
    fn test_original_image() {
        let transformed =
            url::Url::parse("https://example.com/cdn/shop/files/photo.jpg?v=7&width=2400").unwrap();
        assert_eq!(
            original_image(&transformed).unwrap().as_str(),
            "https://example.com/cdn/shop/files/photo.jpg?v=7"
        );
        let generic =
            url::Url::parse("https://images.example.net/render/photo?width=2400&quality=80")
                .unwrap();
        assert_eq!(
            original_image(&generic).unwrap().as_str(),
            "https://images.example.net/render/photo?quality=80"
        );
        let u = url::Url::parse("https://images.example.net/photo.jpg?w=1&width=2&v=3&width=4")
            .unwrap();
        assert_eq!(
            original_image(&u).unwrap().as_str(),
            "https://images.example.net/photo.jpg?w=1&v=3"
        );
        let unchanged =
            url::Url::parse("https://example.com/cdn/shop/files/photo.jpg?v=7").unwrap();
        assert!(original_image(&unchanged).is_none());
    }

    #[test]
    fn test_original_image_matches_only_width_key() {
        let u = url::Url::parse(
            "https://images.example.net/photo.jpg?max_width=2400&width=1200&width=2400",
        )
        .unwrap();
        assert_eq!(
            original_image(&u).unwrap().as_str(),
            "https://images.example.net/photo.jpg?max_width=2400"
        );
    }

    #[test]
    fn test_original_image_handles_semicolon_query_separator() {
        let u = url::Url::parse("https://shop.example/cdn/photo.jpg?amp;width=500&v=7").unwrap();
        assert_eq!(
            original_image(&u).unwrap().as_str(),
            "https://shop.example/cdn/photo.jpg?amp&v=7"
        );
    }

    #[test]
    fn test_likely_page_html() {
        let u = url::Url::parse("https://example.com/page").unwrap();
        assert!(likely_page(&u));
    }

    #[test]
    fn test_likely_page_pdf() {
        let u = url::Url::parse("https://example.com/doc.pdf").unwrap();
        assert!(!likely_page(&u));
    }

    #[test]
    fn test_local_path_page_root() {
        let u = parse_seed("https://example.com/", true, true, false).unwrap();
        let p = local_path("example.com", &u, Kind::Page, "_grab");
        assert_eq!(p, "index.html");
    }

    #[test]
    fn test_local_path_page_slash_page() {
        let u = url::Url::parse("https://example.com/about").unwrap();
        let p = local_path("example.com", &u, Kind::Page, "_grab");
        assert_eq!(p, "about/index.html");
    }

    #[test]
    fn test_local_path_page_index_collapse() {
        let u = url::Url::parse("https://example.com/docs/index.html").unwrap();
        let p = local_path("example.com", &u, Kind::Page, "_grab");
        assert_eq!(p, "docs/index.html");
    }

    #[test]
    fn test_local_path_asset() {
        let u = url::Url::parse("https://example.com/css/site.css").unwrap();
        let p = local_path("example.com", &u, Kind::Asset, "_grab");
        assert_eq!(p, "_grab/example.com/css/site.css");
    }

    #[test]
    fn test_local_path_asset_truncates_long_name() {
        // A leaf filename far exceeding NAME_MAX (255) must be clamped while
        // keeping its extension and gaining a `__t-<hash>` tag. Two distinct
        // long names must not collide.
        let stem = "x".repeat(600);
        let u1 = url::Url::parse(&format!("https://ex.com/p/{stem}.jpg")).unwrap();
        let u2 = url::Url::parse(&format!("https://ex.com/p/{stem}.png")).unwrap();
        let p1 = local_path("ex.com", &u1, Kind::Asset, "_grab");
        let p2 = local_path("ex.com", &u2, Kind::Asset, "_grab");
        let leaf1 = p1.rsplit('/').next().unwrap();
        let leaf2 = p2.rsplit('/').next().unwrap();
        assert!(leaf1.len() <= 255, "{}", leaf1.len());
        assert!(leaf2.len() <= 255, "{}", leaf2.len());
        assert!(leaf1.ends_with(".jpg"));
        assert!(leaf2.ends_with(".png"));
        assert!(leaf1.contains("__t-"));
        assert!(leaf2.contains("__t-"));
        assert_ne!(leaf1, leaf2);
        // Short names are untouched.
        let short = url::Url::parse("https://ex.com/p/short.jpg").unwrap();
        let ps = local_path("ex.com", &short, Kind::Asset, "_grab");
        assert_eq!(ps, "_grab/ex.com/p/short.jpg");
    }

    #[test]
    fn test_local_path_page_with_query() {
        let u = url::Url::parse("https://example.com/page?q=1").unwrap();
        let p = local_path("example.com", &u, Kind::Page, "_grab");
        assert!(p.starts_with("page/index__q-"));
        assert!(p.ends_with(".html"));
    }

    #[test]
    fn test_rel_same_dir() {
        let r = rel("about", "about/team/index.html");
        assert_eq!(r, "team/index.html");
    }

    #[test]
    fn test_rel_parent() {
        let r = rel("docs/api", "index.html");
        assert_eq!(r, "../../index.html");
    }

    #[test]
    fn test_rel_self() {
        let r = rel("", "index.html");
        assert_eq!(r, "index.html");
    }

    #[test]
    fn test_rel_percent_encoded_path_survives_http_decode() {
        // The real-world case: image URLs with %2F in path segments.
        let from = "2026/06/plate-transitional-period-mid-17th-century.html";
        let to = "_grab/image.canalblog.com/6Pp-2gaSW03JFtDqfm9lRnKj7w0=/filters:no_upscale()/image%2F1371349%2F20260619%2Fob_e149f6_19080.jpg";
        let r = rel(from, to);
        // Simulate HTTP percent-decoding (what srv does). After one decode
        // pass, the path must resolve back to the file on disk.
        let decoded = percent_decode_str(&r);
        assert_eq!(
            decoded,
            "../../../_grab/image.canalblog.com/6Pp-2gaSW03JFtDqfm9lRnKj7w0=/filters:no_upscale()/image%2F1371349%2F20260619%2Fob_e149f6_19080.jpg",
        );
        // Raw output: % in filename must be encoded as %25 so %2F → %252F.
        assert!(r.contains("%252F"), "expected %252F in output, got: {r}");
        assert!(
            !r.contains("%2F"),
            "bare %2F would be decoded to / by HTTP server"
        );
    }

    #[test]
    fn test_encode_path_segment_fast_path() {
        // Common path segments are all pchar — should avoid allocation.
        let cases = &[
            "index.html",
            "site.css",
            "logo-v2.png",
            "filters:no_upscale()",
            "6Pp-2gaSW03JFtDqfm9lRnKj7w0=",
            "..",
            ".",
            "_grab",
            "2026",
            "fonts.over-blog.com",
            "image.canalblog.com",
            "cdnjs.cloudflare.com",
            "hello_world~",
            "a!b$c&d'e(f)g*h+i,j;k=l:m@n",
        ];
        for seg in cases {
            let encoded = encode_path_segment(seg);
            assert!(
                matches!(encoded, std::borrow::Cow::Borrowed(_)),
                "segment {seg:?} should take the fast path"
            );
            assert_eq!(encoded.as_ref(), *seg);
        }
    }

    #[test]
    fn test_encode_path_segment_encodes_non_pchar() {
        // % is the primary non-pchar that appears in real paths.
        assert_eq!(encode_path_segment("image%2F1371349"), "image%252F1371349");
        // Space, control chars, non-ASCII should all be encoded.
        assert_eq!(encode_path_segment("hello world"), "hello%20world");
        assert_eq!(encode_path_segment("tab\there"), "tab%09here");
        assert_eq!(encode_path_segment("café"), "caf%C3%A9");
        // Mixed: only non-pchar bytes get encoded.
        assert_eq!(encode_path_segment("a%2Fb c"), "a%252Fb%20c");
    }

    #[test]
    fn test_rel_preserves_dot_dot_segments() {
        // .. segments must pass through unchanged (they're all pchar).
        let r = rel("a/b/c", "index.html");
        assert_eq!(r, "../../../index.html");
        let r = rel("", "a/b/c");
        assert_eq!(r, "a/b/c");
    }

    #[test]
    fn test_percent_decode_str_matches_srv_behavior() {
        // Passthrough when no %.
        assert_eq!(percent_decode_str("hello"), "hello");
        // Decodes valid %XX.
        assert_eq!(percent_decode_str("hello%20world"), "hello world");
        // %2F → / (this is what causes the mismatch with disk paths).
        assert_eq!(percent_decode_str("a%2Fb"), "a/b");
        // %25 → % (so %252F roundtrips back to %2F).
        assert_eq!(percent_decode_str("a%252Fb"), "a%2Fb");
        // Invalid sequences pass through.
        assert_eq!(percent_decode_str("100%"), "100%");
        assert_eq!(percent_decode_str("%ZZ"), "%ZZ");
        assert_eq!(percent_decode_str("%0"), "%0");
    }

    #[test]
    fn test_apply_query_preserves_extension() {
        let u = url::Url::parse("https://example.com/logo.png?v=3").unwrap();
        let name = apply_query("logo.png", &u);
        assert!(name.starts_with("logo__q-"));
        assert!(name.ends_with(".png"));
    }

    #[test]
    fn test_safe_raw_query_preserves_escapes() {
        let raw = "q=hello%20world";
        let safe = safe_raw_query(raw);
        assert_eq!(safe, "q=hello%20world");
    }

    #[test]
    fn test_safe_raw_query_encodes_spaces() {
        let raw = "q=hello world";
        let safe = safe_raw_query(raw);
        assert_eq!(safe, "q=hello%20world");
    }

    #[test]
    fn test_dir_with_path() {
        assert_eq!(dir("foo/bar/baz.html"), "foo/bar");
    }

    #[test]
    fn test_dir_no_slash() {
        assert_eq!(dir("index.html"), "");
    }

    #[test]
    fn test_substack_archive_page() {
        let archive = Url::parse("https://example.substack.com/archive").unwrap();
        assert!(substack_archive_page(&archive));
        let archive_slash = Url::parse("https://example.substack.com/archive/").unwrap();
        assert!(substack_archive_page(&archive_slash));
        let archive_sub = Url::parse("https://example.substack.com/archive/2024").unwrap();
        assert!(substack_archive_page(&archive_sub));
        // Not archive root.
        let article = Url::parse("https://example.substack.com/p/some-article").unwrap();
        assert!(!substack_archive_page(&article));
        let archival = Url::parse("https://example.substack.com/archival").unwrap();
        assert!(!substack_archive_page(&archival));
        let archive_cat = Url::parse("https://example.substack.com/archive-category").unwrap();
        assert!(!substack_archive_page(&archive_cat));
        // Non-substack host.
        let other = Url::parse("https://example.com/archive").unwrap();
        assert!(!substack_archive_page(&other));
    }

    #[test]
    fn test_disallowed_page() {
        let cases: &[(&str, bool)] = &[
            // Original segment-based patterns — now path-prefix matched
            ("https://example.com/cart", true),
            ("https://example.com/cart/", true),
            ("https://example.com/checkout", true),
            ("https://example.com/CHECKOUT", true),
            ("https://example.com/login", true),
            ("https://example.com/signin", true),
            ("https://example.com/signup", true),
            ("https://example.com/register", true),
            ("https://example.com/account", true),
            ("https://example.com/accounts", true),
            ("https://example.com/wishlist", true),
            ("https://example.com/search", true),
            ("https://example.com/basket", true),
            ("https://example.com/cdn-cgi/l/email-protection", true),
            ("https://example.com/cart?add=1", true),
            // Unaffected negative cases
            ("https://example.com/about", false),
            ("https://example.com/products/sword", false),
            ("https://example.com/", false),
            ("https://example.com", false),
            // Now matched: robots prefix semantics — /cart matches /cartography
            ("https://example.com/cartography", true),
            // ## begin shopify
            ("https://example.com/admin", true),
            ("https://example.com/admin/settings", true),
            ("https://example.com/shop/admin", true),
            ("https://example.com/orders", true),
            ("https://example.com/orders/123", true),
            ("https://example.com/services", true),
            ("https://example.com/services/login_with_shop", true),
            ("https://example.com/checkouts", true),
            ("https://example.com/checkouts/abc", true),
            ("https://example.com/recommendations/products", true),
            ("https://example.com/shop/recommendations/products", true),
            ("https://example.com/sf_foo", true),
            ("https://example.com/sf_redirect", true),
            ("https://example.com/collections/mens-sort_by-price", true),
            (
                "https://example.com/shop/collections/mens-sort_by-asc",
                true,
            ),
            ("https://example.com/collections/mens+accessories", true),
            (
                "https://example.com/shop/collections/mens+accessories",
                true,
            ),
            ("https://example.com/blogs/2024+page=2", true),
            ("https://example.com/shop/blogs/2024+page=2", true),
            // ## end shopify
            // Nested path matching via /*/ patterns
            ("https://example.com/products/cart", true),
            ("https://example.com/shop/checkout", true),
            ("https://example.com/my/account", true),
            ("https://example.com/store/accounts", true),
            ("https://example.com/store/services", true),
            ("https://example.com/api/orders", true),
            // Clean no-match
            ("https://example.com/sword", false),
            ("https://example.com/product", false),
            ("https://example.com/notadmin", false),
            ("https://example.com/blogs", false),
            ("https://example.com/collections/", false),
            ("https://example.com/x/logo.png", false),
            ("https://example.com/collections/mens", false),
            ("https://example.com/shop/collections/mens", false),
            ("https://example.com/blogs/2024", false),
            ("https://example.com/x/cart", true),
            ("https://example.com/x/cart1", true),
            // web-pixels
            (
                "https://example.com/web-pixels@6392291bw48edd0b4/sandbox/modern/products/pebble-lamp-vi",
                true,
            ),
            (
                "https://example.com/shop/web-pixels@abc123/sandbox.js",
                true,
            ),
            // customer authentication
            ("https://example.com/customer_authentication", true),
            ("https://example.com/customer_authentication/redirect", true),
            ("https://example.com/shop/customer_authentication", true),
            ("https://example.com/not-customer_authentication", false),
        ];
        for (url, expected) in cases {
            let u = Url::parse(url).unwrap();
            assert_eq!(
                disallowed_page(&u),
                *expected,
                "disallowed_page({url}) should be {expected}"
            );
        }
    }

    #[test]
    fn test_is_tracking_subdomain() {
        assert!(is_tracking_subdomain("pixel.wp.com"));
        assert!(is_tracking_subdomain("pixel.facebook.com"));
        assert!(is_tracking_subdomain("PIXEL.example.com"));
        assert!(is_tracking_subdomain("track.pixel.example.org"));
        assert!(!is_tracking_subdomain("example.com"));
        assert!(!is_tracking_subdomain("pixelperfect.com"));
        assert!(!is_tracking_subdomain("pixelated.co.uk"));
        assert!(!is_tracking_subdomain(""));
    }

    #[test]
    fn test_blacklisted_asset() {
        let favicon = Url::parse("https://example.com/favicon.ico").unwrap();
        assert!(blacklisted_asset(&favicon));

        let root_favicon = Url::parse("https://example.com/favicon.ico?v=2").unwrap();
        assert!(blacklisted_asset(&root_favicon));

        let other = Url::parse("https://example.com/logo.png").unwrap();
        assert!(!blacklisted_asset(&other));

        let path = Url::parse("https://example.com/images/favicon.ico").unwrap();
        assert!(blacklisted_asset(&path));

        let not_icon = Url::parse("https://example.com/").unwrap();
        assert!(!blacklisted_asset(&not_icon));

        let checkout_css =
            Url::parse("https://shop.example/cdn/shopifycloud/checkout-web/assets/app.css")
                .unwrap();
        assert!(is_shopify_checkout_web(&checkout_css));
        assert!(blacklisted_asset(&checkout_css));
        let checkout_js =
            Url::parse("https://shop.example/cdn/shopifycloud/checkout-web/app.js").unwrap();
        assert!(is_shopify_checkout_web(&checkout_js));
        let lookalike =
            Url::parse("https://shop.example/cdn/shopifycloud/checkout-web-extra/app.js").unwrap();
        assert!(!is_shopify_checkout_web(&lookalike));

        // Shopify web-pixels sandbox scripts.
        let web_pixels = Url::parse("https://example.com/web-pixels@6392291bw48edd0b4/sandbox/modern/products/pebble-lamp-vi").unwrap();
        assert!(blacklisted_asset(&web_pixels));
        let nested = Url::parse("https://example.com/shop/web-pixels@abc123/sandbox.js").unwrap();
        assert!(blacklisted_asset(&nested));
    }

    #[test]
    fn test_is_cdn_param_segment() {
        let cases = [
            ("w_424", true),
            ("w_1360", true),
            ("h_96", true),
            ("c_limit", true),
            ("c_fill", true),
            ("f_auto", true),
            ("f_webp", true),
            ("q_auto:good", true),
            ("q_auto:best", true),
            ("fl_progressive:steep", true),
            ("$s_!PB_O!", true),
            ("$s_!abc123!", true),
            ("w_", true),
            ("h_", true),
            ("c_", false),
            ("f_", false),
            ("q_", false),
            ("fl_", false),
            ("index.html", false),
            ("logo.png", false),
            ("p", false),
            ("some-article", false),
            ("", false),
            ("w_424,c_limit,f_webp", true),
            ("w_424,index.html", false),
        ];
        for (segment, expected) in cases {
            assert_eq!(
                is_cdn_param_segment(segment),
                expected,
                "is_cdn_param_segment({segment:?})"
            );
        }
    }

    #[test]
    fn test_blacklisted_asset_cdn_fragments() {
        // Bare CDN param on publication domain — blacklisted.
        let w_frag = Url::parse("https://wineterroirs.substack.com/w_424").unwrap();
        assert!(
            blacklisted_asset(&w_frag),
            "w_424 on pub domain should be blacklisted"
        );

        let c_frag = Url::parse("https://wineterroirs.substack.com/c_limit").unwrap();
        assert!(blacklisted_asset(&c_frag));

        let f_frag = Url::parse("https://wineterroirs.substack.com/f_auto").unwrap();
        assert!(blacklisted_asset(&f_frag));

        // Full CDN URL on publication domain (post-Fix-1 correctly joined URL) — also blacklisted.
        let full_cdn = Url::parse("https://wineterroirs.substack.com/w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg").unwrap();
        assert!(
            blacklisted_asset(&full_cdn),
            "full CDN URL on pub domain should be blacklisted"
        );

        // $s_ fragment on CDN host — blacklisted (missing source URL).
        let s_frag = Url::parse("https://substackcdn.com/image/fetch/$s_!PB_O!").unwrap();
        assert!(
            blacklisted_asset(&s_frag),
            "$s_ fragment on CDN host should be blacklisted"
        );

        // Real CDN URL on CDN host — NOT blacklisted.
        let real_cdn = Url::parse("https://substackcdn.com/image/fetch/w_1456,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg").unwrap();
        assert!(
            !blacklisted_asset(&real_cdn),
            "real CDN URL should NOT be blacklisted"
        );

        // Normal URLs — NOT blacklisted.
        let normal = Url::parse("https://example.com/images/photo.jpg").unwrap();
        assert!(!blacklisted_asset(&normal));
    }

    #[test]
    fn test_canonical_substack_cdn_dedup() {
        // Two different CDN variants of the same source image should
        // canonicalize to the same URL.
        let a = Url::parse("https://substackcdn.com/image/fetch/w_1456,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg").unwrap();
        let b = Url::parse("https://substackcdn.com/image/fetch/f_auto,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2FUUID_DIM.jpeg").unwrap();

        let ca = canonical(a.clone(), false, true, true);
        let cb = canonical(b.clone(), false, true, true);

        assert_eq!(
            ca, cb,
            "different CDN variants should canonicalize to the same URL"
        );
        assert!(
            ca.as_str().contains("substackcdn.com/image/fetch/"),
            "still a CDN URL"
        );
        assert!(
            ca.as_str().contains("substack-post-media.s3.amazonaws.com"),
            "source URL preserved"
        );

        // Non-Substack URLs are unaffected.
        let other = Url::parse("https://example.com/images/photo.jpg").unwrap();
        let co = canonical(other.clone(), false, true, true);
        assert_eq!(co, other, "non-CDN URL unchanged");
    }

    #[test]
    fn test_key_strips_trailing_slash() {
        let a = Url::parse("https://example.com/page").unwrap();
        let b = Url::parse("https://example.com/page/").unwrap();
        assert_eq!(key(&a), key(&b));
        assert_eq!(key(&a), "https://example.com/page");
    }

    #[test]
    fn test_key_preserves_root_slash() {
        let u = Url::parse("https://example.com/").unwrap();
        assert_eq!(key(&u), "https://example.com/");
    }

    #[test]
    fn test_key_preserves_no_path_slash() {
        // Url::parse("https://example.com") normalizes the path to "/",
        // so the serialized form always has a trailing slash for root paths.
        let u = Url::parse("https://example.com").unwrap();
        assert_eq!(u.path(), "/");
        assert_eq!(key(&u), "https://example.com/");
    }

    #[test]
    fn test_key_strips_trailing_slash_with_query() {
        let a = Url::parse("https://example.com/page/?q=1").unwrap();
        let b = Url::parse("https://example.com/page?q=1").unwrap();
        assert_eq!(key(&a), key(&b));
        assert!(key(&a).contains("page?q=1"));
        assert!(!key(&a).contains("/?"));
    }

    #[test]
    fn test_parse_seed_forms() {
        let u = parse_seed("example.com", true, true, false).unwrap();
        assert_eq!(
            (u.scheme(), u.host_str(), u.path()),
            ("https", Some("example.com"), "/")
        );
        let u = parse_seed("https://example.com/docs", true, true, false).unwrap();
        assert_eq!(u.path(), "/docs");
        assert_eq!(
            parse_seed("example.com", true, true, true).unwrap().scheme(),
            "http"
        );
        assert_eq!(
            parse_seed("https://example.com", true, true, true)
                .unwrap()
                .scheme(),
            "https"
        );
        assert_eq!(
            parse_seed("www.example.com", true, false, false)
                .unwrap()
                .host_str(),
            Some("www.example.com")
        );
    }

    #[test]
    fn test_parse_seed_rejects_empty_and_hostless() {
        for arg in ["", "   ", "ex ample.com", "https:example.com"] {
            assert!(parse_seed(arg, true, true, false).is_err(), "{arg:?}");
        }
        let error = parse_seed("file:///etc/passwd", true, true, false).unwrap_err();
        assert!(error.contains("no host"), "{error}");
    }

    #[test]
    fn test_url_parse_rejects_relative_references() {
        assert!(Url::parse("page.html").is_err());
        assert!(Url::parse("//example.com/page").is_err());
    }

    #[test]
    fn test_url_round_trips_canonical_forms() {
        for text in [
            "https://example.com/",
            "https://example.com/docs",
            "https://example.com:8443/x",
            "http://example.com/x?y=1#z",
            "https://sub.example.com/a/b/?c=1",
        ] {
            assert_eq!(Url::parse(text).unwrap().as_str(), text, "{text}");
        }
    }

    #[test]
    fn test_default_ports_are_dropped_for_scheme() {
        assert_eq!(Url::parse("http://example.com:80/x").unwrap().port(), None);
        assert_eq!(
            Url::parse("https://example.com:443/x").unwrap().port(),
            None
        );
        assert_eq!(
            Url::parse("https://example.com:8443/x").unwrap().port(),
            Some(8443)
        );
        assert_eq!(
            Url::parse("http://example.com:443/x").unwrap().port(),
            Some(443)
        );
    }

    #[test]
    fn test_http_urls_require_a_host() {
        assert_eq!(Url::parse("https:///x").unwrap().as_str(), "https://x/");
        let error = Url::parse("https://@/x").unwrap_err().to_string();
        assert!(error.contains("empty host"), "{error}");
        let error = Url::parse("https://:8080/x").unwrap_err().to_string();
        assert!(error.contains("empty host"), "{error}");
    }

    #[test]
    fn test_hosts_are_canonicalized() {
        let cases = [
            ("bücher.de", "xn--bcher-kva.de"),
            ("münchen.de", "xn--mnchen-3ya.de"),
            ("ex%61mple.com", "example.com"),
            ("127.1", "127.0.0.1"),
            ("2130706433", "127.0.0.1"),
            ("ＡＢＣ.com", "abc.com"),
        ];
        for (host, expected) in cases {
            let u = Url::parse(&format!("http://{host}/")).unwrap();
            assert_eq!(u.host_str(), Some(expected), "{host}");
        }
    }

    #[test]
    fn test_hosts_with_unsafe_or_malformed_names_are_rejected() {
        for host in [
            "1.2.3.4.5",
            "256.1.1.1",
            "a%20b.com",
            "%ff.com",
            "xn--",
            "a^b.com",
            "a|b.com",
        ] {
            assert!(
                Url::parse(&format!("http://{host}/")).is_err(),
                "{host:?}"
            );
        }
    }

    #[test]
    fn test_idna_host_is_punycoded() {
        let u = Url::parse("https://münchen.de/straße").unwrap();
        assert_eq!(u.host_str(), Some("xn--mnchen-3ya.de"));
        assert_eq!(u.path(), "/stra%C3%9Fe");
    }

    #[test]
    fn test_a_numeric_host_is_in_scope_for_its_canonical_spelling() {
        let seed = parse_seed("http://127.0.0.1/", true, true, false).unwrap();
        assert!(same_site(
            &seed,
            &Url::parse("http://127.1/").unwrap(),
            &Subdomains::All
        ));
    }

    #[test]
    fn test_input_whitespace_is_preprocessed() {
        assert_eq!(
            Url::parse("https://example.com/a\tb").unwrap().as_str(),
            "https://example.com/ab"
        );
        assert_eq!(
            Url::parse("https://example.com/a\nb").unwrap().as_str(),
            "https://example.com/ab"
        );
        assert_eq!(
            Url::parse("https://exa\tmple.com/x").unwrap().as_str(),
            "https://example.com/x"
        );
        assert_eq!(
            Url::parse(" \x00https://example.com/x\n").unwrap().as_str(),
            "https://example.com/x"
        );
        assert_eq!(
            Url::parse("https://example.com/a b").unwrap().as_str(),
            "https://example.com/a%20b"
        );
    }

    #[test]
    fn test_path_dot_segments_are_resolved_at_parse_time() {
        assert_eq!(
            Url::parse("https://example.com/a/b/../c").unwrap().path(),
            "/a/c"
        );
        assert_eq!(
            Url::parse("https://example.com/a/./b").unwrap().path(),
            "/a/b"
        );
        assert_eq!(
            Url::parse("https://example.com/a/b/../").unwrap().path(),
            "/a/"
        );
        assert_eq!(
            Url::parse("https://example.com/../../x").unwrap().path(),
            "/x"
        );
        assert_eq!(
            Url::parse("https://example.com/a/%2e%2e/b")
                .unwrap()
                .path(),
            "/b"
        );
    }

    #[test]
    fn test_dot_segment_ending_the_path_keeps_its_trailing_slash() {
        assert_eq!(
            Url::parse("https://example.com/a/b/..").unwrap().path(),
            "/a/"
        );
        assert_eq!(
            Url::parse("https://example.com/a/.").unwrap().path(),
            "/a/"
        );
        assert_eq!(
            Url::parse("https://example.com/a/..").unwrap().path(),
            "/"
        );
        assert_eq!(
            Url::parse("https://example.com/..").unwrap().path(),
            "/"
        );
        assert_eq!(
            Url::parse("https://example.com/a/%2e%2e")
                .unwrap()
                .path(),
            "/"
        );
        assert_eq!(
            Url::parse("https://example.com/a/.").unwrap().path(),
            Url::parse("https://example.com/a/./").unwrap().path()
        );
    }

    #[test]
    fn test_path_bytes_are_percent_encoded() {
        assert_eq!(
            Url::parse("https://example.com/a b/c").unwrap().path(),
            "/a%20b/c"
        );
        assert_eq!(
            Url::parse("https://example.com/café").unwrap().path(),
            "/caf%C3%A9"
        );
        assert_eq!(
            Url::parse("https://example.com/image%2F1371349")
                .unwrap()
                .path(),
            "/image%2F1371349"
        );
    }

    #[test]
    fn test_a_backslash_is_a_separator_before_the_query_only() {
        let base = parse_seed("https://example.com/a/b/c.html", true, true, false).unwrap();
        assert_eq!(
            normalize(Some(&base), "https://example.com/dir\\sub?x=1", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/dir/sub?x=1"
        );
        assert_eq!(
            normalize(Some(&base), "https://example.com/p.html?q=a\\b", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/p.html?q=a%5Cb"
        );
    }

    #[test]
    fn test_a_special_scheme_without_slashes_is_relative_to_the_base() {
        let base = parse_seed("https://example.com/a/b/c.html", true, true, false).unwrap();
        assert_eq!(
            normalize(Some(&base), "https:/about", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/about"
        );
        assert_eq!(
            normalize(Some(&base), "https:a/b", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/a/b/a/b"
        );
        assert_eq!(
            normalize(Some(&base), "https:?q=1", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/a/b/c.html?q=1"
        );
        assert_eq!(
            normalize(Some(&base), "http://other.com/x", true, true)
                .unwrap()
                .as_str(),
            "http://other.com/x"
        );
        assert_eq!(
            normalize(Some(&base), "https://other.com/x", true, true)
                .unwrap()
                .as_str(),
            "https://other.com/x"
        );
    }

    #[test]
    fn test_canonical_form() {
        let u = parse_seed("HTTPS://Example.COM/Path", true, true, false).unwrap();
        assert_eq!(
            (u.scheme(), u.host_str(), u.path()),
            ("https", Some("example.com"), "/Path")
        );
        let u = parse_seed("https://example.com/page#section", true, true, false).unwrap();
        assert!(u.fragment().is_none());
        let u = parse_seed("https://example.com:443/foo", true, true, false).unwrap();
        assert_eq!(u.port(), None);
        let u = parse_seed("https://example.com//a//b/./c/../", true, true, false).unwrap();
        assert_eq!(u.path(), "/a/b/");
        assert_eq!(
            parse_seed("https://example.com/docs/", true, true, false)
                .unwrap()
                .path(),
            "/docs/"
        );
        assert_eq!(
            parse_seed("https://example.com/docs", true, true, false)
                .unwrap()
                .path(),
            "/docs"
        );
        assert_eq!(
            parse_seed("https://example.com/p?", true, true, false)
                .unwrap()
                .query(),
            None
        );
        assert_eq!(
            parse_seed("https://example.com/p?a=1", true, true, false)
                .unwrap()
                .query(),
            Some("a=1")
        );
    }

    #[test]
    fn test_query_parameters_are_sorted_when_enabled() {
        let sorted_u = parse_seed("https://example.com/p?b=2&a=1", true, true, false).unwrap();
        assert_eq!(sorted_u.query(), Some("a=1&b=2"));
        let unsorted = parse_seed("https://example.com/p?b=2&a=1", false, true, false).unwrap();
        assert_eq!(unsorted.query(), Some("b=2&a=1"));
        let u = parse_seed("https://example.com/p?b=2&a=1&b=1", true, true, false).unwrap();
        assert_eq!(u.query(), Some("a=1&b=2&b=1"));
        let u = parse_seed("https://example.com/p?b&a=1", true, true, false).unwrap();
        assert_eq!(u.query(), Some("a=1&b"));
    }

    #[test]
    fn test_query_is_percent_encoded_but_keeps_sub_delimiters() {
        let u = parse_seed("https://example.com/p?q=a b&r=x/y?z", true, true, false).unwrap();
        assert_eq!(u.query(), Some("q=a%20b&r=x/y?z"));
    }

    #[test]
    fn test_normalize_relative_reference() {
        let base = parse_seed("https://example.com/docs/", true, true, false).unwrap();
        assert_eq!(
            normalize(Some(&base), "page.html", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/docs/page.html"
        );
        assert_eq!(
            normalize(Some(&base), "../x", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/x"
        );
        assert_eq!(
            normalize(Some(&base), "/root", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/root"
        );
        assert_eq!(
            normalize(Some(&base), "//other.com/p", true, true)
                .unwrap()
                .as_str(),
            "https://other.com/p"
        );
        assert_eq!(
            normalize(Some(&base), "?q=2", true, true)
                .unwrap()
                .as_str(),
            "https://example.com/docs/?q=2"
        );
    }

    #[test]
    fn test_normalize_absolute_reference() {
        let base = parse_seed("https://example.com", true, true, false).unwrap();
        let u = normalize(Some(&base), "HTTPS://EXAMPLE.COM/Path", true, true).unwrap();
        assert_eq!(
            (u.scheme(), u.host_str(), u.path()),
            ("https", Some("example.com"), "/Path")
        );
        let u = normalize(
            Some(&base),
            "https://other.com/page#section",
            true,
            true,
        )
        .unwrap();
        assert!(u.fragment().is_none());
    }

    #[test]
    fn test_normalize_without_base_rejects_relative() {
        assert!(normalize(None, "/page", true, true).is_err());
    }

    #[test]
    fn test_normalize_rejects_uncrawlable_references() {
        let base = parse_seed("https://example.com", true, true, false).unwrap();
        for reference in [
            "   ",
            "#top",
            "javascript:void(0)",
            "java\tscript:alert(1)",
            "ftp://example.com/x",
            "ws://example.com/x",
            "file:///etc/passwd",
        ] {
            assert!(
                normalize(Some(&base), reference, true, true).is_err(),
                "{reference:?}"
            );
        }
    }

    #[test]
    fn test_safe_raw_query_preserves_escapes_and_encodes_stray_bytes() {
        assert_eq!(safe_raw_query("q=%2f%2F"), "q=%2f%2F");
        assert_eq!(safe_raw_query("a%zz"), "a%25zz");
        assert_eq!(safe_raw_query("100%"), "100%25");
        assert_eq!(safe_raw_query("q=hello world"), "q=hello%20world");
        assert_eq!(safe_raw_query(""), "");
    }

    #[test]
    fn test_same_site() {
        let seed = parse_seed("https://example.com", true, true, false).unwrap();
        let same = parse_seed("https://example.com/foo", true, true, false).unwrap();
        let sub = parse_seed("https://sub.example.com", true, true, false).unwrap();
        let other = parse_seed("https://other.com", true, true, false).unwrap();
        assert!(same_site(&seed, &same, &Subdomains::None));
        assert!(same_site(&seed, &same, &Subdomains::All));
        assert!(same_site(&seed, &sub, &Subdomains::All));
        assert!(!same_site(&seed, &sub, &Subdomains::None));
        assert!(!same_site(&seed, &other, &Subdomains::None));
        assert!(!same_site(&seed, &other, &Subdomains::All));
    }

    #[test]
    fn test_same_registrable_domain_is_exact_host_match() {
        let seed = parse_seed("https://example.com", true, true, false).unwrap();
        let same = parse_seed("https://example.com/x", true, true, false).unwrap();
        let sub = parse_seed("https://cdn.example.com/x", true, true, false).unwrap();
        assert!(same_registrable_domain(&seed, &same));
        assert!(!same_registrable_domain(&seed, &sub));
    }

    #[test]
    fn test_in_scope_applies_prefix_and_excludes() {
        let seed = parse_seed("https://example.com", true, true, false).unwrap();
        let cfg = ScopeConfig {
            subdomains: Subdomains::All,
            scope_prefix: "/docs".to_owned(),
            exclude_paths: vec!["/private".to_owned()],
        };
        assert!(in_scope(
            &seed,
            &Url::parse("https://example.com/docs/a").unwrap(),
            &cfg
        ));
        assert!(!in_scope(
            &seed,
            &Url::parse("https://example.com/blog").unwrap(),
            &cfg
        ));
        assert!(!in_scope(
            &seed,
            &Url::parse("https://example.com/docs/private/x").unwrap(),
            &cfg
        ));
        assert!(!in_scope(
            &seed,
            &Url::parse("https://other.com/docs/a").unwrap(),
            &cfg
        ));
        let empty_exclude = ScopeConfig {
            subdomains: Subdomains::None,
            scope_prefix: String::new(),
            exclude_paths: vec![String::new()],
        };
        assert!(in_scope(
            &seed,
            &Url::parse("https://example.com/docs/a").unwrap(),
            &empty_exclude
        ));
    }

    #[test]
    fn test_traversal_direction() {
        let at = |path: &str| Url::parse(&format!("https://example.com{path}")).unwrap();
        assert_eq!(
            traversal_direction(&at("/a/b/"), &at("/a/b/c")),
            TraversalDirection::Down
        );
        assert_eq!(
            traversal_direction(&at("/a/b/"), &at("/a/b/c/d")),
            TraversalDirection::Down
        );
        assert_eq!(
            traversal_direction(&at("/a/b/"), &at("/a/b")),
            TraversalDirection::Same
        );
        assert_eq!(
            traversal_direction(&at("/a/b"), &at("/a/b")),
            TraversalDirection::Same
        );
        assert_eq!(
            traversal_direction(&at("/a/b/"), &at("/a")),
            TraversalDirection::Up
        );
        assert_eq!(
            traversal_direction(&at("/a/b/"), &at("/x")),
            TraversalDirection::Up
        );
        assert_eq!(
            traversal_direction(&at("/"), &at("/x")),
            TraversalDirection::Down
        );
        assert_eq!(
            traversal_direction(&at("/"), &at("/")),
            TraversalDirection::Same
        );
    }

    #[test]
    fn test_likely_page() {
        let cases = [
            ("https://example.com/page", true),
            ("https://example.com/page.HTML", true),
            ("https://example.com/doc.pdf", false),
            ("https://example.com/doc.PDF", false),
        ];
        for (url, expected) in cases {
            assert_eq!(likely_page(&Url::parse(url).unwrap()), expected, "{url}");
        }
    }

    #[test]
    fn test_binary_exts_contains_the_download_extensions() {
        let exts = binary_exts();
        for ext in [".pdf", ".zip", ".css", ".js", ".png", ".woff2"] {
            assert!(exts.contains(ext), "{ext}");
        }
        assert!(!exts.contains(".html"));
    }

    #[test]
    fn test_original_image_width_parameter_rules() {
        let u = Url::parse(
            "https://images.example.net/photo.jpg?max_width=2400&width=1200&width=2400",
        )
        .unwrap();
        assert_eq!(
            original_image(&u).unwrap().as_str(),
            "https://images.example.net/photo.jpg?max_width=2400"
        );
        let u = Url::parse("https://shop.example/cdn/photo.jpg?amp;width=500&v=7").unwrap();
        assert_eq!(
            original_image(&u).unwrap().as_str(),
            "https://shop.example/cdn/photo.jpg?amp&v=7"
        );
        assert!(
            original_image(&Url::parse("https://images.example.net/photo.jpg?width").unwrap())
                .is_none()
        );
        assert!(original_image(
            &Url::parse("https://images.example.net/photo.jpg?width&a=1").unwrap()
        )
        .is_none());
        let u =
            Url::parse("https://images.example.net/photo.jpg?a=1&width&width=2&b=3").unwrap();
        assert_eq!(
            original_image(&u).unwrap().as_str(),
            "https://images.example.net/photo.jpg?a=1&width&b=3"
        );
    }

    #[test]
    fn test_key() {
        let a = Url::parse("https://example.com/page").unwrap();
        let b = Url::parse("https://example.com/page/").unwrap();
        assert_eq!(key(&a), key(&b));
        assert_eq!(key(&a), "https://example.com/page");
        assert_eq!(key(&Url::parse("https://example.com/").unwrap()), "https://example.com/");
        let a = Url::parse("https://example.com/page/?q=1").unwrap();
        let b = Url::parse("https://example.com/page?q=1").unwrap();
        assert_eq!(key(&a), key(&b));
        assert!(key(&a).contains("page?q=1"));
        assert!(!key(&a).contains("/?"));
        assert_eq!(
            key(&Url::parse("https://example.com/?q=1").unwrap()),
            "https://example.com/?q=1"
        );
        assert_eq!(
            key(&Url::parse("https://example.com/a").unwrap()),
            "https://example.com/a"
        );
    }

    #[test]
    fn test_local_path_pages() {
        assert_eq!(
            local_path(
                "example.com",
                &parse_seed("https://example.com/", true, true, false).unwrap(),
                Kind::Page,
                "_grab"
            ),
            "index.html"
        );
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://example.com/about").unwrap(),
                Kind::Page,
                "_grab"
            ),
            "about/index.html"
        );
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://example.com/docs/index.html").unwrap(),
                Kind::Page,
                "_grab"
            ),
            "docs/index.html"
        );
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://example.com/docs/index.htm").unwrap(),
                Kind::Page,
                "_grab"
            ),
            "docs/index.html"
        );
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://example.com/index.html").unwrap(),
                Kind::Page,
                "_grab"
            ),
            "index.html"
        );
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://other.com/about").unwrap(),
                Kind::Page,
                "_grab"
            ),
            "other.com/about/index.html"
        );
        for url in [
            "https://example.com/a/b/..",
            "https://example.com/a/.",
            "https://example.com/a/b/../",
        ] {
            assert_eq!(
                local_path(
                    "example.com",
                    &Url::parse(url).unwrap(),
                    Kind::Page,
                    "_grab"
                ),
                "a/index.html",
                "{url}"
            );
        }
        let p = local_path(
            "example.com",
            &Url::parse("https://example.com/page?q=1").unwrap(),
            Kind::Page,
            "_grab",
        );
        assert!(p.starts_with("page/index__q-"));
        assert!(p.ends_with(".html"));
    }

    #[test]
    fn test_local_path_assets() {
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://example.com/css/site.css").unwrap(),
                Kind::Asset,
                "_grab"
            ),
            "_grab/example.com/css/site.css"
        );
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://example.com/").unwrap(),
                Kind::Asset,
                "_grab"
            ),
            "_grab/example.com/index"
        );
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://example.com/img/").unwrap(),
                Kind::Asset,
                "_grab"
            ),
            "_grab/example.com/img/index"
        );
        assert_eq!(
            local_path(
                "example.com",
                &Url::parse("https://cdn.example.com/x.js").unwrap(),
                Kind::Asset,
                "_grab"
            ),
            "_grab/cdn.example.com/x.js"
        );
        let p = local_path(
            "example.com",
            &Url::parse("https://example.com/thing?v=1").unwrap(),
            Kind::Asset,
            "_grab",
        );
        assert!(p.starts_with("_grab/example.com/thing__q-"));
        assert!(!p.rsplit('/').next().unwrap().split("__q-").next().unwrap().contains('.'));
    }

    #[test]
    fn test_local_path_falls_back_to_default_reserved_and_ignores_host_case() {
        let u = Url::parse("https://example.com/css/site.css").unwrap();
        assert_eq!(
            local_path("example.com", &u, Kind::Asset, ""),
            format!("{DEFAULT_RESERVED}/example.com/css/site.css")
        );
        let page = Url::parse("https://example.com/about").unwrap();
        assert_eq!(
            local_path("Example.COM", &page, Kind::Page, "_grab"),
            "about/index.html"
        );
    }

    #[test]
    fn test_truncate_name_keeps_the_result_within_name_max_for_long_extensions() {
        let u = Url::parse(&format!("https://ex.com/p/{}.{}", "x".repeat(10), "y".repeat(300)))
            .unwrap();
        let full = local_path("ex.com", &u, Kind::Asset, "_grab");
        let leaf = full.rsplit('/').next().unwrap();
        assert!(leaf.len() <= 255, "{}", leaf.len());
        let prefix = format!("{}__t-", "x".repeat(10));
        assert!(leaf.starts_with(&prefix), "{leaf}");
        let tag = &leaf[prefix.len()..];
        assert_eq!(tag.len(), 8, "{leaf}");
        assert!(
            tag.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "{leaf}"
        );
        assert!(!leaf.ends_with('y'));
    }

    #[test]
    fn test_rel() {
        assert_eq!(rel("about", "about/team/index.html"), "team/index.html");
        assert_eq!(rel("docs/api", "index.html"), "../../index.html");
        assert_eq!(rel("", "index.html"), "index.html");
        assert_eq!(rel("a/b/c", "index.html"), "../../../index.html");
        assert_eq!(rel("", "a/b/c"), "a/b/c");
        assert_eq!(rel("a//b", "a/b/c.html"), "c.html");
        assert_eq!(rel("/docs/", "/docs/api/index.html"), "api/index.html");
        assert_eq!(rel("docs", "docs"), ".");
        assert_eq!(rel("x", "a b/c.html"), "../a%20b/c.html");
        assert_eq!(rel("a b", "a b/c.html"), "c.html");
        assert_eq!(rel("x", "a\tb/c d.html"), "../a%09b/c%20d.html");
        assert_eq!(rel("x", "café.html"), "../caf%C3%A9.html");
    }

    #[test]
    fn test_dir() {
        let cases = [("foo/bar/baz.html", "foo/bar"), ("index.html", "")];
        for (file, expected) in cases {
            assert_eq!(dir(file), expected, "{file}");
        }
    }

    #[test]
    fn test_mime_to_ext() {
        assert_eq!(mime_to_ext("image/png"), Some(".png"));
        assert_eq!(mime_to_ext("text/html; charset=utf-8"), Some(".html"));
        assert_eq!(mime_to_ext("  application/json  "), Some(".json"));
        assert_eq!(mime_to_ext("font/woff2"), Some(".woff2"));
        assert_eq!(mime_to_ext("application/octet-stream"), None);
        assert_eq!(mime_to_ext("IMAGE/PNG"), None);
    }
}
