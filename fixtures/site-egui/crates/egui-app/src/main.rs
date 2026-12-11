//! A one-button egui app on its own path, with the accessibility bridge every surface registers.

#[cfg(target_arch = "wasm32")]
mod app {
    use eframe::egui;
    use eframe::wasm_bindgen::JsCast as _;

    use spodeian_ui::site::{self, Account, AccountAction, SiteUiState};

    struct Planner {
        pots: u32,
        shell: SiteUiState,
        account: Account,
        said: String,
    }

    impl Default for Planner {
        fn default() -> Self {
            Self {
                pots: 0,
                shell: SiteUiState::default(),
                // The fixture has no Worker; a member is signed in to exercise the menu.
                account: Account::SignedIn {
                    handle: "demo".into(),
                },
                said: String::new(),
            }
        }
    }

    impl eframe::App for Planner {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            site::apply_prefs(ui.ctx(), &shared::SITE, &self.shell.prefs);
            egui::CentralPanel::default().show(ui, |ui| {
                site::site_top_bar(ui, &shared::SITE, &mut self.shell);
                if let Some(action) = site::account_menu(ui, &self.account) {
                    self.said = format!("{action:?}");
                    if matches!(action, AccountAction::SignOut | AccountAction::Delete) {
                        self.account = Account::SignedOut;
                    }
                }
                ui.label(format!("Account says: {}", self.said));
                site::about_window(ui.ctx(), &shared::SITE, &mut self.shell.about_open);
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
                        spodeian_ui::web::install_accesskit(&cc.egui_ctx, "egui_canvas");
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
