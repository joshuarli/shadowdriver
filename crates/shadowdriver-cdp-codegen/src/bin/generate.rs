//! Maintainer-only codegen CLI.
//!
//! ```text
//! cargo run -p shadowdriver-cdp-codegen -- generate            # offline regeneration
//! cargo run -p shadowdriver-cdp-codegen -- check               # drift check, no writes
//! cargo run -p shadowdriver-cdp-codegen -- update <commit-sha> # refresh from upstream
//! ```

use shadowdriver_cdp_codegen::{check, generate, update, CodegenPaths};
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> &'static str {
    "usage: shadowdriver-cdp-codegen <generate|check|update <commit-sha>>"
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let protocol_directory = manifest.join("protocol");
    let generated_directory = manifest
        .parent()
        .expect("the codegen crate lives inside the crates directory")
        .join("shadowdriver-cdp-protocol")
        .join("src")
        .join("generated");
    let paths = CodegenPaths::new(protocol_directory, generated_directory);
    if matches!(command.as_deref(), Some("generate" | "update")) {
        if let Err(error) = std::fs::create_dir_all(paths.generated_directory()) {
            eprintln!(
                "cannot create {}: {error}",
                paths.generated_directory().display()
            );
            return ExitCode::FAILURE;
        }
    }

    match command.as_deref() {
        Some("generate") => {
            if let Err(error) = generate(&paths) {
                eprintln!("generation failed: {error}");
                return ExitCode::FAILURE;
            }
            println!(
                "generated protocol bindings into {}",
                paths.generated_directory().display()
            );
            ExitCode::SUCCESS
        }
        Some("check") => match check(&paths) {
            Ok(()) => {
                println!("generated protocol bindings are up to date");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("generated protocol bindings are stale: {error}");
                ExitCode::FAILURE
            }
        },
        Some("update") => {
            let Some(revision) = args.next() else {
                eprintln!("update requires an immutable upstream commit: {}", usage());
                return ExitCode::FAILURE;
            };
            if args.next().is_some() {
                eprintln!("unexpected extra arguments: {}", usage());
                return ExitCode::FAILURE;
            }
            match update(&paths, &revision) {
                Ok(()) => {
                    println!(
                        "updated protocol snapshots and generated bindings from {revision}"
                    );
                    println!(
                        "update PROTOCOL_REVISION in crates/shadowdriver-cdp-codegen/src/snapshot.rs and the hashes in protocol/SHA256SUMS"
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("update failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("{}", usage());
            ExitCode::FAILURE
        }
    }
}
