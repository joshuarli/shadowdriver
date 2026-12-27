//! Operator control channel for `--control PATH`.

use std::fs::{File, metadata};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::events::EventWriter;
use crate::runtime;

const POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub struct ControlError {
    pub message: String,
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ControlError {}

pub struct ControlReader {
    path: PathBuf,
    is_fifo: bool,
    sender: async_channel::Sender<String>,
    receiver: async_channel::Receiver<String>,
    stop: Arc<AtomicBool>,
}

impl ControlReader {
    pub fn new(path: &Path) -> Result<Self, ControlError> {
        let meta = metadata(path).map_err(|error| ControlError {
            message: format!(
                "control channel {} is not readable: {error}",
                path.display()
            ),
        })?;
        let is_fifo = meta.file_type().is_fifo();
        let (sender, receiver) = async_channel::unbounded();
        Ok(Self {
            path: path.to_path_buf(),
            is_fifo,
            sender,
            receiver,
            stop: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn is_fifo(&self) -> bool {
        self.is_fifo
    }

    pub fn start(&mut self) {
        let path = self.path.clone();
        let sender = self.sender.clone();
        let stop = Arc::clone(&self.stop);
        let _ = thread::Builder::new()
            .name("grab-control".into())
            .spawn(move || read_loop(&path, &sender, &stop));
    }

    pub async fn next_command(&self) -> Option<String> {
        self.receiver.recv().await.ok()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.receiver.close();
    }
}

impl Drop for ControlReader {
    fn drop(&mut self) {
        self.stop();
    }
}

fn read_loop(path: &Path, sender: &async_channel::Sender<String>, stop: &AtomicBool) {
    let Ok(file) = File::open(path) else {
        return;
    };
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut buffer = String::new();
    while !stop.load(Ordering::Acquire) {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => {
                let mut waited = Duration::ZERO;
                while waited < POLL_INTERVAL {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(10));
                    waited += Duration::from_millis(10);
                }
            }
            Ok(_) => {
                buffer.push_str(&line);
                if !buffer.ends_with('\n') {
                    continue;
                }
                let command = buffer.trim().to_string();
                buffer.clear();
                if !command.is_empty() && sender.send_blocking(command).is_err() {
                    return;
                }
            }
            Err(_) => return,
        }
    }
}

pub(crate) async fn dispatch_control(
    reader: Arc<ControlReader>,
    budget: Arc<crate::cloner::RuntimeBudget>,
    gates: Vec<Option<Arc<InteractionGate>>>,
) {
    while let Some(command) = reader.next_command().await {
        match command.as_str() {
            "resume" => {
                let mut resumed = false;
                for gate in &gates {
                    if let Some(gate) = gate
                        && gate.resume()
                    {
                        resumed = true;
                    }
                }
                if !resumed {
                    tracing::info!("control: resume ignored; no crawl is paused");
                }
            }
            "cancel" => {
                tracing::info!("control: cancel requested");
                budget.operator_cancel();
            }
            other => {
                tracing::warn!("control: unknown command '{}'; ignoring", other);
            }
        }
    }
}

pub struct InteractionGate {
    events: Arc<EventWriter>,
    paused: AtomicBool,
    changed: runtime::sync::Notify,
}

impl InteractionGate {
    pub fn new(events: Arc<EventWriter>) -> Self {
        Self {
            events,
            paused: AtomicBool::new(false),
            changed: runtime::sync::Notify::new(),
        }
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn request(&self, reason: &str, url: &str) {
        if self.paused.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.events.needs_interaction(reason, url);
    }

    async fn wait_while_paused(&self) {
        loop {
            if !self.paused.load(Ordering::Acquire) {
                return;
            }
            let listener = self.changed.notified();
            if !self.paused.load(Ordering::Acquire) {
                return;
            }
            listener.await;
        }
    }

    pub async fn wait_if_paused(&self) {
        self.wait_while_paused().await;
    }

    pub async fn wait_for_resume(&self) {
        self.wait_while_paused().await;
    }

    pub fn resume(&self) -> bool {
        if !self.paused.swap(false, Ordering::AcqRel) {
            return false;
        }
        self.changed.notify_waiters();
        let _ = self.events.resumed();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn control_reader_reads_appended_commands_without_blocking() {
        let path = std::env::temp_dir().join(format!(
            "grab-control-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::write(&path, "").unwrap();
        let mut reader = ControlReader::new(&path).unwrap();
        reader.start();
        {
            let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            file.write_all(b"resume\n").unwrap();
        }
        let first = async_io::block_on(async {
            futures_lite::future::race(
                async { reader.next_command().await },
                async {
                    crate::runtime::time::sleep(Duration::from_secs(3)).await;
                    None
                },
            )
            .await
        });
        assert_eq!(first.as_deref(), Some("resume"));
        {
            let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            file.write_all(b"cancel\n").unwrap();
        }
        let second = async_io::block_on(async {
            futures_lite::future::race(
                async { reader.next_command().await },
                async {
                    crate::runtime::time::sleep(Duration::from_secs(3)).await;
                    None
                },
            )
            .await
        });
        assert_eq!(second.as_deref(), Some("cancel"));
        reader.stop();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn interaction_gate_announces_once_then_resumes() {
        let path = std::env::temp_dir().join(format!(
            "grab-gate-{}-{}.jsonl",
            std::process::id(),
            fastrand::u64(..)
        ));
        let writer = Arc::new(EventWriter::open(&path).unwrap());
        let gate = InteractionGate::new(writer);
        gate.request("challenge", "https://example.com/a");
        assert!(gate.paused());
        gate.request("challenge", "https://example.com/b");
        assert!(gate.resume());
        assert!(!gate.paused());
        assert!(!gate.resume());
        async_io::block_on(gate.wait_if_paused());
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            vec![
                "{\"type\":\"needs_interaction\",\"reason\":\"challenge\",\"url\":\"https://example.com/a\"}",
                "{\"type\":\"resumed\"}",
            ]
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn test_control_dispatch_warns_and_ignores_unknown_commands() {
        let path = std::env::temp_dir().join(format!(
            "grab-dispatch-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::write(&path, "dance\ncancel\n").unwrap();
        let mut reader = ControlReader::new(&path).unwrap();
        reader.start();
        let reader = Arc::new(reader);
        let budget = Arc::new(crate::cloner::RuntimeBudget::new());
        let capture = crate::runtime::capture::capture();
        let task = capture.with_events(|| {
            crate::runtime::spawn(dispatch_control(
                Arc::clone(&reader),
                Arc::clone(&budget),
                vec![None],
            ))
        });
        async_io::block_on(crate::runtime::time::timeout(Duration::from_secs(5), async {
            while !budget.is_cancelled() {
                crate::runtime::time::sleep(Duration::from_millis(5)).await;
            }
        }))
        .expect("the cancel command must stop the budget");
        reader.stop();
        async_io::block_on(crate::runtime::time::timeout(
            Duration::from_secs(5),
            task,
        ))
        .expect("control dispatch task must exit after reader stop")
        .expect("control dispatch task must not panic");
        let _ = std::fs::remove_file(&path);

        assert!(
            capture
                .messages()
                .iter()
                .any(|message| message.contains("unknown command 'dance'")),
            "missing warning in {:?}",
            capture.messages()
        );
        assert_eq!(budget.termination_reason(), Some("cancelled"));
    }
}
