//! A one-button egui app on its own path, with the accessibility bridge every surface registers.

#[cfg(target_arch = "wasm32")]
mod app {
    use eframe::egui;
    use eframe::wasm_bindgen::JsCast as _;

    #[derive(Default)]
    struct Planner {
        pots: u32,
    }

    impl eframe::App for Planner {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Glaze planner");
                if ui.button("Add a pot").clicked() {
                    self.pots += 1;
                }
                ui.label(format!("Pots: {}", self.pots));
            });
        }
    }

    pub fn start() {
        wasm_bindgen_futures::spawn_local(async {
            let canvas = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.get_element_by_id("egui_canvas"))
                .and_then(|el| el.dyn_into::<web_sys::HtmlCanvasElement>().ok())
                .expect("index.html has #egui_canvas");
            eframe::WebRunner::new()
                .start(
                    canvas,
                    eframe::WebOptions::default(),
                    Box::new(|cc| {
                        // Screen readers can't see inside a canvas: mirror the AccessKit tree.
                        cc.egui_ctx
                            .add_plugin(egui_web_accesskit::WebAccessKitPlugin::new("egui_canvas"));
                        cc.egui_ctx
                            .add_plugin(egui_focus_recovery::FocusRecoveryPlugin::default());
                        Ok(Box::<Planner>::default())
                    }),
                )
                .await
                .expect("the app starts");
        });
    }
}

fn main() {
    #[cfg(target_arch = "wasm32")]
    app::start();
}
