use spodeian_site::manifest::{
    Brand, Link, LinkGroup, Nav, Notice, NoticeKind, PageDef, Render, SiteManifest, page,
};

const PAGES: &[PageDef] = &[
    page(
        "home",
        "/",
        "Home",
        "Weekly pottery classes and weekend workshops for adults.",
    )
    .sitemap("1.0")
    .render(Render::Browser),
    page(
        "classes",
        "/classes",
        "Classes",
        "Wheel throwing and hand-building classes on weeknights.",
    )
    .nav(Nav::Primary)
    .sitemap("0.8")
    .render(Render::Browser),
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
    ..SiteManifest::DEFAULTS
};
const _: () = SITE.validate();
