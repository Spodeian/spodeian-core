//! The accounts fixture's `xtask`: static pages with the account components.

use std::path::Path;
use std::process::ExitCode;

use leptos::prelude::*;
use shared::SITE;
use spodeian_leptos_ui::site::{AccountMenu, PageMeta, SignIn, SiteShell, render_document};
use spodeian_site::build::pipeline::Error;
use spodeian_site::build::xtask::{XtaskConfig, main_with};
use spodeian_site::manifest::PageDef;

const STYLE: &str = "<link rel=\"stylesheet\" href=\"/kit.css\">";

/// Renders a page with the account menu, adding the sign-in form on the `sign-in` page.
fn render(page: &PageDef) -> Result<String, Error> {
    let id = page.id;
    Ok(render_document(&SITE, STYLE, move || {
        SITE.pages.iter().find(|p| p.id == id).map(|page| {
            view! {
                <SiteShell site=&SITE current=page.path.to_string()>
                    <PageMeta site=&SITE page=page />
                    <AccountMenu site=&SITE sign_in_href="/sign-in" />
                    <h1>{page.title}</h1>
                    <p>{page.description}</p>
                    {(page.id == "sign-in")
                        .then(|| {
                            view! {
                                <SignIn site=&SITE>
                                    // The test Worker accepts this in place of a Turnstile token.
                                    <input type="hidden" name="cf-turnstile-response" value="ok" />
                                </SignIn>
                            }
                        })}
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
