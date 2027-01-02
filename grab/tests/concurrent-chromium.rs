mod server;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use shadowdriver::{
    ChromiumStartupEnvironment, ChromiumStartupOptions, chromium_startup_environment,
};

use server::{DocumentBarrier, HttpRequest, HttpResponse, LocalHttpServer};

const TEST_TIMEOUT: Duration = Duration::from_secs(60);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock is before the Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "grab-concurrent-chromium-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create concurrent Chromium temp directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A test-owned browser that explicit `--control-url` clients may share. The
/// normal grab path deliberately owns an isolated fresh browser, so this
/// fixture must make shared ownership explicit instead of racing on a profile.
struct SharedBrowser {
    environment: ChromiumStartupEnvironment,
    child: Option<Child>,
}

impl SharedBrowser {
    fn launch(profile_root: PathBuf) -> Self {
        let mut options = ChromiumStartupOptions::new(profile_root);
        options.binary = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY")
            .map(PathBuf::from)
            .expect("set SHADOWDRIVER_CHROMIUM_BINARY to run Chromium tests");
        options.http_only = true;
        options.ublock = false;
        let environment = async_io::block_on(chromium_startup_environment(options))
            .expect("resolve shared Chromium startup environment");
        let child = environment.spawn().expect("launch shared Chromium");
        async_io::block_on(environment.wait_for_devtools(Duration::from_secs(15)))
            .expect("wait for shared Chromium DevTools");
        Self {
            environment,
            child: Some(child),
        }
    }

    fn control_url(&self) -> String {
        self.environment.control_url()
    }
}

impl Drop for SharedBrowser {
    fn drop(&mut self) {
        shadowdriver::process::terminate_profile_processes(&self.environment.profile_dir);
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[test]
#[ignore = "requires Chromium"]
fn concurrent_chromium_processes_share_one_browser() {
    let temp_dir = TempDir::new();
    let browser = SharedBrowser::launch(temp_dir.path().join("shared-browser"));
    let control_url = browser.control_url();
    let site = temp_dir.path().join("site");
    fs::create_dir_all(&site).expect("create smoke site");
    let body = "<!doctype html><title>concurrent smoke</title><p>".to_owned()
        + &"0123456789".repeat(60)
        + "</p>";
    for path in ["a", "b", "c"] {
        let dir = site.join(path);
        fs::create_dir(&dir).expect("create smoke page directory");
        fs::write(dir.join("index.html"), &body).expect("write smoke page");
    }

    let log = temp_dir.path().join("server.log");
    let mut server = LocalHttpServer::bind_slow(site, log, Duration::from_millis(500));
    let port = server.port();
    let mut grabs = Vec::new();
    for (index, path) in ["a", "b", "c"].into_iter().enumerate() {
        if index > 0 {
            thread::sleep(Duration::from_secs(1));
        }
        let output = temp_dir.path().join(format!("output-{path}"));
        let child = Command::new(env!("CARGO_BIN_EXE_grab"))
            .args([
                "--out",
                output.to_str().expect("output path is UTF-8"),
                "--single",
                "--http-only",
                "--control-url",
                &control_url,
                &format!("http://127.0.0.1:{port}/{path}"),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn concurrent grab");
        grabs.push((path, output, child));
    }

    for (path, output, grab) in grabs {
        let result = wait_for_output(grab, TEST_TIMEOUT, &format!("grab for /{path}"));
        assert!(
            result.status.success(),
            "grab for /{path} failed with {}\nstdout:\n{}\nstderr:\n{}",
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr),
        );
        assert!(
            output
                .join("127.0.0.1")
                .join(path)
                .join("index.html")
                .is_file(),
            "missing captured /{path} page"
        );
    }

    server.stop();
}

#[test]
#[ignore = "requires Chromium"]
fn multi_site_control_url_keeps_the_externally_owned_browser_alive() {
    let temp_dir = TempDir::new();
    let browser = SharedBrowser::launch(temp_dir.path().join("shared-browser"));
    let site = temp_dir.path().join("site");
    fs::create_dir(&site).expect("create control-url fixture");
    fs::write(
        site.join("index.html"),
        format!(
            "<!doctype html><main>{}</main>",
            "control-url fixture ".repeat(40)
        ),
    )
    .expect("write control-url fixture");
    let mut server = LocalHttpServer::bind(site, temp_dir.path().join("control-url.log"));
    let out = temp_dir.path().join("output");
    let port = server.port();
    let child = Command::new(env!("CARGO_BIN_EXE_grab"))
        .args([
            "--single",
            "--http-only",
            "--control-url",
            &browser.control_url(),
            "--out",
            out.to_str().expect("output path is UTF-8"),
            &format!("http://a.localhost:{port}/"),
            &format!("http://b.localhost:{port}/"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn control-url multi-site crawl");
    let output = wait_for_output(child, TEST_TIMEOUT, "control-url multi-site crawl");
    assert!(
        output.status.success(),
        "control-url crawl failed:\n{}",
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(out.join("a.localhost/index.html").is_file());
    assert!(out.join("b.localhost/index.html").is_file());
    async_io::block_on(
        browser
            .environment
            .wait_for_devtools(Duration::from_secs(5)),
    )
    .expect("grab terminated the externally owned Chromium browser");
    server.stop();
}

/// One process must run independent crawlers for both virtual hosts while
/// retaining separate state, log, and finalization artifacts. The fixture is
/// deliberately slow and contains enough linked pages for `-j2` to exercise
/// each site's local render allowance; the assertion is structural rather
/// than relying on a fragile elapsed-time threshold.
#[test]
#[ignore = "requires Chromium"]
fn one_grab_process_crawls_multiple_websites_with_one_shared_browser() {
    let temp_dir = TempDir::new();
    let site = temp_dir.path().join("site");
    fs::create_dir(&site).expect("create multi-site fixture directory");
    let body = "multi-site shared-browser fixture ".repeat(28);
    fs::write(
        site.join("index.html"),
        format!(
            "<!doctype html><title>multi</title><p>{body}</p><a href=\"/one.html\">one</a><a href=\"/two.html\">two</a>"
        ),
    )
    .expect("write multi-site index");
    for page in ["one.html", "two.html"] {
        fs::write(
            site.join(page),
            format!("<!doctype html><title>{page}</title><p>{body}</p>"),
        )
        .expect("write linked multi-site fixture page");
    }
    let mut server = LocalHttpServer::bind_slow(
        site,
        temp_dir.path().join("multi-site-server.log"),
        Duration::from_millis(80),
    );
    let out = temp_dir.path().join("output");
    let port = server.port();
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.env("HOME", temp_dir.path()).args([
        "-j2",
        "--no-ublock",
        "--http-only",
        "--no-sitemap",
        "--out",
        out.to_str().expect("output path is UTF-8"),
        &format!("http://a.localhost:{port}/"),
        &format!("http://b.localhost:{port}/"),
    ]);
    let output = output_with_timeout(&mut command, TEST_TIMEOUT, "one-process multi-site crawl");
    assert!(
        output.status.success(),
        "multi-site grab failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert!(
        !output.stderr.contains(&0x1b),
        "redirected log lines must not contain colour codes"
    );
    for host in ["a.localhost", "b.localhost"] {
        let root = out.join(host);
        assert!(root.join("index.html").is_file(), "missing {host} index");
        assert!(
            root.join("one.html/index.html").is_file(),
            "missing {host} child"
        );
        assert!(
            root.join("two.html/index.html").is_file(),
            "missing {host} child"
        );
        assert!(
            root.join("_grab/state.db").is_file(),
            "missing {host} state"
        );
        assert!(root.join("_grab/grab.log").is_file(), "missing {host} log");
        assert!(
            root.join("_grab/chromium.log").is_file(),
            "missing {host} Chromium log"
        );
        assert!(
            root.join("_grab/diagnostics/integrity.json").is_file(),
            "missing {host} integrity report"
        );
    }
    server.stop();
}

#[test]
#[ignore = "requires Chromium"]
fn multi_site_default_root_uses_grab_home() {
    let temp_dir = TempDir::new();
    let site = temp_dir.path().join("site");
    fs::create_dir(&site).expect("create root fixture directory");
    fs::write(
        site.join("index.html"),
        format!(
            "<!doctype html><p>{}</p>",
            "default root fixture ".repeat(40)
        ),
    )
    .expect("write default-root fixture");
    let mut server = LocalHttpServer::bind(site, temp_dir.path().join("root-server.log"));
    let home = temp_dir.path().join("grab-home");
    let root = home.join(".grab");
    let port = server.port();
    let mut command = Command::new(env!("CARGO_BIN_EXE_grab"));
    command.env("HOME", temp_dir.path()).env("GRAB_HOME", &home).args([
        "--no-ublock",
        "--single",
        "--http-only",
        &format!("http://a.localhost:{port}/"),
        &format!("http://b.localhost:{port}/"),
    ]);
    let output = output_with_timeout(&mut command, TEST_TIMEOUT, "GRAB_HOME multi-site crawl");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(root.join("a.localhost/index.html").is_file());
    assert!(root.join("b.localhost/index.html").is_file());
    server.stop();
}

#[test]
#[ignore = "requires Chromium"]
fn multi_site_scale_smoke_completes_without_premature_browser_shutdown() {
    let temp_dir = TempDir::new();
    let hosts = (0..8)
        .map(|index| format!("scale-{index}.localhost"))
        .collect::<Vec<_>>();
    let barrier = DocumentBarrier::new(hosts.len() * 2);
    let barrier_for_server = barrier.clone();
    let (mut server, observer) = LocalHttpServer::bind_observed(move |request: &HttpRequest| {
        let body = match request.path.as_str() {
            // Grab opens an origin one document at a time until two succeed.
            "/" => format!(
                "<!doctype html><title>scale</title><a href=/second>second</a><main>{}</main>",
                "bounded scale fixture ".repeat(40)
            ),
            "/second" => format!(
                "<!doctype html><title>scale</title><a href=/child-one>one</a><a href=/child-two>two</a><main>{}</main>",
                "bounded scale fixture ".repeat(40)
            ),
            "/child-one" | "/child-two" => {
                barrier_for_server.wait();
                format!("<!doctype html><main>{}</main>", "scale child ".repeat(40))
            }
            _ => "<!doctype html><main>fixture</main>".to_string(),
        };
        HttpResponse {
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            headers: &[],
            body: body.into_bytes(),
        }
    });
    let out = temp_dir.path().join("scale-output");
    let port = server.port();
    let mut args = vec![
        "-j2".to_owned(),
        "--no-ublock".to_owned(),
        "--http-only".to_owned(),
        "--no-sitemap".to_owned(),
        "--out".to_owned(),
        out.to_string_lossy().into_owned(),
    ];
    args.extend(hosts.iter().map(|host| format!("http://{host}:{port}/")));
    let mut child = Command::new(env!("CARGO_BIN_EXE_grab"))
        .env("HOME", temp_dir.path())
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bounded multi-site scale smoke");
    if !barrier.wait_until_arrived(TEST_TIMEOUT) {
        let snapshot = observer.snapshot();
        barrier.release();
        let _ = child.kill();
        let output = child.wait_with_output().expect("reap scale crawl");
        panic!(
            "scale crawl did not reach all child documents; requests: {:?}; stdout:\n{}\nstderr:\n{}",
            snapshot.requests,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
    let snapshot = observer.snapshot();
    assert!(snapshot.peak_documents >= hosts.len() * 2, "{snapshot:?}");
    for host in &hosts {
        let per_host = snapshot
            .by_host
            .get(&format!("{host}:{port}"))
            .expect("recorded fixture host");
        assert_eq!(per_host.peak_documents, 2, "{snapshot:?}");
    }
    barrier.release();
    let output = wait_for_output(child, TEST_TIMEOUT, "bounded multi-site scale crawl");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for host in hosts {
        let root = out.join(host);
        assert!(root.join("index.html").is_file());
        assert!(root.join("child-one/index.html").is_file());
        assert!(root.join("child-two/index.html").is_file());
        assert!(root.join("_grab/state.db").is_file());
    }
    server.stop();
}

/// A bounded subprocess contract for every ignored Chromium smoke test. The
/// timeout kills and reaps the child while retaining its output for diagnosis.
fn output_with_timeout(command: &mut Command, timeout: Duration, description: &str) -> Output {
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("spawn {description}: {error}"));
    wait_for_output(child, timeout, description)
}

fn wait_for_output(mut child: Child, timeout: Duration, description: &str) -> Output {
    let started = Instant::now();
    loop {
        if child
            .try_wait()
            .unwrap_or_else(|error| panic!("poll {description}: {error}"))
            .is_some()
        {
            return child
                .wait_with_output()
                .unwrap_or_else(|error| panic!("collect {description}: {error}"));
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let output = child
                .wait_with_output()
                .unwrap_or_else(|error| panic!("reap timed-out {description}: {error}"));
            panic!(
                "{description} exceeded {timeout:?}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
}
