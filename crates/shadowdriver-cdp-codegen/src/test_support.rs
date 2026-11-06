//! Locating the compiler artifacts that tests need to compile generated code.
//!
//! Several tests take the emitted source and hand it to `rustc` together with
//! `deser`/`deser_json`/`deser_value`, which is the strongest available check that generated
//! code really compiles and round-trips. Where those rlibs live depends on the
//! toolchain's target-directory layout: a shared `deps/` beside the test
//! executable, or a per-unit `build/<crate>-<hash>/out/`. Both are searched, so
//! the compile tests are not tied to one layout.

use std::fs;
use std::path::{Path, PathBuf};

/// Every directory under the target directory that may hold dependency rlibs.
pub(crate) fn dependency_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    let mut current = std::env::current_exe()
        .expect("test executable path must be available")
        .parent()
        .map(Path::to_path_buf);
    while let Some(directory) = current {
        // Standard layout: rlibs sit beside the test executable.
        collect_immediate(directory.join("deps"), &mut directories);
        // Per-unit layout: one `out/` directory per compiled unit, under
        // either `build/<unit>/out` or `build/<crate>/<hash>/out`.
        if let Ok(entries) = fs::read_dir(directory.join("build")) {
            let mut units = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect::<Vec<_>>();
            units.sort();
            for unit in units {
                collect_out_directory(&unit, &mut directories);
                let Ok(children) = fs::read_dir(&unit) else {
                    continue;
                };
                for child in children.filter_map(Result::ok) {
                    collect_out_directory(&child.path(), &mut directories);
                }
            }
        }
        current = directory.parent().map(Path::to_path_buf);
    }
    directories.sort();
    directories.dedup();
    assert!(
        !directories.is_empty(),
        "no dependency directory was found above the test executable"
    );
    directories
}

fn collect_out_directory(unit: &Path, directories: &mut Vec<PathBuf>) {
    let out = unit.join("out");
    if out.is_dir() {
        directories.push(out);
    }
}

fn collect_immediate(directory: PathBuf, directories: &mut Vec<PathBuf>) {
    if directory.is_dir() {
        directories.push(directory);
    }
}

/// `--extern <name>=<artifact>` arguments for one selected artifact.
///
/// Cargo passes both the `.rlib` and its sibling `.rmeta`: a modern `.rlib` may
/// carry only a metadata stub with the full metadata in the sibling, and rustc
/// refuses the stub alone ("only metadata stub found for `rlib` dependency").
pub(crate) fn extern_arguments(name: &str, rlib: &Path) -> Vec<std::ffi::OsString> {
    let mut arguments = vec![
        std::ffi::OsString::from("--extern"),
        std::ffi::OsString::from(format!("{name}={}", rlib.display())),
    ];
    let metadata = rlib.with_extension("rmeta");
    if metadata.is_file() {
        arguments.push(std::ffi::OsString::from("--extern"));
        arguments.push(std::ffi::OsString::from(format!(
            "{name}={}",
            metadata.display()
        )));
    }
    arguments
}

/// `-L dependency=<dir>` arguments for every search directory.
pub(crate) fn dependency_search_arguments(directories: &[PathBuf]) -> Vec<std::ffi::OsString> {
    directories
        .iter()
        .flat_map(|directory| {
            [
                std::ffi::OsString::from("-L"),
                std::ffi::OsString::from(format!("dependency={}", directory.display())),
            ]
        })
        .collect()
}

/// RLIB artifacts whose file name starts with `prefix`, in every search
/// directory, in deterministic order.
pub(crate) fn find_rlibs(directories: &[PathBuf], prefix: &str) -> Vec<PathBuf> {
    let mut rlibs = Vec::new();
    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        rlibs.extend(
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension().and_then(|extension| extension.to_str()) == Some("rlib")
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with(prefix))
                }),
        );
    }
    rlibs.sort();
    rlibs.dedup();
    assert!(!rlibs.is_empty(), "no {prefix}* rlib was found");
    rlibs
}
