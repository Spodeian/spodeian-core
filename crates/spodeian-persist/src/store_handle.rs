//! [`StoreHandle`]: an [`AppStore`] for immediate-mode UIs, which cannot `await`.
//!
//! Poll [`StoreHandle::take_loaded`] and [`StoreHandle::take_outcome`] each frame. Both in the
//! browser and on native targets, writes run in the background without blocking the UI thread.

use crate::app_store::SaveOutcome;
use crate::{AppStore, OpenOptions, StorageError, StoreState};
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

type Opened<T> = Result<(AppStore<T>, Option<T>), StorageError>;

#[cfg(not(target_arch = "wasm32"))]
mod native_writer {
    use std::path::PathBuf;
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle, ThreadId};

    use crate::app_store::SaveOutcome;

    struct Queue {
        pending: Option<(PathBuf, String)>,
        in_flight: bool,
        shutdown: bool,
        outcome: Option<SaveOutcome>,
        last_writer_thread: Option<ThreadId>,
    }

    pub(super) struct NativeWriter {
        state: Arc<(Mutex<Queue>, Condvar)>,
        handle: Option<JoinHandle<()>>,
    }

    impl NativeWriter {
        pub(super) fn new() -> Self {
            let state = Arc::new((
                Mutex::new(Queue {
                    pending: None,
                    in_flight: false,
                    shutdown: false,
                    outcome: None,
                    last_writer_thread: None,
                }),
                Condvar::new(),
            ));
            let worker_state = Arc::clone(&state);
            let handle = thread::Builder::new()
                .name("spodeian-persist".to_string())
                .spawn(move || Self::worker_loop(worker_state))
                .ok();
            Self { state, handle }
        }

        fn worker_loop(state: Arc<(Mutex<Queue>, Condvar)>) {
            let (lock, cvar) = &*state;
            loop {
                let (path, json) = {
                    let mut queue = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    while queue.pending.is_none() && !queue.shutdown {
                        queue = cvar
                            .wait(queue)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                    match queue.pending.take() {
                        Some(job) => {
                            queue.in_flight = true;
                            job
                        }
                        None => return,
                    }
                };

                let outcome = match crate::write_atomic_str(&path, &json) {
                    Ok(()) => SaveOutcome::Saved,
                    Err(e) => SaveOutcome::Failed(e),
                };
                let mut queue = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                queue.outcome = Some(outcome);
                queue.last_writer_thread = Some(thread::current().id());
                queue.in_flight = false;
                cvar.notify_all();
            }
        }

        pub(super) fn enqueue(&self, path: PathBuf, json: String) {
            let mut queue = self
                .state
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.pending = Some((path, json));
            self.state.1.notify_all();
        }

        pub(super) fn take_outcome(&self) -> Option<SaveOutcome> {
            self.state
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .outcome
                .take()
        }

        pub(super) fn flush(&self) {
            let (lock, cvar) = &*self.state;
            let mut queue = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while queue.pending.is_some() || queue.in_flight {
                queue = cvar
                    .wait(queue)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        }

        #[cfg(test)]
        pub(super) fn last_writer_thread(&self) -> Option<ThreadId> {
            self.state
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .last_writer_thread
        }
    }

    impl Drop for NativeWriter {
        fn drop(&mut self) {
            {
                let mut queue = self
                    .state
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                queue.shutdown = true;
                self.state.1.notify_all();
            }
            if let Some(join) = self.handle.take() {
                let _ = join.join();
            }
        }
    }
}

struct Shared<T> {
    /// `None` while opening or writing, so only one write runs at a time.
    store: Option<AppStore<T>>,
    open_failed: bool,
    pending: Option<T>,
    loaded: Option<Result<Option<T>, StorageError>>,
    outcome: Option<SaveOutcome>,
}

/// A non-async handle to an [`AppStore`]. Cloning gives another handle to the same store.
pub struct StoreHandle<T> {
    shared: Rc<RefCell<Shared<T>>>,
    on_change: Rc<dyn Fn()>,
    #[cfg(not(target_arch = "wasm32"))]
    writer: Rc<native_writer::NativeWriter>,
}

impl<T> Clone for StoreHandle<T> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            on_change: self.on_change.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            writer: self.writer.clone(),
        }
    }
}

impl<T> std::fmt::Debug for StoreHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreHandle").finish_non_exhaustive()
    }
}

impl<T: StoreState + 'static> StoreHandle<T> {
    /// Opens the store. `on_change` runs when a load or save result is ready (for example
    /// to request a repaint).
    pub fn open(options: OpenOptions, on_change: impl Fn() + 'static) -> Self {
        Self::start(AppStore::open_with(options), on_change)
    }

    fn start(
        open: impl Future<Output = Opened<T>> + 'static,
        on_change: impl Fn() + 'static,
    ) -> Self {
        let handle = Self {
            shared: Rc::new(RefCell::new(Shared {
                store: None,
                open_failed: false,
                pending: None,
                loaded: None,
                outcome: None,
            })),
            on_change: Rc::new(on_change),
            #[cfg(not(target_arch = "wasm32"))]
            writer: Rc::new(native_writer::NativeWriter::new()),
        };
        let this = handle.clone();
        spawn(async move {
            let opened = open.await;
            {
                let mut shared = this.shared.borrow_mut();
                match opened {
                    Ok((store, state)) => {
                        // A saved state replaces whatever the app started with.
                        if state.is_some() {
                            shared.pending = None;
                        }
                        shared.store = Some(store);
                        shared.loaded = Some(Ok(state));
                    }
                    Err(e) => {
                        shared.open_failed = true;
                        shared.loaded = Some(Err(e));
                    }
                }
            }
            (this.on_change)();
            this.write_pending().await;
        });
        handle
    }

    /// The result of opening, once: `Ok(None)` means nothing was saved yet. After an
    /// `Err`, saves are refused so the unread data is not overwritten.
    pub fn take_loaded(&self) -> Option<Result<Option<T>, StorageError>> {
        self.shared.borrow_mut().loaded.take()
    }

    /// The result of the most recent finished save, once.
    pub fn take_outcome(&self) -> Option<SaveOutcome> {
        if let Some(outcome) = self.shared.borrow_mut().outcome.take() {
            return Some(outcome);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.writer.take_outcome()
        }
        #[cfg(target_arch = "wasm32")]
        None
    }

    /// Waits for any queued native background writes to finish (no-op on `wasm32`).
    pub fn flush(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.writer.flush();
    }

    /// Queues `state` to be written; a newer call replaces one still waiting. A failed
    /// write is reported, not retried: queue the state again.
    pub fn queue_save(&self, state: T) {
        {
            let mut shared = self.shared.borrow_mut();
            if shared.open_failed {
                shared.outcome = Some(SaveOutcome::Failed(StorageError::Io(
                    std::io::Error::other("storage did not open, so nothing is written over it"),
                )));
                drop(shared);
                return (self.on_change)();
            }
            shared.pending = Some(state);
        }
        let this = self.clone();
        spawn(async move { this.write_pending().await });
    }

    async fn write_pending(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let job = {
                let mut shared = self.shared.borrow_mut();
                let Some(path) = shared
                    .store
                    .as_ref()
                    .map(|s| s.primary_path().to_path_buf())
                else {
                    return;
                };
                let Some(state) = shared.pending.take() else {
                    return;
                };
                match crate::StateMigrator::serialize_versioned(
                    &state,
                    T::SCHEMA,
                    crate::app_store::unix_secs(),
                ) {
                    Ok(json) => Ok((path, json)),
                    Err(err) => {
                        shared.outcome = Some(SaveOutcome::Failed(err));
                        Err(())
                    }
                }
            };
            match job {
                Ok((path, json)) => self.writer.enqueue(path, json),
                Err(()) => (self.on_change)(),
            }
        }
        #[cfg(target_arch = "wasm32")]
        loop {
            let (mut store, state) = {
                let mut shared = self.shared.borrow_mut();
                if shared.store.is_none() || shared.pending.is_none() {
                    return;
                }
                match (shared.store.take(), shared.pending.take()) {
                    (Some(store), Some(state)) => (store, state),
                    _ => return,
                }
            };
            let outcome = store.save(&state).await;
            {
                let mut shared = self.shared.borrow_mut();
                shared.store = Some(store);
                shared.outcome = Some(outcome);
            }
            (self.on_change)();
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn spawn(future: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(future);
}

/// Native [`AppStore`] opens synchronously without waiting, and [`StoreHandle::write_pending`]
/// hands serialized snapshots off to [`native_writer::NativeWriter`], so one poll finishes it.
#[cfg(not(target_arch = "wasm32"))]
fn spawn(future: impl Future<Output = ()> + 'static) {
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    let done = std::pin::pin!(future).poll(&mut context);
    debug_assert!(done.is_ready(), "native storage must not wait");
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct Doc {
        n: u32,
    }

    impl StoreState for Doc {
        const SCHEMA: u32 = 1;
    }

    fn open(dir: std::path::PathBuf) -> StoreHandle<Doc> {
        StoreHandle::start(
            async move { AppStore::open_in_dir(dir, "handle", &[]).await },
            || {},
        )
    }

    #[test]
    fn saves_reload_and_an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let first = open(dir.path().to_path_buf());
        assert!(matches!(first.take_loaded(), Some(Ok(None))));
        first.queue_save(Doc { n: 7 });
        first.flush();
        assert!(first.take_outcome().unwrap().is_saved());

        let again = open(dir.path().to_path_buf());
        assert_eq!(again.take_loaded().unwrap().unwrap(), Some(Doc { n: 7 }));

        // A save from a newer version is refused, even with an older backup beside it.
        again.queue_save(Doc { n: 8 });
        again.flush();
        let file = dir.path().join("handle.state.json");
        let newer = std::fs::read_to_string(&file)
            .unwrap()
            .replace("\"schema_version\": 1", "\"schema_version\": 2")
            .replace("\"schema_version\":1", "\"schema_version\":2");
        std::fs::write(&file, &newer).unwrap();
        assert!(matches!(
            open(dir.path().to_path_buf()).take_loaded(),
            Some(Err(_))
        ));

        std::fs::write(&file, "{corrupt").unwrap();
        let _ = std::fs::remove_file(dir.path().join("handle.state.json.bak"));
        let broken = open(dir.path().to_path_buf());
        assert!(matches!(broken.take_loaded(), Some(Err(_))));
        broken.queue_save(Doc { n: 1 });
        broken.flush();
        assert!(!broken.take_outcome().unwrap().is_saved());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{corrupt");
    }

    #[test]
    fn native_store_handle_writes_off_caller_thread_and_reports_errors() {
        let dir = tempfile::tempdir().unwrap();
        let handle = open(dir.path().to_path_buf());
        handle.queue_save(Doc { n: 122 });
        handle.queue_save(Doc { n: 123 });
        handle.flush();
        assert!(handle.take_outcome().unwrap().is_saved());
        assert_ne!(
            handle.writer.last_writer_thread(),
            Some(std::thread::current().id())
        );

        // Replacing primary file with a directory causes write_atomic_str rename to fail.
        let primary = dir.path().join("handle.state.json");
        std::fs::remove_file(&primary).unwrap();
        std::fs::create_dir_all(&primary).unwrap();
        handle.queue_save(Doc { n: 456 });
        handle.flush();
        assert!(!handle.take_outcome().unwrap().is_saved());

        // Serialization failure is reported immediately without writing.
        #[derive(Debug, serde::Deserialize)]
        struct BadSer;
        impl serde::Serialize for BadSer {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("cannot serialize"))
            }
        }
        impl StoreState for BadSer {
            const SCHEMA: u32 = 1;
        }
        let _ = serde_json::from_str::<BadSer>("null").unwrap();
        let bad_dir = tempfile::tempdir().unwrap();
        let bad = StoreHandle::start(
            async move {
                AppStore::<BadSer>::open_in_dir(bad_dir.path().to_path_buf(), "bad", &[]).await
            },
            || {},
        );
        bad.queue_save(BadSer);
        assert!(!bad.take_outcome().unwrap().is_saved());
    }
}
