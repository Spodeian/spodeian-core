//! Every rule of `SiteManifest::validate` fails on a manifest that breaks it, and broken
//! manifests don't compile.

use spodeian_site::manifest::{
    ApiRoute, Auth, EguiSurface, Limit, Method, Mount, Nav, PageDef, SiteManifest, Trust, page,
};

const D: &str = "A description that is comfortably longer than fifty characters.";
const HOME: PageDef = page("home", "/", "Home", D);

const fn route(id: &'static str) -> ApiRoute {
    ApiRoute {
        id,
        method: Method::Post,
        path: "/api/v1/x",
        why: &[Trust::Secret],
        auth: Auth::Public,
        effects: &[],
        limit: Limit::per_minute(5),
    }
}

fn rejects(site: SiteManifest, expected: &str) {
    let panic = std::panic::catch_unwind(move || site.validate()).expect_err(expected);
    let message = panic.downcast_ref::<String>().map_or("", String::as_str);
    assert!(message.contains(expected), "{message:?} lacks {expected:?}");
}

const fn pages(pages: &'static [PageDef]) -> SiteManifest {
    SiteManifest {
        pages,
        ..SiteManifest::DEFAULTS
    }
}

const fn api(api: &'static [ApiRoute]) -> SiteManifest {
    SiteManifest {
        api,
        ..pages(&[HOME])
    }
}

#[test]
fn accepts_a_sound_manifest() {
    // 160 two-byte characters: the limit counts characters, not bytes.
    const LONG: &str = "éééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééé";
    const SITE: SiteManifest = SiteManifest {
        pages: &[HOME, page("a", "/a", "A", LONG).nav(Nav::Primary)],
        api: &[route("one")],
        egui: &[EguiSurface {
            name: "app",
            mount: Mount::Page("/app/"),
            fallback: "",
        }],
        ..SiteManifest::DEFAULTS
    };
    const _: () = SITE.validate();
}

#[test]
fn rejects_broken_pages() {
    rejects(pages(&[]), "no page has the path '/'");
    rejects(
        pages(const { &[HOME, page("a", "a", "A", D)] }),
        "must start with '/': a",
    );
    rejects(
        pages(const { &[HOME, page("home", "/a", "A", D)] }),
        "duplicate page id: home",
    );
    rejects(
        pages(const { &[HOME, page("a", "/", "A", D)] }),
        "duplicate page path: /",
    );
    rejects(
        pages(const { &[page("home", "/", "Home", "Too short")] }),
        "50-160 characters: home",
    );
    rejects(
        pages(&[const { HOME.nav(Nav::Primary).label("") }]),
        "needs a nav_label: home",
    );
    rejects(
        SiteManifest {
            egui: &[EguiSurface {
                name: "app",
                mount: Mount::Page("/"),
                fallback: "",
            }],
            ..pages(&[HOME])
        },
        "mounted on a page's path: /",
    );
}

#[test]
fn rejects_broken_routes() {
    rejects(
        api(&[const {
            ApiRoute {
                why: &[],
                ..route("bare")
            }
        }]),
        "no Trust reason: bare",
    );
    rejects(
        api(&[const {
            ApiRoute {
                method: Method::Get,
                why: &[Trust::SharedWrite],
                ..route("read")
            }
        }]),
        "only by SharedWrite: read",
    );
    rejects(
        api(&[const {
            ApiRoute {
                why: &[Trust::Private],
                ..route("me")
            }
        }]),
        "must not be Auth::Public: me",
    );
    rejects(
        api(const { &[route("one"), route("one")] }),
        "duplicate API route id: one",
    );
    rejects(
        api(const { &[route("one"), route("two")] }),
        "duplicate API method and path",
    );
}

#[test]
fn broken_manifests_do_not_compile() {
    trybuild::TestCases::new().compile_fail("tests/ui/*.rs");
}

#[test]
fn drafts_fail_only_in_production() {
    let site = pages(&[const { HOME.draft() }]);
    if cfg!(spodeian_production) {
        rejects(site, "draft page in a production build: home");
    } else {
        site.validate();
    }
}

mod proptests {
    use proptest::prelude::*;
    use spodeian_site::prefs::{
        ColorblindMode, FontScale, MotionPreference, Preferences, ThemeMode,
    };

    fn arb_theme() -> impl Strategy<Value = Option<ThemeMode>> {
        prop_oneof![
            Just(None),
            Just(Some(ThemeMode::Dark)),
            Just(Some(ThemeMode::Light)),
            Just(Some(ThemeMode::HighContrastDark)),
            Just(Some(ThemeMode::HighContrastLight)),
        ]
    }

    fn arb_motion() -> impl Strategy<Value = Option<MotionPreference>> {
        prop_oneof![
            Just(None),
            Just(Some(MotionPreference::Reduced)),
            Just(Some(MotionPreference::Full)),
        ]
    }

    fn arb_colorblind() -> impl Strategy<Value = ColorblindMode> {
        prop_oneof![
            Just(ColorblindMode::None),
            Just(ColorblindMode::Deuteranopia),
            Just(ColorblindMode::Protanopia),
            Just(ColorblindMode::Tritanopia),
            Just(ColorblindMode::Monochrome),
        ]
    }

    proptest! {
        #[test]
        fn preferences_encode_decode_round_trips(
            theme in arb_theme(),
            dyslexia in any::<bool>(),
            motion in arb_motion(),
            raw_scale in 0.5f32..=2.5f32,
            colorblind in arb_colorblind(),
        ) {
            let prefs = Preferences {
                theme,
                dyslexia,
                motion,
                font_scale: FontScale::new(raw_scale),
                colorblind,
            };
            let encoded = prefs.encode();
            let decoded = Preferences::decode(&encoded);
            prop_assert_eq!(decoded, prefs);
        }

        #[test]
        fn preferences_decode_never_panics(s in ".*") {
            let decoded = Preferences::decode(&s);
            let v = decoded.font_scale.value();
            prop_assert!(v.is_finite());
            prop_assert!((FontScale::MIN..=FontScale::MAX).contains(&v));
        }
    }
}
