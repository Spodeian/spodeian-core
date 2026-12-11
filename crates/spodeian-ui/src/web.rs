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
    ctx.add_plugin(egui_web_accesskit::WebAccessKitPlugin::new(canvas_id));
    #[cfg(not(target_arch = "wasm32"))]
    let _ = canvas_id;
    ctx.add_plugin(egui_focus_recovery::FocusRecoveryPlugin::default());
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
