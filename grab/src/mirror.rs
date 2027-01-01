//! Root-relative filesystem operations for mirror artifacts.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn atomic_write(root: &Path, relative: &str, data: &[u8]) -> Result<(), String> {
    let (parent, name) = open_parent(root, relative, true)?;
    let serial = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = format!(".{name}.{}-{serial}.tmp", std::process::id());
    let temp_path = parent.join(&temporary);
    let result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .map_err(|error| format!("open parent: stage {temporary}: {error}"))?;
        file.write_all(data)
            .map_err(|error| format!("write: {error}"))?;
        file.sync_all().map_err(|error| format!("sync file: {error}"))?;
        drop(file);
        fs::rename(&temp_path, parent.join(name)).map_err(|error| format!("rename: {error}"))?;
        if let Ok(directory) = File::open(&parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

pub(crate) fn atomic_copy(
    root: &Path,
    relative: &str,
    source: &Path,
    max_bytes: u64,
) -> Result<(u64, String), String> {
    let (parent, name) = open_parent(root, relative, true)?;
    let serial = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = format!(".{name}.{}-{serial}.tmp", std::process::id());
    let temp_path = parent.join(&temporary);
    let result = (|| -> Result<(u64, String), String> {
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .map_err(|error| format!("open parent: stage {temporary}: {error}"))?;
        let mut input = File::open(source).map_err(|error| format!("stage: {error}"))?;
        let mut hasher = Sha256::new();
        let mut size: u64 = 0;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = input.read(&mut buffer).map_err(|error| format!("stage: {error}"))?;
            if read == 0 {
                break;
            }
            if max_bytes > 0 && size + read as u64 > max_bytes {
                return Err(format!("source exceeds the {max_bytes}-byte limit"));
            }
            output
                .write_all(&buffer[..read])
                .map_err(|error| format!("write: {error}"))?;
            hasher.update(&buffer[..read]);
            size += read as u64;
        }
        output.sync_all().map_err(|error| format!("sync file: {error}"))?;
        drop(output);
        fs::rename(&temp_path, parent.join(name)).map_err(|error| format!("rename: {error}"))?;
        if let Ok(directory) = File::open(&parent) {
            let _ = directory.sync_all();
        }
        Ok((size, format!("{:x}", hasher.finalize())))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

pub(crate) fn file_info(root: &Path, relative: &str) -> Result<(u64, String), String> {
    let (parent, name) = open_parent(root, relative, false)?;
    let path = parent.join(name);
    let metadata = fs::symlink_metadata(&path).map_err(|error| format!("{error}"))?;
    if !metadata.file_type().is_file() {
        return Err("mirror artifact is not a regular file".to_string());
    }
    let mut file = File::open(&path).map_err(|error| format!("{error}"))?;
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| format!("{error}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    Ok((size, format!("{:x}", hasher.finalize())))
}

pub(crate) fn is_file(root: &Path, relative: &str) -> bool {
    file_info(root, relative).is_ok()
}

pub(crate) fn read_bytes(root: &Path, relative: &str) -> Result<Vec<u8>, String> {
    let (parent, name) = open_parent(root, relative, false)?;
    let path = parent.join(name);
    let metadata = fs::symlink_metadata(&path).map_err(|error| format!("{error}"))?;
    if !metadata.file_type().is_file() {
        return Err("mirror artifact is not a regular file".to_string());
    }
    fs::read(&path).map_err(|error| format!("{error}"))
}

pub(crate) fn unlink(root: &Path, relative: &str) -> Result<(), String> {
    let (parent, name) = open_parent(root, relative, false)?;
    fs::remove_file(parent.join(name)).map_err(|error| format!("{error}"))
}

pub(crate) fn link_file(root: &Path, canon: &str, target: &str) -> Result<(), String> {
    let (target_parent, target_name) = open_parent(root, target, true)?;
    let (canon_parent, canon_name) = open_parent(root, canon, false)?;
    let source = canon_parent.join(canon_name);
    let destination = target_parent.join(target_name);
    let _ = fs::remove_file(&destination);
    fs::hard_link(&source, &destination).map_err(|error| format!("hard link: {error}"))
}

fn validate_relative(relative: &str) -> Result<Vec<&str>, String> {
    if relative.is_empty() || relative.starts_with('/') {
        return Err(format!("refusing to write outside mirror root: {relative}"));
    }
    let parts: Vec<&str> = relative.split('/').collect();
    if parts.is_empty() || parts.iter().any(|part| matches!(*part, "" | "." | "..")) {
        return Err(format!("refusing to write outside mirror root: {relative}"));
    }
    Ok(parts)
}

fn open_parent(root: &Path, relative: &str, create: bool) -> Result<(PathBuf, String), String> {
    let parts = validate_relative(relative)?;
    if create {
        fs::create_dir_all(root).map_err(|error| format!("open parent: {error}"))?;
    }
    let mut current = fs::canonicalize(root).map_err(|error| format!("open parent: {error}"))?;
    for part in &parts[..parts.len() - 1] {
        current.push(part);
        if create {
            match fs::create_dir(&current) {
                Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                    return Err(format!("open parent: create {}: {error}", current.display()));
                }
                _ => {}
            }
        }
        let metadata = fs::symlink_metadata(&current).map_err(|error| format!("open parent: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "open parent: refusing symlink parent {}",
                current.display()
            ));
        }
        if !metadata.is_dir() {
            return Err(format!(
                "open parent: {} is not a directory",
                current.display()
            ));
        }
    }
    Ok((current, parts[parts.len() - 1].to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "grab-mirror-{name}-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn atomic_write_creates_nested_directories_and_replaces_atomically() {
        let root = root("write");
        atomic_write(&root, "deep/nested/page.html", b"one").unwrap();
        assert_eq!(
            mirror_read(&root, "deep/nested/page.html"),
            b"one"
        );
        atomic_write(&root, "deep/nested/page.html", b"two").unwrap();
        assert_eq!(
            mirror_read(&root, "deep/nested/page.html"),
            b"two"
        );
        let leftovers: Vec<_> = fs::read_dir(root.join("deep/nested"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn concurrent_writes_share_new_parent_directories() {
        let root = root("concurrent");
        for round in 0..50 {
            let start = std::sync::Barrier::new(8);
            std::thread::scope(|scope| {
                for writer in 0..8 {
                    let (root, start) = (&root, &start);
                    scope.spawn(move || {
                        start.wait();
                        atomic_write(root, &format!("{round}/a/b/c/{writer}"), b"x").unwrap();
                    });
                }
            });
        }
        let _ = fs::remove_dir_all(root);
    }

    fn mirror_read(root: &Path, relative: &str) -> Vec<u8> {
        fs::read(root.join(relative)).unwrap()
    }

    #[test]
    fn atomic_write_refuses_traversal_and_symlink_parents() {
        let root = root("symlink");
        assert_eq!(
            atomic_write(&root, "/escape.html", b"x").unwrap_err(),
            "refusing to write outside mirror root: /escape.html"
        );
        assert_eq!(
            atomic_write(&root, "../escape.html", b"x").unwrap_err(),
            "refusing to write outside mirror root: ../escape.html"
        );
        let outside = root.with_file_name(format!(
            "{}-outside",
            root.file_name().unwrap().to_string_lossy()
        ));
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
        let error = atomic_write(&root, "linked/page.html", b"escape").unwrap_err();
        assert!(error.contains("symlink"));
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn atomic_copy_enforces_the_limit_and_file_checks_reject_symlinks() {
        let root = root("copy");
        let source = root.with_file_name(format!(
            "{}-source",
            root.file_name().unwrap().to_string_lossy()
        ));
        fs::write(&source, b"payload").unwrap();
        assert_eq!(atomic_copy(&root, "_grab/a.bin", &source, 0).unwrap().0, 7);
        assert_eq!(mirror_read(&root, "_grab/a.bin"), b"payload");
        assert!(atomic_copy(&root, "_grab/b.bin", &source, 3).unwrap_err().contains("exceeds"));
        assert!(is_file(&root, "_grab/a.bin"));
        let link = root.join("_grab/link.bin");
        std::os::unix::fs::symlink(root.join("_grab/a.bin"), &link).unwrap();
        assert!(file_info(&root, "_grab/link.bin").is_err());
        let _ = fs::remove_file(source);
        let _ = fs::remove_dir_all(root);
    }
}
