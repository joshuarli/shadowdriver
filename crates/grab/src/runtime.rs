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

pub mod signal {
    pub async fn ctrl_c() -> Result<(), ()> {
        ctrl_c_with(|| {}).await
    }

    pub async fn ctrl_c_with<F>(on_interrupt: F) -> Result<(), ()>
    where
        F: Fn() + Send + Sync + 'static,
    {
        install_ctrl_c_with(on_interrupt)
            .map_err(|_| ())?
            .await
            .map_err(|_| ())
    }

    /// Register the process-global Ctrl-C handler immediately. Coordinators
    /// use this before beginning work so registration failure is not silently
    /// deferred inside a detached task.
    pub fn install_ctrl_c_with<F>(
        on_interrupt: F,
    ) -> Result<shadowdriver::rt::sync::oneshot::Receiver<()>, ()>
    where
        F: Fn() + Send + Sync + 'static,
    {
        let (tx, rx) = shadowdriver::rt::sync::oneshot::channel();
        let tx = std::sync::Arc::new(std::sync::Mutex::new(Some(tx)));
        let handler_tx = std::sync::Arc::clone(&tx);
        let on_interrupt = std::sync::Arc::new(on_interrupt);
        ctrlc::set_handler(move || {
            on_interrupt();
            if let Some(tx) = handler_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
        })
        .map_err(|_| ())?;
        Ok(rx)
    }
}

#[cfg(test)]
pub(crate) mod capture {
    use std::sync::{Arc, Mutex};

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
}
