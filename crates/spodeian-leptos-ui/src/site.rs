//! The site shell drawn from a [`SiteManifest`]: navigation, footer, preference controls and
//! page metadata. The controls work through [`prefs::controls_script`], so these are plain
//! components that need no wasm of their own; styles come from `xtask css`.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | browser**

// `view!` always uses what a component returns, and `#[component]` drops the attribute.
#![allow(clippy::must_use_candidate)]
// `#[component]` generates props structs that cannot carry docs; the components are documented.
#![allow(missing_docs)]

use leptos::prelude::*;
use leptos_meta::{Link, Meta, Script, Title};
use spodeian_site::manifest::{Block, LinkGroup, Nav, NoticeKind, PageDef, SiteKind, SiteManifest};

const DRAWER: &str = "sk-drawer";
const MAIN: &str = "main-content";

/// Theme and dyslexia-type buttons.
#[component]
pub fn PrefsControls() -> impl IntoView {
    view! {
        <div class="sk-prefs" role="group" aria-label="Display preferences">
            <button type="button" data-sk-pref="theme">
                "Change theme"
            </button>
            <button type="button" data-sk-pref="dyslexia" aria-pressed="false">
                "Dyslexia-friendly text"
            </button>
            <span class="sk-visually-hidden" role="status"></span>
        </div>
    }
}

/// A list of page links, marking the current one.
fn page_links(
    site: &'static SiteManifest,
    current: Signal<String>,
    keep: impl Fn(&PageDef) -> bool,
) -> impl IntoView {
    let items = site
        .pages
        .iter()
        .filter(|p| keep(p))
        .map(|p| {
            let path = p.path;
            view! {
                <li>
                    <a
                        href=path
                        aria-current=move || (current.get() == path).then_some("page")
                    >
                        {p.nav_label}
                    </a>
                </li>
            }
        })
        .collect_view();
    view! { <ul>{items}</ul> }
}

/// The header: skip link, brand, primary and secondary pages, preferences and, on narrow screens, a menu in a
/// modal dialog. `children` go beside the preferences, such as a booking button.
#[component]
pub fn SiteNav(
    site: &'static SiteManifest,
    /// The path being shown, such as `"/speaking"`.
    #[prop(into)]
    current: Signal<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let brand = site.brand;
    view! {
        <header>
            <a class="sk-skip" href=format!("#{MAIN}")>
                "Skip to main content"
            </a>
            <div class="sk-bar">
                <a class="sk-brand" href="/">
                    {(!brand.logo.is_empty()).then(|| view! { <img src=brand.logo alt="" /> })}
                    <span>{brand.name}</span>
                </a>
                <nav aria-label="Primary">
                    {page_links(site, current, |p| matches!(p.nav, Nav::Primary | Nav::Secondary))}
                </nav>
                <PrefsControls />
                {children.map(|c| c())}
                <button
                    type="button"
                    class="sk-menu-button"
                    data-sk-open=DRAWER
                    aria-haspopup="dialog"
                >
                    "Menu"
                </button>
            </div>
            <dialog id=DRAWER class="sk-drawer" aria-label="Menu">
                <form method="dialog">
                    <button>"Close"</button>
                </form>
                <nav aria-label="Site">
                    {page_links(
                        site,
                        current,
                        |p| p.path == "/" || matches!(p.nav, Nav::Primary | Nav::Secondary),
                    )}
                </nav>
                <PrefsControls />
            </dialog>
        </header>
    }
}

fn link_group(group: &'static LinkGroup) -> impl IntoView {
    let links = group
        .links
        .iter()
        .map(|l| view! { <li><a href=l.href>{l.label}</a></li> })
        .collect_view();
    view! {
        <div>
            <h2>{group.title}</h2>
            <ul>{links}</ul>
        </div>
    }
}

/// The footer: link groups, footer-only pages, notices and the owner.
#[component]
pub fn SiteFooter(
    site: &'static SiteManifest,
    #[prop(into)] current: Signal<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let brand = site.brand;
    let owner = if brand.legal_name.is_empty() {
        brand.name
    } else {
        brand.legal_name
    };
    let notices = site
        .notices
        .iter()
        .map(|n| {
            let label = match n.kind {
                NoticeKind::Scope => "Service scope",
                NoticeKind::Crisis => "Urgent help",
                NoticeKind::Info => "Notice",
            };
            view! {
                <p class="sk-notice" role="note" aria-label=label>
                    {n.text}
                </p>
            }
        })
        .collect_view();
    view! {
        <footer class="sk-footer">
            <div class="sk-footer-groups">
                {site.footer.iter().map(link_group).collect_view()}
                {site
                    .pages
                    .iter()
                    .any(|p| p.nav == Nav::FooterOnly)
                    .then(|| {
                        view! {
                            <nav aria-label="Footer">
                                {page_links(site, current, |p| p.nav == Nav::FooterOnly)}
                            </nav>
                        }
                    })}
            </div>
            {notices}
            {children.map(|c| c())}
            <p>
                "© " {owner}
                {(!brand.abn.is_empty()).then(|| format!(" · ABN {}", brand.abn))}
            </p>
            {site.ecosystem.map(|e| view! { <p><a href=e.hub_url>"All apps"</a></p> })}
        </footer>
    }
}

/// Header, `<main>` and footer around a page. It must be the first thing in `<body>`.
#[component]
pub fn SiteShell(
    site: &'static SiteManifest,
    #[prop(into)] current: Signal<String>,
    children: Children,
) -> impl IntoView {
    // For the pages' `PageMeta`; does nothing if the app already provides one.
    leptos_meta::provide_meta_context();
    view! {
        <SiteNav site=site current=current />
        <main id=MAIN class="sk-main" tabindex="-1">
            {children()}
        </main>
        <SiteFooter site=site current=current />
    }
}

/// A page body from content blocks, for projects that write no views. The page's `<h1>` stays
/// the caller's, so [`Block::Heading`] is an `<h2>`.
///
/// An egui surface block is an [`EguiSurface`].
#[component]
pub fn Blocks(site: &'static SiteManifest, blocks: &'static [Block]) -> impl IntoView {
    blocks
        .iter()
        .map(|block| match *block {
            Block::Heading(text) => view! { <h2>{text}</h2> }.into_any(),
            Block::Para(text) => view! { <p>{text}</p> }.into_any(),
            Block::List(items) => view! {
                <ul>{items.iter().map(|item| view! { <li>{*item}</li> }).collect_view()}</ul>
            }
            .into_any(),
            Block::Image { src, alt } => {
                view! { <img src=src alt=alt loading="lazy" decoding="async" /> }.into_any()
            }
            Block::Faq(questions) => questions
                .iter()
                .map(|&(question, answer)| {
                    view! {
                        <details>
                            <summary>{question}</summary>
                            <p>{answer}</p>
                        </details>
                    }
                })
                .collect_view()
                .into_any(),
            Block::Cta(link) => view! {
                <p>
                    <a class="sk-cta" href=link.href>
                        {link.label}
                    </a>
                </p>
            }
            .into_any(),
            Block::EguiSurface(name) => view! { <EguiSurface site=site name=name /> }.into_any(),
        })
        .collect_view()
}

/// The inline loader. Browsers read CRLF in a script as LF before checking its CSP hash, so a
/// Windows checkout's line endings must not reach the page.
fn surface_loader(name: &str) -> String {
    spodeian_site::SURFACE_LOADER_JS
        .replace("\r\n", "\n")
        .replace("NAME", name)
}

/// The route paths the account script calls, by route id, and the inline script itself. Both
/// components carry the paths; the script runs once per page whichever is present.
fn account_attrs(site: &SiteManifest) -> String {
    let routes: serde_json::Map<String, serde_json::Value> = site
        .api
        .iter()
        .map(|r| (r.id.to_string(), r.path.into()))
        .collect();
    serde_json::Value::Object(routes).to_string()
}

fn account_script() -> String {
    // CRLF would change the CSP hash (see `surface_loader`); `export` is not valid inline.
    format!(
        "{}\n{}",
        spodeian_site::FORGET_ACCOUNT_JS.replace("export async", "async"),
        include_str!("account.js")
    )
    .replace("\r\n", "\n")
}

/// The sign-in form: a name, a passkey to create or use, and an emailed link as the fallback.
/// It needs the site's account routes in `SITE.api` (see `spodeian_site::server::Passkeys`)
/// and a script, which the component adds. `children` go inside the form, before the buttons:
/// put the Turnstile widget there (its `cf-turnstile-response` field is sent with the
/// requests that need it). When a visitor opens an emailed link, the page shows which address
/// it is for and a "Finish signing in" button (only for a token-shaped fragment). After
/// signing in the document gets an `sk-account-changed` event. Without an `email-link-start`
/// route the emailed-link part is left out.
///
/// For pages that are server-rendered or pre-rendered: the script wires up what is on the page
/// when it loads, so components added later by client-side navigation are not wired. Its ids
/// are fixed, so use it once per page. The site's `_headers` must allow Cloudflare Turnstile
/// (`challenges.cloudflare.com` in `script-src` and `frame-src`) if the widget goes in
/// `children`; a widget's token is single use, so after a failed attempt the visitor may have
/// to reload.
#[component]
pub fn SignIn(
    site: &'static SiteManifest,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let mail = site.api.iter().any(|r| r.id == "email-link-start");
    view! {
        <form
            class="sk-signin"
            data-sk-signin
            data-sk-site=site.id
            data-sk-paths=account_attrs(site)
            aria-label="Sign in"
        >
            <p>
                <label for="sk-handle">"Name"</label>
                <input
                    id="sk-handle"
                    name="handle"
                    maxlength="32"
                    autocomplete="username webauthn"
                    autocapitalize="none"
                    spellcheck="false"
                    aria-describedby="sk-handle-help"
                />
            </p>
            <p id="sk-handle-help">"3 to 32 letters, numbers, - or _."</p>
            {children.map(|c| c())}
            <p>
                <button type="button" data-action="create">
                    "Create an account with a passkey"
                </button>
                <button type="button" data-action="sign-in">
                    "Sign in with a passkey"
                </button>
            </p>
            {mail
                .then(|| {
                    view! {
                        <details>
                            <summary>"Email me a link instead"</summary>
                            <p>
                                <label for="sk-email">"Email address"</label>
                                <input id="sk-email" name="email" type="email" autocomplete="email" />
                            </p>
                            <p>
                                <button type="button" data-action="link">
                                    "Email me a link"
                                </button>
                            </p>
                        </details>
                    }
                })}
            <div data-sk-finish hidden>
                <p>"This sign-in link is for " <strong data-sk-for></strong> "."</p>
                <p>"If that is not your address, do not finish: someone may be trying to sign you in to their account."</p>
                <button type="button">"Finish signing in"</button>
            </div>
            <p role="status"></p>
            <script type="module" inner_html=account_script()></script>
        </form>
    }
}

/// Who is signed in: a link to `sign_in_href` for nobody, and for a member a disclosure with
/// export, sign-out and delete (the member types their own name first). It asks `me` itself,
/// so the page stays static; it follows `sk-account-changed`, including from other tabs.
/// Before an account's local data is removed the document gets `sk-account-ending`: stop
/// saving then, and start again on the next `sk-account-changed` if the same member is still
/// signed in (a sign-out can fail). Write the account's data only through `saveForAccount`
/// (`spodeian_site::web::accounts::save_for_account`): a tab that missed the event, or was
/// asleep, then cannot write it back after the sign-out. Use it once per page and only on
/// server-rendered or pre-rendered pages (see [`SignIn`]); the status line announces the
/// result, and focus moves to the sign-in link after a sign-out or delete.
#[component]
pub fn AccountMenu(site: &'static SiteManifest, sign_in_href: &'static str) -> impl IntoView {
    view! {
        <div data-sk-account data-sk-site=site.id data-sk-paths=account_attrs(site)>
            <a data-sk-out href=sign_in_href>
                "Sign in"
            </a>
            <button
                type="button"
                data-sk-toggle
                hidden
                aria-expanded="false"
                aria-controls="sk-account-panel"
            >
                "Account: " <span data-sk-handle></span>
            </button>
            <div id="sk-account-panel" data-sk-panel hidden>
                <p>
                    <button type="button" data-sk-export>
                        "Export my data"
                    </button>
                    <button type="button" data-sk-sign-out>
                        "Sign out"
                    </button>
                </p>
                <p>
                    <label for="sk-delete-name">"Type your account name to delete it"</label>
                    <input id="sk-delete-name" data-sk-name autocomplete="off" />
                    <button type="button" data-sk-delete disabled>
                        "Delete account"
                    </button>
                </p>
            </div>
            <p role="status" data-sk-note></p>
            <script type="module" inner_html=account_script()></script>
        </div>
    }
}

/// An egui canvas inside a page: space reserved, the manifest's fallback text over it, and the
/// surface's own module (crate `egui-<name>`, exporting `start(canvas_id)`) loaded late.
/// Tab and Escape leave it, and links before and after skip past it without JavaScript.
/// Escape leaves unless an egui popup or modal is open, so a surface can't use the key for
/// anything else.
/// Place each surface at most once on a page.
// shortcut: the inline loader runs on full page loads only; run it on mount when a
// client-routed (hydrate or CSR) site first embeds a surface.
#[component]
pub fn EguiSurface(site: &'static SiteManifest, name: &'static str) -> impl IntoView {
    let fallback = site
        .egui
        .iter()
        .find(|s| s.name == name)
        .map(|s| s.fallback);
    let (before, after) = (format!("sk-before-{name}"), format!("sk-after-{name}"));
    view! {
        <p>
            <a id=before.clone() href=format!("#{after}")>
                "Skip the interactive area"
            </a>
        </p>
        <div class="sk-surface" data-spodeian-surface=name>
            <canvas id=format!("sk-canvas-{name}")></canvas>
            <p class="sk-surface-fallback">{fallback}</p>
        </div>
        <p>
            <a id=after href=format!("#{before}")>
                "Back to before the interactive area"
            </a>
        </p>
        <script type="module" inner_html=surface_loader(name)></script>
    }
}

/// The absolute address of a path on the site.
fn canonical(site: &SiteManifest, path: &str) -> String {
    format!("{}{path}", site.base_url.trim_end_matches('/'))
}

/// Schema.org data for the home page. `<` is escaped so no value can close the script.
fn json_ld(site: &SiteManifest, page: &PageDef) -> String {
    let kind = match site.kind {
        SiteKind::App => "WebApplication",
        SiteKind::Brochure => "Organization",
    };
    serde_json::json!({
        "@context": "https://schema.org",
        "@type": kind,
        "name": site.brand.name,
        "url": canonical(site, "/"),
        "description": page.description,
    })
    .to_string()
    .replace('<', "\\u003c")
}

/// Title, description, canonical, Open Graph and, on `/`, JSON-LD. Every page view needs one.
#[component]
pub fn PageMeta(site: &'static SiteManifest, page: &'static PageDef) -> impl IntoView {
    let name = site.brand.name;
    let title = if name.is_empty() || name == page.title {
        page.title.to_string()
    } else {
        format!("{} — {name}", page.title)
    };
    let url = canonical(site, page.path);
    view! {
        <Title text=title.clone() />
        <Meta name="description" content=page.description />
        <Link rel="canonical" href=url.clone() />
        <Meta property="og:type" content="website" />
        <Meta property="og:site_name" content=name />
        <Meta property="og:title" content=title />
        <Meta property="og:description" content=page.description />
        <Meta property="og:url" content=url />
        <Meta name="twitter:card" content="summary" />
        {(page.path == "/")
            .then(|| view! { <Script type_="application/ld+json">{json_ld(site, page)}</Script> })}
    }
}

/// A whole HTML document for one page, for `build_with` in a project's `xtask`. `head` is
/// trusted markup for the stylesheet and, when hydrating, the loader.
#[cfg(feature = "ssr")]
#[must_use]
pub fn render_document<V: IntoView + 'static>(
    site: &'static SiteManifest,
    head: &str,
    body: impl FnOnce() -> V,
) -> String {
    use std::sync::Arc;

    use futures::StreamExt;
    use hydration_context::{SharedContext, SsrSharedContext};
    use leptos::tachys::view::RenderHtml;
    use leptos_meta::{MetaTags, ServerMetaContext};

    // Fails only if an executor is already set, which serves as well.
    let _ = any_spawner::Executor::init_futures_executor();
    let shared = Arc::new(SsrSharedContext::new());
    let owner = Owner::new_root(Some(shared.clone()));
    owner.with(|| {
        futures::executor::block_on(async {
            let (context, meta) = ServerMetaContext::new();
            provide_context(context);
            leptos_meta::provide_meta_context();
            let scripts = format!(
                "<script>{}</script><script>{}</script>",
                spodeian_site::prefs::head_script(site),
                spodeian_site::prefs::controls_script(site),
            );
            let body = body()
                .into_view()
                .to_html_stream_in_order()
                .collect::<String>()
                .await;
            let hydration = match shared.pending_data() {
                Some(pending) => {
                    let data = pending.collect::<String>().await;
                    if data.is_empty() {
                        String::new()
                    } else {
                        format!("<script>{data}</script>")
                    }
                }
                None => String::new(),
            };
            let tags = view! { <MetaTags /> }.to_html();
            let html = format!(
                "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
                 <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
                 {tags}{scripts}{head}</head><body>{body}{hydration}</body></html>"
            );
            meta.inject_meta_context(futures::stream::iter([html]))
                .await
                .collect()
                .await
        })
    })
}

/// Content that is not final, framed and labelled with `data-spodeian-placeholder`.
///
/// Removed under `--cfg spodeian_production` so any remaining draft fails a production build
/// at compile time (§9.1).
#[cfg(not(spodeian_production))]
#[component]
pub fn Draft(label: &'static str, children: Children) -> impl IntoView {
    view! {
        <div class="sk-draft" data-spodeian-placeholder=label>
            <span class="sk-draft-ribbon">{format!("DRAFT: {label}")}</span>
            {children()}
        </div>
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use spodeian_site::manifest::{Brand, Link as FooterLink, Notice, page};

    const PAGES: &[PageDef] = &[
        page(
            "home",
            "/",
            "Home",
            "Weekly pottery classes and weekend workshops for adults.",
        ),
        page(
            "classes",
            "/classes",
            "Classes",
            "Wheel and hand-building classes on weeknights.",
        )
        .nav(Nav::Primary),
        page(
            "help",
            "/help",
            "Help",
            "How to book, change or cancel a pottery class with us.",
        )
        .nav(Nav::Secondary),
    ];
    static SITE: SiteManifest = SiteManifest {
        id: "pottery",
        brand: Brand {
            name: "Pottery </script>",
            ..Brand::EMPTY
        },
        base_url: "https://pottery.test/",
        pages: PAGES,
        footer: &[LinkGroup {
            title: "Policies",
            links: &[FooterLink {
                label: "Privacy",
                href: "/privacy",
            }],
        }],
        notices: &[Notice {
            kind: NoticeKind::Scope,
            text: "Classes are for adults.",
        }],
        ..SiteManifest::DEFAULTS
    };

    #[test]
    fn renders_every_block_and_escapes_its_text() {
        const BODY: &[Block] = &[
            Block::Heading("Times"),
            Block::Para("5 < 6 & more"),
            Block::List(&["Monday"]),
            Block::Image {
                src: "/wheel.svg",
                alt: "A wheel",
            },
            Block::Faq(&[("Bring?", "An apron.")]),
            Block::Cta(FooterLink {
                label: "Book",
                href: "/book",
            }),
            Block::EguiSurface("missing"),
        ];
        let html = render_document(&SITE, "", || view! { <Blocks site=&SITE blocks=BODY /> });
        assert!(!html.contains('\r'));
        for part in [
            "<h2>Times</h2>",
            "5 &lt; 6 &amp; more",
            "<li>Monday</li>",
            "alt=\"A wheel\"",
            "<summary>Bring?</summary>",
            "href=\"/book\"",
            "data-spodeian-surface=\"missing\"",
            "import(\"/egui/missing/missing.js\")",
            "href=\"#sk-after-missing\"",
        ] {
            assert!(html.contains(part), "{part} in {html}");
        }
    }

    #[test]
    fn renders_a_whole_page() {
        let page = &SITE.pages[1];
        let html = render_document(&SITE, "", move || {
            view! {
                <SiteShell site=&SITE current=page.path.to_string()>
                    <PageMeta site=&SITE page=page />
                    <h1>"Classes"</h1>
                </SiteShell>
            }
        });
        // Hydration needs the app to be the first thing in the body.
        assert!(html.contains("<body><header"), "{html}");
        assert!(html.contains("<title>Classes"), "{html}");
        assert!(html.contains("<link href=\"https://pottery.test/classes\" rel=\"canonical\">"));
        assert!(html.contains("aria-current=\"page\""));
        assert!(html.contains("Classes are for adults."));
        assert!(!html.contains("ld+json"));
        // A secondary page is linked in the bar, not only in the menu.
        assert_eq!(html.matches("href=\"/help\"").count(), 2);
    }

    #[test]
    fn render_document_drains_hydration_pending_data() {
        let html = render_document(&SITE, "", || {
            view! {
                <ErrorBoundary fallback=|_| view! { <p>"err"</p> }>
                    <p>"ok"</p>
                </ErrorBoundary>
            }
        });
        assert!(html.contains("__SERIALIZED_ERRORS"), "{html}");
    }

    #[cfg(not(spodeian_production))]
    #[test]
    fn draft_emits_placeholder_attribute_detected_by_guard() {
        let html = render_document(&SITE, "", || {
            view! {
                <Draft label="pricing">
                    <p>"TBD"</p>
                </Draft>
            }
        });
        assert!(html.contains("class=\"sk-draft\""), "{html}");
        assert!(html.contains("DRAFT: pricing"), "{html}");
        assert_eq!(
            spodeian_site::guard::find_placeholders(&html),
            vec!["pricing"]
        );
    }

    #[test]
    fn a_brand_cannot_close_the_json_ld_script() {
        let data = json_ld(&SITE, &SITE.pages[0]);
        assert!(!data.contains('<'), "{data}");
        assert!(data.contains("\"Organization\""));
    }

    #[test]
    fn the_account_script_can_sit_inline() {
        let script = account_script();
        // CRLF would change the CSP hash, and `export` is a syntax error in an inline module.
        assert!(!script.contains('\r'));
        assert!(!script.lines().any(|l| l.starts_with("export ")));
        assert!(script.contains("async function forgetAccount"));
        assert!(script.contains("window.__skAccount"));
    }

    #[test]
    fn the_components_get_their_route_paths_from_the_manifest() {
        use spodeian_site::manifest::{ApiRoute, Auth, Limit, Method, Trust};
        const API: &[ApiRoute] = &[ApiRoute {
            id: "me",
            method: Method::Get,
            path: "/api/v1/me",
            why: &[Trust::Private],
            auth: Auth::Session,
            effects: &[],
            limit: Limit::per_minute(60),
        }];
        let site = SiteManifest {
            api: API,
            ..SiteManifest::DEFAULTS
        };
        assert_eq!(account_attrs(&site), r#"{"me":"/api/v1/me"}"#);
    }
}
