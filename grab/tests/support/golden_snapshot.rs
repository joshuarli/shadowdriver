use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use sha2::{Digest, Sha256};

pub type Snapshot = Vec<(String, Vec<u8>)>;

#[derive(Debug, Clone, Copy)]
pub struct ManifestExpectation {
    pub pages: usize,
    pub assets: usize,
    pub sitemap_pages: usize,
    pub link_only_pages: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct FinalizationExpectation<'a> {
    /// The fixture need not prescribe every codec decision, but it must retain
    /// at least this many manifest-backed WebP artifacts after finalization.
    pub minimum_webp_assets: usize,
    /// A deliberately corrupt or otherwise unsafe source that finalization
    /// must leave in place instead of rewriting to a nonexistent output.
    pub retained_source: &'a str,
}

pub fn snapshot_user_mirror(root: &Path) -> Result<Snapshot, String> {
    let mut files = Vec::new();
    collect_snapshot(root, root, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

pub fn compare_snapshots(name: &str, expected: &Snapshot, actual: &Snapshot) -> Result<(), String> {
    let expected = snapshot_map(expected);
    let actual = snapshot_map(actual);
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();

    for path in actual.keys() {
        if !expected.contains_key(path) {
            added.push((*path).to_string());
        }
    }
    for path in expected.keys() {
        match actual.get(path) {
            None => removed.push((*path).to_string()),
            Some(actual_bytes) if *actual_bytes != expected[path] => {
                changed.push(format_change(path, expected[path], actual_bytes));
            }
            Some(_) => {}
        }
    }

    if added.is_empty() && removed.is_empty() && changed.is_empty() {
        return Ok(());
    }
    let mut message = format!("golden fixture '{name}' snapshot mismatch");
    append_paths(&mut message, "added", &added);
    append_paths(&mut message, "removed", &removed);
    append_paths(&mut message, "changed", &changed);
    Err(message)
}

pub fn update_expected(expected_root: &Path, actual: &Snapshot) -> Result<(), String> {
    if expected_root.exists() {
        fs::remove_dir_all(expected_root)
            .map_err(|error| format!("remove {}: {error}", expected_root.display()))?;
    }
    for (relative, bytes) in actual {
        let path = expected_root.join(relative);
        let parent = path
            .parent()
            .ok_or_else(|| format!("expected path has no parent: {}", path.display()))?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
        fs::write(&path, bytes).map_err(|error| format!("write {}: {error}", path.display()))?;
    }
    Ok(())
}

pub fn normalize_grab_banner(snapshot: &mut Snapshot) {
    for (path, bytes) in snapshot {
        if !path.ends_with(".html") {
            continue;
        }
        let Ok(text) = std::str::from_utf8(bytes) else {
            continue;
        };
        let normalized = normalize_banner(text);
        if normalized != text {
            *bytes = normalized.into_bytes();
        }
    }
}

pub fn assert_no_live_origin_references(snapshot: &Snapshot, origin: &str) -> Result<(), String> {
    for (path, bytes) in snapshot {
        if !path.ends_with(".html") {
            continue;
        }
        if let Ok(text) = std::str::from_utf8(bytes)
            && text.contains(origin)
        {
            return Err(format!(
                "offline output still references live fixture origin {origin} in {path}"
            ));
        }
    }
    Ok(())
}

pub fn assert_manifest(root: &Path, expected: ManifestExpectation) -> Result<(), String> {
    let state = root.join("_grab/state.db");
    let connection =
        Connection::open(&state).map_err(|error| format!("open {}: {error}", state.display()))?;
    let pages_ok = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status='visited'",
    )?;
    let assets_ok = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='asset' AND status='done'",
    )?;
    let page_failures = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status NOT IN ('visited', 'seen')",
    )?;
    let asset_failures = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='asset' AND status NOT IN ('done', 'seen')",
    )?;
    let empty_page_hashes = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status='visited' AND content_hash=''",
    )?;
    let empty_asset_hashes = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='asset' AND status='done' AND content_hash=''",
    )?;
    let non_browser_pages = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status='visited' AND render_backend != 'browser'",
    )?;
    let sitemap_pages = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status='visited' AND discovery_source LIKE '%sitemap%'",
    )?;
    let link_only_pages = count(
        &connection,
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status='visited' AND discovery_source = 'html'",
    )?;

    let observed = [
        ("successful pages", pages_ok, expected.pages),
        ("successful assets", assets_ok, expected.assets),
        ("sitemap pages", sitemap_pages, expected.sitemap_pages),
        ("link-only pages", link_only_pages, expected.link_only_pages),
        ("page failures", page_failures, 0),
        ("asset failures", asset_failures, 0),
        ("empty page hashes", empty_page_hashes, 0),
        ("empty asset hashes", empty_asset_hashes, 0),
        ("non-browser pages", non_browser_pages, 0),
    ];
    for (label, actual, wanted) in observed {
        if actual != wanted {
            return Err(format!(
                "{} manifest assertion failed: expected {wanted} {label}, found {actual}",
                root.display()
            ));
        }
    }
    Ok(())
}

pub fn assert_finalization(
    root: &Path,
    expected: FinalizationExpectation<'_>,
) -> Result<(), String> {
    let report = root.join("_grab/diagnostics/integrity.json");
    let report_text = fs::read_to_string(&report)
        .map_err(|error| format!("read {}: {error}", report.display()))?;
    for expected_field in [
        "\"schema_version\":1",
        "\"broken_local_references\":0",
        "\"remote_resource_dependencies\":0",
        "\"integrity_clean\":true",
    ] {
        if !report_text.contains(expected_field) {
            return Err(format!(
                "{} does not contain expected finalization field {expected_field}",
                report.display()
            ));
        }
    }

    let state = root.join("_grab/state.db");
    let connection =
        Connection::open(&state).map_err(|error| format!("open {}: {error}", state.display()))?;
    let mut statement = connection
        .prepare(
            "SELECT local_path FROM capture_manifest
             WHERE kind='asset' AND status='done' AND content_type='image/webp'
             ORDER BY local_path",
        )
        .map_err(|error| format!("prepare finalization manifest query: {error}"))?;
    let webps = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| format!("query finalization manifest: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("read finalization manifest rows: {error}"))?;
    if webps.len() < expected.minimum_webp_assets {
        return Err(format!(
            "{} finalization assertion failed: expected at least {} WebP assets, found {} ({webps:?})",
            root.display(),
            expected.minimum_webp_assets,
            webps.len(),
        ));
    }
    for path in webps {
        if !root.join(&path).is_file() {
            return Err(format!(
                "{} manifest points at missing finalized WebP {path}",
                root.display()
            ));
        }
    }
    if !root.join(expected.retained_source).is_file() {
        return Err(format!(
            "{} expected unsafe source to remain after finalization: {}",
            root.display(),
            expected.retained_source,
        ));
    }
    Ok(())
}

pub fn assert_fixture_egress(
    origin_root: &Path,
    allowed_external_urls: &[&str],
) -> Result<(), String> {
    let mut files = Vec::new();
    collect_fixture_text(origin_root, origin_root, &mut files)?;
    for file in files {
        let text = fs::read_to_string(&file)
            .map_err(|error| format!("read {}: {error}", file.display()))?;
        for (offset, url) in absolute_urls(&text) {
            if text[..offset].ends_with("xmlns=\"") || text[..offset].ends_with("xmlns='") {
                continue;
            }
            if url.contains(".golden.localhost") || allowed_external_urls.contains(&url.as_str()) {
                continue;
            }
            return Err(format!(
                "{} references unexpected network host via {url}",
                file.display()
            ));
        }
    }
    Ok(())
}

fn collect_snapshot(root: &Path, directory: &Path, files: &mut Snapshot) -> Result<(), String> {
    for entry in
        fs::read_dir(directory).map_err(|error| format!("read {}: {error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("read {} entry: {error}", directory.display()))?;
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .map_err(|error| format!("relative {}: {error}", path.display()))?;
        if is_operational(relative) {
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(|error| format!("inspect {}: {error}", path.display()))?;
        if kind.is_dir() {
            collect_snapshot(root, &path, files)?;
        } else if kind.is_file() {
            files.push((
                relative.to_string_lossy().into_owned(),
                fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?,
            ));
        }
    }
    Ok(())
}

fn is_operational(relative: &Path) -> bool {
    let text = relative.to_string_lossy();
    text == "_grab/state.db"
        || text == "_grab/state.db-wal"
        || text == "_grab/state.db-shm"
        || text == "_grab/grab.log"
        || text == "_grab/chromium.log"
        || text == "_grab/chromium-telemetry.meta"
        || text == "_grab/chromium-live.tsv"
        || text.starts_with("_grab/diagnostics/")
        || text.ends_with(".tmp")
}

fn normalize_banner(text: &str) -> String {
    const PREFIX: &str = "<!-- cloned by grab from ";
    let mut output = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(start) = remaining.find(PREFIX) {
        let prefix_end = start + PREFIX.len();
        output.push_str(&remaining[..prefix_end]);
        let after_prefix = &remaining[prefix_end..];
        let Some(end) = after_prefix.find(" -->") else {
            output.push_str(after_prefix);
            return output;
        };
        output.push_str("{{GRAB_ORIGIN}}");
        output.push_str(" -->");
        remaining = &after_prefix[end + 4..];
    }
    output.push_str(remaining);
    output
}

fn snapshot_map(snapshot: &Snapshot) -> BTreeMap<&str, &[u8]> {
    snapshot
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect()
}

fn append_paths(message: &mut String, label: &str, paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    message.push_str(&format!("\n{label} ({}):", paths.len()));
    for path in paths {
        message.push_str(&format!("\n  {path}"));
    }
}

fn format_change(path: &str, expected: &[u8], actual: &[u8]) -> String {
    let first = expected
        .iter()
        .zip(actual)
        .position(|(left, right)| left != right)
        .unwrap_or(expected.len().min(actual.len()));
    format!(
        "{path} (byte {first}; expected sha256 {}, actual sha256 {})",
        sha256(expected),
        sha256(actual)
    )
}

fn sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn count(connection: &Connection, query: &str) -> Result<usize, String> {
    connection
        .query_row(query, [], |row| row.get::<_, i64>(0))
        .map(|count| count as usize)
        .map_err(|error| format!("manifest query failed: {error}"))
}

fn collect_fixture_text(
    root: &Path,
    directory: &Path,
    files: &mut Vec<PathBuf>,
) -> Result<(), String> {
    for entry in
        fs::read_dir(directory).map_err(|error| format!("read {}: {error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("read {} entry: {error}", directory.display()))?;
        let path = entry.path();
        if entry
            .file_type()
            .map_err(|error| format!("inspect {}: {error}", path.display()))?
            .is_dir()
        {
            collect_fixture_text(root, &path, files)?;
        } else if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("html" | "css" | "js" | "xml" | "json")
        ) {
            files.push(path);
        }
    }
    let _ = root;
    Ok(())
}

fn absolute_urls(text: &str) -> Vec<(usize, String)> {
    let mut urls = Vec::new();
    for scheme in ["http://", "https://"] {
        let mut remaining = text;
        while let Some(start) = remaining.find(scheme) {
            let tail = &remaining[start..];
            let end = tail
                .find(|character: char| {
                    character.is_ascii_whitespace()
                        || matches!(character, '\'' | '"' | ')' | '>' | '<')
                })
                .unwrap_or(tail.len());
            urls.push((
                text.len() - remaining.len() + start,
                tail[..end].to_string(),
            ));
            remaining = &tail[end..];
        }
    }
    urls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_only_the_grab_banner_value() {
        let input = "<p>http://keep.example</p><!-- cloned by grab from http://host:4321/ -->";
        assert_eq!(
            normalize_banner(input),
            "<p>http://keep.example</p><!-- cloned by grab from {{GRAB_ORIGIN}} -->"
        );
    }

    #[test]
    fn mismatch_reports_first_byte_and_hashes() {
        let expected = vec![("index.html".into(), b"one".to_vec())];
        let actual = vec![("index.html".into(), b"two".to_vec())];
        let error = compare_snapshots("example", &expected, &actual).unwrap_err();
        assert!(error.contains("byte 0"));
        assert!(error.contains("sha256"));
    }
}
