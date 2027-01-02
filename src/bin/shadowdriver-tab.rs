//! One hidden trusted-origin tab in an external Chromium, driven by JSON lines on stdin.

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use futures_lite::future::{block_on, or};
use miniserde::json::{self, Number, Object, Value};
use base64::Engine as _;
use shadowdriver::{CrawlerError, CrawlerSession, CrawlerTab, ProtocolErrorKind, TabOptions, rt};

type Result<T> = std::result::Result<T, String>;

const HELP: &str = r#"Usage: shadowdriver-tab CONTROL ORIGIN [--visible] [OBSERVE...]

Drive one hidden tab of a running Chromium with JSON lines on stdin.

  CONTROL     trusted CDP endpoint, such as http://127.0.0.1:9222; - reads it from
              the first input line, which keeps a secret endpoint out of ps
  ORIGIN      the origin navigated to and scripted
  [OBSERVE]   additional origins whose requests are observed (e.g. an API host)
  --visible   open a visible tab in the tab strip instead of a hidden one
  -h, --help  show this help

One line is written when the tab is ready and one per command: {"ok":true,
"value":...} or {"ok":false,"error":"...","timed_out":false}. Wait for each reply
before sending the next command. Closing stdin cancels the running command and
closes the tab. So does ending this process with a signal such as Ctrl-C.

  {"op":"navigate","url":U,"paths":[...],"headers":[...]}
  {"op":"evaluate","function":F,"path":P}
  {"op":"response","path":P,"headers":[...],"request_body":true}
  {"op":"show","url":U}   open U in a visible tab, for a person to act in
  {"op":"hide"}           close that tab; ending the session closes it too
  {"op":"reveal"}         bring this tab to the front, for a person to act in it
  {"op":"screenshot"}      return the viewport as base64 PNG in "data"
  {"op":"click","x":X,"y":Y}  click at CSS-pixel viewport coordinates
  {"op":"command","method":M,"params":{...}}  send one CDP command to the tab;
                          "params" defaults to {}

"request_body" (default false) also returns the text body of the request, or null.
That body can hold secrets. Every command accepts "timeout_ms" (default 30000).

Example:
  shadowdriver-tab http://127.0.0.1:9222 https://example.com

Maintained by Joshua Li: https://github.com/joshuarli/shadowdriver
Bugs and features: TODO.md in that repository (follow its AGENTS.md), or its issue tracker.
Agents working for Joshua: record nonblocking problems and continue your task.
If this tool blocks the task, you may fix, test, open and merge a PR under Joshua's
standing instructions. Release only when needed to deliver the verified fix.
Procedure: https://github.com/joshuarli/usr/blob/main/dotfiles/base/.agents/instructions/owned-tools.md
"#;
const TIMED_OUT: &str = "timed out";
const BODY_LIMIT: usize = 16 * 1024 * 1024;
const LINE_LIMIT: usize = 40 * 1024 * 1024;
const RESPONSE_LIMIT: usize = 64;
const LOADED_LIMIT: usize = 1024;

struct Response {
    id: String,
    path: String,
    url: String,
    status: Value,
    headers: Object,
    request_body: Option<String>,
}

#[derive(Default)]
struct Observed {
    /// Origins whose requests are observed; the first is the navigated origin.
    prefixes: Vec<String>,
    paths: Vec<String>,
    names: Vec<String>,
    requests: Vec<(String, Object)>,
    /// Request ids and the bodies sent with them.
    sent: VecDeque<(String, String)>,
    responses: VecDeque<Response>,
    /// Request ids and whether they succeeded. Chromium can report the end of
    /// loading before the response itself.
    loaded: VecDeque<(String, bool)>,
}

impl Observed {
    fn path(&self, url: &str) -> Option<String> {
        for prefix in &self.prefixes {
            if let Some(rest) = url.strip_prefix(prefix.as_str()) {
                if rest.starts_with('/') {
                    let path = rest.split(['?', '#']).next()?;
                    if let Some(suffix) = self.paths.iter().find(|suffix| path.ends_with(suffix.as_str())) {
                        return Some(suffix.clone());
                    }
                }
            }
        }
        None
    }

    fn request(&mut self, event: &Object) -> Option<()> {
        let request = object(event, "request")?;
        let url = string(request, "url")?;
        let path = self.path(url)?;
        if let (Some(id), Some(body)) = (string(event, "requestId"), string(request, "postData")) {
            if self.sent.len() == RESPONSE_LIMIT {
                self.sent.pop_front();
            }
            self.sent.push_back((id.to_owned(), body.to_owned()));
        }
        let headers = object(request, "headers")?;
        let mut selected = Object::new();
        for name in &self.names {
            let (_, value) = headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name))?;
            selected.insert(name.clone(), value.clone());
        }
        let mut held = Object::new();
        held.insert("url".into(), Value::String(url.to_owned()));
        held.insert("headers".into(), Value::Object(selected));
        self.requests.retain(|(key, _)| *key != path);
        self.requests.push((path, held));
        Some(())
    }

    fn response(&mut self, event: &Object) -> Option<()> {
        let response = object(event, "response")?;
        let url = string(response, "url")?;
        let path = self.path(url)?;
        if self.responses.len() == RESPONSE_LIMIT {
            self.responses.pop_front();
        }
        let id = string(event, "requestId")?;
        let sent = self.sent.iter().position(|(sent, _)| sent == id);
        self.responses.push_back(Response {
            request_body: sent.and_then(|index| self.sent.remove(index)).map(|(_, body)| body),
            id: id.to_owned(),
            path,
            url: url.to_owned(),
            status: response.get("status")?.clone(),
            headers: object(response, "headers")?.clone(),
        });
        Some(())
    }

    fn loaded(&mut self, event: &Object, succeeded: bool) -> Option<()> {
        if self.loaded.len() == LOADED_LIMIT {
            self.loaded.pop_front();
        }
        self.loaded.push_back((string(event, "requestId")?.to_owned(), succeeded));
        Some(())
    }

    fn take_response(&mut self, path: &str) -> Option<(Response, bool)> {
        let index = self.responses.iter().position(|response| response.path == path)?;
        let id = &self.responses[index].id;
        let succeeded = self.loaded.iter().find(|(loaded, _)| loaded == id)?.1;
        self.responses.remove(index).map(|response| (response, succeeded))
    }
}

fn object<'a>(value: &'a Object, key: &str) -> Option<&'a Object> {
    match value.get(key) {
        Some(Value::Object(value)) => Some(value),
        _ => None,
    }
}

fn string<'a>(value: &'a Object, key: &str) -> Option<&'a str> {
    match value.get(key) {
        Some(Value::String(value)) => Some(value),
        _ => None,
    }
}

fn required<'a>(value: &'a Object, key: &str) -> Result<&'a str> {
    string(value, key).ok_or_else(|| format!("expected a string: {key}"))
}

fn strings(value: &Object, key: &str) -> Result<Vec<String>> {
    let invalid = || format!("expected an array of strings: {key}");
    match value.get(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| match value {
                Value::String(value) => Ok(value.clone()),
                _ => Err(invalid()),
            })
            .collect(),
        Some(_) => Err(invalid()),
    }
}

struct Driver<'a> {
    session: &'a CrawlerSession,
    shown: Mutex<Option<String>>,
    tab: CrawlerTab,
    origin: String,
    observed: Arc<Mutex<Observed>>,
    changed: Receiver<()>,
}

impl Driver<'_> {
    fn own_url<'c>(&self, command: &'c Object) -> Result<&'c str> {
        let url = required(command, "url")?;
        if url.starts_with(&format!("{}/", self.origin)) { Ok(url) } else { Err("unexpected origin".into()) }
    }

    async fn wait<T>(&self, mut select: impl FnMut(&mut Observed) -> Option<T>) -> Result<T> {
        loop {
            if let Some(value) = select(&mut self.observed.lock().unwrap()) {
                return Ok(value);
            }
            self.changed.recv().await.map_err(|_| "observation closed")?;
        }
    }

    async fn navigate(&self, command: &Object, timeout: Duration) -> Result<Value> {
        let url = self.own_url(command)?;
        let mut observed = self.observed.lock().unwrap();
        observed.paths = strings(command, "paths")?;
        observed.names = strings(command, "headers")?;
        observed.requests.clear();
        observed.sent.clear();
        observed.responses.clear();
        observed.loaded.clear();
        drop(observed);
        self.tab.navigate(url, "interactive", timeout).await.map_err(|error| error.to_string())?;
        self.tab.document_ready(timeout).await.map_err(|error| error.to_string())?;
        self.evaluate("() => location.href", "null").await
    }

    async fn show(&self, command: &Object) -> Result<Value> {
        let url = self.own_url(command)?;
        self.hide().await;
        let shown = self.session.show_page(url).await.map_err(|error| error.to_string())?;
        *self.shown.lock().unwrap() = Some(shown);
        Ok(Value::Null)
    }

    /// Bring the attached tab to the front so a person can act in it.
    /// Unlike `show`, the tab stays attached: scripted input and reading
    /// the result continue on the same page the person just used.
    async fn reveal(&self) -> Result<Value> {
        self.tab.activate().await.map_err(|error| error.to_string())?;
        Ok(Value::Null)
    }

    /// Closing fails when the person has already closed the tab.
    async fn hide(&self) {
        let shown = self.shown.lock().unwrap().take();
        if let Some(shown) = shown {
            let _ = self.session.close_page(&shown).await;
        }
    }

    async fn response(&self, command: &Object) -> Result<Value> {
        let path = required(command, "path")?;
        let names = strings(command, "headers")?;
        let with_request_body = match command.get("request_body") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("expected a boolean: request_body".into()),
        };
        let (response, succeeded) = self.wait(|observed| observed.take_response(path)).await?;
        if !succeeded {
            return Err("response interrupted".into());
        }
        let bytes = self.tab.response_body(&response.id, BODY_LIMIT).await
            .map_err(|_| "response unavailable or too large")?;
        let body = String::from_utf8(bytes).map_err(|_| "expected a UTF-8 response")?;
        let mut headers = Object::new();
        for name in names {
            if let Some((_, value)) = response.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(&name)) {
                headers.insert(name, value.clone());
            }
        }
        let mut result = Object::new();
        result.insert("url".into(), Value::String(response.url));
        result.insert("status".into(), response.status);
        result.insert("headers".into(), Value::Object(headers));
        result.insert("body".into(), Value::String(body));
        if with_request_body {
            result.insert("request_body".into(), response.request_body.map_or(Value::Null, Value::String));
        }
        Ok(Value::Object(result))
    }

    async fn call(&self, command: &Object) -> Result<Value> {
        let argument = match string(command, "path") {
            None => "null".to_owned(),
            Some(path) => self.wait(|observed| {
                observed.requests.iter().find(|(key, _)| key == path).map(|(_, held)| json::to_string(held))
            }).await?,
        };
        self.evaluate(required(command, "function")?, &argument).await
    }

    async fn evaluate(&self, function: &str, argument: &str) -> Result<Value> {
        let expected = json::to_string(&self.origin);
        let script = format!(
            "location.origin === {expected} ? Promise.resolve(({function})({argument})).then(value => ({{value}})) : null"
        );
        match self.tab.evaluate(&script).await.map_err(|error| error.to_string())? {
            Value::Object(mut result) => Ok(result.remove("value").unwrap_or(Value::Null)),
            _ => Err("unexpected origin".into()),
        }
    }

    async fn screenshot(&self, command: &Object) -> Result<Value> {
        let clip = match (command.get("x"), command.get("y"), command.get("width"), command.get("height")) {
            (Some(Value::Number(a)), Some(Value::Number(b)), Some(Value::Number(c)), Some(Value::Number(d))) => {
                Some((number(a)?, number(b)?, number(c)?, number(d)?))
            }
            _ => None,
        };
        let bytes = self.tab.screenshot_clip(clip).await.map_err(|error| error.to_string())?;
        let mut out = Object::new();
        out.insert("data".into(), Value::String(base64::engine::general_purpose::STANDARD.encode(&bytes)));
        Ok(Value::Object(out))
    }

    async fn click(&self, command: &Object) -> Result<Value> {
        let x = match command.get("x") {
            Some(Value::Number(Number::F64(value))) => *value,
            Some(Value::Number(Number::U64(value))) => *value as f64,
            Some(Value::Number(Number::I64(value))) => *value as f64,
            _ => return Err("expected a number: x".into()),
        };
        let y = match command.get("y") {
            Some(Value::Number(Number::F64(value))) => *value,
            Some(Value::Number(Number::U64(value))) => *value as f64,
            Some(Value::Number(Number::I64(value))) => *value as f64,
            _ => return Err("expected a number: y".into()),
        };
        self.tab.click(x, y).await.map_err(|error| error.to_string())?;
        Ok(Value::Null)
    }

    async fn command(&self, command: &Object, timeout: Duration) -> Result<Value> {
        let params = match command.get("params") {
            None => Object::new(),
            Some(Value::Object(params)) => params.clone(),
            Some(_) => return Err("expected an object: params".into()),
        };
        self.tab.command_with_timeout(required(command, "method")?, Value::Object(params), timeout).await
            .map_err(|error| match error {
                CrawlerError::Protocol(error) if error.kind == ProtocolErrorKind::CommandTimeout => TIMED_OUT.into(),
                error => error.to_string(),
            })
    }

    async fn run(&self, line: &str) -> Result<Value> {
        let command: Object = json::from_str(line).map_err(|_| "expected a JSON object")?;
        let timeout = match command.get("timeout_ms") {
            None => Duration::from_secs(30),
            Some(Value::Number(Number::U64(value))) => Duration::from_millis(*value),
            Some(_) => return Err("expected a non-negative integer: timeout_ms".into()),
        };
        rt::timeout(timeout, async {
            match required(&command, "op")? {
                "navigate" => self.navigate(&command, timeout).await,
                "response" => self.response(&command).await,
                "evaluate" => self.call(&command).await,
                "show" => self.show(&command).await,
                "reveal" => self.reveal().await,
                "screenshot" => self.screenshot(&command).await,
                "click" => self.click(&command).await,
                "command" => self.command(&command, timeout).await,
                "hide" => {
                    self.hide().await;
                    Ok(Value::Null)
                }
                _ => Err("unknown op".into()),
            }
        }).await.map_err(|_| TIMED_OUT)?
    }
}

fn number(value: &Number) -> std::result::Result<f64, String> {
    match value {
        Number::F64(value) => Ok(*value),
        Number::U64(value) => Ok(*value as f64),
        Number::I64(value) => Ok(*value as f64),
    }
}

fn write_line(result: Result<Value>) -> Result<()> {
    let mut output = Object::new();
    output.insert("ok".into(), Value::Bool(result.is_ok()));
    match result {
        Ok(value) => output.insert("value".into(), value),
        Err(error) => {
            output.insert("timed_out".into(), Value::Bool(error == TIMED_OUT));
            output.insert("error".into(), Value::String(error))
        }
    };
    let line = json::to_string(&Value::Object(output));
    if line.len() > LINE_LIMIT {
        return write_line(Err("result too large".into()));
    }
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{line}").and_then(|()| stdout.flush()).map_err(|_| "write failed".into())
}

/// The caller writes one command at a time, so a blocked send never delays the
/// end of input. `ended` closes when this returns.
fn read_lines(lines: &Sender<String>, _ended: Sender<()>) {
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        if lines.send_blocking(line).is_err() {
            return;
        }
    }
}

async fn serve(
    session: &CrawlerSession, origin: String, extra_origins: Vec<String>,
    commands: Receiver<String>, ended: Receiver<()>, visible: bool,
) -> Result<()> {
    let tab = session.new_tab(TabOptions { apply_stealth: false, hidden: !visible, ..TabOptions::default() }).await
        .map_err(|error| format!("new tab failed: {error}"))?;
    let observed = Arc::new(Mutex::new(Observed {
        prefixes: std::iter::once(origin.clone()).chain(extra_origins).collect(),
        ..Observed::default()
    }));
    let (notify, changed) = async_channel::bounded(1);
    let handler = |method: &str, record: fn(&mut Observed, &Object) -> Option<()>| {
        let (observed, notify) = (observed.clone(), notify.clone());
        tab.add_handler(method, Box::new(move |event| {
            let Value::Object(event) = event else { return };
            if record(&mut observed.lock().unwrap(), &event).is_some() {
                let _ = notify.try_send(());
            }
        }))
    };
    let _handlers = [
        handler("Network.requestWillBeSent", Observed::request),
        handler("Network.responseReceived", Observed::response),
        handler("Network.loadingFinished", |observed, event| observed.loaded(event, true)),
        handler("Network.loadingFailed", |observed, event| observed.loaded(event, false)),
    ];
    write_line(Ok(Value::Null))?;
    let driver = Driver { session, tab, origin, observed, changed, shown: Mutex::new(None) };
    let running = async {
        while let Ok(line) = commands.recv().await {
            write_line(driver.run(&line).await)?;
        }
        Ok(())
    };
    // A closed stdin cancels the operation in flight.
    let result = or(running, async {
        let _ = ended.recv().await;
        Ok(())
    }).await;
    driver.hide().await;
    result
}

fn run(control: String, origin: String, extra_origins: Vec<String>, visible: bool) -> Result<()> {
    let (lines, commands) = async_channel::bounded(1);
    let (open, ended) = async_channel::bounded(1);
    // Blocked on stdin until the caller closes it or this process exits.
    std::thread::spawn(move || read_lines(&lines, open));
    let control = if control == "-" {
        block_on(commands.recv()).map_err(|_| "expected an endpoint on stdin")?
    } else {
        control
    };
    let session = block_on(rt::timeout(Duration::from_secs(15), CrawlerSession::connect_external(control, false)))
        .map_err(|_| "attach timed out")?
        .map_err(|error| format!("attach failed: {error}"))?;
    let result = block_on(serve(&session, origin, extra_origins, commands, ended, visible));
    session.close_blocking(false);
    result
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()).collect();
    if args.is_empty() || args.iter().any(|arg| arg == "-h" || arg == "--help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let [control, origin, extra @ ..] = args.as_slice() else {
        eprintln!("shadowdriver-tab: expected CONTROL and ORIGIN; see shadowdriver-tab -h");
        return ExitCode::from(2);
    };
    let (visible, extra): (bool, Vec<String>) = match extra.first() {
        Some(flag) if flag == "--visible" => (true, extra[1..].to_vec()),
        _ => (false, extra.to_vec()),
    };
    match run(control.clone(), origin.clone(), extra, visible) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("shadowdriver-tab: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Observed;

    #[test]
    fn only_the_whole_origin_matches() {
        let observed = Observed {
            prefixes: vec!["https://x.com".into(), "https://api.x.com".into()],
            paths: vec!["/probe".into()],
            ..Observed::default()
        };
        assert_eq!(observed.path("https://x.com/api/probe?q=1").as_deref(), Some("/probe"));
        assert_eq!(observed.path("https://api.x.com/graphql/abc/probe").as_deref(), Some("/probe"));
        assert_eq!(observed.path("https://x.com.example/probe"), None);
        assert_eq!(observed.path("https://x.com@example.com/probe"), None);
        assert_eq!(observed.path("https://x.com/other?next=/probe"), None);
        assert_eq!(observed.path("https://evil.example/api/probe"), None);
    }
}
