//! A reviewed allowlist of production call sites that reach Chromium through
//! a dynamic method string (`CdpConnection::command`, `Connection::send_raw`,
//! `Session::send_raw`) instead of a generated typed command.
//!
//! plan.md's migration reaches completion only once every *known* CDP call
//! goes through the generated bindings; the dynamic path survives solely
//! where the caller is genuinely dynamic (an external caller choosing its own
//! method at runtime) or is the escape hatch's own implementation. This test
//! enumerates exactly those call sites so a new one — reintroducing a
//! stringly-typed call for a command that has a generated equivalent — fails
//! loudly instead of blending into the rest of the file.
//!
//! When a genuinely new dynamic entry point is added deliberately, update the
//! matching [`Allowance`] (or add one) with a one-line reason. When an
//! assertion here fails because a *known* CDP command is now reached
//! dynamically, migrate that call site to the generated typed command
//! instead of widening the allowlist.

use std::fs;
use std::path::{Path, PathBuf};

/// One reviewed source file and how many raw call sites it is allowed to
/// contain outside `#[cfg(test)]` items.
struct Allowance {
    path: &'static str,
    /// `.command(...)`: the crate's `miniserde`-JSON dynamic bridge
    /// (`crate::chromium::CdpConnection::command`).
    command_sites: usize,
    /// `.send_raw(...)`: the transport-level dynamic send
    /// (`crate::cdp::{Connection, Session}::send_raw`).
    send_raw_sites: usize,
    why: &'static str,
}

const ALLOWANCES: &[Allowance] = &[
    Allowance {
        path: "src/chromium.rs",
        command_sites: 0,
        send_raw_sites: 2,
        why: "CdpConnection::command is the dynamic bridge's own \
              implementation, not a call site that could instead send a \
              generated typed command; every other browser-layer call site \
              uses generated commands directly.",
    },
    Allowance {
        path: "src/crawler.rs",
        command_sites: 2,
        send_raw_sites: 0,
        why: "CrawlerSession::command's and chromium_tab_command's fallback \
              arms: the crawler's public generic API accepts an arbitrary \
              caller-supplied method name, including non-CDP pseudo-methods \
              such as \"session.subscribe\", so it cannot be one fixed \
              generated command. Every internal, statically-known CDP call \
              in this file (navigate, activate, close, preload scripts, \
              viewport, cookies, input, target lifecycle, evaluate, ...) \
              goes through the generated bindings.",
    },
    Allowance {
        path: "src/blocking.rs",
        command_sites: 2,
        send_raw_sites: 0,
        why: "Synchronous wrappers over CrawlerSession::command and \
              CrawlerTab::command above (command_blocking); not an \
              independent dynamic entry point.",
    },
    Allowance {
        path: "py/src/lib.rs",
        command_sites: 2,
        send_raw_sites: 0,
        why: "The public Python `command()` method on the session/tab \
              bindings: a documented, intentional raw escape hatch for \
              callers that need a CDP method shadowdriver does not \
              specifically wrap.",
    },
];

#[test]
fn production_raw_cdp_call_sites_match_the_reviewed_allowlist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut reviewed = ALLOWANCES
        .iter()
        .map(|allowance| (allowance.path, allowance))
        .collect::<std::collections::BTreeMap<_, _>>();
    for path in production_rust_sources(root) {
        let relative = path
            .strip_prefix(root)
            .expect("production source is inside the workspace")
            .to_string_lossy()
            .replace('\\', "/");
        let allowance = reviewed.remove(relative.as_str());
        let expected_command_sites = allowance.map_or(0, |allowance| allowance.command_sites);
        let expected_send_raw_sites = allowance.map_or(0, |allowance| allowance.send_raw_sites);
        let why = allowance.map_or(
            "new production source files have no dynamic CDP allowance",
            |allowance| allowance.why,
        );
        let full_path = root.join(&relative);
        let source = fs::read_to_string(&full_path)
            .unwrap_or_else(|error| panic!("read {relative}: {error}"));
        let production = strip_cfg_test_items(&source);
        let (command_sites, send_raw_sites) = dynamic_call_sites(&production);
        assert_eq!(
            command_sites, expected_command_sites,
            "{}: expected {} reviewed `.command(...)` call site(s) outside `#[cfg(test)]` \
             ({}), found {command_sites}. If this is a deliberate new dynamic entry point, \
             update ALLOWANCES here with a reviewed reason; if it reaches a known CDP command, \
             migrate that call site to the generated typed command instead.",
            relative, expected_command_sites, why,
        );
        assert_eq!(
            send_raw_sites, expected_send_raw_sites,
            "{}: expected {} reviewed `.send_raw(...)` call site(s) outside `#[cfg(test)]` \
             ({}), found {send_raw_sites}. If this is a deliberate new dynamic entry point, \
             update ALLOWANCES here with a reviewed reason; if it reaches a known CDP command, \
             migrate that call site to the generated typed command instead.",
            relative, expected_send_raw_sites, why,
        );
    }
    assert!(
        reviewed.is_empty(),
        "an allowance refers to a production source file that no longer exists"
    );
}

/// Every Rust file under a production source root is audited. Tests and
/// checked-in generated bindings are excluded: generated code calls the typed
/// `Sender` boundary, and test peers deliberately exercise raw transport.
fn production_rust_sources(root: &Path) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    for source_root in [root.join("src"), root.join("py/src")] {
        collect_rust_sources(&source_root, &mut sources);
    }
    sources.sort();
    sources
}

fn collect_rust_sources(directory: &Path, sources: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(directory).unwrap_or_else(|error| {
        panic!(
            "read production source directory {}: {error}",
            directory.display()
        )
    });
    for entry in entries {
        let path = entry.expect("read production source entry").path();
        if path.is_dir() {
            collect_rust_sources(&path, sources);
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("rs") {
            sources.push(path);
        }
    }
}

fn dynamic_call_sites(source: &str) -> (usize, usize) {
    (
        source.matches(".command(").count(),
        source.matches(".send_raw(").count(),
    )
}

/// Drop every `#[cfg(test)] <item> { ... }` (a `mod`, a single `fn`, ...) by
/// brace-counting from the item's opening brace, so test-only helpers — which
/// may legitimately drive a fake peer with a raw command — never count
/// against the production allowlist above.
fn strip_cfg_test_items(source: &str) -> String {
    const MARKER: &str = "#[cfg(test)]";
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find(MARKER) {
        out.push_str(&rest[..start]);
        let after_marker = &rest[start + MARKER.len()..];
        let Some(brace_open) = after_marker.find('{') else {
            // No braced body follows on this pass; keep scanning past the
            // marker rather than looping on it forever.
            rest = after_marker;
            continue;
        };
        let body = &after_marker[brace_open..];
        let mut depth = 0i32;
        let mut end = body.len();
        for (index, ch) in body.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = index + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &body[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn strip_cfg_test_items_removes_a_test_module_but_keeps_surrounding_code() {
    let source = "\
fn before() {}
#[cfg(test)]
mod tests {
    fn helper() { let x = { 1 }; }
}
fn after() {}
";
    let stripped = strip_cfg_test_items(source);
    assert!(stripped.contains("fn before()"));
    assert!(stripped.contains("fn after()"));
    assert!(!stripped.contains("helper"));
}

#[test]
fn strip_cfg_test_items_removes_a_single_cfg_test_item() {
    let source = "\
fn before() {}
#[cfg(test)]
fn only_for_tests() { }
fn after() {}
";
    let stripped = strip_cfg_test_items(source);
    assert!(stripped.contains("fn before()"));
    assert!(stripped.contains("fn after()"));
    assert!(!stripped.contains("only_for_tests"));
}

#[test]
fn a_new_production_module_raw_call_has_no_implicit_allowance() {
    let (command_sites, send_raw_sites) = dynamic_call_sites(
        "fn bypass(connection: &Connection) { let _ = connection.send_raw(\"Page.navigate\", None, budget); }",
    );
    assert_eq!(command_sites, 0);
    assert_eq!(send_raw_sites, 1);
}

#[test]
fn the_public_dynamic_escape_hatch_still_has_a_distinct_allowance() {
    let crawler = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/crawler.rs"))
        .expect("read crawler dynamic API");
    let (command_sites, send_raw_sites) = dynamic_call_sites(&strip_cfg_test_items(&crawler));
    assert_eq!(command_sites, 2);
    assert_eq!(send_raw_sites, 0);
}
