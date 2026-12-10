//! Hydrates the pre-rendered page.

/// Called by the loader in each page's head.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    console_error_panic_hook::set_once();
    let path = leptos::prelude::window()
        .location()
        .pathname()
        .unwrap_or_default();
    leptos::mount::hydrate_body(move || leptos::view! { <app::App path=path.clone() /> });
}
