//! Runs the pipeline on the static fixture.

use std::fs;
use std::path::PathBuf;

use spodeian_site::build::finalise::default_page_html;
use spodeian_site::build::finalise::{FinaliseOptions, finalise};
use spodeian_site::build::pipeline::{BuildOptions, Client, Project, build_opts};
use spodeian_site::manifest::{Brand, EguiSurface, Env, Mount, PageDef, SiteManifest, page};

const PAGES: &[PageDef] = &[page(
    "home",
    "/",
    "Home",
    "Weekly pottery classes and weekend workshops for adults.",
)];
const SITE: SiteManifest = SiteManifest {
    id: "pottery",
    brand: Brand {
        name: "Pottery",
        ..Brand::EMPTY
    },
    base_url: "https://pottery.test",
    pages: PAGES,
    ..SiteManifest::DEFAULTS
};
const DRAFT: SiteManifest = SiteManifest {
    pages: &[page("new", "/new", "New", "Not ready.").draft()],
    ..SITE
};

/// A copy, so the build writes nothing into the source tree.
fn fixture() -> PathBuf {
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/static");
    let to = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("static");
    fs::create_dir_all(to.join("src")).unwrap();
    for file in ["Cargo.toml", "src/lib.rs"] {
        fs::copy(from.join(file), to.join(file)).unwrap();
    }
    to
}

#[test]
fn static_fixture_checks_builds_and_reports() {
    let root = fixture();
    let report_path = root.join("dist/report.json");
    // fmt and clippy are the project's own CI; here only the pipeline is under test.
    let options = BuildOptions {
        skip_check: true,
        test: false,
    };
    let run = |site, content, env| {
        let project = Project {
            root: &root,
            site,
            content,
            env,
        };
        build_opts(&project, options, |page| Ok(default_page_html(site, page)))
    };

    let report = run(
        &SITE,
        &[("form.error", "Please provide your name")],
        Env::Production,
    )
    .unwrap();
    assert_eq!((&*report.env, &*report.api_mode), ("production", "off"));
    assert!(report.findings.iter().all(|f| f.warning));
    assert_eq!(report.findings.len(), 1);
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
    assert_eq!(json["deployable"], true);
    assert_eq!(json["pages"][0], "/");
    assert_eq!(json["findings"][0]["warning"], true);
    assert!(root.join("dist/public").is_dir());
    for file in [
        "index.html",
        "sitemap.xml",
        "robots.txt",
        "_headers",
        ".well-known/spodeian-app.json",
    ] {
        assert!(root.join("dist/public").join(file).is_file(), "{file}");
        assert!(report.sizes.contains_key(file), "{file}");
    }
    let app_manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(root.join("dist/public/.well-known/spodeian-app.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(app_manifest["version"], "0.1.0");

    const WITH_UNUSED_SURFACE: SiteManifest = SiteManifest {
        egui: &[EguiSurface {
            name: "chart",
            mount: Mount::Embedded,
            fallback: "Chart",
        }],
        ..SITE
    };
    let surface_err = finalise(
        &root.join("dist/public"),
        &WITH_UNUSED_SURFACE,
        &FinaliseOptions {
            env: Env::Production,
            client: Client::None,
            pwa: false,
            build_id: report.build_id.clone(),
        },
    )
    .unwrap_err();
    assert!(
        surface_err.to_string().contains("content check"),
        "{surface_err}"
    );

    let error = run(&SITE, &[("body", "Lorem ipsum")], Env::Preview).unwrap_err();
    assert_eq!(error.to_string(), "2 content check(s) failed");
    assert!(fs::read_to_string(&report_path).unwrap().contains("body"));

    assert!(run(&DRAFT, &[], Env::Production).is_err());
    // A failed build leaves a report that `deploy --prebuilt` must not trust.
    assert!(
        !fs::read_to_string(&report_path)
            .unwrap()
            .contains("deployable")
    );
}
