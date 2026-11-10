use std::future::{Future, poll_fn};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Wake, Waker};

/// Polls `future` so that waking the calling Python coroutine never blocks.
///
/// PyO3's asyncio waker takes the GIL, while Rust primitives such as
/// `event-listener` wake tasks with their internal lock held. A thread that
/// holds that lock while waiting for the GIL deadlocks against the event-loop
/// thread, which polls under the GIL and needs the same lock. Wrapped futures
/// see a waker that only hands the Python waker to a dedicated relay thread.
pub(crate) async fn relay_wakes<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    poll_fn(move |context| {
        let waker = Waker::from(Arc::new(RelayedWaker(context.waker().clone())));
        future.as_mut().poll(&mut Context::from_waker(&waker))
    })
    .await
}

struct RelayedWaker(Waker);

impl Wake for RelayedWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        relay()
            .send(self.0.clone())
            .expect("shadowdriver wake relay thread stopped");
    }
}

fn relay() -> &'static Sender<Waker> {
    static RELAY: OnceLock<Sender<Waker>> = OnceLock::new();
    RELAY.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Waker>();
        std::thread::Builder::new()
            .name("shadowdriver-wake".to_owned())
            .spawn(move || {
                for waker in receiver {
                    waker.wake();
                }
            })
            .expect("cannot spawn the shadowdriver wake relay thread");
        sender
    })
}

#[cfg(test)]
mod tests {
    use super::relay_wakes;
    use std::future::poll_fn;
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll, Wake, Waker};
    use std::time::Duration;

    struct GilBoundWaker {
        gil: Arc<Mutex<()>>,
        woken: Mutex<Sender<()>>,
    }

    impl Wake for GilBoundWaker {
        fn wake(self: Arc<Self>) {
            let _gil = self.gil.lock().unwrap();
            self.woken.lock().unwrap().send(()).unwrap();
        }
    }

    #[test]
    fn waking_never_waits_for_the_coroutine_waker() {
        let gil = Arc::new(Mutex::new(()));
        let (woken_tx, woken_rx) = mpsc::channel();
        let coroutine_waker = Waker::from(Arc::new(GilBoundWaker {
            gil: Arc::clone(&gil),
            woken: Mutex::new(woken_tx),
        }));

        let seen = Arc::new(Mutex::new(None::<Waker>));
        let slot = Arc::clone(&seen);
        let mut future = Box::pin(relay_wakes(poll_fn(move |context| {
            *slot.lock().unwrap() = Some(context.waker().clone());
            Poll::<()>::Pending
        })));
        let held_gil = gil.lock().unwrap();
        assert!(future
            .as_mut()
            .poll(&mut Context::from_waker(&coroutine_waker))
            .is_pending());
        let relayed = seen.lock().unwrap().take().unwrap();

        let primitive_lock = Arc::new(Mutex::new(()));
        let (returned_tx, returned_rx) = mpsc::channel();
        let lock = Arc::clone(&primitive_lock);
        std::thread::spawn(move || {
            let _held = lock.lock().unwrap();
            relayed.wake();
            returned_tx.send(()).unwrap();
        });
        returned_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("wake blocked while the coroutine waker was unavailable");
        drop(primitive_lock.lock().unwrap());

        drop(held_gil);
        woken_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the coroutine waker never ran");
    }
}
