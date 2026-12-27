//! Transient browser-cookie bridge for explicitly authenticated grab crawls.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::json::{self, Value};

pub trait CookiePool: Send + Sync {
    fn cookies_json(&self) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + '_>>;
}

impl CookiePool for shadowdriver::Pool {
    fn cookies_json(&self) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + '_>> {
        Box::pin(async move {
            shadowdriver::Pool::cookies_json(self)
                .await
                .map_err(|error| error.to_string())
        })
    }
}

struct Snapshot {
    cookies: Vec<Value>,
    refresh_after: Option<Instant>,
}

pub struct BrowserCookieSource {
    pool: Arc<dyn CookiePool>,
    lock: async_lock::Mutex<Snapshot>,
    refresh_seconds: f64,
}

impl BrowserCookieSource {
    pub fn new(pool: Arc<dyn CookiePool>, refresh_seconds: f64) -> Self {
        Self {
            pool,
            lock: async_lock::Mutex::new(Snapshot {
                cookies: Vec::new(),
                refresh_after: None,
            }),
            refresh_seconds,
        }
    }

    async fn snapshot(&self) -> Vec<Value> {
        if let Some(snapshot) = self.lock.try_lock() {
            if snapshot
                .refresh_after
                .is_some_and(|after| Instant::now() < after)
            {
                return snapshot.cookies.clone();
            }
        }
        let mut snapshot = self.lock.lock().await;
        let now = Instant::now();
        if !snapshot
            .refresh_after
            .is_some_and(|after| now < after)
        {
            match self.pool.cookies_json().await {
                Ok(raw) => match json::parse(&raw) {
                    Ok(Value::Array(values)) if values.iter().all(|item| matches!(item, Value::Object(_))) => {
                        snapshot.cookies = values;
                        snapshot.refresh_after = Some(now + Duration::from_secs_f64(self.refresh_seconds.max(0.0)));
                    }
                    Ok(_) => {
                        snapshot.refresh_after = Some(
                            now + Duration::from_secs_f64(self.refresh_seconds.min(5.0).max(0.0)),
                        );
                    }
                    Err(_) => {
                        snapshot.refresh_after = Some(
                            now + Duration::from_secs_f64(self.refresh_seconds.min(5.0).max(0.0)),
                        );
                    }
                },
                Err(_) => {
                    snapshot.refresh_after = Some(
                        now + Duration::from_secs_f64(self.refresh_seconds.min(5.0).max(0.0)),
                    );
                }
            }
        }
        snapshot.cookies.clone()
    }

    pub async fn header_for(&self, url: &str, seed_host: &str) -> Option<String> {
        let parsed = url::Url::parse(url).ok()?;
        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        let host = parsed.host_str()?.to_lowercase();
        if host != seed_host.to_lowercase() {
            return None;
        }
        let path = if parsed.path().is_empty() {
            "/".to_string()
        } else {
            parsed.path().to_string()
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs_f64())
            .unwrap_or(0.0);
        let mut selected: Vec<(usize, String)> = Vec::new();
        for item in self.snapshot().await {
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(value) = item.get("value").and_then(Value::as_str) else {
                continue;
            };
            let Some(domain) = item.get("domain").and_then(Value::as_str) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            if item
                .get("partitionKey")
                .is_some_and(|value| !matches!(value, Value::Null))
            {
                continue;
            }
            if item.get("partitionKeyOpaque").is_some_and(is_truthy) {
                continue;
            }
            if item.get("secure").and_then(Value::as_bool).unwrap_or(false) && scheme != "https" {
                continue;
            }
            let cookie_domain = domain.to_lowercase();
            let cookie_domain = cookie_domain.trim_start_matches('.');
            if domain.starts_with('.') {
                if host != cookie_domain && !host.ends_with(&format!(".{cookie_domain}")) {
                    continue;
                }
            } else if host != cookie_domain {
                continue;
            }
            let cookie_path = match item.get("path") {
                None => "/",
                Some(Value::String(path)) if path.starts_with('/') => path.as_str(),
                Some(_) => continue,
            };
            if !path.starts_with(cookie_path) {
                continue;
            }
            if path.len() > cookie_path.len()
                && !cookie_path.ends_with('/')
                && path.as_bytes().get(cookie_path.len()) != Some(&b'/')
            {
                continue;
            }
            if let Some(expires) = item.get("expires").and_then(Value::as_f64)
                && expires != -1.0
                && expires <= now
            {
                continue;
            }
            if name.contains('=')
                || name
                    .chars()
                    .any(|ch| (ch as u32) <= 32 || (ch as u32) >= 127 || ch == ';')
            {
                continue;
            }
            if value
                .chars()
                .any(|ch| (ch as u32) < 32 || ch == ';' || (ch as u32) == 127)
            {
                continue;
            }
            selected.push((cookie_path.chars().count(), format!("{name}={value}")));
        }
        selected.sort_by(|left, right| right.0.cmp(&left.0));
        if selected.is_empty() {
            None
        } else {
            Some(
                selected
                    .into_iter()
                    .map(|(_, value)| value)
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        }
    }
}

fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => *value != 0.0,
        Value::String(value) => !value.is_empty(),
        Value::Array(values) => !values.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakePool {
        cookies: Mutex<String>,
        reads: Mutex<usize>,
    }

    impl CookiePool for FakePool {
        fn cookies_json(
            &self,
        ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + '_>> {
            Box::pin(async move {
                *self.reads.lock().unwrap() += 1;
                Ok(self.cookies.lock().unwrap().clone())
            })
        }
    }

    fn cookie(name: &str, value: &str, extra: &str) -> String {
        format!(
            "{{\"name\":\"{name}\",\"value\":\"{value}\",\"domain\":\"example.test\",\"path\":\"/\",\"expires\":-1,\"secure\":false{extra}}}"
        )
    }

    #[test]
    fn cookie_matching_and_no_cross_host_leaks() {
        let pool = Arc::new(FakePool {
            cookies: Mutex::new(format!(
                "[{},{},{},{},{},{},{}]",
                cookie("session", "ok", ""),
                cookie("path", "deep", ",\"path\":\"/private\""),
                cookie("expired", "bad", ",\"expires\":1"),
                cookie("secure", "yes", ",\"secure\":true"),
                cookie(
                    "partitioned",
                    "bad",
                    ",\"partitionKey\":{\"topLevelSite\":\"https://example.test\"}"
                ),
                cookie("invalid", "new\\nline", ""),
                cookie("other", "bad", ",\"domain\":\"other.test\""),
            )),
            reads: Mutex::new(0),
        });
        let auth = BrowserCookieSource::new(pool.clone(), 60.0);
        async_io::block_on(async {
            assert!(
                auth.header_for("https://elsewhere.test/private/file.css", "example.test")
                    .await
                    .is_none()
            );
            assert_eq!(*pool.reads.lock().unwrap(), 0);
            assert_eq!(
                auth.header_for("https://example.test/private/file.css", "example.test")
                    .await
                    .as_deref(),
                Some("path=deep; session=ok; secure=yes")
            );
            assert_eq!(
                auth.header_for("http://example.test/private/file.css", "example.test")
                    .await
                    .as_deref(),
                Some("path=deep; session=ok")
            );
            assert_eq!(
                auth.header_for("https://example.test/private-elsewhere", "example.test")
                    .await
                    .as_deref(),
                Some("session=ok; secure=yes")
            );
            assert_eq!(*pool.reads.lock().unwrap(), 1);
        });
    }

    #[test]
    fn cookie_snapshot_refreshes_when_requested() {
        let pool = Arc::new(FakePool {
            cookies: Mutex::new(format!("[{}]", cookie("session", "first", ""))),
            reads: Mutex::new(0),
        });
        let auth = BrowserCookieSource::new(pool.clone(), 0.0);
        async_io::block_on(async {
            assert_eq!(
                auth.header_for("https://example.test/a", "example.test")
                    .await
                    .as_deref(),
                Some("session=first")
            );
            *pool.cookies.lock().unwrap() = format!("[{}]", cookie("session", "second", ""));
            assert_eq!(
                auth.header_for("https://example.test/a", "example.test")
                    .await
                    .as_deref(),
                Some("session=second")
            );
            assert_eq!(*pool.reads.lock().unwrap(), 2);
        });
    }

    #[test]
    fn test_downloader_http_fallback_uses_browser_cookie() {
        use crate::asset::download::Downloader;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let server_capture = Arc::clone(&captured);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut data = Vec::new();
            let mut buffer = [0u8; 1024];
            while !data.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                data.extend_from_slice(&buffer[..read]);
            }
            server_capture
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&data).into_owned());
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: 20\r\nConnection: close\r\n\r\nbody { color: red; }")
                .unwrap();
            stream.flush().unwrap();
        });

        let pool = Arc::new(FakePool {
            cookies: Mutex::new(
                r#"[{"name":"session","value":"ok","domain":"127.0.0.1","path":"/","expires":-1,"secure":false}]"#
                    .to_string(),
            ),
            reads: Mutex::new(0),
        });
        let auth = Arc::new(BrowserCookieSource::new(pool, 60.0));
        let downloader = Downloader::new(
            "grab-test",
            Duration::from_secs(5),
            0,
            0,
            0,
            2,
            true,
            Some(auth),
            "127.0.0.1",
        );
        let url = url::Url::parse(&format!("http://{address}/asset.css")).unwrap();
        let result = async_io::block_on(downloader.get(&url, "", false));
        assert!(result.is_ok(), "fetch failed: {:?}", result.err());
        server.join().unwrap();

        let requests = captured.lock().unwrap();
        let request = requests[0].to_ascii_lowercase();
        assert!(
            request.contains("\r\ncookie: session=ok\r\n"),
            "request did not carry the browser cookie:\n{}",
            requests[0]
        );
    }

    #[test]
    fn test_interactive_flag_forces_headed_browser() {
        use crate::{ParseEnvironment, ParseResult, parse_config_from_with_env};

        let parsed = parse_config_from_with_env(
            ["--interactive", "--single", "https://example.test"],
            ParseEnvironment {
                grab_home: Some(std::path::PathBuf::from("/tmp/grab-test")),
                home: Some(std::path::PathBuf::from("/tmp")),
            },
        )
        .unwrap();
        let ParseResult::Run { cfg, browser, .. } = parsed else {
            panic!("expected run");
        };
        assert!(browser.interactive);
        assert!(!cfg.headless);
    }
}
