//! Process-owned Chromium resource telemetry.
//!
//! A batch owns one browser process, so Chromium telemetry is intentionally
//! coordinated here rather than emitted from individual `Cloner`s. One task
//! samples the pool, serializes every file write outside the async executor,
//! and removes a site only after its final sample is durably appended.

use std::collections::BTreeMap;
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustc_hash::FxHashMap;
use shadowdriver::{BrowserError, Pool};

use crate::config::CHROMIUM_STATS_INTERVAL;
use crate::runtime;
use crate::runtime::sync::oneshot;

trait ChromiumStatsSource: Send + Sync {
    fn chromium_stats<'a>(
        &'a self,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<Option<shadowdriver::ChromiumStats>, BrowserError>>
                + Send
                + 'a,
        >,
    >;

    fn chromium_live_stats<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = shadowdriver::ChromiumLiveStats> + Send + 'a>>;
}

struct PoolStatsSource(Arc<Pool>);

impl ChromiumStatsSource for PoolStatsSource {
    fn chromium_stats<'a>(
        &'a self,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<Option<shadowdriver::ChromiumStats>, BrowserError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async move { self.0.chromium_stats().await })
    }

    fn chromium_live_stats<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = shadowdriver::ChromiumLiveStats> + Send + 'a>> {
        Box::pin(async move { self.0.chromium_live_stats().await })
    }
}

const STRESS_LIVE_TELEMETRY_ENV: &str = "GRAB_STRESS_LIVE_TELEMETRY";
const STRESS_LIVE_TELEMETRY_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct TelemetryDestination {
    pub site_index: usize,
    pub state_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TelemetryMode {
    SingleSiteProcess,
    SharedProcess,
}

impl TelemetryMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::SingleSiteProcess => "single-site-process",
            Self::SharedProcess => "shared-process",
        }
    }
}

enum TelemetryMessage {
    Complete {
        site_index: usize,
        ack: oneshot::Sender<Result<(), String>>,
    },
    Shutdown {
        ack: oneshot::Sender<Result<(), String>>,
    },
}

/// Handle for the one process-level telemetry owner. `complete_site` is an
/// acknowledgement boundary: after it resolves, that site's log will receive
/// no further rows from this browser process.
pub struct ChromiumTelemetry {
    tx: async_channel::Sender<TelemetryMessage>,
    join: Mutex<Option<shadowdriver::rt::JoinHandle<Result<(), String>>>>,
}

impl ChromiumTelemetry {
    pub fn start(pool: Arc<Pool>, destinations: Vec<TelemetryDestination>) -> Arc<Self> {
        start_with_source(Arc::new(PoolStatsSource(pool)), destinations)
    }

    pub async fn complete_site(&self, site_index: usize) -> Result<(), String> {
        let (ack_tx, ack_rx) = oneshot::channel();
        self.tx
            .try_send(TelemetryMessage::Complete {
                site_index,
                ack: ack_tx,
            })
            .map_err(|_| "Chromium telemetry owner is unavailable".to_string())?;
        ack_rx
            .await
            .map_err(|_| "Chromium telemetry owner stopped before site completion".to_string())?
    }

    pub async fn shutdown(&self) -> Result<(), String> {
        let (ack_tx, ack_rx) = oneshot::channel();
        let send_result = self.tx.try_send(TelemetryMessage::Shutdown { ack: ack_tx });
        let command_result = match send_result {
            Ok(()) => ack_rx
                .await
                .map_err(|_| "Chromium telemetry owner stopped during shutdown".to_string())?,
            Err(_) => Ok(()),
        };
        let join = self
            .join
            .lock()
            .map_err(|_| "Chromium telemetry join lock was poisoned".to_string())?
            .take();
        if let Some(join) = join {
            join.await
                .map_err(|error| format!("Chromium telemetry task failed: {error}"))??;
        }
        command_result
    }
}

fn start_with_source(
    source: Arc<dyn ChromiumStatsSource>,
    destinations: Vec<TelemetryDestination>,
) -> Arc<ChromiumTelemetry> {
    let mode = if destinations.len() > 1 {
        TelemetryMode::SharedProcess
    } else {
        TelemetryMode::SingleSiteProcess
    };
    let (tx, rx) = async_channel::unbounded();
    let join = runtime::spawn(run(source, destinations, mode, rx));
    Arc::new(ChromiumTelemetry {
        tx,
        join: Mutex::new(Some(join)),
    })
}

async fn run(
    pool: Arc<dyn ChromiumStatsSource>,
    destinations: Vec<TelemetryDestination>,
    mode: TelemetryMode,
    rx: async_channel::Receiver<TelemetryMessage>,
) -> Result<(), String> {
    let result = run_owner(pool, destinations, mode, &rx).await;
    while rx.try_recv().is_ok() {}
    result
}

async fn run_owner(
    pool: Arc<dyn ChromiumStatsSource>,
    destinations: Vec<TelemetryDestination>,
    mode: TelemetryMode,
    rx: &async_channel::Receiver<TelemetryMessage>,
) -> Result<(), String> {
    let mut active = destinations
        .into_iter()
        .map(|destination| (destination.site_index, destination.state_path))
        .collect::<BTreeMap<_, _>>();
    let live_enabled = std::env::var_os(STRESS_LIVE_TELEMETRY_ENV).is_some();
    let mut sample_interval = runtime::time::interval(CHROMIUM_STATS_INTERVAL);
    let mut live_interval = runtime::time::interval(STRESS_LIVE_TELEMETRY_INTERVAL);
    let mut previous_cpu = FxHashMap::default();
    let mut previous_sample = Instant::now();

    loop {
        enum Event {
            Sample,
            Live,
            Message(Option<TelemetryMessage>),
        }

        let event = if live_enabled {
            futures_lite::future::race(
                futures_lite::future::race(
                    async {
                        sample_interval.tick().await;
                        Event::Sample
                    },
                    async { Event::Message(rx.recv().await.ok()) },
                ),
                async {
                    live_interval.tick().await;
                    Event::Live
                },
            )
            .await
        } else {
            futures_lite::future::race(
                async {
                    sample_interval.tick().await;
                    Event::Sample
                },
                async { Event::Message(rx.recv().await.ok()) },
            )
            .await
        };

        match event {
            Event::Sample => {
                sample_stats(
                    &pool,
                    &active,
                    mode,
                    &mut previous_cpu,
                    &mut previous_sample,
                )
                .await?;
            }
            Event::Live => {
                sample_live(&pool, &active, mode).await?;
            }
            Event::Message(None) => return Ok(()),
            Event::Message(Some(TelemetryMessage::Complete { site_index, ack })) => {
                // Collapse completion messages already queued into one CDP
                // observation. Each acknowledgement waits for that one sample
                // to be serialized before its path is deactivated.
                let mut completions = vec![(site_index, ack)];
                let mut shutdown = None;
                loop {
                    match rx.try_recv() {
                        Ok(TelemetryMessage::Complete { site_index, ack }) => {
                            completions.push((site_index, ack));
                        }
                        Ok(TelemetryMessage::Shutdown { ack }) => {
                            shutdown = Some(ack);
                            break;
                        }
                        Err(async_channel::TryRecvError::Empty) => break,
                        Err(async_channel::TryRecvError::Closed) => break,
                    }
                }
                let result = sample_stats(
                    &pool,
                    &active,
                    mode,
                    &mut previous_cpu,
                    &mut previous_sample,
                )
                .await;
                for (site_index, ack) in completions {
                    if result.is_ok() {
                        active.remove(&site_index);
                    }
                    let _ = ack.send(result.clone());
                }
                if let Some(ack) = shutdown {
                    let _ = ack.send(result.clone());
                    return result;
                }
                result?;
            }
            Event::Message(Some(TelemetryMessage::Shutdown { ack })) => {
                let result = sample_stats(
                    &pool,
                    &active,
                    mode,
                    &mut previous_cpu,
                    &mut previous_sample,
                )
                .await;
                let _ = ack.send(result.clone());
                return result;
            }
        }
    }
}

async fn sample_stats(
    pool: &Arc<dyn ChromiumStatsSource>,
    active: &BTreeMap<usize, PathBuf>,
    mode: TelemetryMode,
    previous_cpu: &mut FxHashMap<u64, f64>,
    previous_sample: &mut Instant,
) -> Result<(), String> {
    if active.is_empty() {
        return Ok(());
    }
    let stats = match pool.chromium_stats().await {
        Ok(stats) => stats,
        // A runtime-budget stop intentionally closes the pool before every
        // site has reached its completion acknowledgement. There is no final
        // live browser sample to write in that state, but the crawl's durable
        // scheduler evidence remains valid and must not be recast as an
        // infrastructure failure.
        Err(error) if is_pool_closed(&error) => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not collect Chromium resource snapshot: {error}"
            ));
        }
    };
    let Some(stats) = stats else {
        return Ok(());
    };
    let elapsed = previous_sample.elapsed();
    *previous_sample = Instant::now();
    let (cpu_time, cpu_delta, cpu_percent) = cpu_sample(&stats, previous_cpu, elapsed);
    let paths = active.values().cloned().collect::<Vec<_>>();
    shadowdriver::rt::spawn_blocking(move || {
        for state_path in paths {
            append_chromium_stats(&state_path, &stats, cpu_time, cpu_delta, cpu_percent, mode)
                .map_err(|error| {
                    format!(
                        "could not write Chromium resource snapshot {}: {error}",
                        state_path.display()
                    )
                })?;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|error| format!("Chromium telemetry writer task failed: {error}"))?
}

async fn sample_live(
    pool: &Arc<dyn ChromiumStatsSource>,
    active: &BTreeMap<usize, PathBuf>,
    mode: TelemetryMode,
) -> Result<(), String> {
    if active.is_empty() {
        return Ok(());
    }
    let stats = pool.chromium_live_stats().await;
    let paths = active.values().cloned().collect::<Vec<_>>();
    shadowdriver::rt::spawn_blocking(move || {
        for state_path in paths {
            append_chromium_live_stats(&state_path, &stats, mode).map_err(|error| {
                format!(
                    "could not write Chromium stress live telemetry {}: {error}",
                    state_path.display()
                )
            })?;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|error| format!("Chromium live telemetry writer task failed: {error}"))?
}

fn is_pool_closed(error: &BrowserError) -> bool {
    matches!(error, BrowserError::PoolClosed)
}

fn cpu_sample(
    stats: &shadowdriver::ChromiumStats,
    previous: &mut FxHashMap<u64, f64>,
    elapsed: Duration,
) -> (f64, f64, f64) {
    let mut total = 0.0;
    let mut delta = 0.0;
    for process in &stats.processes {
        let Some(current) = process.cpu_time_seconds else {
            continue;
        };
        total += current;
        if let Some(old) = previous.insert(process.pid, current)
            && current >= old
        {
            delta += current - old;
        }
    }
    let percent = if elapsed.as_secs_f64().is_normal() {
        delta / elapsed.as_secs_f64() * 100.0
    } else {
        0.0
    };
    (total, delta, percent)
}

fn append_chromium_stats(
    state_path: &Path,
    stats: &shadowdriver::ChromiumStats,
    cpu_time_seconds: f64,
    cpu_delta_seconds: f64,
    cpu_percent: f64,
    mode: TelemetryMode,
) -> std::io::Result<()> {
    let directory = state_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(directory)?;
    let path = directory.join("chromium.log");
    let new_file = !path.exists();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    if new_file {
        writeln!(
            file,
            "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\tactive_tabs_high_water\tcdp_live_connections\tcdp_live_connections_high_water\tcdp_tab_connections_created\tcdp_commands\tcdp_pending\tcdp_pending_high_water\tcdp_pending_lock_contentions\tcdp_pending_lock_wait_ns\tcdp_pending_lock_max_wait_ns\tcdp_handler_lock_contentions\tcdp_handler_lock_wait_ns\tcdp_handler_lock_max_wait_ns\tcdp_bytes_sent\tcdp_bytes_received\tcdp_largest_received_message_bytes\tcdp_write_queue_depth\tcdp_write_queue_high_water\tcdp_response_body_commands\tcdp_response_body_bytes\tcdp_response_body_in_flight\tcdp_response_body_in_flight_high_water\tcdp_json_parse_ns\tcdp_json_parse_max_ns\tcdp_command_timeouts\tcdp_dropped_responses\tcdp_dropped_events\tcdp_late_responses\tprocesses\topen_fds\tprocess_memory_reports\tprocess_memory_bytes\tprocess_rss_reports\tprocess_rss_bytes\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\tnodes\tjs_event_listeners\tcpu_time_seconds\tcpu_delta_seconds\tcpu_percent\tprocess_type\tpid\tprocess_cpu_time_seconds\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes"
        )?;
    }
    std::fs::write(
        directory.join("chromium-telemetry.meta"),
        format!("mode={}\n", mode.as_str()),
    )?;

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let sum = |value: fn(&shadowdriver::ChromiumTabStats) -> Option<u64>| {
        stats.tabs.iter().filter_map(value).sum::<u64>()
    };
    let process_memory_reports = stats
        .processes
        .iter()
        .filter(|process| process.memory_bytes.is_some())
        .count();
    let process_memory_bytes: u64 = stats
        .processes
        .iter()
        .filter_map(|process| process.memory_bytes)
        .sum();
    let process_rss_reports = stats
        .processes
        .iter()
        .filter(|process| process.rss_bytes.is_some())
        .count();
    let process_rss_bytes: u64 = stats
        .processes
        .iter()
        .filter_map(|process| process.rss_bytes)
        .sum();
    let mut snapshot = vec![
        timestamp_ms.to_string(),
        "snapshot".into(),
        stats.target_count.to_string(),
        stats.page_target_count.to_string(),
        stats.worker_target_count.to_string(),
        stats.active_tab_count.to_string(),
        stats.active_tab_high_water.to_string(),
        stats.cdp.live_connections.to_string(),
        stats.cdp.live_connections_high_water.to_string(),
        stats.cdp.tab_connections_created.to_string(),
        stats.cdp.commands_started.to_string(),
        stats.cdp.pending_commands.to_string(),
        stats.cdp.pending_commands_high_water.to_string(),
        stats.cdp.pending_lock_contentions.to_string(),
        stats.cdp.pending_lock_wait_ns.to_string(),
        stats.cdp.pending_lock_max_wait_ns.to_string(),
        stats.cdp.handler_lock_contentions.to_string(),
        stats.cdp.handler_lock_wait_ns.to_string(),
        stats.cdp.handler_lock_max_wait_ns.to_string(),
        stats.cdp.bytes_sent.to_string(),
        stats.cdp.bytes_received.to_string(),
        stats.cdp.largest_received_message_bytes.to_string(),
        stats.cdp.write_queue_depth.to_string(),
        stats.cdp.write_queue_high_water.to_string(),
        stats.cdp.response_body_commands.to_string(),
        stats.cdp.response_body_bytes.to_string(),
        stats.cdp.response_body_in_flight.to_string(),
        stats.cdp.response_body_in_flight_high_water.to_string(),
        stats.cdp.json_parse_ns.to_string(),
        stats.cdp.json_parse_max_ns.to_string(),
        stats.cdp.commands_timed_out.to_string(),
        stats.cdp.dropped_responses.to_string(),
        stats.cdp.dropped_events.to_string(),
        stats.cdp.late_responses.to_string(),
        stats.processes.len().to_string(),
        stats
            .open_fd_count
            .map(|value| value.to_string())
            .unwrap_or_default(),
        process_memory_reports.to_string(),
        process_memory_bytes.to_string(),
        process_rss_reports.to_string(),
        process_rss_bytes.to_string(),
        sum(|tab| tab.heap_used_bytes).to_string(),
        sum(|tab| tab.heap_total_bytes).to_string(),
        sum(|tab| tab.documents).to_string(),
        sum(|tab| tab.nodes).to_string(),
        sum(|tab| tab.js_event_listeners).to_string(),
        cpu_time_seconds.to_string(),
        cpu_delta_seconds.to_string(),
        cpu_percent.to_string(),
    ];
    snapshot.extend(std::iter::repeat_n(String::new(), 8));
    write_row(&mut file, &snapshot)?;
    for process in &stats.processes {
        let mut row = vec![timestamp_ms.to_string(), "process".into()];
        // `process_type` starts at column 48. Keep every non-snapshot row
        // aligned to the snapshot/header schema so TSV consumers can parse a
        // complete sample group without special-casing short rows.
        row.extend(std::iter::repeat_n(String::new(), 46));
        row.push(clean_field(&process.process_type));
        row.push(process.pid.to_string());
        row.push(
            process
                .cpu_time_seconds
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        row.push(
            process
                .rss_bytes
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        row.extend(std::iter::repeat_n(String::new(), 4));
        write_row(&mut file, &row)?;
    }
    for tab in &stats.tabs {
        let mut row = vec![timestamp_ms.to_string(), "tab".into()];
        // Tab fields begin at column 52 after the process-only columns.
        row.extend(std::iter::repeat_n(String::new(), 50));
        row.push(clean_field(&tab.target_id));
        row.push(clean_field(&tab.url));
        row.push(
            tab.heap_used_bytes
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        row.push(
            tab.heap_total_bytes
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        write_row(&mut file, &row)?;
    }
    file.flush()
}

fn append_chromium_live_stats(
    state_path: &Path,
    stats: &shadowdriver::ChromiumLiveStats,
    mode: TelemetryMode,
) -> std::io::Result<()> {
    let directory = state_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(directory)?;
    let path = directory.join("chromium-live.tsv");
    let new_file = !path.exists();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    if new_file {
        writeln!(
            file,
            "timestamp_ms\tactive_tabs\tactive_tabs_high_water\ttab_startup_concurrency\ttab_startups_started\ttab_startups_completed\ttab_startups_failed\ttab_startups_in_flight\ttab_startup_queue_wait_ns\ttab_target_create_ns\ttab_websocket_connect_ns\ttab_target_attach_ns\ttab_target_preparation_ns\tcdp_live_connections\tcdp_tab_connections_created\tcdp_pending\tcdp_pending_high_water\tchromium_processes\tchromium_process_cpu_seconds\tchromium_process_rss_bytes"
        )?;
    }
    std::fs::write(
        directory.join("chromium-telemetry.meta"),
        format!("mode={}\n", mode.as_str()),
    )?;
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    writeln!(
        file,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        timestamp_ms,
        stats.active_tab_count,
        stats.active_tab_high_water,
        stats.tab_startup.concurrency_limit,
        stats.tab_startup.started,
        stats.tab_startup.completed,
        stats.tab_startup.failed,
        stats.tab_startup.in_flight,
        stats.tab_startup.queue_wait_ns,
        stats.tab_startup.target_create_ns,
        stats.tab_startup.websocket_connect_ns,
        stats.tab_startup.target_attach_ns,
        stats.tab_startup.target_preparation_ns,
        stats.cdp.live_connections,
        stats.cdp.tab_connections_created,
        stats.cdp.pending_commands,
        stats.cdp.pending_commands_high_water,
        stats.browser_process_count,
        stats
            .browser_process_cpu_seconds
            .map(|value| value.to_string())
            .unwrap_or_default(),
        stats
            .browser_process_rss_bytes
            .map(|value| value.to_string())
            .unwrap_or_default(),
    )?;
    file.flush()
}

fn write_row(file: &mut std::fs::File, fields: &[String]) -> std::io::Result<()> {
    writeln!(file, "{}", fields.join("\t"))
}

fn clean_field(value: &str) -> String {
    value.replace(['\t', '\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct LiveEnv {
        old: Option<std::ffi::OsString>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl LiveEnv {
        fn set(value: Option<&str>) -> Self {
            let lock = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
            let old = std::env::var_os(STRESS_LIVE_TELEMETRY_ENV);
            unsafe {
                match value {
                    Some(value) => std::env::set_var(STRESS_LIVE_TELEMETRY_ENV, value),
                    None => std::env::remove_var(STRESS_LIVE_TELEMETRY_ENV),
                }
            }
            Self { old, _lock: lock }
        }
    }

    impl Drop for LiveEnv {
        fn drop(&mut self) {
            unsafe {
                match &self.old {
                    Some(value) => std::env::set_var(STRESS_LIVE_TELEMETRY_ENV, value),
                    None => std::env::remove_var(STRESS_LIVE_TELEMETRY_ENV),
                }
            }
        }
    }

    const EXPECTED_CHROMIUM_LOG_HEADER: &str = concat!(
        "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\t",
        "active_tabs_high_water\tcdp_live_connections\tcdp_live_connections_high_water\t",
        "cdp_tab_connections_created\tcdp_commands\tcdp_pending\tcdp_pending_high_water\t",
        "cdp_pending_lock_contentions\tcdp_pending_lock_wait_ns\tcdp_pending_lock_max_wait_ns\t",
        "cdp_handler_lock_contentions\tcdp_handler_lock_wait_ns\tcdp_handler_lock_max_wait_ns\t",
        "cdp_bytes_sent\tcdp_bytes_received\tcdp_largest_received_message_bytes\tcdp_write_queue_depth\t",
        "cdp_write_queue_high_water\tcdp_response_body_commands\tcdp_response_body_bytes\t",
        "cdp_response_body_in_flight\tcdp_response_body_in_flight_high_water\tcdp_json_parse_ns\t",
        "cdp_json_parse_max_ns\tcdp_command_timeouts\tcdp_dropped_responses\tcdp_dropped_events\t",
        "cdp_late_responses\tprocesses\topen_fds\tprocess_memory_reports\tprocess_memory_bytes\t",
        "process_rss_reports\tprocess_rss_bytes\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\t",
        "nodes\tjs_event_listeners\tcpu_time_seconds\tcpu_delta_seconds\tcpu_percent\tprocess_type\t",
        "pid\tprocess_cpu_time_seconds\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes"
    );

    const EXPECTED_CHROMIUM_LIVE_HEADER: &str = concat!(
        "timestamp_ms\tactive_tabs\tactive_tabs_high_water\ttab_startup_concurrency\ttab_startups_started\t",
        "tab_startups_completed\ttab_startups_failed\ttab_startups_in_flight\ttab_startup_queue_wait_ns\t",
        "tab_target_create_ns\ttab_websocket_connect_ns\ttab_target_attach_ns\ttab_target_preparation_ns\t",
        "cdp_live_connections\tcdp_tab_connections_created\tcdp_pending\tcdp_pending_high_water\t",
        "chromium_processes\tchromium_process_cpu_seconds\tchromium_process_rss_bytes"
    );

    fn empty_live_stats() -> shadowdriver::ChromiumLiveStats {
        shadowdriver::ChromiumLiveStats {
            active_tab_count: 0,
            active_tab_high_water: 0,
            tab_startup: shadowdriver::ChromiumTabStartupStats::default(),
            cdp: shadowdriver::CdpStats::default(),
            browser_pid: None,
            browser_cpu_seconds: None,
            browser_rss_bytes: None,
            browser_process_count: 0,
            browser_process_cpu_seconds: None,
            browser_process_rss_bytes: None,
        }
    }

    fn cpu_stats(cpu: f64, pid: u64) -> shadowdriver::ChromiumStats {
        shadowdriver::ChromiumStats {
            target_count: 0,
            page_target_count: 0,
            worker_target_count: 0,
            active_tab_count: 0,
            active_tab_high_water: 0,
            tab_startup: shadowdriver::ChromiumTabStartupStats::default(),
            cdp: shadowdriver::CdpStats::default(),
            open_fd_count: None,
            processes: vec![shadowdriver::ChromiumProcessStats {
                process_type: "browser".into(),
                pid,
                cpu_time_seconds: Some(cpu),
                memory_bytes: None,
                rss_bytes: None,
            }],
            tabs: Vec::new(),
        }
    }

    fn rich_stats() -> shadowdriver::ChromiumStats {
        shadowdriver::ChromiumStats {
            target_count: 3,
            page_target_count: 2,
            worker_target_count: 1,
            active_tab_count: 5,
            active_tab_high_water: 7,
            tab_startup: shadowdriver::ChromiumTabStartupStats::default(),
            cdp: shadowdriver::CdpStats {
                live_connections: 11,
                live_connections_high_water: 13,
                tab_connections_created: 17,
                commands_started: 19,
                commands_timed_out: 23,
                pending_commands: 29,
                pending_commands_high_water: 31,
                pending_lock_contentions: 37,
                pending_lock_wait_ns: 41,
                pending_lock_max_wait_ns: 43,
                handler_lock_contentions: 47,
                handler_lock_wait_ns: 53,
                handler_lock_max_wait_ns: 59,
                bytes_sent: 61,
                bytes_received: 67,
                largest_received_message_bytes: 71,
                write_queue_depth: 73,
                write_queue_high_water: 79,
                response_body_commands: 83,
                response_body_bytes: 89,
                response_body_in_flight: 97,
                response_body_in_flight_high_water: 101,
                json_parse_ns: 103,
                json_parse_max_ns: 107,
                dropped_responses: 109,
                dropped_events: 113,
                late_responses: 127,
                ..Default::default()
            },
            open_fd_count: Some(131),
            processes: vec![
                shadowdriver::ChromiumProcessStats {
                    process_type: "browser".into(),
                    pid: 7,
                    cpu_time_seconds: Some(10.5),
                    memory_bytes: Some(1024),
                    rss_bytes: Some(2048),
                },
                shadowdriver::ChromiumProcessStats {
                    process_type: "renderer".into(),
                    pid: 8,
                    cpu_time_seconds: None,
                    memory_bytes: None,
                    rss_bytes: None,
                },
            ],
            tabs: vec![shadowdriver::ChromiumTabStats {
                target_id: "tab-1".into(),
                url: "https://example.com/".into(),
                heap_used_bytes: Some(4096),
                heap_total_bytes: Some(8192),
                documents: Some(3),
                nodes: Some(5),
                js_event_listeners: Some(6),
            }],
        }
    }

    fn rich_live_stats() -> shadowdriver::ChromiumLiveStats {
        shadowdriver::ChromiumLiveStats {
            active_tab_count: 5,
            active_tab_high_water: 7,
            tab_startup: shadowdriver::ChromiumTabStartupStats {
                concurrency_limit: 4,
                started: 5,
                completed: 6,
                failed: 7,
                in_flight: 8,
                queue_wait_ns: 9,
                target_create_ns: 10,
                websocket_connect_ns: 11,
                target_attach_ns: 12,
                target_preparation_ns: 13,
                ..Default::default()
            },
            cdp: shadowdriver::CdpStats {
                live_connections: 11,
                tab_connections_created: 17,
                pending_commands: 29,
                pending_commands_high_water: 31,
                ..Default::default()
            },
            browser_pid: None,
            browser_cpu_seconds: None,
            browser_rss_bytes: None,
            browser_process_count: 2,
            browser_process_cpu_seconds: Some(10.5),
            browser_process_rss_bytes: Some(2048),
        }
    }

    struct FakePool {
        stats: Option<shadowdriver::ChromiumStats>,
        live: shadowdriver::ChromiumLiveStats,
        error: Option<BrowserError>,
        gate: Mutex<Option<async_channel::Receiver<()>>>,
        stats_calls: AtomicUsize,
        live_calls: AtomicUsize,
    }

    impl FakePool {
        fn new(
            stats: Option<shadowdriver::ChromiumStats>,
            live: shadowdriver::ChromiumLiveStats,
            error: Option<BrowserError>,
            gate: Option<async_channel::Receiver<()>>,
        ) -> Arc<Self> {
            Arc::new(Self {
                stats,
                live,
                error,
                gate: Mutex::new(gate),
                stats_calls: AtomicUsize::new(0),
                live_calls: AtomicUsize::new(0),
            })
        }

        fn with_stats(stats: shadowdriver::ChromiumStats) -> Arc<Self> {
            Self::new(Some(stats), empty_live_stats(), None, None)
        }

        fn with_error(error: BrowserError) -> Arc<Self> {
            Self::new(None, empty_live_stats(), Some(error), None)
        }
    }

    impl ChromiumStatsSource for FakePool {
        fn chromium_stats<'a>(
            &'a self,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<Option<shadowdriver::ChromiumStats>, BrowserError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async move {
                self.stats_calls.fetch_add(1, Ordering::SeqCst);
                let gate = self.gate.lock().unwrap().take();
                if let Some(gate) = gate {
                    let _ = gate.recv().await;
                }
                match &self.error {
                    Some(error) => Err(error.clone()),
                    None => Ok(self.stats.clone()),
                }
            })
        }

        fn chromium_live_stats<'a>(
            &'a self,
        ) -> Pin<Box<dyn Future<Output = shadowdriver::ChromiumLiveStats> + Send + 'a>> {
            Box::pin(async move {
                self.live_calls.fetch_add(1, Ordering::SeqCst);
                self.live.clone()
            })
        }
    }

    fn destination(root: &Path, index: usize) -> TelemetryDestination {
        TelemetryDestination {
            site_index: index,
            state_path: root.join(format!("site{index}")).join("_grab").join("state.db"),
        }
    }

    fn read_tsv(path: &Path) -> (String, Vec<Vec<String>>) {
        let text = std::fs::read_to_string(path).unwrap();
        let mut lines = text.lines();
        let header = lines.next().unwrap_or_default().to_string();
        let rows = lines
            .map(|line| line.split('\t').map(str::to_string).collect())
            .collect();
        (header, rows)
    }

    async fn wait_for(mut check: impl FnMut() -> bool) {
        let start = Instant::now();
        loop {
            if check() {
                return;
            }
            if start.elapsed() > Duration::from_secs(10) {
                panic!("timed out waiting for condition");
            }
            runtime::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn row_types(rows: &[Vec<String>]) -> Vec<&str> {
        rows.iter().map(|row| row[1].as_str()).collect()
    }

    #[test]
    fn test_cpu_sample_ignores_first_sample_and_pid_reset() {
        let mut previous = FxHashMap::default();
        assert_eq!(
            cpu_sample(&cpu_stats(10.0, 1), &mut previous, Duration::from_secs(5)),
            (10.0, 0.0, 0.0)
        );
        assert_eq!(
            cpu_sample(&cpu_stats(11.0, 1), &mut previous, Duration::from_secs(5)),
            (11.0, 1.0, 20.0)
        );
        assert_eq!(
            cpu_sample(&cpu_stats(0.5, 1), &mut previous, Duration::from_secs(5)).1,
            0.0
        );
    }

    #[test]
    fn test_cpu_sample_treats_a_non_normal_elapsed_as_zero_percent() {
        let mut previous = FxHashMap::default();
        let elapsed = Duration::ZERO;
        cpu_sample(&cpu_stats(10.0, 1), &mut previous, elapsed);
        assert_eq!(
            cpu_sample(&cpu_stats(11.0, 1), &mut previous, elapsed),
            (11.0, 1.0, 0.0)
        );
    }

    #[test]
    fn test_cpu_sample_skips_processes_without_a_cpu_time() {
        let mut previous = FxHashMap::default();
        let stats = shadowdriver::ChromiumStats {
            target_count: 0,
            page_target_count: 0,
            worker_target_count: 0,
            active_tab_count: 0,
            active_tab_high_water: 0,
            tab_startup: shadowdriver::ChromiumTabStartupStats::default(),
            cdp: shadowdriver::CdpStats::default(),
            open_fd_count: None,
            processes: vec![
                shadowdriver::ChromiumProcessStats {
                    process_type: "browser".into(),
                    pid: 1,
                    cpu_time_seconds: Some(4.0),
                    memory_bytes: None,
                    rss_bytes: None,
                },
                shadowdriver::ChromiumProcessStats {
                    process_type: "gpu".into(),
                    pid: 2,
                    cpu_time_seconds: None,
                    memory_bytes: None,
                    rss_bytes: None,
                },
            ],
            tabs: Vec::new(),
        };
        assert_eq!(
            cpu_sample(&stats, &mut previous, Duration::from_secs(2)),
            (4.0, 0.0, 0.0)
        );
        assert_eq!(previous.get(&1), Some(&4.0));
        assert_eq!(previous.len(), 1);
    }

    #[test]
    fn test_chromium_log_columns_by_index() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-columns-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let destination = destination(&root, 0);
            let pool = FakePool::with_stats(rich_stats());
            let telemetry = start_with_source(pool.clone(), vec![destination.clone()]);
            let log = destination.state_path.parent().unwrap().join("chromium.log");
            wait_for(|| {
                std::fs::read_to_string(&log)
                    .map(|text| text.lines().count() >= 5)
                    .unwrap_or(false)
            })
            .await;
            telemetry.complete_site(0).await.unwrap();
            telemetry.shutdown().await.unwrap();
            let (header, rows) = read_tsv(&log);
            assert_eq!(header, EXPECTED_CHROMIUM_LOG_HEADER);
            assert_eq!(header.split('\t').count(), 56);
            assert!(rows.iter().all(|row| row.len() == 56));
            assert_eq!(rows.len(), 8);
            assert_eq!(row_types(&rows[..4]), ["snapshot", "process", "process", "tab"]);
            assert!(rows[0][0].chars().all(|ch| ch.is_ascii_digit()));
            assert!(rows[..4].iter().all(|row| row[0] == rows[0][0]));
            let snapshot = &rows[0];
            let expected: &[(usize, &str)] = &[
                (1, "snapshot"),
                (2, "3"),
                (3, "2"),
                (4, "1"),
                (5, "5"),
                (6, "7"),
                (7, "11"),
                (8, "13"),
                (9, "17"),
                (10, "19"),
                (11, "29"),
                (12, "31"),
                (13, "37"),
                (14, "41"),
                (15, "43"),
                (16, "47"),
                (17, "53"),
                (18, "59"),
                (19, "61"),
                (20, "67"),
                (21, "71"),
                (22, "73"),
                (23, "79"),
                (24, "83"),
                (25, "89"),
                (26, "97"),
                (27, "101"),
                (28, "103"),
                (29, "107"),
                (30, "23"),
                (31, "109"),
                (32, "113"),
                (33, "127"),
                (34, "2"),
                (35, "131"),
                (36, "1"),
                (37, "1024"),
                (38, "1"),
                (39, "2048"),
                (40, "4096"),
                (41, "8192"),
                (42, "3"),
                (43, "5"),
                (44, "6"),
                (45, "10.5"),
                (46, "0"),
                (47, "0"),
            ];
            for (index, value) in expected {
                assert_eq!(snapshot[*index], *value, "column {index}");
            }
            assert_eq!(snapshot[48..], vec!["".to_string(); 8]);
            let browser = &rows[1];
            assert_eq!(browser[..2], [snapshot[0].clone(), "process".to_string()]);
            assert_eq!(browser[2..48], vec!["".to_string(); 46]);
            assert_eq!(
                browser[48..52],
                ["browser", "7", "10.5", "2048"]
                    .map(str::to_string)
            );
            assert_eq!(browser[52..], vec!["".to_string(); 4]);
            let renderer = &rows[2];
            assert_eq!(renderer[2..48], vec!["".to_string(); 46]);
            assert_eq!(
                renderer[48..52],
                ["renderer", "8", "", ""].map(str::to_string)
            );
            assert_eq!(renderer[52..], vec!["".to_string(); 4]);
            let tab = &rows[3];
            assert_eq!(tab[2..52], vec!["".to_string(); 50]);
            assert_eq!(
                tab[52..],
                ["tab-1", "https://example.com/", "4096", "8192"].map(str::to_string)
            );
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_chromium_log_is_appended_with_the_header_written_once() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-append-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let first = destination(&root, 0);
            let second = destination(&root, 1);
            let telemetry = start_with_source(FakePool::with_stats(rich_stats()), vec![first.clone(), second.clone()]);
            let second_log = second.state_path.parent().unwrap().join("chromium.log");
            wait_for(|| {
                std::fs::read_to_string(&second_log)
                    .map(|text| text.lines().count() >= 5)
                    .unwrap_or(false)
            })
            .await;
            telemetry.complete_site(0).await.unwrap();
            telemetry.complete_site(1).await.unwrap();
            telemetry.shutdown().await.unwrap();
            let path = second.state_path.parent().unwrap().join("chromium.log");
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(text.matches(EXPECTED_CHROMIUM_LOG_HEADER).count(), 1);
            assert!(text.ends_with('\n'));
            let (header, rows) = read_tsv(&path);
            assert_eq!(header, EXPECTED_CHROMIUM_LOG_HEADER);
            let mut expected_types = Vec::new();
            for _ in 0..3 {
                expected_types.extend(["snapshot", "process", "process", "tab"]);
            }
            assert_eq!(row_types(&rows), expected_types);
            let first_path = first.state_path.parent().unwrap().join("chromium.log");
            let (_, first_rows) = read_tsv(&first_path);
            assert_eq!(first_rows.len(), 8);
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_tab_fields_cannot_break_the_column_count() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-tab-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let destination = destination(&root, 0);
            let stats = shadowdriver::ChromiumStats {
                target_count: 0,
                page_target_count: 0,
                worker_target_count: 0,
                active_tab_count: 1,
                active_tab_high_water: 1,
                tab_startup: shadowdriver::ChromiumTabStartupStats::default(),
                cdp: shadowdriver::CdpStats::default(),
                open_fd_count: None,
                processes: Vec::new(),
                tabs: vec![shadowdriver::ChromiumTabStats {
                    target_id: "tab\t1".into(),
                    url: "https://example.com/a\nb\rc".into(),
                    heap_used_bytes: None,
                    heap_total_bytes: None,
                    documents: None,
                    nodes: None,
                    js_event_listeners: None,
                }],
            };
            let telemetry = start_with_source(FakePool::with_stats(stats), vec![destination.clone()]);
            telemetry.complete_site(0).await.unwrap();
            telemetry.shutdown().await.unwrap();
            let (_, rows) = read_tsv(&destination.state_path.parent().unwrap().join("chromium.log"));
            let tab = rows.last().unwrap();
            assert_eq!(tab.len(), 56);
            assert_eq!(
                tab[52..],
                ["tab 1", "https://example.com/a b c", "", ""].map(str::to_string)
            );
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_chromium_live_columns_by_index() {
        let _env = LiveEnv::set(Some("1"));
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-live-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let destination = destination(&root, 0);
            let pool = FakePool::new(Some(rich_stats()), rich_live_stats(), None, None);
            let telemetry = start_with_source(pool, vec![destination.clone()]);
            let path = destination.state_path.parent().unwrap().join("chromium-live.tsv");
            wait_for(|| {
                std::fs::read_to_string(&path)
                    .map(|text| text.lines().count() >= 3)
                    .unwrap_or(false)
            })
            .await;
            telemetry.shutdown().await.unwrap();
            let (header, rows) = read_tsv(&path);
            assert_eq!(header, EXPECTED_CHROMIUM_LIVE_HEADER);
            assert_eq!(header.split('\t').count(), 20);
            assert!(rows.len() >= 2);
            assert!(rows.iter().all(|row| row.len() == 20));
            let expected: &[(usize, &str)] = &[
                (1, "5"),
                (2, "7"),
                (3, "4"),
                (4, "5"),
                (5, "6"),
                (6, "7"),
                (7, "8"),
                (8, "9"),
                (9, "10"),
                (10, "11"),
                (11, "12"),
                (12, "13"),
                (13, "11"),
                (14, "17"),
                (15, "29"),
                (16, "31"),
                (17, "2"),
                (18, "10.5"),
                (19, "2048"),
            ];
            for row in &rows {
                assert!(row[0].chars().all(|ch| ch.is_ascii_digit()));
                for (index, value) in expected {
                    assert_eq!(row[*index], *value, "column {index}");
                }
            }
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_stress_live_sampling_is_enabled_by_the_variable_being_set() {
        for value in ["1", ""] {
            let _env = LiveEnv::set(Some(value));
            async_io::block_on(async {
                let root = std::env::temp_dir().join(format!(
                    "grab-telemetry-live-enabled-{}-{}",
                    std::process::id(),
                    value.len()
                ));
                let _ = std::fs::remove_dir_all(&root);
                let destination = destination(&root, 0);
                let pool = FakePool::new(Some(rich_stats()), rich_live_stats(), None, None);
                let telemetry = start_with_source(pool, vec![destination.clone()]);
                let path = destination.state_path.parent().unwrap().join("chromium-live.tsv");
                wait_for(|| path.is_file()).await;
                telemetry.shutdown().await.unwrap();
                assert!(path.is_file());
                let _ = std::fs::remove_dir_all(&root);
            });
        }
    }

    #[test]
    fn test_live_sampling_is_off_without_the_variable() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-live-off-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let destination = destination(&root, 0);
            let pool = FakePool::new(Some(rich_stats()), rich_live_stats(), None, None);
            let telemetry = start_with_source(pool.clone(), vec![destination.clone()]);
            telemetry.complete_site(0).await.unwrap();
            telemetry.shutdown().await.unwrap();
            assert!(!destination.state_path.parent().unwrap().join("chromium-live.tsv").exists());
            assert_eq!(pool.live_calls.load(Ordering::SeqCst), 0);
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_mode_is_recorded_in_the_meta_file() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-mode-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let single = destination(&root, 0);
            let telemetry = start_with_source(FakePool::with_stats(rich_stats()), vec![single.clone()]);
            telemetry.complete_site(0).await.unwrap();
            telemetry.shutdown().await.unwrap();
            let meta = single.state_path.parent().unwrap().join("chromium-telemetry.meta");
            assert_eq!(std::fs::read_to_string(&meta).unwrap(), "mode=single-site-process\n");
            assert_eq!(TelemetryMode::SingleSiteProcess.as_str(), "single-site-process");
            assert_eq!(TelemetryMode::SharedProcess.as_str(), "shared-process");
            let first = destination(&root.join("shared"), 0);
            let second = destination(&root.join("shared"), 1);
            let pool = FakePool::new(Some(rich_stats()), rich_live_stats(), None, None);
            let shared = start_with_source(pool, vec![second.clone(), first.clone()]);
            shared.complete_site(0).await.unwrap();
            shared.complete_site(1).await.unwrap();
            shared.shutdown().await.unwrap();
            for destination in [&first, &second] {
                let meta = destination.state_path.parent().unwrap().join("chromium-telemetry.meta");
                assert_eq!(std::fs::read_to_string(&meta).unwrap(), "mode=shared-process\n");
            }
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_completion_is_an_ack_boundary_for_one_site_only() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-ack-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let first = destination(&root, 0);
            let second = destination(&root, 1);
            let pool = FakePool::with_stats(rich_stats());
            let telemetry = start_with_source(pool.clone(), vec![first.clone(), second.clone()]);
            let first_log = first.state_path.parent().unwrap().join("chromium.log");
            wait_for(|| {
                std::fs::read_to_string(&first_log)
                    .map(|text| text.lines().count() >= 5)
                    .unwrap_or(false)
            })
            .await;
            telemetry.complete_site(0).await.unwrap();
            assert_eq!(pool.stats_calls.load(Ordering::SeqCst), 2);
            let (_, after_first) = read_tsv(&first.state_path.parent().unwrap().join("chromium.log"));
            let (_, after_second) = read_tsv(&second.state_path.parent().unwrap().join("chromium.log"));
            let two_groups: Vec<&str> = ["snapshot", "process", "process", "tab"]
                .iter()
                .cycle()
                .take(8)
                .copied()
                .collect();
            assert_eq!(row_types(&after_first), two_groups);
            assert_eq!(row_types(&after_second), two_groups);
            telemetry.complete_site(1).await.unwrap();
            assert_eq!(pool.stats_calls.load(Ordering::SeqCst), 3);
            let (_, still_first) = read_tsv(&first.state_path.parent().unwrap().join("chromium.log"));
            let (_, still_second) = read_tsv(&second.state_path.parent().unwrap().join("chromium.log"));
            assert_eq!(still_first.len(), after_first.len());
            assert_eq!(still_second.len(), after_second.len() + 4);
            telemetry.shutdown().await.unwrap();
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_completions_queued_together_collapse_into_one_sample() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-collapse-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let first = destination(&root, 0);
            let second = destination(&root, 1);
            let pool = FakePool::with_stats(rich_stats());
            let telemetry = start_with_source(pool.clone(), vec![first.clone(), second.clone()]);
            let log = first.state_path.parent().unwrap().join("chromium.log");
            wait_for(|| {
                std::fs::read_to_string(&log)
                    .map(|text| text.lines().count() >= 5)
                    .unwrap_or(false)
            })
            .await;
            let before = pool.stats_calls.load(Ordering::SeqCst);
            let (first_result, second_result) = futures_lite::future::zip(
                telemetry.complete_site(0),
                telemetry.complete_site(1),
            )
            .await;
            first_result.unwrap();
            second_result.unwrap();
            assert_eq!(pool.stats_calls.load(Ordering::SeqCst), before + 1);
            telemetry.shutdown().await.unwrap();
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_pool_closed_is_swallowed() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-closed-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let destination = destination(&root, 0);
            let telemetry = start_with_source(FakePool::with_error(BrowserError::PoolClosed), vec![destination.clone()]);
            telemetry.complete_site(0).await.unwrap();
            telemetry.shutdown().await.unwrap();
            assert!(!destination.state_path.parent().unwrap().join("chromium.log").exists());
            assert!(is_pool_closed(&BrowserError::PoolClosed));
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_other_pool_failures_surface() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-failure-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let destination = destination(&root, 0);
            let pool = FakePool::with_error(BrowserError::Backend {
                backend: "test",
                message: "boom".into(),
            });
            let telemetry = start_with_source(pool.clone(), vec![destination]);
            wait_for(|| telemetry.tx.is_closed()).await;
            assert_eq!(pool.stats_calls.load(Ordering::SeqCst), 1);
            let error = telemetry.complete_site(0).await.unwrap_err();
            assert_eq!(error, "Chromium telemetry owner is unavailable");
            let error = telemetry.shutdown().await.unwrap_err();
            assert!(
                error.starts_with("could not collect Chromium resource snapshot:"),
                "{error}"
            );
            assert!(error.ends_with("boom"), "{error}");
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_a_completion_queued_while_the_owner_stops_is_refused() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-queued-stop-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let destination = destination(&root, 0);
            let (gate_tx, gate_rx) = async_channel::bounded(1);
            let pool = FakePool::new(
                None,
                empty_live_stats(),
                Some(BrowserError::Backend {
                    backend: "test",
                    message: "boom".into(),
                }),
                Some(gate_rx),
            );
            let telemetry = start_with_source(pool.clone(), vec![destination]);
            wait_for(|| pool.stats_calls.load(Ordering::SeqCst) == 1).await;
            let completion = telemetry.complete_site(0);
            let release = async {
                let _ = gate_tx.send(()).await;
            };
            let (result, ()) = futures_lite::future::zip(completion, release).await;
            assert_eq!(
                result.unwrap_err(),
                "Chromium telemetry owner stopped before site completion"
            );
            let _ = telemetry.shutdown().await;
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn test_a_completion_after_the_owner_stopped_is_refused() {
        let _env = LiveEnv::set(None);
        async_io::block_on(async {
            let root = std::env::temp_dir().join(format!("grab-telemetry-stopped-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let destination = destination(&root, 0);
            let telemetry = start_with_source(FakePool::with_stats(rich_stats()), vec![destination.clone()]);
            let log = destination.state_path.parent().unwrap().join("chromium.log");
            wait_for(|| {
                std::fs::read_to_string(&log)
                    .map(|text| text.lines().count() >= 5)
                    .unwrap_or(false)
            })
            .await;
            telemetry.shutdown().await.unwrap();
            let error = telemetry.complete_site(0).await.unwrap_err();
            assert_eq!(error, "Chromium telemetry owner is unavailable");
            let _ = std::fs::remove_dir_all(&root);
        });
    }
}
