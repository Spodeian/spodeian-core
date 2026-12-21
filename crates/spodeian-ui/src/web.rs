//! The one call every egui app and surface makes for keyboard and screen-reader support, so
//! that a change in either library is a change here and not in each app.
//!
//! **Stability: Experimental** · **Contexts: browser | native**

/// Registers focus recovery, and in the browser mirrors the AccessKit tree into the page
/// beside the canvas with id `canvas_id`. Call once, from eframe's app creator.
///
/// The app's `eframe` also needs its `accesskit` feature.
pub fn install_accesskit(ctx: &egui::Context, canvas_id: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        ctx.add_plugin(egui_web_accesskit::WebAccessKitPlugin::new(canvas_id));
        name_text_box(canvas_id);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = canvas_id;
    ctx.add_plugin(egui_focus_recovery::FocusRecoveryPlugin::default());
}

/// eframe adds a hidden text box after the canvas for keyboard input, before it creates the
/// app, and gives it no name.
#[cfg(target_arch = "wasm32")]
fn name_text_box(canvas_id: &str) {
    let input = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(canvas_id))
        .and_then(|canvas| canvas.next_element_sibling())
        .filter(|next| next.tag_name() == "INPUT");
    if let Some(input) = input {
        // Failing to label must not stop the app.
        let _ = input.set_attribute("aria-label", "Text entry");
    }
}

#[cfg(all(target_arch = "wasm32", feature = "surface"))]
thread_local! {
    static SURFACES: std::cell::RefCell<std::collections::BTreeMap<String, egui::Context>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

#[cfg(all(target_arch = "wasm32", feature = "surface"))]
fn release_ctx(ctx: &egui::Context) -> bool {
    if egui::Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer().is_some()) {
        return false;
    }
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    ctx.request_repaint();
    true
}

/// Drops egui's keyboard focus for the surface mounted on `canvas_id`. Answers `false`, and
/// keeps focus, while a popup or modal is open.
#[cfg(all(target_arch = "wasm32", feature = "surface"))]
#[wasm_bindgen::prelude::wasm_bindgen]
#[must_use]
pub fn release_focus_for(canvas_id: &str) -> bool {
    SURFACES.with(|surfaces| surfaces.borrow().get(canvas_id).is_none_or(release_ctx))
}

/// Exported by every surface module, for the page's loader: drops egui's keyboard focus so
/// the page can take it. Answers `false`, and keeps focus, while a popup or modal is open.
#[cfg(all(target_arch = "wasm32", feature = "surface"))]
#[wasm_bindgen::prelude::wasm_bindgen]
#[must_use]
pub fn release_focus() -> bool {
    SURFACES.with(|surfaces| {
        let mut all_released = true;
        for ctx in surfaces.borrow().values() {
            if !release_ctx(ctx) {
                all_released = false;
            }
        }
        all_released
    })
}

/// Runs `ui` on the canvas with id `canvas_id`, which an `EguiSurface` placed in a page. It
/// follows the visitor's preferences, including changes made with the page's own controls.
///
/// Call it from the surface crate's exported `start(canvas_id)`.
#[cfg(all(target_arch = "wasm32", feature = "surface"))]
pub async fn run_surface(
    canvas_id: String,
    site: &'static spodeian_site::manifest::SiteManifest,
    mut ui: impl FnMut(&mut egui::Ui) + 'static,
) -> Result<(), wasm_bindgen::JsValue> {
    use std::{cell::Cell, rc::Rc};
    use wasm_bindgen::{JsCast as _, closure::Closure};

    struct Surface<F>(F);
    impl<F: FnMut(&mut egui::Ui)> eframe::App for Surface<F> {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            (self.0)(ui);
        }
    }

    let window = web_sys::window().ok_or("no window")?;
    let canvas = window
        .document()
        .and_then(|d| d.get_element_by_id(&canvas_id))
        .ok_or("no canvas")?
        .dyn_into::<web_sys::HtmlCanvasElement>()?;
    let host = canvas.parent_element().ok_or("the canvas has no parent")?;
    let events = host.clone();
    eframe::WebRunner::new()
        .start(
            canvas,
            eframe::WebOptions::default(),
            Box::new(move |cc| {
                install_accesskit(&cc.egui_ctx, &canvas_id);
                SURFACES.with(|surfaces| {
                    surfaces
                        .borrow_mut()
                        .insert(canvas_id.clone(), cc.egui_ctx.clone());
                });
                let changed = Rc::new(Cell::new(true));
                let ctx = cc.egui_ctx.clone();
                let flag = changed.clone();
                let listener = Closure::<dyn FnMut()>::new(move || {
                    flag.set(true);
                    // egui draws only when asked.
                    ctx.request_repaint();
                });
                window
                    .add_event_listener_with_callback(
                        spodeian_site::prefs::PREFS_EVENT,
                        listener.as_ref().unchecked_ref(),
                    )
                    .map_err(|e| format!("{e:?}"))?;
                // A message from the page needs a frame too.
                let ctx = cc.egui_ctx.clone();
                let message = Closure::<dyn FnMut()>::new(move || ctx.request_repaint());
                events
                    .add_event_listener_with_callback(
                        spodeian_site::web::bridge::EVENT,
                        message.as_ref().unchecked_ref(),
                    )
                    .map_err(|e| format!("{e:?}"))?;
                message.forget();
                // Lives as long as the page.
                listener.forget();
                let mut prefs = spodeian_site::prefs::Preferences::default();
                Ok(Box::new(Surface(move |root: &mut egui::Ui| {
                    if changed.take() {
                        prefs = spodeian_site::web::prefs::load_web(site.id);
                    }
                    crate::site::apply_prefs(root.ctx(), site, &prefs);
                    egui::CentralPanel::default().show(root, |panel| ui(panel));
                })))
            }),
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn focus_recovery_is_registered() {
        let ctx = egui::Context::default();
        super::install_accesskit(&ctx, "canvas");
        let registered = ctx.with_plugin(|_: &mut egui_focus_recovery::FocusRecoveryPlugin| ());
        assert!(registered.is_some());
    }
}
