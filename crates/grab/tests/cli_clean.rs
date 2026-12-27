use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "grab-cli-clean-{name}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn test_clean_only_removes_grabs_managed_browser_profile() {
    let makefile = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../grab/Makefile");
    for target in ["clean", "clean-browser"] {
        let root = temp_dir(target);
        let home = root.join("home");
        let grab_profile = home.join(".cache/grab/profile-chromium");
        let shared_profile = home.join(".cache/shadowdriver/chromium-profile");
        let shared_extensions = home.join(".cache/shadowdriver/extensions");
        fs::create_dir_all(&grab_profile).unwrap();
        fs::create_dir_all(&shared_profile).unwrap();
        fs::create_dir_all(&shared_extensions).unwrap();
        fs::write(grab_profile.join("owned"), "grab").unwrap();
        fs::write(shared_profile.join("authenticated"), "keep").unwrap();
        fs::write(shared_extensions.join("extension.crx"), "keep").unwrap();
        let output = Command::new("make")
            .arg("-f")
            .arg(&makefile)
            .arg(target)
            .current_dir(&root)
            .env("HOME", &home)
            .output()
            .expect("run make");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!grab_profile.exists());
        assert_eq!(
            fs::read_to_string(shared_profile.join("authenticated")).unwrap(),
            "keep"
        );
        assert_eq!(
            fs::read_to_string(shared_extensions.join("extension.crx")).unwrap(),
            "keep"
        );
    }
}
