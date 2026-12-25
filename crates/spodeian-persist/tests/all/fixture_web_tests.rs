//! Browser IndexedDB + `localStorage` migration tests for real egui app save fixtures.
#![cfg(target_arch = "wasm32")]

use serde::{Deserialize, Serialize};
use spodeian_persist::{AppStore, StorageError, StoreState};
use std::collections::HashMap;
use wasm_bindgen_test::*;

fn unique(name: &str) -> String {
    format!("{name}-{}", (js_sys::Math::random() * 1e12) as u64)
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
            0 | 1 => Ok(Self {
                document: raw["raw_document_text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                sliders: serde_json::from_value(raw["slider_values"].clone())
                    .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?,
                plots: serde_json::from_value(raw["explicit_plots"].clone())
                    .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?,
            }),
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

#[wasm_bindgen_test]
async fn real_app_save_fixtures_migrate_to_indexeddb_in_browser() {
    let storage = web_sys::window().unwrap().local_storage().unwrap().unwrap();

    // Nested config and collection
    let weather_key = unique("serverless_template_app_state");
    let weather_id = unique("weather-app");
    storage
        .set_item(
            &weather_key,
            include_str!("../fixtures/weather_app_legacy.json"),
        )
        .unwrap();
    let (s, loaded) = AppStore::<WeatherMigratedState>::open(&weather_id, &[&weather_key])
        .await
        .unwrap();
    assert_eq!(loaded.unwrap().preset_titles, ["Sample Preset"]);
    assert!(storage.get_item(&weather_key).unwrap().is_some());
    s.close();
    let (s2, reloaded) = AppStore::<WeatherMigratedState>::open(&weather_id, &[])
        .await
        .unwrap();
    assert_eq!(reloaded.unwrap().precipitation_mm_h, 18.5);
    s2.close();

    // Flat keys
    let designer_key = unique("designer_app_session");
    let designer_id = unique("designer-app");
    storage
        .set_item(
            &designer_key,
            include_str!("../fixtures/designer_app_legacy.json"),
        )
        .unwrap();
    let (s, loaded) = AppStore::<DesignerMigratedState>::open(&designer_id, &[&designer_key])
        .await
        .unwrap();
    assert_eq!(
        loaded.unwrap().spec_name.as_deref(),
        Some("tiny-decoder-v1")
    );
    assert!(storage.get_item(&designer_key).unwrap().is_some());
    s.close();

    // Maps and lists
    let notebook_key = unique("notebook_app_session.json");
    let notebook_id = unique("notebook-app");
    storage
        .set_item(
            &notebook_key,
            include_str!("../fixtures/notebook_app_legacy.json"),
        )
        .unwrap();
    let (s, loaded) = AppStore::<NotebookMigratedState>::open(&notebook_id, &[&notebook_key])
        .await
        .unwrap();
    assert_eq!(loaded.unwrap().sliders.get("c"), Some(&-3.0));
    assert!(storage.get_item(&notebook_key).unwrap().is_some());
    s.close();

    // Revisited IPIP-NEO v1.6.2
    let ipip_key = unique("revisited_ipip_neo_state");
    let ipip_id = unique("ipip-neo");
    storage
        .set_item(&ipip_key, include_str!("../fixtures/ipip_neo_v1_6_2.json"))
        .unwrap();
    let (s, loaded) = AppStore::<IpipMigratedState>::open(&ipip_id, &[&ipip_key])
        .await
        .unwrap();
    let loaded = loaded.unwrap();
    assert!(loaded.dyslexia_friendly);
    assert_eq!((loaded.answered, loaded.total), (1, 2));
    assert!(storage.get_item(&ipip_key).unwrap().is_some());
    s.close();
}
