use sha2::{Digest, Sha256};
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const UBLOCK_ORIGIN_VERSION: &str = "1.72.0";
const UBLOCK_ORIGIN_URL: &str =
    "https://github.com/gorhill/uBlock/releases/download/1.72.0/uBlock0_1.72.0.chromium.zip";
const UBLOCK_ORIGIN_SHA256: &str =
    "c2900bbe9a783e645389cdeb19be632a033ad11d8bee7a94b0d0c316a20a2b05";

#[derive(Debug)]
pub enum UblockError {
    CacheDirUnavailable,
    ChecksumMismatch {
        expected: String,
        actual: String,
    },
    Io(std::io::Error),
    CommandFailed {
        command: String,
        status: Option<i32>,
        stderr: String,
    },
}

impl Display for UblockError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            UblockError::CacheDirUnavailable => {
                f.write_str("HOME is not set; cannot locate shadowdriver cache directory")
            }
            UblockError::ChecksumMismatch { expected, actual } => {
                write!(
                    f,
                    "uBlock Origin checksum mismatch: expected {expected}, got {actual}"
                )
            }
            UblockError::Io(err) => err.fmt(f),
            UblockError::CommandFailed {
                command,
                status,
                stderr,
            } => {
                write!(f, "{command} failed")?;
                if let Some(status) = status {
                    write!(f, " with status {status}")?;
                }
                if !stderr.trim().is_empty() {
                    write!(f, ": {}", stderr.trim())?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for UblockError {}

impl From<std::io::Error> for UblockError {
    fn from(value: std::io::Error) -> Self {
        UblockError::Io(value)
    }
}

pub async fn ensure_ublock_origin() -> Result<PathBuf, UblockError> {
    ensure_ublock_origin_in(default_cache_dir()?).await
}

pub async fn ensure_ublock_origin_in(cache_dir: PathBuf) -> Result<PathBuf, UblockError> {
    crate::rt::spawn_blocking(move || ensure_ublock_origin_in_blocking(&cache_dir))
        .await
        .map_err(|err| UblockError::Io(std::io::Error::other(err)))?
}

fn ensure_ublock_origin_in_blocking(cache_dir: &Path) -> Result<PathBuf, UblockError> {
    let extension_dir = ublock_origin_dir(cache_dir);
    if is_unpacked_extension(&extension_dir) {
        return Ok(extension_dir);
    }

    if extension_dir.exists() {
        std::fs::remove_dir_all(&extension_dir)?;
    }

    download_verify_unpack(&extension_dir)?;
    Ok(extension_dir)
}

fn default_cache_dir() -> Result<PathBuf, UblockError> {
    if let Some(path) = std::env::var_os("SHADOWDRIVER_CACHE_DIR") {
        return Ok(PathBuf::from(path));
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or(UblockError::CacheDirUnavailable)?;
    Ok(home.join(".cache").join("shadowdriver"))
}

fn ublock_origin_dir(cache_dir: &Path) -> PathBuf {
    cache_dir
        .join("extensions")
        .join("ublock-origin")
        .join(UBLOCK_ORIGIN_VERSION)
        .join("chromium")
}

fn download_verify_unpack(extension_dir: &Path) -> Result<(), UblockError> {
    let parent = extension_dir.parent().ok_or_else(|| {
        UblockError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "extension directory has no parent",
        ))
    })?;
    std::fs::create_dir_all(parent)?;
    let tmp_dir = parent.join(format!(
        ".chromium.tmp-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    if tmp_dir.exists() {
        std::fs::remove_dir_all(&tmp_dir)?;
    }
    std::fs::create_dir_all(&tmp_dir)?;
    let zip_path = tmp_dir.join("ublock-origin.zip");

    let result = (|| {
        run_command(
            Command::new("curl")
                .arg("-L")
                .arg("--fail")
                .arg("--silent")
                .arg("--show-error")
                .arg("-o")
                .arg(&zip_path)
                .arg(UBLOCK_ORIGIN_URL),
        )?;
        verify_file_sha256(&zip_path, UBLOCK_ORIGIN_SHA256)?;
        run_command(
            Command::new("unzip")
                .arg("-q")
                .arg(&zip_path)
                .arg("-d")
                .arg(&tmp_dir),
        )?;
        let Some(unpacked_dir) = find_unpacked_extension_dir(&tmp_dir)? else {
            return Err(UblockError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "uBlock Origin archive did not contain manifest.json",
            )));
        };

        if extension_dir.exists() {
            std::fs::remove_dir_all(extension_dir)?;
        }
        std::fs::rename(&unpacked_dir, extension_dir)?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp_dir);
    result
}

fn verify_file_sha256(path: &Path, expected: &str) -> Result<(), UblockError> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    let actual = format!("{:x}", hasher.finalize());
    if actual == expected {
        return Ok(());
    }
    Err(UblockError::ChecksumMismatch {
        expected: expected.to_owned(),
        actual,
    })
}

fn run_command(command: &mut Command) -> Result<(), UblockError> {
    let name = command_name(command);
    let output = command.output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(UblockError::CommandFailed {
        command: name,
        status: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn command_name(command: &Command) -> String {
    let mut parts = vec![command.get_program().to_string_lossy().into_owned()];
    parts.extend(
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned()),
    );
    parts.join(" ")
}

fn is_unpacked_extension(path: &Path) -> bool {
    path.join("manifest.json").is_file()
}

fn find_unpacked_extension_dir(root: &Path) -> Result<Option<PathBuf>, UblockError> {
    if is_unpacked_extension(root) {
        return Ok(Some(root.to_path_buf()));
    }
    let mut matches = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() && is_unpacked_extension(&path) {
            matches.push(path);
        }
    }
    if matches.len() == 1 {
        Ok(matches.pop())
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_mismatch_fails_closed() {
        let root = temp_dir("shadowdriver-ublock-checksum");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("bad.zip");
        std::fs::write(&path, b"not ublock").unwrap();

        let err = verify_file_sha256(&path, UBLOCK_ORIGIN_SHA256).unwrap_err();
        assert!(matches!(
            err,
            UblockError::ChecksumMismatch { expected, actual }
                if expected == UBLOCK_ORIGIN_SHA256
                    && actual == "40cf5f7df0c4d093be0412cef10f3fa39d0a7f42c0a730e3e1bcbcc0f8711781"
        ));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn checksum_matches_empty_and_multibuffer_files() {
        let root = temp_dir("shadowdriver-ublock-sha256");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("bytes");
        assert!(matches!(
            verify_file_sha256(&path, UBLOCK_ORIGIN_SHA256),
            Err(UblockError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound
        ));

        std::fs::write(&path, []).unwrap();
        verify_file_sha256(&path, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855").unwrap();
        let mut bytes = (0u8..=255).collect::<Vec<_>>().repeat(193);
        bytes.extend_from_slice(b"tail");
        std::fs::write(&path, bytes).unwrap();
        verify_file_sha256(&path, "a94ecb91488b5c2a66d175f5ffb15cfc3da6965b52840c4bb81d8f02aeff334a").unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_path_is_versioned() {
        let path = ublock_origin_dir(Path::new("/tmp/shadowdriver-cache"));
        assert_eq!(
            path,
            PathBuf::from("/tmp/shadowdriver-cache/extensions/ublock-origin/1.72.0/chromium")
        );
    }

    #[test]
    fn existing_unpacked_extension_is_reused_without_download() {
        futures_lite::future::block_on(async {
            let root = temp_dir("shadowdriver-ublock-cache");
            let extension_dir = ublock_origin_dir(&root);
            std::fs::create_dir_all(&extension_dir).unwrap();
            std::fs::write(extension_dir.join("manifest.json"), "{}").unwrap();

            assert_eq!(
                ensure_ublock_origin_in(root.clone()).await.unwrap(),
                extension_dir
            );
            std::fs::remove_dir_all(root).ok();
        });
    }

    #[test]
    #[ignore = "requires public internet access to download uBlock Origin"]
    fn downloads_verifies_and_reuses_ublock_origin() {
        futures_lite::future::block_on(async {
            let root = temp_dir("shadowdriver-ublock-download");
            let extension_dir = ensure_ublock_origin_in(root.clone()).await.unwrap();
            assert!(extension_dir.join("manifest.json").is_file());
            assert_eq!(
                ensure_ublock_origin_in(root.clone()).await.unwrap(),
                extension_dir
            );
            std::fs::remove_dir_all(root).ok();
        });
    }

    fn temp_dir(prefix: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
    }
}
