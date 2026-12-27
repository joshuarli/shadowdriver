use std::io::{self, BufRead, Write};
use std::time::Duration;

use futures_lite::future::block_on;
use miniserde::json::{self, Value};
use shadowdriver::{CrawlerSession, CrawlerTab, TabOptions, rt};

type Result<T> = std::result::Result<T, &'static str>;
const LIMIT: usize = 16 * 1024 * 1024;

async fn capture(tab: &CrawlerTab, origin: &str, url: &str, suffix: String) -> Result<String> {
    let (send, receive) = async_channel::bounded(1);
    let prefix = format!("{origin}/");
    let (done, finished) = async_channel::bounded(1);
    let pending = std::sync::Arc::new(std::sync::OnceLock::new());
    let selected = pending.clone();
    let _response = tab.add_handler("Network.responseReceived", Box::new(move |event| {
        let Value::Object(event) = event else { return };
        let Some(Value::Object(response)) = event.get("response") else { return };
        let Some(Value::String(url)) = response.get("url") else { return };
        if !url.starts_with(&prefix) || !url.split('?').next().unwrap_or("").ends_with(&suffix) {
            return;
        }
        let Some(Value::String(id)) = event.get("requestId") else { return };
        if selected.set(id.clone()).is_ok() {
            let ok = matches!(response.get("status"),
                Some(Value::Number(json::Number::U64(200) | json::Number::I64(200) | json::Number::F64(200.0))));
            let _ = send.try_send((id.clone(), url.clone(), ok));
        }
    }));
    let _loaded = tab.add_handler("Network.loadingFinished", Box::new(move |event| {
        let Value::Object(event) = event else { return };
        if let Some(Value::String(id)) = event.get("requestId") {
            if pending.get() == Some(id) { let _ = done.try_send(()); }
        }
    }));
    navigate(tab, origin, url).await?;
    let (id, url, ok) = receive.recv().await.map_err(|_| "response unavailable")?;
    if !ok { return Err("unsuccessful HTTP response"); }
    finished.recv().await.map_err(|_| "response interrupted")?;
    let bytes = tab.response_body(&id, LIMIT / 2).await.map_err(|_| "response unavailable or too large")?;
    let body = String::from_utf8(bytes).map_err(|_| "expected UTF-8 response")?;
    let mut result = json::Object::new();
    result.insert("url".into(), Value::String(url));
    result.insert("body".into(), Value::String(body));
    bounded(&Value::Object(result))
}

fn bounded(value: &Value) -> Result<String> {
    let output = json::to_string(value);
    if output.len() > LIMIT { return Err("result too large"); }
    Ok(output)
}

async fn navigate(tab: &CrawlerTab, origin: &str, url: &str) -> Result<()> {
    tab.navigate(url, "interactive", Duration::from_secs(20)).await.map_err(|_| "navigation failed")?;
    tab.document_ready(Duration::from_secs(20)).await.map_err(|_| "document unavailable")?;
    let current = tab.evaluate("location.origin").await.map_err(|_| "origin unavailable")?;
    if !matches!(current, Value::String(ref value) if value == origin) {
        return Err("unexpected origin");
    }
    Ok(())
}

async fn observe(tab: &CrawlerTab, origin: &str, url: &str, suffix: String, names: String) -> Result<String> {
    let (send, receive) = async_channel::bounded(1);
    let prefix = format!("{origin}/");
    let _guard = tab.add_handler("Network.requestWillBeSent", Box::new(move |event| {
        let Value::Object(event) = event else { return };
        let Some(Value::Object(request)) = event.get("request") else { return };
        let Some(Value::String(url)) = request.get("url") else { return };
        if !url.starts_with(&prefix) || !url.split('?').next().unwrap_or("").ends_with(&suffix) {
            return;
        }
        let Some(Value::Object(headers)) = request.get("headers") else { return };
        let mut selected = json::Object::new();
        for name in names.split(',') {
            let Some((_, value)) = headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)) else { return };
            selected.insert(name.to_owned(), value.clone());
        }
        let mut data = json::Object::new();
        data.insert("url".into(), Value::String(url.clone()));
        data.insert("headers".into(), Value::Object(selected));
        let _ = send.try_send(json::to_string(&Value::Object(data)));
    }));
    navigate(tab, origin, url).await?;
    receive.recv().await.map_err(|_| "request observation closed")
}

fn serve(session: &CrawlerSession, origin: &str, url: &str, suffix: String, names: String) -> Result<()> {
    let tab = session.new_tab_blocking(TabOptions {
        apply_stealth: false,
        ..TabOptions::default()
    }).map_err(|_| "new tab failed")?;
    if names == "--response" {
        let result = block_on(rt::timeout(Duration::from_secs(30), capture(&tab, origin, url, suffix)))
            .map_err(|_| "capture timed out")??;
        return writeln!(io::stdout(), "{result}").map_err(|_| "write failed");
    }
    let request = block_on(rt::timeout(Duration::from_secs(30), observe(&tab, origin, url, suffix, names)))
        .map_err(|_| "observation timed out")??;
    let expected = json::to_string(&origin);
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|_| "read failed")?;
        let function: String = json::from_str(&line).map_err(|_| "expected a JSON function string")?;
        let script = format!("location.origin === {expected} ? ({function})({request}) : null");
        let result = tab.evaluate_blocking(&script).map_err(|_| "evaluation failed")?;
        if matches!(result, Value::Null) { return Err("origin changed or empty result"); }
        let response = bounded(&result)?;
        writeln!(io::stdout(), "{response}").map_err(|_| "write failed")?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let [_, control, origin, url, suffix, names]: [String; 6] = std::env::args().collect::<Vec<_>>()
        .try_into().map_err(|_| "usage: observe CONTROL ORIGIN URL PATH_SUFFIX HEADER_NAMES|--response")?;
    if !url.starts_with(&format!("{origin}/")) { return Err("unexpected origin"); }
    let session = block_on(CrawlerSession::connect_external(control, false)).map_err(|_| "attach failed")?;
    let result = serve(&session, &origin, &url, suffix, names);
    session.close_blocking(false);
    result
}
