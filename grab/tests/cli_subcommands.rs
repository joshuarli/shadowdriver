mod server;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use server::{HttpResponse, LocalHttpServer};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "grab-cli-subcommands-{name}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn run_grab(home: &Path, args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args(args)
        .env("GRAB_HOME", home)
        .env_remove("RUST_LOG")
        .output()
        .expect("run grab");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).expect("stdout utf-8"),
        String::from_utf8(output.stderr).expect("stderr utf-8"),
    )
}

fn build_mirror(root: &Path, broken: bool, remote: bool) -> PathBuf {
    let mirror = root.join("example.com");
    let assets = mirror.join("_grab").join("example.com");
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join("base.css"), "body { color: #111; }\n").unwrap();
    fs::write(
        assets.join("logo.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><rect width=\"8\" height=\"8\"/></svg>\n",
    )
    .unwrap();
    let mut link_markup = String::new();
    if broken {
        link_markup.push_str("<img src=\"_grab/example.com/missing.png\" alt=\"gone\">");
    }
    if remote {
        link_markup.push_str("<img src=\"https://cdn.example.net/tracker.png\" alt=\"remote\">");
        link_markup.push_str("<a href=\"https://elsewhere.example/page\">outbound</a>");
    }
    fs::write(
        mirror.join("index.html"),
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Fixture</title><link rel=\"stylesheet\" href=\"_grab/example.com/base.css\"></head><body><h1>Fixture</h1><img src=\"_grab/example.com/logo.svg\" alt=\"logo\">{link_markup}</body></html>"
        ),
    )
    .unwrap();
    mirror
}

#[test]
fn test_check_accepts_a_clean_mirror() {
    let root = temp_dir("clean");
    let home = root.join("home");
    let mirror = build_mirror(&root, false, false);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, stdout, stderr) = run_grab(&home, &["check", mirror_arg]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

#[test]
fn test_check_fails_on_a_broken_local_reference() {
    let root = temp_dir("broken");
    let home = root.join("home");
    let mirror = build_mirror(&root, true, false);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, stdout, _) = run_grab(&home, &["check", mirror_arg]);
    assert_eq!(code, 1);
    assert!(stdout.contains("1 broken local reference"), "{stdout}");
}

#[test]
fn test_check_ignores_remote_references_by_default() {
    let root = temp_dir("remote-default");
    let home = root.join("home");
    let mirror = build_mirror(&root, false, true);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, stdout, stderr) = run_grab(&home, &["check", mirror_arg]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

#[test]
fn test_check_reports_remote_references_when_asked() {
    let root = temp_dir("remote-asked");
    let home = root.join("home");
    let mirror = build_mirror(&root, false, true);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, stdout, _) = run_grab(&home, &["check", "--include-remote-links", mirror_arg]);
    assert_eq!(code, 1);
    assert!(stdout.contains("1 remote resource dependency"), "{stdout}");
    assert!(stdout.contains("0 remote navigation links"), "{stdout}");
}

#[test]
fn test_check_verbose_lists_findings() {
    let root = temp_dir("verbose");
    let home = root.join("home");
    let mirror = build_mirror(&root, true, false);
    let mirror_arg = mirror.to_str().unwrap();
    let (quiet_code, quiet_stdout, _) = run_grab(&home, &["check", mirror_arg]);
    let (verbose_code, verbose_stdout, _) = run_grab(&home, &["check", "--verbose", mirror_arg]);
    assert_eq!(quiet_code, 1);
    assert_eq!(verbose_code, 1);
    assert!(!quiet_stdout.contains("missing.png"), "{quiet_stdout}");
    assert!(verbose_stdout.contains("missing.png"), "{verbose_stdout}");
}

#[test]
fn test_status_requires_a_state_database() {
    let root = temp_dir("status");
    let home = root.join("home");
    let mirror = build_mirror(&root, false, false);
    let mirror_arg = mirror.to_str().unwrap();
    let (code, _, stderr) = run_grab(&home, &["status", mirror_arg]);
    assert_eq!(code, 1);
    assert!(!stderr.trim().is_empty());
}

#[test]
fn test_help_lists_the_subcommands() {
    let root = temp_dir("help");
    let home = root.join("home");
    let (code, stdout, _) = run_grab(&home, &["--help"]);
    assert_eq!(code, 0);
    for subcommand in [
        "diff", "status", "check", "explain", "verify", "export", "sitemap",
    ] {
        assert!(stdout.contains(subcommand), "{subcommand}");
    }
}

#[test]
fn test_subcommands_reject_missing_arguments() {
    for subcommand in [
        "diff", "check", "status", "explain", "verify", "export", "sitemap",
    ] {
        let root = temp_dir("missing-argument");
        let home = root.join("home");
        let (code, _, stderr) = run_grab(&home, &[subcommand]);
        assert_eq!(code, 1, "{subcommand}");
        assert!(stderr.contains("grab"), "{subcommand}: {stderr}");
    }
}

fn response(status: &'static str, body: impl Into<Vec<u8>>) -> HttpResponse {
    HttpResponse {
        status,
        content_type: "text/plain",
        headers: &[],
        body: body.into(),
    }
}

fn gzip(text: &str) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

fn records(stdout: &str, kind: &str) -> Vec<String> {
    let prefix = format!("{{\"type\":\"{kind}\"");
    stdout
        .lines()
        .filter(|line| line.starts_with(&prefix))
        .map(String::from)
        .collect()
}

fn sitemap_site(second: fn() -> HttpResponse) -> LocalHttpServer {
    LocalHttpServer::bind_observed(move |request| {
        let base = format!("http://{}", request.host);
        match request.path.as_str() {
            "/robots.txt" => HttpResponse {
                headers: &[("Location", "/policy/robots.txt")],
                ..response("301 Moved Permanently", "moved")
            },
            "/policy/robots.txt" => response(
                "200 OK",
                format!("User-agent: *\nDisallow: /private/\nSitemap: {base}/index.xml.gz\n"),
            ),
            "/index.xml.gz" => response(
                "200 OK",
                gzip(&format!(
                    "<sitemapindex><sitemap><loc>{base}/first.xml.gz</loc></sitemap>\
                     <sitemap><loc>{base}/second.xml</loc></sitemap></sitemapindex>"
                )),
            ),
            "/first.xml.gz" => response(
                "200 OK",
                gzip(
                    "<urlset><url><loc>https://example.com/a</loc><lastmod>2026-01-02</lastmod>\
                     <video:video><video:title>A &amp;amp; B</video:title></video:video></url>\
                     <url><loc>https://example.com/private/b</loc></url></urlset>",
                ),
            ),
            "/second.xml" => second(),
            _ => response("404 Not Found", ""),
        }
    })
    .0
}

#[test]
fn test_sitemap_lists_gzip_sitemaps_behind_a_redirected_robots_file() {
    let server = sitemap_site(|| {
        response(
            "200 OK",
            "<urlset><url><loc>https://example.com/c</loc></url></urlset>",
        )
    });
    let base = format!("http://127.0.0.1:{}", server.port());
    let root = temp_dir("sitemap");
    let (code, stdout, stderr) = run_grab(&root, &["sitemap", &base]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert_eq!(
        records(&stdout, "robots"),
        [format!(
            "{{\"type\":\"robots\",\"url\":\"{base}/policy/robots.txt\",\"status\":\"found\",\"error\":null}}"
        )]
    );
    assert_eq!(
        records(&stdout, "url"),
        [
            format!(
                "{{\"type\":\"url\",\"url\":\"https://example.com/a\",\"sitemap\":\"{base}/first.xml.gz\",\"robots_allowed\":true,\"fields\":[[\"lastmod\",\"2026-01-02\"],[\"video:title\",\"A &amp; B\"]]}}"
            ),
            format!(
                "{{\"type\":\"url\",\"url\":\"https://example.com/private/b\",\"sitemap\":\"{base}/first.xml.gz\",\"robots_allowed\":false,\"fields\":[]}}"
            ),
            format!(
                "{{\"type\":\"url\",\"url\":\"https://example.com/c\",\"sitemap\":\"{base}/second.xml\",\"robots_allowed\":true,\"fields\":[]}}"
            ),
        ]
    );
    assert_eq!(
        records(&stdout, "finished"),
        ["{\"type\":\"finished\",\"version\":1,\"complete\":true,\"sitemaps\":3,\"urls\":3}"]
    );
}

#[test]
fn test_sitemap_reports_a_truncated_sitemap_and_keeps_what_it_read() {
    let server = sitemap_site(|| {
        response(
            "200 OK",
            "<urlset><url><loc>https://example.com/c</loc></url><url><loc>https://exam",
        )
    });
    let root = temp_dir("sitemap-truncated");
    let (code, stdout, stderr) = run_grab(
        &root,
        &["sitemap", &format!("http://127.0.0.1:{}", server.port())],
    );
    assert_eq!(code, 1, "{stdout}");
    assert!(stderr.contains("incomplete"), "{stderr}");
    assert!(
        records(&stdout, "sitemap")
            .iter()
            .any(|line| line.contains("/second.xml\"") && line.contains("\"status\":\"truncated\"")),
        "{stdout}"
    );
    assert_eq!(records(&stdout, "url").len(), 3, "{stdout}");
    assert!(records(&stdout, "finished")[0].contains("\"complete\":false"));
}

#[test]
fn test_sitemap_does_not_report_an_unreachable_website_as_empty() {
    let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = unused.local_addr().unwrap().port();
    drop(unused);
    let root = temp_dir("sitemap-unreachable");
    let (code, stdout, _) = run_grab(&root, &["sitemap", &format!("http://127.0.0.1:{port}")]);
    assert_eq!(code, 1);
    assert!(
        records(&stdout, "robots")[0].contains("\"status\":\"failed\""),
        "{stdout}"
    );
}

#[test]
fn test_export_and_status_read_a_cleanly_closed_mirror_without_changing_it() {
    let root = temp_dir("export");
    let state = root.join("_grab").join("state.db");
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/python-state/state.db"),
        &state,
    )
    .unwrap();
    let before = fs::read(&state).unwrap();
    let (code, stdout, stderr) = run_grab(&root, &["export", root.to_str().unwrap()]);
    assert_eq!(code, 0, "{stderr}");
    let page = records(&stdout, "resource")
        .into_iter()
        .find(|line| line.contains("\"kind\":\"page\",\"key\":\"https://example.com/\""))
        .expect("the seed page");
    for field in [
        "\"local_path\":\"index.html\"",
        "\"status\":\"visited\"",
        "\"http_status\":200",
        "\"content_hash\":\"pagehash\"",
        "\"failure_reason\":null",
    ] {
        assert!(page.contains(field), "{field}: {page}");
    }
    assert_eq!(
        stdout.lines().last(),
        Some("{\"type\":\"finished\",\"version\":1,\"run\":1,\"resource\":7,\"discovery\":0}")
    );
    fs::write(root.join("_grab").join("grab.log"), "").unwrap();
    let (code, status, stderr) = run_grab(&root, &["status", root.to_str().unwrap()]);
    assert_eq!(code, 0, "{stderr}");
    assert!(!status.is_empty());
    assert_eq!(fs::read(&state).unwrap(), before);
}
