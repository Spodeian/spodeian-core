//! Browser & Web Worker storage backends for the tiers [`crate::PreferentialRouter`] chooses on the web.
//!
//! **Stability: Stable** — semver-guaranteed since v1.1. Available on `wasm32` only.
//!
//! Resolves `indexedDB`, `caches`, and `navigator.storage` via `js_sys::global()` so
//! [`IndexedDbStore`], [`IndexedDbMultiStore`], [`CacheApiStore`], and persistence
//! helpers work seamlessly inside both browser `Window` and `DedicatedWorkerGlobalScope`
//! (`sandbox_worker.wasm`).

use crate::CacheError;
use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Event, IdbDatabase, IdbObjectStore, IdbOpenDbRequest, IdbRequest, IdbTransaction,
    IdbTransactionMode,
};

fn js_error(context: &str, value: JsValue) -> CacheError {
    let detail = value
        .dyn_ref::<web_sys::DomException>()
        .map(|e| format!("{}: {}", e.name(), e.message()))
        .or_else(|| {
            value
                .dyn_ref::<js_sys::Error>()
                .map(|e| String::from(e.message()))
        })
        .or_else(|| value.as_string())
        .unwrap_or_else(|| format!("{value:?}"));
    CacheError::BrowserStorage(format!("{context}: {detail}"))
}

fn idb_factory() -> Result<web_sys::IdbFactory, CacheError> {
    let val = Reflect::get(&js_sys::global(), &JsValue::from_str("indexedDB"))
        .map_err(|e| js_error("indexedDB unavailable", e))?;
    if val.is_undefined() || val.is_null() {
        return Err(CacheError::BrowserStorage("indexedDB unavailable".into()));
    }
    val.dyn_into::<web_sys::IdbFactory>()
        .map_err(|e| js_error("indexedDB unavailable", e))
}

fn cache_storage() -> Result<web_sys::CacheStorage, CacheError> {
    let val = Reflect::get(&js_sys::global(), &JsValue::from_str("caches"))
        .map_err(|e| js_error("Cache API unavailable", e))?;
    if val.is_undefined() || val.is_null() {
        return Err(CacheError::BrowserStorage("Cache API unavailable".into()));
    }
    val.dyn_into::<web_sys::CacheStorage>()
        .map_err(|e| js_error("Cache API unavailable", e))
}

fn storage_manager() -> Result<web_sys::StorageManager, CacheError> {
    let nav = Reflect::get(&js_sys::global(), &JsValue::from_str("navigator"))
        .map_err(|e| js_error("navigator unavailable", e))?;
    let mgr = Reflect::get(&nav, &JsValue::from_str("storage"))
        .map_err(|e| js_error("navigator.storage unavailable", e))?;
    if mgr.is_undefined() || mgr.is_null() {
        return Err(CacheError::BrowserStorage(
            "navigator.storage unavailable".into(),
        ));
    }
    mgr.dyn_into::<web_sys::StorageManager>()
        .map_err(|e| js_error("navigator.storage unavailable", e))
}

async fn await_events(
    install: impl Fn(Option<&Function>),
    succeed_on: &'static [&'static str],
    result: impl Fn() -> JsValue + 'static,
    error: impl Fn() -> JsValue + 'static,
) -> Result<JsValue, JsValue> {
    let settle: Rc<RefCell<Option<(Function, Function)>>> = Rc::new(RefCell::new(None));
    let promise = {
        let settle = settle.clone();
        Promise::new(&mut move |resolve, reject| {
            *settle.borrow_mut() = Some((resolve, reject));
        })
    };
    let handler = {
        let settle = settle.clone();
        Closure::<dyn FnMut(Event)>::new(move |event: Event| {
            if let Some((resolve, reject)) = settle.borrow_mut().take() {
                if succeed_on.contains(&event.type_().as_str()) {
                    let _ = resolve.call1(&JsValue::NULL, &result());
                } else {
                    let _ = reject.call1(&JsValue::NULL, &error());
                }
            }
        })
    };
    install(Some(handler.as_ref().unchecked_ref()));
    let outcome = JsFuture::from(promise).await;
    install(None);
    drop(handler);
    outcome
}

async fn await_request(request: &IdbRequest) -> Result<JsValue, JsValue> {
    let (r1, r2, r3) = (request.clone(), request.clone(), request.clone());
    await_events(
        move |h| {
            r1.set_onsuccess(h);
            r1.set_onerror(h);
        },
        &["success"],
        move || r2.result().unwrap_or(JsValue::UNDEFINED),
        move || {
            r3.error()
                .ok()
                .flatten()
                .map(JsValue::from)
                .unwrap_or_else(|| JsValue::from_str("request failed"))
        },
    )
    .await
}

async fn await_transaction(tx: &IdbTransaction) -> Result<(), JsValue> {
    let (t1, t2) = (tx.clone(), tx.clone());
    await_events(
        move |h| {
            t1.set_oncomplete(h);
            t1.set_onerror(h);
            t1.set_onabort(h);
        },
        &["complete"],
        || JsValue::UNDEFINED,
        move || {
            t2.error()
                .map(JsValue::from)
                .unwrap_or_else(|| JsValue::from_str("transaction aborted"))
        },
    )
    .await
    .map(|_| ())
}

async fn open_db_with_stores(
    db_name: &str,
    version: Option<u32>,
    required_stores: &[String],
) -> Result<IdbDatabase, CacheError> {
    let factory = idb_factory()?;
    let request: IdbOpenDbRequest = match version {
        Some(v) => factory.open_with_u32(db_name, v),
        None => factory.open(db_name),
    }
    .map_err(|e| js_error("opening IndexedDB", e))?;

    let stores = required_stores.to_vec();
    let upgrade = {
        let request = request.clone();
        Closure::<dyn FnMut(Event)>::new(move |_event: Event| {
            if let Ok(result) = request.result()
                && let Ok(db) = result.dyn_into::<IdbDatabase>()
            {
                let existing = db.object_store_names();
                for name in &stores {
                    if !existing.contains(name) {
                        let _ = db.create_object_store(name);
                    }
                }
            }
        })
    };
    request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let opened = await_request(&request).await;
    request.set_onupgradeneeded(None);
    drop(upgrade);

    let db = opened
        .map_err(|e| js_error("opening IndexedDB", e))?
        .dyn_into::<IdbDatabase>()
        .map_err(|e| js_error("opening IndexedDB", e))?;

    let to_close = db.clone();
    let on_version_change = Closure::once_into_js(move || to_close.close());
    db.set_onversionchange(Some(on_version_change.unchecked_ref()));
    Ok(db)
}

// ---------------------------------------------------------------------------
// IndexedDB (Single Store + Atomic Multi-Store Transactions)
// ---------------------------------------------------------------------------

/// An asynchronous key–value store backed by one IndexedDB object store (Window or Worker safe).
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
#[derive(Debug, Clone)]
pub struct IndexedDbStore {
    db: IdbDatabase,
    store_name: String,
}

impl IndexedDbStore {
    /// Opens (creating if needed) `store_name` in the database `db_name`.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn open(db_name: &str, store_name: &str) -> Result<Self, CacheError> {
        let required = vec![store_name.to_string()];
        let db = open_db_with_stores(db_name, None, &required).await?;
        if db.object_store_names().contains(store_name) {
            return Ok(Self {
                db,
                store_name: store_name.to_string(),
            });
        }
        let next_version = db.version() as u32 + 1;
        db.close();
        let db = open_db_with_stores(db_name, Some(next_version), &required).await?;
        Ok(Self {
            db,
            store_name: store_name.to_string(),
        })
    }

    fn object_store(
        &self,
        mode: IdbTransactionMode,
    ) -> Result<(IdbTransaction, IdbObjectStore), CacheError> {
        let tx = self
            .db
            .transaction_with_str_and_mode(&self.store_name, mode)
            .map_err(|e| js_error("starting transaction", e))?;
        let store = tx
            .object_store(&self.store_name)
            .map_err(|e| js_error("opening object store", e))?;
        Ok((tx, store))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn put_bytes(&self, key: &str, bytes: &[u8]) -> Result<(), CacheError> {
        let (tx, store) = self.object_store(IdbTransactionMode::Readwrite)?;
        let value = Uint8Array::from(bytes);
        store
            .put_with_key(&value, &JsValue::from_str(key))
            .map_err(|e| js_error("writing to IndexedDB", e))?;
        await_transaction(&tx)
            .await
            .map_err(|e| js_error("committing IndexedDB write", e))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn get_bytes(&self, key: &str) -> Result<Option<Vec<u8>>, CacheError> {
        let (_tx, store) = self.object_store(IdbTransactionMode::Readonly)?;
        let request = store
            .get(&JsValue::from_str(key))
            .map_err(|e| js_error("reading from IndexedDB", e))?;
        let value = await_request(&request)
            .await
            .map_err(|e| js_error("reading from IndexedDB", e))?;
        if value.is_undefined() || value.is_null() {
            return Ok(None);
        }
        let array = value
            .dyn_into::<Uint8Array>()
            .map_err(|_| CacheError::BrowserStorage(format!("value for '{key}' is not bytes")))?;
        Ok(Some(array.to_vec()))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn put_json<T: serde::Serialize>(
        &self,
        key: &str,
        value: &T,
    ) -> Result<(), CacheError> {
        self.put_bytes(key, &serde_json::to_vec(value)?).await
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, CacheError> {
        match self.get_bytes(key).await? {
            Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            None => Ok(None),
        }
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn delete(&self, key: &str) -> Result<(), CacheError> {
        let (tx, store) = self.object_store(IdbTransactionMode::Readwrite)?;
        store
            .delete(&JsValue::from_str(key))
            .map_err(|e| js_error("deleting from IndexedDB", e))?;
        await_transaction(&tx)
            .await
            .map_err(|e| js_error("committing IndexedDB delete", e))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.2"]
    pub async fn put_many_bytes<K: AsRef<str>, B: AsRef<[u8]>>(
        &self,
        entries: &[(K, B)],
    ) -> Result<(), CacheError> {
        if entries.is_empty() {
            return Ok(());
        }
        let (tx, store) = self.object_store(IdbTransactionMode::Readwrite)?;
        for (key, bytes) in entries {
            if let Err(e) = store.put_with_key(
                &Uint8Array::from(bytes.as_ref()),
                &JsValue::from_str(key.as_ref()),
            ) {
                let _ = tx.abort();
                return Err(js_error("writing to IndexedDB", e));
            }
        }
        await_transaction(&tx)
            .await
            .map_err(|e| js_error("committing IndexedDB write", e))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.2"]
    pub async fn get_many_bytes<K: AsRef<str>>(
        &self,
        keys: &[K],
    ) -> Result<Vec<Option<Vec<u8>>>, CacheError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let (tx, store) = self.object_store(IdbTransactionMode::Readonly)?;
        let requests = keys
            .iter()
            .map(|key| store.get(&JsValue::from_str(key.as_ref())))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| js_error("reading from IndexedDB", e))?;
        await_transaction(&tx)
            .await
            .map_err(|e| js_error("reading from IndexedDB", e))?;
        requests
            .iter()
            .zip(keys)
            .map(|(request, key)| {
                let value = request
                    .result()
                    .map_err(|e| js_error("reading from IndexedDB", e))?;
                if value.is_undefined() || value.is_null() {
                    return Ok(None);
                }
                value
                    .dyn_into::<Uint8Array>()
                    .map(|a| Some(a.to_vec()))
                    .map_err(|_| {
                        CacheError::BrowserStorage(format!(
                            "value for '{}' is not bytes",
                            key.as_ref()
                        ))
                    })
            })
            .collect()
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.2"]
    pub async fn delete_many<K: AsRef<str>>(&self, keys: &[K]) -> Result<(), CacheError> {
        if keys.is_empty() {
            return Ok(());
        }
        let (tx, store) = self.object_store(IdbTransactionMode::Readwrite)?;
        for key in keys {
            if let Err(e) = store.delete(&JsValue::from_str(key.as_ref())) {
                let _ = tx.abort();
                return Err(js_error("deleting from IndexedDB", e));
            }
        }
        await_transaction(&tx)
            .await
            .map_err(|e| js_error("committing IndexedDB delete", e))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn keys(&self) -> Result<Vec<String>, CacheError> {
        let (_tx, store) = self.object_store(IdbTransactionMode::Readonly)?;
        let request = store
            .get_all_keys()
            .map_err(|e| js_error("listing IndexedDB keys", e))?;
        let value = await_request(&request)
            .await
            .map_err(|e| js_error("listing IndexedDB keys", e))?;
        Ok(Array::from(&value)
            .iter()
            .filter_map(|k| k.as_string())
            .collect())
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    /// Closes the database connection.
    pub fn close(&self) {
        self.db.close();
    }
}

/// Multi-store IndexedDB handle allowing Blob-First, Pointer-Last commits across multiple
/// object stores (`blobs`, `commits`, `heads`) in a single atomic transaction.
#[derive(Debug, Clone)]
pub struct IndexedDbMultiStore {
    db: IdbDatabase,
}

impl IndexedDbMultiStore {
    /// Opens `db_name` ensuring every object store listed in `stores` exists.
    pub async fn open_multi(db_name: &str, stores: &[&str]) -> Result<Self, CacheError> {
        let required: Vec<String> = stores.iter().map(|s| (*s).to_string()).collect();
        let db = open_db_with_stores(db_name, None, &required).await?;
        let existing = db.object_store_names();
        let missing = required.iter().any(|s| !existing.contains(s));
        if !missing {
            return Ok(Self { db });
        }
        let next_version = db.version() as u32 + 1;
        db.close();
        let db = open_db_with_stores(db_name, Some(next_version), &required).await?;
        Ok(Self { db })
    }

    /// Writes `(store_name, key, bytes)` triples atomically within a single IndexedDB readwrite transaction.
    pub async fn put_atomic_batch(
        &self,
        entries: &[(&str, &str, &[u8])],
    ) -> Result<(), CacheError> {
        if entries.is_empty() {
            return Ok(());
        }
        let store_names = Array::new();
        for &(store_name, _, _) in entries {
            let js_name = JsValue::from_str(store_name);
            if !store_names.includes(&js_name, 0) {
                store_names.push(&js_name);
            }
        }
        let tx = self
            .db
            .transaction_with_str_sequence_and_mode(&store_names, IdbTransactionMode::Readwrite)
            .map_err(|e| js_error("starting multi-store transaction", e))?;
        for &(store_name, key, bytes) in entries {
            let store = match tx.object_store(store_name) {
                Ok(s) => s,
                Err(e) => {
                    let _ = tx.abort();
                    return Err(js_error("opening object store in multi-tx", e));
                }
            };
            if let Err(e) = store.put_with_key(&Uint8Array::from(bytes), &JsValue::from_str(key)) {
                let _ = tx.abort();
                return Err(js_error("writing multi-store entry", e));
            }
        }
        await_transaction(&tx)
            .await
            .map_err(|e| js_error("committing multi-store transaction", e))
    }

    /// Closes the database connection.
    pub fn close(&self) {
        self.db.close();
    }
}

// ---------------------------------------------------------------------------
// Cache API (Window & Worker Global)
// ---------------------------------------------------------------------------

/// Binary storage in one named browser Cache API cache.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
#[derive(Debug, Clone)]
pub struct CacheApiStore {
    cache: web_sys::Cache,
}

impl CacheApiStore {
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn open(cache_name: &str) -> Result<Self, CacheError> {
        let caches = cache_storage()?;
        let cache = JsFuture::from(caches.open(cache_name))
            .await
            .map_err(|e| js_error("opening cache", e))?
            .dyn_into::<web_sys::Cache>()
            .map_err(|e| js_error("opening cache", e))?;
        Ok(Self { cache })
    }

    fn url(key: &str) -> String {
        format!(
            "/__spodeian_cache__/{}",
            String::from(js_sys::encode_uri_component(key))
        )
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn put_bytes(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: &str,
    ) -> Result<(), CacheError> {
        let headers = web_sys::Headers::new().map_err(|e| js_error("building headers", e))?;
        headers
            .set("content-type", content_type)
            .map_err(|e| js_error("building headers", e))?;
        let init = web_sys::ResponseInit::new();
        init.set_headers(&headers);
        let mut body = bytes.to_vec();
        let response = web_sys::Response::new_with_opt_u8_array_and_init(Some(&mut body), &init)
            .map_err(|e| js_error("building response", e))?;
        JsFuture::from(self.cache.put_with_str(&Self::url(key), &response))
            .await
            .map_err(|e| js_error("writing to cache", e))?;
        Ok(())
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn get_bytes(&self, key: &str) -> Result<Option<Vec<u8>>, CacheError> {
        let matched = JsFuture::from(self.cache.match_with_str(&Self::url(key)))
            .await
            .map_err(|e| js_error("reading from cache", e))?;
        if matched.is_undefined() || matched.is_null() {
            return Ok(None);
        }
        let response = matched
            .dyn_into::<web_sys::Response>()
            .map_err(|e| js_error("reading from cache", e))?;
        let buffer = JsFuture::from(
            response
                .array_buffer()
                .map_err(|e| js_error("reading cached body", e))?,
        )
        .await
        .map_err(|e| js_error("reading cached body", e))?;
        Ok(Some(Uint8Array::new(&buffer).to_vec()))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub async fn delete(&self, key: &str) -> Result<bool, CacheError> {
        let deleted = JsFuture::from(self.cache.delete_with_str(&Self::url(key)))
            .await
            .map_err(|e| js_error("deleting from cache", e))?;
        Ok(deleted.as_bool().unwrap_or(false))
    }
}

// ---------------------------------------------------------------------------
// LocalStorage (Window Only)
// ---------------------------------------------------------------------------

/// Small synchronous string storage in `window.localStorage` (browser Window contexts only).
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
#[derive(Debug, Clone)]
pub struct LocalStorageStore {
    storage: web_sys::Storage,
    prefix: String,
}

impl LocalStorageStore {
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub fn open(prefix: &str) -> Result<Self, CacheError> {
        let window = web_sys::window()
            .ok_or_else(|| CacheError::BrowserStorage("localStorage requires Window".into()))?;
        let storage = window
            .local_storage()
            .map_err(|e| js_error("localStorage unavailable", e))?
            .ok_or_else(|| CacheError::BrowserStorage("localStorage unavailable".into()))?;
        Ok(Self {
            storage,
            prefix: prefix.to_string(),
        })
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub fn set(&self, key: &str, value: &str) -> Result<(), CacheError> {
        self.storage
            .set_item(&format!("{}{key}", self.prefix), value)
            .map_err(|e| js_error("writing to localStorage", e))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub fn get(&self, key: &str) -> Result<Option<String>, CacheError> {
        self.storage
            .get_item(&format!("{}{key}", self.prefix))
            .map_err(|e| js_error("reading from localStorage", e))
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub fn remove(&self, key: &str) -> Result<(), CacheError> {
        self.storage
            .remove_item(&format!("{}{key}", self.prefix))
            .map_err(|e| js_error("removing from localStorage", e))
    }
}

// ---------------------------------------------------------------------------
// StorageManager (Window & Worker Global)
// ---------------------------------------------------------------------------

/// Storage usage and quota for this origin, in bytes.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct StorageEstimate {
    /// Bytes in use, as the browser estimates them.
    pub usage_bytes: f64,
    /// Bytes the browser allows.
    pub quota_bytes: f64,
}

#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
pub async fn request_persistent_storage() -> Result<bool, CacheError> {
    let promise = storage_manager()?
        .persist()
        .map_err(|e| js_error("requesting persistent storage", e))?;
    let granted = JsFuture::from(promise)
        .await
        .map_err(|e| js_error("requesting persistent storage", e))?;
    Ok(granted.as_bool().unwrap_or(false))
}

#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
pub async fn is_storage_persisted() -> Result<bool, CacheError> {
    let promise = storage_manager()?
        .persisted()
        .map_err(|e| js_error("checking storage persistence", e))?;
    let persisted = JsFuture::from(promise)
        .await
        .map_err(|e| js_error("checking storage persistence", e))?;
    Ok(persisted.as_bool().unwrap_or(false))
}

#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
pub async fn storage_estimate() -> Result<StorageEstimate, CacheError> {
    let promise = storage_manager()?
        .estimate()
        .map_err(|e| js_error("estimating storage", e))?;
    let estimate: web_sys::StorageEstimate = JsFuture::from(promise)
        .await
        .map_err(|e| js_error("estimating storage", e))?
        .unchecked_into();
    Ok(StorageEstimate {
        usage_bytes: estimate.get_usage().unwrap_or(0.0),
        quota_bytes: estimate.get_quota().unwrap_or(0.0),
    })
}
