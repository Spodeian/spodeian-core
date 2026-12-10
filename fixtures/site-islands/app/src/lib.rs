//! Static pages with two islands: only these ship to the browser.

use leptos::prelude::*;
use shared::SITE;
use spodeian_leptos_ui::site::{PageMeta, SiteShell};

/// Counts clicks, with no server involved.
#[island]
pub fn Counter() -> impl IntoView {
    let count = RwSignal::new(0);
    view! {
        <button type="button" data-test="counter" on:click=move |_| *count.write() += 1>
            "Count: "
            {count}
        </button>
    }
}

/// Asks the Worker how many places are left.
#[island]
pub fn Places() -> impl IntoView {
    let answer = RwSignal::new(String::new());
    let ask = move |_| {
        #[cfg(feature = "hydrate")]
        leptos::task::spawn_local(async move {
            let reply = gloo_net::http::Request::post("/api/v1/places").send().await;
            answer.set(match reply {
                Ok(reply) if reply.ok() => reply.text().await.unwrap_or_default(),
                _ => "Sorry, that didn't work. Please try again.".to_string(),
            });
        });
    };
    view! {
        <button type="button" data-test="places" on:click=ask>
            "Check places"
        </button>
        <p role="status" data-test="answer">{answer}</p>
    }
}

/// The page at `path`.
#[component]
pub fn App(path: String) -> impl IntoView {
    SITE.pages.iter().find(|p| p.path == path).map(|page| {
        view! {
            <SiteShell site=&SITE current=page.path.to_string()>
                <PageMeta site=&SITE page=page />
                <h1>{page.title}</h1>
                <p>{page.description}</p>
                <Counter />
                <Places />
            </SiteShell>
        }
    })
}
