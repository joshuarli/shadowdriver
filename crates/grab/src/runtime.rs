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

impl<F: Future> Future for DispatchFuture<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // The wrapper never moves `future` after pinning; `Dispatch` is only
        // read while the inner future is polled.
        let this = unsafe { self.as_mut().get_unchecked_mut() };
        tracing::dispatcher::with_default(&this.dispatch, || unsafe {
            Pin::new_unchecked(&mut this.future).poll(cx)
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

    pub struct JoinSet<T> {
        results: async_channel::Receiver<Result<T, shadowdriver::rt::JoinError>>,
        sender: async_channel::Sender<Result<T, shadowdriver::rt::JoinError>>,
        remaining: usize,
    }

    impl<T> JoinSet<T> {
        pub fn new() -> Self {
            let (sender, results) = async_channel::unbounded();
            Self {
                results,
                sender,
                remaining: 0,
            }
        }

        pub fn spawn<F>(&mut self, future: F)
        where
            F: Future<Output = T> + Send + 'static,
            T: Send + 'static,
        {
            let sender = self.sender.clone();
            self.remaining += 1;
            super::spawn(async move {
                let _ = sender.send(Ok(future.await)).await;
            });
        }

        pub async fn join_next(&mut self) -> Option<Result<T, shadowdriver::rt::JoinError>> {
            if self.remaining == 0 {
                return None;
            }
            self.remaining -= 1;
            self.results.recv().await.ok()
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
