//! One test binary for the crate: each old `tests/*.rs` file is a module, so cargo builds and links once.

#[cfg(target_arch = "wasm32")]
wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

mod pipeline;
mod published;
mod validate;
mod web_prefs_tests;
mod xtask;
