#![cfg(not(target_arch = "wasm32"))]

use serde::{Deserialize, Serialize};
use spodeian_persist::{
    KeyValueStorage, StateMigrator, StorageBackend, StorageError, VersionedSnapshot,
    load_state_atomic_file, load_state_multi_tier_keys, save_state_atomic_file,
    save_state_multi_tier,
};
use std::collections::HashMap;
use tempfile::tempdir;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SampleState {
    name: String,
    count: u32,
}

#[test]
fn test_versioned_snapshot_roundtrip_and_raw_fallback() {
    let original = SampleState {
        name: "spodeian".into(),
        count: 42,
    };

    let encoded = StateMigrator::serialize_versioned(&original, 3, 1234.5).unwrap();
    let envelope: VersionedSnapshot<SampleState> = serde_json::from_str(&encoded).unwrap();
    assert_eq!(envelope.schema_version, 3);
    assert_eq!(envelope.timestamp, 1234.5);
    assert_eq!(envelope.payload, original);

    let decoded: SampleState = StateMigrator::deserialize_versioned_or_raw(&encoded).unwrap();
    assert_eq!(decoded, original);

    let legacy_raw = r#"{"name":"legacy","count":7}"#;
    let decoded_legacy: SampleState =
        StateMigrator::deserialize_versioned_or_raw(legacy_raw).unwrap();
    assert_eq!(
        decoded_legacy,
        SampleState {
            name: "legacy".into(),
            count: 7,
        }
    );

    let custom: SampleState = StateMigrator::deserialize_with_fallback("alt:99", |raw| {
        let count = raw
            .strip_prefix("alt:")
            .ok_or_else(|| StorageError::DeserializationFailed("missing prefix".into()))?
            .parse::<u32>()
            .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
        Ok(SampleState {
            name: "alt".into(),
            count,
        })
    })
    .unwrap();
    assert_eq!(
        custom,
        SampleState {
            name: "alt".into(),
            count: 99,
        }
    );

    assert!(matches!(
        StateMigrator::deserialize_versioned_or_raw::<SampleState>("   "),
        Err(StorageError::EmptyContent)
    ));
}

#[test]
fn test_atomic_file_save_and_corrupt_primary_backup_recovery() {
    let dir = tempdir().unwrap();
    let save_path = dir.path().join("app.state.json");
    let bak_path = dir.path().join("app.state.json.bak");

    let first = SampleState {
        name: "first".into(),
        count: 1,
    };
    save_state_atomic_file(&save_path, &first, 1, 10.0).unwrap();
    assert!(save_path.exists());
    assert!(!bak_path.exists());

    let second = SampleState {
        name: "second".into(),
        count: 2,
    };
    save_state_atomic_file(&save_path, &second, 1, 20.0).unwrap();
    assert!(bak_path.exists());
    assert_eq!(
        load_state_atomic_file::<SampleState>(&save_path),
        Some(second)
    );

    // Corrupt primary save and verify .bak (first) is restored.
    std::fs::write(&save_path, "{corrupt json").unwrap();
    assert_eq!(
        load_state_atomic_file::<SampleState>(&save_path),
        Some(first)
    );
}

#[test]
fn test_key_value_multi_tier_priority_and_native_fallback() {
    let dir = tempdir().unwrap();
    let disk_path = dir.path().join("nested").join("session.json");

    let mut kv: HashMap<String, String> = HashMap::new();
    let primary_state = SampleState {
        name: "primary".into(),
        count: 10,
    };
    let legacy_state = SampleState {
        name: "legacy".into(),
        count: 5,
    };
    kv.set_string(
        "app_v2",
        StateMigrator::serialize_versioned(&primary_state, 2, 100.0).unwrap(),
    );
    kv.set_string("app_v1", serde_json::to_string(&legacy_state).unwrap());

    let loaded = load_state_multi_tier_keys::<SampleState>(
        Some(&kv),
        &["app_v2", "app_v1"],
        Some(&disk_path),
    );
    assert_eq!(loaded, Some(primary_state));

    let fallback_loaded = load_state_multi_tier_keys::<SampleState>(
        Some(&kv),
        &["missing_key", "app_v1"],
        Some(&disk_path),
    );
    assert_eq!(fallback_loaded, Some(legacy_state));

    // Verify native save_state_multi_tier routes to NativeCas when no disk path is supplied,
    // and to DiskFile when disk_fallback_path is supplied.
    let cas_backend = save_state_multi_tier(
        "cas_only",
        r#"{"name":"cas","count":11}"#,
        "spodeian_persist_test",
        None,
    )
    .unwrap();
    assert_eq!(cas_backend, StorageBackend::NativeCas);

    let disk_payload = StateMigrator::serialize_versioned(
        &SampleState {
            name: "disk".into(),
            count: 22,
        },
        2,
        200.0,
    )
    .unwrap();
    let disk_backend = save_state_multi_tier(
        "disk_key",
        &disk_payload,
        "spodeian_persist_test",
        Some(&disk_path),
    )
    .unwrap();
    assert_eq!(disk_backend, StorageBackend::DiskFile);

    let restored_from_disk =
        load_state_multi_tier_keys::<SampleState>(None, &["disk_key"], Some(&disk_path));
    assert_eq!(
        restored_from_disk,
        Some(SampleState {
            name: "disk".into(),
            count: 22,
        })
    );
}

#[test]
fn native_cas_saves_replace_instead_of_accumulating() {
    let ns = format!("spodeian_persist_gc_test_{}", std::process::id());
    let dir = std::env::temp_dir().join(&ns);
    let _ = std::fs::remove_dir_all(&dir);
    let files = || {
        std::fs::read_dir(&dir)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().is_file())
            .count()
    };
    for count in 0..3 {
        let json = format!(r#"{{"name":"s","count":{count}}}"#);
        assert_eq!(
            save_state_multi_tier("state", &json, &ns, None).unwrap(),
            StorageBackend::NativeCas
        );
    }
    // Superseded saves younger than the grace period are kept for now...
    assert_eq!(files(), 3);
    let old = std::time::SystemTime::now() - spodeian_cache::GARBAGE_GRACE * 2;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
    }
    // ...and the next save sweeps them, leaving only the current state.
    save_state_multi_tier("state", r#"{"name":"s","count":9}"#, &ns, None).unwrap();
    assert_eq!(files(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_stack_is_bounded_and_a_new_edit_drops_redo() {
    let mut stack = spodeian_persist::UndoStack::new(2);
    assert!(!stack.can_undo() && !stack.can_redo());
    assert_eq!((stack.undo(0), stack.redo(0)), (None, None));
    for state in [1, 2, 3] {
        stack.push(state);
    }
    assert_eq!(stack.undo_len(), 2);
    assert_eq!(stack.undo(4), Some(3));
    assert_eq!((stack.can_redo(), stack.redo_len()), (true, 1));
    assert_eq!(stack.redo(3), Some(4));
    stack.undo(4);
    stack.push(9);
    assert_eq!(stack.redo_len(), 0);
    stack.clear();
    assert!(!stack.can_undo());

    // A history of 0 still keeps one step, and the default is usable.
    let mut one = spodeian_persist::UndoStack::new(0);
    one.push(1);
    one.push(2);
    assert_eq!(one.undo_len(), 1);
    assert_eq!(spodeian_persist::UndoStack::<u8>::default().undo_len(), 0);
}

#[test]
fn backends_name_themselves_and_native_diagnostics_report_disk() {
    use StorageBackend::*;
    let all = [
        LocalStorage,
        IndexedDb,
        CacheApi,
        NativeCas,
        DiskFile,
        MemoryOnly,
    ];
    let labels: std::collections::HashSet<_> = all.iter().map(|b| b.label_with_icon()).collect();
    assert_eq!(labels.len(), all.len());
    for backend in all {
        assert!(backend.label_with_icon().starts_with(backend.icon()));
        assert!(backend.label_with_icon().ends_with(backend.label()));
    }

    let diagnostics = spodeian_persist::query_storage_diagnostics();
    assert_eq!(diagnostics.backend, DiskFile);
    assert_eq!(diagnostics.is_persisted, Some(true));
    assert_eq!(
        diagnostics.memory_capacity_limit,
        spodeian_persist::MEMORY_WORKING_SET_LIMIT
    );
    // Browser hooks: nothing to do natively, and no panic.
    spodeian_persist::request_persistent_storage();
    spodeian_persist::trigger_pwa_install();
    spodeian_persist::set_screen_wake_lock(true);
}

#[test]
fn unreadable_content_is_reported_and_never_returned() {
    let error = StateMigrator::deserialize_with_fallback::<SampleState, _>("nonsense", |_| {
        Err(StorageError::DeserializationFailed(
            "no legacy reader".into(),
        ))
    })
    .unwrap_err();
    assert!(error.to_string().contains("no legacy reader"));
    assert!(matches!(
        StateMigrator::deserialize_with_fallback::<SampleState, _>(" ", |_| Err(
            StorageError::EmptyContent
        )),
        Err(StorageError::EmptyContent)
    ));

    let mut kv: HashMap<String, String> = HashMap::new();
    kv.set_string("bad", "{not json".into());
    assert_eq!(
        load_state_multi_tier_keys::<SampleState>(Some(&kv), &["bad"], None),
        None
    );

    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    assert_eq!(load_state_atomic_file::<SampleState>(&path), None);
    std::fs::write(&path, "{broken").unwrap();
    std::fs::write(dir.path().join("state.json.bak"), "{also broken").unwrap();
    assert_eq!(load_state_atomic_file::<SampleState>(&path), None);
}

#[test]
fn durable_saves_go_to_the_app_data_folder_or_the_given_file() {
    use spodeian_persist::{resolve_app_data_dir, save_state_durable_multi_tier};
    let slug = format!("persist test {}", std::process::id());
    let app_dir = resolve_app_data_dir(&slug);
    // The slug is made safe for a folder name.
    assert!(app_dir.ends_with(format!("persist_test_{}", std::process::id())));
    assert!(resolve_app_data_dir("").ends_with("app"));

    assert_eq!(
        save_state_durable_multi_tier("k", "{}", &slug, None).unwrap(),
        StorageBackend::NativeCas
    );
    assert!(app_dir.is_dir());
    std::fs::remove_dir_all(&app_dir).unwrap();

    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    assert_eq!(
        save_state_durable_multi_tier("k", "{}", &slug, Some(&path)).unwrap(),
        StorageBackend::DiskFile
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
}

#[test]
fn a_store_that_cannot_be_written_reports_memory_only() {
    // A file where the content store's folder should be.
    let name = format!("spodeian_persist_blocked_{}", std::process::id());
    let blocker = std::env::temp_dir().join(&name);
    std::fs::write(&blocker, "in the way").unwrap();
    let backend = save_state_multi_tier("k", "{}", &name, None).unwrap();
    std::fs::remove_file(&blocker).unwrap();
    assert_eq!(backend, StorageBackend::MemoryOnly);
}

#[test]
fn profile_bundles_refuse_damaged_input() {
    use spodeian_persist::{StorageQuotaInfo, export_profile_blob, import_profile_blob};
    let quota = StorageQuotaInfo {
        usage_bytes: 5,
        quota_bytes: 0,
        persisted: None,
    };
    assert_eq!((quota.available_bytes(), quota.usage_ratio()), (0, 0.0));

    let blob = export_profile_blob(
        &SampleState {
            name: "p".into(),
            count: 1,
        },
        &[],
        7,
    )
    .unwrap();
    let import = |bytes: &[u8]| import_profile_blob::<SampleState>(bytes);
    assert!(import(&blob).is_ok());
    assert!(matches!(import(b""), Err(StorageError::EmptyContent)));
    assert!(import(b"SPOD").unwrap_err().to_string().contains("magic"));
    assert!(import(b"SPODPROF{").is_err());

    let text = String::from_utf8(blob).unwrap();
    let newer = text.replacen("\"schema_version\":1", "\"schema_version\":99", 1);
    assert!(
        import(newer.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("schema version 99")
    );
    let tampered = text.replace("\\\"count\\\":1", "\\\"count\\\":2");
    assert_ne!(tampered, text);
    assert!(
        import(tampered.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("integrity")
    );
    // Intact, but not the shape asked for.
    assert!(import_profile_blob::<Vec<u8>>(text.as_bytes()).is_err());
}

#[test]
fn a_commit_history_with_no_intact_ancestor_is_an_error() {
    use spodeian_persist::{CommitBody, DagCommitStore, DagError, HealOutcome};
    let apply = |state: &u32, delta: &u32| state + delta;
    let mut dag: DagCommitStore<u32, u32> = DagCommitStore::default();
    assert_eq!(dag.keyframe_interval, 16);
    assert_eq!(dag.branch_head("main"), None);
    assert!(matches!(
        dag.checkout_or_heal("missing", apply),
        Err(DagError::NoIntactAncestor(_))
    ));

    for (id, total, delta) in [("a", 1, 1), ("b", 3, 2), ("c", 6, 3)] {
        dag.append_commit("main", id, total, delta).unwrap();
    }
    assert_eq!(dag.branch_head("main"), Some("c"));
    // Two damaged commits in a row: recovery walks past both.
    dag.get_node_mut("b").unwrap().crc32 ^= 1;
    dag.get_node_mut("c").unwrap().crc32 ^= 1;
    assert!(matches!(
        dag.checkout_or_heal("c", apply).unwrap(),
        HealOutcome::HealedFromAncestor { state: 1, ref recovered_id, .. } if recovered_id == "a"
    ));
    dag.get_node_mut("a").unwrap().body = CommitBody::Keyframe(100);
    assert!(matches!(
        dag.checkout_or_heal("c", apply),
        Err(DagError::NoIntactAncestor(_))
    ));
}

mod proptests {
    use proptest::prelude::*;
    use serde::{Deserialize, Serialize};
    use spodeian_persist::StateMigrator;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct PropPayload {
        count: u64,
        label: String,
        enabled: bool,
    }

    proptest! {
        #[test]
        fn state_migrator_versioned_round_trip(
            schema_version in any::<u32>(),
            timestamp in -1e12f64..=1e12f64,
            count in any::<u64>(),
            label in ".*",
            enabled in any::<bool>(),
        ) {
            let payload = PropPayload { count, label, enabled };
            let json = StateMigrator::serialize_versioned(&payload, schema_version, timestamp)
                .expect("serialize_versioned");
            let decoded: PropPayload =
                StateMigrator::deserialize_versioned_or_raw(&json).expect("deserialize");
            prop_assert_eq!(decoded, payload);
        }

        #[test]
        fn state_migrator_fallback_never_panics(s in ".*") {
            let _ = StateMigrator::deserialize_with_fallback::<PropPayload, _>(&s, |_| {
                Err(spodeian_persist::StorageError::DeserializationFailed(
                    "fallback failed".into(),
                ))
            });
        }
    }
}
