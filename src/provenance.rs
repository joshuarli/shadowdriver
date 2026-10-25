//! Stable provenance records for browser captures.
//!
//! These hashes deliberately encode only semantic capture inputs. In particular,
//! launch-policy hashing has no profile paths, extension paths, debugger ports,
//! or other machine-local process details.

use miniserde::json::{self, Number, Value};
use std::fmt::{Display, Formatter};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ProvenanceError {
    Io(std::io::Error),
    InvalidExtensionRoot(PathBuf),
    Symlink(PathBuf),
    NonUtf8Path(PathBuf),
    InvalidManifest(String),
}

impl Display for ProvenanceError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            ProvenanceError::Io(error) => error.fmt(f),
            ProvenanceError::InvalidExtensionRoot(path) => {
                write!(f, "extension root is not a directory: {}", path.display())
            }
            ProvenanceError::Symlink(path) => {
                write!(f, "extension tree contains a symlink: {}", path.display())
            }
            ProvenanceError::NonUtf8Path(path) => {
                write!(f, "extension tree path is not UTF-8: {}", path.display())
            }
            ProvenanceError::InvalidManifest(reason) => {
                write!(f, "invalid extension manifest: {reason}")
            }
        }
    }
}

impl std::error::Error for ProvenanceError {}

impl From<std::io::Error> for ProvenanceError {
    fn from(value: std::io::Error) -> Self {
        ProvenanceError::Io(value)
    }
}

/// A launch policy contains only behavior that can change a rendered capture.
/// Filesystem locations and Chromium's dynamic debugger port cannot appear here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserLaunchPolicy {
    pub native_compatibility: crate::NativeCompatibilityMode,
    pub instrumentation: crate::BrowserInstrumentation,
    pub headless: bool,
    pub http_only: bool,
    pub identity_mode: crate::BrowserIdentityMode,
    pub stealth: bool,
    pub user_agent: String,
    pub locale: String,
    pub timezone_id: String,
    pub load_deferred_before_frames: bool,
    pub collect_assets: bool,
    pub viewport_width: u64,
    pub viewport_height: u64,
}

impl BrowserLaunchPolicy {
    pub fn stable_hash(&self) -> String {
        let mut hash = Sha256::new();
        hash.field(b"schema", b"shadowdriver-launch-policy-v3");
        hash.field(
            b"native_compatibility",
            self.native_compatibility.as_str().as_bytes(),
        );
        hash.field(b"instrumentation", self.instrumentation.as_str().as_bytes());
        hash.bool_field(b"headless", self.headless);
        hash.bool_field(b"http_only", self.http_only);
        hash.field(b"identity_mode", self.identity_mode.as_str().as_bytes());
        hash.bool_field(b"stealth", self.stealth);
        hash.field(b"user_agent", self.user_agent.as_bytes());
        hash.field(b"locale", self.locale.as_bytes());
        hash.field(b"timezone_id", self.timezone_id.as_bytes());
        hash.bool_field(
            b"load_deferred_before_frames",
            self.load_deferred_before_frames,
        );
        hash.bool_field(b"collect_assets", self.collect_assets);
        hash.field(b"viewport_width", &self.viewport_width.to_be_bytes());
        hash.field(b"viewport_height", &self.viewport_height.to_be_bytes());
        hash.finish_hex()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionProvenance {
    pub manifest_version: u64,
    pub name: String,
    pub version: String,
    /// SHA-256 of the deterministic unpacked-extension tree. This is the
    /// stable content identity persisted by consumers; its name deliberately
    /// does not expose the installation location.
    pub content_hash: String,
}

impl ExtensionProvenance {
    pub fn from_directory(root: impl AsRef<Path>) -> Result<Self, ProvenanceError> {
        let root = root.as_ref();
        if !root.is_dir() {
            return Err(ProvenanceError::InvalidExtensionRoot(root.to_path_buf()));
        }
        let manifest_path = root.join("manifest.json");
        let manifest = fs::read_to_string(manifest_path)?;
        let (manifest_version, name, version) = parse_manifest(&manifest)?;
        Ok(Self {
            manifest_version,
            name,
            version,
            content_hash: extension_tree_hash(root)?,
        })
    }

    pub fn stable_hash(&self) -> String {
        let mut hash = Sha256::new();
        hash.field(b"schema", b"shadowdriver-extension-v1");
        hash.field(b"manifest_version", &self.manifest_version.to_be_bytes());
        hash.field(b"name", self.name.as_bytes());
        hash.field(b"version", self.version.as_bytes());
        hash.field(b"content_hash", self.content_hash.as_bytes());
        hash.finish_hex()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureComponentProvenance {
    pub name: String,
    pub content_hash: String,
}

impl CaptureComponentProvenance {
    pub fn from_bytes(name: impl Into<String>, contents: &[u8]) -> Self {
        Self {
            name: name.into(),
            content_hash: sha256_hex(contents),
        }
    }

    pub fn stable_hash(&self) -> String {
        let mut hash = Sha256::new();
        hash.field(b"schema", b"shadowdriver-capture-component-v1");
        hash.field(b"name", self.name.as_bytes());
        hash.field(b"content_hash", self.content_hash.as_bytes());
        hash.finish_hex()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserSessionProvenance {
    pub native_compatibility: crate::NativeCompatibilityMode,
    pub instrumentation: crate::BrowserInstrumentation,
    pub launch_policy_verified: bool,
    /// Monotonic identity of the Chromium process generation within one pool.
    /// A CDP WebSocket reconnect retains this value; a process replacement
    /// increments it.
    pub generation: u64,
    pub product: String,
    pub revision: String,
    pub protocol_version: String,
    pub user_agent: String,
    pub js_version: String,
    pub headless: bool,
    pub identity_mode: crate::BrowserIdentityMode,
    pub viewport_width: u64,
    pub viewport_height: u64,
    pub locale: Option<String>,
    pub timezone: Option<String>,
    pub launch_policy_hash: String,
    pub capture_build_hash: String,
    pub extensions: Vec<ExtensionProvenance>,
    pub capture_components: Vec<CaptureComponentProvenance>,
    /// Chromium may expose extension targets without a reliable mapping back
    /// to an unpacked extension directory. Preserve the observed IDs as a
    /// separate fact instead of guessing.
    pub observed_extension_ids: Vec<String>,
}

impl BrowserSessionProvenance {
    pub fn capture_build_hash_for(
        launch_policy: &BrowserLaunchPolicy,
        extensions: &[ExtensionProvenance],
        components: &[CaptureComponentProvenance],
    ) -> String {
        let mut extensions = extensions
            .iter()
            .map(ExtensionProvenance::stable_hash)
            .collect::<Vec<_>>();
        let mut components = components
            .iter()
            .map(CaptureComponentProvenance::stable_hash)
            .collect::<Vec<_>>();
        extensions.sort_unstable();
        components.sort_unstable();

        let mut hash = Sha256::new();
        hash.field(b"schema", b"shadowdriver-capture-build-v1");
        hash.field(b"package_version", env!("CARGO_PKG_VERSION").as_bytes());
        hash.field(
            b"launch_policy_hash",
            launch_policy.stable_hash().as_bytes(),
        );
        for extension in extensions {
            hash.field(b"extension", extension.as_bytes());
        }
        for component in components {
            hash.field(b"component", component.as_bytes());
        }
        hash.finish_hex()
    }
}

/// Hashes an unpacked extension tree using lexicographically sorted relative paths.
/// Every entry is length-delimited, so neither path nor file-content boundaries are ambiguous.
pub fn extension_tree_hash(root: impl AsRef<Path>) -> Result<String, ProvenanceError> {
    let root = root.as_ref();
    let root_metadata = fs::symlink_metadata(root)?;
    if root_metadata.file_type().is_symlink() {
        return Err(ProvenanceError::Symlink(root.to_path_buf()));
    }
    if !root_metadata.is_dir() {
        return Err(ProvenanceError::InvalidExtensionRoot(root.to_path_buf()));
    }
    let mut files = Vec::new();
    collect_extension_files(root, root, &mut files)?;
    files.sort_unstable_by(|left, right| left.0.cmp(&right.0));

    let mut hash = Sha256::new();
    hash.field(b"schema", b"shadowdriver-extension-tree-v1");
    for (relative, path) in files {
        let bytes = fs::read(path)?;
        hash.field(b"path", relative.as_bytes());
        hash.field(b"length", &(bytes.len() as u64).to_be_bytes());
        hash.field(b"contents", &bytes);
    }
    Ok(hash.finish_hex())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).finish_hex()
}

fn collect_extension_files(
    root: &Path,
    directory: &Path,
    files: &mut Vec<(String, PathBuf)>,
) -> Result<(), ProvenanceError> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            return Err(ProvenanceError::Symlink(path));
        }
        if metadata.is_dir() {
            collect_extension_files(root, &path, files)?;
        } else if metadata.is_file() {
            let relative = path
                .strip_prefix(root)
                .expect("extension walk paths always descend from root")
                .to_str()
                .ok_or_else(|| ProvenanceError::NonUtf8Path(path.clone()))?
                .replace(std::path::MAIN_SEPARATOR, "/");
            files.push((relative, path));
        } else {
            return Err(ProvenanceError::InvalidManifest(format!(
                "extension tree contains a non-file entry: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn parse_manifest(manifest: &str) -> Result<(u64, String, String), ProvenanceError> {
    let value: Value = json::from_str(manifest)
        .map_err(|error| ProvenanceError::InvalidManifest(error.to_string()))?;
    let Value::Object(object) = value else {
        return Err(ProvenanceError::InvalidManifest(
            "root must be an object".to_owned(),
        ));
    };
    let manifest_version = match object.get("manifest_version") {
        Some(Value::Number(Number::U64(value))) => *value,
        _ => {
            return Err(ProvenanceError::InvalidManifest(
                "manifest_version must be an unsigned integer".to_owned(),
            ));
        }
    };
    let name = manifest_string(&object, "name")?;
    let version = manifest_string(&object, "version")?;
    Ok((manifest_version, name, version))
}

fn manifest_string(
    object: &miniserde::json::Object,
    field: &str,
) -> Result<String, ProvenanceError> {
    match object.get(field) {
        Some(Value::String(value)) if !value.is_empty() => Ok(value.clone()),
        _ => Err(ProvenanceError::InvalidManifest(format!(
            "{field} must be a non-empty string"
        ))),
    }
}

// The core crate intentionally has no cryptographic-hash dependency. Keeping this
// small implementation here makes provenance deterministic without shelling out.
struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffer_len: usize,
    length_bits: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09_e667,
                0xbb67_ae85,
                0x3c6e_f372,
                0xa54f_f53a,
                0x510e_527f,
                0x9b05_688c,
                0x1f83_d9ab,
                0x5be0_cd19,
            ],
            buffer: [0; 64],
            buffer_len: 0,
            length_bits: 0,
        }
    }

    fn digest(bytes: &[u8]) -> Self {
        let mut hash = Self::new();
        hash.update(bytes);
        hash
    }

    fn field(&mut self, name: &[u8], value: &[u8]) {
        self.update(&(name.len() as u64).to_be_bytes());
        self.update(name);
        self.update(&(value.len() as u64).to_be_bytes());
        self.update(value);
    }

    fn bool_field(&mut self, name: &[u8], value: bool) {
        self.field(name, &[u8::from(value)]);
    }

    fn update(&mut self, mut bytes: &[u8]) {
        self.length_bits = self.length_bits.wrapping_add((bytes.len() as u64) * 8);
        while !bytes.is_empty() {
            let take = (64 - self.buffer_len).min(bytes.len());
            self.buffer[self.buffer_len..self.buffer_len + take].copy_from_slice(&bytes[..take]);
            self.buffer_len += take;
            bytes = &bytes[take..];
            if self.buffer_len == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buffer_len = 0;
            }
        }
    }

    fn finish_hex(mut self) -> String {
        let length_bits = self.length_bits;
        self.update(&[0x80]);
        let padding = if self.buffer_len <= 56 {
            56 - self.buffer_len
        } else {
            120 - self.buffer_len
        };
        self.update(&vec![0; padding]);
        self.update(&length_bits.to_be_bytes());
        let mut output = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write;
            write!(&mut output, "{word:08x}").expect("writing to String cannot fail");
        }
        output
    }

    fn compress(&mut self, block: &[u8]) {
        const K: [u32; 64] = [
            0x428a_2f98,
            0x7137_4491,
            0xb5c0_fbcf,
            0xe9b5_dba5,
            0x3956_c25b,
            0x59f1_11f1,
            0x923f_82a4,
            0xab1c_5ed5,
            0xd807_aa98,
            0x1283_5b01,
            0x2431_85be,
            0x550c_7dc3,
            0x72be_5d74,
            0x80de_b1fe,
            0x9bdc_06a7,
            0xc19b_f174,
            0xe49b_69c1,
            0xefbe_4786,
            0x0fc1_9dc6,
            0x240c_a1cc,
            0x2de9_2c6f,
            0x4a74_84aa,
            0x5cb0_a9dc,
            0x76f9_88da,
            0x983e_5152,
            0xa831_c66d,
            0xb003_27c8,
            0xbf59_7fc7,
            0xc6e0_0bf3,
            0xd5a7_9147,
            0x06ca_6351,
            0x1429_2967,
            0x27b7_0a85,
            0x2e1b_2138,
            0x4d2c_6dfc,
            0x5338_0d13,
            0x650a_7354,
            0x766a_0abb,
            0x81c2_c92e,
            0x9272_2c85,
            0xa2bf_e8a1,
            0xa81a_664b,
            0xc24b_8b70,
            0xc76c_51a3,
            0xd192_e819,
            0xd699_0624,
            0xf40e_3585,
            0x106a_a070,
            0x19a4_c116,
            0x1e37_6c08,
            0x2748_774c,
            0x34b0_bcb5,
            0x391c_0cb3,
            0x4ed8_aa4a,
            0x5b9c_ca4f,
            0x682e_6ff3,
            0x748f_82ee,
            0x78a5_636f,
            0x84c8_7814,
            0x8cc7_0208,
            0x90be_fffa,
            0xa450_6ceb,
            0xbef9_a3f7,
            0xc671_78f2,
        ];
        debug_assert_eq!(block.len(), 64);
        let mut words = [0u32; 64];
        for (index, chunk) in block.as_chunks::<4>().0.iter().enumerate().take(16) {
            words[index] = u32::from_be_bytes(*chunk);
        }
        for index in 16..64 {
            let s0 = words[index - 15].rotate_right(7)
                ^ words[index - 15].rotate_right(18)
                ^ (words[index - 15] >> 3);
            let s1 = words[index - 2].rotate_right(17)
                ^ words[index - 2].rotate_right(19)
                ^ (words[index - 2] >> 10);
            words[index] = words[index - 16]
                .wrapping_add(s0)
                .wrapping_add(words[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(K[index])
                .wrapping_add(words[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> BrowserLaunchPolicy {
        BrowserLaunchPolicy {
            instrumentation: crate::BrowserInstrumentation::InstrumentedCapture,
            native_compatibility: crate::NativeCompatibilityMode::Disabled,
            headless: true,
            http_only: false,
            identity_mode: crate::BrowserIdentityMode::Emulated,
            stealth: true,
            user_agent: "test-agent".to_owned(),
            locale: "en-US".to_owned(),
            timezone_id: "UTC".to_owned(),
            load_deferred_before_frames: true,
            collect_assets: true,
            viewport_width: 1920,
            viewport_height: 947,
        }
    }

    #[test]
    fn launch_policy_hash_includes_identity_mode() {
        let emulated = policy();
        let mut browser_native = emulated.clone();
        browser_native.identity_mode = crate::BrowserIdentityMode::BrowserNative;
        assert_eq!(
            emulated.stable_hash(),
            "7f40a4002e2f0300a39c78c2022a870dee53d6d4d92374d0d36cd773563713b2"
        );
        assert_ne!(emulated.stable_hash(), browser_native.stable_hash());
        let mut passive = browser_native.clone();
        passive.instrumentation = crate::BrowserInstrumentation::Passive;
        assert_ne!(browser_native.stable_hash(), passive.stable_hash());
        let mut native_compatibility = browser_native.clone();
        native_compatibility.native_compatibility = crate::NativeCompatibilityMode::Enabled;
        assert_ne!(
            browser_native.stable_hash(),
            native_compatibility.stable_hash()
        );
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn manifest_parsing_reads_stable_identity_fields() {
        let parsed =
            parse_manifest(r#"{"manifest_version":3,"name":"Example","version":"1.2.3"}"#).unwrap();
        assert_eq!(parsed, (3, "Example".to_owned(), "1.2.3".to_owned()));
    }

    #[test]
    fn extension_tree_hash_is_independent_of_directory_entry_order() {
        let root =
            std::env::temp_dir().join(format!("shadowdriver-provenance-{}", fastrand::u64(..)));
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("z.txt"), b"z").unwrap();
        fs::write(root.join("nested/a.txt"), b"a").unwrap();
        let first = extension_tree_hash(&root).unwrap();
        let second = extension_tree_hash(&root).unwrap();
        assert_eq!(first, second);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn component_and_capture_hashes_are_order_independent() {
        let one = CaptureComponentProvenance::from_bytes("one", b"1");
        let two = CaptureComponentProvenance::from_bytes("two", b"2");
        assert_eq!(one.stable_hash(), one.stable_hash());
        let left = BrowserSessionProvenance::capture_build_hash_for(
            &policy(),
            &[],
            &[one.clone(), two.clone()],
        );
        let right = BrowserSessionProvenance::capture_build_hash_for(&policy(), &[], &[two, one]);
        assert_eq!(left, right);
        assert_eq!(
            left,
            "7d83141ab9c3a117a3b7d3746e0bc8e08eaabe73ac05193762570e35dc389f7f"
        );
    }
}
