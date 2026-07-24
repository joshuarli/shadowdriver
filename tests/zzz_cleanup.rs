mod support;

#[test]
fn zzz_cleanup_managed_browser_profiles() {
    let root = support::configure_rust_test_cache();
    shadowdriver::process::kill_all_managed_browsers();
    let _ = std::fs::remove_dir_all(root);
}
