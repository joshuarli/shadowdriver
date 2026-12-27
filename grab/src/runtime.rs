use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

/// Spawn on grab's shared executor while preserving the tracing dispatch that
/// was active at the call site. Each crawler is polled under a site-specific
/// dispatch, so every nested page, asset, retry, and checkpoint task keeps
/// writing to that site's log.
pub fn spawn<F>(future: F) -> shadowdriver::rt::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    shadowdriver::rt::spawn(DispatchFuture { future, dispatch })
}

struct DispatchFuture<F> {
    future: F,
    dispatch: tracing::Dispatch,
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "task panicked".to_string()
    }
}

impl<F: Future> Future for DispatchFuture<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // The wrapper never moves `future` after pinning; `Dispatch` is only
        // read while the inner future is polled.
        let this = unsafe { self.as_mut().get_unchecked_mut() };
        tracing::dispatcher::with_default(&this.dispatch, || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                Pin::new_unchecked(&mut this.future).poll(cx)
            }));
            match result {
                Ok(poll) => poll,
                Err(payload) => {
                    tracing::error!("background task failed: {}", panic_message(&*payload));
                    std::panic::resume_unwind(payload);
                }
            }
        })
    }
}

pub mod sync {
    pub use shadowdriver::rt::sync::Semaphore;
    pub use shadowdriver::rt::sync::mpsc;
    pub use shadowdriver::rt::sync::oneshot;

    pub struct Notify(event_listener::Event);

    impl Notify {
        pub const fn new() -> Self {
            Self(event_listener::Event::new())
        }

        pub fn notify_one(&self) {
            self.0.notify(1);
        }

        pub fn notify_waiters(&self) {
            self.0.notify(usize::MAX);
        }

        pub fn notified(&self) -> event_listener::EventListener {
            self.0.listen()
        }
    }
}

pub mod time {
    use super::{Duration, Future};
    pub use shadowdriver::rt::Instant;

    pub async fn sleep(duration: Duration) {
        shadowdriver::rt::sleep(duration).await;
    }

    pub async fn sleep_until(deadline: Instant) {
        sleep(deadline.saturating_duration_since(Instant::now())).await;
    }

    pub async fn timeout<F, T>(duration: Duration, future: F) -> Result<T, ()>
    where
        F: Future<Output = T>,
    {
        shadowdriver::rt::timeout(duration, future)
            .await
            .map_err(|_| ())
    }

    pub struct Interval {
        period: Duration,
        next: Instant,
    }

    pub fn interval(period: Duration) -> Interval {
        Interval {
            period,
            next: Instant::now(),
        }
    }

    impl Interval {
        pub async fn tick(&mut self) -> Instant {
            let now = Instant::now();
            if self.next > now {
                sleep_until(self.next).await;
            }
            let tick = self.next;
            self.next += self.period;
            tick
        }
    }
}

pub mod task {
    use std::future::Future;
    use std::panic::AssertUnwindSafe;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use futures_lite::future::{FutureExt, race};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct JoinError {
        message: String,
    }

    impl std::fmt::Display for JoinError {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str(&self.message)
        }
    }

    impl std::error::Error for JoinError {}

    enum JoinOutcome<T> {
        Done(T),
        Failed(JoinError),
        Cancelled,
    }

    pub struct JoinSet<T> {
        results: async_channel::Receiver<JoinOutcome<T>>,
        sender: async_channel::Sender<JoinOutcome<T>>,
        remaining: usize,
        active: Arc<AtomicUsize>,
        cancel: Arc<AtomicBool>,
        cancel_notify: Arc<super::sync::Notify>,
        done_notify: Arc<super::sync::Notify>,
    }

    impl<T> JoinSet<T> {
        pub fn new() -> Self {
            let (sender, results) = async_channel::unbounded();
            Self {
                results,
                sender,
                remaining: 0,
                active: Arc::new(AtomicUsize::new(0)),
                cancel: Arc::new(AtomicBool::new(false)),
                cancel_notify: Arc::new(super::sync::Notify::new()),
                done_notify: Arc::new(super::sync::Notify::new()),
            }
        }

        pub fn spawn<F>(&mut self, future: F)
        where
            F: Future<Output = T> + Send + 'static,
            T: Send + 'static,
        {
            let sender = self.sender.clone();
            let active = Arc::clone(&self.active);
            let cancel = Arc::clone(&self.cancel);
            let cancel_notify = Arc::clone(&self.cancel_notify);
            let done_notify = Arc::clone(&self.done_notify);
            self.remaining += 1;
            active.fetch_add(1, Ordering::AcqRel);
            super::spawn(async move {
                let outcome = AssertUnwindSafe(async move {
                    let listener = cancel_notify.notified();
                    if cancel.load(Ordering::Acquire) {
                        return JoinOutcome::Cancelled;
                    }
                    let stopped = race(
                        async move { Some(future.await) },
                        async move {
                            listener.await;
                            None
                        },
                    )
                    .await;
                    match stopped {
                        Some(value) => JoinOutcome::Done(value),
                        None => JoinOutcome::Cancelled,
                    }
                })
                .catch_unwind()
                .await;
                let outcome = match outcome {
                    Ok(outcome) => outcome,
                    Err(payload) => JoinOutcome::Failed(JoinError {
                        message: super::panic_message(&*payload),
                    }),
                };
                active.fetch_sub(1, Ordering::AcqRel);
                let _ = sender.send(outcome).await;
                done_notify.notify_waiters();
            });
        }

        pub async fn join_next(&mut self) -> Option<Result<T, JoinError>> {
            if self.remaining == 0 {
                return None;
            }
            self.remaining -= 1;
            match self.results.recv().await.ok()? {
                JoinOutcome::Done(value) => Some(Ok(value)),
                JoinOutcome::Failed(error) => Some(Err(error)),
                JoinOutcome::Cancelled => Some(Err(JoinError {
                    message: "task cancelled".to_string(),
                })),
            }
        }

        pub fn cancel_all(&self) {
            self.cancel.store(true, Ordering::Release);
            self.cancel_notify.notify_waiters();
        }

        pub async fn drain(&mut self) {
            while let Some(_result) = self.join_next().await {}
        }

        pub async fn aclose(&mut self) {
            self.cancel_all();
            loop {
                if self.active.load(Ordering::Acquire) == 0 {
                    return;
                }
                let listener = self.done_notify.notified();
                if self.active.load(Ordering::Acquire) == 0 {
                    return;
                }
                listener.await;
            }
        }
    }
}

pub fn raise_open_file_limit() {
    let limit = rustix::process::getrlimit(rustix::process::Resource::Nofile);
    let soft = limit.current;
    let hard = limit.maximum;
    let targets = match hard {
        Some(hard) => vec![hard],
        None => vec![1 << 20, 10240],
    };
    for target in targets {
        if soft.is_some_and(|soft| soft >= target) {
            return;
        }
        let next = rustix::process::Rlimit {
            current: Some(target),
            maximum: hard,
        };
        if rustix::process::setrlimit(rustix::process::Resource::Nofile, next).is_ok() {
            return;
        }
    }
}

pub mod signal {
    use std::future::Future;
    use std::io::Read;
    use std::net::Shutdown as SocketShutdown;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::task::{Context, Poll};
    use std::thread::{self, JoinHandle};

    use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};

    pub const SIGINT: i32 = Signal::SIGINT as i32;
    pub const SIGTERM: i32 = Signal::SIGTERM as i32;

    static SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn handle_signal(signum: nix::libc::c_int) {
        let fd = SIGNAL_FD.load(Ordering::Acquire);
        if fd >= 0 {
            let byte = [signum as u8];
            let errno = nix::errno::Errno::last_raw();
            unsafe {
                nix::libc::write(fd, byte.as_ptr().cast(), 1);
            }
            nix::errno::Errno::set_raw(errno);
        }
    }

    pub fn die_by(signum: i32) -> ! {
        if let Ok(signal) = Signal::try_from(signum) {
            let default = SigAction::new(SigHandler::SigDfl, SaFlags::empty(), SigSet::empty());
            let _ = unsafe { sigaction(signal, &default) };
            let _ = nix::sys::signal::raise(signal);
        }
        std::process::exit(128 + signum)
    }

    /// Resolves on the first shutdown signal and restores the previous signal
    /// handlers when dropped or completed.
    pub struct Shutdown {
        receiver: shadowdriver::rt::sync::oneshot::Receiver<()>,
        previous: Vec<(Signal, SigAction)>,
        writer: Option<UnixStream>,
        join: Option<JoinHandle<()>>,
    }

    impl Shutdown {
        pub fn cancel(&mut self) {
            self.restore();
        }

        fn restore(&mut self) {
            if self.previous.is_empty() && self.writer.is_none() && self.join.is_none() {
                return;
            }
            for (signal, action) in std::mem::take(&mut self.previous) {
                unsafe {
                    let _ = sigaction(signal, &action);
                }
            }
            SIGNAL_FD.store(-1, Ordering::Release);
            if let Some(writer) = self.writer.take() {
                let _ = writer.shutdown(SocketShutdown::Write);
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }

    impl Drop for Shutdown {
        fn drop(&mut self) {
            self.restore();
        }
    }

    impl Future for Shutdown {
        type Output = ();

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            let this = unsafe { self.get_unchecked_mut() };
            let ready = unsafe { Pin::new_unchecked(&mut this.receiver) }
                .poll(cx)
                .is_ready();
            if ready {
                this.restore();
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }
    }

    /// Register the process-global shutdown handlers immediately. The callback
    /// receives the signal number so the run can end by that signal.
    pub fn install_shutdown_with<F>(on_interrupt: F) -> Result<Shutdown, ()>
    where
        F: Fn(i32) + Send + Sync + 'static,
    {
        let (reader, writer) = UnixStream::pair().map_err(|_| ())?;
        let write_fd = writer.as_raw_fd();
        let callback: Arc<dyn Fn(i32) + Send + Sync> = Arc::new(on_interrupt);
        let (tx, rx) = shadowdriver::rt::sync::oneshot::channel();
        let join = thread::Builder::new()
            .name("grab-shutdown-signal".into())
            .spawn(move || {
                let mut reader = reader;
                let mut sender = Some(tx);
                let mut buffer = [0u8; 1];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(1) => {
                            callback(i32::from(buffer[0]));
                            if let Some(tx) = sender.take() {
                                let _ = tx.send(());
                            }
                        }
                        _ => return,
                    }
                }
            })
            .map_err(|_| ())?;
        let action = SigAction::new(
            SigHandler::Handler(handle_signal),
            SaFlags::SA_RESTART,
            SigSet::empty(),
        );
        SIGNAL_FD.store(write_fd, Ordering::Release);
        let mut previous = Vec::new();
        for signal in [Signal::SIGINT, Signal::SIGTERM] {
            match unsafe { sigaction(signal, &action) } {
                Ok(old) => previous.push((signal, old)),
                Err(_) => {
                    let mut shutdown = Shutdown {
                        receiver: rx,
                        previous,
                        writer: Some(writer),
                        join: Some(join),
                    };
                    shutdown.restore();
                    return Err(());
                }
            }
        }
        Ok(Shutdown {
            receiver: rx,
            previous,
            writer: Some(writer),
            join: Some(join),
        })
    }
}

#[cfg(test)]
pub(crate) mod capture {
    use std::sync::{Arc, Mutex, OnceLock};

    /// tracing caches a callsite as disabled when no registered subscriber
    /// wants it, and can miss a subscriber added at that moment. This one stays
    /// registered so no callsite is ever cached as disabled.
    static ALWAYS_INTERESTED: OnceLock<tracing::Dispatch> = OnceLock::new();

    pub struct Capture {
        events: Arc<Mutex<Vec<(String, String)>>>,
        dispatch: tracing::Dispatch,
    }

    struct Collector {
        events: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl tracing::Subscriber for Collector {
        fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

        fn record_follows_from(
            &self,
            _span: &tracing::span::Id,
            _follows: &tracing::span::Id,
        ) {
        }

        fn event(&self, event: &tracing::Event<'_>) {
            struct Visitor(String);

            impl tracing::field::Visit for Visitor {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    if field.name() == "message" {
                        self.0 = format!("{value:?}");
                    }
                }

                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    if field.name() == "message" {
                        self.0.push_str(value);
                    }
                }
            }

            let mut visitor = Visitor(String::new());
            event.record(&mut visitor);
            self.events.lock().unwrap().push((
                event.metadata().target().to_string(),
                visitor.0,
            ));
        }

        fn enter(&self, _span: &tracing::span::Id) {}

        fn exit(&self, _span: &tracing::span::Id) {}

        fn clone_span(&self, id: &tracing::span::Id) -> tracing::span::Id {
            id.clone()
        }

        fn try_close(&self, _id: tracing::span::Id) -> bool {
            true
        }
    }

    pub fn capture() -> Capture {
        ALWAYS_INTERESTED.get_or_init(|| {
            tracing::Dispatch::new(Collector {
                events: Arc::default(),
            })
        });
        let events = Arc::new(Mutex::new(Vec::new()));
        let dispatch = tracing::Dispatch::new(Collector {
            events: Arc::clone(&events),
        });
        Capture { events, dispatch }
    }

    impl Capture {
        pub fn with_events<T>(&self, f: impl FnOnce() -> T) -> T {
            tracing::dispatcher::with_default(&self.dispatch, f)
        }

        pub fn records(&self) -> Vec<(String, String)> {
            self.events.lock().unwrap().clone()
        }

        pub fn messages(&self) -> Vec<String> {
            self.records().into_iter().map(|(_, message)| message).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::race;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn test_notify_wakes_only_waiters_registered_before_notify() {
        let notify = sync::Notify::new();

        let first = notify.notified();
        notify.notify_one();
        async_io::block_on(time::timeout(Duration::from_secs(5), first))
            .expect("the waiter registered before notify must wake");

        let late = notify.notified();
        let completed = async_io::block_on(race(
            async move {
                late.await;
                true
            },
            async {
                time::sleep(Duration::from_millis(50)).await;
                false
            },
        ));
        assert!(!completed, "a notify is not sticky for later waiters");
    }

    #[test]
    fn test_notify_waiters_releases_every_registered_waiter() {
        let notify = sync::Notify::new();
        let waiters: Vec<_> = (0..4).map(|_| notify.notified()).collect();

        notify.notify_waiters();

        async_io::block_on(time::timeout(Duration::from_secs(5), async {
            for waiter in waiters {
                waiter.await;
            }
        }))
        .expect("every registered waiter must be released");
    }

    #[test]
    fn test_interval_keeps_a_fixed_cadence() {
        let period = Duration::from_millis(10);
        let mut interval = time::interval(period);

        let first = async_io::block_on(interval.tick());
        let second = async_io::block_on(interval.tick());
        let third = async_io::block_on(interval.tick());

        assert_eq!(second.duration_since(first), period);
        assert_eq!(third.duration_since(second), period);
    }

    #[test]
    fn test_interval_does_not_drift_when_a_tick_is_late() {
        let period = Duration::from_millis(10);
        let mut interval = time::interval(period);

        let first = async_io::block_on(interval.tick());
        async_io::block_on(time::sleep(Duration::from_millis(50)));
        let second = async_io::block_on(interval.tick());
        let third = async_io::block_on(interval.tick());

        assert_eq!(second.duration_since(first), period);
        assert_eq!(third, second + period);
    }

    #[test]
    fn test_timeout_raises_after_the_bound() {
        let result = async_io::block_on(time::timeout(Duration::from_millis(10), async {
            time::sleep(Duration::from_secs(3600)).await;
        }));
        assert_eq!(result, Err(()));
    }

    #[test]
    fn test_join_set_drains_and_reports_the_first_failure() {
        let mut joinset = task::JoinSet::new();
        joinset.spawn(async { 1 });
        joinset.spawn(async {
            panic!("worker failed");
        });

        let (finished, errors) = async_io::block_on(async {
            let mut finished = 0;
            let mut errors = 0;
            while let Some(result) = joinset.join_next().await {
                finished += 1;
                if let Err(error) = result {
                    assert!(error.to_string().contains("worker failed"));
                    errors += 1;
                }
            }
            (finished, errors)
        });
        assert_eq!(finished, 2);
        assert_eq!(errors, 1);
    }

    #[test]
    fn test_spawn_logs_failure_without_raising_into_the_spawner() {
        let capture = crate::runtime::capture::capture();
        let task = capture.with_events(|| {
            spawn(async {
                panic!("detached failure");
            })
        });
        let joined = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            async_io::block_on(task)
        }));
        assert!(joined.is_err());
        assert!(
            capture
                .messages()
                .iter()
                .any(|message| message.contains("detached failure")),
            "missing failure log in {:?}",
            capture.messages()
        );
    }

    #[test]
    fn test_join_set_aclose_cancels_outstanding_work() {
        struct DropFlag(Arc<AtomicBool>);

        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }

        let mut joinset = task::JoinSet::new();
        let started = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let started_flag = Arc::clone(&started);
        let cancelled_flag = Arc::clone(&cancelled);
        joinset.spawn(async move {
            let _flag = DropFlag(cancelled_flag);
            started_flag.store(true, Ordering::Release);
            time::sleep(Duration::from_secs(3600)).await;
        });

        async_io::block_on(async {
            time::timeout(Duration::from_secs(5), async {
                while !started.load(Ordering::Acquire) {
                    time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the spawned task must start");
            joinset.aclose().await;
        });

        assert!(cancelled.load(Ordering::Acquire));
    }

    fn current_signal_handler(signum: i32) -> usize {
        let mut action: nix::libc::sigaction = unsafe { std::mem::zeroed() };
        let result = unsafe { nix::libc::sigaction(signum, std::ptr::null(), &mut action) };
        assert_eq!(result, 0, "query signal handler");
        action.sa_sigaction
    }

    #[test]
    fn test_shutdown_handler_fires_and_restores_previous_handlers() {
        if let Ok(value) = std::env::var("GRAB_SIGNAL_CHILD") {
            let signum: i32 = value.parse().unwrap();
            let before = (
                current_signal_handler(signal::SIGINT),
                current_signal_handler(signal::SIGTERM),
            );
            let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen_callback = Arc::clone(&seen);
            let shutdown = signal::install_shutdown_with(move |signum| {
                seen_callback.lock().unwrap().push(signum);
            })
            .unwrap();
            unsafe {
                nix::libc::kill(nix::libc::getpid(), signum);
            }
            async_io::block_on(race(shutdown, async {
                time::sleep(Duration::from_secs(10)).await;
                panic!("the shutdown future must resolve after a signal");
            }));
            let after = (
                current_signal_handler(signal::SIGINT),
                current_signal_handler(signal::SIGTERM),
            );
            assert_eq!(*seen.lock().unwrap(), vec![signum]);
            assert_eq!(after, before);
            println!("shutdown-ok");
            return;
        }
        for signum in [signal::SIGINT, signal::SIGTERM] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "runtime::tests::test_shutdown_handler_fires_and_restores_previous_handlers",
                    "--nocapture",
                ])
                .env("GRAB_SIGNAL_CHILD", signum.to_string())
                .output()
                .expect("spawn shutdown signal probe");
            assert!(
                output.status.success(),
                "signal {signum} probe failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("shutdown-ok"),
                "signal {signum} probe did not confirm shutdown"
            );
        }
    }

    fn format_open_file_limit(value: Option<u64>) -> String {
        match value {
            Some(value) => value.to_string(),
            None => "unlimited".to_owned(),
        }
    }

    #[test]
    fn test_raise_open_file_limit_lifts_the_soft_limit_to_the_hard_limit() {
        if std::env::var_os("GRAB_OPEN_FILE_LIMIT_CHILD").is_some() {
            raise_open_file_limit();
            let limit = rustix::process::getrlimit(rustix::process::Resource::Nofile);
            println!(
                "rlimit {} {}",
                format_open_file_limit(limit.current),
                format_open_file_limit(limit.maximum)
            );
            return;
        }
        let hard = rustix::process::getrlimit(rustix::process::Resource::Nofile).maximum;
        let low: u64 = 64;
        let hard_raw = hard
            .map(|value| value as nix::libc::rlim_t)
            .unwrap_or(nix::libc::RLIM_INFINITY);
        let low_raw = low as nix::libc::rlim_t;
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "runtime::tests::test_raise_open_file_limit_lifts_the_soft_limit_to_the_hard_limit",
                "--nocapture",
            ])
            .env("GRAB_OPEN_FILE_LIMIT_CHILD", "1");
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(move || {
                let limit = nix::libc::rlimit {
                    rlim_cur: low_raw,
                    rlim_max: hard_raw,
                };
                if nix::libc::setrlimit(nix::libc::RLIMIT_NOFILE, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let output = command
            .output()
            .expect("spawn open-file-limit probe");
        assert!(
            output.status.success(),
            "open-file-limit probe failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let line = stdout
            .lines()
            .find(|line| line.starts_with("rlimit "))
            .expect("rlimit probe output");
        let mut parts = line.split_whitespace();
        assert_eq!(parts.next(), Some("rlimit"));
        let soft_after = parts.next().expect("soft limit").to_string();
        let hard_after = parts.next().expect("hard limit").to_string();
        assert_eq!(hard_after, format_open_file_limit(hard));
        let soft_after: u64 = soft_after.parse().expect("finite soft limit");
        assert!(soft_after > low);
        if hard.is_some() {
            assert_eq!(Some(soft_after), hard);
        }
    }
}
