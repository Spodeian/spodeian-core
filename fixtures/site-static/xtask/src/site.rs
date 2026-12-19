use spodeian_site::manifest::{
    Block, Brand, Link, LinkGroup, Nav, Notice, NoticeKind, PageDef, SiteManifest, page,
};

/// The classes page is written in content blocks, as a project with no views would.
pub fn blocks_for(id: &str) -> &'static [Block] {
    match id {
        "classes" => &[
            Block::Heading("Weeknights"),
            Block::Para("Each class runs for two hours and is limited to eight people."),
            Block::List(&["Wheel throwing on Tuesdays", "Hand-building on Thursdays"]),
            Block::Image {
                src: "/wheel.svg",
                alt: "A potter's wheel",
            },
            Block::Faq(&[("What should I bring?", "An apron and short nails.")]),
            Block::Cta(Link {
                label: "Back to the start",
                href: "/",
            }),
        ],
        _ => &[],
    }
}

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
    ..SiteManifest::DEFAULTS
};
const _: () = SITE.validate();
