//! [`StoreHandle`]: an [`AppStore`] for immediate-mode UIs, which cannot `await`.
//!
//! Poll [`StoreHandle::take_loaded`] and [`StoreHandle::take_outcome`] each frame. In the
//! browser the work runs in the background; natively it finishes before the call returns.

use crate::app_store::SaveOutcome;
use crate::{AppStore, OpenOptions, StorageError, StoreState};
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

type Opened<T> = Result<(AppStore<T>, Option<T>), StorageError>;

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
}

impl<T> Clone for StoreHandle<T> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            on_change: self.on_change.clone(),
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
    #[must_use]
    pub fn take_loaded(&self) -> Option<Result<Option<T>, StorageError>> {
        self.shared.borrow_mut().loaded.take()
    }

    /// The result of the most recent finished save, once.
    #[must_use]
    pub fn take_outcome(&self) -> Option<SaveOutcome> {
        self.shared.borrow_mut().outcome.take()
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

/// Native [`AppStore`] calls do their file work without waiting, so one poll finishes them.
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
        assert!(first.take_outcome().unwrap().is_saved());

        let again = open(dir.path().to_path_buf());
        assert_eq!(again.take_loaded().unwrap().unwrap(), Some(Doc { n: 7 }));

        // A save from a newer version is refused, even with an older backup beside it.
        again.queue_save(Doc { n: 8 });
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
        assert!(!broken.take_outcome().unwrap().is_saved());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{corrupt");
    }
}
