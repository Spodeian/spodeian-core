//! The static fixture's `xtask`: pre-rendered pages, no wasm.

mod site;

use std::path::Path;
use std::process::ExitCode;

use leptos::prelude::*;
use site::{SITE, blocks_for};
use spodeian_leptos_ui::site::{Blocks, PageMeta, SiteShell, render_document};
use spodeian_site::build::pipeline::Error;
use spodeian_site::build::xtask::{XtaskConfig, main_with};
use spodeian_site::manifest::PageDef;

const STYLE: &str = "<link rel=\"stylesheet\" href=\"/kit.css\">";

/// Renders a page from its title, description and content blocks.
fn render(page: &PageDef) -> Result<String, Error> {
    // The renderer is handed a copy; the components borrow the manifest's own entry.
    let id = page.id;
    Ok(render_document(&SITE, STYLE, move || {
        SITE.pages.iter().find(|p| p.id == id).map(|page| {
            view! {
                <SiteShell site=&SITE current=page.path.to_string()>
                    <PageMeta site=&SITE page=page />
                    <h1>{page.title}</h1>
                    <p>{page.description}</p>
                    <Blocks site=&SITE blocks=blocks_for(page.id) />
                </SiteShell>
            }
        })
    }))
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
