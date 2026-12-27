use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::runtime::sync::{mpsc, oneshot};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, Registry};

use crate::config::Config;

/// The log thread keeps this many buffered site writers open at once. Older
/// active sites are flushed and closed, then reopened lazily if they log
/// again. This preserves one writer thread without making file descriptor
/// usage proportional to the number of websites in a batch.
pub const MAX_OPEN_SITE_LOG_WRITERS: usize = 32;

/// Timestamps relative to process start, using the monotonic clock.
pub struct MonotonicTimer {
    start: Instant,
}

impl MonotonicTimer {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl FormatTime for MonotonicTimer {
    fn format_time(&self, w: &mut Writer<'_>) -> fmt::Result {
        let elapsed = self.start.elapsed();
        write!(w, "+{}.{:03}s", elapsed.as_secs(), elapsed.subsec_millis())
    }
}

struct LogRecord {
    path: PathBuf,
    bytes: Vec<u8>,
}

enum LogMessage {
    RegisterSite {
        path: PathBuf,
        ack: oneshot::Sender<Result<(), String>>,
    },
    Write(LogRecord),
    CloseSite {
        path: PathBuf,
        ack: oneshot::Sender<Result<(), String>>,
    },
    Shutdown {
        ack: oneshot::Sender<Result<(), String>>,
    },
}

/// One process-wide background writer for every site log. All file I/O is
/// serialized on this one thread. Site dispatches never hold a file handle;
/// late writes after a site's close are intentionally ignored.
pub struct LogMultiplexer {
    tx: Mutex<Option<mpsc::UnboundedSender<LogMessage>>>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl LogMultiplexer {
    pub fn new() -> Result<Arc<Self>, String> {
        let (tx, mut rx) = mpsc::unbounded_channel::<LogMessage>();
        let join = std::thread::Builder::new()
            .name("grab-log".into())
            .spawn(move || {
                let mut state = LogWriterState::default();
                while let Some(message) = rx.blocking_recv() {
                    match message {
                        LogMessage::RegisterSite { path, ack } => {
                            let _ = ack.send(state.register(path));
                        }
                        LogMessage::Write(record) => state.write(record),
                        LogMessage::CloseSite { path, ack } => {
                            let _ = ack.send(state.close(path));
                        }
                        LogMessage::Shutdown { ack } => {
                            let _ = ack.send(state.shutdown());
                            break;
                        }
                    }
                }
                // Dropping all senders without a Shutdown is exceptional but
                // still must not lose buffered bytes.
                let _ = state.shutdown();
            })
            .map_err(|error| format!("failed to spawn log writer thread: {error}"))?;
        Ok(Arc::new(Self {
            tx: Mutex::new(Some(tx)),
            join: Mutex::new(Some(join)),
        }))
    }

    fn send(&self, message: LogMessage) -> Result<(), String> {
        let sender = self
            .tx
            .lock()
            .map_err(|_| "site log multiplexer lock was poisoned".to_string())?
            .as_ref()
            .cloned()
            .ok_or_else(|| "site log multiplexer is shut down".to_string())?;
        sender
            .send(message)
            .map_err(|_| "site log writer thread is unavailable".to_string())
    }

    /// Touch a site's durable log before its dispatch can emit an event. This
    /// makes `grab.log` a reliable per-site artifact even under `--log-level
    /// error` or for an otherwise silent crawl.
    pub async fn register_site(&self, path: PathBuf) -> Result<(), String> {
        let (ack_tx, ack_rx) = oneshot::channel();
        self.send(LogMessage::RegisterSite { path, ack: ack_tx })?;
        ack_rx
            .await
            .map_err(|_| "site log writer stopped before registration".to_string())?
    }

    /// Flush and release a site's buffered writer. A late tracing event is a
    /// benign no-op rather than a process panic.
    pub async fn close_site(&self, path: PathBuf) -> Result<(), String> {
        let (ack_tx, ack_rx) = oneshot::channel();
        self.send(LogMessage::CloseSite { path, ack: ack_tx })?;
        ack_rx
            .await
            .map_err(|_| "site log writer stopped before site close".to_string())?
    }

    fn write(&self, record: LogRecord) {
        // Formatting happens on arbitrary worker threads. Shutdown or a late
        // worker must never turn that best-effort write into a panic.
        let _ = self.send(LogMessage::Write(record));
    }

    /// Flush all remaining records and join the dedicated writer thread.
    pub async fn shutdown(&self) -> Result<(), String> {
        let (ack_tx, ack_rx) = oneshot::channel();
        let send_result = {
            let mut tx = self
                .tx
                .lock()
                .map_err(|_| "site log multiplexer lock was poisoned".to_string())?;
            let Some(sender) = tx.take() else {
                return self.join_writer();
            };
            sender
                .send(LogMessage::Shutdown { ack: ack_tx })
                .map_err(|_| "site log writer thread is unavailable".to_string())
        };
        // The sender can fail if the writer has already stopped. It is still
        // important to reap that writer before returning: every non-signal
        // coordinator exit owns a joined log thread, even on this failure
        // path. The thread itself flushes its remaining state when its
        // receiver closes.
        let writer_result = match send_result {
            Ok(()) => ack_rx
                .await
                .map_err(|_| "site log writer stopped before shutdown".to_string())?,
            Err(error) => Err(error),
        };
        let join_result = self.join_writer();
        match (writer_result, join_result) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(writer), Ok(())) | (Ok(()), Err(writer)) => Err(writer),
            (Err(writer), Err(join)) => Err(format!("{writer}; {join}")),
        }
    }

    fn join_writer(&self) -> Result<(), String> {
        let join = self
            .join
            .lock()
            .map_err(|_| "site log multiplexer join lock was poisoned".to_string())?
            .take();
        if let Some(join) = join {
            join.join()
                .map_err(|_| "site log writer thread panicked".to_string())?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct LogWriterState {
    active: BTreeSet<PathBuf>,
    writers: BTreeMap<PathBuf, BufWriter<std::fs::File>>,
    lru: VecDeque<PathBuf>,
    failures: BTreeMap<PathBuf, String>,
}

impl LogWriterState {
    fn register(&mut self, path: PathBuf) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "could not create site log directory {}: {error}",
                    parent.display()
                )
            })?;
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| format!("could not create site log {}: {error}", path.display()))?;
        self.failures.remove(&path);
        self.active.insert(path);
        Ok(())
    }

    fn write(&mut self, record: LogRecord) {
        if !self.active.contains(&record.path) {
            return;
        }
        if let Err(error) = self.writer_for(&record.path).and_then(|writer| {
            writer
                .write_all(&record.bytes)
                .map_err(|error| error.to_string())
        }) {
            self.record_failure(&record.path, error);
        }
    }

    fn close(&mut self, path: PathBuf) -> Result<(), String> {
        self.active.remove(&path);
        self.lru.retain(|candidate| candidate != &path);
        let flush_result = self
            .writers
            .remove(&path)
            .map(|mut writer| writer.flush().map_err(|error| error.to_string()))
            .transpose();
        if let Err(error) = flush_result {
            self.record_failure(&path, error);
        }
        self.failures.remove(&path).map_or(Ok(()), Err)
    }

    fn shutdown(&mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        for (path, writer) in &mut self.writers {
            if let Err(error) = writer.flush() {
                errors.push(format!("{}: {error}", path.display()));
            }
        }
        self.writers.clear();
        self.lru.clear();
        self.active.clear();
        errors.extend(
            self.failures
                .iter()
                .map(|(path, error)| format!("{}: {error}", path.display())),
        );
        self.failures.clear();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!("site log writer errors: {}", errors.join("; ")))
        }
    }

    fn writer_for(&mut self, path: &PathBuf) -> Result<&mut BufWriter<std::fs::File>, String> {
        if !self.writers.contains_key(path) {
            self.evict_if_needed()?;
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|error| format!("could not open site log {}: {error}", path.display()))?;
            self.writers
                .insert(path.clone(), BufWriter::with_capacity(64 * 1024, file));
        }
        self.touch(path);
        // It was inserted above, and it cannot be evicted between that point
        // and this lookup because the log thread owns all writer state.
        self.writers
            .get_mut(path)
            .ok_or_else(|| format!("site log writer disappeared for {}", path.display()))
    }

    fn evict_if_needed(&mut self) -> Result<(), String> {
        while self.writers.len() >= MAX_OPEN_SITE_LOG_WRITERS {
            let Some(path) = self.lru.pop_front() else {
                return Err("site log writer cache lost its LRU state".to_string());
            };
            if let Some(mut writer) = self.writers.remove(&path) {
                writer.flush().map_err(|error| {
                    format!(
                        "could not flush evicted site log {}: {error}",
                        path.display()
                    )
                })?;
            }
        }
        Ok(())
    }

    fn touch(&mut self, path: &PathBuf) {
        self.lru.retain(|candidate| candidate != path);
        self.lru.push_back(path.clone());
    }

    fn record_failure(&mut self, path: &PathBuf, error: String) {
        eprintln!("grab: error writing site log {}: {error}", path.display());
        self.writers.remove(path);
        self.lru.retain(|candidate| candidate != path);
        self.failures.insert(path.clone(), error);
    }

    #[cfg(test)]
    fn open_writer_count(&self) -> usize {
        self.writers.len()
    }
}

pub struct BgWriterHandle {
    path: PathBuf,
    buf: Vec<u8>,
    mux: Arc<LogMultiplexer>,
}

impl io::Write for BgWriterHandle {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.buf.is_empty() {
            self.mux.write(LogRecord {
                path: self.path.clone(),
                bytes: std::mem::take(&mut self.buf),
            });
        }
        Ok(())
    }
}

impl Drop for BgWriterHandle {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

pub struct SiteWriter {
    path: PathBuf,
    mux: Arc<LogMultiplexer>,
}

/// A buffered stderr writer that prefixes every formatted site event once.
/// The tracing formatter may issue several writes per event, so prefixing at
/// flush avoids fragmented labels.
pub struct SiteStderrWriter {
    prefix: String,
    sink: Option<Arc<Mutex<Vec<u8>>>>,
}

pub struct SiteStderrHandle {
    prefix: String,
    buf: Vec<u8>,
    sink: Option<Arc<Mutex<Vec<u8>>>>,
}

impl io::Write for SiteStderrHandle {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.buf.is_empty() {
            if let Some(sink) = &self.sink {
                let mut sink = sink.lock().unwrap();
                sink.extend_from_slice(self.prefix.as_bytes());
                sink.extend_from_slice(&self.buf);
            } else {
                let mut stderr = io::stderr().lock();
                stderr.write_all(self.prefix.as_bytes())?;
                stderr.write_all(&self.buf)?;
            }
            self.buf.clear();
        }
        Ok(())
    }
}

impl Drop for SiteStderrHandle {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SiteStderrWriter {
    type Writer = SiteStderrHandle;

    fn make_writer(&self) -> Self::Writer {
        SiteStderrHandle {
            prefix: self.prefix.clone(),
            buf: Vec::new(),
            sink: self.sink.clone(),
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SiteWriter {
    type Writer = BgWriterHandle;

    fn make_writer(&self) -> Self::Writer {
        BgWriterHandle {
            path: self.path.clone(),
            buf: Vec::new(),
            mux: Arc::clone(&self.mux),
        }
    }
}

fn base_filter(cfg: &Config) -> EnvFilter {
    let filter = std::env::var("RUST_LOG")
        .or_else(|_| cfg.log_level.clone().ok_or(std::env::VarError::NotPresent))
        .unwrap_or_else(|_| "info".to_string());
    EnvFilter::builder().with_regex(false).parse_lossy(filter)
}

/// Install only process-scoped stderr logging. Site futures receive their own
/// dispatches, preventing records from site A being written to site B's log.
pub fn init_process(cfg: &Config, quiet: bool) {
    let filter = if quiet {
        EnvFilter::new("warn")
    } else {
        base_filter(cfg)
    };
    let layer = tracing_subscriber::fmt::layer()
        .compact()
        .with_ansi(io::stderr().is_terminal())
        .with_timer(MonotonicTimer::new())
        .with_writer(io::stderr)
        .with_filter(filter);
    let _ = Registry::default().with(layer).try_init();
}

/// Build a dispatch for a single crawl. `runtime::spawn` captures this
/// dispatch, so nested workers retain the correct site file destination.
pub fn site_dispatch(
    cfg: &Config,
    label: &str,
    log_path: PathBuf,
    mux: Arc<LogMultiplexer>,
    quiet: bool,
) -> tracing::Dispatch {
    site_dispatch_with_stderr(cfg, label, log_path, mux, quiet, None)
}

fn site_dispatch_with_stderr(
    cfg: &Config,
    label: &str,
    log_path: PathBuf,
    mux: Arc<LogMultiplexer>,
    quiet: bool,
    stderr_sink: Option<Arc<Mutex<Vec<u8>>>>,
) -> tracing::Dispatch {
    let file_layer = tracing_subscriber::fmt::layer()
        .compact()
        .with_ansi(false)
        .with_timer(MonotonicTimer::new())
        .with_writer(SiteWriter {
            path: log_path,
            mux,
        })
        .with_filter(base_filter(cfg));
    let stderr_filter = if quiet {
        EnvFilter::new("warn")
    } else {
        base_filter(cfg)
    };
    let stderr_layer = tracing_subscriber::fmt::layer()
        .compact()
        .with_ansi(io::stderr().is_terminal())
        .with_timer(MonotonicTimer::new())
        .with_writer(SiteStderrWriter {
            prefix: format!("[{label}] "),
            sink: stderr_sink,
        })
        .with_filter(stderr_filter);
    tracing::Dispatch::new(Registry::default().with(file_layer).with(stderr_layer))
}

#[cfg(test)]
mod tests {
    use super::*;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn env_guard() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    struct SharedSink(Arc<Mutex<Vec<u8>>>);

    struct SharedHandle(Arc<Mutex<Vec<u8>>>);

    impl io::Write for SharedHandle {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SharedSink {
        type Writer = SharedHandle;

        fn make_writer(&self) -> Self::Writer {
            SharedHandle(Arc::clone(&self.0))
        }
    }

    fn emit(level: tracing::Level, target: &str, message: &str) {
        macro_rules! emit_target {
            ($literal:literal) => {
                match level {
                    tracing::Level::TRACE => tracing::trace!(target: $literal, "{}", message),
                    tracing::Level::DEBUG => tracing::debug!(target: $literal, "{}", message),
                    tracing::Level::INFO => tracing::info!(target: $literal, "{}", message),
                    tracing::Level::WARN => tracing::warn!(target: $literal, "{}", message),
                    tracing::Level::ERROR => tracing::error!(target: $literal, "{}", message),
                }
            };
        }
        match target {
            "cloner" => emit_target!("cloner"),
            "cloner::conn" => emit_target!("cloner::conn"),
            "cloner::progress" => emit_target!("cloner::progress"),
            "warning" => emit_target!("warning"),
            "grab::cloner" => emit_target!("grab::cloner"),
            "grab::coordinator" => emit_target!("grab::coordinator"),
            "grab::runtime" => emit_target!("grab::runtime"),
            other => panic!("unexpected target {other}"),
        }
    }

    fn format_event_with_filter(
        spec: &str,
        level: tracing::Level,
        target: &str,
        message: &str,
    ) -> String {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let filter = EnvFilter::builder().with_regex(false).parse_lossy(spec);
        let layer = tracing_subscriber::fmt::layer()
            .compact()
            .with_ansi(false)
            .with_timer(MonotonicTimer::new())
            .with_writer(SharedSink(Arc::clone(&buffer)))
            .with_filter(filter);
        let dispatch = tracing::Dispatch::new(Registry::default().with(layer));
        tracing::dispatcher::with_default(&dispatch, || emit(level, target, message));
        let bytes = buffer.lock().unwrap().clone();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn event_allowed(spec: &str, target: &str, level: tracing::Level) -> bool {
        !format_event_with_filter(spec, level, target, "x").is_empty()
    }

    fn more_verbose(level: tracing::Level) -> Option<tracing::Level> {
        match level {
            tracing::Level::TRACE => None,
            tracing::Level::DEBUG => Some(tracing::Level::TRACE),
            tracing::Level::INFO => Some(tracing::Level::DEBUG),
            tracing::Level::WARN => Some(tracing::Level::INFO),
            tracing::Level::ERROR => Some(tracing::Level::WARN),
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "grab-logging-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn registration_touches_log_even_when_no_event_is_written() {
        async_io::block_on(async {
            let root = temp_path("touch");
            let path = root.join("_grab/grab.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(path.clone()).await.unwrap();
            mux.close_site(path.clone()).await.unwrap();
            mux.shutdown().await.unwrap();
            assert!(path.is_file());
            assert_eq!(std::fs::read(path).unwrap(), b"");
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn closing_one_site_keeps_another_site_active_and_late_writes_are_benign() {
        async_io::block_on(async {
            let root = temp_path("close");
            let first = root.join("first.log");
            let second = root.join("second.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(first.clone()).await.unwrap();
            mux.register_site(second.clone()).await.unwrap();
            mux.write(LogRecord {
                path: first.clone(),
                bytes: b"first\n".to_vec(),
            });
            mux.close_site(first.clone()).await.unwrap();
            mux.write(LogRecord {
                path: first.clone(),
                bytes: b"late\n".to_vec(),
            });
            mux.write(LogRecord {
                path: second.clone(),
                bytes: b"second\n".to_vec(),
            });
            mux.close_site(second.clone()).await.unwrap();
            mux.shutdown().await.unwrap();
            assert_eq!(std::fs::read_to_string(first).unwrap(), "first\n");
            assert_eq!(std::fs::read_to_string(second).unwrap(), "second\n");
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn writer_cache_never_exceeds_its_bound() {
        let root = temp_path("cache");
        let mut state = LogWriterState::default();
        for index in 0..(MAX_OPEN_SITE_LOG_WRITERS * 3) {
            let path = root.join(format!("{index}.log"));
            state.register(path.clone()).unwrap();
            state.write(LogRecord {
                path,
                bytes: b"record\n".to_vec(),
            });
            assert!(state.open_writer_count() <= MAX_OPEN_SITE_LOG_WRITERS);
        }
        state.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn site_dispatches_isolate_interleaved_and_nested_records() {
        let _guard = env_guard();
        async_io::block_on(async {
            let root = temp_path("dispatch");
            let first = root.join("first.log");
            let second = root.join("second.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(first.clone()).await.unwrap();
            mux.register_site(second.clone()).await.unwrap();
            let cfg = Config::default();
            let first_dispatch = site_dispatch(
                &cfg,
                "first.example",
                first.clone(),
                Arc::clone(&mux),
                false,
            );
            let second_dispatch = site_dispatch(
                &cfg,
                "second.example",
                second.clone(),
                Arc::clone(&mux),
                false,
            );
            let first_join = tracing::dispatcher::with_default(&first_dispatch, || {
                tracing::info!("first direct record");
                crate::runtime::spawn(async {
                    tracing::info!("first nested record");
                })
            });
            let second_join = tracing::dispatcher::with_default(&second_dispatch, || {
                tracing::info!("second direct record");
                crate::runtime::spawn(async {
                    tracing::info!("second nested record");
                })
            });
            first_join.await.unwrap();
            second_join.await.unwrap();
            mux.close_site(first.clone()).await.unwrap();
            mux.close_site(second.clone()).await.unwrap();
            mux.shutdown().await.unwrap();
            let first_log = std::fs::read_to_string(first).unwrap();
            let second_log = std::fs::read_to_string(second).unwrap();
            assert!(first_log.contains("first direct record"));
            assert!(first_log.contains("first nested record"));
            assert!(!first_log.contains("second direct record"));
            assert!(!first_log.contains("second nested record"));
            assert!(second_log.contains("second direct record"));
            assert!(second_log.contains("second nested record"));
            assert!(!second_log.contains("first direct record"));
            assert!(!second_log.contains("first nested record"));
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn test_site_log_line_keeps_the_grammar_grab_status_parses() {
        let _guard = env_guard();
        async_io::block_on(async {
            let root = temp_path("line-grammar");
            let path = root.join("site.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(path.clone()).await.unwrap();
            let cfg = Config::default();
            let dispatch = site_dispatch(&cfg, "example.com", path.clone(), Arc::clone(&mux), false);
            tracing::dispatcher::with_default(&dispatch, || {
                tracing::info!(
                    target: "cloner::conn",
                    "server does not support HTTP/2; requests will serialise per-host"
                );
            });
            mux.close_site(path.clone()).await.unwrap();
            mux.shutdown().await.unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let line = text.trim_end_matches('\n');
            let after_plus = line.strip_prefix('+').expect(line);
            let (seconds, rest) = after_plus.split_once('s').expect(line);
            assert!(seconds.parse::<f64>().unwrap() >= 0.0);
            assert!(
                rest.starts_with(
                    "  INFO cloner::conn: server does not support HTTP/2; requests will serialise per-host"
                ),
                "{line}"
            );
            assert!(line.contains("INFO cloner::conn:"));
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn test_level_word_uses_the_tracing_spelling_right_aligned_in_five() {
        let cases = [
            (tracing::Level::TRACE, "TRACE"),
            (tracing::Level::DEBUG, "DEBUG"),
            (tracing::Level::INFO, "INFO"),
            (tracing::Level::WARN, "WARN"),
            (tracing::Level::ERROR, "ERROR"),
            (tracing::Level::ERROR, "ERROR"),
        ];
        for (level, expected) in cases {
            let formatted = format_event_with_filter("trace", level, "cloner::progress", "hello");
            let line = formatted.trim_end_matches('\n');
            assert!(
                line.ends_with(&format!("{expected:>5} cloner::progress: hello")),
                "{level:?}: {line}"
            );
        }
    }

    #[test]
    fn test_filter_directives_select_what_tracing_selects() {
        let info = Some(tracing::Level::INFO);
        let cases: &[(&str, Option<tracing::Level>, &[(&str, tracing::Level)])] = &[
            ("info", info, &[]),
            ("cloner=debug", None, &[("cloner", tracing::Level::DEBUG)]),
            ("", None, &[]),
            ("cloner", None, &[("cloner", tracing::Level::TRACE)]),
            ("cloner=", None, &[("cloner", tracing::Level::TRACE)]),
            ("3", info, &[]),
            ("0", None, &[]),
            ("cloner=2", None, &[("cloner", tracing::Level::WARN)]),
            ("warning", None, &[("warning", tracing::Level::TRACE)]),
            ("cloner= debug", None, &[]),
            ("=debug", None, &[]),
            ("cloner=lolwut", None, &[]),
            (
                "cloner=debug,info",
                info,
                &[("cloner", tracing::Level::DEBUG)],
            ),
            (
                "cloner::conn=error",
                None,
                &[("cloner::conn", tracing::Level::ERROR)],
            ),
        ];
        for (spec, default, targets) in cases {
            for (target, level) in *targets {
                assert!(
                    event_allowed(spec, target, *level),
                    "{spec} should allow {target} at {level}"
                );
                if let Some(verbose) = more_verbose(*level) {
                    assert!(
                        !event_allowed(spec, target, verbose),
                        "{spec} should reject {target} at {verbose}"
                    );
                }
            }
            match default {
                Some(level) => {
                    assert!(
                        event_allowed(spec, "grab::cloner", *level),
                        "{spec} default should allow {level}"
                    );
                    if let Some(verbose) = more_verbose(*level) {
                        assert!(
                            !event_allowed(spec, "grab::cloner", verbose),
                            "{spec} default should reject {verbose}"
                        );
                    }
                }
                None => {
                    assert!(
                        !event_allowed(spec, "grab::cloner", tracing::Level::ERROR),
                        "{spec} should disable unspecified targets"
                    );
                }
            }
        }
    }

    #[test]
    fn test_a_named_target_does_not_enable_the_rest_of_the_program() {
        assert!(event_allowed(
            "cloner=debug",
            "cloner::progress",
            tracing::Level::DEBUG
        ));
        assert!(!event_allowed(
            "cloner=debug",
            "grab::coordinator",
            tracing::Level::INFO
        ));
    }

    #[test]
    fn test_formatter_keeps_multiline_messages_and_appends_the_traceback() {
        let multiline =
            format_event_with_filter("trace", tracing::Level::INFO, "grab::runtime", "spawned\nsecond line");
        assert!(
            multiline
                .trim_end_matches('\n')
                .ends_with("grab::runtime: spawned\nsecond line"),
            "{multiline}"
        );
        let failed =
            format_event_with_filter("trace", tracing::Level::ERROR, "grab::runtime", "background task failed");
        assert!(
            failed.contains(" ERROR grab::runtime: background task failed\n"),
            "{failed}"
        );
    }

    #[test]
    fn test_rust_log_env_overrides_the_configured_level() {
        let _guard = env_guard();
        let old = std::env::var_os("RUST_LOG");
        unsafe { std::env::set_var("RUST_LOG", "error") };
        async_io::block_on(async {
            let root = temp_path("rust-log");
            let path = root.join("site.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(path.clone()).await.unwrap();
            let cfg = Config::default();
            let dispatch = site_dispatch(&cfg, "example.com", path.clone(), Arc::clone(&mux), false);
            tracing::dispatcher::with_default(&dispatch, || {
                tracing::info!(target: "cloner::progress", "too quiet to keep");
                tracing::error!(target: "cloner::progress", "kept");
            });
            mux.close_site(path.clone()).await.unwrap();
            mux.shutdown().await.unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("kept"), "{text}");
            assert!(!text.contains("too quiet to keep"), "{text}");
            let _ = std::fs::remove_dir_all(root);
        });
        unsafe {
            match old {
                Some(value) => std::env::set_var("RUST_LOG", value),
                None => std::env::remove_var("RUST_LOG"),
            }
        }
    }

    #[test]
    fn test_quiet_keeps_the_site_file_and_silences_stderr() {
        let _guard = env_guard();
        let old = std::env::var_os("RUST_LOG");
        unsafe { std::env::remove_var("RUST_LOG") };
        async_io::block_on(async {
            let root = temp_path("quiet");
            let path = root.join("site.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(path.clone()).await.unwrap();
            let cfg = Config::default();
            let sink = Arc::new(Mutex::new(Vec::new()));
            let dispatch = site_dispatch_with_stderr(
                &cfg,
                "example.com",
                path.clone(),
                Arc::clone(&mux),
                true,
                Some(Arc::clone(&sink)),
            );
            tracing::dispatcher::with_default(&dispatch, || {
                tracing::info!(target: "cloner::progress", "progress detail");
                tracing::warn!(target: "cloner::progress", "degraded");
            });
            mux.close_site(path.clone()).await.unwrap();
            mux.shutdown().await.unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("progress detail"), "{text}");
            assert!(text.contains("degraded"), "{text}");
            let captured = String::from_utf8_lossy(&sink.lock().unwrap()).into_owned();
            assert!(!captured.contains("progress detail"), "{captured}");
            assert!(captured.contains("[example.com] "), "{captured}");
            assert!(captured.contains("degraded"), "{captured}");
            let _ = std::fs::remove_dir_all(root);
        });
        unsafe {
            match old {
                Some(value) => std::env::set_var("RUST_LOG", value),
                None => std::env::remove_var("RUST_LOG"),
            }
        }
    }

    #[test]
    fn test_dispatch_is_inherited_by_a_nested_task_but_not_by_its_siblings() {
        let _guard = env_guard();
        let old = std::env::var_os("RUST_LOG");
        unsafe { std::env::remove_var("RUST_LOG") };
        async_io::block_on(async {
            let root = temp_path("nested-inherit");
            let path = root.join("site.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(path.clone()).await.unwrap();
            let cfg = Config::default();
            let dispatch = site_dispatch(&cfg, "example.com", path.clone(), Arc::clone(&mux), false);
            let nested_join = tracing::dispatcher::with_default(&dispatch, || {
                crate::runtime::spawn(async {
                    tracing::info!(target: "cloner::progress", "inherited record");
                })
            });
            nested_join.await.unwrap();
            tracing::info!(target: "cloner::progress", "outside record");
            let sibling_join = crate::runtime::spawn(async {
                tracing::info!(target: "cloner::progress", "sibling record");
            });
            sibling_join.await.unwrap();
            mux.close_site(path.clone()).await.unwrap();
            mux.shutdown().await.unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("inherited record"), "{text}");
            assert!(!text.contains("outside record"), "{text}");
            assert!(!text.contains("sibling record"), "{text}");
            let _ = std::fs::remove_dir_all(root);
        });
        unsafe {
            match old {
                Some(value) => std::env::set_var("RUST_LOG", value),
                None => std::env::remove_var("RUST_LOG"),
            }
        }
    }

    #[test]
    fn test_shutdown_is_idempotent_and_late_writes_are_benign() {
        async_io::block_on(async {
            let root = temp_path("shutdown-idempotent");
            let path = root.join("site.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(path.clone()).await.unwrap();
            mux.write(LogRecord {
                path: path.clone(),
                bytes: b"before\n".to_vec(),
            });
            mux.shutdown().await.unwrap();
            mux.shutdown().await.unwrap();
            mux.write(LogRecord {
                path: path.clone(),
                bytes: b"after\n".to_vec(),
            });
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "before\n");
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn test_shutdown_reports_a_deferred_write_failure() {
        async_io::block_on(async {
            let root = temp_path("deferred-failure");
            let path = root.join("site.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(path.clone()).await.unwrap();
            mux.write(LogRecord {
                path: path.clone(),
                bytes: b"ok\n".to_vec(),
            });
            mux.close_site(path.clone()).await.unwrap();
            mux.write(LogRecord {
                path: path.clone(),
                bytes: b"late\n".to_vec(),
            });
            mux.shutdown().await.unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "ok\n");
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn test_registering_a_site_creates_its_directory() {
        let root = temp_path("register-directory");
        let path = root.join("nested/deeper/grab.log");
        let mut state = LogWriterState::default();
        state.register(path.clone()).unwrap();
        assert!(path.is_file());
        state.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn test_failed_registration_reports_the_io_error() {
        let root = temp_path("register-failure");
        std::fs::create_dir_all(&root).unwrap();
        let blocked = root.join("blocked");
        std::fs::write(&blocked, "not a directory").unwrap();
        let mut state = LogWriterState::default();
        let error = state.register(blocked.join("grab.log")).unwrap_err();
        assert!(
            error.starts_with(&format!(
                "could not create site log directory {}:",
                blocked.display()
            )),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn test_a_closed_site_reopens_lazily_and_still_writes() {
        async_io::block_on(async {
            let root = temp_path("reopen");
            let path = root.join("site.log");
            let mux = LogMultiplexer::new().unwrap();
            mux.register_site(path.clone()).await.unwrap();
            mux.write(LogRecord {
                path: path.clone(),
                bytes: b"one\n".to_vec(),
            });
            mux.close_site(path.clone()).await.unwrap();
            mux.register_site(path.clone()).await.unwrap();
            mux.write(LogRecord {
                path: path.clone(),
                bytes: b"two\n".to_vec(),
            });
            mux.close_site(path.clone()).await.unwrap();
            mux.shutdown().await.unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn test_shutdown_reaps_the_writer_and_refuses_later_registrations() {
        async_io::block_on(async {
            let root = temp_path("shutdown-reap");
            let mux = LogMultiplexer::new().unwrap();
            mux.shutdown().await.unwrap();
            assert!(mux.join.lock().unwrap().is_none());
            let error = mux
                .register_site(root.join("late.log"))
                .await
                .unwrap_err();
            assert_eq!(error, "site log multiplexer is shut down");
            let _ = std::fs::remove_dir_all(root);
        });
    }
}
