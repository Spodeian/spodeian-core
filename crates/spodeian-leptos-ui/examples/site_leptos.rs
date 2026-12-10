//! Writes a two-page static site, with its stylesheet, into the folder given (default
//! `target/site-leptos`): `cargo run -p spodeian-leptos-ui --example site_leptos --features ssr`.

use leptos::prelude::*;
use spodeian_leptos_ui::site::{PageMeta, SiteShell, render_document};
use spodeian_site::manifest::{
    Brand, Link, LinkGroup, Nav, Notice, NoticeKind, PageDef, SiteManifest, page,
};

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
        "Wheel throwing and hand-building classes on weeknights.",
    )
    .nav(Nav::Primary),
];

static SITE: SiteManifest = SiteManifest {
    id: "pottery",
    brand: Brand {
        name: "Pottery",
        legal_name: "Pottery Pty Ltd",
        ..Brand::EMPTY
    },
    base_url: "https://pottery.test",
    pages: PAGES,
    footer: &[LinkGroup {
        title: "Studio",
        links: &[Link {
            label: "Classes",
            href: "/classes",
        }],
    }],
    notices: &[Notice {
        kind: NoticeKind::Info,
        text: "Classes are for adults.",
    }],
    ..SiteManifest::DEFAULTS
};
const _: () = SITE.validate();

fn main() -> std::io::Result<()> {
    let out = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/site-leptos".into()),
    );
    for page in SITE.pages {
        let html = render_document(
            &SITE,
            "<link rel=\"stylesheet\" href=\"/kit.css\">",
            move || {
                view! {
                    <SiteShell site=&SITE current=page.path.to_string()>
                        <PageMeta site=&SITE page=page />
                        <h1>{page.title}</h1>
                        <p>{page.description}</p>
                    </SiteShell>
                }
            },
        );
        let dir = out.join(page.path.trim_start_matches('/'));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("index.html"), html)?;
    }
    std::fs::write(
        out.join("kit.css"),
        spodeian_site::build::xtask::emit_kit_scss(&SITE),
    )
}
