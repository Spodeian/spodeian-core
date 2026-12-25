//! The egui fixture's `xtask`: pre-rendered pages around an egui app.

use std::path::Path;
use std::process::ExitCode;

use leptos::prelude::*;
use shared::SITE;
use spodeian_leptos_ui::site::{EguiSurface, PageMeta, SiteShell, render_document};
use spodeian_site::build::pipeline::Error;
use spodeian_site::build::xtask::{XtaskConfig, main_with};
use spodeian_site::manifest::PageDef;

const STYLE: &str = "<link rel=\"stylesheet\" href=\"/kit.css\">";

/// Renders a page, mounting the egui viewer surface on the `classes` page.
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
                    {(page.id == "classes")
                        .then(|| view! { <EguiSurface site=&SITE name="viewer" /> })}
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
