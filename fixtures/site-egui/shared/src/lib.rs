use spodeian_site::manifest::{
    Brand, EguiSurface, Link, LinkGroup, Mount, Nav, Notice, NoticeKind, PageDef, SiteManifest,
    page,
};

const PAGES: &[PageDef] = &[
    page(
        "home",
        "/",
        "Home",
        "Weekly pottery classes and weekend workshops for adults.",
    )
    .sitemap("1.0"),
    page(
        "classes",
        "/classes",
        "Classes",
        "Wheel throwing and hand-building classes on weeknights.",
    )
    .nav(Nav::Primary)
    .sitemap("0.8"),
];

pub static SITE: SiteManifest = SiteManifest {
    id: "pottery",
    brand: Brand {
        name: "Pottery",
        ..Brand::EMPTY
    },
    base_url: "https://pottery.test",
    pages: PAGES,
    footer: &[LinkGroup {
        title: "Studio",
        links: &[
            Link {
                label: "Our classes",
                href: "/classes",
            },
            Link {
                label: "Open the planner",
                href: "/app/",
            },
        ],
    }],
    notices: &[Notice {
        kind: NoticeKind::Info,
        text: "Classes are for adults.",
    }],
    egui: &[
        EguiSurface {
            name: "app",
            mount: Mount::Page("/app/"),
            fallback: "The glaze planner needs JavaScript and WebAssembly.",
        },
        EguiSurface {
            name: "viewer",
            mount: Mount::Embedded,
            fallback: "The pot viewer needs JavaScript and WebAssembly.",
        },
    ],
    ..SiteManifest::DEFAULTS
};
const _: () = SITE.validate();

/// What the page tells the viewer.
#[derive(serde::Serialize, serde::Deserialize)]
pub enum ToViewer {
    Rename(String),
}

/// What the viewer tells the page.
#[derive(serde::Serialize, serde::Deserialize)]
pub enum FromViewer {
    Renamed(String),
}
