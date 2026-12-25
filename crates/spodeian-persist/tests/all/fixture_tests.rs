#![cfg(not(target_arch = "wasm32"))]

use serde::{Deserialize, Serialize};
use spodeian_persist::{AppStore, StorageError, StoreState, VersionedSnapshot};
use std::collections::HashMap;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use tempfile::tempdir;

fn block_on<F: Future>(fut: F) -> F::Output {
    let mut fut = pin!(fut);
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(out) => out,
        Poll::Pending => panic!("native fixture test future must resolve synchronously"),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct WeatherMigratedState {
    theme: String,
    preset_titles: Vec<String>,
    precipitation_mm_h: f64,
}

impl StoreState for WeatherMigratedState {
    const SCHEMA: u32 = 2;

    fn migrate(from_schema: u32, raw: serde_json::Value) -> Result<Self, StorageError> {
        match from_schema {
            2 => serde_json::from_value(raw)
                .map_err(|e| StorageError::DeserializationFailed(e.to_string())),
            0 | 1 => Ok(Self {
                theme: raw["config"]["theme"].as_str().unwrap_or("Dark").to_owned(),
                preset_titles: raw["collection"]["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item["title"].as_str().map(str::to_owned))
                    .collect(),
                precipitation_mm_h: raw["weather"]["precipitation_mm_h"].as_f64().unwrap_or(0.0),
            }),
            other => Err(StorageError::DeserializationFailed(format!(
                "unsupported schema {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DesignerMigratedState {
    theme: String,
    active_page: String,
    spec_name: Option<String>,
    bottom_dock_visible: bool,
}

impl StoreState for DesignerMigratedState {
    const SCHEMA: u32 = 2;

    fn migrate(from_schema: u32, raw: serde_json::Value) -> Result<Self, StorageError> {
        match from_schema {
            2 => serde_json::from_value(raw)
                .map_err(|e| StorageError::DeserializationFailed(e.to_string())),
            0 | 1 => Ok(Self {
                theme: raw["theme"].as_str().unwrap_or("Dark").to_owned(),
                active_page: raw["active_page"].as_str().unwrap_or("Designer").to_owned(),
                spec_name: raw["saved_spec"]["name"].as_str().map(str::to_owned),
                bottom_dock_visible: raw["bottom_dock_visible"].as_bool().unwrap_or(true),
            }),
            other => Err(StorageError::DeserializationFailed(format!(
                "unsupported schema {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct NotebookMigratedState {
    document: String,
    sliders: HashMap<String, f64>,
    plots: Vec<String>,
}

impl StoreState for NotebookMigratedState {
    const SCHEMA: u32 = 2;

    fn migrate(from_schema: u32, raw: serde_json::Value) -> Result<Self, StorageError> {
        match from_schema {
            2 => serde_json::from_value(raw)
                .map_err(|e| StorageError::DeserializationFailed(e.to_string())),
            0 | 1 => {
                let sliders = serde_json::from_value(raw["slider_values"].clone())
                    .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
                let plots = serde_json::from_value(raw["explicit_plots"].clone())
                    .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
                Ok(Self {
                    document: raw["raw_document_text"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    sliders,
                    plots,
                })
            }
            other => Err(StorageError::DeserializationFailed(format!(
                "unsupported schema {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct IpipMigratedState {
    theme: String,
    dyslexia_friendly: bool,
    answered: usize,
    total: usize,
    snapshot_ids: Vec<String>,
}

impl StoreState for IpipMigratedState {
    const SCHEMA: u32 = 2;

    fn migrate(from_schema: u32, raw: serde_json::Value) -> Result<Self, StorageError> {
        match from_schema {
            2 => serde_json::from_value(raw)
                .map_err(|e| StorageError::DeserializationFailed(e.to_string())),
            0 | 1 => {
                let questions = raw["questionnaire"]["questions"]
                    .as_array()
                    .ok_or_else(|| {
                        StorageError::DeserializationFailed("questions missing".into())
                    })?;
                let answered = questions
                    .iter()
                    .filter(|q| !q["response"].is_null())
                    .count();
                let snapshot_ids = raw["profile_history"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s["id"].as_str().map(str::to_owned))
                    .collect();
                Ok(Self {
                    theme: raw["config"]["theme"].as_str().unwrap_or("Dark").to_owned(),
                    dyslexia_friendly: raw["config"]["dyslexia_friendly"]
                        .as_bool()
                        .unwrap_or(false),
                    answered,
                    total: questions.len(),
                    snapshot_ids,
                })
            }
            other => Err(StorageError::DeserializationFailed(format!(
                "unsupported schema {other}"
            ))),
        }
    }
}

#[test]
fn real_app_save_fixtures_load_and_migrate_on_native() {
    // Nested config and collection
    {
        let dir = tempdir().unwrap();
        let legacy = dir.path().join("serverless_template_app_state.json");
        std::fs::write(&legacy, include_str!("../fixtures/weather_app_legacy.json")).unwrap();
        let (store, loaded) = block_on(AppStore::<WeatherMigratedState>::open_in_dir(
            dir.path(),
            "weather-app",
            &["serverless_template_app_state", "app"],
        ))
        .unwrap();
        assert_eq!(
            loaded,
            Some(WeatherMigratedState {
                theme: "Dark".into(),
                preset_titles: vec!["Sample Preset".into()],
                precipitation_mm_h: 18.5,
            })
        );
        assert!(legacy.exists(), "the original stays for a rollback");
        let saved: VersionedSnapshot<WeatherMigratedState> =
            serde_json::from_str(&std::fs::read_to_string(store.primary_path()).unwrap()).unwrap();
        assert_eq!(saved.schema_version, 2);
    }

    // Flat keys
    {
        let dir = tempdir().unwrap();
        let legacy = dir.path().join("designer_app_session.json");
        std::fs::write(
            &legacy,
            include_str!("../fixtures/designer_app_legacy.json"),
        )
        .unwrap();
        let (_, loaded) = block_on(AppStore::<DesignerMigratedState>::open_in_dir(
            dir.path(),
            "designer-app",
            &["designer_app_session", "app"],
        ))
        .unwrap();
        assert_eq!(
            loaded,
            Some(DesignerMigratedState {
                theme: "Light".into(),
                active_page: "Designer".into(),
                spec_name: Some("tiny-decoder-v1".into()),
                bottom_dock_visible: false,
            })
        );
        assert!(legacy.exists(), "the original stays for a rollback");
    }

    // Maps and lists
    {
        let dir = tempdir().unwrap();
        let legacy = dir.path().join("notebook_app_session.json");
        std::fs::write(
            &legacy,
            include_str!("../fixtures/notebook_app_legacy.json"),
        )
        .unwrap();
        let (_, loaded) = block_on(AppStore::<NotebookMigratedState>::open_in_dir(
            dir.path(),
            "notebook-app",
            &["notebook_app_session.json"],
        ))
        .unwrap();
        let loaded = loaded.unwrap();
        assert_eq!(loaded.sliders.get("a"), Some(&2.0));
        assert_eq!(loaded.plots, vec!["f(x)".to_owned()]);
        assert!(legacy.exists(), "the original stays for a rollback");
    }

    // Revisited IPIP-NEO v1.6.2 VersionedSnapshot
    {
        let dir = tempdir().unwrap();
        let legacy = dir.path().join("revisited_ipip_neo_state.json");
        std::fs::write(&legacy, include_str!("../fixtures/ipip_neo_v1_6_2.json")).unwrap();
        let (mut store, loaded) = block_on(AppStore::<IpipMigratedState>::open_in_dir(
            dir.path(),
            "ipip-neo",
            &["revisited_ipip_neo_state", "app"],
        ))
        .unwrap();
        assert_eq!(
            loaded,
            Some(IpipMigratedState {
                theme: "HighContrastDark".into(),
                dyslexia_friendly: true,
                answered: 1,
                total: 2,
                snapshot_ids: vec!["snap-1-baseline".into()],
            })
        );
        assert!(legacy.exists(), "the original stays for a rollback");
        let saved: VersionedSnapshot<IpipMigratedState> =
            serde_json::from_str(&std::fs::read_to_string(store.primary_path()).unwrap()).unwrap();
        assert_eq!(saved.schema_version, 2);

        block_on(store.reset()).unwrap();
        assert!(!legacy.exists(), "cleared answers must not come back");
        let (_, reopened) = block_on(AppStore::<IpipMigratedState>::open_in_dir(
            dir.path(),
            "ipip-neo",
            &["revisited_ipip_neo_state", "app"],
        ))
        .unwrap();
        assert_eq!(reopened, None);
    }
}
