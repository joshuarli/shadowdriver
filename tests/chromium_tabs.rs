use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use shadowdriver::{
    BackendOptions, BrowserCommonOptions, BrowserOptions, ChromiumBackendOptions,
    DEFAULT_CHROMIUM_BINARY, Pool,
};

#[test]
#[ignore = "requires local Chromium"]
fn concurrent_chromium_renders_use_independent_tabs() -> Result<(), Box<dyn std::error::Error>> {
    async_io::block_on(async {
        let profile_dir = temp_profile_dir("shadowdriver-chromium-tabs");
        std::fs::create_dir_all(&profile_dir)?;
        let (url, stop_server, server_thread) = start_fixture_server()?;
        let pool = Arc::new(Pool::new(chromium_options(profile_dir)).await?);

        let results = shadowdriver::rt::join_all((0..4).map(|tab| {
            let pool = Arc::clone(&pool);
            let url = format!("{url}?tab={tab}");
            async move { pool.render(&url).await }
        }))
        .await;

        for result in results {
            let result = result?;
            assert!(result.html.contains("shadowdriver tab fixture"));
            assert_eq!(result.title, "tab fixture");
            assert!(
                result
                    .html
                    .contains("data-shadowdriver-hook=\"document-start\"")
            );
            assert_eq!(result.readiness.visual_capture_count, 2);
            assert!(result.readiness.visual_stable);
            assert!(result.readiness.visual_layout_stable);
            assert!(result.readiness.visual_layout_width > 0);
            assert!(result.readiness.visual_layout_height > 0);
            assert_eq!(result.readiness.visual_hashes.len(), 2);
            assert!(
                result.readiness.target_count >= 1,
                "target diagnostics: {:?}",
                result.readiness
            );
            assert!(result.readiness.frame_target_count >= 1);
        }

        pool.terminate().await;
        stop_server.store(true, Ordering::Release);
        let _ = server_thread.join();
        Ok(())
    })
}

fn chromium_options(profile_dir: PathBuf) -> BrowserOptions {
    BrowserOptions {
        common: BrowserCommonOptions {
            headless: true,
            workers: 4,
            settle: Duration::ZERO,
            render_timeout: Duration::from_secs(60),
            scroll: false,
            load_deferred_before_frames: true,
            finalize_reveals: true,
            document_start_hooks: vec![
                "(() => { window.__shadowdriverHook = 'document-start'; })()".to_string(),
            ],
            pre_capture_hooks: vec![
                "(() => { document.documentElement.dataset.shadowdriverHook = window.__shadowdriverHook || 'missing'; })()".to_string(),
            ],
            http_only: true,
            collect_assets: true,
            ignored_target_url_prefixes: Vec::new(),
            tab_jitter: Duration::ZERO,
            visual_stability: shadowdriver::VisualStabilityMode::StrictScreenshot,
            visual_stability_tolerance_bytes: 0,
        },
        backend: BackendOptions::Chromium(ChromiumBackendOptions {
            binary: PathBuf::from(DEFAULT_CHROMIUM_BINARY),
            profile_dir,
            control_url: None,
            fresh_browser: true,
            extensions: Vec::new(),
            stealth: false,
            debug_trace_dir: None,
            user_agent: "shadowdriver-test/1.0".to_string(),
            startup_environment: None,
        }),
    }
}

fn start_fixture_server()
-> Result<(String, Arc<AtomicBool>, thread::JoinHandle<()>), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_thread = Arc::clone(&stop);
    let thread = thread::spawn(move || {
        while !stop_for_thread.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => respond(stream),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    Ok((format!("http://127.0.0.1:{port}/"), stop, thread))
}

fn respond(mut stream: TcpStream) {
    let mut request = [0u8; 1024];
    let _ = stream.read(&mut request);
    let is_frame = request.starts_with(b"GET /frame");
    let body = if is_frame {
        "<!doctype html><title>frame fixture</title><p>shadowdriver frame fixture</p>".to_string()
    } else {
        "<!doctype html><title>tab fixture</title><p>shadowdriver tab fixture</p><iframe src=\"/frame\"></iframe>".to_string()
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(body.as_bytes());
}

fn temp_profile_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
}
