//! Background task handle for immediate-mode `egui` frame loops (plan §10.4 rule 4).
//!
//! Spawns work off the UI thread on native targets, wakes `egui` via
//! [`egui::Context::request_repaint`] on completion, and cancels automatically on [`Drop`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Cooperative cancellation token passed into [`Task::spawn`].
///
/// **Stability: Experimental** · **Contexts: browser | native**
#[derive(Clone, Debug)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// Returns `true` if the owning [`Task`] was cancelled or dropped.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Handle to a background computation whose result is polled from the `egui` frame loop.
///
/// Dropping a [`Task`] cancels it cooperatively and clears any unpolled result.
///
/// **Stability: Experimental** · **Contexts: browser | native**
pub struct Task<T> {
    cancelled: Arc<AtomicBool>,
    slot: Arc<Mutex<Option<T>>>,
    done: Arc<AtomicBool>,
}

impl<T> Task<T> {
    /// Runs `work` in the background (off the UI thread on native) and requests a repaint
    /// on `ctx` when a result is stored.
    #[must_use]
    pub fn spawn<F>(ctx: egui::Context, work: F) -> Self
    where
        T: Send + 'static,
        F: FnOnce(CancelToken) -> T + Send + 'static,
    {
        let cancelled = Arc::new(AtomicBool::new(false));
        let slot = Arc::new(Mutex::new(None));
        let done = Arc::new(AtomicBool::new(false));

        let run = {
            let cancelled = Arc::clone(&cancelled);
            let slot = Arc::clone(&slot);
            let done = Arc::clone(&done);
            move || {
                let token = CancelToken(Arc::clone(&cancelled));
                let value = work(token);
                if !cancelled.load(Ordering::Acquire)
                    && let Ok(mut guard) = slot.lock()
                {
                    *guard = Some(value);
                }
                done.store(true, Ordering::Release);
                ctx.request_repaint();
            }
        };

        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(run);
        #[cfg(target_arch = "wasm32")]
        run();

        Self {
            cancelled,
            slot,
            done,
        }
    }

    /// Takes the completed value if ready, returning `Some(T)` at most once.
    #[must_use]
    pub fn poll(&mut self) -> Option<T> {
        self.slot.lock().ok().and_then(|mut guard| guard.take())
    }

    /// Returns `true` while the task is still running and not cancelled.
    #[must_use]
    pub fn is_running(&self) -> bool {
        !self.done.load(Ordering::Acquire) && !self.cancelled.load(Ordering::Acquire)
    }

    /// Marks the task as cancelled and discards any unpolled result.
    pub fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut guard) = self.slot.lock() {
            *guard = None;
        }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use web_time::Instant;

    #[test]
    fn task_runs_off_caller_thread_and_delivers_result_once() {
        let caller = std::thread::current().id();
        let mut task = Task::spawn(egui::Context::default(), move |_token| {
            (std::thread::current().id(), 42_u32)
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = None;
        while Instant::now() < deadline {
            if let Some(value) = task.poll() {
                got = Some(value);
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let (worker, answer) = got.expect("task completed");
        assert_ne!(worker, caller);
        assert_eq!(answer, 42);
        assert!(task.poll().is_none());
        assert!(!task.is_running());
    }

    #[test]
    fn dropping_task_sets_cancel_token() {
        let (tx, rx) = std::sync::mpsc::channel();
        let task = Task::spawn(egui::Context::default(), move |token| {
            let _ = tx.send(token.clone());
            while !token.is_cancelled() {
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let token = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!token.is_cancelled());
        drop(task);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !token.is_cancelled() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(token.is_cancelled());
    }
}
