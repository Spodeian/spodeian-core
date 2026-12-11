//! Browser DOM, storage and preference helpers.
//!
//! **Stability: Experimental**
//!
//! **Contexts: browser**

/// Browser preference storage, system detection and document application.
///
/// **Stability: Experimental** · **Contexts: browser**
pub mod prefs {
    use crate::manifest::SiteManifest;
    use crate::prefs::{Preferences, SystemPreferences, ThemeMode};

    #[cfg(target_arch = "wasm32")]
    use crate::prefs::{COOKIE_NAME, MotionPreference, PREFS_EVENT, colorblind_str, storage_key};

    #[cfg(target_arch = "wasm32")]
    fn media_matches(window: &web_sys::Window, query: &str) -> bool {
        window
            .match_media(query)
            .ok()
            .flatten()
            .is_some_and(|list| list.matches())
    }

    #[cfg(target_arch = "wasm32")]
    fn read_cookie(document: &web_sys::Document) -> Option<String> {
        use wasm_bindgen::JsCast;

        let html = document.dyn_ref::<web_sys::HtmlDocument>()?;
        let cookies = html.cookie().ok()?;
        let prefix = format!("{COOKIE_NAME}=");
        cookies.split(';').find_map(|entry| {
            let trimmed = entry.trim();
            trimmed.strip_prefix(&prefix).map(str::to_owned)
        })
    }

    /// Reads the browser's `prefers-color-scheme`, contrast and reduced-motion media queries.
    ///
    /// **Stability: Experimental** · **Contexts: browser**
    #[must_use]
    pub fn system_preferences() -> SystemPreferences {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(window) = web_sys::window() else {
                return SystemPreferences::default();
            };
            let dark = if media_matches(&window, "(prefers-color-scheme: dark)") {
                Some(true)
            } else if media_matches(&window, "(prefers-color-scheme: light)") {
                Some(false)
            } else {
                None
            };
            let high_contrast = media_matches(&window, "(prefers-contrast: more)")
                || media_matches(&window, "(forced-colors: active)");
            let reduced_motion = media_matches(&window, "(prefers-reduced-motion: reduce)");
            SystemPreferences {
                dark,
                high_contrast,
                reduced_motion,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            SystemPreferences::default()
        }
    }

    /// Loads saved preferences for site `id` from `localStorage`, falling back to `sk-prefs`.
    ///
    /// **Stability: Experimental** · **Contexts: browser**
    #[must_use]
    pub fn load_web(id: &str) -> Preferences {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(window) = web_sys::window() else {
                return Preferences::default();
            };
            let key = storage_key(id);
            if let Ok(Some(storage)) = window.local_storage()
                && let Ok(Some(raw)) = storage.get_item(&key)
            {
                return Preferences::decode(&raw);
            }
            if let Some(document) = window.document()
                && let Some(raw) = read_cookie(&document)
            {
                return Preferences::decode(&raw);
            }
            Preferences::default()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = id;
            Preferences::default()
        }
    }

    /// Saves `prefs` to `localStorage` under `{id}.prefs` and optionally to the `sk-prefs` cookie.
    ///
    /// **Stability: Experimental** · **Contexts: browser**
    pub fn save_web(id: &str, prefs: &Preferences, cookie_domain: Option<&str>) {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;

            let Some(window) = web_sys::window() else {
                return;
            };
            let key = storage_key(id);
            let encoded = prefs.encode();
            if let Ok(Some(storage)) = window.local_storage() {
                let _ = storage.set_item(&key, &encoded);
            }
            if let Some(domain) = cookie_domain
                && let Some(document) = window.document()
                && let Some(html) = document.dyn_ref::<web_sys::HtmlDocument>()
            {
                let _ = html.set_cookie(&prefs.cookie_string(domain));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (id, prefs, cookie_domain);
        }
    }

    /// Applies `prefs` to `document.documentElement` (`data-*` and `--font-scale`) and dispatches `sk-prefs`.
    ///
    /// **Stability: Experimental** · **Contexts: browser**
    pub fn apply_to_document(prefs: &Preferences, default_theme: ThemeMode) {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::{JsCast, JsValue};

            let Some(window) = web_sys::window() else {
                return;
            };
            let Some(document) = window.document() else {
                return;
            };
            let Some(root) = document.document_element() else {
                return;
            };
            let sys = system_preferences();
            let theme = prefs.theme_for(sys, default_theme).as_str();
            let motion = match prefs.motion_for(sys) {
                MotionPreference::Reduced => "reduced",
                MotionPreference::Full => "full",
            };
            let dyslexia = if prefs.dyslexia { "true" } else { "false" };
            let colorblind = colorblind_str(prefs.colorblind);
            let scale = prefs.font_scale.value().to_string();

            let _ = root.set_attribute("data-theme", theme);
            let _ = root.set_attribute("data-dyslexia", dyslexia);
            let _ = root.set_attribute("data-motion", motion);
            let _ = root.set_attribute("data-colorblind", colorblind);
            if let Some(html) = root.dyn_ref::<web_sys::HtmlElement>() {
                let _ = html.style().set_property("--font-scale", &scale);
            }

            let init = web_sys::CustomEventInit::new();
            init.set_bubbles(true);
            init.set_detail(&JsValue::from_str(&prefs.encode()));
            if let Ok(event) = web_sys::CustomEvent::new_with_event_init_dict(PREFS_EVENT, &init) {
                let _ = window.dispatch_event(&event);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (prefs, default_theme);
        }
    }

    /// Convenience wrapper around [`apply_to_document`] using `site.default_theme`.
    ///
    /// **Stability: Experimental** · **Contexts: browser**
    pub fn apply_for_site(prefs: &Preferences, site: &SiteManifest) {
        apply_to_document(prefs, site.default_theme);
    }
}

pub use prefs::{apply_for_site, apply_to_document, load_web, save_web, system_preferences};

/// Accounts in the browser.
///
/// **Stability: Experimental** · **Contexts: browser**
#[cfg(target_arch = "wasm32")]
pub mod accounts {
    use wasm_bindgen::prelude::wasm_bindgen;

    #[wasm_bindgen(module = "/src/forget.js")]
    extern "C" {
        /// Call after signing out, so a shared computer keeps nothing of the account's.
        #[wasm_bindgen(catch, js_name = forgetAccount)]
        pub async fn forget_account(site: &str, user: &str) -> Result<(), wasm_bindgen::JsValue>;
    }
}
