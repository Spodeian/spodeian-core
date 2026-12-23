//! Exercises every `spodeian_site::build::xtask` command on the static fixture.

use std::fs;
use std::path::PathBuf;

use spodeian_site::build::xtask::{Command, XtaskConfig, run};
use spodeian_site::manifest::{Brand, Env, PageDef, SiteManifest, page};

const PAGES: &[PageDef] = &[page(
    "home",
    "/",
    "Home",
    "Weekly pottery classes and weekend workshops for adults.",
)];

pub(crate) const SITE: SiteManifest = SiteManifest {
    id: "pottery",
    brand: Brand {
        name: "Pottery",
        accent: "#b5532c",
        ..Brand::EMPTY
    },
    base_url: "https://pottery.test",
    pages: PAGES,
    ..SiteManifest::DEFAULTS
};

fn fixture_copy(name: &str) -> PathBuf {
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/static");
    let to = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    if to.exists() {
        fs::remove_dir_all(&to).unwrap();
    }
    fs::create_dir_all(to.join("src")).unwrap();
    for file in ["Cargo.toml", "src/lib.rs"] {
        fs::copy(from.join(file), to.join(file)).unwrap();
    }
    to
}

#[test]
fn every_xtask_command_runs_on_static_fixture() {
    let root = fixture_copy("xtask-static");
    let content = [("form.error", "Please provide your name")];
    let config = XtaskConfig::new(&root, &SITE, &content);

    // 1. css
    let css_msg = run(&config, Command::Css { out: None }).unwrap();
    assert!(css_msg.contains("style"), "{css_msg}");
    let kit_css = fs::read_to_string(root.join("style/_kit.scss")).unwrap();
    assert!(kit_css.contains("--sk-brand-accent: #b5532c;"));

    // 2. check: stops at the content checks, before fmt and clippy.
    let filler = [("hero", "Lorem ipsum")];
    let bad = XtaskConfig::new(&root, &SITE, &filler);
    let error = run(&bad, Command::Check { env: Env::Preview }).unwrap_err();
    assert!(error.to_string().contains("content check"), "{error}");

    // 3. prerender + finalise directly
    let staged = root.join("dist/staged");
    let pre_msg = run(
        &config,
        Command::Prerender {
            out: Some(staged.clone()),
        },
    )
    .unwrap();
    assert!(pre_msg.contains("prerendered"), "{pre_msg}");
    assert!(staged.join("index.html").is_file());

    let fin_msg = run(
        &config,
        Command::Finalise {
            env: Env::Preview,
            spa: false,
            embedded: false,
            out: Some(staged.clone()),
        },
    )
    .unwrap();
    assert!(fin_msg.contains("finalised"), "{fin_msg}");
    assert!(staged.join("sitemap.xml").is_file());
    assert!(staged.join("_headers").is_file());

    // 4. build
    let build_msg = run(
        &config,
        Command::Build {
            env: Env::Production,
            test: false,
            skip_check: true,
        },
    )
    .unwrap();
    assert!(build_msg.contains("production"), "{build_msg}");
    assert!(root.join("dist/report.json").is_file());
    assert!(root.join("dist/public/index.html").is_file());

    // 5. ci (this fixture has no e2e/ suite, so asking for it fails)
    let e2e_err = run(
        &config,
        Command::Ci {
            env: Env::Preview,
            e2e: true,
            test: false,
            skip_check: true,
        },
    )
    .unwrap_err();
    assert!(e2e_err.to_string().contains("e2e/"), "{e2e_err}");

    let ci_msg = run(
        &config,
        Command::Ci {
            env: Env::Preview,
            e2e: false,
            test: true,
            skip_check: true,
        },
    )
    .unwrap();
    assert!(ci_msg.contains("ci passed"), "{ci_msg}");
    assert!(root.join("target/ci").is_dir());

    // 6. new-page (and duplicate refusal)
    let new_msg = run(
        &config,
        Command::NewPage {
            id: "pricing".to_string(),
            title: "Pricing".to_string(),
        },
    )
    .unwrap();
    assert!(new_msg.contains("SITE.pages"), "{new_msg}");
    let rs = fs::read_to_string(root.join("crates/app/src/pages/pricing.rs")).unwrap();
    assert!(rs.contains("pub fn pricing_page()"));
    assert!(rs.contains("<h1>Pricing</h1>"));
    assert!(root.join("crates/app/src/pages/pricing.scss").is_file());
    assert!(
        run(
            &config,
            Command::NewPage {
                id: "pricing".to_string(),
                title: "Pricing".to_string(),
            },
        )
        .is_err()
    );
}

#[test]
fn release_stops_when_ci_fails() {
    let root = fixture_copy("release-stops");
    let remote = root.with_extension("git");
    if remote.exists() {
        fs::remove_dir_all(&remote).unwrap();
    }
    fs::write(root.join(".gitignore"), "target/\ndist/\nCargo.lock\n").unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=none"])
            .args(args)
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "--quiet", "--initial-branch=dev"]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "fixture"]);
    git(&["init", "--quiet", "--bare", remote.to_str().unwrap()]);
    git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    git(&["push", "--quiet", "origin", "dev", "dev:main"]);

    let content = [("hero", "Lorem ipsum dolor sit amet")];
    let config = XtaskConfig::new(&root, &SITE, &content);
    // No e2e suite and filler text: either must stop it before `gh` is reached.
    let error = run(&config, Command::Release).unwrap_err().to_string();
    assert!(error.contains("no e2e/ suite"), "{error}");
    fs::create_dir_all(root.join("e2e")).unwrap();
    fs::write(root.join("e2e/package.json"), "{}\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "e2e"]);
    git(&["push", "--quiet", "origin", "dev"]);
    let error = run(&config, Command::Release).unwrap_err().to_string();
    assert!(error.contains("content check"), "{error}");

    // A commit on main that dev lacks would make an unchecked merge.
    git(&["commit", "--quiet", "--allow-empty", "-m", "hotfix"]);
    git(&["push", "--quiet", "origin", "dev:main"]);
    git(&["reset", "--quiet", "--hard", "origin/dev"]);
    let error = run(&config, Command::Release).unwrap_err().to_string();
    assert!(error.contains("merge main into dev"), "{error}");
}
