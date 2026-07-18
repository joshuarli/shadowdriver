use std::future::Future;
use std::net::ToSocketAddrs;
use std::pin::Pin;
use std::sync::Once;
use std::task::{Context, Poll};
use std::time::Duration;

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
    }

    impl futures::io::AsyncRead for TcpStream {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut [u8],
        ) -> Poll<IoResult<usize>> {
            Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
        }
    }

    impl futures::io::AsyncWrite for TcpStream {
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

    pub struct AsyncMutex<T>(futures::lock::Mutex<T>);

    impl<T> AsyncMutex<T> {
        pub fn new(val: T) -> Self {
            Self(futures::lock::Mutex::new(val))
        }

        pub async fn lock(&self) -> futures::lock::MutexGuard<'_, T> {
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
                if let Some(permit) = self.try_take() {
                    return Ok(permit);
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
                if self.try_take().is_some() {
                    return Ok(OwnedSemaphorePermit { sem: self });
                }
                listener.await;
            }
        }

        fn try_take(&self) -> Option<SemaphorePermit<'_>> {
            let mut permits = self.inner.permits.lock().unwrap();
            if *permits == 0 {
                return None;
            }
            *permits -= 1;
            Some(SemaphorePermit { inner: &self.inner })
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
            let (tx, rx) = futures::channel::mpsc::unbounded();
            (UnboundedSender(tx), UnboundedReceiver(rx))
        }

        pub struct UnboundedSender<T>(futures::channel::mpsc::UnboundedSender<T>);

        impl<T> UnboundedSender<T> {
            pub fn send(&self, msg: T) -> Result<(), SendError<T>> {
                self.0
                    .unbounded_send(msg)
                    .map_err(|e| SendError(e.into_inner()))
            }
        }

        impl<T> Clone for UnboundedSender<T> {
            fn clone(&self) -> Self {
                Self(self.0.clone())
            }
        }

        pub struct UnboundedReceiver<T>(futures::channel::mpsc::UnboundedReceiver<T>);

        impl<T> UnboundedReceiver<T> {
            pub async fn recv(&mut self) -> Option<T> {
                use futures::StreamExt;
                self.0.next().await
            }

            pub fn blocking_recv(&mut self) -> Option<T> {
                futures::executor::block_on(self.recv())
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
        pub use futures::channel::oneshot::{Receiver, Sender, channel};
    }
}

// ── Time ─────────────────────────────────────────────────────────────

pub fn sleep(duration: Duration) -> impl Future<Output = ()> {
    start_executor();
    async move {
        async_io::Timer::after(duration).await;
    }
}

pub async fn timeout<F, T>(duration: Duration, future: F) -> Result<T, TimeoutError>
where
    F: Future<Output = T>,
{
    futures::pin_mut!(future);
    let sleep = sleep(duration);
    futures::pin_mut!(sleep);

    match futures::future::select(future, sleep).await {
        futures::future::Either::Left((result, _)) => Ok(result),
        futures::future::Either::Right(_) => Err(TimeoutError(())),
    }
}

pub struct TimeoutError(());

pub use std::time::Instant;

// ── Spawning ─────────────────────────────────────────────────────────

const EXECUTOR_THREADS: usize = 4;
static EXECUTOR: async_executor::Executor<'static> = async_executor::Executor::new();
static EXECUTOR_STARTED: Once = Once::new();

fn start_executor() {
    EXECUTOR_STARTED.call_once(|| {
        for index in 0..EXECUTOR_THREADS {
            std::thread::Builder::new()
                .name(format!("shadowdriver-executor-{index}"))
                .spawn(|| async_io::block_on(EXECUTOR.run(std::future::pending::<()>())))
                .expect("spawn shadowdriver executor thread");
        }
    });
}

pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    start_executor();
    JoinHandle {
        task: Some(EXECUTOR.spawn(future)),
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
        let this = unsafe { self.get_unchecked_mut() };
        let task = this.task.as_mut().expect("join handle polled after drop");
        Poll::Ready(Ok(futures::ready!(Pin::new(task).poll(cx))))
    }
}

pub struct BlockingJoinHandle<T>(sync::oneshot::Receiver<T>);

impl<T> Future for BlockingJoinHandle<T> {
    type Output = Result<T, JoinError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = unsafe { self.get_unchecked_mut() };
        match Pin::new(&mut this.0).poll(cx) {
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

// ── try_join helpers ──────────────────────────────────────────────

pub async fn try_join3<T1, T2, T3, E>(
    f1: impl Future<Output = Result<T1, E>>,
    f2: impl Future<Output = Result<T2, E>>,
    f3: impl Future<Output = Result<T3, E>>,
) -> Result<(T1, T2, T3), E> {
    let (r1, r2, r3) = futures::join!(f1, f2, f3);
    Ok((r1?, r2?, r3?))
}

pub async fn try_join4<T1, T2, T3, T4, E>(
    f1: impl Future<Output = Result<T1, E>>,
    f2: impl Future<Output = Result<T2, E>>,
    f3: impl Future<Output = Result<T3, E>>,
    f4: impl Future<Output = Result<T4, E>>,
) -> Result<(T1, T2, T3, T4), E> {
    let (r1, r2, r3, r4) = futures::join!(f1, f2, f3, f4);
    Ok((r1?, r2?, r3?, r4?))
}

#[cfg(test)]
mod block_on_tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Ensure an async-io timer wakes a future driven by the top-level
    /// futures executor. This exercises the cross-executor wakeup path used
    /// while browser tasks run on the bounded shadowdriver executor.
    #[test]
    fn futures_block_on_wakes_rt_sleep_on_macos() {
        let start = Instant::now();
        futures::executor::block_on(async {
            sleep(Duration::from_millis(200)).await;
        });
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "futures block_on failed to wake rt::sleep: {elapsed:?}",
        );
    }
}
