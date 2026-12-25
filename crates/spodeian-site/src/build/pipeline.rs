//! One publish pipeline for every project type: stages 1–4 (`check`, client build, pre-render,
//! finalise) and `dist/report.json`. Stages 5–7 run from the `xtask` commands.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build**

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fmt, fs, io};

use serde::{Deserialize, Serialize};

use super::finalise::{self, FinaliseOptions};
use crate::guard::{self, Severity};
use crate::manifest::{Env, Mount, PageDef, Render, SiteManifest};

const WASM: &str = "wasm32-unknown-unknown";

/// What the pipeline builds.
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone, Copy)]
pub struct Project<'a> {
    /// The workspace root.
    pub root: &'a Path,
    /// The site's manifest.
    pub site: &'a SiteManifest,
    /// Wording kept outside the manifest, as `(const id, text)`.
    pub content: &'a [(&'a str, &'a str)],
    /// `SITE_ENV`.
    pub env: Env,
}

/// `[workspace.metadata.spodeian]`: what `xtask` must know before compiling anything.
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Shape {
    /// The Leptos browser runtime.
    pub client: Client,
    /// There are API routes or edge pages.
    #[serde(default)]
    pub worker: bool,
    /// The site installs as an app.
    #[serde(default)]
    pub pwa: bool,
    /// Wrangler environment per `SITE_ENV`; `""` is the top level.
    #[serde(default)]
    pub wrangler_envs: BTreeMap<String, String>,
    /// Names of the Worker secrets production needs.
    #[serde(default)]
    pub secrets: Vec<String>,
    /// Domain that sends email; the site's host if unset.
    #[serde(default)]
    pub mail_domain: Option<String>,
    /// DKIM selector of the sending domain; Cloudflare Email Routing's if unset.
    #[serde(default)]
    pub dkim_selector: Option<String>,
    /// Largest compressed Worker `deploy` accepts, in KiB; 2048 if unset (the free plan
    /// stops at 3 MB).
    #[serde(default)]
    pub worker_budget_kb: Option<u32>,
}

/// The Leptos browser runtime of a [`Shape`].
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Client {
    /// Pre-rendered HTML only.
    None,
    /// Leptos islands.
    Islands,
    /// Whole-page hydration.
    Hydrate,
    /// Client-side rendering.
    Csr,
}

/// A content or consistency problem found by [`check`].
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Finding {
    /// Page id, const id or manifest part.
    pub location: String,
    /// What is wrong.
    pub problem: String,
    /// Only warns, so it doesn't fail the build.
    pub warning: bool,
    /// `Some(reason)` when a guard exception covers it; it is neither a warning nor a failure.
    pub allowed: Option<Cow<'static, str>>,
}

/// `dist/report.json`.
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Report {
    /// The commit built.
    pub build_id: String,
    /// `dev`, `preview` or `production`.
    pub env: Cow<'static, str>,
    /// `off` without a Worker, else `preview` or `live`.
    pub api_mode: Cow<'static, str>,
    /// Bytes of every file under `dist/public`.
    pub sizes: BTreeMap<String, u64>,
    /// What the checks found.
    pub findings: Vec<Finding>,
    /// Page paths.
    pub pages: Vec<Cow<'static, str>>,
    /// Worker routes with their reasons.
    pub routes: Vec<String>,
    /// Embedded egui surface names left unchecked because the site has edge pages.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchecked_surfaces: Vec<Cow<'static, str>>,
}

/// Why the pipeline stopped.
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug)]
pub struct Error(pub(crate) String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self(error.to_string())
    }
}

/// Stage 1: the content checks, then formatting and lints for the project's mode.
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// An error finding that no exception covers, a failing command, or unreadable project metadata.
pub fn check(project: &Project<'_>) -> Result<Vec<Finding>, Error> {
    let (shape, _, packages) = metadata(project.root)?;
    let findings = content_findings(project, &shape);
    verdict(&findings)?;
    run(project, &check_steps(project, &shape, &packages))?;
    Ok(findings)
}

/// Stages 1 to 4, then `dist/report.json`. Replaces `dist/public`, `dist/worker` and the report.
///
/// Uses [`finalise::default_page_html`] to pre-render `Render::Build` pages; see [`build_with`]
/// to supply a Leptos renderer.
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// As [`check`], or a failing client build, pre-render, or finalise scan. The report is still
/// written when checks fail, so the findings can be read from it.
pub fn build(project: &Project<'_>) -> Result<Report, Error> {
    build_with(project, |page| {
        Ok(finalise::default_page_html(project.site, page))
    })
}

/// Stages 1 to 4 with a custom page renderer, writing `dist/report.json`.
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// As [`build`].
pub fn build_with<F>(project: &Project<'_>, render_page: F) -> Result<Report, Error>
where
    F: FnMut(&PageDef) -> Result<String, Error>,
{
    build_opts(project, BuildOptions::default(), render_page)
}

/// How [`build_opts`] departs from a full build.
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuildOptions {
    /// Leave out fmt and clippy, for a caller that already ran them on this tree.
    pub skip_check: bool,
    /// Build for tests: the cheapest profile that still runs under `wrangler`, and no Worker
    /// size probe. [`Env`] still decides
    /// the content checks and `cfg`s. The output is never deployable.
    pub test: bool,
}

/// [`build_with`] with [`BuildOptions`].
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// As [`build`].
pub fn build_opts<F>(
    project: &Project<'_>,
    options: BuildOptions,
    render_page: F,
) -> Result<Report, Error>
where
    F: FnMut(&PageDef) -> Result<String, Error>,
{
    let (shape, target, packages) = metadata(project.root)?;
    let dist = project.root.join("dist");
    let public = dist.join("public");
    let report_path = dist.join("report.json");
    // An old report must not vouch for the files this build is about to replace.
    if report_path.exists() {
        fs::remove_file(&report_path)?;
    }
    let commit = super::deploy::checked_commit(project.root);
    let release = !options.test && project.env != Env::Dev;
    for old in [&public, &dist.join("worker")] {
        if old.exists() {
            fs::remove_dir_all(old)?;
        }
    }
    fs::create_dir_all(&public)?;

    let mut report = Report {
        build_id: build_id(project.root),
        env: env_name(project.env).into(),
        api_mode: api_mode(shape.worker, project.env).into(),
        sizes: BTreeMap::new(),
        findings: content_findings(project, &shape),
        pages: project.site.pages.iter().map(|p| p.path.into()).collect(),
        routes: project
            .site
            .api
            .iter()
            .map(|r| format!("{:?} {} {:?}", r.method, r.path, r.why))
            .collect(),
        unchecked_surfaces: Vec::new(),
    };
    let write = |report: &Report| -> Result<(), Error> {
        fs::write(&report_path, serde_json::to_vec_pretty(report)?)?;
        Ok(())
    };
    write(&report)?;
    verdict(&report.findings)?;
    if !options.skip_check {
        run(project, &check_steps(project, &shape, &packages))?;
    }
    if matches!(shape.client, Client::Islands | Client::Hydrate) {
        // Everything left here is copied into `dist/public`, so start empty.
        // shortcut: only under `target/`; another `site-root` may hold sources.
        let site = leptos_site_root(project.root)?;
        let site = Path::new(&site);
        if site.starts_with("target") && project.root.join(site).exists() {
            fs::remove_dir_all(project.root.join(site))?;
        }
    }
    let mut steps = client_steps(project, shape.client, &target, release);
    if shape.worker {
        steps.push(worker_step(project, release));
    }
    let profile: &[_] = if options.test { &TEST_PROFILE } else { &[] };
    run_with_vars(project, &steps, profile)?;
    // The project's own assets, then what cargo-leptos built; rendered pages go on top.
    copy_dir(&project.root.join("public"), &public)?;
    if matches!(shape.client, Client::Islands | Client::Hydrate) {
        copy_dir(&project.root.join(leptos_site_root(project.root)?), &public)?;
    }
    finalise::prerender(&public, project.site, render_page)?;
    if shape.client == Client::Csr {
        // Trunk's shell is hand-written; pre-rendered pages already carry these.
        let shell = public.join("index.html");
        let html = fs::read_to_string(&shell)?;
        fs::write(&shell, with_prefs_scripts(&html, project.site)?)?;
    }
    let app_version = project_version(project.root);
    let (finalise_out, finalise_res) = finalise::finalise_with_version(
        &public,
        project.site,
        &FinaliseOptions {
            env: project.env,
            client: shape.client,
            pwa: shape.pwa,
            build_id: report.build_id.clone(),
        },
        app_version.as_deref(),
    );
    report.findings.extend(finalise_out.findings);
    report.unchecked_surfaces = finalise_out
        .unchecked_surfaces
        .into_iter()
        .map(Cow::from)
        .collect();
    sizes(&public, &public, &mut report.sizes)?;
    write(&report)?;
    finalise_res?;
    if shape.worker && !options.test {
        // wrangler needs the finished `dist/public` to bundle against.
        let kib = super::deploy::worker_size(project.root, &shape, project.env)?;
        report
            .sizes
            .insert("worker (gzip)".to_string(), (kib * 1024.0) as u64);
        write(&report)?;
    }
    if !options.test {
        // Only a finished, optimised build gets these, so `deploy --prebuilt` can trust them.
        let mut json = serde_json::to_value(&report)?;
        json["deployable"] = true.into();
        json["clean"] =
            (commit.is_some() && commit == super::deploy::checked_commit(project.root)).into();
        fs::write(&report_path, serde_json::to_vec_pretty(&json)?)?;
    }
    Ok(report)
}

/// The build ID of a finished `dist/` that `deploy --prebuilt` may upload as it is.
pub(crate) fn prebuilt(project: &Project<'_>) -> Result<String, Error> {
    let refuse = |why: &str| Err(Error(format!("--prebuilt refused: {why}")));
    let Ok(bytes) = fs::read(project.root.join("dist/report.json")) else {
        return refuse("there is no dist/report.json to reuse");
    };
    let json: serde_json::Value = serde_json::from_slice(&bytes)?;
    let id = build_id(project.root);
    if json["deployable"] != true {
        return refuse("dist/ is not from a finished, optimised build");
    }
    if json["env"] != env_name(project.env) {
        return refuse("dist/ was built for another environment");
    }
    if json["build_id"] != id.as_str() {
        return refuse("dist/ was built from another commit");
    }
    if project.env == Env::Production && json["clean"] != true {
        return refuse("dist/ was built from a tree with uncommitted changes");
    }
    Ok(id)
}

/// Prints every finding and fails if any error has no exception.
pub(crate) fn verdict(findings: &[Finding]) -> Result<(), Error> {
    let mut failed = 0;
    for f in findings {
        let (problem, location) = (&f.problem, &f.location);
        match &f.allowed {
            Some(reason) => println!("allowed: {problem} in {location} ({reason})"),
            None if f.warning => println!("warning: {problem} in {location}"),
            None => {
                println!("error: {problem} in {location}");
                failed += 1;
            }
        }
    }
    if failed == 0 {
        Ok(())
    } else {
        Err(Error(format!("{failed} content check(s) failed")))
    }
}

/// Every string reachable from the manifest, as `(location, text)`.
fn texts(site: &SiteManifest) -> Vec<(&str, &str)> {
    let b = &site.brand;
    let brand = [
        b.name,
        b.legal_name,
        b.abn,
        b.tagline,
        b.logo,
        b.analytics_token,
        b.booking_url,
    ];
    let mut out: Vec<(&str, &str)> = brand.map(|text| ("brand", text)).to_vec();
    out.push(("base_url", site.base_url));
    for p in site.pages {
        out.extend([p.title, p.description, p.nav_label].map(|text| (p.id, text)));
    }
    for group in site.footer {
        out.push(("footer", group.title));
        for link in group.links {
            out.extend([("footer", link.label), ("footer", link.href)]);
        }
    }
    out.extend(site.notices.iter().map(|n| ("notices", n.text)));
    out.extend(site.egui.iter().map(|s| (s.name, s.fallback)));
    out.extend(site.ecosystem.map(|e| ("ecosystem", e.hub_url)));
    for entry in site.ecosystem.iter().flat_map(|e| e.entries) {
        out.extend([entry.title, entry.tagline, entry.url].map(|text| (entry.id, text)));
    }
    out
}

fn content_findings(project: &Project<'_>, shape: &Shape) -> Vec<Finding> {
    let site = project.site;
    let rules = &site.guard;
    let finding = |location: &str, problem: String| Finding {
        location: location.to_string(),
        problem,
        warning: false,
        allowed: None,
    };
    let mut all = texts(site);
    all.extend_from_slice(project.content);

    let mut found: Vec<Finding> = all
        .iter()
        .flat_map(|&(location, text)| {
            guard::check_text(text, location, rules)
                .into_iter()
                .map(move |f| Finding {
                    location: location.to_string(),
                    problem: format!("\"{}\"", f.pattern),
                    warning: f.severity == Severity::Warning,
                    allowed: f.allowed.map(Into::into),
                })
        })
        .collect();
    found.extend(
        guard::missing_required(all.iter().map(|&(_, text)| text), rules)
            .into_iter()
            .map(|term| finding("site", format!("required \"{term}\" is missing"))),
    );
    for p in site.pages {
        if p.draft && project.env == Env::Production {
            found.push(finding(p.id, "draft page in production".to_string()));
        }
        if !shape.worker && matches!(p.render, Render::Edge { .. }) {
            found.push(finding(p.id, "edge page but worker = false".to_string()));
        }
    }
    if !shape.worker && (!site.api.is_empty() || site.accounts.is_some()) {
        let problem = "API routes or accounts but worker = false".to_string();
        found.push(finding("site", problem));
    }
    if shape.worker
        && let Err(err) = super::deploy::require_isolated(project.root, shape, Env::Preview)
    {
        found.push(finding("wrangler.toml", err.to_string()));
    }
    found
}

/// A command and the directory it runs in.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Step {
    program: &'static str,
    args: Vec<OsString>,
    dir: PathBuf,
}

pub(crate) fn step<S: Into<OsString>>(
    program: &'static str,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
) -> Step {
    Step {
        program,
        args: args.into_iter().map(Into::into).collect(),
        dir: dir.to_path_buf(),
    }
}

/// Stage 3 for a project with a Worker: `crates/api` into `dist/worker`.
fn worker_step(project: &Project<'_>, release: bool) -> Step {
    let profile = if release { "--release" } else { "--dev" };
    step(
        "worker-build",
        &project.root.join("crates").join("api"),
        // `--out-dir` is relative to the crate.
        [profile, "--out-dir", "../../dist/worker"],
    )
}

/// The theme and menu scripts, as early in a shell's `<head>` as they can be without pushing
/// its `<meta charset>` back.
fn with_prefs_scripts(html: &str, site: &SiteManifest) -> Result<String, Error> {
    let head = html
        .find("<head>")
        .map(|at| at + "<head>".len())
        .ok_or_else(|| Error("index.html has no <head> tag".to_string()))?;
    let at = html
        .find("<meta charset")
        .and_then(|at| html.get(at..)?.find('>').map(|end| at + end + 1))
        .map_or(head, |after| after.max(head));
    let mut out = html.to_string();
    out.insert_str(
        at,
        &format!(
            "<script>{}</script><script>{}</script>",
            crate::prefs::head_script(site),
            crate::prefs::controls_script(site),
        ),
    );
    Ok(out)
}

/// Each workspace member's feature names.
pub(crate) type Packages = BTreeMap<String, BTreeSet<String>>;

/// Leptos projects follow the templates' layout: `web` is the browser crate, an optional `app`
/// holds what it shares with the server, and `crates/api` is the Worker (package `api`). Only
/// features those crates declare are passed, and only what ships to a browser is linted on wasm32.
fn check_steps(project: &Project<'_>, shape: &Shape, packages: &Packages) -> Vec<Step> {
    let clippy = |args: Vec<String>| {
        let head = std::iter::once("clippy".to_string());
        let tail = ["--", "-D", "warnings"].map(String::from);
        step("cargo", project.root, head.chain(args).chain(tail))
    };
    let owned = |args: &[&str]| args.iter().map(|&a| a.to_string()).collect::<Vec<_>>();
    let features = |mode: &str| {
        let on: Vec<String> = ["app", "web"]
            .into_iter()
            .filter(|name| packages.get(*name).is_some_and(|f| f.contains(mode)))
            .map(|name| format!("{name}/{mode}"))
            .collect();
        if on.is_empty() {
            Vec::new()
        } else {
            vec!["--features".to_string(), on.join(",")]
        }
    };
    let mode = match shape.client {
        Client::None => None,
        Client::Csr => Some("csr"),
        Client::Islands | Client::Hydrate => Some("hydrate"),
    };

    let fmt = ["fmt", "--all", "--", "--check"];
    let mut steps = vec![step("cargo", project.root, fmt)];
    let mut host = owned(&["--workspace", "--all-targets"]);
    if matches!(shape.client, Client::Islands | Client::Hydrate) {
        host.extend(features("ssr"));
    }
    steps.push(clippy(host));
    if let Some(mode) = mode {
        // Clippy also lints the members these depend on.
        let mut wasm = if packages.contains_key("web") {
            let surfaces = project.site.egui.iter().map(|s| format!("egui-{}", s.name));
            ["app", "web"]
                .into_iter()
                .map(String::from)
                .chain(surfaces)
                .filter(|name| packages.contains_key(name))
                .flat_map(|name| ["-p".to_string(), name])
                .collect()
        } else {
            // `xtask` only ever runs on the host.
            owned(&["--workspace", "--exclude", "xtask"])
        };
        wasm.extend(owned(&["--target", WASM]));
        wasm.extend(features(mode));
        steps.push(clippy(wasm));
    }
    if shape.worker {
        steps.push(clippy(owned(&["-p", "api", "--target", WASM])));
    }
    steps
}

/// Leptos bundles stay where cargo-leptos puts them, for the render stage; Trunk and
/// wasm-bindgen output goes straight to `dist/public`.
fn client_steps(project: &Project<'_>, client: Client, target: &Path, release: bool) -> Vec<Step> {
    let root = project.root;
    let public = root.join("dist").join("public");
    let optimised = |mut args: Vec<OsString>| {
        if release {
            args.push("--release".into());
        }
        args
    };
    let trunk = |dir: &Path, url: &str| {
        let out = public.join(url.trim_matches('/'));
        let args: Vec<OsString> = vec![
            "build".into(),
            "--public-url".into(),
            url.into(),
            "--dist".into(),
            out.into(),
        ];
        step("trunk", dir, optimised(args))
    };

    let mut steps = match client {
        Client::None => Vec::new(),
        Client::Islands | Client::Hydrate => {
            let args = ["leptos", "build", "--frontend-only"].map(OsString::from);
            let mut args = args.to_vec();
            // Even under `--test`: cargo-leptos's dev builds erase component types in the
            // browser only, so they cannot hydrate the pre-rendered pages.
            if project.env != Env::Dev {
                args.push("--release".into());
            }
            vec![step("cargo", root, args)]
        }
        Client::Csr => vec![trunk(root, "/")],
    };
    for surface in project.site.egui {
        let name = format!("egui-{}", surface.name);
        match surface.mount {
            Mount::Page(url) => steps.push(trunk(&root.join("crates").join(&name), url)),
            Mount::Embedded => {
                let args = ["build", "-p", &name, "--target", WASM].map(OsString::from);
                steps.push(step("cargo", root, optimised(args.to_vec())));
                let profile = if release { "release" } else { "debug" };
                let wasm = target
                    .join(WASM)
                    .join(profile)
                    .join(format!("{}.wasm", name.replace('-', "_")));
                let args: Vec<OsString> = vec![
                    "--target".into(),
                    "web".into(),
                    "--no-typescript".into(),
                    "--out-name".into(),
                    surface.name.into(),
                    "--out-dir".into(),
                    public.join("egui").join(surface.name).into(),
                    wasm.into(),
                ];
                steps.push(step("wasm-bindgen", root, args));
            }
        }
    }
    steps
}

/// The variables that add `--cfg spodeian_production` without dropping the project's own flags.
///
/// `RUSTFLAGS` replaces `.cargo/config.toml` flags, so it is extended only when already set.
/// Otherwise the per-target variables are used, which Cargo joins with the config's.
// shortcut: per-target flags hide a `[build] rustflags` entry; no project has one. Use
// `--config` on every cargo call if one appears (trunk and cargo-leptos can't pass it).
fn production_flags(var: impl Fn(&str) -> Option<String>, host: &str) -> Vec<(String, String)> {
    const CFG: &str = "--cfg spodeian_production";
    let extend = |name: &str, separator: &str, flags: &str| {
        let value = match var(name) {
            Some(old) if !old.is_empty() => format!("{old}{separator}{flags}"),
            _ => flags.to_string(),
        };
        (name.to_string(), value)
    };
    if var("CARGO_ENCODED_RUSTFLAGS").is_some() {
        let flags = CFG.replace(' ', "\u{1f}");
        return vec![extend("CARGO_ENCODED_RUSTFLAGS", "\u{1f}", &flags)];
    }
    if var("RUSTFLAGS").is_some() {
        return vec![extend("RUSTFLAGS", " ", CFG)];
    }
    [host, WASM]
        .map(|triple| {
            let triple = triple.to_uppercase().replace('-', "_");
            extend(&format!("CARGO_TARGET_{triple}_RUSTFLAGS"), " ", CFG)
        })
        .to_vec()
}

/// Preview trades some size for build time (plan §11.1). Set through Cargo's variables, so every
/// builder obeys and no project has to declare a profile.
const PREVIEW_PROFILE: [(&str, &str); 3] = [
    ("CARGO_PROFILE_RELEASE_LTO", "thin"),
    ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16"),
    ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "s"),
];

/// The profiles as `--test` needs them. Unoptimised egui wasm is over Cloudflare's 25 MiB
/// asset limit, and Leptos's debug-only hydration checks reject pages that release builds run.
/// The release values are for cargo-leptos, which stays in release (see `client_steps`).
const TEST_PROFILE: [(&str, &str); 7] = [
    ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
    ("CARGO_PROFILE_DEV_DEBUG", "false"),
    ("CARGO_PROFILE_DEV_STRIP", "debuginfo"),
    ("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false"),
    ("CARGO_PROFILE_RELEASE_LTO", "false"),
    ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "256"),
    ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "1"),
];

pub(crate) fn run(project: &Project<'_>, steps: &[Step]) -> Result<(), Error> {
    run_with_vars(project, steps, &[])
}

fn run_with_vars(
    project: &Project<'_>,
    steps: &[Step],
    extra: &[(&str, &str)],
) -> Result<(), Error> {
    let vars = match project.env {
        Env::Production => {
            let version = output(Command::new("rustc").arg("-vV"))?;
            let host = version
                .lines()
                .find_map(|l| l.strip_prefix("host: "))
                .ok_or_else(|| Error("rustc -vV names no host".to_string()))?;
            production_flags(|name| env::var(name).ok(), host)
        }
        Env::Preview => PREVIEW_PROFILE
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .to_vec(),
        Env::Dev => Vec::new(),
    };
    for s in steps {
        let line = format!("{} {:?}", s.program, s.args);
        println!("$ {line}");
        let status = Command::new(s.program)
            .args(&s.args)
            .current_dir(&s.dir)
            .env("SITE_ENV", env_name(project.env))
            .envs(vars.iter().map(|(k, v)| (k, v)))
            .envs(extra.iter().copied())
            .status()
            .map_err(|e| Error(format!("could not start {line}: {e}")))?;
        if !status.success() {
            return Err(Error(format!("failed ({status}): {line}")));
        }
    }
    Ok(())
}

fn output(command: &mut Command) -> Result<String, Error> {
    let out = command.output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(Error(format!("{command:?} failed: {stderr}")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The project's [`Shape`] and Cargo's target directory.
pub(crate) fn metadata(root: &Path) -> Result<(Shape, PathBuf, Packages), Error> {
    let json = output(
        Command::new("cargo")
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .current_dir(root),
    )?;
    let json: serde_json::Value = serde_json::from_str(&json)?;
    let shape = Shape::deserialize(&json["metadata"]["spodeian"])
        .map_err(|e| Error(format!("[workspace.metadata.spodeian]: {e}")))?;
    let target = json["target_directory"]
        .as_str()
        .ok_or_else(|| Error("cargo metadata names no target directory".to_string()))?;
    Ok((shape, PathBuf::from(target), packages(&json)))
}

fn packages(metadata: &serde_json::Value) -> Packages {
    let list = metadata["packages"].as_array();
    list.into_iter()
        .flatten()
        .filter_map(|package| {
            let features = package["features"].as_object();
            let names = features.into_iter().flat_map(|f| f.keys().cloned());
            Some((package["name"].as_str()?.to_string(), names.collect()))
        })
        .collect()
}

/// Reads `[workspace.package].version` or `[package].version` from `Cargo.toml`.
fn project_version(root: &Path) -> Option<String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).ok()?;
    let value: toml::Value = toml::from_str(&text).ok()?;
    value
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .or_else(|| value.get("package").and_then(|p| p.get("version")))
        .and_then(toml::Value::as_str)
        .map(str::to_string)
}

pub(crate) fn build_id(root: &Path) -> String {
    output(
        Command::new("git")
            .args(["rev-parse", "--short=12", "HEAD"])
            .current_dir(root),
    )
    .map_or_else(|_| "unknown".to_string(), |id| id.trim().to_string())
}

/// What `/api/health` must report.
pub(crate) const fn api_mode(worker: bool, env: Env) -> &'static str {
    match (worker, env) {
        (false, _) => "off",
        (true, Env::Production) => "live",
        (true, _) => "preview",
    }
}

const fn env_name(env: Env) -> &'static str {
    match env {
        Env::Dev => "dev",
        Env::Preview => "preview",
        Env::Production => "production",
    }
}

/// Where cargo-leptos puts the site: `site-root` of `[…metadata.leptos]`.
fn leptos_site_root(root: &Path) -> Result<String, Error> {
    let manifest: toml::Value = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)
        .map_err(|e| Error(format!("Cargo.toml: {e}")))?;
    Ok(site_root(&manifest).to_string())
}

fn site_root(manifest: &toml::Value) -> &str {
    ["workspace", "package"]
        .iter()
        .find_map(|table| manifest.get(table)?.get("metadata")?.get("leptos"))
        // A workspace lists its projects; a lone package has one table.
        .and_then(|leptos| leptos.as_array().map_or(Some(leptos), |a| a.first()))
        .and_then(|leptos| leptos.get("site-root")?.as_str())
        .unwrap_or("target/site")
}

/// Copies a folder's files over `to`; a missing folder copies nothing.
fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn sizes(public: &Path, dir: &Path, into: &mut BTreeMap<String, u64>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            sizes(public, &path, into)?;
        } else if let Ok(name) = path.strip_prefix(public) {
            let name = name.to_string_lossy().replace('\\', "/");
            into.insert(name, fs::metadata(&path)?.len());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::EguiSurface;

    #[test]
    fn a_report_reads_back_what_it_wrote() {
        let report = Report {
            env: "preview".into(),
            pages: vec!["/".into()],
            findings: vec![Finding {
                location: "home".into(),
                allowed: Some("quoted".into()),
                ..Finding::default()
            }],
            ..Report::default()
        };
        let json = serde_json::to_string(&report).unwrap();
        assert_eq!(serde_json::from_str::<Report>(&json).unwrap(), report);
    }

    fn lines(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|s| {
                let args: Vec<_> = s.args.iter().map(|a| a.to_string_lossy()).collect();
                format!("{} {}", s.program, args.join(" ")).replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn site_root_is_read_from_either_table() {
        let read = |text: &str| site_root(&toml::from_str(text).unwrap()).to_string();
        assert_eq!(
            read("[[workspace.metadata.leptos]]\nsite-root = \"a/b\""),
            "a/b"
        );
        assert_eq!(read("[package.metadata.leptos]\nsite-root = \"c\""), "c");
        assert_eq!(read("[workspace]"), "target/site");
    }

    /// The clippy steps (fmt left out) for a workspace of `(package, features)`.
    fn steps_for(
        client: Client,
        worker: bool,
        members: &[(&str, &[&str])],
        site: &SiteManifest,
    ) -> Vec<String> {
        let shape = Shape {
            client,
            worker,
            pwa: false,
            wrangler_envs: BTreeMap::new(),
            secrets: Vec::new(),
            mail_domain: None,
            dkim_selector: None,
            worker_budget_kb: None,
        };
        let project = Project {
            root: Path::new("r"),
            site,
            content: &[],
            env: Env::Preview,
        };
        let members: Vec<_> = members
            .iter()
            .map(|&(name, features)| {
                serde_json::json!({"name": name, "features":
                features.iter().map(|&f| (f, serde_json::json!([]))).collect::<BTreeMap<_, _>>()})
            })
            .collect();
        let packages = packages(&serde_json::json!({ "packages": members }));
        lines(&check_steps(&project, &shape, &packages)).split_off(1)
    }

    #[test]
    fn lints_pass_only_the_features_and_browser_crates_a_project_has() {
        const SITE: SiteManifest = SiteManifest {
            egui: &[EguiSurface {
                name: "chart",
                mount: Mount::Embedded,
                fallback: "",
            }],
            ..SiteManifest::DEFAULTS
        };
        // The template's layout, with a surface and a desktop crate that is not built for wasm32.
        let template: &[(&str, &[&str])] = &[
            ("app", &["ssr", "hydrate"]),
            ("web", &["hydrate"]),
            ("egui-chart", &[]),
            ("native", &[]),
        ];
        assert_eq!(
            steps_for(Client::Islands, false, template, &SITE),
            [
                "cargo clippy --workspace --all-targets --features app/ssr -- -D warnings",
                "cargo clippy -p app -p web -p egui-chart --target wasm32-unknown-unknown \
                 --features app/hydrate,web/hydrate -- -D warnings",
            ]
        );
        // No `app` crate: `web` holds both render modes.
        assert_eq!(
            steps_for(
                Client::Hydrate,
                false,
                &[("web", &["ssr", "hydrate"])],
                &SiteManifest::DEFAULTS
            ),
            [
                "cargo clippy --workspace --all-targets --features web/ssr -- -D warnings",
                "cargo clippy -p web --target wasm32-unknown-unknown --features web/hydrate \
                 -- -D warnings",
            ]
        );
        assert_eq!(
            steps_for(
                Client::Csr,
                false,
                &[("app", &["csr"]), ("web", &[]), ("native", &[])],
                &SiteManifest::DEFAULTS
            ),
            [
                "cargo clippy --workspace --all-targets -- -D warnings",
                "cargo clippy -p app -p web --target wasm32-unknown-unknown --features app/csr \
                 -- -D warnings",
            ]
        );
        // Without a `web` crate there is no telling which members ship, so all are linted.
        assert_eq!(
            steps_for(Client::Csr, false, &[("ui", &[])], &SiteManifest::DEFAULTS)[1],
            "cargo clippy --workspace --exclude xtask --target wasm32-unknown-unknown -- -D warnings"
        );
    }

    #[test]
    fn worker_and_shell_extras() {
        let steps = steps_for(Client::None, true, &[], &SiteManifest::DEFAULTS);
        assert_eq!(
            steps.last().unwrap(),
            "cargo clippy -p api --target wasm32-unknown-unknown -- -D warnings"
        );
        let project = Project {
            root: Path::new("r"),
            site: &SiteManifest::DEFAULTS,
            content: &[],
            env: Env::Preview,
        };
        assert_eq!(
            lines(&[worker_step(&project, true)]),
            ["worker-build --release --out-dir ../../dist/worker"]
        );
        assert_eq!(
            lines(&[worker_step(&project, false)]),
            ["worker-build --dev --out-dir ../../dist/worker"]
        );
        let html = with_prefs_scripts("<html><head><title>a</title>", project.site).unwrap();
        assert!(html.starts_with("<html><head><script>"), "{html}");
        let shell = "<html><head><meta charset=\"utf-8\"><title>a</title>";
        let html = with_prefs_scripts(shell, project.site).unwrap();
        assert!(
            html.starts_with("<html><head><meta charset=\"utf-8\"><script>"),
            "{html}"
        );
        assert!(html.ends_with("</script><title>a</title>"), "{html}");
        assert!(with_prefs_scripts("<html>", project.site).is_err());
    }

    #[test]
    fn client_build_per_mode_and_surface() {
        const SITE: SiteManifest = SiteManifest {
            egui: &[
                EguiSurface {
                    name: "app",
                    mount: Mount::Page("/app/"),
                    fallback: "",
                },
                EguiSurface {
                    name: "chart",
                    mount: Mount::Embedded,
                    fallback: "",
                },
            ],
            ..SiteManifest::DEFAULTS
        };
        let project = |site, env| Project {
            root: Path::new("r"),
            site,
            content: &[],
            env,
        };
        let build = |site, client, release| {
            let project = project(site, Env::Production);
            lines(&client_steps(&project, client, Path::new("t"), release))
        };
        const EMPTY: SiteManifest = SiteManifest::DEFAULTS;
        assert!(build(&EMPTY, Client::None, true).is_empty());
        assert_eq!(
            build(&EMPTY, Client::Hydrate, false),
            ["cargo leptos build --frontend-only --release"]
        );
        assert_eq!(
            build(&EMPTY, Client::Csr, false),
            ["trunk build --public-url / --dist r/dist/public/"]
        );
        assert_eq!(
            build(&SITE, Client::Csr, true),
            [
                "trunk build --public-url / --dist r/dist/public/ --release",
                "trunk build --public-url /app/ --dist r/dist/public/app --release",
                "cargo build -p egui-chart --target wasm32-unknown-unknown --release",
                "wasm-bindgen --target web --no-typescript --out-name chart \
                 --out-dir r/dist/public/egui/chart \
                 t/wasm32-unknown-unknown/release/egui_chart.wasm",
            ]
        );
    }

    /// The compiler really gets the cfg, as draft markers rely on it.
    #[test]
    fn production_cfg_reaches_the_compiler() {
        let root = env::temp_dir().join(format!("spodeian-cfg-{}", std::process::id()));
        fs::create_dir_all(root.join("src")).unwrap();
        let toml =
            "[package]\nname = \"cfg\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n";
        fs::write(root.join("Cargo.toml"), toml).unwrap();
        let lib =
            "#![allow(unexpected_cfgs)]\n#[cfg(spodeian_production)]\ncompile_error!(\"draft\");\n";
        fs::write(root.join("src/lib.rs"), lib).unwrap();
        let check = |env| {
            let project = Project {
                root: &root,
                site: &SiteManifest::DEFAULTS,
                content: &[],
                env,
            };
            run(&project, &[step("cargo", &root, ["check"])])
        };
        assert!(check(Env::Preview).is_ok());
        assert!(check(Env::Production).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn prebuilt_takes_only_a_finished_build_of_this_commit() {
        let root = env::temp_dir().join(format!("spodeian-prebuilt-{}", std::process::id()));
        fs::create_dir_all(root.join("dist")).unwrap();
        let project = |env| Project {
            root: &root,
            site: &SiteManifest::DEFAULTS,
            content: &[],
            env,
        };
        let id = build_id(&root);
        let report = |env: &str, id: &str, deployable: bool, clean: bool| {
            let json = serde_json::json!({
                "env": env, "build_id": id, "deployable": deployable, "clean": clean,
            });
            fs::write(root.join("dist/report.json"), json.to_string()).unwrap();
        };
        let refused = |env| prebuilt(&project(env)).unwrap_err().to_string();
        assert!(refused(Env::Preview).contains("no dist/report.json"));
        report("preview", &id, false, true);
        assert!(refused(Env::Preview).contains("finished"));
        report("preview", &id, true, false);
        assert_eq!(prebuilt(&project(Env::Preview)).unwrap(), id);
        assert!(refused(Env::Production).contains("another environment"));
        report("preview", "0000", true, true);
        assert!(refused(Env::Preview).contains("another commit"));
        report("production", &id, true, false);
        assert!(refused(Env::Production).contains("uncommitted"));
        report("production", &id, true, true);
        assert!(prebuilt(&project(Env::Production)).is_ok());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn production_cfg_keeps_other_flags() {
        let flags = |set: &'static [(&str, &str)]| {
            let var = |name: &str| {
                set.iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_string())
            };
            production_flags(var, "x86_64-pc-windows-msvc")
        };
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        let cfg = "--cfg spodeian_production";
        assert_eq!(
            flags(&[]),
            [
                pair("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS", cfg),
                pair("CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS", cfg),
            ]
        );
        assert_eq!(
            flags(&[("RUSTFLAGS", "-Dwarnings")]),
            [pair("RUSTFLAGS", "-Dwarnings --cfg spodeian_production")]
        );
        assert_eq!(
            flags(&[("CARGO_ENCODED_RUSTFLAGS", "-g")]),
            [pair(
                "CARGO_ENCODED_RUSTFLAGS",
                "-g\u{1f}--cfg\u{1f}spodeian_production"
            )]
        );
    }

    #[test]
    fn content_findings_checks_preview_binding_isolation_for_workers() {
        let root =
            std::env::temp_dir().join(format!("spodeian-site-isolation-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let shape = Shape {
            client: Client::None,
            worker: true,
            pwa: false,
            wrangler_envs: BTreeMap::new(),
            secrets: Vec::new(),
            mail_domain: None,
            dkim_selector: None,
            worker_budget_kb: None,
        };
        let project = Project {
            root: &root,
            site: &SiteManifest::DEFAULTS,
            content: &[],
            env: Env::Preview,
        };

        fs::write(
            root.join("wrangler.toml"),
            "[[kv_namespaces]]\nbinding = \"OUTBOX\"\nid = \"live\"\n\
             [[env.preview.kv_namespaces]]\nbinding = \"OUTBOX\"\nid = \"live\"\n",
        )
        .unwrap();
        let shared = content_findings(&project, &shape);
        assert!(
            shared.iter().any(|f| f.location == "wrangler.toml"),
            "{shared:?}"
        );

        fs::write(
            root.join("wrangler.toml"),
            "[[kv_namespaces]]\nbinding = \"OUTBOX\"\nid = \"live\"\n\
             [[ratelimits]]\nname = \"RATE_10\"\nnamespace_id = \"1001\"\n\
             [[env.preview.kv_namespaces]]\nbinding = \"OUTBOX\"\nid = \"prev\"\n\
             [[env.preview.ratelimits]]\nname = \"RATE_10\"\nnamespace_id = \"1002\"\n",
        )
        .unwrap();
        let isolated = content_findings(&project, &shape);
        assert!(
            !isolated.iter().any(|f| f.location == "wrangler.toml"),
            "{isolated:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
