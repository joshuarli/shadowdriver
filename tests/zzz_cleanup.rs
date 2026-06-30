#[test]
fn zzz_cleanup_managed_browser_profiles() {
    shadowdriver::process::kill_all_managed_browsers();
}
