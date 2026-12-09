//! Browser integration tests for `spodeian_site::web::prefs`.
#![cfg(all(target_arch = "wasm32", feature = "web"))]

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_test::*;

use spodeian_site::manifest::SiteManifest;
use spodeian_site::prefs::{COOKIE_NAME, PREFS_EVENT, Preferences, storage_key};
use spodeian_site::web::{apply_for_site, apply_to_document, load_web, save_web};
use spodeian_tokens::{ColorblindMode, FontScale, MotionPreference, ThemeMode};

wasm_bindgen_test_configure!(run_in_browser);

fn clear_storage(id: &str) {
    let win = web_sys::window().expect("window");
    if let Ok(Some(ls)) = win.local_storage() {
        let _ = ls.remove_item(&storage_key(id));
    }
    if let Some(doc) = win.document()
        && let Some(html) = doc.dyn_ref::<web_sys::HtmlDocument>()
    {
        let _ = html.set_cookie(&format!("{COOKIE_NAME}=; Path=/; Max-Age=0"));
    }
}

#[wasm_bindgen_test]
fn save_and_load_web_round_trip_and_cookie_fallback() {
    let id = "p3g-test";
    clear_storage(id);

    let prefs = Preferences {
        theme: Some(ThemeMode::HighContrastLight),
        dyslexia: true,
        motion: Some(MotionPreference::Reduced),
        font_scale: FontScale::new(1.25),
        colorblind: ColorblindMode::Tritanopia,
    };

    save_web(id, &prefs, Some(""));
    assert_eq!(load_web(id), prefs);

    // Removing localStorage exercises the cookie fallback written above.
    let win = web_sys::window().expect("window");
    win.local_storage()
        .expect("ls")
        .expect("some ls")
        .remove_item(&storage_key(id))
        .expect("remove");
    assert_eq!(load_web(id), prefs);

    clear_storage(id);
}

#[wasm_bindgen_test]
fn apply_to_document_sets_attributes_font_scale_and_fires_event() {
    let win = web_sys::window().expect("window");
    let doc = win.document().expect("document");
    let root = doc.document_element().expect("documentElement");

    let fired: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let fired_clone = Rc::clone(&fired);
    let listener =
        Closure::<dyn FnMut(web_sys::CustomEvent)>::new(move |ev: web_sys::CustomEvent| {
            *fired_clone.borrow_mut() = ev.detail().as_string();
        });
    win.add_event_listener_with_callback(PREFS_EVENT, listener.as_ref().unchecked_ref())
        .expect("add listener");

    let prefs = Preferences {
        theme: Some(ThemeMode::Dark),
        dyslexia: true,
        motion: Some(MotionPreference::Reduced),
        font_scale: FontScale::new(1.5),
        colorblind: ColorblindMode::Protanopia,
    };
    apply_to_document(&prefs, ThemeMode::Light);

    assert_eq!(root.get_attribute("data-theme").as_deref(), Some("dark"));
    assert_eq!(root.get_attribute("data-dyslexia").as_deref(), Some("true"));
    assert_eq!(
        root.get_attribute("data-motion").as_deref(),
        Some("reduced")
    );
    assert_eq!(
        root.get_attribute("data-colorblind").as_deref(),
        Some("prot")
    );
    let html: &web_sys::HtmlElement = root.dyn_ref().expect("HtmlElement");
    let scale = html
        .style()
        .get_property_value("--font-scale")
        .expect("font-scale");
    assert_eq!(scale.trim(), "1.5");
    assert_eq!(fired.borrow().as_deref(), Some(prefs.encode().as_str()));

    win.remove_event_listener_with_callback(PREFS_EVENT, listener.as_ref().unchecked_ref())
        .expect("remove listener");
}

#[wasm_bindgen_test]
fn apply_for_site_falls_back_to_site_default_when_unchosen() {
    let site = SiteManifest {
        id: "site-default-check",
        default_theme: ThemeMode::HighContrastDark,
        ..SiteManifest::DEFAULTS
    };
    let win = web_sys::window().expect("window");
    let root = win
        .document()
        .expect("doc")
        .document_element()
        .expect("root");
    let prefs = Preferences::default();

    apply_for_site(&prefs, &site);

    let applied = root.get_attribute("data-theme").expect("data-theme");
    // In headless browsers without high-contrast media, site default supplies high-contrast.
    assert!(
        applied == "high-contrast-dark" || applied == "high-contrast-light",
        "unexpected theme: {applied}"
    );
}
