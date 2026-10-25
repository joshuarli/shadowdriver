use std::env;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PYO3_PYTHON");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "macos" && target_os != "linux" {
        return;
    }
    let interpreter = env::var("PYO3_PYTHON").unwrap_or_else(|_| "python3".to_string());
    let mut probe = Command::new(interpreter);
    probe.args([
        "-c",
        "import sysconfig; print(sysconfig.get_config_var(\"LIBDIR\"))",
    ]);
    if let Ok(output) = probe.output() {
        if output.status.success() {
            let dir = String::from_utf8_lossy(&output.stdout);
            let dir = dir.trim();
            if !dir.is_empty() {
                println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
            }
        }
    }
}
