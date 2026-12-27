mod server;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use server::{HttpResponse, LocalHttpServer};

const PAGE_COUNT: usize = 64;
const HIDDEN_PAGE_STRIDE: usize = 8;
const HIDDEN_PAGE_COUNT: usize = PAGE_COUNT / HIDDEN_PAGE_STRIDE;
const ASSETS_PER_PAGE: usize = 50;
const SRCSET_CANDIDATES: usize = 4;
const IMAGE_COUNT: usize = (PAGE_COUNT + HIDDEN_PAGE_COUNT) * ASSETS_PER_PAGE;
const TEST_TIMEOUT: Duration = Duration::from_secs(900);
const SITEMAP_PAGE_COUNT: usize = PAGE_COUNT / 3;

#[derive(Clone, Copy)]
enum PageKind {
    Root,
    Sitemap(usize),
    Hidden(usize),
}

#[test]
#[ignore = "opt-in Chromium stress baseline"]
fn chromium_stress_baseline() {
    let output = preserved_temp_dir();
    let sitemap = Arc::new(Mutex::new(Vec::new()));
    let sitemap_for_handler = Arc::clone(&sitemap);
    let robots = Arc::new(Mutex::new(Vec::new()));
    let robots_for_handler = Arc::clone(&robots);
    let routes = build_routes();
    let mut server = LocalHttpServer::bind_dynamic(move |method, target| {
        dynamic_response(
            method,
            target,
            &sitemap_for_handler,
            &robots_for_handler,
            &routes,
        )
    });
    let port = server.port();
    *sitemap.lock().expect("lock sitemap body") = build_sitemap(port);
    *robots.lock().expect("lock robots body") = build_robots_txt(port);

    let url = format!("http://127.0.0.1:{port}/");
    let browser_pages = std::env::var("GRAB_STRESS_BROWSER_PAGES")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(4)
        .to_string();
    let jobs = std::env::var("GRAB_STRESS_JOBS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(16)
        .to_string();
    let started = Instant::now();
    // Keep the fixture's browser concurrency bounded so this measures crawl
    // throughput and scheduler behavior without letting Chromium's per-
    // renderer memory cost dominate the baseline. Real crawls keep their
    // configured page-worker and browser-page concurrency unchanged.
    let mut grab = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "-j",
            jobs.as_str(),
            "--browser-pages",
            browser_pages.as_str(),
            "--http-only",
            "--no-scroll",
            // "--no-cdp-assets",
            "--settle",
            "0",
            "--robots",
            "--out",
            output.to_str().expect("output path is UTF-8"),
            &url,
        ])
        .spawn()
        .expect("spawn stress baseline grab");
    let grab_pid = grab.id();
    let mut max_rss_kib = 0;
    let mut rss_samples = Vec::new();

    let status = loop {
        // Chromium is a separate grandchild; sampling grab's PID excludes it.
        if let Some(rss_kib) = read_rss_kib(grab_pid) {
            max_rss_kib = max_rss_kib.max(rss_kib);
            rss_samples.push((started.elapsed(), rss_kib));
        }
        if let Some(status) = grab.try_wait().expect("poll stress baseline grab") {
            break status;
        }
        if started.elapsed() >= TEST_TIMEOUT {
            grab.kill().expect("kill timed-out stress baseline grab");
            grab.wait().expect("reap timed-out stress baseline grab");
            panic!("stress baseline exceeded {TEST_TIMEOUT:?}");
        }
        thread::sleep(Duration::from_millis(100));
    };
    if let Some(rss_kib) = read_rss_kib(grab_pid) {
        max_rss_kib = max_rss_kib.max(rss_kib);
        rss_samples.push((started.elapsed(), rss_kib));
    }
    assert!(
        status.success(),
        "stress baseline grab exited with {status}"
    );

    let memory_profile = output.join("grab-memory.tsv");
    write_memory_profile(&memory_profile, &rss_samples);

    let state_path = output.join("127.0.0.1").join("_grab/state.db");
    let db = Connection::open(&state_path).unwrap_or_else(|error| {
        panic!(
            "open stress baseline state at {}: {error}",
            state_path.display()
        )
    });
    let pages = count_manifest(&db, "page", "visited");
    let assets = count_manifest(&db, "asset", "done");
    let hidden_pages = count_hidden_pages(&db);
    assert_eq!(
        pages,
        PAGE_COUNT + HIDDEN_PAGE_COUNT + 1,
        "unexpected captured page count"
    );
    assert_eq!(
        hidden_pages, HIDDEN_PAGE_COUNT,
        "linked-only pages were not all reached"
    );
    assert_eq!(assets, IMAGE_COUNT, "unexpected captured asset count");

    let mirror = output.join("127.0.0.1");
    verify_file_tree(&mirror);
    verify_page_content(&mirror);
    verify_nonsitemap_pages_exist(&mirror);
    verify_images_exist(&mirror);

    println!(
        "stress baseline: {} pages and {} unique WebP assets in {:.3}s; server connections: {}; grab max RSS: {} KiB; output: {}; memory profile: {}",
        pages,
        assets,
        started.elapsed().as_secs_f64(),
        server.connection_count(),
        max_rss_kib,
        output.display(),
        memory_profile.display(),
    );

    server.stop();
}

fn verify_file_tree(mirror: &std::path::Path) {
    let root = mirror.join("index.html");
    assert!(root.exists(), "root page missing: {}", root.display());

    let page0 = mirror.join(page_path(0).trim_start_matches('/'));
    assert!(
        page0.exists(),
        "sitemap page 0 missing: {}",
        page0.display()
    );

    let edge = mirror.join(page_path(SITEMAP_PAGE_COUNT.saturating_sub(1)).trim_start_matches('/'));
    assert!(
        edge.exists(),
        "last sitemap page missing: {}",
        edge.display()
    );

    let hidden = mirror.join(hidden_page_path(0).trim_start_matches('/'));
    assert!(
        hidden.exists(),
        "hidden page 0 missing: {}",
        hidden.display()
    );
}

fn verify_page_content(mirror: &std::path::Path) {
    let root = fs::read_to_string(mirror.join("index.html")).expect("read root page");
    assert!(
        root.contains("<title>root</title>"),
        "root page has wrong title"
    );
    assert_no_absolute_urls(&root, "root");

    let page0 =
        fs::read_to_string(mirror.join(page_path(0).trim_start_matches('/'))).expect("read page 0");
    assert!(
        page0.contains("<title>page 0</title>"),
        "page 0 has wrong title"
    );
    assert_no_absolute_urls(&page0, "page 0");
    assert!(
        page0.contains(">tree link<"),
        "page 0 missing link to children"
    );

    let last_sitemap = SITEMAP_PAGE_COUNT.saturating_sub(1);
    let edge = fs::read_to_string(mirror.join(page_path(last_sitemap).trim_start_matches('/')))
        .expect("read last sitemap page");
    assert!(
        edge.contains(&format!("<title>page {last_sitemap}</title>")),
        "last sitemap page has wrong title"
    );
    assert!(
        edge.contains(">tree link<"),
        "last sitemap page missing links"
    );

    let hidden = fs::read_to_string(mirror.join(hidden_page_path(0).trim_start_matches('/')))
        .expect("read hidden page 0");
    assert!(
        hidden.contains("<title>hidden page 0</title>"),
        "hidden page 0 has wrong title"
    );
    assert_no_absolute_urls(&hidden, "hidden page 0");

    let outside = SITEMAP_PAGE_COUNT;
    let nonsitemap = fs::read_to_string(mirror.join(page_path(outside).trim_start_matches('/')))
        .expect("read first non-sitemap page");
    assert!(
        nonsitemap.contains(&format!("<title>page {outside}</title>")),
        "non-sitemap page {outside} has wrong title"
    );
    assert_no_absolute_urls(&nonsitemap, &format!("non-sitemap page {outside}"));
}

fn assert_no_absolute_urls(html: &str, label: &str) {
    let prefix = "http://127.0.0.1";
    // Strip HTML comments so the banner comment grab inserts doesn't trigger.
    let stripped = strip_html_comments(html);
    if let Some(pos) = stripped.find(prefix) {
        let start = pos.saturating_sub(30);
        let end = (pos + 80).min(stripped.len());
        let snippet = &stripped[start..end];
        panic!(
            "{label} contains absolute URL to test server near byte {pos}: …{}…",
            snippet.escape_debug()
        );
    }
}

fn strip_html_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some(end) = rest.find("-->") {
            rest = &rest[end + 3..];
        } else {
            break;
        }
    }
    out.push_str(rest);
    out
}

fn verify_nonsitemap_pages_exist(mirror: &std::path::Path) {
    let first_outside = mirror.join(page_path(SITEMAP_PAGE_COUNT).trim_start_matches('/'));
    assert!(
        first_outside.exists(),
        "non-sitemap page {} missing: {}",
        SITEMAP_PAGE_COUNT,
        first_outside.display()
    );

    let last = mirror.join(page_path(PAGE_COUNT - 1).trim_start_matches('/'));
    assert!(last.exists(), "last page missing: {}", last.display());
}

fn verify_images_exist(mirror: &std::path::Path) {
    let asset_dir = mirror.join("_grab/127.0.0.1/image");
    let entries = fs::read_dir(&asset_dir)
        .unwrap_or_else(|error| panic!("read asset directory {}: {error}", asset_dir.display()));
    let mut file_count = 0;
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("read asset directory entry: {error}"));
        assert!(
            entry
                .file_type()
                .unwrap_or_else(|error| panic!("read file type for {:?}: {error}", entry.path()))
                .is_file(),
            "asset directory contains non-file entry: {}",
            entry.path().display()
        );
        file_count += 1;
    }
    assert!(
        file_count == IMAGE_COUNT,
        "expected {IMAGE_COUNT} WebP variant files, found {file_count} in {}",
        asset_dir.display()
    );
}

fn read_rss_kib(pid: u32) -> Option<u64> {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|rss_kib| *rss_kib > 0)
}

fn write_memory_profile(path: &std::path::Path, samples: &[(Duration, u64)]) {
    let mut body = String::from("elapsed_ms\trss_kib\n");
    for (elapsed, rss_kib) in samples {
        body.push_str(&format!("{}\t{rss_kib}\n", elapsed.as_millis()));
    }
    fs::write(path, body).expect("write grab memory profile");
}

fn preserved_temp_dir() -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is before the Unix epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "grab-stress-baseline-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&path).expect("create stress baseline output directory");
    path
}

fn dynamic_response(
    _method: &str,
    target: &str,
    sitemap: &Mutex<Vec<u8>>,
    robots: &Mutex<Vec<u8>>,
    routes: &HashMap<String, PageKind>,
) -> HttpResponse {
    let path = target.split('?').next().unwrap_or("/");
    if path == "/robots.txt" {
        return HttpResponse {
            status: "200 OK",
            content_type: "text/plain; charset=utf-8",
            headers: &[],
            body: robots.lock().expect("lock robots body").clone(),
        };
    }
    if path == "/sitemap.xml" {
        return HttpResponse {
            status: "200 OK",
            content_type: "application/xml",
            headers: &[],
            body: sitemap.lock().expect("lock sitemap body").clone(),
        };
    }
    if path == "/" {
        return page_response(page_body(PageKind::Root));
    }
    if let Some(&kind) = routes.get(path) {
        return page_response(page_body(kind));
    }
    if is_image_path(path) {
        return HttpResponse {
            status: "200 OK",
            content_type: "image/webp",
            headers: &[],
            body: ONE_BY_ONE_WEBP.to_vec(),
        };
    }
    HttpResponse {
        status: "404 Not Found",
        content_type: "text/plain; charset=utf-8",
        headers: &[],
        body: b"not found\n".to_vec(),
    }
}

fn page_response(body: String) -> HttpResponse {
    HttpResponse {
        status: "200 OK",
        content_type: "text/html; charset=utf-8",
        headers: &[],
        body: body.into_bytes(),
    }
}

fn build_routes() -> HashMap<String, PageKind> {
    let mut routes = HashMap::with_capacity(PAGE_COUNT + HIDDEN_PAGE_COUNT);
    for id in 0..PAGE_COUNT {
        routes.insert(page_path(id), PageKind::Sitemap(id));
    }
    for source in (0..PAGE_COUNT).step_by(HIDDEN_PAGE_STRIDE) {
        routes.insert(hidden_page_path(source), PageKind::Hidden(source));
    }
    routes
}

fn is_image_path(path: &str) -> bool {
    let Some(id) = path
        .strip_prefix("/image/")
        .and_then(|id| id.strip_suffix(".webp"))
    else {
        return false;
    };
    let mut parts = id.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    let (page, asset) = if first == "hidden" {
        let (Some(page), Some(asset)) = (parts.next(), parts.next()) else {
            return false;
        };
        let (Ok(page), Ok(asset)) = (page.parse::<usize>(), asset.parse::<usize>()) else {
            return false;
        };
        if page % HIDDEN_PAGE_STRIDE != 0 {
            return false;
        }
        (page, asset)
    } else {
        let Some(asset) = parts.next() else {
            return false;
        };
        let (Ok(page), Ok(asset)) = (first.parse::<usize>(), asset.parse::<usize>()) else {
            return false;
        };
        (page, asset)
    };
    parts.next().is_none() && page < PAGE_COUNT && asset < ASSETS_PER_PAGE
}

fn page_body(kind: PageKind) -> String {
    let (title, image, links) = match kind {
        PageKind::Root => (
            "root".to_string(),
            String::new(),
            format!("<a href=\"{}\">tree root</a>", page_path(0)),
        ),
        PageKind::Sitemap(id) => {
            let image = image_tags(id, false);
            let mut links = tree_links(id)
                .into_iter()
                .map(|path| format!("<a href=\"{path}\">tree link</a>"))
                .collect::<String>();
            if id < PAGE_COUNT && id % HIDDEN_PAGE_STRIDE == 0 {
                links.push_str(&format!(
                    "<a href=\"{}\">linked-only page</a>",
                    hidden_page_path(id)
                ));
            }
            (format!("page {id}"), image, links)
        }
        PageKind::Hidden(source) => {
            let image = image_tags(source, true);
            (
                format!("hidden page {source}"),
                image,
                format!("<a href=\"{}\">source page</a>", page_path(source)),
            )
        }
    };
    format!(
        "<!doctype html><html><head><title>{title}</title></head><body>{links}{image}<p>{}</p></body></html>",
        "grab stress baseline ".repeat(32)
    )
}

fn image_tags(page: usize, hidden: bool) -> String {
    const WIDTHS: [usize; SRCSET_CANDIDATES] = [320, 640, 1280, 2400];
    (0..ASSETS_PER_PAGE)
        .map(|asset| {
            let name = if hidden {
                format!("/image/hidden-{page}-{asset}.webp")
            } else {
                format!("/image/{page}-{asset}.webp")
            };
            let srcset = WIDTHS
                .iter()
                .map(|width| format!("{name}?width={width} {width}w"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("<img srcset=\"{srcset}\" alt=\"fixture image\">")
        })
        .collect()
}

fn build_sitemap(port: u16) -> Vec<u8> {
    let mut sitemap = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">".to_string();
    for id in 0..SITEMAP_PAGE_COUNT {
        sitemap.push_str(&format!(
            "<url><loc>http://127.0.0.1:{port}{}</loc></url>",
            page_path(id)
        ));
    }
    sitemap.push_str("</urlset>");
    sitemap.into_bytes()
}

fn build_robots_txt(port: u16) -> Vec<u8> {
    format!("User-agent: *\nSitemap: http://127.0.0.1:{port}/sitemap.xml\n").into_bytes()
}

fn page_path(id: usize) -> String {
    let mut path = String::from("/catalog/branch");
    for digit in tree_digits(id) {
        path.push('/');
        path.push_str(TREE_LABELS[digit]);
    }
    path.push_str("/index.html");
    path
}

fn hidden_page_path(source: usize) -> String {
    let mut path = String::from("/catalog/hidden");
    for digit in tree_digits(source) {
        path.push('/');
        path.push_str(TREE_LABELS[digit]);
    }
    path.push_str("/index.html");
    path
}

fn tree_links(id: usize) -> Vec<String> {
    let digits = tree_digits(id);
    let mut links = Vec::with_capacity(5);
    if !digits.is_empty() {
        links.push(page_path(tree_value(&digits[..digits.len() - 1])));
    }
    for child in 0..TREE_LABELS.len() {
        let mut child_digits = digits.clone();
        child_digits.push(child);
        let child_id = tree_value(&child_digits);
        if child_id < PAGE_COUNT {
            links.push(page_path(child_id));
        }
    }
    links
}

fn tree_digits(mut id: usize) -> Vec<usize> {
    let mut digits = Vec::new();
    while id > 0 {
        digits.push((id - 1) % TREE_LABELS.len());
        id = (id - 1) / TREE_LABELS.len();
    }
    digits.reverse();
    digits
}

fn tree_value(digits: &[usize]) -> usize {
    digits
        .iter()
        .fold(0, |id, digit| id * TREE_LABELS.len() + digit + 1)
}

fn count_manifest(db: &Connection, kind: &str, status: &str) -> usize {
    db.query_row(
        "SELECT COUNT(*) FROM capture_manifest WHERE kind = ?1 AND status = ?2",
        (kind, status),
        |row| row.get::<_, i64>(0).map(|count| count as usize),
    )
    .expect("count stress baseline manifest rows")
}

fn count_hidden_pages(db: &Connection) -> usize {
    db.query_row(
        "SELECT COUNT(*) FROM capture_manifest WHERE kind = 'page' AND status = 'visited' AND url LIKE '%/catalog/hidden/%'",
        [],
        |row| row.get::<_, i64>(0).map(|count| count as usize),
    )
    .expect("count linked-only stress baseline pages")
}

const ONE_BY_ONE_WEBP: &[u8] = include_bytes!("fixtures/one-by-one.webp");

const TREE_LABELS: &[&str] = &["oak", "birch", "cedar", "maple"];
