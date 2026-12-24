//! High-level typed application state store ([`AppStore`]).
//!
//! Native targets store state as an atomic [`VersionedSnapshot`] JSON file under
//! `resolve_app_data_dir` (with `.bak` backup recovery and one-time legacy-key
//! migration). Browser (`wasm32`) targets store the [`VersionedSnapshot`] in IndexedDB
//! under `{id}.state` and migrate legacy keys and databases once.
//!
//! Migrating copies: the originals stay, so that rolling a release back still finds them.
//! [`AppStore::reset`] deletes them with the primary state.

use crate::{StorageError, VersionedSnapshot};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::marker::PhantomData;
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
use crate::save_state_atomic_file;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_arch = "wasm32")]
use crate::StateMigrator;

#[cfg(target_arch = "wasm32")]
use spodeian_cache::web::IndexedDbStore;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

/// Default debounce window for frequent state updates (ecosystem plan §7.2).
pub const DEFAULT_SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

const LEGACY_DB_PREFIX: &str = "idb:";
#[cfg(not(target_arch = "wasm32"))]
const DIR_PREFIX: &str = "dir:";

#[cfg(target_arch = "wasm32")]
const IDB_STORE_NAME: &str = "state";
#[cfg(target_arch = "wasm32")]
const IDB_RECORD_KEY: &str = "primary";

/// State types managed by [`AppStore`].
pub trait StoreState: Serialize + DeserializeOwned {
    /// Current schema version written into every [`VersionedSnapshot`].
    const SCHEMA: u32;

    /// Converts a loaded JSON value from `from_schema` into `Self`.
    ///
    /// By default, deserializes `raw` directly (supporting additive fields with
    /// `#[serde(default)]`).
    fn migrate(_from_schema: u32, raw: serde_json::Value) -> Result<Self, StorageError> {
        serde_json::from_value(raw).map_err(|e| StorageError::DeserializationFailed(e.to_string()))
    }
}

/// Outcome of an [`AppStore::save`] call.
#[derive(Debug)]
#[non_exhaustive]
pub enum SaveOutcome {
    /// State was durably written to the backing store.
    Saved,
    /// Writing failed; non-blocking UIs can surface a toast without dropping in-memory state.
    Failed(StorageError),
}

impl SaveOutcome {
    /// Returns `true` when the snapshot was durably written.
    #[must_use]
    pub const fn is_saved(&self) -> bool {
        matches!(self, Self::Saved)
    }
}

/// Options used to open an [`AppStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenOptions {
    /// Application / site identifier (`SITE.id`), used to derive storage names.
    pub id: String,
    /// Legacy storage keys / filenames to migrate if primary state is missing; kept until
    /// [`AppStore::reset`].
    /// It also carries [`Self::with_legacy_database`] and `with_dir`, so set it through the builders.
    pub legacy_keys: Vec<String>,
    /// Minimum interval between debounced writes in [`AppStore::save_if_due`].
    pub debounce: Duration,
}

impl OpenOptions {
    /// Builds default options for `id` with a 500 ms debounce window.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            legacy_keys: Vec::new(),
            debounce: DEFAULT_SAVE_DEBOUNCE,
        }
    }

    /// Sets legacy keys to migrate when primary state does not yet exist.
    pub fn with_legacy_keys<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        // What `with_legacy_database` and `with_dir` set stays, whichever call came first.
        self.legacy_keys.retain(|k| is_option_entry(k));
        self.legacy_keys.extend(keys.into_iter().map(Into::into));
        self
    }

    /// Also migrates the record `key` of an earlier IndexedDB database (as written by
    /// `WebStateStore`), ahead of any `localStorage` key. Browser only.
    ///
    /// [`AppStore::reset`] deletes the record, and the database once it holds nothing else.
    /// If the record cannot be read, opening fails and it is left alone; open without this
    /// option to start fresh.
    #[must_use]
    pub fn with_legacy_database(mut self, db_name: &str, key: &str) -> Self {
        // Carried in `legacy_keys`: a new public field would be a breaking change.
        self.legacy_keys
            .push(format!("{LEGACY_DB_PREFIX}{db_name}/{key}"));
        self
    }

    /// Keeps the state in `dir` instead of [`resolve_app_data_dir`]. Native only.
    ///
    /// Android and iOS need this: pass the app's internal data folder.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_dir(mut self, dir: impl AsRef<Path>) -> Self {
        // Carried in `legacy_keys`, like the database above. A path that is not UTF-8
        // would be altered, which the ones Android and iOS hand out never are.
        self.legacy_keys.retain(|k| !k.starts_with(DIR_PREFIX));
        self.legacy_keys
            .push(format!("{DIR_PREFIX}{}", dir.as_ref().to_string_lossy()));
        self
    }

    /// Overrides the debounce interval used by [`AppStore::save_if_due`].
    #[must_use]
    pub const fn with_debounce(mut self, debounce: Duration) -> Self {
        self.debounce = debounce;
        self
    }
}

/// Whether a `legacy_keys` entry carries another option rather than a key.
fn is_option_entry(key: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if key.starts_with(DIR_PREFIX) {
        return true;
    }
    key.starts_with(LEGACY_DB_PREFIX)
}

/// Resolves the per-app native data directory for `id` without extra crate dependencies.
#[cfg(not(target_arch = "wasm32"))]
pub fn resolve_app_data_dir(id: &str) -> PathBuf {
    let base = native_data_root().unwrap_or_else(std::env::temp_dir);
    base.join("spodeian").join(sanitize_key(id))
}

#[cfg(not(target_arch = "wasm32"))]
fn native_data_root() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
    }
    // iOS too: an app may not write at the top of its container.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "ios")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    }
}

fn sanitize_key(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "app".to_owned()
    } else {
        cleaned
    }
}

/// Typed, schema-versioned application state store.
#[derive(Debug)]
pub struct AppStore<T> {
    id: String,
    #[cfg(not(target_arch = "wasm32"))]
    primary_path: PathBuf,
    #[cfg(target_arch = "wasm32")]
    db: IndexedDbStore,
    #[cfg(target_arch = "wasm32")]
    persisted_requested: bool,
    debounce: Duration,
    dirty_since: Option<Instant>,
    /// Where older releases saved, for [`Self::reset`] to clear.
    legacy_keys: Vec<String>,
    _marker: PhantomData<T>,
}

impl<T: StoreState> AppStore<T> {
    /// Opens the store for `id`, migrating `legacy_keys` once when primary state does not yet exist.
    pub async fn open(id: &str, legacy_keys: &[&str]) -> Result<(Self, Option<T>), StorageError> {
        let mut opts = OpenOptions::new(id);
        opts.legacy_keys = legacy_keys.iter().map(|s| (*s).to_owned()).collect();
        Self::open_with(opts).await
    }

    /// Opens the store using explicit [`OpenOptions`].
    pub async fn open_with(options: OpenOptions) -> Result<(Self, Option<T>), StorageError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = options
                .legacy_keys
                .iter()
                .find_map(|k| k.strip_prefix(DIR_PREFIX))
                .map_or_else(|| resolve_app_data_dir(&options.id), PathBuf::from);
            let refs: Vec<&str> = options
                .legacy_keys
                .iter()
                .map(String::as_str)
                .filter(|k| !is_option_entry(k))
                .collect();
            Self::open_in_dir_with(dir, &options.id, &refs, options.debounce).await
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self::open_web_with(options).await
        }
    }

    #[cfg(target_arch = "wasm32")]
    async fn open_web_with(options: OpenOptions) -> Result<(Self, Option<T>), StorageError> {
        let safe_id = sanitize_key(&options.id);
        let db_name = format!("{safe_id}.state");
        let db = IndexedDbStore::open(&db_name, IDB_STORE_NAME).await?;
        let store = Self {
            id: safe_id,
            db,
            persisted_requested: false,
            debounce: options.debounce,
            dirty_since: None,
            legacy_keys: options.legacy_keys.clone(),
            _marker: PhantomData,
        };

        if let Some(bytes) = store.db.get_bytes(IDB_RECORD_KEY).await? {
            let content = String::from_utf8(bytes)
                .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
            let state = decode_snapshot_str::<T>(&content)?;
            return Ok((store, Some(state)));
        }

        for (name, key) in options
            .legacy_keys
            .iter()
            .filter_map(|k| legacy_database(k))
        {
            let old = IndexedDbStore::open(name, IDB_STORE_NAME).await?;
            let Some(bytes) = old.get_bytes(key).await? else {
                old.close();
                continue;
            };
            // Unreadable is an error, not "nothing saved": the app must not start over it.
            let content = String::from_utf8(bytes)
                .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
            let migrated = decode_snapshot_str::<T>(&content)?;
            let json = StateMigrator::serialize_versioned(&migrated, T::SCHEMA, unix_secs())?;
            store.db.put_bytes(IDB_RECORD_KEY, json.as_bytes()).await?;
            old.close();
            return Ok((store, Some(migrated)));
        }

        if let Some(migrated) = load_legacy_local_storage::<T>(&options.legacy_keys) {
            let json = StateMigrator::serialize_versioned(&migrated, T::SCHEMA, unix_secs())?;
            store.db.put_bytes(IDB_RECORD_KEY, json.as_bytes()).await?;
            return Ok((store, Some(migrated)));
        }

        Ok((store, None))
    }

    /// Opens the native store in an explicit directory (primarily for tests and custom roots).
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn open_in_dir(
        dir: impl AsRef<Path>,
        id: &str,
        legacy_keys: &[&str],
    ) -> Result<(Self, Option<T>), StorageError> {
        Self::open_in_dir_with(dir, id, legacy_keys, DEFAULT_SAVE_DEBOUNCE).await
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn open_in_dir_with(
        dir: impl AsRef<Path>,
        id: &str,
        legacy_keys: &[&str],
        debounce: Duration,
    ) -> Result<(Self, Option<T>), StorageError> {
        let dir = dir.as_ref();
        let safe_id = sanitize_key(id);
        let primary_path = dir.join(format!("{safe_id}.state.json"));
        let store = Self {
            id: safe_id,
            primary_path,
            debounce,
            dirty_since: None,
            legacy_keys: legacy_keys.iter().map(|&k| k.to_owned()).collect(),
            _marker: PhantomData,
        };

        if let Some(state) = load_migrated_atomic::<T>(&store.primary_path)? {
            return Ok((store, Some(state)));
        }

        if let Some(migrated) = load_legacy_files::<T>(dir, legacy_keys)? {
            save_state_atomic_file(&store.primary_path, &migrated, T::SCHEMA, unix_secs())?;
            return Ok((store, Some(migrated)));
        }

        Ok((store, None))
    }

    /// Returns the store's application identifier.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Updates the debounce interval used by [`Self::save_if_due`].
    pub const fn set_debounce(&mut self, debounce: Duration) {
        self.debounce = debounce;
    }

    /// Atomically writes `state` as a [`VersionedSnapshot`] at [`StoreState::SCHEMA`].
    pub async fn save(&mut self, state: &T) -> SaveOutcome {
        self.dirty_since = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            match save_state_atomic_file(&self.primary_path, state, T::SCHEMA, unix_secs()) {
                Ok(()) => SaveOutcome::Saved,
                Err(e) => SaveOutcome::Failed(e),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let json = match StateMigrator::serialize_versioned(state, T::SCHEMA, unix_secs()) {
                Ok(j) => j,
                Err(e) => return SaveOutcome::Failed(e),
            };
            match self.db.put_bytes(IDB_RECORD_KEY, json.as_bytes()).await {
                Ok(()) => {
                    // Request durable browser storage only after a user save succeeds (§7.2).
                    if !self.persisted_requested {
                        self.persisted_requested = true;
                        crate::request_persistent_storage();
                    }
                    SaveOutcome::Saved
                }
                Err(e) => SaveOutcome::Failed(StorageError::Cache(e)),
            }
        }
    }

    /// Marks state dirty on first call and writes once [`OpenOptions::debounce`] has elapsed.
    pub async fn save_if_due(&mut self, state: &T) -> Option<SaveOutcome> {
        let start = *self.dirty_since.get_or_insert_with(Instant::now);
        if start.elapsed() >= self.debounce {
            Some(self.save(state).await)
        } else {
            None
        }
    }

    /// Clears persisted state for this store, including the legacy copies it was opened with,
    /// so that the next open cannot bring them back.
    pub async fn reset(&mut self) -> Result<(), StorageError> {
        self.dirty_since = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Oldest copy first, so that stopping part way never uncovers an older one.
            let dir = self.primary_path.parent().unwrap_or_else(|| Path::new("."));
            remove_legacy_files::<T>(dir, &self.legacy_keys)?;
            remove_if_exists(&crate::companion_path(&self.primary_path, ".tmp"))?;
            remove_if_exists(&crate::companion_path(&self.primary_path, ".bak"))?;
            remove_if_exists(&self.primary_path)
        }
        #[cfg(target_arch = "wasm32")]
        {
            // Legacy copies first: if clearing stops part way, the primary still hides them.
            for (name, key) in self.legacy_keys.iter().filter_map(|k| legacy_database(k)) {
                let old = IndexedDbStore::open(name, IDB_STORE_NAME).await?;
                retire_legacy_database(old, name, key).await?;
            }
            remove_legacy_local_storage::<T>(&self.legacy_keys);
            self.db.delete(IDB_RECORD_KEY).await?;
            Ok(())
        }
    }

    /// Closes the underlying IndexedDB handle on browser targets.
    #[cfg(target_arch = "wasm32")]
    pub fn close(self) {
        self.db.close();
    }

    /// Path of the primary state file on native targets.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn primary_path(&self) -> &Path {
        &self.primary_path
    }
}

fn unix_secs() -> f64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() / 1000.0
    }
}

fn decode_snapshot_str<T: StoreState>(content: &str) -> Result<T, StorageError> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err(StorageError::EmptyContent);
    }
    let val = serde_json::from_str::<serde_json::Value>(trimmed)
        .map_err(|e| StorageError::DeserializationFailed(format!("JSON error: {e}")))?;
    parse_and_migrate::<T>(val)
}

fn parse_and_migrate<T: StoreState>(val: serde_json::Value) -> Result<T, StorageError> {
    if let Ok(snapshot) =
        serde_json::from_value::<VersionedSnapshot<serde_json::Value>>(val.clone())
    {
        if snapshot.schema_version > T::SCHEMA {
            // Loading it would drop the new fields at the next save.
            return Err(StorageError::DeserializationFailed(format!(
                "saved by a newer version (schema {})",
                snapshot.schema_version
            )));
        }
        return T::migrate(snapshot.schema_version, snapshot.payload);
    }
    T::migrate(0, val)
}

#[cfg(target_arch = "wasm32")]
fn legacy_database(legacy_key: &str) -> Option<(&str, &str)> {
    legacy_key.strip_prefix(LEGACY_DB_PREFIX)?.split_once('/')
}

/// Deletes a migrated record, and its database once that holds nothing else.
#[cfg(target_arch = "wasm32")]
async fn retire_legacy_database(
    old: IndexedDbStore,
    name: &str,
    key: &str,
) -> Result<(), StorageError> {
    let deleted = old.delete(key).await;
    let empty = deleted.is_ok() && old.keys().await.is_ok_and(|keys| keys.is_empty());
    old.close();
    // Deleting the database also stops a tab still on the old version from saving into it.
    if empty && let Some(Ok(Some(factory))) = web_sys::window().map(|w| w.indexed_db()) {
        let _ = factory.delete_database(name);
    }
    Ok(deleted?)
}

#[cfg(target_arch = "wasm32")]
fn load_legacy_local_storage<T: StoreState>(legacy_keys: &[String]) -> Option<T> {
    let storage = web_sys::window()?.local_storage().ok().flatten()?;
    for key in legacy_keys {
        if let Ok(Some(content)) = storage.get_item(key)
            && let Ok(state) = decode_snapshot_str::<T>(&content)
        {
            return Some(state);
        }
    }
    None
}

#[cfg(target_arch = "wasm32")]
fn remove_legacy_local_storage<T: StoreState>(legacy_keys: &[String]) {
    let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
        return;
    };
    // Only what can be read: an unread key (say RON) may be the newer copy.
    for key in legacy_keys {
        if let Ok(Some(content)) = storage.get_item(key)
            && decode_snapshot_str::<T>(&content).is_ok()
        {
            let _ = storage.remove_item(key);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_if_exists(path: &Path) -> Result<(), StorageError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(StorageError::Io(e)),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn is_newer<T: StoreState>(content: &str) -> bool {
    serde_json::from_str::<VersionedSnapshot<serde_json::Value>>(content)
        .is_ok_and(|snapshot| snapshot.schema_version > T::SCHEMA)
}

#[cfg(not(target_arch = "wasm32"))]
fn load_migrated_atomic<T: StoreState>(path: &Path) -> Result<Option<T>, StorageError> {
    let bak = crate::companion_path(path, ".bak");
    let mut unreadable = None;
    for candidate in [path, bak.as_path()] {
        let read = match std::fs::read_to_string(candidate) {
            Ok(content) if is_newer::<T>(&content) => {
                return decode_snapshot_str(&content).map(Some);
            }
            Ok(content) => decode_snapshot_str::<T>(&content),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => Err(StorageError::Io(e)),
        };
        match read {
            Ok(state) => return Ok(Some(state)),
            Err(e) => {
                tracing::warn!("Failed to read state {}: {e}", candidate.display());
                unreadable.get_or_insert(e);
            }
        }
    }
    unreadable.map_or(Ok(None), Err)
}

#[cfg(not(target_arch = "wasm32"))]
fn legacy_candidates(dir: &Path, key: &str) -> Vec<PathBuf> {
    let safe = sanitize_key(key);
    let exact = dir.join(&safe);
    let with_ext = dir.join(format!("{safe}.json"));
    if exact == with_ext {
        vec![with_ext]
    } else {
        vec![with_ext, exact]
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn load_legacy_files<T: StoreState>(
    dir: &Path,
    legacy_keys: &[&str],
) -> Result<Option<T>, StorageError> {
    for &key in legacy_keys {
        for path in legacy_candidates(dir, key) {
            if let Ok(content) = std::fs::read_to_string(&path)
                && let Ok(state) = decode_snapshot_str::<T>(&content)
            {
                return Ok(Some(state));
            }
        }
    }
    Ok(None)
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_legacy_files<T: StoreState>(
    dir: &Path,
    legacy_keys: &[String],
) -> Result<(), StorageError> {
    for key in legacy_keys {
        for path in legacy_candidates(dir, key) {
            if std::fs::read_to_string(&path)
                .is_ok_and(|content| decode_snapshot_str::<T>(&content).is_ok())
            {
                remove_if_exists(&path)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod legacy_option_tests {
    use super::*;

    #[test]
    fn setting_keys_keeps_the_legacy_database() {
        let options = OpenOptions::new("app")
            .with_legacy_keys(["old"])
            .with_legacy_database("db", "key")
            .with_legacy_keys(["new"]);
        assert_eq!(
            options.legacy_keys,
            [format!("{LEGACY_DB_PREFIX}db/key"), "new".to_owned()]
        );
    }
}
