//! A one-button egui surface embedded in the classes page.
#![cfg(target_arch = "wasm32")]

use std::{cell::RefCell, rc::Rc};

use shared::{FromViewer, ToViewer};
use spodeian_site::web::bridge;
use wasm_bindgen::prelude::*;

/// Called by the page's loader.
#[wasm_bindgen]
pub async fn start(canvas_id: String) -> Result<(), JsValue> {
    let mut turns = 0;
    let name = Rc::new(RefCell::new(String::new()));
    let renamed = name.clone();
    bridge::subscribe("viewer", move |ToViewer::Rename(new)| {
        let _ = bridge::send("viewer", &FromViewer::Renamed(new.clone()));
        *renamed.borrow_mut() = new;
    })?;
    spodeian_ui::web::run_surface(canvas_id, &shared::SITE, move |ui| {
        if ui.button("Turn the pot").clicked() {
            turns += 1;
        }
        ui.label(format!("Turns: {turns}"));
        let theme = if ui.visuals().dark_mode {
            "dark"
        } else {
            "light"
        };
        ui.label(format!("Viewer theme: {theme}"));
        let label = ui.label("Pot name");
        ui.text_edit_singleline(&mut *name.borrow_mut())
            .labelled_by(label.id);
        ui.label(format!("Named: {}", name.borrow()));
        ui.menu_button("Glaze", |ui| {
            ui.label("Celadon");
        });
        let _ = ui.button("Done");
    })
    .await
}
