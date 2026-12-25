//! The whole app runs in the browser; Trunk builds it into the shell `index.html`.

use leptos::prelude::*;
use shared::SITE;
use spodeian_leptos_ui::site::{PageMeta, SiteShell};

/// The page for `path` with a counter button, or a "Page not found" page. A trailing slash is
/// ignored.
#[component]
fn App(path: String) -> impl IntoView {
    let trimmed = path.trim_end_matches('/');
    let path = if trimmed.is_empty() { "/" } else { trimmed };
    let page = SITE.pages.iter().find(|p| p.path == path);
    let count = RwSignal::new(0);
    let live = RwSignal::new(false);
    Effect::new(move |_| live.set(true));
    view! {
        <SiteShell site=&SITE current=path.to_string()>
            {page.map(|page| view! { <PageMeta site=&SITE page=page /> })}
            <h1>{page.map_or("Page not found", |p| p.title)}</h1>
            <p>{page.map_or("There is nothing at this address.", |p| p.description)}</p>
            <button type="button" data-test="counter" data-live=move || live.get() on:click=move |_| *count.write() += 1>
                "Count: "
                {count}
            </button>
        </SiteShell>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    let path = window().location().pathname().unwrap_or_default();
    leptos::mount::mount_to_body(move || view! { <App path=path.clone() /> });
}
