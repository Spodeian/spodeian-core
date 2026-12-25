//! The islands fixture's `xtask`: pre-rendered pages whose islands `web` hydrates.

use std::path::Path;
use std::process::ExitCode;

use app::App;
use leptos::config::LeptosOptions;
use leptos::prelude::*;
use shared::SITE;
use spodeian_leptos_ui::site::render_document;
use spodeian_site::build::pipeline::Error;
use spodeian_site::build::xtask::{XtaskConfig, main_with};
use spodeian_site::manifest::PageDef;

/// Renders the whole `App` for the page's path, with Leptos's loader for the islands.
fn render(page: &PageDef) -> Result<String, Error> {
    // Leptos's own island loader, which the page must carry (plan §6.2 rule 8).
    let options = LeptosOptions::builder().output_name("web").build();
    let loader = view! { <HydrationScripts options islands=true /> }.to_html();
    let head = format!("<link rel=\"stylesheet\" href=\"/kit.css\">{loader}");
    let path = page.path.to_string();
    Ok(render_document(
        &SITE,
        &head,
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
