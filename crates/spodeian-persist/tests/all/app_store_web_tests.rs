//! Browser IndexedDB tests for `AppStore<T>`. Run with `wasm-bindgen-test` in Chromium and Firefox.
#![cfg(target_arch = "wasm32")]

use serde::{Deserialize, Serialize};
use spodeian_cache::web::IndexedDbStore;
use spodeian_persist::app_store::SaveOutcome;
use spodeian_persist::{AppStore, OpenOptions, StorageError, StoreState, VersionedSnapshot};
use wasm_bindgen_test::*;

fn unique(name: &str) -> String {
    format!("{name}-{}", (js_sys::Math::random() * 1e12) as u64)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct BrowserDocV2 {
    title: String,
    revision: u32,
}

impl StoreState for BrowserDocV2 {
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

#[wasm_bindgen_test]
async fn round_trip_save_reopen_and_reset_in_indexeddb() {
    let app_id = unique("app-idb");
    let (mut store, initial) = AppStore::<BrowserDocV2>::open(&app_id, &[]).await.unwrap();
    assert!(initial.is_none());

    let doc = BrowserDocV2 {
        title: "persisted".into(),
        revision: 4,
    };
    assert!(store.save(&doc).await.is_saved());
    store.close();

    let (mut reopened, loaded) = AppStore::<BrowserDocV2>::open(&app_id, &[]).await.unwrap();
    assert_eq!(loaded, Some(doc));

    reopened.reset().await.unwrap();
    reopened.close();

    let (after_reset_store, after_reset) =
        AppStore::<BrowserDocV2>::open(&app_id, &[]).await.unwrap();
    assert!(after_reset.is_none());
    after_reset_store.close();
}

#[wasm_bindgen_test]
async fn migrates_v1_indexeddb_snapshot_to_v2() {
    let app_id = unique("app-v1");
    let db_name = format!("{app_id}.state");
    let raw_db = IndexedDbStore::open(&db_name, "state").await.unwrap();
    let v1 = VersionedSnapshot::new(1, 50.0, serde_json::json!({ "name": "v1-entry" }));
    raw_db
        .put_bytes("primary", serde_json::to_string(&v1).unwrap().as_bytes())
        .await
        .unwrap();
    raw_db.close();

    let (store, loaded) = AppStore::<BrowserDocV2>::open(&app_id, &[]).await.unwrap();
    assert_eq!(
        loaded,
        Some(BrowserDocV2 {
            title: "v1-entry".into(),
            revision: 1,
        })
    );
    store.close();
}

#[wasm_bindgen_test]
async fn migrates_a_legacy_local_storage_key_and_clears_it_on_reset() {
    let storage = web_sys::window().unwrap().local_storage().unwrap().unwrap();
    let app_id = unique("app-legacy");
    let legacy_key = unique("legacy_app_state");
    storage
        .set_item(&legacy_key, r#"{"name":"from-localstorage"}"#)
        .unwrap();

    let (store, loaded) = AppStore::<BrowserDocV2>::open(&app_id, &[&legacy_key])
        .await
        .unwrap();
    assert_eq!(
        loaded,
        Some(BrowserDocV2 {
            title: "from-localstorage".into(),
            revision: 1,
        })
    );
    assert!(storage.get_item(&legacy_key).unwrap().is_some());
    store.close();

    // Confirm migrated state is now durable in IndexedDB without any legacy keys.
    let (reopened, reloaded) = AppStore::<BrowserDocV2>::open(&app_id, &[]).await.unwrap();
    assert_eq!(
        reloaded,
        Some(BrowserDocV2 {
            title: "from-localstorage".into(),
            revision: 1,
        })
    );
    let _ = SaveOutcome::Saved;
    reopened.close();

    let (mut store, _) = AppStore::<BrowserDocV2>::open(&app_id, &[&legacy_key])
        .await
        .unwrap();
    store.reset().await.unwrap();
    assert_eq!(storage.get_item(&legacy_key).unwrap(), None);
    store.close();
    let (store, cleared) = AppStore::<BrowserDocV2>::open(&app_id, &[&legacy_key])
        .await
        .unwrap();
    assert_eq!(cleared, None);
    store.close();
}

#[wasm_bindgen_test]
async fn a_legacy_database_record_moves_across_once_and_unreadable_ones_are_kept() {
    let old_name = unique("old-db");
    let old = IndexedDbStore::open(&old_name, "state").await.unwrap();
    old.put_bytes("session", br#"{"name":"from web state store"}"#)
        .await
        .unwrap();
    let options = |id: &str| OpenOptions::new(id).with_legacy_database(&old_name, "session");

    let (store, loaded) = AppStore::<BrowserDocV2>::open_with(options(&unique("new")))
        .await
        .unwrap();
    assert_eq!(loaded.unwrap().title, "from web state store");
    store.close();
    assert!(old.get_bytes("session").await.unwrap().is_some());
    old.close();

    // Reset clears the old record too, or the next open would bring it back.
    let new_id = unique("new");
    let (mut store, _) = AppStore::<BrowserDocV2>::open_with(options(&new_id))
        .await
        .unwrap();
    store.reset().await.unwrap();
    store.close();
    let (store, cleared) = AppStore::<BrowserDocV2>::open_with(options(&new_id))
        .await
        .unwrap();
    assert_eq!(cleared, None);
    store.close();

    let old = IndexedDbStore::open(&old_name, "state").await.unwrap();
    assert!(old.get_bytes("session").await.unwrap().is_none());
    old.put_bytes("session", b"not json").await.unwrap();
    let opened = AppStore::<BrowserDocV2>::open_with(options(&unique("new"))).await;
    assert!(opened.is_err());
    assert!(old.get_bytes("session").await.unwrap().is_some());
    old.close();
}
