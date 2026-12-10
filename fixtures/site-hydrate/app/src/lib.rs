//! The app: the same view on the server and in the browser.

pub mod site;

use leptos::prelude::*;
use site::SITE;
use spodeian_leptos_ui::site::{PageMeta, SiteShell};

/// The page at `path`; a trailing slash is ignored.
#[component]
pub fn App(path: String) -> impl IntoView {
    let trimmed = path.trim_end_matches('/');
    let path = if trimmed.is_empty() { "/" } else { trimmed };
    let count = RwSignal::new(0);
    SITE.pages.iter().find(|p| p.path == path).map(|page| {
        view! {
            <SiteShell site=&SITE current=page.path.to_string()>
                <PageMeta site=&SITE page=page />
                <h1>{page.title}</h1>
                <p>{page.description}</p>
                <button type="button" data-test="counter" on:click=move |_| *count.write() += 1>
                    "Count: "
                    {count}
                </button>
            </SiteShell>
        }
    })
}
