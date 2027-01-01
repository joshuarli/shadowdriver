// robots.txt parser and matcher. Opt-in via --robots; off by default.
// Built-in page disallow patterns (see urlx::PAGE_DISALLOW) are always
// enforced independently — they're not a substitute for robots.txt.

use std::time::Duration;

use futures_lite::StreamExt as _;
use http_body_util::BodyExt as _;
use hyper::Request;
use hyper::header::LOCATION;
use url::Url;

use crate::http::{HttpClient, RequestBody};
use crate::runtime;

pub const MAX_BODY_BYTES: usize = 500 * 1024;
/// RFC 9309 section 2.3.1.2 asks crawlers to follow at least five.
const MAX_REDIRECTS: usize = 5;

#[derive(Debug)]
pub enum Fetched {
    Found { url: Url, matcher: Matcher },
    /// The server answered with an HTTP error status.
    Missing { url: Url, status: u16 },
    Failed { url: Url, error: String },
}

pub fn candidates(seed: &Url, http_only: bool) -> Vec<Url> {
    let mut url = seed.clone();
    url.set_path("/robots.txt");
    url.set_query(None);
    url.set_fragment(None);
    let with_scheme = |from: &str, to: &str| {
        url.as_str()
            .replacen(from, to, 1)
            .parse::<Url>()
            .unwrap_or_else(|_| url.clone())
    };
    if http_only {
        vec![with_scheme("https://", "http://")]
    } else if url.scheme() == "http" {
        vec![with_scheme("http://", "https://"), url]
    } else {
        vec![url]
    }
}

/// Fetches the policy from the first candidate that answers with one, and
/// otherwise returns the last candidate's outcome. An oversized policy is
/// an error because ignoring it would drop rules the site published.
pub async fn fetch(
    candidates: Vec<Url>,
    http_only: bool,
    user_agent: &str,
    timeout: Duration,
) -> Result<Fetched, String> {
    let client = HttpClient::new(timeout);
    let mut outcome = None;
    for candidate in candidates {
        let fetched = runtime::time::timeout(
            timeout,
            fetch_following_redirects(&client, &candidate, http_only, user_agent),
        )
        .await
        .unwrap_or_else(|()| {
            Ok(Fetched::Failed {
                url: candidate.clone(),
                error: "timed out".into(),
            })
        })?;
        match &fetched {
            Fetched::Found { .. } => return Ok(fetched),
            Fetched::Missing { url, status } => {
                tracing::debug!("robots.txt fetch returned HTTP {status} ({url})");
            }
            Fetched::Failed { url, error } => {
                tracing::debug!("robots.txt fetch failed ({url}): {error}");
            }
        }
        outcome = Some(fetched);
    }
    outcome.ok_or_else(|| "no robots.txt candidate".into())
}

async fn fetch_following_redirects(
    client: &HttpClient,
    start: &Url,
    http_only: bool,
    user_agent: &str,
) -> Result<Fetched, String> {
    let mut url = start.clone();
    for _ in 0..=MAX_REDIRECTS {
        let failed = |error: String| Ok(Fetched::Failed { url: url.clone(), error });
        let request = match Request::get(url.as_str())
            .header("user-agent", user_agent)
            .header("referer", "")
            .body(RequestBody::new())
        {
            Ok(request) => request,
            Err(error) => return failed(format!("build request: {error}")),
        };
        let response = match client.request(request).await {
            Ok(response) => response,
            Err(error) => return failed(error.to_string()),
        };
        let status = response.status();
        if status.is_redirection() {
            let next = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| url.join(value).ok());
            match next {
                Some(next) if next.scheme() == "http" || (next.scheme() == "https" && !http_only) => {
                    url = next;
                    continue;
                }
                _ => return failed(format!("HTTP {} without a usable location", status.as_u16())),
            }
        }
        if status.as_u16() >= 400 {
            return Ok(Fetched::Missing { url, status: status.as_u16() });
        }
        let mut stream = response.into_body().into_data_stream();
        let mut body = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(error) => return failed(format!("read body: {error}")),
            };
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err("robots.txt body exceeds limit".into());
            }
            body.extend_from_slice(&chunk);
        }
        let matcher = parse(&String::from_utf8_lossy(&body), "grab");
        return Ok(Fetched::Found { url, matcher });
    }
    Ok(Fetched::Failed {
        url,
        error: format!("more than {MAX_REDIRECTS} redirects"),
    })
}

/// Whether a `<meta name=... content=...>` pair requests nofollow.
pub(crate) fn meta_robots_nofollow(name: &str, content: &str) -> bool {
    name.eq_ignore_ascii_case("robots")
        && content
            .split(',')
            .map(str::trim)
            .any(|token| token.eq_ignore_ascii_case("nofollow"))
}

/// Whether page links discovered on a page may be enqueued.
pub(crate) fn should_enqueue_page_links(respect_robots: bool, meta_robots_nofollow: bool) -> bool {
    !(respect_robots && meta_robots_nofollow)
}

/// rule is one Allow or Disallow directive.
#[derive(Debug, Clone)]
struct Rule {
    pattern: String,
    allow: bool,
}

/// Matcher answers whether a path may be crawled for one user-agent group.
#[derive(Debug, Clone)]
pub struct Matcher {
    rules: Vec<Rule>,
    pub sitemaps: Vec<String>,
    pub crawl_delay: Duration,
}

/// AllowAll returns a Matcher that permits every path.
pub fn allow_all() -> Matcher {
    Matcher {
        rules: vec![],
        sitemaps: vec![],
        crawl_delay: Duration::ZERO,
    }
}

/// group accumulates the rules attached to a set of user-agent lines.
#[derive(Debug, Clone)]
struct Group {
    agents: Vec<String>,
    rules: Vec<Rule>,
    delay: Duration,
}

/// Parse reads robots.txt content and returns a Matcher for the given agent
/// token (e.g. "grab"). The most specific matching group is used, falling back
/// to the "*" group. Sitemaps are collected globally.
pub fn parse(data: &str, agent: &str) -> Matcher {
    let agent = agent.to_lowercase();
    let mut groups: Vec<Group> = vec![];
    let mut cur: Option<Group> = None;
    let mut sitemaps: Vec<String> = vec![];
    let mut started_rules = false;

    for line in data.lines() {
        let line = strip_comment(line);
        let Some((key, val)) = split_field(line) else {
            continue;
        };
        match key.to_lowercase().as_str() {
            "user-agent" => {
                if cur.is_none() || started_rules {
                    if let Some(g) = cur.take() {
                        groups.push(g);
                    }
                    cur = Some(Group {
                        agents: vec![],
                        rules: vec![],
                        delay: Duration::ZERO,
                    });
                    started_rules = false;
                }
                if let Some(ref mut g) = cur {
                    g.agents.push(val.to_lowercase());
                }
            }
            "allow" => {
                if let Some(ref mut g) = cur {
                    g.rules.push(Rule {
                        pattern: val.to_string(),
                        allow: true,
                    });
                    started_rules = true;
                }
            }
            "disallow" => {
                if let Some(ref mut g) = cur {
                    g.rules.push(Rule {
                        pattern: val.to_string(),
                        allow: false,
                    });
                    started_rules = true;
                }
            }
            "crawl-delay" => {
                if let Some(ref mut g) = cur {
                    if let Some(d) = parse_delay(val) {
                        g.delay = d;
                    }
                    started_rules = true;
                }
            }
            "sitemap" if !val.is_empty() => {
                sitemaps.push(val.to_string());
            }
            _ => {}
        }
    }
    if let Some(g) = cur {
        groups.push(g);
    }

    let mut m = Matcher {
        rules: vec![],
        sitemaps,
        crawl_delay: Duration::ZERO,
    };
    if let Some(g) = select_group(&groups, &agent) {
        m.rules = g.rules;
        m.crawl_delay = g.delay;
    }
    m
}

/// select_group picks the group whose agent best matches.
fn select_group(groups: &[Group], agent: &str) -> Option<Group> {
    let mut star: Option<Group> = None;
    let mut specific: Option<Group> = None;
    let mut best_len: isize = -1;

    for g in groups {
        for a in &g.agents {
            if a == "*" {
                star = Some(g.clone());
                continue;
            }
            if (agent.starts_with(a.as_str()) || agent.contains(a.as_str()))
                && a.len() as isize > best_len
            {
                best_len = a.len() as isize;
                specific = Some(g.clone());
            }
        }
    }
    specific.or(star)
}

/// Allowed reports whether path may be crawled. The longest matching rule wins;
/// on a tie, Allow beats Disallow. An empty Disallow means "allow everything".
pub fn allowed(matcher: &Matcher, path: &str) -> bool {
    let path = if path.is_empty() { "/" } else { path };
    let mut best_len: isize = -1;
    let mut best_allow = true;

    for r in &matcher.rules {
        if r.pattern.is_empty() {
            // Empty Disallow = allow all; empty Allow is a no-op.
            continue;
        }
        if match_pattern(&r.pattern, path) {
            let pl = r.pattern.len() as isize;
            if pl > best_len || (pl == best_len && r.allow) {
                best_len = pl;
                best_allow = r.allow;
            }
        }
    }
    if best_len < 0 {
        return true;
    }
    best_allow
}

/// matchPattern matches a robots path pattern against path, honouring '*'
/// (any run) and a trailing '$' (end anchor).
pub(crate) fn match_pattern(pattern: &str, path: &str) -> bool {
    let anchored = pattern.ends_with('$');
    let pattern = if anchored {
        &pattern[..pattern.len() - 1]
    } else {
        pattern
    };
    let segs: Vec<&str> = pattern.split('*').collect();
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
            continue;
        }
        match path[pos..].find(seg) {
            Some(idx) => pos += idx + seg.len(),
            None => return false,
        }
    }

    if anchored {
        let last = segs.iter().rev().find(|s| !s.is_empty());
        if let Some(last) = last
            && !path.ends_with(last)
        {
            return false;
        }
        // A pattern with no trailing wildcard must consume the whole path.
        if !pattern.ends_with('*') && pos != path.len() {
            return false;
        }
    }
    true
}

fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(i) => &line[..i],
        None => line,
    }
}

fn split_field(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let (key, val) = line.split_once(':')?;
    let key = key.trim();
    let val = val.trim();
    if key.is_empty() {
        return None;
    }
    Some((key, val))
}

fn parse_delay(val: &str) -> Option<Duration> {
    let secs: f64 = val.trim().parse().ok()?;
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    Duration::try_from_secs_f64(secs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_allowed() {
        let cases: &[(&str, &str, &str, bool)] = &[
            ("User-agent: *\nDisallow: /\n", "grab", "/", false),
            ("User-agent: *\nDisallow: /\n", "grab", "/anything", false),
            (
                "User-agent: *\nDisallow: /private\nAllow: /public\n",
                "grab",
                "/private",
                false,
            ),
            (
                "User-agent: *\nDisallow: /private\nAllow: /public\n",
                "grab",
                "/private/more",
                false,
            ),
            (
                "User-agent: *\nDisallow: /private\nAllow: /public\n",
                "grab",
                "/public",
                true,
            ),
            (
                "User-agent: *\nDisallow: /private\nAllow: /public\n",
                "grab",
                "/other",
                true,
            ),
            (
                "User-agent: *\nAllow: /foo/bar\nDisallow: /foo\n",
                "grab",
                "/foo/bar",
                true,
            ),
            (
                "User-agent: *\nAllow: /foo/bar\nDisallow: /foo\n",
                "grab",
                "/foo/baz",
                false,
            ),
            (
                "User-agent: google\nDisallow: /\nUser-agent: *\nAllow: /\n",
                "google",
                "/anything",
                false,
            ),
            (
                "User-agent: google\nDisallow: /\nUser-agent: *\nAllow: /\n",
                "grab",
                "/anything",
                true,
            ),
            (
                "User-agent: *\nDisallow: /*/private\n",
                "grab",
                "/a/private",
                false,
            ),
            (
                "User-agent: *\nDisallow: /*/private\n",
                "grab",
                "/foo/private/bar",
                false,
            ),
            (
                "User-agent: *\nDisallow: /*/private\n",
                "grab",
                "/public",
                true,
            ),
            ("User-agent: *\nDisallow: /tmp$\n", "grab", "/tmp", false),
            (
                "User-agent: *\nDisallow: /tmp$\n",
                "grab",
                "/tmp/file",
                true,
            ),
            ("User-agent: *\nDisallow:\n", "grab", "/", true),
            ("User-agent: *\nDisallow:\n", "grab", "/anything", true),
            (
                "User-agent: *\nDisallow: /private\nDisallow:\n",
                "grab",
                "/private",
                false,
            ),
            (
                "User-agent: *\nDisallow: /private\nDisallow:\n",
                "grab",
                "/public",
                true,
            ),
            ("User-agent: *\nDisallow: /\n", "grab", "", false),
            (
                "# header\nUser-agent: * # everything\nDisallow: /foo#bar\n",
                "grab",
                "/foo",
                false,
            ),
            (
                "# header\nUser-agent: * # everything\nDisallow: /foo#bar\n",
                "grab",
                "/foobar",
                false,
            ),
            (
                "User-agent: *\nDisallow\n\n: value\n   \nDisallow: /x\n",
                "grab",
                "/x",
                false,
            ),
            (
                "User-agent: *\nDisallow\n\n: value\n   \nDisallow: /x\n",
                "grab",
                "/other",
                true,
            ),
            ("User-agent: *\nDisallow: /x", "grab", "/x", false),
            (
                "User-agent: *\r\nDisallow: /x\r\n",
                "grab",
                "/x",
                false,
            ),
            ("User-agent: *\nDisallow: /x\n", "grab", "/x", false),
            (
                "User-agent: *\nDisallow: /search:old\n",
                "grab",
                "/search:old",
                false,
            ),
            (
                "User-agent: GOOGLEBOT\nDisallow: /\n",
                "GoogleBot",
                "/x",
                false,
            ),
            (
                "User-agent: GOOGLEBOT\nDisallow: /\n",
                "googlebot",
                "/x",
                false,
            ),
            (
                "User-agent: ra\nDisallow: /\nUser-agent: *\nAllow: /\n",
                "grab",
                "/x",
                false,
            ),
            (
                "User-agent: ra\nDisallow: /\nUser-agent: *\nAllow: /\n",
                "other",
                "/x",
                true,
            ),
            (
                "User-agent: grab\nAllow: /\nUser-agent: grabber\nDisallow: /\n",
                "grab",
                "/x",
                true,
            ),
            (
                "User-agent: grab\nAllow: /\nUser-agent: grabber\nDisallow: /\n",
                "grabber",
                "/x",
                false,
            ),
            (
                "User-agent: google\nDisallow: /\nUser-agent: *\nDisallow: /only\n",
                "grab",
                "/only",
                false,
            ),
            (
                "User-agent: google\nDisallow: /\nUser-agent: *\nDisallow: /only\n",
                "grab",
                "/other",
                true,
            ),
            (
                "User-agent: *\nDisallow: /a\nUser-agent: *\nDisallow: /b\n",
                "grab",
                "/a",
                true,
            ),
            (
                "User-agent: *\nDisallow: /a\nUser-agent: *\nDisallow: /b\n",
                "grab",
                "/b",
                false,
            ),
            (
                "User-agent: *\nDisallow: /same\nAllow: /same\n",
                "grab",
                "/same",
                true,
            ),
            (
                "User-agent: *\nAllow: /same\nDisallow: /same\n",
                "grab",
                "/same",
                true,
            ),
            (
                "Disallow: /\nAllow: /x\nSitemap: https://example.com/s.xml\n",
                "grab",
                "/anything",
                true,
            ),
        ];
        for (data, agent, path, expected) in cases {
            assert_eq!(
                allowed(&parse(data, agent), path),
                *expected,
                "allowed({data:?}, {agent:?}, {path:?})"
            );
        }
    }

    #[test]
    fn test_allow_all_permits_everything() {
        let m = allow_all();
        assert!(allowed(&m, "/anything"));
        assert!(allowed(&m, "/"));
    }

    #[test]
    fn test_disallow_slash() {
        let data = "User-agent: *\nDisallow: /\n";
        let m = parse(data, "grab");
        assert!(!allowed(&m, "/"));
        assert!(!allowed(&m, "/anything"));
    }

    #[test]
    fn test_allow_path() {
        let data = "User-agent: *\nDisallow: /private\nAllow: /public\n";
        let m = parse(data, "grab");
        assert!(!allowed(&m, "/private"));
        assert!(!allowed(&m, "/private/more"));
        assert!(allowed(&m, "/public"));
        assert!(allowed(&m, "/other"));
    }

    #[test]
    fn test_longer_rule_wins() {
        let data = "User-agent: *\nAllow: /foo/bar\nDisallow: /foo\n";
        let m = parse(data, "grab");
        assert!(allowed(&m, "/foo/bar"));
        assert!(!allowed(&m, "/foo/baz"));
    }

    #[test]
    fn test_specific_agent() {
        let data = "User-agent: google\nDisallow: /\nUser-agent: *\nAllow: /\n";
        let m = parse(data, "grab");
        assert!(allowed(&m, "/anything"));
        let m2 = parse(data, "google");
        assert!(!allowed(&m2, "/anything"));
    }

    #[test]
    fn test_wildcard_pattern() {
        let data = "User-agent: *\nDisallow: /*/private\n";
        let m = parse(data, "grab");
        assert!(!allowed(&m, "/a/private"));
        assert!(!allowed(&m, "/foo/private/bar"));
        assert!(allowed(&m, "/public"));
    }

    #[test]
    fn test_anchored_pattern() {
        let data = "User-agent: *\nDisallow: /tmp$\n";
        let m = parse(data, "grab");
        assert!(!allowed(&m, "/tmp"));
        assert!(allowed(&m, "/tmp/file"));
    }

    #[test]
    fn test_sitemap_collection() {
        let data = "Sitemap: https://example.com/sitemap.xml\nUser-agent: *\nDisallow:\n";
        let m = parse(data, "grab");
        assert_eq!(m.sitemaps, vec!["https://example.com/sitemap.xml"]);
    }

    #[test]
    fn test_parse_group_boundaries() {
        let shared = "User-agent: a\nUser-agent: b\nDisallow: /x\n";
        for agent in ["a", "b", "abc"] {
            assert!(!allowed(&parse(shared, agent), "/x"), "{agent}");
        }

        let split = "User-agent: a\nDisallow: /x\nUser-agent: b\nDisallow: /y\n";
        let a = parse(split, "a");
        assert_eq!(a.rules.len(), 1);
        assert_eq!((a.rules[0].pattern.as_str(), a.rules[0].allow), ("/x", false));
        let b = parse(split, "b");
        assert_eq!(b.rules.len(), 1);
        assert_eq!((b.rules[0].pattern.as_str(), b.rules[0].allow), ("/y", false));

        let delayed = "User-agent: a\nCrawl-delay: 5\nUser-agent: b\nDisallow: /x\n";
        let group_a = parse(delayed, "a");
        assert!(group_a.rules.is_empty());
        assert_eq!(group_a.crawl_delay, Duration::from_secs(5));
        let group_b = parse(delayed, "b");
        assert_eq!(group_b.rules.len(), 1);
        assert_eq!(
            (group_b.rules[0].pattern.as_str(), group_b.rules[0].allow),
            ("/x", false)
        );

        let orphan = parse(
            "Disallow: /\nAllow: /x\nSitemap: https://example.com/s.xml\n",
            "grab",
        );
        assert!(orphan.rules.is_empty());
        assert!(allowed(&orphan, "/anything"));
    }

    #[test]
    fn test_sitemaps_are_collected_across_groups() {
        let data = "Sitemap: https://example.com/a.xml\nUser-agent: a\nDisallow: /\nSitemap: https://example.com/b.xml\n";
        let matcher = parse(data, "a");
        assert_eq!(
            matcher.sitemaps,
            vec![
                "https://example.com/a.xml",
                "https://example.com/b.xml"
            ]
        );
        assert!(!allowed(&matcher, "/x"));

        let empty = parse("Sitemap:\nSitemap: https://example.com/a.xml\n", "grab");
        assert_eq!(empty.sitemaps, vec!["https://example.com/a.xml"]);
    }

    #[test]
    fn test_match_pattern() {
        let cases = [
            ("/private", "/private", true),
            ("/private", "/private/more", true),
            ("/private", "/pub", false),
            ("/*/private", "/a/private", true),
            ("/*/private", "/a/b/private", true),
            ("*/private", "/private", true),
            ("*", "/anything", true),
            ("*", "/", true),
            ("", "/anything", true),
            ("/tmp$", "/tmp", true),
            ("/tmp$", "/tmp/file", false),
            ("/foo*", "/foo", true),
            ("/foo*", "/foobar", true),
            ("/foo*$", "/foo", true),
            ("/foo*$", "/foobar", false),
            ("/foo*$", "/barfoo", false),
            ("/a*b*c$", "/axxbyyc", true),
            ("/a*b*c$", "/axxbyy", false),
            ("/private$", "/private/more", false),
            ("$", "", true),
            ("$", "/", false),
        ];
        for (pattern, path, expected) in cases {
            assert_eq!(
                match_pattern(pattern, path),
                expected,
                "match_pattern({pattern:?}, {path:?})"
            );
        }
    }

    #[test]
    fn test_crawl_delay_parses() {
        for value in ["1", "1.5", "0.25", " 2 ", "1e1", "0.1"] {
            let matcher = parse(&format!("User-agent: *\nCrawl-delay: {value}\n"), "grab");
            let secs: f64 = value.trim().parse().unwrap();
            assert_eq!(matcher.crawl_delay, Duration::from_secs_f64(secs), "{value}");
        }
    }

    #[test]
    fn test_crawl_delay_rejects_invalid_values() {
        for value in [
            "0", "-1", "-0.5", "abc", "1s", "", "nan", "inf", "-inf", "1e20", "1e999",
        ] {
            let matcher = parse(&format!("User-agent: *\nCrawl-delay: {value}\n"), "grab");
            assert_eq!(matcher.crawl_delay, Duration::ZERO, "{value:?}");
        }
    }

    #[test]
    fn test_crawl_delay_is_per_group() {
        let data = "User-agent: google\nCrawl-delay: 5\nUser-agent: *\nCrawl-delay: 1\n";
        assert_eq!(parse(data, "google").crawl_delay, Duration::from_secs(5));
        assert_eq!(parse(data, "grab").crawl_delay, Duration::from_secs(1));
    }

    #[test]
    fn test_meta_robots_nofollow() {
        let cases = [
            ("robots", "nofollow", true),
            ("ROBOTS", "NOFOLLOW", true),
            ("robots", "noindex, nofollow", true),
            ("robots", "noindex,  nofollow ", true),
            ("robots", " nofollow ", true),
            ("robots", "nofollow,nofollow", true),
            ("robots", "noindex", false),
            ("robots", "index, follow", false),
            ("robots", "nofollowx", false),
            ("robots", "", false),
            ("description", "nofollow", false),
            ("", "nofollow", false),
        ];
        for (name, content, expected) in cases {
            assert_eq!(
                meta_robots_nofollow(name, content),
                expected,
                "meta_robots_nofollow({name:?}, {content:?})"
            );
        }
    }

    #[test]
    fn test_should_enqueue_page_links_matrix() {
        assert!(!should_enqueue_page_links(true, true));
        assert!(should_enqueue_page_links(true, false));
        assert!(should_enqueue_page_links(false, true));
        assert!(should_enqueue_page_links(false, false));
    }
}
