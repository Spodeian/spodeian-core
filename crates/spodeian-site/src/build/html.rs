//! Pure-Rust static HTML and [`Block`] renderer for [`SiteManifest`] pages.
//!
//! Used by `client = none` static sites and egui projects that have no Leptos dependency.
//! The markup, classes, attributes and preference scripts match `spodeian-leptos-ui::site`.

use std::fmt::Write as _;

use crate::SURFACE_LOADER_JS;
use crate::manifest::{Block, LinkGroup, Nav, NoticeKind, PageDef, SiteKind, SiteManifest};
use crate::prefs;

const DRAWER: &str = "sk-drawer";
const MAIN: &str = "main-content";
const PREFS_CONTROLS: &str = concat!(
    "<div class=\"sk-prefs\" role=\"group\" aria-label=\"Display preferences\">",
    "<button type=\"button\" data-sk-pref=\"theme\">Change theme</button>",
    "<button type=\"button\" data-sk-pref=\"dyslexia\" aria-pressed=\"false\">",
    "Dyslexia-friendly text</button>",
    "<span class=\"sk-visually-hidden\" role=\"status\"></span>",
    "</div>",
);

/// Escapes HTML text and attribute values (`&`, `<`, `>`, `"`, `'`).
#[must_use]
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escapes a string literal interpolated into inline JavaScript (`surface.js`).
fn escape_js_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '<' => out.push_str("\\u003c"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

/// The inline surface loader with LF line endings so CSP hashes match across platforms.
fn surface_loader(name: &str) -> String {
    SURFACE_LOADER_JS
        .replace("\r\n", "\n")
        .replace("NAME", &escape_js_str(name))
}

/// Renders content [`Block`]s to HTML, matching `spodeian-leptos-ui::site::Blocks`.
#[must_use]
pub fn render_blocks(site: &SiteManifest, blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        match *block {
            Block::Heading(text) => {
                let _ = write!(out, "<h2>{}</h2>", escape_html(text));
            }
            Block::Para(text) => {
                let _ = write!(out, "<p>{}</p>", escape_html(text));
            }
            Block::List(items) => {
                out.push_str("<ul>");
                for item in items {
                    let _ = write!(out, "<li>{}</li>", escape_html(item));
                }
                out.push_str("</ul>");
            }
            Block::Image { src, alt } => {
                let _ = write!(
                    out,
                    "<img src=\"{}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\">",
                    escape_html(src),
                    escape_html(alt),
                );
            }
            Block::Faq(questions) => {
                for &(question, answer) in questions {
                    let _ = write!(
                        out,
                        "<details><summary>{}</summary><p>{}</p></details>",
                        escape_html(question),
                        escape_html(answer),
                    );
                }
            }
            Block::Cta(link) => {
                let _ = write!(
                    out,
                    "<p><a class=\"sk-cta\" href=\"{}\">{}</a></p>",
                    escape_html(link.href),
                    escape_html(link.label),
                );
            }
            Block::EguiSurface(name) => {
                let fallback = site
                    .egui
                    .iter()
                    .find(|s| s.name == name)
                    .map(|s| s.fallback)
                    .unwrap_or("");
                let esc_name = escape_html(name);
                let _ = write!(
                    out,
                    "<p><a id=\"sk-before-{name}\" href=\"#sk-after-{name}\">Skip the interactive area</a></p>\
                     <div class=\"sk-surface\" data-spodeian-surface=\"{name}\">\
                     <canvas id=\"sk-canvas-{name}\"></canvas>\
                     <p class=\"sk-surface-fallback\">{fallback}</p>\
                     </div>\
                     <p><a id=\"sk-after-{name}\" href=\"#sk-before-{name}\">Back to before the interactive area</a></p>\
                     <script type=\"module\">{loader}</script>",
                    name = esc_name,
                    fallback = escape_html(fallback),
                    loader = surface_loader(name),
                );
            }
        }
    }
    out
}

fn canonical(site: &SiteManifest, path: &str) -> String {
    format!("{}{path}", site.base_url.trim_end_matches('/'))
}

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

/// Renders `<title>`, description, canonical, Open Graph, Twitter Card and, on `/`, JSON-LD.
#[must_use]
pub fn render_page_meta(site: &SiteManifest, page: &PageDef) -> String {
    let name = site.brand.name;
    let title = if name.is_empty() || name == page.title {
        page.title.to_string()
    } else {
        format!("{} — {name}", page.title)
    };
    let url = canonical(site, page.path);
    let esc_title = escape_html(&title);
    let esc_desc = escape_html(page.description);
    let esc_url = escape_html(&url);
    let esc_name = escape_html(name);
    let mut out = String::new();
    let _ = write!(
        out,
        "<title>{esc_title}</title>\
         <meta name=\"description\" content=\"{esc_desc}\">\
         <link rel=\"canonical\" href=\"{esc_url}\">\
         <meta property=\"og:type\" content=\"website\">\
         <meta property=\"og:site_name\" content=\"{esc_name}\">\
         <meta property=\"og:title\" content=\"{esc_title}\">\
         <meta property=\"og:description\" content=\"{esc_desc}\">\
         <meta property=\"og:url\" content=\"{esc_url}\">\
         <meta name=\"twitter:card\" content=\"summary\">",
    );
    if page.path == "/" {
        let _ = write!(
            out,
            "<script type=\"application/ld+json\">{}</script>",
            json_ld(site, page),
        );
    }
    out
}

fn push_page_links(
    out: &mut String,
    site: &SiteManifest,
    current: &str,
    keep: impl Fn(&PageDef) -> bool,
) {
    out.push_str("<ul>");
    for page in site.pages.iter().filter(|p| keep(p)) {
        out.push_str("<li><a href=\"");
        out.push_str(&escape_html(page.path));
        out.push('"');
        if current == page.path {
            out.push_str(" aria-current=\"page\"");
        }
        out.push('>');
        out.push_str(&escape_html(page.nav_label));
        out.push_str("</a></li>");
    }
    out.push_str("</ul>");
}

fn push_link_group(out: &mut String, group: &LinkGroup) {
    let _ = write!(out, "<div><h2>{}</h2><ul>", escape_html(group.title));
    for link in group.links {
        let _ = write!(
            out,
            "<li><a href=\"{}\">{}</a></li>",
            escape_html(link.href),
            escape_html(link.label),
        );
    }
    out.push_str("</ul></div>");
}

fn push_nav(out: &mut String, site: &SiteManifest, current: &str) {
    let brand = site.brand;
    let _ = write!(
        out,
        "<header><a class=\"sk-skip\" href=\"#{MAIN}\">Skip to main content</a>\
         <div class=\"sk-bar\"><a class=\"sk-brand\" href=\"/\">",
    );
    if !brand.logo.is_empty() {
        let _ = write!(out, "<img src=\"{}\" alt=\"\">", escape_html(brand.logo));
    }
    let _ = write!(
        out,
        "<span>{}</span></a><nav aria-label=\"Primary\">",
        escape_html(brand.name)
    );
    push_page_links(out, site, current, |p| {
        matches!(p.nav, Nav::Primary | Nav::Secondary)
    });
    let _ = write!(
        out,
        "</nav>{PREFS_CONTROLS}\
         <button type=\"button\" class=\"sk-menu-button\" data-sk-open=\"{DRAWER}\" aria-haspopup=\"dialog\">Menu</button>\
         </div>\
         <dialog id=\"{DRAWER}\" class=\"sk-drawer\" aria-label=\"Menu\">\
         <form method=\"dialog\"><button>Close</button></form>\
         <nav aria-label=\"Site\">",
    );
    push_page_links(out, site, current, |p| {
        p.path == "/" || matches!(p.nav, Nav::Primary | Nav::Secondary)
    });
    let _ = write!(out, "</nav>{PREFS_CONTROLS}</dialog></header>");
}

fn push_footer(out: &mut String, site: &SiteManifest, current: &str) {
    let brand = site.brand;
    let owner = if brand.legal_name.is_empty() {
        brand.name
    } else {
        brand.legal_name
    };
    out.push_str("<footer class=\"sk-footer\"><div class=\"sk-footer-groups\">");
    for group in site.footer {
        push_link_group(out, group);
    }
    if site.pages.iter().any(|p| p.nav == Nav::FooterOnly) {
        out.push_str("<nav aria-label=\"Footer\">");
        push_page_links(out, site, current, |p| p.nav == Nav::FooterOnly);
        out.push_str("</nav>");
    }
    out.push_str("</div>");
    for notice in site.notices {
        let label = match notice.kind {
            NoticeKind::Scope => "Service scope",
            NoticeKind::Crisis => "Urgent help",
            NoticeKind::Info => "Notice",
        };
        let _ = write!(
            out,
            "<p class=\"sk-notice\" role=\"note\" aria-label=\"{label}\">{}</p>",
            escape_html(notice.text),
        );
    }
    let _ = write!(out, "<p>© {}", escape_html(owner));
    if !brand.abn.is_empty() {
        let _ = write!(out, " · ABN {}", escape_html(brand.abn));
    }
    out.push_str("</p>");
    if let Some(eco) = site.ecosystem {
        let _ = write!(
            out,
            "<p><a href=\"{}\">All apps</a></p>",
            escape_html(eco.hub_url),
        );
    }
    out.push_str("</footer>");
}

/// Renders the site navigation, `<main id="main-content">` wrapping `main_html`, and footer.
/// `main_html` is trusted HTML.
#[must_use]
pub fn render_shell(site: &SiteManifest, current: &str, main_html: &str) -> String {
    let mut out = String::new();
    push_nav(&mut out, site, current);
    let _ = write!(
        out,
        "<main id=\"{MAIN}\" class=\"sk-main\" tabindex=\"-1\">{main_html}</main>",
    );
    push_footer(&mut out, site, current);
    out
}

/// Renders a complete HTML document for `page`. Both `head` and `main_html` are trusted HTML.
#[must_use]
pub fn render_document(site: &SiteManifest, page: &PageDef, head: &str, main_html: &str) -> String {
    let meta = render_page_meta(site, page);
    let head_script = prefs::head_script(site);
    let controls_script = prefs::controls_script(site);
    let shell = render_shell(site, page.path, main_html);
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         {meta}<script>{head_script}</script><script>{controls_script}</script>{head}\
         </head><body>{shell}</body></html>",
    )
}

/// Renders a complete HTML document for `page` with `<h1>`, description, and `blocks`.
/// `head` is trusted HTML.
#[must_use]
pub fn render_page(site: &SiteManifest, page: &PageDef, head: &str, blocks: &[Block]) -> String {
    let mut main_html = String::new();
    let _ = write!(
        main_html,
        "<h1>{}</h1><p>{}</p>{}",
        escape_html(page.title),
        escape_html(page.description),
        render_blocks(site, blocks),
    );
    render_document(site, page, head, &main_html)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::{check_placeholders, check_text};
    use crate::manifest::{Brand, Ecosystem, EguiSurface, GuardRules, Link, Mount, Notice, Render};

    const PAGES: &[PageDef] = &[
        PageDef {
            id: "home",
            path: "/",
            title: "Home",
            description: "An example studio description that meets the length rule for descriptions.",
            nav: Nav::Primary,
            nav_label: "Home",
            sitemap: Some("1.0"),
            aliases: &[],
            render: Render::Build,
            draft: false,
        },
        PageDef {
            id: "about",
            path: "/about",
            title: "About <Script>",
            description: "About description with enough length for validation checks on this page.",
            nav: Nav::Secondary,
            nav_label: "About",
            sitemap: Some("0.8"),
            aliases: &[],
            render: Render::Build,
            draft: false,
        },
        PageDef {
            id: "privacy",
            path: "/privacy",
            title: "Privacy",
            description: "Privacy notice description with enough length for validation checks on page.",
            nav: Nav::FooterOnly,
            nav_label: "Privacy",
            sitemap: Some("0.3"),
            aliases: &[],
            render: Render::Build,
            draft: false,
        },
    ];

    const SITE: SiteManifest = SiteManifest {
        id: "test-site",
        kind: SiteKind::App,
        base_url: "https://example.test/",
        brand: Brand {
            name: "Studio",
            legal_name: "Studio Pty Ltd",
            abn: "12 345 678 901",
            tagline: "Pure Rust test studio",
            logo: "/logo.svg",
            accent: "#112233",
            analytics_token: "",
            booking_url: "",
            time_zone: "Australia/Sydney",
        },
        ecosystem: Some(&Ecosystem {
            hub_url: "https://hub.example.test/",
            cookie_domain: "",
            entries: &[],
        }),
        pages: PAGES,
        egui: &[EguiSurface {
            name: "canvas",
            mount: Mount::Page("/app/"),
            fallback: "Enable WebAssembly & JavaScript to use the studio.",
        }],
        accounts: None,
        api: &[],
        notices: &[
            Notice {
                kind: NoticeKind::Scope,
                text: "Scope notice.",
            },
            Notice {
                kind: NoticeKind::Crisis,
                text: "Crisis notice.",
            },
            Notice {
                kind: NoticeKind::Info,
                text: "Info notice.",
            },
        ],
        footer: &[LinkGroup {
            title: "Project",
            links: &[Link {
                label: "Docs",
                href: "/about",
            }],
        }],
        default_theme: spodeian_tokens::ThemeMode::Light,
        guard: GuardRules::for_build(&[], &[], &[], &[]),
    };

    #[test]
    fn escape_html_escapes_all_special_chars() {
        assert_eq!(
            escape_html("a & b <c> \"d\" 'e'"),
            "a &amp; b &lt;c&gt; &quot;d&quot; &#39;e&#39;"
        );
    }

    #[test]
    fn render_page_home_includes_json_ld_shell_and_blocks() {
        let blocks = [
            Block::Heading("Section <1>"),
            Block::Para("Body & text"),
            Block::List(&["One", "Two"]),
            Block::Image {
                src: "/img.png",
                alt: "Alt \"text\"",
            },
            Block::Faq(&[("Q?", "A.")]),
            Block::Cta(Link {
                label: "Open",
                href: "/app/",
            }),
            Block::EguiSurface("canvas"),
        ];
        let html = render_page(
            &SITE,
            &PAGES[0],
            "<link rel=\"stylesheet\" href=\"/kit.css\">",
            &blocks,
        );
        assert!(html.starts_with("<!doctype html><html lang=\"en\"><head>"));
        assert!(html.contains("<title>Home — Studio</title>"));
        assert!(html.contains("<link rel=\"canonical\" href=\"https://example.test/\">"));
        assert!(html.contains("<script type=\"application/ld+json\">"));
        assert!(html.contains("\"@type\":\"WebApplication\""));
        assert!(html.contains("<img src=\"/logo.svg\" alt=\"\">"));
        assert!(html.contains("<a href=\"/\" aria-current=\"page\">Home</a>"));
        assert!(html.contains(
            "<nav aria-label=\"Footer\"><ul><li><a href=\"/privacy\">Privacy</a></li></ul></nav>"
        ));
        assert!(html.contains("role=\"note\" aria-label=\"Service scope\""));
        assert!(html.contains("role=\"note\" aria-label=\"Urgent help\""));
        assert!(html.contains("role=\"note\" aria-label=\"Notice\""));
        assert!(html.contains("© Studio Pty Ltd · ABN 12 345 678 901"));
        assert!(html.contains("<a href=\"https://hub.example.test/\">All apps</a>"));
        assert!(html.contains("<h2>Section &lt;1&gt;</h2>"));
        assert!(html.contains("<p>Body &amp; text</p>"));
        assert!(html.contains("<ul><li>One</li><li>Two</li></ul>"));
        assert!(html.contains("<img src=\"/img.png\" alt=\"Alt &quot;text&quot;\" loading=\"lazy\" decoding=\"async\">"));
        assert!(html.contains("<details><summary>Q?</summary><p>A.</p></details>"));
        assert!(html.contains("<p><a class=\"sk-cta\" href=\"/app/\">Open</a></p>"));
        assert!(html.contains("<canvas id=\"sk-canvas-canvas\"></canvas>"));
        assert!(html.contains("Enable WebAssembly &amp; JavaScript to use the studio."));
        assert!(html.contains("/egui/canvas/canvas.js"));
        assert!(!html.contains("\r\n"));

        assert!(check_text(&html, "index.html", &SITE.guard).is_empty());
        assert!(check_placeholders([("index.html", html.as_str())]).is_empty());
    }

    #[test]
    fn render_page_non_root_omits_json_ld_and_uses_fallback_brand_fields() {
        let mut minimal = SITE;
        minimal.kind = SiteKind::Brochure;
        minimal.brand.legal_name = "";
        minimal.brand.abn = "";
        minimal.brand.logo = "";
        minimal.ecosystem = None;

        let html = render_page(&minimal, &PAGES[1], "", &[]);
        assert!(!html.contains("application/ld+json"));
        assert!(html.contains("<title>About &lt;Script&gt; — Studio</title>"));
        assert!(html.contains("<a href=\"/about\" aria-current=\"page\">About</a>"));
        assert!(html.contains("<p>© Studio</p>"));
        assert!(!html.contains("All apps"));
        assert!(!html.contains("ABN "));
        assert!(!html.contains("<img src=\"/logo.svg\""));

        let root_html = render_page(&minimal, &PAGES[0], "", &[]);
        assert!(root_html.contains("\"@type\":\"Organization\""));
    }

    #[test]
    fn json_ld_escapes_closing_script_tag() {
        let page = PageDef {
            description: "</script><script>alert(1)</script> padded description for test.",
            ..PAGES[0]
        };
        let meta = render_page_meta(&SITE, &page);
        assert!(!meta.contains("</script><script>alert"));
        assert!(meta.contains("\\u003c/script>"));
    }
}
