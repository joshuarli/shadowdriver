//! Process-owned Chromium resource telemetry.
//!
//! A batch owns one browser process, so Chromium telemetry is intentionally
//! coordinated here rather than emitted from individual `Cloner`s. One task
//! samples the pool, serializes every file write outside the async executor,
//! and removes a site only after its final sample is durably appended.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustc_hash::FxHashMap;
use shadowdriver::{BrowserError, Pool};

use crate::config::CHROMIUM_STATS_INTERVAL;
use crate::runtime;
use crate::runtime::sync::oneshot;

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
        let mode = if destinations.len() > 1 {
            TelemetryMode::SharedProcess
        } else {
            TelemetryMode::SingleSiteProcess
        };
        let (tx, rx) = async_channel::unbounded();
        let join = runtime::spawn(run(pool, destinations, mode, rx));
        Arc::new(Self {
            tx,
            join: Mutex::new(Some(join)),
        })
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

async fn run(
    pool: Arc<Pool>,
    destinations: Vec<TelemetryDestination>,
    mode: TelemetryMode,
    rx: async_channel::Receiver<TelemetryMessage>,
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
    pool: &Arc<Pool>,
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
        Err(BrowserError::PoolClosed) => return Ok(()),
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
    pool: &Arc<Pool>,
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

    #[test]
    fn cpu_sample_ignores_first_sample_and_pid_reset() {
        let stats = |cpu: f64, pid: u64| shadowdriver::ChromiumStats {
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
        };
        let mut previous = FxHashMap::default();
        assert_eq!(
            cpu_sample(&stats(10.0, 1), &mut previous, Duration::from_secs(5)),
            (10.0, 0.0, 0.0)
        );
        assert_eq!(
            cpu_sample(&stats(11.0, 1), &mut previous, Duration::from_secs(5)),
            (11.0, 1.0, 20.0)
        );
        assert_eq!(
            cpu_sample(&stats(0.5, 1), &mut previous, Duration::from_secs(5)).1,
            0.0
        );
    }
}
