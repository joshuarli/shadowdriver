use regex_lite::Regex;
use std::sync::LazyLock;

use crate::asset::RefSink;
use crate::urlx;

static URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"url\(\s*("[^"]*"|'[^']*'|[^)'"]*)\s*\)"#).unwrap());

static IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"@import\s+("[^"]*"|'[^']*')"#).unwrap());

static CUSTOM_PROPERTY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*--[A-Za-z0-9_-]+\s*:").unwrap());
static SCHEME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*:").unwrap());

pub fn anchor_custom_property_urls(css: &str, from_dir: &str) -> String {
    let encoded_dir = if from_dir.is_empty() {
        String::new()
    } else {
        let rel = urlx::rel("", &format!("{from_dir}/x"));
        rel.strip_suffix("/x").unwrap_or(&rel).to_string()
    };
    URL_RE
        .replace_all(css, |caps: &regex_lite::Captures| {
            let full = caps.get(0).unwrap();
            if !in_custom_property(css, full.start()) {
                return full.as_str().to_string();
            }
            let quoted = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let reference = unquote(quoted);
            if is_local(reference) || reference.starts_with('/') || SCHEME_RE.is_match(reference) {
                return full.as_str().to_string();
            }
            let joined_path = if encoded_dir.is_empty() {
                reference.to_string()
            } else {
                format!("{encoded_dir}/{reference}")
            };
            let joined = normalize_posix_path(&joined_path);
            if joined == ".." || joined.starts_with("../") {
                return full.as_str().to_string();
            }
            format!("url(\"/{}\")", escape_css_string(&joined))
        })
        .to_string()
}

fn in_custom_property(css: &str, position: usize) -> bool {
    let start = css[..position]
        .rfind(['{', '}', ';'])
        .map(|index| index + 1)
        .unwrap_or(0);
    CUSTOM_PROPERTY_RE.is_match(&css[start..position])
}

fn normalize_posix_path(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    if absolute {
        format!("/{}", parts.join("/"))
    } else if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// RewriteCSS rewrites url() and @import references in CSS, replacing each
/// external reference with its local filesystem path via the sink callback.
pub fn rewrite_css(
    css: &[u8],
    base: &url::Url,
    sink: &RefSink,
    sort_query: bool,
    strip_www: bool,
) -> Vec<u8> {
    let input = String::from_utf8_lossy(css);
    map_references(&input, |reference| {
        if is_local(reference) {
            return None;
        }
        resolve_ref(base, reference, sink, sort_query, strip_www)
    })
    .into_bytes()
}

/// Traverse the same CSS URL forms that the capture rewrite understands.
/// Finalization uses this to collect and rewrite already-local references, so
/// CSS URL knowledge does not fork into a third implementation.
pub(crate) fn map_references<F>(input: &str, mut map: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let imports = IMPORT_RE
        .replace_all(input, |caps: &regex_lite::Captures| {
            let quoted = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let reference = unquote(quoted);
            map(reference)
                .map(|replacement| format!("@import \"{}\"", escape_css_string(&replacement)))
                .unwrap_or_else(|| caps.get(0).unwrap().as_str().to_string())
        })
        .to_string();

    URL_RE
        .replace_all(&imports, |caps: &regex_lite::Captures| {
            let quoted = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let reference = unquote(quoted);
            map(reference)
                .map(|replacement| format!("url(\"{}\")", escape_css_string(&replacement)))
                .unwrap_or_else(|| caps.get(0).unwrap().as_str().to_string())
        })
        .to_string()
}

fn resolve_ref(
    base: &url::Url,
    raw: &str,
    sink: &RefSink,
    sort_query: bool,
    strip_www: bool,
) -> Option<String> {
    let u = urlx::normalize(Some(base), raw, sort_query, strip_www).ok()?;
    Some((sink)(u, urlx::Kind::Asset))
}

fn is_local(s: &str) -> bool {
    s.is_empty() || s.starts_with('#') || s.starts_with("data:")
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2 {
        let first = s.as_bytes()[0];
        let last = s.as_bytes()[s.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return &s[1..s.len() - 1];
        }
    }
    s
}

fn escape_css_string(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn test_sink() -> RefSink {
        Arc::new(|u: url::Url, _kind| -> String {
            if u.path().ends_with(".css") {
                "_grab/ex.com/css/site.css".into()
            } else if u.path().ends_with(".png") {
                "_grab/ex.com/img/logo.png".into()
            } else if u.path().ends_with(".woff2") {
                "_grab/ex.com/fonts/f.woff2".into()
            } else {
                format!("_grab/ex.com/{}", u.path().trim_matches('/'))
            }
        })
    }

    #[test]
    fn test_rewrite_css_rewrites_url_and_import_references() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        for css in [
            b"body { background: url(../img/logo.png); }".as_slice(),
            b"body { background: url(\"../img/logo.png\"); }".as_slice(),
        ] {
            let out = rewrite_css(css, &base, &test_sink(), true, true);
            assert!(
                String::from_utf8_lossy(&out).contains("_grab/ex.com/img/logo.png"),
                "got: {:?}",
                String::from_utf8_lossy(&out)
            );
        }

        let out = rewrite_css(b"@import \"other.css\";", &base, &test_sink(), true, true);
        assert!(
            String::from_utf8_lossy(&out).contains("_grab/ex.com/css/site.css"),
            "got: {:?}",
            String::from_utf8_lossy(&out)
        );

        let fonts = url::Url::parse("https://example.com/css/fonts.css").unwrap();
        let out = rewrite_css(
            b"@font-face { src: url(../fonts/f.woff2) format('woff2'); }",
            &fonts,
            &test_sink(),
            true,
            true,
        );
        assert!(
            String::from_utf8_lossy(&out).contains("_grab/ex.com/fonts/f.woff2"),
            "got: {:?}",
            String::from_utf8_lossy(&out)
        );
    }

    #[test]
    fn test_rewrite_css_leaves_untouched_references_verbatim() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        let cases: [(&[u8], &str); 2] = [
            (
                b"body { background: url(data:image/png;base64,ABC); }",
                "data:image/png;base64,ABC",
            ),
            (b"body { background: url(#gradient); }", "#gradient"),
        ];
        for (css, needle) in cases {
            let out = rewrite_css(css, &base, &test_sink(), true, true);
            let out = String::from_utf8_lossy(&out);
            assert!(out.contains(needle), "got: {out}");
        }
    }

    #[test]
    fn test_map_references_rewrites_import_and_url() {
        let mut seen = Vec::new();
        let out = map_references(
            "@import 'nested.css'; .x { background: url(../img/a.jpg?x=1#part) }",
            |reference| {
                seen.push(reference.to_string());
                if reference.ends_with("a.jpg?x=1#part") {
                    Some("../img/a.webp?x=1#part".into())
                } else {
                    None
                }
            },
        );
        assert_eq!(seen, ["nested.css", "../img/a.jpg?x=1#part"]);
        assert!(out.contains("@import 'nested.css'"), "got: {out}");
        assert!(out.contains("a.webp?x=1#part"), "got: {out}");
    }

    #[test]
    fn test_map_references_normalizes_rewritten_references() {
        let out = map_references("a { b: url( x.png ) } c { d: url(\"y.png\") }", |_| {
            Some("local.png".into())
        });
        assert_eq!(
            out,
            "a { b: url(\"local.png\") } c { d: url(\"local.png\") }"
        );
    }

    #[test]
    fn test_map_references_escapes_replacements() {
        let out = map_references("a { b: url(x.png) }", |_| Some("we\"ird\\p.png".into()));
        assert_eq!(out, "a { b: url(\"we\\\"ird\\\\p.png\") }");
    }

    #[test]
    fn test_map_references_import_is_rewritten_before_url() {
        let out = map_references("@import 'u(rl.jpg)';", |reference| {
            Some(format!("[{reference}]"))
        });
        assert_eq!(out, "@import \"[u(rl.jpg)]\";");
    }

    #[test]
    fn test_rewrite_css_decodes_invalid_utf8_lossily() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        let out = rewrite_css(
            b"/* \xff */ body { background: url(a.png) }",
            &base,
            &test_sink(),
            true,
            true,
        );
        assert!(
            out.windows(3).any(|window| window == b"\xef\xbf\xbd"),
            "got: {:?}",
            String::from_utf8_lossy(&out)
        );
    }

    #[test]
    fn test_rewrite_css_reports_the_resolved_url_to_the_sink() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&calls);
        let sink: RefSink = Arc::new(move |u: url::Url, kind: urlx::Kind| {
            let kind = match kind {
                urlx::Kind::Asset => "ASSET",
                urlx::Kind::Page => "PAGE",
            };
            recorded.lock().unwrap().push(format!("{kind}:{u}"));
            "local.png".into()
        });
        let out = rewrite_css(b"body { background: url(a.png) }", &base, &sink, true, true);
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            ["ASSET:https://example.com/css/a.png"]
        );
        assert_eq!(
            String::from_utf8_lossy(&out),
            "body { background: url(\"local.png\") }"
        );
    }

    #[test]
    fn test_is_local() {
        let cases = [
            ("", true),
            ("#gradient", true),
            ("data:image/png;base64,ABC", true),
            ("a.png", false),
            ("/a.png", false),
        ];
        for (reference, expected) in cases {
            assert_eq!(is_local(reference), expected, "is_local({reference:?})");
        }
    }

    #[test]
    fn test_unquote() {
        let cases = [
            ("  'a.png'  ", "a.png"),
            ("\"a.png\"", "a.png"),
            ("a.png", "a.png"),
            ("'a.png", "'a.png"),
            ("''", ""),
        ];
        for (quoted, expected) in cases {
            assert_eq!(unquote(quoted), expected, "unquote({quoted:?})");
        }
    }

    #[test]
    fn test_escape_css_string() {
        assert_eq!(escape_css_string("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
        assert_eq!(escape_css_string("plain"), "plain");
        assert_eq!(escape_css_string("it's"), "it's");
    }

    #[test]
    fn test_custom_property_urls_are_anchored_at_the_mirror_root() {
        let css = ":root { --arrow: url(\"../../_grab/ex.com/t/26/assets/arrow.png\"); --n: 1 }\n.a { --bg:url(x%20y.png) center; background: url(\"../img/logo.png\") }\n.b { --data: url(data:image/png;base64,AA); --abs: url(/already.png); --remote: url(https://cdn.test/a.png) }\n";
        assert_eq!(
            anchor_custom_property_urls(css, "pages/press"),
            ":root { --arrow: url(\"/_grab/ex.com/t/26/assets/arrow.png\"); --n: 1 }\n.a { --bg:url(\"/pages/press/x%20y.png\") center; background: url(\"../img/logo.png\") }\n.b { --data: url(data:image/png;base64,AA); --abs: url(/already.png); --remote: url(https://cdn.test/a.png) }\n"
        );
        assert_eq!(
            anchor_custom_property_urls("a { --x: url(\"../../../up.png\") }", "one"),
            "a { --x: url(\"../../../up.png\") }"
        );
        assert_eq!(
            anchor_custom_property_urls("a { --x: url(\"p.png\") }", ""),
            "a { --x: url(\"/p.png\") }"
        );
    }

    #[test]
    fn test_rewrite_url() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        let css = b"body { background: url(../img/logo.png); }";
        let out = rewrite_css(css, &base, &test_sink(), true, true);
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("_grab/ex.com/img/logo.png"));
    }

    #[test]
    fn test_rewrite_url_quoted() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        let css = b"body { background: url(\"../img/logo.png\"); }";
        let out = rewrite_css(css, &base, &test_sink(), true, true);
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("_grab/ex.com/img/logo.png"));
    }

    #[test]
    fn test_rewrite_import() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        let css = b"@import \"other.css\";";
        let out = rewrite_css(css, &base, &test_sink(), true, true);
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("_grab/ex.com/css/site.css"));
    }

    #[test]
    fn test_skip_data_url() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        let css = b"body { background: url(data:image/png;base64,ABC); }";
        let out = rewrite_css(css, &base, &test_sink(), true, true);
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("data:image/png;base64,ABC"));
    }

    #[test]
    fn test_skip_fragment() {
        let base = url::Url::parse("https://example.com/css/site.css").unwrap();
        let css = b"body { background: url(#gradient); }";
        let out = rewrite_css(css, &base, &test_sink(), true, true);
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("#gradient"));
    }

    #[test]
    fn test_font_face() {
        let base = url::Url::parse("https://example.com/css/fonts.css").unwrap();
        let css = b"@font-face { src: url(../fonts/f.woff2) format('woff2'); }";
        let out = rewrite_css(css, &base, &test_sink(), true, true);
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("_grab/ex.com/fonts/f.woff2"));
    }

    #[test]
    fn map_references_covers_import_and_url_without_changing_descriptors() {
        let mut seen = Vec::new();
        let out = map_references(
            "@import 'nested.css'; .x { background: url(../img/a.jpg?x=1#part) }",
            |reference| {
                seen.push(reference.to_string());
                if reference.ends_with("a.jpg?x=1#part") {
                    Some("../img/a.webp?x=1#part".into())
                } else {
                    None
                }
            },
        );
        assert_eq!(seen, ["nested.css", "../img/a.jpg?x=1#part"]);
        assert!(out.contains("@import 'nested.css'"));
        assert!(out.contains("a.webp?x=1#part"));
    }

    #[test]
    fn custom_property_urls_are_anchored_to_the_mirror_root() {
        let css = ".x { --bg: url(../img/a.png); background: var(--bg); }
.y { --ext: url(https://cdn.test/a.png); --abs: url(/a.png); --data: url(data:image/png;base64,AA); }
.z { --climb: url(../../../../far.png); }";
        let out = anchor_custom_property_urls(css, "_grab/site/css");
        assert!(out.contains("--bg: url(\"/_grab/site/img/a.png\")"), "{out}");
        assert!(out.contains("--ext: url(https://cdn.test/a.png)"), "{out}");
        assert!(out.contains("--abs: url(/a.png)"), "{out}");
        assert!(out.contains("--data: url(data:image/png;base64,AA)"), "{out}");
        assert!(out.contains("--climb: url(../../../../far.png)"), "{out}");
        assert!(out.contains("background: var(--bg)"), "{out}");
    }
}
