//! Offline reference audit for an existing mirror tree.
//!
//! `grab check` walks saved HTML/CSS files on disk and classifies every
//! reference as local, remote, ignored, or mirror-root escaping. Remote
//! references are excluded from the CLI audit unless explicitly requested;
//! finalization reuses the full set of rules for its integrity report.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use lol_html::html_content::Element;
use lol_html::{RewriteStrSettings, element, rewrite_str};

use crate::asset::{css, html};
use crate::seen::CapturedResource;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    pub containing_file: String,
    pub reference_class: &'static str,
    pub raw_reference: String,
    pub resolved_target: Option<String>,
    pub reason: &'static str,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ReferenceInventory {
    pub local_targets: BTreeSet<String>,
    pub broken: Vec<Violation>,
    pub remote_resources: Vec<Violation>,
    pub external_navigation: Vec<Violation>,
}

#[derive(Debug, Clone)]
pub(crate) struct CheckReport {
    pub files_checked: usize,
    pub inventory: ReferenceInventory,
    pub visual_only: bool,
}

impl CheckReport {
    pub(crate) fn broken_local_references(&self) -> usize {
        self.inventory.broken.len()
    }

    pub(crate) fn remote_resource_dependencies(&self) -> usize {
        self.inventory.remote_resources.len()
    }

    pub(crate) fn external_navigation_links(&self) -> usize {
        self.inventory.external_navigation.len()
    }

    pub(crate) fn has_findings(&self) -> bool {
        self.broken_local_references() > 0
            || self.remote_resource_dependencies() > 0
            || self.external_navigation_links() > 0
    }
}

#[derive(Debug, Clone)]
struct RawReference {
    class: &'static str,
    raw: String,
    navigation: bool,
    visual: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ResolvedReference {
    Local { path: String, suffix: String },
    Remote,
    Ignored,
    EscapesRoot,
}

pub(crate) fn check(root: &Path) -> Result<CheckReport, String> {
    check_with_options(root, false, true)
}

/// Audits a mirror, optionally treating remote resource and navigation URLs as
/// findings. The default `grab check` mode is local-only so ordinary external
/// links do not make a mirror fail its locality audit. `visual_only` keeps
/// only references that can affect rendered appearance or visible embedded
/// media.
pub(crate) fn check_with_options(
    root: &Path,
    include_remote_links: bool,
    visual_only: bool,
) -> Result<CheckReport, String> {
    if !root.is_dir() {
        return Err(format!(
            "{}: expected mirror root directory",
            root.display()
        ));
    }
    let mut files = Vec::new();
    collect_textual_files(root, root, &mut files)?;
    let known = walk_files(root)?;
    let mut inventory = ReferenceInventory::default();
    for relative in &files {
        let path = root.join(relative);
        let input = fs::read_to_string(&path)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        let references = if is_html_path(relative) {
            collect_html_references(&input)?
        } else {
            collect_css_references(&input)
        };
        for reference in references {
            record_reference(
                root,
                &known,
                relative,
                reference,
                include_remote_links,
                visual_only,
                &mut inventory,
            );
        }
    }
    inventory = deduplicate_inventory(inventory);
    Ok(CheckReport {
        files_checked: files.len(),
        inventory,
        visual_only,
    })
}

pub(crate) fn inspect_resources(
    root: &Path,
    resources: &[CapturedResource],
) -> Result<ReferenceInventory, String> {
    let known: BTreeSet<String> = resources
        .iter()
        .map(|resource| resource.local_path.clone())
        .collect();
    let mut inventory = ReferenceInventory::default();
    for resource in resources {
        if !is_textual_resource(resource) {
            continue;
        }
        let path = mirror_file(root, &resource.local_path)?;
        let input = fs::read_to_string(&path)
            .map_err(|error| format!("read final integrity file {}: {error}", path.display()))?;
        let references = if is_html_resource(resource) {
            collect_html_references(&input)?
        } else {
            collect_css_references(&input)
        };
        for reference in references {
            record_reference(
                root,
                &known,
                &resource.local_path,
                reference,
                true,
                false,
                &mut inventory,
            );
        }
    }
    Ok(inventory)
}

pub(crate) fn print_check(report: &CheckReport, verbose: bool) {
    if verbose {
        print_violations(&report.inventory.broken, false);
        print_violations(&report.inventory.remote_resources, false);
        print_violations(&report.inventory.external_navigation, true);
    }
    println!(
        "{}: {} files checked, {} broken local reference{}, {} remote resource dependenc{}, {} remote navigation link{}",
        if report.visual_only {
            "Check (visual only)"
        } else {
            "Check"
        },
        report.files_checked,
        report.broken_local_references(),
        plural(report.broken_local_references()),
        report.remote_resource_dependencies(),
        if report.remote_resource_dependencies() == 1 {
            "y"
        } else {
            "ies"
        },
        report.external_navigation_links(),
        plural(report.external_navigation_links()),
    );
}

fn deduplicate_inventory(inventory: ReferenceInventory) -> ReferenceInventory {
    ReferenceInventory {
        local_targets: inventory.local_targets,
        broken: deduplicate_violations(&inventory.broken, true),
        remote_resources: deduplicate_violations(&inventory.remote_resources, false),
        external_navigation: deduplicate_violations(&inventory.external_navigation, false),
    }
}

fn deduplicate_violations(violations: &[Violation], by_target: bool) -> Vec<Violation> {
    let mut seen = BTreeSet::new();
    violations
        .iter()
        .filter(|violation| {
            let key = if by_target {
                violation
                    .resolved_target
                    .clone()
                    .unwrap_or_else(|| format!("{}:{}", violation.reason, violation.raw_reference))
            } else {
                format!("{}:{}", violation.reason, violation.raw_reference)
            };
            seen.insert(key)
        })
        .cloned()
        .collect()
}

fn print_violations(violations: &[Violation], navigation: bool) {
    for violation in violations {
        println!("{}", violation.containing_file);
        if navigation {
            println!("WARN");
            println!("remote navigation    {}", violation.raw_reference);
        } else {
            println!("FAIL");
            println!(
                "failure              {}: {}",
                violation.reason, violation.raw_reference
            );
        }
        if let Some(target) = &violation.resolved_target {
            println!("resolved target      {target}");
        }
        println!("reference class      {}", violation.reference_class);
        println!();
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn collect_textual_files(
    root: &Path,
    directory: &Path,
    files: &mut Vec<String>,
) -> Result<(), String> {
    for entry in
        fs::read_dir(directory).map_err(|error| format!("read {}: {error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("read {} entry: {error}", directory.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("read {} type: {error}", path.display()))?;
        if file_type.is_dir() {
            collect_textual_files(root, &path, files)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let relative = relative_path(root, &path)?;
        if is_html_path(&relative) || is_css_path(&relative) {
            files.push(relative);
        }
    }
    files.sort();
    Ok(())
}

fn walk_files(root: &Path) -> Result<BTreeSet<String>, String> {
    let mut files = BTreeSet::new();
    collect_all_files(root, root, &mut files)?;
    Ok(files)
}

fn collect_all_files(
    root: &Path,
    directory: &Path,
    files: &mut BTreeSet<String>,
) -> Result<(), String> {
    for entry in
        fs::read_dir(directory).map_err(|error| format!("read {}: {error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("read {} entry: {error}", directory.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("read {} type: {error}", path.display()))?;
        if file_type.is_dir() {
            collect_all_files(root, &path, files)?;
        } else if file_type.is_file() {
            files.insert(relative_path(root, &path)?);
        }
    }
    Ok(())
}

fn relative_path(root: &Path, path: &Path) -> Result<String, String> {
    path.strip_prefix(root)
        .map_err(|error| {
            format!(
                "strip {} prefix from {}: {error}",
                root.display(),
                path.display()
            )
        })?
        .to_str()
        .map(|path| path.replace('\\', "/"))
        .ok_or_else(|| format!("{} is not valid UTF-8", path.display()))
}

fn record_reference(
    root: &Path,
    known: &BTreeSet<String>,
    containing_file: &str,
    reference: RawReference,
    include_remote_links: bool,
    visual_only: bool,
    inventory: &mut ReferenceInventory,
) {
    if visual_only && !reference.visual {
        return;
    }
    match resolve_reference(containing_file, &reference.raw) {
        ResolvedReference::Ignored => {}
        ResolvedReference::Remote => {
            if !include_remote_links {
                return;
            }
            let violation = Violation {
                containing_file: containing_file.to_string(),
                reference_class: reference.class,
                raw_reference: reference.raw,
                resolved_target: None,
                reason: if reference.navigation {
                    "remote-navigation-link"
                } else {
                    "remote-resource-dependency"
                },
            };
            if reference.navigation {
                inventory.external_navigation.push(violation);
            } else {
                inventory.remote_resources.push(violation);
            }
        }
        ResolvedReference::EscapesRoot => inventory.broken.push(Violation {
            containing_file: containing_file.to_string(),
            reference_class: reference.class,
            raw_reference: reference.raw,
            resolved_target: None,
            reason: "reference-escapes-mirror-root",
        }),
        ResolvedReference::Local { path, .. } => {
            let target = known_target(&path, known);
            inventory
                .local_targets
                .insert(target.clone().unwrap_or(path.clone()));
            let exists = target
                .as_deref()
                .and_then(|target| mirror_file(root, target).ok())
                .is_some_and(|target| target.is_file());
            if !exists {
                inventory.broken.push(Violation {
                    containing_file: containing_file.to_string(),
                    reference_class: reference.class,
                    raw_reference: reference.raw,
                    resolved_target: target.or(Some(path)),
                    reason: "missing-or-untracked-local-target",
                });
            }
        }
    }
}

fn known_target(path: &str, known: &BTreeSet<String>) -> Option<String> {
    if known.contains(path) {
        return Some(path.to_string());
    }
    let directory = path.trim_matches('/');
    let index = if directory.is_empty() {
        "index.html".to_string()
    } else {
        format!("{directory}/index.html")
    };
    known.contains(&index).then_some(index)
}

fn collect_css_references(input: &str) -> Vec<RawReference> {
    let references = Rc::new(RefCell::new(Vec::new()));
    let captured = Rc::clone(&references);
    let _ = css::map_references(input, |raw| {
        captured.borrow_mut().push(RawReference {
            class: "css-url",
            raw: raw.to_string(),
            navigation: false,
            visual: true,
        });
        None
    });
    references.take()
}

fn collect_html_references(input: &str) -> Result<Vec<RawReference>, String> {
    let references = Rc::new(RefCell::new(Vec::new()));
    let mut handlers = Vec::new();
    let navigation_refs = Rc::clone(&references);
    handlers.push(element!("a[href], area[href]", move |el| {
        collect_attribute(el, "href", "navigation", true, false, &navigation_refs);
        Ok(())
    }));
    let href_refs = Rc::clone(&references);
    handlers.push(element!(
        "link[href], image[href], feImage[href], use[href]",
        move |el| {
            let visual = is_visual_href(el);
            collect_attribute(el, "href", "resource-href", false, visual, &href_refs);
            Ok(())
        }
    ));
    let src_refs = Rc::clone(&references);
    handlers.push(element!("img[src], source[src], iframe[src], frame[src], video[src], audio[src], track[src], embed[src]", move |el| {
        let tag = el.tag_name();
        let visual = matches!(tag.as_str(), "img" | "source" | "iframe" | "frame" | "video" | "embed");
        collect_attribute(el, "src", "resource-src", false, visual, &src_refs);
        Ok(())
    }));
    let poster_refs = Rc::clone(&references);
    handlers.push(element!("video[poster]", move |el| {
        collect_attribute(el, "poster", "video-poster", false, true, &poster_refs);
        Ok(())
    }));
    let data_refs = Rc::clone(&references);
    handlers.push(element!("object[data]", move |el| {
        collect_attribute(el, "data", "object-data", false, true, &data_refs);
        Ok(())
    }));
    let background_refs = Rc::clone(&references);
    handlers.push(element!("*[background]", move |el| {
        collect_attribute(el, "background", "background", false, true, &background_refs);
        Ok(())
    }));
    let srcset_refs = Rc::clone(&references);
    handlers.push(element!("img[srcset], source[srcset]", move |el| {
        if let Some(value) = el.get_attribute("srcset") {
            let _ = html::rewrite_srcset_urls(&value, |raw| {
                srcset_refs.borrow_mut().push(RawReference {
                    class: "srcset",
                    raw: raw.to_string(),
                    navigation: false,
                    visual: true,
                });
                None
            });
        }
        Ok(())
    }));
    let style_refs = Rc::clone(&references);
    handlers.push(element!("*[style]", move |el| {
        if let Some(value) = el.get_attribute("style") {
            let decoded = decode_html_attribute(&value);
            let _ = css::map_references(&decoded, |raw| {
                style_refs.borrow_mut().push(RawReference {
                    class: "inline-style",
                    raw: raw.to_string(),
                    navigation: false,
                    visual: true,
                });
                None
            });
        }
        Ok(())
    }));
    let settings = handlers
        .into_iter()
        .fold(RewriteStrSettings::new(), |settings, handler| {
            settings.append_element_content_handler(handler)
        });
    rewrite_str(input, settings).map_err(|error| format!("inspect final HTML: {error}"))?;
    let style_refs = Rc::clone(&references);
    let _ = html::map_style_blocks(input, |inner| {
        let _ = css::map_references(inner, |raw| {
            style_refs.borrow_mut().push(RawReference {
                class: "style-block",
                raw: raw.to_string(),
                navigation: false,
                visual: true,
            });
            None
        });
        inner.to_string()
    });
    Ok(references.take())
}

fn collect_attribute(
    el: &Element,
    attribute: &'static str,
    class: &'static str,
    navigation: bool,
    visual: bool,
    references: &Rc<RefCell<Vec<RawReference>>>,
) {
    if let Some(value) = el.get_attribute(attribute) {
        references.borrow_mut().push(RawReference {
            class,
            raw: value,
            navigation,
            visual,
        });
    }
}

fn is_visual_href(el: &Element) -> bool {
    let tag = el.tag_name();
    if tag != "link" {
        return true;
    }
    let rel = el.get_attribute("rel").unwrap_or_default();
    let relationships: Vec<String> = rel
        .split_whitespace()
        .map(|value| value.to_ascii_lowercase())
        .collect();
    if relationships.iter().any(|value| {
        matches!(
            value.as_str(),
            "apple-touch-icon" | "icon" | "mask-icon" | "shortcut" | "stylesheet"
        )
    }) {
        return true;
    }
    if relationships.iter().any(|value| value == "preload") {
        let as_value = el.get_attribute("as").unwrap_or_default();
        return matches!(
            as_value.trim().to_ascii_lowercase().as_str(),
            "font" | "image" | "style"
        );
    }
    false
}

pub(crate) fn resolve_reference(containing_file: &str, raw: &str) -> ResolvedReference {
    let raw = raw.trim();
    if raw.is_empty() {
        return ResolvedReference::Ignored;
    }
    if raw.starts_with("//") {
        return ResolvedReference::Remote;
    }
    if let Some(index) = raw.find(':') {
        let scheme = &raw[..index];
        if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
            return ResolvedReference::Remote;
        }
        if scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        {
            return ResolvedReference::Ignored;
        }
    }
    let (path, suffix) = split_suffix(raw);
    let mut parts = if path.starts_with('/') {
        Vec::new()
    } else {
        containing_file
            .rsplit_once('/')
            .map(|(dir, _)| {
                dir.split('/')
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    if path.is_empty() {
        return ResolvedReference::Local {
            path: containing_file.to_string(),
            suffix,
        };
    }
    let decoded = match percent_decode_once(path.trim_start_matches('/')) {
        Ok(decoded) => decoded,
        Err(()) => return ResolvedReference::EscapesRoot,
    };
    for segment in decoded.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return ResolvedReference::EscapesRoot;
                }
            }
            other => parts.push(other.to_string()),
        }
    }
    ResolvedReference::Local {
        path: parts.join("/"),
        suffix,
    }
}

fn split_suffix(raw: &str) -> (&str, String) {
    let fragment = raw.find('#').unwrap_or(raw.len());
    let query = raw[..fragment].find('?').unwrap_or(fragment);
    let path_end = query.min(fragment);
    (&raw[..path_end], raw[path_end..].to_string())
}

fn percent_decode_once(input: &str) -> Result<String, ()> {
    let mut decoded = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            decoded.push(high << 4 | low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).map_err(|_| ())
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_html_attribute(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#x22;", "\"")
        .replace("&#X22;", "\"")
        .replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
        .replace("&#X26;", "&")
}

fn is_html_path(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with(".html") || path.ends_with(".htm")
}

fn is_css_path(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".css")
}

fn is_html_resource(resource: &CapturedResource) -> bool {
    resource.kind == "page"
        || resource.content_type.starts_with("text/html")
        || is_html_path(&resource.local_path)
}

fn is_textual_resource(resource: &CapturedResource) -> bool {
    is_html_resource(resource)
        || resource.content_type.starts_with("text/css")
        || is_css_path(&resource.local_path)
}

pub(crate) fn mirror_file(root: &Path, local: &str) -> Result<PathBuf, String> {
    if local.is_empty() || local.starts_with('/') {
        return Err(format!("unsafe mirror-local path {local}"));
    }
    let mut output = root.to_path_buf();
    for part in local.split('/') {
        if part.is_empty() || matches!(part, "." | "..") {
            return Err(format!("unsafe mirror-local path {local}"));
        }
        output.push(part);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "grab-check-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn resolver_handles_local_suffixes_and_escaping() {
        assert_eq!(
            resolve_reference("nested/page/index.html", "../../_grab/cdn/photo%20one.jpg?size=2#hero"),
            ResolvedReference::Local {
                path: "_grab/cdn/photo one.jpg".to_owned(),
                suffix: "?size=2#hero".to_owned(),
            }
        );
        assert_eq!(
            resolve_reference("index.html", "../../escape.jpg"),
            ResolvedReference::EscapesRoot
        );
        assert_eq!(
            resolve_reference("nested/index.html", "#fragment"),
            ResolvedReference::Local {
                path: "nested/index.html".to_owned(),
                suffix: "#fragment".to_owned(),
            }
        );
        assert_eq!(
            resolve_reference("nested/index.html", "?x=1"),
            ResolvedReference::Local {
                path: "nested/index.html".to_owned(),
                suffix: "?x=1".to_owned(),
            }
        );
    }

    #[test]
    fn resolver_distinguishes_network_navigation_and_ignored_schemes() {
        assert!(matches!(
            resolve_reference("index.html", "https://example.test/a"),
            ResolvedReference::Remote
        ));
        assert!(matches!(
            resolve_reference("index.html", "//cdn.example.test/a"),
            ResolvedReference::Remote
        ));
        assert!(matches!(
            resolve_reference("index.html", "HTTPS://cdn.example.test/a"),
            ResolvedReference::Remote
        ));
        assert!(matches!(
            resolve_reference("index.html", "mailto:a@example.test"),
            ResolvedReference::Ignored
        ));
        assert!(matches!(
            resolve_reference("index.html", "data:image/png;base64,AA"),
            ResolvedReference::Ignored
        ));
    }

    #[test]
    fn resolver_inverts_grab_relative_path_encoding_once() {
        let local = |path: &str| ResolvedReference::Local {
            path: path.to_owned(),
            suffix: String::new(),
        };
        assert_eq!(
            resolve_reference("nested/index.html", "../_grab/cdn/literal%25name.jpg"),
            local("_grab/cdn/literal%name.jpg")
        );
        assert_eq!(
            resolve_reference("index.html", "_grab/cdn/space%20and%20snowman%E2%98%83.jpg"),
            local("_grab/cdn/space and snowman☃.jpg")
        );
        assert_eq!(
            resolve_reference("index.html", "_grab/cdn/literal%252Fsegment.jpg"),
            local("_grab/cdn/literal%2Fsegment.jpg")
        );
        assert_eq!(
            resolve_reference("nested/index.html", "/about/"),
            local("about")
        );
        assert_eq!(
            resolve_reference("nested/index.html", "./sibling.html"),
            local("nested/sibling.html")
        );
    }

    #[test]
    fn check_distinguishes_broken_remote_resources_and_remote_navigation() {
        let root = temporary_root("report");
        fs::write(
            root.join("index.html"),
            r#"<html><head><link rel="stylesheet" href="/app.css"></head><body><a href="https://outside.test/page">offsite</a><img src="https://cdn.test/image.jpg"><img src="missing.png"><a href="nested/">nested</a></body></html>"#,
        )
        .unwrap();
        fs::write(root.join("app.css"), ".hero{background:url(../escape.png)}").unwrap();
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("nested/index.html"), "<p>nested</p>").unwrap();

        let report = check_with_options(&root, true, false).unwrap();
        assert_eq!(report.files_checked, 3);
        assert_eq!(report.broken_local_references(), 2);
        assert_eq!(report.remote_resource_dependencies(), 1);
        assert_eq!(report.external_navigation_links(), 1);
        assert!(
            report
                .inventory
                .broken
                .iter()
                .any(|violation| violation.reason == "missing-or-untracked-local-target")
        );
        assert!(
            report
                .inventory
                .broken
                .iter()
                .any(|violation| violation.reason == "reference-escapes-mirror-root")
        );
        assert!(report.has_findings());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_check_is_visual_only_by_default() {
        let root = temporary_root("visual-only");
        fs::write(
            root.join("index.html"),
            "<link rel=\"canonical\" href=\"missing-canonical.html\"><link rel=\"alternate\" type=\"application/atom+xml\" href=\"missing.atom\"><link rel=\"stylesheet\" href=\"missing.css\"><a href=\"missing-page.html\">page</a><img src=\"missing.png\">",
        )
        .unwrap();
        let report = check(&root).unwrap();
        assert!(report.visual_only);
        let targets: Vec<Option<&str>> = report
            .inventory
            .broken
            .iter()
            .map(|violation| violation.resolved_target.as_deref())
            .collect();
        assert_eq!(targets, [Some("missing.css"), Some("missing.png")]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_check_can_include_non_visual_references() {
        let root = temporary_root("all-references");
        fs::write(
            root.join("index.html"),
            "<link rel=\"canonical\" href=\"missing-canonical.html\"><a href=\"missing-page.html\">page</a>",
        )
        .unwrap();
        let report = check_with_options(&root, false, false).unwrap();
        assert!(!report.visual_only);
        let targets: BTreeSet<&str> = report
            .inventory
            .broken
            .iter()
            .filter_map(|violation| violation.resolved_target.as_deref())
            .collect();
        assert_eq!(
            targets,
            BTreeSet::from(["missing-canonical.html", "missing-page.html"])
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_check_excludes_remote_links_by_default() {
        let root = temporary_root("excludes-remote");
        fs::write(
            root.join("index.html"),
            "<a href=\"https://outside.test/page\">offsite</a><img src=\"missing.png\">",
        )
        .unwrap();
        let report = check(&root).unwrap();
        assert_eq!(report.files_checked, 1);
        assert_eq!(report.broken_local_references(), 1);
        assert_eq!(report.remote_resource_dependencies(), 0);
        assert_eq!(report.external_navigation_links(), 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_a_reference_holding_a_bare_ampersand_resolves_as_written() {
        let root = temporary_root("bare-ampersand");
        fs::create_dir_all(root.join("_grab/cdn.test")).unwrap();
        fs::write(root.join("_grab/cdn.test/x&copy.jpg"), b"jpeg").unwrap();
        fs::write(
            root.join("index.html"),
            "<img src=\"_grab/cdn.test/x&copy.jpg\"><a href=\"_grab/cdn.test/x&copy.jpg?q=1&amp;page=2\">same file, query form</a>",
        )
        .unwrap();
        let report = check(&root).unwrap();
        assert!(report.inventory.broken.is_empty(), "{:?}", report.inventory.broken);
        assert_eq!(report.broken_local_references(), 0);
        let _ = fs::remove_dir_all(&root);
    }

    fn captured(kind: &str, key: &str, local_path: &str, content_type: &str) -> CapturedResource {
        CapturedResource {
            kind: kind.to_owned(),
            key: key.to_owned(),
            local_path: local_path.to_owned(),
            content_type: content_type.to_owned(),
        }
    }

    #[test]
    fn test_inspect_resources_reuses_the_audit_rules_for_manifest_resources() {
        let root = temporary_root("inspect-resources");
        fs::create_dir_all(root.join("_grab/cdn.test")).unwrap();
        fs::write(
            root.join("index.html"),
            "<a href=\"https://outside.test/page\">offsite</a><img src=\"https://cdn.test/remote.jpg\"><img src=\"_grab/cdn.test/photo.jpg\"><link rel=\"stylesheet\" href=\"_grab/cdn.test/style.css\">",
        )
        .unwrap();
        fs::write(root.join("_grab/cdn.test/photo.jpg"), b"jpeg").unwrap();
        fs::write(
            root.join("_grab/cdn.test/style.css"),
            ".card{background:url(photo.jpg)}.missing{background:url(gone.png)}",
        )
        .unwrap();
        let resources = vec![
            captured("page", "https://site.test/", "index.html", "text/html"),
            captured(
                "asset",
                "https://cdn.test/photo.jpg",
                "_grab/cdn.test/photo.jpg",
                "image/jpeg",
            ),
            captured(
                "asset",
                "https://cdn.test/style.css",
                "_grab/cdn.test/style.css",
                "text/css",
            ),
        ];
        let inventory = inspect_resources(&root, &resources).unwrap();
        assert_eq!(
            inventory.local_targets,
            BTreeSet::from([
                "_grab/cdn.test/photo.jpg".to_owned(),
                "_grab/cdn.test/style.css".to_owned(),
                "_grab/cdn.test/gone.png".to_owned(),
            ])
        );
        assert_eq!(
            inventory.broken.iter().map(|v| v.reason).collect::<Vec<_>>(),
            ["missing-or-untracked-local-target"]
        );
        assert_eq!(
            inventory
                .remote_resources
                .iter()
                .map(|v| v.reason)
                .collect::<Vec<_>>(),
            ["remote-resource-dependency"]
        );
        assert_eq!(
            inventory
                .external_navigation
                .iter()
                .map(|v| v.reason)
                .collect::<Vec<_>>(),
            ["remote-navigation-link"]
        );
        assert_eq!(
            inventory.remote_resources[0].raw_reference,
            "https://cdn.test/remote.jpg"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_manifest_backed_audit_uses_the_manifest_not_the_filesystem() {
        let root = temporary_root("manifest-audit");
        fs::write(root.join("index.html"), "<img src=\"untracked.png\">").unwrap();
        fs::write(root.join("untracked.png"), b"png").unwrap();
        let resources = vec![captured(
            "page",
            "https://site.test/",
            "index.html",
            "text/html",
        )];
        let inventory = inspect_resources(&root, &resources).unwrap();
        assert_eq!(
            inventory
                .broken
                .iter()
                .map(|v| v.resolved_target.as_deref())
                .collect::<Vec<_>>(),
            [Some("untracked.png")]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_check_walks_every_saved_file_not_just_the_manifest() {
        let root = temporary_root("walks-files");
        fs::write(root.join("kept.html"), "<a href=\"also-kept.html\">x</a>").unwrap();
        fs::write(root.join("also-kept.html"), "<p>ok</p>").unwrap();
        let report = check(&root).unwrap();
        assert_eq!(report.files_checked, 2);
        assert_eq!(report.broken_local_references(), 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_textual_resource_classification() {
        let page = captured("page", "k", "index.html", "text/html");
        let stylesheet = captured("asset", "k", "_grab/a/style.css", "text/css");
        let image = captured("asset", "k", "_grab/a/photo.jpg", "image/jpeg");
        assert!(is_html_resource(&page));
        assert!(is_textual_resource(&page));
        assert!(!is_html_resource(&stylesheet));
        assert!(is_textual_resource(&stylesheet));
        assert!(!is_textual_resource(&image));
    }
}
