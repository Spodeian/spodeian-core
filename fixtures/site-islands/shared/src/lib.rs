use serde::{Deserialize, Serialize};
use spodeian_site::client::Endpoint;
use spodeian_site::manifest::{
    ApiRoute, Auth, Brand, EguiSurface, Limit, Link, LinkGroup, Method, Mount, Nav, Notice,
    NoticeKind, PageDef, SiteManifest, Trust, page,
};

const API: &[ApiRoute] = &[ApiRoute {
    id: "places",
    method: Method::Post,
    path: "/api/v1/places",
    why: &[Trust::Authority],
    auth: Auth::Public,
    effects: &[],
    limit: Limit::per_minute(10),
}];

/// What the Worker answers to `places`.
#[derive(Deserialize)]
pub struct Places {
    pub left: u32,
}

/// The places route, typed.
pub const PLACES: Endpoint<(), Places> = Endpoint::new(&API[0]);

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
        links: &[Link {
            label: "Our classes",
            href: "/classes",
        }],
    }],
    notices: &[Notice {
        kind: NoticeKind::Info,
        text: "Classes are for adults.",
    }],
    api: API,
    egui: &[EguiSurface {
        name: "viewer",
        mount: Mount::Embedded,
        fallback: "The pot viewer needs JavaScript and WebAssembly.",
    }],
    ..SiteManifest::DEFAULTS
};
const _: () = SITE.validate();

/// What the page tells the viewer.
#[derive(Serialize, Deserialize)]
pub enum ToViewer {
    Rename(String),
}

/// What the viewer tells the page.
#[derive(Serialize, Deserialize)]
pub enum FromViewer {
    Renamed(String),
}
