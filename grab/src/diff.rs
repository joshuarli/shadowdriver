use std::path::{Path, PathBuf};
use std::{fs, io};

use rustc_hash::FxHashMap;

use rusqlite::Connection;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, Default)]
pub struct RootStats {
    pub pages_ok: usize,
    pub pages_fail: usize,
    pub assets_ok: usize,
    pub assets_fail: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DiffEntry {
    pub key: String,
    pub kind: String,
    pub status1: String,
    pub status2: String,
    pub hash1: String,
    pub hash2: String,
}

#[derive(Debug, Default)]
pub struct DiffResult {
    pub root1: PathBuf,
    pub root2: PathBuf,
    pub stats1: RootStats,
    pub stats2: RootStats,

    pub pages_same: usize,
    pub pages_added: usize,
    pub pages_removed: usize,
    pub pages_changed: usize,

    pub assets_same: usize,
    pub assets_added: usize,
    pub assets_removed: usize,
    pub assets_changed: usize,

    pub files_same: usize,
    pub files_added: usize,
    pub files_removed: usize,
    pub files_changed: usize,
    pub added_files: Vec<String>,
    pub removed_files: Vec<String>,
    pub changed_files: Vec<String>,

    pub changed_pages: Vec<DiffEntry>,
    pub added_pages: Vec<DiffEntry>,
    pub removed_pages: Vec<DiffEntry>,
}

impl DiffResult {
    /// Returns true when the captures have identical successful manifest
    /// entries and identical user-visible files. `grab diff --check` uses
    /// this rather than inferring equality from its human-readable output.
    pub fn is_empty(&self) -> bool {
        self.pages_added == 0
            && self.pages_removed == 0
            && self.pages_changed == 0
            && self.assets_added == 0
            && self.assets_removed == 0
            && self.assets_changed == 0
            && self.files_added == 0
            && self.files_removed == 0
            && self.files_changed == 0
    }
}

#[derive(Debug, Clone)]
struct ManifestEntry {
    kind: String,
    key: String,
    status: String,
    content_hash: String,
}

pub fn diff(root1: &Path, root2: &Path) -> Result<DiffResult, String> {
    let conn1 = open_db(root1)?;
    let conn2 = open_db(root2)?;
    let entries1 = load_manifest(&conn1)?;
    let entries2 = load_manifest(&conn2)?;
    let files1 = load_files(root1)?;
    let files2 = load_files(root2)?;
    Ok(compute(
        root1, root2, &entries1, &entries2, &files1, &files2,
    ))
}

fn compute(
    root1: &Path,
    root2: &Path,
    entries1: &[ManifestEntry],
    entries2: &[ManifestEntry],
    files1: &FxHashMap<String, FileEntry>,
    files2: &FxHashMap<String, FileEntry>,
) -> DiffResult {
    let mut map1: FxHashMap<(&str, &str), &ManifestEntry> = FxHashMap::default();
    map1.reserve(entries1.len());
    for e in entries1 {
        map1.insert((e.kind.as_str(), e.key.as_str()), e);
    }
    let mut map2: FxHashMap<(&str, &str), &ManifestEntry> = FxHashMap::default();
    map2.reserve(entries2.len());
    for e in entries2 {
        map2.insert((e.kind.as_str(), e.key.as_str()), e);
    }

    let mut result = DiffResult {
        root1: root1.to_path_buf(),
        root2: root2.to_path_buf(),
        ..Default::default()
    };

    for path in files1.keys() {
        match files2.get(path) {
            Some(file2) if files1[path] == *file2 => result.files_same += 1,
            Some(_) => {
                result.files_changed += 1;
                result.changed_files.push(path.clone());
            }
            None => {
                result.files_removed += 1;
                result.removed_files.push(path.clone());
            }
        }
    }
    for path in files2.keys() {
        if !files1.contains_key(path) {
            result.files_added += 1;
            result.added_files.push(path.clone());
        }
    }
    result.changed_files.sort();
    result.added_files.sort();
    result.removed_files.sort();

    for e in entries1 {
        if is_success(&e.kind, &e.status) {
            match e.kind.as_str() {
                "page" => result.stats1.pages_ok += 1,
                "asset" => result.stats1.assets_ok += 1,
                _ => {}
            }
        } else {
            match e.kind.as_str() {
                "page" => result.stats1.pages_fail += 1,
                "asset" => result.stats1.assets_fail += 1,
                _ => {}
            }
        }
    }
    for e in entries2 {
        if is_success(&e.kind, &e.status) {
            match e.kind.as_str() {
                "page" => result.stats2.pages_ok += 1,
                "asset" => result.stats2.assets_ok += 1,
                _ => {}
            }
        } else {
            match e.kind.as_str() {
                "page" => result.stats2.pages_fail += 1,
                "asset" => result.stats2.assets_fail += 1,
                _ => {}
            }
        }
    }

    let mut all_keys: Vec<(&str, &str)> = Vec::with_capacity(map1.len() + map2.len());
    for k in map1.keys() {
        all_keys.push(*k);
    }
    for k in map2.keys() {
        if !map1.contains_key(k) {
            all_keys.push(*k);
        }
    }

    for (kind, key) in all_keys {
        let e1 = map1.get(&(kind, key)).copied();
        let e2 = map2.get(&(kind, key)).copied();

        match (e1, e2) {
            (Some(e1), Some(e2)) => {
                let ok1 = is_success(&e1.kind, &e1.status);
                let ok2 = is_success(&e2.kind, &e2.status);

                if ok1 && ok2 {
                    let same_hash = !e1.content_hash.is_empty()
                        && !e2.content_hash.is_empty()
                        && e1.content_hash == e2.content_hash;
                    match kind {
                        "page" if same_hash => result.pages_same += 1,
                        "page" => {
                            result.pages_changed += 1;
                            result.changed_pages.push(make_entry(e1, Some(e2)));
                        }
                        "asset" if same_hash => result.assets_same += 1,
                        "asset" => result.assets_changed += 1,
                        _ => {}
                    }
                } else if !ok1 && !ok2 {
                    match kind {
                        "page" => result.pages_same += 1,
                        "asset" => result.assets_same += 1,
                        _ => {}
                    }
                } else {
                    match kind {
                        "page" => {
                            result.pages_changed += 1;
                            result.changed_pages.push(make_entry(e1, Some(e2)));
                        }
                        "asset" => result.assets_changed += 1,
                        _ => {}
                    }
                }
            }
            (Some(e1), None) => match kind {
                "page" => {
                    result.pages_removed += 1;
                    result.removed_pages.push(make_entry(e1, None));
                }
                "asset" => result.assets_removed += 1,
                _ => {}
            },
            (None, Some(e2)) => match kind {
                "page" => {
                    result.pages_added += 1;
                    result.added_pages.push(make_entry(e2, None));
                }
                "asset" => result.assets_added += 1,
                _ => {}
            },
            (None, None) => unreachable!(),
        }
    }

    result.changed_pages.sort_by(|a, b| a.key.cmp(&b.key));
    result.added_pages.sort_by(|a, b| a.key.cmp(&b.key));
    result.removed_pages.sort_by(|a, b| a.key.cmp(&b.key));

    result
}

fn make_entry(e1: &ManifestEntry, e2: Option<&ManifestEntry>) -> DiffEntry {
    DiffEntry {
        key: e1.key.clone(),
        kind: e1.kind.clone(),
        status1: e1.status.clone(),
        status2: e2.map(|e| e.status.clone()).unwrap_or_default(),
        hash1: e1.content_hash.clone(),
        hash2: e2.map(|e| e.content_hash.clone()).unwrap_or_default(),
    }
}

pub fn print_diff(result: &DiffResult) {
    print!("{}", format_diff(result));
}

fn format_diff(result: &DiffResult) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let files1 = result.files_same + result.files_removed + result.files_changed;
    let files2 = result.files_same + result.files_added + result.files_changed;
    let _ = writeln!(
        out,
        "Files (excluding _grab): {:>5} → {:>5}   ({:>5} same, {:>4} new, {:>4} gone, {:>4} changed)",
        files1,
        files2,
        result.files_same,
        result.files_added,
        result.files_removed,
        result.files_changed,
    );
    write_row(
        &mut out,
        "Pages",
        result.stats1.pages_ok,
        result.stats1.pages_fail,
        result.stats2.pages_ok,
        result.stats2.pages_fail,
        RowDelta {
            same: result.pages_same,
            added: result.pages_added,
            removed: result.pages_removed,
            changed: result.pages_changed,
        },
    );
    write_row(
        &mut out,
        "Assets",
        result.stats1.assets_ok,
        result.stats1.assets_fail,
        result.stats2.assets_ok,
        result.stats2.assets_fail,
        RowDelta {
            same: result.assets_same,
            added: result.assets_added,
            removed: result.assets_removed,
            changed: result.assets_changed,
        },
    );

    if !result.changed_pages.is_empty()
        || !result.added_pages.is_empty()
        || !result.removed_pages.is_empty()
    {
        out.push('\n');
    }

    write_section(&mut out, "Changed pages", &result.changed_pages);
    write_section(&mut out, "New pages", &result.added_pages);
    write_section(&mut out, "Gone pages", &result.removed_pages);
    write_file_section(&mut out, "Changed files", &result.changed_files);
    write_file_section(&mut out, "New files", &result.added_files);
    write_file_section(&mut out, "Gone files", &result.removed_files);
    out
}

fn write_section(out: &mut String, heading: &str, entries: &[DiffEntry]) {
    use std::fmt::Write as _;
    let _ = writeln!(out, "{heading} ({}):", entries.len());
    if entries.is_empty() {
        out.push_str("  (none)\n");
    } else {
        for e in entries {
            let _ = writeln!(out, "  {}", e.key);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileEntry {
    size: u64,
    hash: [u8; 32],
}

fn load_files(root: &Path) -> Result<FxHashMap<String, FileEntry>, String> {
    let mut files = FxHashMap::default();
    collect_files(root, root, &mut files)?;
    Ok(files)
}

fn collect_files(
    root: &Path,
    dir: &Path,
    files: &mut FxHashMap<String, FileEntry>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("{}: failed to read directory: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: failed to read entry: {e}", dir.display()))?;
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .map_err(|e| format!("{}: failed to make relative path: {e}", path.display()))?;
        if relative == Path::new("_grab") {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|e| format!("{}: failed to inspect entry: {e}", path.display()))?;
        if file_type.is_dir() {
            collect_files(root, &path, files)?;
        } else {
            let metadata = entry
                .metadata()
                .map_err(|e| format!("{}: failed to stat file: {e}", path.display()))?;
            files.insert(
                relative.to_string_lossy().into_owned(),
                FileEntry {
                    size: metadata.len(),
                    hash: hash_file(&path)?,
                },
            );
        }
    }
    Ok(())
}

fn hash_file(path: &Path) -> Result<[u8; 32], String> {
    let mut file = fs::File::open(path)
        .map_err(|e| format!("{}: failed to open file: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)
        .map_err(|e| format!("{}: failed to hash file: {e}", path.display()))?;
    Ok(hasher.finalize().into())
}

fn write_file_section(out: &mut String, heading: &str, entries: &[String]) {
    use std::fmt::Write as _;
    if entries.is_empty() {
        return;
    }
    out.push('\n');
    let _ = writeln!(out, "{heading} ({}):", entries.len());
    for entry in entries {
        let _ = writeln!(out, "  {entry}");
    }
}

struct RowDelta {
    same: usize,
    added: usize,
    removed: usize,
    changed: usize,
}

fn write_row(
    out: &mut String,
    label: &str,
    ok1: usize,
    fail1: usize,
    ok2: usize,
    fail2: usize,
    d: RowDelta,
) {
    use std::fmt::Write as _;
    let _ = writeln!(
        out,
        "{:>6}: {:>4} ok + {:>3} fail  → {:>4} ok + {:>3} fail   ({:>4} same, {:>4} new, {:>4} gone, {:>4} changed)",
        label, ok1, fail1, ok2, fail2, d.same, d.added, d.removed, d.changed,
    );
}

fn open_db(root: &Path) -> Result<Connection, String> {
    let state_path = root.join("_grab").join("state.db");
    if !state_path.exists() {
        return Err(format!(
            "{}: no state.db found at '{}'",
            root.display(),
            state_path.display(),
        ));
    }
    Connection::open(&state_path)
        .map_err(|e| format!("{}: failed to open state.db: {e}", root.display()))
}

fn load_manifest(conn: &Connection) -> Result<Vec<ManifestEntry>, String> {
    let mut stmt = conn
        .prepare("SELECT kind, key, status, content_hash FROM capture_manifest")
        .map_err(|e| format!("query capture_manifest: {e}"))?;

    let rows = stmt
        .query_map([], |row| {
            Ok(ManifestEntry {
                kind: row.get(0)?,
                key: row.get(1)?,
                status: row.get(2)?,
                content_hash: row.get(3)?,
            })
        })
        .map_err(|e| format!("read capture_manifest: {e}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("collect capture_manifest rows: {e}"))
}

fn is_success(kind: &str, status: &str) -> bool {
    match kind {
        "page" => status == "visited",
        "asset" => status == "done",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use std::path::Path;

    fn create_state_db(dir: &Path, entries: &[(&str, &str, &str, &str)]) {
        let db_dir = dir.join("_grab");
        std::fs::create_dir_all(&db_dir).unwrap();

        let conn = Connection::open(db_dir.join("state.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS capture_manifest (
                kind TEXT NOT NULL,
                key TEXT NOT NULL,
                url TEXT NOT NULL DEFAULT '',
                final_url TEXT NOT NULL DEFAULT '',
                local_path TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL,
                referer TEXT NOT NULL DEFAULT '',
                content_hash TEXT NOT NULL DEFAULT '',
                PRIMARY KEY(kind, key)
            );",
        )
        .unwrap();

        for (kind, key, status, hash) in entries {
            conn.execute(
                "INSERT INTO capture_manifest(kind, key, status, content_hash) VALUES(?1, ?2, ?3, ?4)",
                params![kind, key, status, hash],
            )
            .unwrap();
        }
    }

    fn tmp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grab-diff-test-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn test_identical() {
        let d1 = tmp_dir("identical-1");
        let d2 = tmp_dir("identical-2");
        create_state_db(
            &d1,
            &[
                ("page", "https://ex.com/", "visited", "abc"),
                ("page", "https://ex.com/about", "visited", "def"),
                ("asset", "https://ex.com/s.css", "done", "789"),
            ],
        );
        create_state_db(
            &d2,
            &[
                ("page", "https://ex.com/", "visited", "abc"),
                ("page", "https://ex.com/about", "visited", "def"),
                ("asset", "https://ex.com/s.css", "done", "789"),
            ],
        );

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.pages_same, 2);
        assert_eq!(r.pages_added, 0);
        assert_eq!(r.pages_removed, 0);
        assert_eq!(r.pages_changed, 0);
        assert!(r.changed_pages.is_empty());
        assert!(r.added_pages.is_empty());
        assert!(r.removed_pages.is_empty());
        assert_eq!(r.assets_same, 1);
        assert_eq!(r.assets_added, 0);
        assert_eq!(r.assets_removed, 0);
        assert_eq!(r.assets_changed, 0);
        assert!(r.is_empty());
    }

    #[test]
    fn test_added_and_removed() {
        let d1 = tmp_dir("ar-1");
        let d2 = tmp_dir("ar-2");
        create_state_db(
            &d1,
            &[
                ("page", "https://ex.com/", "visited", "abc"),
                ("page", "https://ex.com/old", "visited", "old"),
            ],
        );
        create_state_db(
            &d2,
            &[
                ("page", "https://ex.com/", "visited", "abc"),
                ("page", "https://ex.com/new", "visited", "new"),
            ],
        );

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.pages_same, 1);
        assert_eq!(r.pages_added, 1);
        assert_eq!(r.pages_removed, 1);
        assert_eq!(r.pages_changed, 0);
        assert_eq!(r.added_pages.len(), 1);
        assert_eq!(r.added_pages[0].key, "https://ex.com/new");
        assert_eq!(r.removed_pages.len(), 1);
        assert_eq!(r.removed_pages[0].key, "https://ex.com/old");
        assert!(!r.is_empty());
    }

    #[test]
    fn test_changed_hash() {
        let d1 = tmp_dir("ch-1");
        let d2 = tmp_dir("ch-2");
        create_state_db(&d1, &[("page", "https://ex.com/", "visited", "abc")]);
        create_state_db(&d2, &[("page", "https://ex.com/", "visited", "xyz")]);

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.pages_same, 0);
        assert_eq!(r.pages_changed, 1);
        assert_eq!(r.changed_pages.len(), 1);
        assert_eq!(r.changed_pages[0].key, "https://ex.com/");
    }

    #[test]
    fn test_empty_hash_is_a_change_on_either_side() {
        let d1 = tmp_dir("eh-1");
        let d2 = tmp_dir("eh-2");
        create_state_db(&d1, &[("page", "https://ex.com/", "visited", "")]);
        create_state_db(&d2, &[("page", "https://ex.com/", "visited", "")]);

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.pages_changed, 1);
        assert_eq!(r.changed_pages.len(), 1);

        let d3 = tmp_dir("one-sided-hash-1");
        let d4 = tmp_dir("one-sided-hash-2");
        create_state_db(&d3, &[("page", "https://ex.com/", "visited", "abc")]);
        create_state_db(&d4, &[("page", "https://ex.com/", "visited", "")]);
        let r = diff(&d3, &d4).unwrap();
        assert_eq!(r.pages_changed, 1);
        assert_eq!(r.pages_same, 0);
        let entry = &r.changed_pages[0];
        assert_eq!((entry.status1.as_str(), entry.status2.as_str()), ("visited", "visited"));
        assert_eq!((entry.hash1.as_str(), entry.hash2.as_str()), ("abc", ""));
    }

    #[test]
    fn test_missing_state_db() {
        let d = tmp_dir("missing");
        let _ = std::fs::remove_dir_all(&d);
        let err = diff(&d, &d).unwrap_err();
        assert!(
            err.contains("state.db"),
            "expected state.db mention, got: {err}"
        );
        assert!(err.contains(&d.join("_grab").join("state.db").display().to_string()));
    }

    #[test]
    fn test_status_transition() {
        let d1 = tmp_dir("st-1");
        let d2 = tmp_dir("st-2");
        create_state_db(&d1, &[("page", "https://ex.com/", "failed", "")]);
        create_state_db(&d2, &[("page", "https://ex.com/", "visited", "abc")]);

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.pages_changed, 1);
        assert_eq!(r.pages_same, 0);
        assert_eq!(r.stats1.pages_ok, 0);
        assert_eq!(r.stats1.pages_fail, 1);
        assert_eq!(r.stats2.pages_ok, 1);
        assert_eq!(r.stats2.pages_fail, 0);
    }

    #[test]
    fn test_both_failed_is_same() {
        let d1 = tmp_dir("bf-1");
        let d2 = tmp_dir("bf-2");
        create_state_db(&d1, &[("page", "https://ex.com/", "failed", "")]);
        create_state_db(&d2, &[("page", "https://ex.com/", "failed", "")]);

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.pages_same, 1);
        assert_eq!(r.pages_changed, 0);
        assert!(r.changed_pages.is_empty());
    }

    #[test]
    fn test_empty_manifest() {
        let d1 = tmp_dir("em-1");
        let d2 = tmp_dir("em-2");
        create_state_db(&d1, &[]);
        create_state_db(&d2, &[]);

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.stats1.pages_ok, 0);
        assert_eq!(r.stats2.pages_ok, 0);
        assert_eq!(r.pages_same, 0);
    }

    #[test]
    fn test_root_stats() {
        let d1 = tmp_dir("rs-1");
        let d2 = tmp_dir("rs-2");
        create_state_db(
            &d1,
            &[
                ("page", "https://ex.com/a", "visited", "ha"),
                ("page", "https://ex.com/b", "failed", ""),
                ("asset", "https://ex.com/x.css", "done", "hx"),
                ("asset", "https://ex.com/y.png", "failed", ""),
                ("asset", "https://ex.com/z.js", "done", "hz"),
            ],
        );
        create_state_db(
            &d2,
            &[
                ("page", "https://ex.com/a", "visited", "ha"),
                ("page", "https://ex.com/b", "visited", "hb"),
                ("asset", "https://ex.com/x.css", "done", "hx"),
                ("asset", "https://ex.com/y.png", "failed", ""),
            ],
        );

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.stats1.pages_ok, 1);
        assert_eq!(r.stats1.pages_fail, 1);
        assert_eq!(r.stats1.assets_ok, 2);
        assert_eq!(r.stats1.assets_fail, 1);
        assert_eq!(r.stats2.pages_ok, 2);
        assert_eq!(r.stats2.pages_fail, 0);
        assert_eq!(r.stats2.assets_ok, 1);
        assert_eq!(r.stats2.assets_fail, 1);
        assert_eq!(r.assets_removed, 1);
        assert_eq!(r.pages_changed, 1);
        assert_eq!(r.changed_pages.len(), 1);
        assert_eq!(r.changed_pages[0].key, "https://ex.com/b");
    }

    #[test]
    fn test_file_entries() {
        let d1 = tmp_dir("files-1");
        let d2 = tmp_dir("files-2");
        create_state_db(&d1, &[]);
        create_state_db(&d2, &[]);
        std::fs::write(d1.join("same.txt"), "same").unwrap();
        std::fs::write(d1.join("changed.txt"), "old").unwrap();
        std::fs::write(d1.join("gone.txt"), "gone").unwrap();
        std::fs::write(d2.join("same.txt"), "same").unwrap();
        std::fs::write(d2.join("changed.txt"), "new").unwrap();
        std::fs::write(d2.join("new.txt"), "new").unwrap();
        std::fs::write(d1.join("_grab/ignored"), "one").unwrap();
        std::fs::write(d2.join("_grab/ignored"), "two").unwrap();

        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.files_same, 1);
        assert_eq!(r.files_added, 1);
        assert_eq!(r.files_removed, 1);
        assert_eq!(r.files_changed, 1);
        assert_eq!(r.changed_files, vec!["changed.txt"]);
        assert_eq!(r.added_files, vec!["new.txt"]);
        assert_eq!(r.removed_files, vec!["gone.txt"]);
    }

    #[test]
    fn test_files_ignore_only_the_top_level_grab_directory() {
        let d1 = tmp_dir("nested-1");
        let d2 = tmp_dir("nested-2");
        create_state_db(&d1, &[]);
        create_state_db(&d2, &[]);
        let nested = d1.join("site").join("_grab");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("keep.txt"), "keep").unwrap();
        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.files_removed, 1);
        assert_eq!(r.removed_files, vec!["site/_grab/keep.txt"]);
    }

    #[test]
    fn test_diffs_against_the_real_seen_schema() {
        let d1 = tmp_dir("real-1");
        let d2 = tmp_dir("real-2");
        for (directory, hash_value) in [(&d1, "abc"), (&d2, "xyz")] {
            let grab_dir = directory.join("_grab");
            std::fs::create_dir_all(&grab_dir).unwrap();
            let state_path = grab_dir.join("state.db");
            let seen = crate::seen::Seen::new(0);
            seen.open(&state_path).unwrap();
            let connection = Connection::open(&state_path).unwrap();
            connection
                .execute(
                    "INSERT INTO capture_manifest(kind, key, status, content_hash) VALUES('page', ?1, 'visited', ?2)",
                    params!["https://ex.com/", hash_value],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO capture_manifest(kind, key, status, content_hash) VALUES('asset', 'https://ex.com/s.css', 'done', 'hx')",
                    [],
                )
                .unwrap();
        }
        let r = diff(&d1, &d2).unwrap();
        assert_eq!(r.pages_changed, 1);
        assert_eq!(r.assets_same, 1);
    }

    #[test]
    fn test_is_success_matches_the_rust_status_sets() {
        assert!(is_success("page", "visited"));
        assert!(!is_success("page", "failed"));
        assert!(!is_success("page", "not_found"));
        assert!(is_success("asset", "done"));
        assert!(!is_success("asset", "failed"));
        assert!(!is_success("other", "visited"));
    }

    #[test]
    fn test_hash_file_hashes_the_bytes() {
        let root = std::env::temp_dir().join(format!("grab-diff-hash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("payload.bin"), b"grab").unwrap();
        let files = load_files(&root).unwrap();
        let entry = &files["payload.bin"];
        assert_eq!(entry.size, 4);
        let hex = entry
            .hash
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(
            hex,
            "234afbd5f044f3636494f368fb8dc1139c181caad86b15cdbc3cf16550acdcd0"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_load_files_reports_an_unreadable_root() {
        let root = tmp_dir("absent");
        let _ = std::fs::remove_dir_all(&root);
        let error = load_files(&root).unwrap_err();
        assert!(error.contains("failed to read directory"), "{error}");
    }

    fn layout_result() -> (PathBuf, DiffResult) {
        let d1 = tmp_dir("layout-1");
        let d2 = tmp_dir("layout-2");
        create_state_db(
            &d1,
            &[
                ("page", "https://ex.com/a", "visited", "ha"),
                ("page", "https://ex.com/b", "failed", ""),
                ("asset", "https://ex.com/x.css", "done", "hx"),
            ],
        );
        create_state_db(
            &d2,
            &[
                ("page", "https://ex.com/a", "visited", "ha"),
                ("page", "https://ex.com/b", "visited", "hb"),
                ("asset", "https://ex.com/x.css", "done", "hx"),
                ("asset", "https://ex.com/new.png", "done", "hn"),
            ],
        );
        std::fs::write(d1.join("index.html"), "one").unwrap();
        std::fs::write(d1.join("old.css"), "old").unwrap();
        std::fs::write(d1.join("style.css"), "v1").unwrap();
        std::fs::write(d2.join("index.html"), "one").unwrap();
        std::fs::write(d2.join("new.css"), "n").unwrap();
        std::fs::write(d2.join("other.css"), "o").unwrap();
        std::fs::write(d2.join("style.css"), "v2").unwrap();
        let result = diff(&d1, &d2).unwrap();
        (d1, result)
    }

    #[test]
    fn test_print_diff_layout() {
        let (root, result) = layout_result();
        assert!(!result.is_empty());
        let printed = format_diff(&result);
        assert_eq!(
            printed.lines().collect::<Vec<_>>(),
            vec![
                "Files (excluding _grab):     3 →     4   (    1 same,    2 new,    1 gone,    1 changed)",
                " Pages:    1 ok +   1 fail  →    2 ok +   0 fail   (   1 same,    0 new,    0 gone,    1 changed)",
                "Assets:    1 ok +   0 fail  →    2 ok +   0 fail   (   1 same,    1 new,    0 gone,    0 changed)",
                "",
                "Changed pages (1):",
                "  https://ex.com/b",
                "New pages (0):",
                "  (none)",
                "Gone pages (0):",
                "  (none)",
                "",
                "Changed files (1):",
                "  style.css",
                "",
                "New files (2):",
                "  new.css",
                "  other.css",
                "",
                "Gone files (1):",
                "  old.css",
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join("grab-diff-test-layout-2"));
    }

    #[test]
    fn test_print_diff_omits_the_file_sections_when_there_are_no_files() {
        let d1 = tmp_dir("quiet-1");
        let d2 = tmp_dir("quiet-2");
        create_state_db(&d1, &[("page", "https://ex.com/", "visited", "abc")]);
        create_state_db(&d2, &[("page", "https://ex.com/", "visited", "abc")]);
        let result = diff(&d1, &d2).unwrap();
        assert!(result.is_empty());
        let printed = format_diff(&result);
        assert_eq!(
            printed.lines().collect::<Vec<_>>(),
            vec![
                "Files (excluding _grab):     0 →     0   (    0 same,    0 new,    0 gone,    0 changed)",
                " Pages:    1 ok +   0 fail  →    1 ok +   0 fail   (   1 same,    0 new,    0 gone,    0 changed)",
                "Assets:    0 ok +   0 fail  →    0 ok +   0 fail   (   0 same,    0 new,    0 gone,    0 changed)",
                "Changed pages (0):",
                "  (none)",
                "New pages (0):",
                "  (none)",
                "Gone pages (0):",
                "  (none)",
            ]
        );
    }
}
