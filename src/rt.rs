use std::future::Future;
use std::net::ToSocketAddrs;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

fn global_ex() -> &'static async_executor::Executor<'static> {
    use std::panic::catch_unwind;
    use std::thread;

    static GLOBAL: async_lock::OnceCell<async_executor::Executor<'_>> = async_lock::OnceCell::new();
    GLOBAL.get_or_init_blocking(|| {
        // Keep a worker available for cancellation if another task blocks
        // while unwinding a browser operation.
        let num_threads = std::env::var("GRAB_THREADS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(2);
        for n in 1..=num_threads {
            thread::Builder::new()
                .name(format!("grab-{n}"))
                .spawn(|| {
                    loop {
                        catch_unwind(|| {
                            async_io::block_on(
                                global_ex().run(futures_lite::future::pending::<()>()),
                            )
                        })
                        .ok();
                    }
                })
                .expect("cannot spawn executor thread");
        }
        async_executor::Executor::new()
    })
}

// ── TcpStream ────────────────────────────────────────────────────────

pub mod net {
    use std::io::Result as IoResult;
    use std::net::TcpStream as StdTcpStream;

    use super::{Context, Pin, Poll, ToSocketAddrs};

    pub struct TcpStream(async_io::Async<StdTcpStream>);

    impl TcpStream {
        #[allow(dead_code)]
        pub async fn connect(addr: impl ToSocketAddrs + Send + 'static) -> IoResult<Self> {
            let addr = addr
                .to_socket_addrs()?
                .next()
                .ok_or_else(|| std::io::Error::other("no socket addresses"))?;
            Ok(TcpStream(
                async_io::Async::<std::net::TcpStream>::connect(addr).await?,
            ))
        }

        pub fn from_std(stream: StdTcpStream) -> IoResult<Self> {
            Ok(TcpStream(async_io::Async::new(stream)?))
        }

        #[allow(dead_code)]
        pub fn try_clone(&self) -> IoResult<Self> {
            Self::from_std(self.0.get_ref().try_clone()?)
        }

        /// Shut the socket down in the requested direction(s).
        ///
        /// The CDP transport calls this to end a read that is parked in the
        /// reactor: a reader cannot be cancelled mid-frame, so teardown
        /// unblocks it at the socket instead of racing its future. Any
        /// descriptor for the same socket can drive the shutdown, and the
        /// wakeup happens on the socket itself, so the parked reader is woken
        /// even though the caller holds a clone.
        pub fn shutdown(&self, how: std::net::Shutdown) -> IoResult<()> {
            self.0.get_ref().shutdown(how)
        }
    }

    impl futures_lite::io::AsyncRead for TcpStream {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut [u8],
        ) -> Poll<IoResult<usize>> {
            Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
        }
    }

    impl futures_lite::io::AsyncWrite for TcpStream {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<IoResult<usize>> {
            Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
        }

        fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<IoResult<()>> {
            Pin::new(&mut self.get_mut().0).poll_flush(cx)
        }

        fn poll_close(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<IoResult<()>> {
            Poll::Ready(
                self.get_mut()
                    .0
                    .get_ref()
                    .shutdown(std::net::Shutdown::Write),
            )
        }
    }

    impl Unpin for TcpStream {}
}

// ── AsyncMutex ───────────────────────────────────────────────────────

pub mod sync {
    use std::sync::{Arc, Mutex, atomic::AtomicBool};

    pub struct AsyncMutex<T>(async_lock::Mutex<T>);

    impl<T> AsyncMutex<T> {
        pub fn new(val: T) -> Self {
            Self(async_lock::Mutex::new(val))
        }

        pub async fn lock(&self) -> async_lock::MutexGuard<'_, T> {
            self.0.lock().await
        }

        pub fn get_mut(&mut self) -> &mut T {
            self.0.get_mut()
        }
    }

    // ── Semaphore ──────────────────────────────────────────────────

    struct SemaphoreState {
        permits: Mutex<usize>,
        available: event_listener::Event,
    }

    pub struct Semaphore {
        inner: Arc<SemaphoreState>,
        closed: AtomicBool,
    }

    impl Semaphore {
        pub fn new(permits: usize) -> Self {
            Self {
                inner: Arc::new(SemaphoreState {
                    permits: Mutex::new(permits),
                    available: event_listener::Event::new(),
                }),
                closed: AtomicBool::new(false),
            }
        }

        #[allow(dead_code)]
        pub fn close(&self) {
            self.closed
                .store(true, std::sync::atomic::Ordering::Release);
            self.inner.available.notify(usize::MAX);
        }

        pub async fn acquire(&self) -> Result<SemaphorePermit<'_>, AcquireError> {
            loop {
                if self.closed.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(AcquireError::closed());
                }
                let listener = self.inner.available.listen();
                if self.try_reserve() {
                    return Ok(SemaphorePermit { inner: &self.inner });
                }
                listener.await;
            }
        }

        #[allow(dead_code)]
        pub async fn acquire_owned(self: Arc<Self>) -> Result<OwnedSemaphorePermit, AcquireError> {
            loop {
                if self.closed.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(AcquireError::closed());
                }
                let listener = self.inner.available.listen();
                if self.try_reserve() {
                    return Ok(OwnedSemaphorePermit { sem: self });
                }
                listener.await;
            }
        }

        /// Reserve a permit without creating a waiter. Callers that need to
        /// bound queued work use this before spawning a task; an active-work
        /// semaphore alone would otherwise allow an unbounded number of
        /// suspended tasks to accumulate behind it.
        pub fn try_acquire_owned(
            self: &Arc<Self>,
        ) -> Result<Option<OwnedSemaphorePermit>, AcquireError> {
            if self.closed.load(std::sync::atomic::Ordering::Acquire) {
                return Err(AcquireError::closed());
            }
            Ok(self.try_reserve().then(|| OwnedSemaphorePermit {
                sem: Arc::clone(self),
            }))
        }

        fn try_reserve(&self) -> bool {
            let mut permits = self.inner.permits.lock().unwrap();
            if *permits == 0 {
                return false;
            }
            *permits -= 1;
            true
        }
    }

    #[derive(Debug)]
    pub struct AcquireError(());

    impl AcquireError {
        pub fn closed() -> Self {
            AcquireError(())
        }
    }

    pub struct SemaphorePermit<'a> {
        inner: &'a SemaphoreState,
    }

    impl Drop for SemaphorePermit<'_> {
        fn drop(&mut self) {
            *self.inner.permits.lock().unwrap() += 1;
            self.inner.available.notify(1);
        }
    }

    #[allow(dead_code)]
    pub struct OwnedSemaphorePermit {
        sem: Arc<Semaphore>,
    }

    impl Drop for OwnedSemaphorePermit {
        fn drop(&mut self) {
            *self.sem.inner.permits.lock().unwrap() += 1;
            self.sem.inner.available.notify(1);
        }
    }

    // ── mpsc ──────────────────────────────────────────────────────

    pub mod mpsc {
        pub fn unbounded_channel<T>() -> (UnboundedSender<T>, UnboundedReceiver<T>) {
            let (tx, rx) = async_channel::unbounded();
            (UnboundedSender(tx), UnboundedReceiver(rx))
        }

        pub struct UnboundedSender<T>(async_channel::Sender<T>);

        impl<T> UnboundedSender<T> {
            pub fn send(&self, msg: T) -> Result<(), SendError<T>> {
                self.0.try_send(msg).map_err(|e| SendError(e.into_inner()))
            }
        }

        impl<T> Clone for UnboundedSender<T> {
            fn clone(&self) -> Self {
                Self(self.0.clone())
            }
        }

        pub struct UnboundedReceiver<T>(async_channel::Receiver<T>);

        impl<T> UnboundedReceiver<T> {
            pub async fn recv(&mut self) -> Option<T> {
                self.0.recv().await.ok()
            }

            pub fn blocking_recv(&mut self) -> Option<T> {
                futures_lite::future::block_on(self.recv())
            }
        }

        #[derive(Debug)]
        pub struct SendError<T>(T);

        impl<T> std::fmt::Display for SendError<T> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("send error: channel closed")
            }
        }

        impl<T> SendError<T> {
            #[allow(dead_code)]
            pub fn into_inner(self) -> T {
                self.0
            }
        }
    }

    // ── oneshot ───────────────────────────────────────────────────

    pub mod oneshot {
        use std::future::Future;
        use std::pin::Pin;
        use std::task::{Context, Poll};

        use futures_lite::Stream;

        pub struct Sender<T>(async_channel::Sender<T>);
        pub struct Receiver<T>(async_channel::Receiver<T>);

        pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
            let (tx, rx) = async_channel::bounded(1);
            (Sender(tx), Receiver(rx))
        }

        impl<T> Sender<T> {
            pub fn send(self, value: T) -> Result<(), T> {
                self.0.try_send(value).map_err(|error| error.into_inner())
            }
        }

        impl<T> Future for Receiver<T> {
            type Output = Result<T, ()>;

            fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
                // SAFETY: `self` is pinned and `Receiver` does not move its channel out of the pin.
                let this = unsafe { self.get_unchecked_mut() };
                match unsafe { Pin::new_unchecked(&mut this.0) }.poll_next(cx) {
                    Poll::Ready(Some(value)) => Poll::Ready(Ok(value)),
                    Poll::Ready(None) => Poll::Ready(Err(())),
                    Poll::Pending => Poll::Pending,
                }
            }
        }

        impl<T> Receiver<T> {
            // The unit error is deliberate: a dropped sender carries no
            // information beyond "closed".
            #[allow(clippy::result_unit_err)]
            pub fn try_recv(&self) -> Result<Option<T>, ()> {
                match self.0.try_recv() {
                    Ok(value) => Ok(Some(value)),
                    Err(async_channel::TryRecvError::Empty) => Ok(None),
                    Err(async_channel::TryRecvError::Closed) => Err(()),
                }
            }
        }
    }
}

// ── Time ─────────────────────────────────────────────────────────────

pub async fn sleep(duration: Duration) {
    async_io::Timer::after(duration).await;
}

pub async fn timeout<F, T>(duration: Duration, future: F) -> Result<T, TimeoutError>
where
    F: Future<Output = T>,
{
    futures_lite::future::race(async move { Ok(future.await) }, async move {
        sleep(duration).await;
        Err(TimeoutError(()))
    })
    .await
}

pub struct TimeoutError(());

pub use std::time::Instant;

// ── Spawning ─────────────────────────────────────────────────────────

pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    JoinHandle {
        task: Some(global_ex().spawn(future)),
    }
}

pub fn spawn_blocking<F, R>(f: F) -> BlockingJoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let (tx, rx) = sync::oneshot::channel();
    std::thread::spawn(move || {
        let result = f();
        let _ = tx.send(result);
    });
    BlockingJoinHandle(rx)
}

pub struct JoinHandle<T> {
    task: Option<async_executor::Task<T>>,
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.detach();
        }
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T, JoinError>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        use std::task::Poll;
        // SAFETY: `self` is pinned and this poll does not move the task out of the handle.
        let this = unsafe { self.get_unchecked_mut() };
        let task = this.task.as_mut().expect("join handle polled after drop");
        Poll::Ready(Ok(futures_lite::ready!(Pin::new(task).poll(cx))))
    }
}

pub struct BlockingJoinHandle<T>(sync::oneshot::Receiver<T>);

impl<T> Future for BlockingJoinHandle<T> {
    type Output = Result<T, JoinError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // SAFETY: `self` is pinned and the oneshot receiver stays in place.
        let this = unsafe { self.get_unchecked_mut() };
        match unsafe { Pin::new_unchecked(&mut this.0) }.poll(cx) {
            Poll::Ready(Ok(value)) => Poll::Ready(Ok(value)),
            Poll::Ready(Err(_)) => Poll::Ready(Err(JoinError(()))),
            Poll::Pending => Poll::Pending,
        }
    }
}

#[derive(Debug)]
pub struct JoinError(());

impl std::fmt::Display for JoinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("task join error")
    }
}

impl std::error::Error for JoinError {}

pub async fn join_all<T, F>(futures: impl IntoIterator<Item = F>) -> Vec<T>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let tasks: Vec<_> = futures.into_iter().map(|f| global_ex().spawn(f)).collect();
    let mut results = Vec::with_capacity(tasks.len());
    for task in tasks {
        results.push(task.await);
    }
    results
}

// ── try_join helpers ──────────────────────────────────────────────

pub async fn try_join3<T1, T2, T3, E>(
    f1: impl Future<Output = Result<T1, E>>,
    f2: impl Future<Output = Result<T2, E>>,
    f3: impl Future<Output = Result<T3, E>>,
) -> Result<(T1, T2, T3), E> {
    let (r1, (r2, r3)) = futures_lite::future::zip(f1, futures_lite::future::zip(f2, f3)).await;
    Ok((r1?, r2?, r3?))
}

pub async fn try_join4<T1, T2, T3, T4, E>(
    f1: impl Future<Output = Result<T1, E>>,
    f2: impl Future<Output = Result<T2, E>>,
    f3: impl Future<Output = Result<T3, E>>,
    f4: impl Future<Output = Result<T4, E>>,
) -> Result<(T1, T2, T3, T4), E> {
    let (r1, (r2, (r3, r4))) = futures_lite::future::zip(
        f1,
        futures_lite::future::zip(f2, futures_lite::future::zip(f3, f4)),
    )
    .await;
    Ok((r1?, r2?, r3?, r4?))
}

#[cfg(test)]
mod semaphore_tests {
    use super::sync::Semaphore;
    use futures_lite::future::{block_on, poll_once};
    use std::pin::pin;
    use std::sync::Arc;

    #[test]
    fn owned_acquisition_holds_capacity_until_drop() {
        block_on(async {
            let semaphore = Arc::new(Semaphore::new(1));
            let permit = semaphore.clone().acquire_owned().await.unwrap();
            let mut waiting = pin!(semaphore.acquire());
            assert!(poll_once(&mut waiting).await.is_none());
            assert!(semaphore.try_acquire_owned().unwrap().is_none());

            drop(permit);
            let borrowed = poll_once(&mut waiting).await.unwrap().unwrap();
            assert!(semaphore.try_acquire_owned().unwrap().is_none());
            drop(borrowed);

            let permit = semaphore.try_acquire_owned().unwrap().unwrap();
            assert!(semaphore.try_acquire_owned().unwrap().is_none());
            drop(permit);
        });
    }

    #[test]
    fn nonblocking_owned_acquisition_releases_exactly_one_permit() {
        let semaphore = Arc::new(Semaphore::new(2));
        for _ in 0..3 {
            let first = semaphore.try_acquire_owned().unwrap().unwrap();
            let second = semaphore.try_acquire_owned().unwrap().unwrap();
            assert!(semaphore.try_acquire_owned().unwrap().is_none());

            drop(first);
            let replacement = semaphore.try_acquire_owned().unwrap().unwrap();
            assert!(semaphore.try_acquire_owned().unwrap().is_none());

            drop(second);
            drop(replacement);
        }
    }

    #[test]
    fn cancelling_owned_waiter_preserves_capacity() {
        block_on(async {
            let semaphore = Arc::new(Semaphore::new(1));
            let borrowed = semaphore.acquire().await.unwrap();
            {
                let mut waiting = pin!(semaphore.clone().acquire_owned());
                assert!(poll_once(&mut waiting).await.is_none());
            }
            assert!(semaphore.try_acquire_owned().unwrap().is_none());
            let mut waiting = pin!(semaphore.clone().acquire_owned());
            assert!(poll_once(&mut waiting).await.is_none());
            drop(borrowed);

            let permit = poll_once(&mut waiting).await.unwrap().unwrap();
            assert!(semaphore.try_acquire_owned().unwrap().is_none());
            drop(permit);
            let replacement = semaphore.try_acquire_owned().unwrap().unwrap();
            assert!(semaphore.try_acquire_owned().unwrap().is_none());
            drop(replacement);
        });
    }
}

#[cfg(test)]
mod block_on_tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Ensure a smol timer wakes a future driven by the top-level
    /// smol executor. This exercises the cross-executor wakeup path used
    /// while browser tasks run on the shadowdriver executor.
    #[test]
    fn smol_block_on_wakes_rt_sleep_on_macos() {
        let start = Instant::now();
        async_io::block_on(async {
            sleep(Duration::from_millis(200)).await;
        });
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "smol block_on failed to wake rt::sleep: {elapsed:?}",
        );
    }
}
