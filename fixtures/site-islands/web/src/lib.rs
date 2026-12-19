//! Hydrates the islands of a pre-rendered page.

/// Called by Leptos's island loader before it walks the page.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    // Naming the crate keeps its island exports in the bundle.
    #[allow(unused_imports)]
    use app::App;
    console_error_panic_hook::set_once();
    leptos::mount::hydrate_islands();
}
