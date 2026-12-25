//! The manifest: the single registry a project's routes, navigation, sitemap, meta tags,
//! Worker routes and checks are generated from.
//!
//! Everything here is plain `&'static` data so a whole site is one `const`. In string fields
//! an empty string means "none".
//!
//! **Stability: Experimental**
//!
//! **Contexts: const | build | browser | worker | native**
//!
//! ```
//! use spodeian_site::manifest::{Brand, Nav, PageDef, SiteManifest, page};
//!
//! const HOME_DESCRIPTION: &str = "Weekly pottery classes and weekend workshops for adults.";
//! const PAGES: &[PageDef] = &[page("home", "/", "Home", HOME_DESCRIPTION)
//!     .nav(Nav::Primary)
//!     .sitemap("1.0")];
//! pub const SITE: SiteManifest = SiteManifest {
//!     id: "pottery",
//!     brand: Brand { name: "Pottery", ..Brand::EMPTY },
//!     base_url: "https://pottery.example",
//!     pages: PAGES,
//!     ..SiteManifest::DEFAULTS
//! };
//! const _: () = SITE.validate();
//! assert_eq!(SITE.pages[0].nav_label, "Home");
//! ```

use spodeian_tokens::ThemeMode;

/// A whole site or app.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct SiteManifest {
    /// Prefix for every storage key, database and cache name, such as `"acme"`.
    pub id: &'static str,
    /// Who the site belongs to.
    pub brand: Brand,
    /// Production origin; previews override it through [`Env`].
    pub base_url: &'static str,
    /// HTML pages.
    pub pages: &'static [PageDef],
    /// Full-page egui apps and embedded egui components.
    pub egui: &'static [EguiSurface],
    /// Visitor accounts; needs the Worker.
    pub accounts: Option<Accounts>,
    /// Worker routes; empty if there is no Worker.
    pub api: &'static [ApiRoute],
    /// Footer link groups.
    pub footer: &'static [LinkGroup],
    /// Notices shown with the footer.
    pub notices: &'static [Notice],
    /// `Some` for `*.spodeian.trade` apps, `None` for client sites.
    pub ecosystem: Option<&'static Ecosystem>,
    /// Forbidden and required wording. Browser code compiles `SITE` in, so declare these with
    /// [`GuardRules::for_build`]: a struct literal ships the terms, and the build's scan then
    /// finds them.
    pub guard: GuardRules,
    /// Decides the browser storage tiers.
    pub kind: SiteKind,
    /// Used only when the visitor and system give no theme answer.
    pub default_theme: ThemeMode,
}

impl SiteManifest {
    /// An empty brochure site, for `..SiteManifest::DEFAULTS`.
    pub const DEFAULTS: Self = Self {
        id: "",
        brand: Brand::EMPTY,
        base_url: "",
        pages: &[],
        egui: &[],
        accounts: None,
        api: &[],
        footer: &[],
        notices: &[],
        ecosystem: None,
        guard: GuardRules::NONE,
        kind: SiteKind::Brochure,
        default_theme: ThemeMode::Light,
    };

    /// Looks up a page definition by its stable `id`.
    ///
    /// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
    #[must_use]
    pub const fn page(&self, id: &str) -> Option<&'static PageDef> {
        let target = id.as_bytes();
        let mut i = 0;
        while i < self.pages.len() {
            let candidate = self.pages[i].id.as_bytes();
            if candidate.len() == target.len() {
                let mut j = 0;
                let mut eq = true;
                while j < candidate.len() {
                    if candidate[j] != target[j] {
                        eq = false;
                        break;
                    }
                    j += 1;
                }
                if eq {
                    return Some(&self.pages[i]);
                }
            }
            i += 1;
        }
        None
    }
}

/// Identity of the business or project.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct Brand {
    /// Display name.
    pub name: &'static str,
    /// Legal name.
    pub legal_name: &'static str,
    /// Australian Business Number.
    pub abn: &'static str,
    /// Short tagline.
    pub tagline: &'static str,
    /// Path of the logo asset.
    pub logo: &'static str,
    /// Accent colour as `#rrggbb`.
    pub accent: &'static str,
    /// Cloudflare Web Analytics token.
    pub analytics_token: &'static str,
    /// Booking provider URL.
    pub booking_url: &'static str,
    /// IANA time zone for showing dates, such as `"Australia/Sydney"`.
    pub time_zone: &'static str,
}

impl Brand {
    /// Every field empty, for `..Brand::EMPTY`.
    pub const EMPTY: Self = Self {
        name: "",
        legal_name: "",
        abn: "",
        tagline: "",
        logo: "",
        accent: "",
        analytics_token: "",
        booking_url: "",
        time_zone: "",
    };
}

/// One HTML page. Build it with [`page`].
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct PageDef {
    /// Stable key, used by views and tests.
    pub id: &'static str,
    /// A real path in every mode, such as `"/speaking"`.
    pub path: &'static str,
    /// Page title.
    pub title: &'static str,
    /// Meta description.
    pub description: &'static str,
    /// Where the page appears in navigation.
    pub nav: Nav,
    /// Text of the navigation link.
    pub nav_label: &'static str,
    /// Sitemap priority; `None` leaves the page out (404, thank-you pages).
    pub sitemap: Option<&'static str>,
    /// Old URLs that redirect here with a 301.
    pub aliases: &'static [&'static str],
    /// Where the HTML is made.
    pub render: Render,
    /// The whole page is still draft.
    pub draft: bool,
}

/// A build-rendered page, hidden from navigation and the sitemap until the builder methods
/// say otherwise. The navigation label starts as the title.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[must_use]
pub const fn page(
    id: &'static str,
    path: &'static str,
    title: &'static str,
    description: &'static str,
) -> PageDef {
    PageDef {
        id,
        path,
        title,
        description,
        nav: Nav::Hidden,
        nav_label: title,
        sitemap: None,
        aliases: &[],
        render: Render::Build,
        draft: false,
    }
}

impl PageDef {
    /// Places the page in navigation.
    #[must_use]
    pub const fn nav(mut self, nav: Nav) -> Self {
        self.nav = nav;
        self
    }

    /// Sets a navigation label different from the title.
    #[must_use]
    pub const fn label(mut self, nav_label: &'static str) -> Self {
        self.nav_label = nav_label;
        self
    }

    /// Lists the page in the sitemap with this priority.
    #[must_use]
    pub const fn sitemap(mut self, priority: &'static str) -> Self {
        self.sitemap = Some(priority);
        self
    }

    /// Redirects these old URLs to the page.
    #[must_use]
    pub const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    /// Changes where the HTML is made.
    #[must_use]
    pub const fn render(mut self, render: Render) -> Self {
        self.render = render;
        self
    }

    /// Marks the page as draft; production builds refuse it.
    #[must_use]
    pub const fn draft(mut self) -> Self {
        self.draft = true;
        self
    }
}

/// Where a page appears in navigation.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    /// Main navigation.
    Primary,
    /// Secondary navigation.
    Secondary,
    /// Footer only.
    FooterOnly,
    /// Not linked automatically.
    Hidden,
}

/// Where a page's HTML is made.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Render {
    /// Pre-rendered once at build time (the default).
    Build,
    /// Rendered by the Worker per request; needs a reason.
    Edge {
        /// Why the server must make this page.
        why: Trust,
    },
    /// A shell only; the app draws everything.
    Browser,
}

/// A content block, for pages the kit renders without project view code.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// A section heading.
    Heading(&'static str),
    /// A paragraph.
    Para(&'static str),
    /// A bulleted list.
    List(&'static [&'static str]),
    /// An image.
    Image {
        /// Path of the image.
        src: &'static str,
        /// Text alternative; empty marks a decorative image.
        alt: &'static str,
    },
    /// Questions and their answers.
    Faq(&'static [(&'static str, &'static str)]),
    /// A call-to-action link.
    Cta(Link),
    /// An embedded egui surface, by name.
    EguiSurface(&'static str),
}

/// A link.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// Link text.
    pub label: &'static str,
    /// Destination.
    pub href: &'static str,
}

/// A titled group of footer links.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct LinkGroup {
    /// Group heading.
    pub title: &'static str,
    /// Links in order.
    pub links: &'static [Link],
}

/// A notice every page carries.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct Notice {
    /// What sort of notice it is.
    pub kind: NoticeKind,
    /// Its wording.
    pub text: &'static str,
}

/// The sort of a [`Notice`].
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// What the service does and does not cover.
    Scope,
    /// Where to get urgent help.
    Crisis,
    /// General information.
    Info,
}

/// The family of apps a `*.spodeian.trade` app belongs to.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct Ecosystem {
    /// The hub's URL, for "back to hub" links.
    pub hub_url: &'static str,
    /// Domain of the shared preferences cookie.
    pub cookie_domain: &'static str,
    /// The apps in the family.
    pub entries: &'static [EcosystemEntry],
}

/// One app in the [`Ecosystem`].
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct EcosystemEntry {
    /// The app's manifest id.
    pub id: &'static str,
    /// Display title.
    pub title: &'static str,
    /// Short tagline.
    pub tagline: &'static str,
    /// Where it runs.
    pub url: &'static str,
}

/// Forbidden and required wording.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct GuardRules {
    /// Terms that must not appear.
    pub forbidden: &'static [&'static str],
    /// Terms that must appear.
    pub required: &'static [&'static str],
    /// Extra filler patterns, added to the built-in denylist.
    pub deny_patterns: &'static [&'static str],
    /// Exceptions, each printed in the build log.
    pub allow: &'static [Allow],
}

impl GuardRules {
    /// No project-specific rules.
    pub const NONE: Self = Self {
        forbidden: &[],
        required: &[],
        deny_patterns: &[],
        allow: &[],
    };

    /// Guard rules kept active during native/build and test targets, and stripped to
    /// [`GuardRules::NONE`] on non-test `wasm32` targets so forbidden terms are never
    /// compiled into shipped browser `.wasm` binaries.
    ///
    /// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
    #[must_use]
    pub const fn for_build(
        forbidden: &'static [&'static str],
        required: &'static [&'static str],
        deny_patterns: &'static [&'static str],
        allow: &'static [Allow],
    ) -> Self {
        #[cfg(any(not(target_arch = "wasm32"), test))]
        {
            Self {
                forbidden,
                required,
                deny_patterns,
                allow,
            }
        }
        #[cfg(all(target_arch = "wasm32", not(test)))]
        {
            let _ = (forbidden, required, deny_patterns, allow);
            Self::NONE
        }
    }
}

/// An exception to the guard.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct Allow {
    /// The pattern let through.
    pub pattern: &'static str,
    /// The file or const id where it is allowed.
    pub location: &'static str,
    /// Why.
    pub reason: &'static str,
}

/// What kind of site this is.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteKind {
    /// Mostly content.
    Brochure,
    /// An application that keeps state.
    App,
}

/// The environment a build or deployment is for (`SITE_ENV`).
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Env {
    /// Local development.
    Dev,
    /// A preview deployment: drafts visible, never indexed.
    Preview,
    /// The live site.
    Production,
}

/// An egui app or component.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct EguiSurface {
    /// Names the crate `egui-<name>`, its storage namespace and its bundle.
    pub name: &'static str,
    /// Where it goes.
    pub mount: Mount,
    /// Shown before load and without JavaScript.
    pub fallback: &'static str,
}

/// Where an [`EguiSurface`] goes.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mount {
    /// Owns a path, such as `"/app/"`.
    Page(&'static str),
    /// Placed inside pages.
    Embedded,
}

/// One Worker route.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct ApiRoute {
    /// Stable key.
    pub id: &'static str,
    /// HTTP method.
    pub method: Method,
    /// Path, such as `"/api/v1/enquiry"`.
    pub path: &'static str,
    /// Why this must run on the server; never empty.
    pub why: &'static [Trust],
    /// Who may call it.
    pub auth: Auth,
    /// What it does beyond answering.
    pub effects: &'static [Effect],
    /// Size and rate limits.
    pub limit: Limit,
}

/// HTTP method of an [`ApiRoute`].
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
    /// `PUT`.
    Put,
    /// `DELETE`.
    Delete,
}

/// Why a step can't happen at build time or in the browser.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// Uses a secret.
    Secret,
    /// Decides something the client must not.
    Authority,
    /// Writes data other people see.
    SharedWrite,
    /// Reads or writes data only some people may see.
    Private,
    /// Receives calls from outside, such as webhooks.
    Inbound,
}

/// Who may call an [`ApiRoute`].
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    /// Anyone.
    Public,
    /// A signed-in visitor.
    Session,
    /// Staff, behind Cloudflare Access.
    Admin,
}

/// A side effect of an [`ApiRoute`].
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Sends email.
    Email,
    /// Takes payment.
    Payment,
    /// Calls a webhook.
    Webhook,
    /// Calls an AI model.
    Ai,
    /// Calls this origin over HTTP.
    Http(&'static str),
    /// Writes to a storage binding.
    Store(Binding),
}

/// A Cloudflare storage binding.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    /// D1 database.
    D1,
    /// KV namespace.
    Kv,
    /// R2 bucket.
    R2,
}

/// Limits of an [`ApiRoute`].
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    /// Requests per IP address per minute.
    pub per_minute: u32,
    /// Largest request body in kilobytes.
    pub body_kb: u32,
}

impl Limit {
    /// This request rate, with a 16 KB body limit.
    #[must_use]
    pub const fn per_minute(per_minute: u32) -> Self {
        Self {
            per_minute,
            body_kb: 16,
        }
    }

    /// Changes the body limit.
    #[must_use]
    pub const fn body_kb(mut self, body_kb: u32) -> Self {
        self.body_kb = body_kb;
        self
    }
}

/// Visitor accounts.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct Accounts {
    /// Ways to sign in.
    pub methods: &'static [SignInMethod],
    /// Members have public profile pages.
    pub public_profiles: bool,
    /// Native apps sign in too.
    pub native_clients: bool,
}

impl Accounts {
    /// Passkeys with an emailed link as fallback, nothing public.
    pub const DEFAULTS: Self = Self {
        methods: &[SignInMethod::Passkey, SignInMethod::EmailLink],
        public_profiles: false,
        native_clients: false,
    };
}

/// A way to sign in. There are no passwords.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInMethod {
    /// WebAuthn passkey.
    Passkey,
    /// Emailed one-time link.
    EmailLink,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_set_only_what_they_name() {
        const PAGE: PageDef = page("a", "/a", "Title", "Description")
            .nav(Nav::Primary)
            .label("Short")
            .sitemap("0.8")
            .aliases(&["/old"])
            .draft();
        assert_eq!(
            (PAGE.nav, PAGE.nav_label, PAGE.title),
            (Nav::Primary, "Short", "Title")
        );
        assert_eq!((PAGE.sitemap, PAGE.aliases), (Some("0.8"), &["/old"][..]));
        assert_eq!((PAGE.render, PAGE.draft), (Render::Build, true));
        assert_eq!(
            Limit::per_minute(5).body_kb(8),
            Limit {
                per_minute: 5,
                body_kb: 8
            }
        );
    }

    #[test]
    fn site_page_lookup_and_guard_rules_for_build() {
        const PAGES: &[PageDef] = &[
            page("home", "/", "Home", "Home page description long enough."),
            page(
                "about",
                "/about",
                "About",
                "About page description long enough.",
            ),
        ];
        const GUARD: GuardRules = GuardRules::for_build(&["secret"], &["brand"], &["filler"], &[]);
        const MANIFEST: SiteManifest = SiteManifest {
            id: "test",
            pages: PAGES,
            guard: GUARD,
            ..SiteManifest::DEFAULTS
        };
        assert_eq!(MANIFEST.page("home").map(|p| p.path), Some("/"));
        assert_eq!(MANIFEST.page("about").map(|p| p.path), Some("/about"));
        assert!(MANIFEST.page("hom").is_none());
        assert!(MANIFEST.page("missing").is_none());
        assert_eq!(MANIFEST.guard.forbidden, &["secret"]);
        assert_eq!(MANIFEST.guard.required, &["brand"]);
        assert_eq!(MANIFEST.guard.deny_patterns, &["filler"]);
    }
}
