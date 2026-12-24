#![cfg(not(target_arch = "wasm32"))]

use serde::{Deserialize, Serialize};
use spodeian_persist::app_store::SaveOutcome;
use spodeian_persist::{AppStore, OpenOptions, StorageError, StoreState, VersionedSnapshot};
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use tempfile::tempdir;

fn block_on<F: Future>(fut: F) -> F::Output {
    let mut fut = pin!(fut);
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(out) => out,
        Poll::Pending => panic!("native AppStore future must resolve synchronously"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SampleDocV2 {
    title: String,
    revision: u32,
}

impl StoreState for SampleDocV2 {
    const SCHEMA: u32 = 2;

    fn migrate(from_schema: u32, raw: serde_json::Value) -> Result<Self, StorageError> {
        match from_schema {
            2 => serde_json::from_value(raw)
                .map_err(|e| StorageError::DeserializationFailed(e.to_string())),
            0 | 1 => {
                let name = raw
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| StorageError::DeserializationFailed("missing name".into()))?;
                Ok(Self {
                    title: name.to_owned(),
                    revision: 1,
                })
            }
            other => Err(StorageError::DeserializationFailed(format!(
                "unsupported schema {other}"
            ))),
        }
    }
}

#[test]
fn round_trip_save_load_and_debounce() {
    let dir = tempdir().unwrap();
    let (mut store, initial) = block_on(AppStore::<SampleDocV2>::open_in_dir(
        dir.path(),
        "app-one",
        &[],
    ))
    .unwrap();
    assert!(initial.is_none());

    store.set_debounce(Duration::from_millis(50));
    let doc = SampleDocV2 {
        title: "hello".into(),
        revision: 3,
    };

    // First save_if_due starts the debounce window and defers writing.
    assert!(block_on(store.save_if_due(&doc)).is_none());
    assert!(!store.primary_path().exists());

    std::thread::sleep(Duration::from_millis(65));
    let outcome = block_on(store.save_if_due(&doc)).unwrap();
    assert!(outcome.is_saved());
    assert!(store.primary_path().exists());

    let (_, reloaded) = block_on(AppStore::<SampleDocV2>::open_in_dir(
        dir.path(),
        "app-one",
        &[],
    ))
    .unwrap();
    assert_eq!(reloaded, Some(doc));
}

#[test]
fn recovers_from_backup_and_migrates_old_schema_and_legacy_keys() {
    let dir = tempdir().unwrap();

    // 1. Legacy key migration (v1 file on disk, no primary state yet).
    let legacy_path = dir.path().join("legacy_app_state.json");
    let v1 = VersionedSnapshot::new(1, 100.0, serde_json::json!({ "name": "from-v1" }));
    std::fs::write(&legacy_path, serde_json::to_string(&v1).unwrap()).unwrap();

    let (mut store, loaded) = block_on(AppStore::<SampleDocV2>::open_in_dir(
        dir.path(),
        "demo",
        &["legacy_app_state"],
    ))
    .unwrap();
    assert_eq!(
        loaded,
        Some(SampleDocV2 {
            title: "from-v1".into(),
            revision: 1,
        })
    );
    assert!(store.primary_path().exists());
    assert!(legacy_path.exists(), "the original stays for a rollback");

    // 2. Write a second snapshot so .bak holds v2 rev=1, then corrupt primary.
    let updated = SampleDocV2 {
        title: "rev-2".into(),
        revision: 2,
    };
    assert!(block_on(store.save(&updated)).is_saved());
    std::fs::write(store.primary_path(), "{corrupt").unwrap();

    let (mut restored_store, backup) = block_on(AppStore::<SampleDocV2>::open_in_dir(
        dir.path(),
        "demo",
        &[],
    ))
    .unwrap();
    assert_eq!(
        backup,
        Some(SampleDocV2 {
            title: "from-v1".into(),
            revision: 1,
        })
    );

    // 3. Reset deletes primary and backup files.
    block_on(restored_store.reset()).unwrap();
    let (_, after_reset) = block_on(AppStore::<SampleDocV2>::open_in_dir(
        dir.path(),
        "demo",
        &[],
    ))
    .unwrap();
    assert!(after_reset.is_none());
}

#[test]
fn save_returns_failed_outcome_when_destination_is_a_directory() {
    let dir = tempdir().unwrap();
    let (mut store, _) =
        block_on(AppStore::<SampleDocV2>::open_in_dir(dir.path(), "bad", &[])).unwrap();
    std::fs::create_dir_all(store.primary_path()).unwrap();

    let doc = SampleDocV2 {
        title: "fail".into(),
        revision: 9,
    };
    assert!(matches!(
        block_on(store.save(&doc)),
        SaveOutcome::Failed(StorageError::Io(_))
    ));
    let opts = OpenOptions::new("bad").with_legacy_keys(["old"]);
    assert_eq!(opts.legacy_keys, vec!["old".to_owned()]);
}

#[test]
fn options_keep_the_legacy_database_and_take_a_debounce() {
    use spodeian_persist::OpenOptions;
    let debounce = std::time::Duration::from_secs(3);
    let options = OpenOptions::new("site")
        .with_legacy_database("old-db", "state")
        .with_legacy_keys(["a"])
        .with_legacy_keys(["b"])
        .with_debounce(debounce);
    assert_eq!(options.id, "site");
    assert_eq!(options.debounce, debounce);
    assert_eq!(options.legacy_keys, ["idb:old-db/state", "b"]);
}

#[test]
fn with_dir_saves_there_and_recovers_a_corrupt_file_from_the_backup() {
    let dir = tempdir().unwrap();
    // Either order of the builders, and the last folder wins.
    let options = || {
        OpenOptions::new("chosen")
            .with_dir("unused")
            .with_legacy_keys(["old"])
            .with_dir(dir.path())
    };
    let doc = |revision| SampleDocV2 {
        title: "kept".into(),
        revision,
    };
    let (mut store, loaded) = block_on(AppStore::<SampleDocV2>::open_with(options())).unwrap();
    assert_eq!(loaded, None);
    assert_eq!(store.primary_path(), dir.path().join("chosen.state.json"));
    assert!(block_on(store.save(&doc(1))).is_saved());
    assert!(block_on(store.save(&doc(2))).is_saved());

    std::fs::write(store.primary_path(), "{corrupt").unwrap();
    let (_, restored) = block_on(AppStore::<SampleDocV2>::open_with(options())).unwrap();
    assert_eq!(restored, Some(doc(1)));
}
