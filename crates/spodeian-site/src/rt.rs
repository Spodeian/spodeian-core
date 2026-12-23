//! Async runtime facade: one API for browser, Cloudflare Worker and native builds.
//!
//! Kit crates call [`rt`](self) instead of depending on `wasm-bindgen-futures`, `js-sys`,
//! `worker` or `tokio` directly. Futures passed to [`spawn`] and [`timeout`] need no `Send` bound,
//! so the same code works on single-threaded `wasm32` targets and native [`tokio::task::LocalSet`]
//! runtimes.
//!
//! Outside wasm32, everything but [`now`] and [`Instant`] needs the `rt` feature (`tokio`).
//!
//! **Cloudflare Worker caveat:** in `workerd`, [`Instant::now`] is frozen within a request and
//! advances only across I/O. Never use [`now`] deltas to time synchronous CPU work inside a
//! Worker.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | browser | worker | native**

#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "rt"),
    all(target_arch = "wasm32", any(feature = "web", feature = "server"))
))]
use std::{
    fmt,
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
    time::Duration,
};

pub use web_time::Instant;

/// Returns the current monotonic instant.
///
/// In Cloudflare Workers (`workerd`), the clock stays frozen during synchronous execution and
/// advances only across I/O, so elapsed checks must not be used to measure synchronous CPU work.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn now() -> Instant {
    Instant::now()
}

/// Error returned by [`timeout`] when the deadline expires before the future completes.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "rt"),
    all(target_arch = "wasm32", any(feature = "web", feature = "server"))
))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Elapsed;

#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "rt"),
    all(target_arch = "wasm32", any(feature = "web", feature = "server"))
))]
impl fmt::Display for Elapsed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("operation timed out")
    }
}

#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "rt"),
    all(target_arch = "wasm32", any(feature = "web", feature = "server"))
))]
impl std::error::Error for Elapsed {}

#[cfg(all(target_arch = "wasm32", any(feature = "web", feature = "server")))]
mod wasm_sleep {
    use std::{
        cell::{Cell, RefCell},
        future::Future,
        pin::Pin,
        rc::Rc,
        task::{Context, Poll, Waker},
        time::Duration,
    };

    use wasm_bindgen::{JsCast, JsValue, closure::Closure};

    pub(super) struct WasmSleep {
        duration: Duration,
        state: Option<(Closure<dyn FnMut()>, JsValue)>,
        awoken: Rc<Cell<bool>>,
        waker: Rc<RefCell<Option<Waker>>>,
    }

    impl WasmSleep {
        pub(super) fn new(duration: Duration) -> Self {
            Self {
                duration,
                state: None,
                awoken: Rc::new(Cell::new(false)),
                waker: Rc::new(RefCell::new(None)),
            }
        }
    }

    impl Future for WasmSleep {
        type Output = ();

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            let this = self.get_mut();
            if this.awoken.get() {
                return Poll::Ready(());
            }
            *this.waker.borrow_mut() = Some(cx.waker().clone());
            if this.state.is_none() {
                let awoken = Rc::clone(&this.awoken);
                let waker = Rc::clone(&this.waker);
                let closure = Closure::new(move || {
                    awoken.set(true);
                    if let Some(w) = waker.borrow_mut().take() {
                        w.wake();
                    }
                });
                let global = js_sys::global();
                let ms = f64::from(
                    u32::try_from(this.duration.as_millis())
                        .unwrap_or(i32::MAX as u32)
                        .min(i32::MAX as u32),
                );
                let scheduled = js_sys::Reflect::get(&global, &JsValue::from_str("setTimeout"))
                    .ok()
                    .and_then(|val| val.dyn_into::<js_sys::Function>().ok())
                    .and_then(|func| {
                        func.call2(&global, closure.as_ref(), &JsValue::from_f64(ms))
                            .ok()
                    });
                let Some(handle) = scheduled else {
                    this.awoken.set(true);
                    return Poll::Ready(());
                };
                this.state = Some((closure, handle));
            }
            Poll::Pending
        }
    }

    impl Drop for WasmSleep {
        fn drop(&mut self) {
            if !self.awoken.get()
                && let Some((_closure, handle)) = self.state.take()
            {
                let global = js_sys::global();
                if let Ok(clear_timeout) =
                    js_sys::Reflect::get(&global, &JsValue::from_str("clearTimeout"))
                    && let Ok(func) = clear_timeout.dyn_into::<js_sys::Function>()
                {
                    let _ = func.call1(&global, &handle);
                }
            }
        }
    }
}

/// Suspends the current task for `duration`.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "rt"),
    all(target_arch = "wasm32", any(feature = "web", feature = "server"))
))]
pub async fn sleep(duration: Duration) {
    #[cfg(target_arch = "wasm32")]
    wasm_sleep::WasmSleep::new(duration).await;

    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(duration).await;
}

/// Spawns a `!Send` task onto the current runtime.
///
/// Native callers inside Tokio must be in a [`tokio::task::LocalSet`]. Outside Tokio this blocks
/// until `future` ends: from a UI thread use [`spawn_background`].
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "rt"),
    all(target_arch = "wasm32", any(feature = "web", feature = "server"))
))]
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(future);

    #[cfg(not(target_arch = "wasm32"))]
    {
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::task::spawn_local(future);
        } else if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            let local = tokio::task::LocalSet::new();
            local.block_on(&runtime, future);
        }
    }
}

/// Spawns a `Send` background task onto the active Tokio runtime, or onto a dedicated
/// background thread when called outside Tokio (e.g. an immediate-mode UI thread).
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "rt"),
    all(target_arch = "wasm32", any(feature = "web", feature = "server"))
))]
pub fn spawn_background(future: impl Future<Output = ()> + Send + 'static) {
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(future);

    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(future);
        } else {
            std::thread::spawn(move || {
                if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    runtime.block_on(future);
                }
            });
        }
    }
}

/// Awaits `future` until it completes or `duration` elapses.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "rt"),
    all(target_arch = "wasm32", any(feature = "web", feature = "server"))
))]
pub async fn timeout<F: Future>(duration: Duration, future: F) -> Result<F::Output, Elapsed> {
    let mut future = pin!(future);
    let mut timer = pin!(sleep(duration));
    poll_fn(|cx| {
        if let Poll::Ready(output) = future.as_mut().poll(cx) {
            return Poll::Ready(Ok(output));
        }
        if timer.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(Elapsed));
        }
        Poll::Pending
    })
    .await
}

#[cfg(all(test, not(target_arch = "wasm32"), feature = "rt"))]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;

    fn block_on_local<F: Future>(future: F) -> F::Output {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("current-thread tokio runtime");
        let local = tokio::task::LocalSet::new();
        local.block_on(&runtime, future)
    }

    #[test]
    fn sleep_advances_now() {
        block_on_local(async {
            let start = now();
            sleep(Duration::from_millis(30)).await;
            assert!(start.elapsed() >= Duration::from_millis(20));
        });
    }

    #[test]
    fn spawn_runs_non_send_future() {
        block_on_local(async {
            let value = Rc::new(Cell::new(0_u32));
            let copy = Rc::clone(&value);
            spawn(async move {
                sleep(Duration::from_millis(5)).await;
                copy.set(42);
            });
            for _ in 0..20 {
                if value.get() == 42 {
                    break;
                }
                sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(value.get(), 42);
        });
    }

    #[test]
    fn timeout_returns_ok_before_deadline() {
        block_on_local(async {
            let immediate = timeout(Duration::ZERO, async { 7_u8 }).await;
            assert_eq!(immediate, Ok(7));

            let fast = timeout(Duration::from_millis(100), async {
                sleep(Duration::from_millis(5)).await;
                "done"
            })
            .await;
            assert_eq!(fast, Ok("done"));
        });
    }

    #[test]
    fn timeout_returns_elapsed_when_expired() {
        block_on_local(async {
            let err = timeout(Duration::from_millis(5), async {
                sleep(Duration::from_millis(100)).await;
                1_u8
            })
            .await
            .unwrap_err();
            assert_eq!(err, Elapsed);
            assert_eq!(err.to_string(), "operation timed out");
        });
    }

    #[test]
    fn spawn_runs_without_local_set() {
        let value = Rc::new(Cell::new(0_u32));
        let copy = Rc::clone(&value);
        spawn(async move {
            sleep(Duration::from_millis(5)).await;
            copy.set(42);
        });
        assert_eq!(value.get(), 42);
    }

    #[test]
    fn spawn_background_runs_without_local_set() {
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_background(async move {
            sleep(Duration::from_millis(5)).await;
            let _ = tx.send(99_u32);
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)), Ok(99));
    }
}
