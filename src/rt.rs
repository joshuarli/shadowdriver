use std::future::Future;
use std::time::Duration;

// ── TcpStream ────────────────────────────────────────────────────────

pub mod net {
    use std::io::{Read, Result as IoResult, Write};
    use std::net::ToSocketAddrs;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll};

    use super::spawn_blocking;

    pub struct TcpStream(Arc<std::net::TcpStream>);

    impl TcpStream {
        #[allow(dead_code)]
        pub async fn connect(addr: impl ToSocketAddrs + Send + 'static) -> IoResult<Self> {
            let stream = spawn_blocking(move || std::net::TcpStream::connect(addr))
                .await
                .expect("spawn_blocking tcp connect")?;
            Ok(TcpStream(Arc::new(stream)))
        }

        pub fn from_std(stream: std::net::TcpStream) -> Self {
            TcpStream(Arc::new(stream))
        }

        #[allow(dead_code)]
        pub fn try_clone(&self) -> IoResult<Self> {
            Ok(TcpStream(Arc::new(self.0.try_clone()?)))
        }
    }

    impl futures::io::AsyncRead for TcpStream {
        fn poll_read(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut [u8],
        ) -> Poll<IoResult<usize>> {
            // Blocking I/O is safe here because TcpStream is only used
            // from background threads (reader/writer tasks). The executor
            // code interacts through channels, never directly calling
            // poll_read on the main executor.
            Poll::Ready((&*self.0).read(buf))
        }
    }

    impl futures::io::AsyncWrite for TcpStream {
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<IoResult<usize>> {
            Poll::Ready((&*self.0).write(buf))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<IoResult<()>> {
            Poll::Ready((&*self.0).flush())
        }

        fn poll_close(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<IoResult<()>> {
            Poll::Ready(self.0.shutdown(std::net::Shutdown::Write))
        }
    }

    impl Unpin for TcpStream {}
}

// ── AsyncMutex ───────────────────────────────────────────────────────

pub mod sync {
    use std::sync::{Arc, Condvar, Mutex, atomic::AtomicBool};

    use super::spawn_blocking;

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

    /// Counting semaphore built on std Mutex + Condvar.
    struct BlockingSemaphore {
        permits: Mutex<usize>,
        condvar: Condvar,
    }

    impl BlockingSemaphore {
        fn new(permits: usize) -> Self {
            Self {
                permits: Mutex::new(permits),
                condvar: Condvar::new(),
            }
        }

        fn acquire(&self) {
            let mut permits = self.permits.lock().unwrap();
            while *permits == 0 {
                permits = self.condvar.wait(permits).unwrap();
            }
            *permits -= 1;
        }

        fn add_permits(&self, n: usize) {
            *self.permits.lock().unwrap() += n;
            self.condvar.notify_all();
        }
    }

    pub struct Semaphore {
        inner: Arc<BlockingSemaphore>,
        closed: AtomicBool,
    }

    impl Semaphore {
        pub fn new(permits: usize) -> Self {
            Self {
                inner: Arc::new(BlockingSemaphore::new(permits)),
                closed: AtomicBool::new(false),
            }
        }

        #[allow(dead_code)]
        pub fn close(&self) {
            self.closed
                .store(true, std::sync::atomic::Ordering::Release);
        }

        pub async fn acquire(&self) -> Result<SemaphorePermit<'_>, AcquireError> {
            if self.closed.load(std::sync::atomic::Ordering::Acquire) {
                return Err(AcquireError::closed());
            }
            let inner = Arc::clone(&self.inner);
            spawn_blocking(move || inner.acquire())
                .await
                .expect("spawn_blocking semaphore acquire");
            Ok(SemaphorePermit { inner: &self.inner })
        }

        #[allow(dead_code)]
        pub async fn acquire_owned(self: Arc<Self>) -> Result<OwnedSemaphorePermit, AcquireError> {
            if self.closed.load(std::sync::atomic::Ordering::Acquire) {
                return Err(AcquireError::closed());
            }
            let inner = Arc::clone(&self.inner);
            let sem = Arc::clone(&self);
            spawn_blocking(move || inner.acquire())
                .await
                .expect("spawn_blocking semaphore acquire_owned");
            Ok(OwnedSemaphorePermit { sem })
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
        inner: &'a BlockingSemaphore,
    }

    impl Drop for SemaphorePermit<'_> {
        fn drop(&mut self) {
            self.inner.add_permits(1);
        }
    }

    #[allow(dead_code)]
    pub struct OwnedSemaphorePermit {
        sem: Arc<Semaphore>,
    }

    impl Drop for OwnedSemaphorePermit {
        fn drop(&mut self) {
            self.sem.inner.add_permits(1);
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
    let (tx, rx) = sync::oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(duration);
        let _ = tx.send(());
    });
    async { rx.await.expect("sleep thread panicked") }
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

pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let (tx, rx) = sync::oneshot::channel();
    std::thread::spawn(move || {
        let result = futures::executor::block_on(future);
        let _ = tx.send(result);
    });
    JoinHandle(rx)
}

pub fn spawn_blocking<F, R>(f: F) -> JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let (tx, rx) = sync::oneshot::channel();
    std::thread::spawn(move || {
        let result = f();
        let _ = tx.send(result);
    });
    JoinHandle(rx)
}

pub struct JoinHandle<T>(sync::oneshot::Receiver<T>);

impl<T> Future for JoinHandle<T> {
    type Output = Result<T, JoinError>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        use std::task::Poll;
        let this = unsafe { self.get_unchecked_mut() };
        match std::pin::Pin::new(&mut this.0).poll(cx) {
            Poll::Ready(Ok(v)) => Poll::Ready(Ok(v)),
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

    /// Probe for the "unpark unreliable on macOS" hypothesis from HANDOFF.md.
    /// `rt::sleep` posts on a `oneshot` from a fresh thread; the receiver is
    /// driven by `futures::executor::block_on`'s `ThreadNotify`, which wakes
    /// via `thread::unpark`. If unpark were unreliable here this test would
    /// stall past the 2s bound.
    ///
    /// Empirically on macOS this completes in ~200ms, so unparking is NOT the
    /// root cause of the chromium_persistence hang. Kept as a regression
    /// sentinel so any future regression in this path surfaces loudly.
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
