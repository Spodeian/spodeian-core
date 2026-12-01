//! Browser tests: code paths egui web apps run on startup.
#![cfg(target_arch = "wasm32")]

use spodeian_ui::ReactiveFramePacer;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

/// `std::time::Instant::now()` panics on wasm32; creating a pacer must not.
#[wasm_bindgen_test]
fn frame_pacer_starts_in_the_browser() {
    let pacer = ReactiveFramePacer::default();
    assert!(!pacer.is_idle());
}
