#![allow(dead_code)]

pub mod chromium;
pub mod http;

pub fn rust_test_cache_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(".work/tmp/shadowdriver-rust-tests")
}

pub fn configure_rust_test_cache() -> std::path::PathBuf {
    let root = rust_test_cache_dir();
    std::fs::create_dir_all(&root).expect("create Rust test cache directory");
    unsafe { std::env::set_var("SHADOWDRIVER_CACHE_DIR", &root) };
    root
}
