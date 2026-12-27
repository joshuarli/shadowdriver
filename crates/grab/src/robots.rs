// robots.txt parser and matcher. Opt-in via --robots; off by default.
// Built-in page disallow patterns (see urlx::PAGE_DISALLOW) are always
// enforced independently — they're not a substitute for robots.txt.

use std::time::Duration;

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
    if secs <= 0.0 {
        return None;
    }
    Some(Duration::from_secs_f64(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_allow_all() {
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
}
