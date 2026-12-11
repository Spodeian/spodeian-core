//! The same viewer as the egui fixture's, plus a button that asks this site's Worker a question
//! through the typed client.
#![cfg(target_arch = "wasm32")]

use std::{cell::RefCell, rc::Rc};

use shared::{FromViewer, ToViewer};
use spodeian_site::{client::ApiClient, web::bridge};
use wasm_bindgen::prelude::*;

/// Called by the page's loader.
#[wasm_bindgen]
pub async fn start(canvas_id: String) -> Result<(), JsValue> {
    let mut turns = 0;
    let places = Rc::new(RefCell::new(String::new()));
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
        if ui.button("Ask the Worker").clicked() {
            let (ctx, places) = (ui.ctx().clone(), places.clone());
            wasm_bindgen_futures::spawn_local(async move {
                *places.borrow_mut() =
                    match ApiClient::same_origin().call(&shared::PLACES, &()).await {
                        Ok(answer) => format!("Places left: {}", answer.left),
                        Err(error) => format!("The Worker said: {error:?}"),
                    };
                ctx.request_repaint();
            });
        }
        ui.label(places.borrow().as_str());
    })
    .await
}
