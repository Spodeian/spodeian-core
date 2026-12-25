//! The hydrate fixture's `xtask`: pre-rendered pages, hydrated by `web`.

use std::path::Path;
use std::process::ExitCode;

use app::App;
use app::site::SITE;
use leptos::prelude::*;
use spodeian_leptos_ui::site::render_document;
use spodeian_site::build::pipeline::Error;
use spodeian_site::build::xtask::{XtaskConfig, main_with};
use spodeian_site::manifest::PageDef;

const HEAD: &str = "<link rel=\"stylesheet\" href=\"/kit.css\">\
    <script type=\"module\">import init, { hydrate } from '/pkg/web.js'; await init({ module_or_path: '/pkg/web.wasm' }); hydrate();</script>";

/// Renders the whole `App` for the page's path, with the module script that hydrates it.
fn render(page: &PageDef) -> Result<String, Error> {
    let path = page.path.to_string();
    Ok(render_document(
        &SITE,
        HEAD,
        move || view! { <App path=path /> },
    ))
}

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    match main_with(&XtaskConfig::new(&root, &SITE, &[]), render) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
