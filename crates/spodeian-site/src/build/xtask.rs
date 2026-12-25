//! The shared `xtask` CLI front end (§11.1): `check`, `css`, `prerender`, `finalise`,
//! `build`, `ci`, `new-page`, `deploy`, `serve`, `seed`, `rollback`, `release` and `doctor`.
//!
//! Each project's `xtask` parses its CLI into [`Command`] and calls [`run`] or [`run_with`]
//! against its [`SiteManifest`].
//!
//! **Stability: Experimental**
//!
//! **Contexts: build**

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use super::deploy;
use super::finalise::{self, FinaliseOptions};
use super::pipeline::{self, BuildOptions, Client, Error, Project, build_id, metadata, step};
use crate::manifest::{Env, PageDef, SiteManifest};

/// Settings passed by a project's `xtask` binary to [`run`] / [`run_with`].
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone)]
pub struct XtaskConfig<'a> {
    /// Workspace root containing `Cargo.toml`.
    pub root: &'a Path,
    /// Site manifest.
    pub site: &'a SiteManifest,
    /// Wording kept outside the manifest, as `(const id, text)`.
    pub content: &'a [(&'a str, &'a str)],
    /// Destination path for `xtask css` when `--out` is omitted (defaults to `style/_kit.scss`).
    pub css_path: PathBuf,
}

impl<'a> XtaskConfig<'a> {
    /// Builds default `xtask` settings for `root`, `site`, and `content`.
    ///
    /// **Stability: Experimental** · **Contexts: build**
    #[must_use]
    pub fn new(root: &'a Path, site: &'a SiteManifest, content: &'a [(&'a str, &'a str)]) -> Self {
        // `<crate>/..` or `<crate>/../..`, as an `xtask` names its workspace: Trunk compares paths literally.
        let mut trimmed = root;
        let mut ups = 0usize;
        while trimmed.ends_with("..") {
            let Some(parent) = trimmed.parent() else {
                break;
            };
            trimmed = parent;
            ups += 1;
        }
        let mut resolved = Some(trimmed);
        for _ in 0..ups {
            resolved = resolved.and_then(Path::parent);
        }
        let root = resolved
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(root);
        Self {
            root,
            site,
            content,
            css_path: root.join("style/_kit.scss"),
        }
    }

    const fn project(&self, env: Env) -> Project<'_> {
        Project {
            root: self.root,
            site: self.site,
            content: self.content,
            env,
        }
    }
}

/// Parsed `xtask` subcommand (§11.1).
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Stages 1–4 into `dist/`.
    Build {
        /// Target environment (`SITE_ENV`).
        env: Env,
        /// `--test`: unoptimised, for tests; never deployable.
        test: bool,
        /// `--skip-check`: fmt and clippy already ran on this tree.
        skip_check: bool,
    },
    /// Content checks, manifest validation, fmt, and mode clippy.
    Check {
        /// Target environment.
        env: Env,
    },
    /// Local CI: `check`, `cargo test --workspace`, and `build`, recording pass/fail per commit.
    ///
    /// The older form: from the command line, a bare `ci`, `ci --quick` and `ci --with "step"`
    /// run `tools/local-ci.sh` instead (see [`main_with`]). This goes in the next major version.
    Ci {
        /// Target environment.
        env: Env,
        /// Also run Playwright in `e2e/`, whose `webServer` starts `xtask serve`.
        e2e: bool,
        /// `--test`: unoptimised build; posts no status.
        test: bool,
        /// `--skip-check`: no fmt or clippy; posts no status.
        skip_check: bool,
    },
    /// Renders every `Render::Build` page into `public/`.
    Prerender {
        /// Output directory (defaults to `<root>/dist/public`).
        out: Option<PathBuf>,
    },
    /// Stage 4: service worker, sitemap, robots, `_headers`, app manifest, and artifact scans.
    Finalise {
        /// Target environment.
        env: Env,
        /// Treat output as a client-side SPA shell.
        spa: bool,
        /// Embedded egui surface (disables SW precaching).
        embedded: bool,
        /// Output directory (defaults to `<root>/dist/public`).
        out: Option<PathBuf>,
    },
    /// Regenerates `_kit.scss` from design tokens and `SITE.brand.accent`.
    Css {
        /// Output file path (defaults to `XtaskConfig::css_path`).
        out: Option<PathBuf>,
    },
    /// Scaffolds `pages/<id>.rs`, `pages/<id>.scss`, and prints the `PageDef` snippet.
    NewPage {
        /// Kebab-case page id (`[a-z0-9-]`).
        id: String,
        /// Human-readable page title.
        title: String,
    },
    /// `build`, then migrations, `wrangler deploy` and the smoke check.
    Deploy {
        /// Target environment; required.
        env: Env,
        /// `--prebuilt`: upload the finished `dist/` of this commit instead of building.
        prebuilt: bool,
    },
    /// Serves `dist/` as deployed, with local bindings.
    Serve {
        /// `preview` or `dev`.
        env: Env,
    },
    /// Loads `fixtures/seed/` into local or preview bindings.
    Seed {
        /// `dev` is local; `preview` is the preview bindings.
        env: Env,
    },
    /// Asks the Worker to rebuild every published profile file from its database (the
    /// `profiles-republish` route), for after a page template changes.
    Republish {
        /// `preview` or `production`.
        env: Env,
        /// The Worker's address; defaults to the site's `base_url` (needed for preview).
        url: Option<String>,
    },
    /// Restores the version recorded by the last deploy.
    Rollback {
        /// Target environment; required.
        env: Env,
    },
    /// `tools/release.sh`: the full local checks on `dev`, then the `dev` → `main` merge.
    Release,
    /// Checks this machine's tools and clone; with `production`, the domain and email too.
    Doctor {
        /// `production` adds the live domain checks.
        env: Env,
    },
}

fn parse_env_for(source: &str, value: &str) -> Result<Env, Error> {
    match value {
        "dev" => Ok(Env::Dev),
        "preview" => Ok(Env::Preview),
        "production" | "prod" => Ok(Env::Production),
        other => Err(Error(format!(
            "unknown {source} '{other}' (expected dev, preview, or production)"
        ))),
    }
}

fn parse_env(value: &str) -> Result<Env, Error> {
    parse_env_for("--env", value)
}

fn default_env(site_env: Option<&str>) -> Result<Env, Error> {
    match site_env.map(str::trim).filter(|s| !s.is_empty()) {
        Some(value) => parse_env_for("SITE_ENV", value),
        None => Ok(Env::Preview),
    }
}

fn next_flag_value<'a>(
    flag: &str,
    iter: &mut impl Iterator<Item = &'a str>,
) -> Result<String, Error> {
    iter.next()
        .map(str::to_owned)
        .ok_or_else(|| Error(format!("{flag} expects a value")))
}

/// Parses `xtask` CLI arguments (without `argv[0]`).
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// Returns an error if the subcommand is missing/unknown, required positional arguments are
/// omitted, or an unknown flag is passed.
pub fn parse_args<I, S>(args: I) -> Result<Command, Error>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    parse_args_with_site_env(args, std::env::var("SITE_ENV").ok().as_deref())
}

fn parse_args_with_site_env<I, S>(args: I, site_env: Option<&str>) -> Result<Command, Error>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let collected: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    let mut iter = collected.iter().map(String::as_str);
    let Some(sub) = iter.next() else {
        return Err(Error(
            "expected subcommand: build | check | ci | prerender | finalise | css | new-page | \
             deploy | serve | seed | rollback | release | doctor"
                .to_string(),
        ));
    };

    match sub {
        "build" => {
            let mut env = default_env(site_env)?;
            let (mut test, mut skip_check) = (false, false);
            while let Some(arg) = iter.next() {
                match arg {
                    "--env" => env = parse_env(&next_flag_value("--env", &mut iter)?)?,
                    "--test" => test = true,
                    "--skip-check" => skip_check = true,
                    other => return Err(Error(format!("unexpected argument for build: {other}"))),
                }
            }
            Ok(Command::Build {
                env,
                test,
                skip_check,
            })
        }
        "check" => {
            let mut env = default_env(site_env)?;
            while let Some(arg) = iter.next() {
                match arg {
                    "--env" => env = parse_env(&next_flag_value("--env", &mut iter)?)?,
                    other => return Err(Error(format!("unexpected argument for check: {other}"))),
                }
            }
            Ok(Command::Check { env })
        }
        "ci" => {
            let mut env = default_env(site_env)?;
            let (mut e2e, mut test, mut skip_check) = (false, false, false);
            while let Some(arg) = iter.next() {
                match arg {
                    "--env" => env = parse_env(&next_flag_value("--env", &mut iter)?)?,
                    "--e2e" => e2e = true,
                    "--test" => test = true,
                    "--skip-check" => skip_check = true,
                    other => return Err(Error(format!("unexpected argument for ci: {other}"))),
                }
            }
            Ok(Command::Ci {
                env,
                e2e,
                test,
                skip_check,
            })
        }
        "prerender" => {
            let mut out = None;
            while let Some(arg) = iter.next() {
                match arg {
                    "--out" => out = Some(PathBuf::from(next_flag_value("--out", &mut iter)?)),
                    other => {
                        return Err(Error(format!("unexpected argument for prerender: {other}")));
                    }
                }
            }
            Ok(Command::Prerender { out })
        }
        "finalise" => {
            let mut env = default_env(site_env)?;
            let mut spa = false;
            let mut embedded = false;
            let mut out = None;
            while let Some(arg) = iter.next() {
                match arg {
                    "--env" => env = parse_env(&next_flag_value("--env", &mut iter)?)?,
                    "--spa" => spa = true,
                    "--embedded" => embedded = true,
                    "--out" => out = Some(PathBuf::from(next_flag_value("--out", &mut iter)?)),
                    other => {
                        return Err(Error(format!("unexpected argument for finalise: {other}")));
                    }
                }
            }
            Ok(Command::Finalise {
                env,
                spa,
                embedded,
                out,
            })
        }
        "css" => {
            let mut out = None;
            while let Some(arg) = iter.next() {
                match arg {
                    "--out" => out = Some(PathBuf::from(next_flag_value("--out", &mut iter)?)),
                    other => return Err(Error(format!("unexpected argument for css: {other}"))),
                }
            }
            Ok(Command::Css { out })
        }
        "new-page" => {
            let id = next_flag_value("new-page <id>", &mut iter)?;
            let title = next_flag_value("new-page <title>", &mut iter)?;
            if let Some(extra) = iter.next() {
                return Err(Error(format!("unexpected argument for new-page: {extra}")));
            }
            Ok(Command::NewPage { id, title })
        }
        "deploy" | "serve" | "seed" | "rollback" | "doctor" => {
            let (mut env, mut prebuilt) = (None, false);
            while let Some(arg) = iter.next() {
                match arg {
                    "--env" => env = Some(parse_env(&next_flag_value("--env", &mut iter)?)?),
                    "--prebuilt" if sub == "deploy" => prebuilt = true,
                    other => return Err(Error(format!("unexpected argument for {sub}: {other}"))),
                }
            }
            // What changes a deployment names its target; local tools default to dev.
            let named = || env.ok_or_else(|| Error(format!("{sub} needs --env")));
            Ok(match sub {
                "deploy" => Command::Deploy {
                    env: named()?,
                    prebuilt,
                },
                "rollback" => Command::Rollback { env: named()? },
                "doctor" => Command::Doctor {
                    env: match env {
                        Some(env) => env,
                        None => default_env(site_env)?,
                    },
                },
                "serve" => Command::Serve {
                    env: match env {
                        Some(env) => env,
                        None => default_env(site_env)?,
                    },
                },
                _ => Command::Seed {
                    env: env.unwrap_or(Env::Dev),
                },
            })
        }
        "republish" => {
            let (mut env, mut url) = (None, None);
            while let Some(arg) = iter.next() {
                match arg {
                    "--env" => env = Some(parse_env(&next_flag_value("--env", &mut iter)?)?),
                    "--url" => url = Some(next_flag_value("--url", &mut iter)?),
                    other => return Err(Error(format!("unexpected argument for {sub}: {other}"))),
                }
            }
            let env = env.ok_or_else(|| Error("republish needs --env".into()))?;
            Ok(Command::Republish { env, url })
        }
        "release" => match iter.next() {
            Some(extra) => Err(Error(format!("unexpected argument for {sub}: {extra}"))),
            None => Ok(Command::Release),
        },
        other => Err(Error(format!("unknown subcommand: {other}"))),
    }
}

/// Generates `_kit.scss` from `spodeian-tokens` and optional `site.brand.accent`.
///
/// **Stability: Experimental** · **Contexts: build**
#[must_use]
pub fn emit_kit_scss(site: &SiteManifest) -> String {
    let mut out = String::from(
        // A CSS comment, so the file also works as a plain stylesheet.
        "/* Generated by `xtask css` from spodeian-tokens + SiteManifest; do not hand-edit. */\n\n",
    );
    out.push_str(&spodeian_tokens::theme_stylesheet("sk-"));
    out.push('\n');
    out.push_str(&spodeian_tokens::MotionPreference::system_preference_css(
        "sk-",
    ));
    out.push('\n');
    out.push_str(include_str!("shell.css"));
    if !site.brand.accent.is_empty() {
        let _ = writeln!(
            out,
            "\n:root {{\n  --sk-brand-accent: {};\n}}",
            site.brand.accent
        );
    }
    out
}

fn validate_page_id(id: &str) -> Result<(), Error> {
    let valid = !id.is_empty()
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if valid {
        Ok(())
    } else {
        Err(Error(format!(
            "page id '{id}' must use lowercase ASCII letters, digits, or internal hyphens"
        )))
    }
}

/// `target/ci/<sha>`: `pass`, `pass e2e`, `pass partial` or `fail`; `unrecorded` if the run was not of a clean
/// commit, so nothing can mistake it for one.
fn record_ci(
    root: &Path,
    commit: Option<&str>,
    passed: &str,
    result: &Result<(), Error>,
) -> Result<PathBuf, Error> {
    let name = commit.map_or_else(|| build_id(root), str::to_string);
    let stamp = root.join("target/ci").join(&name);
    if let Some(parent) = stamp.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = match (commit, result) {
        (None, _) => "unrecorded: not a clean commit\n".to_string(),
        (Some(_), Ok(())) => format!("{passed}\n"),
        (Some(_), Err(err)) => format!("fail: {err}\n"),
    };
    fs::write(&stamp, body)?;
    Ok(stamp)
}

fn scaffold_page(root: &Path, id: &str, title: &str) -> Result<String, Error> {
    validate_page_id(id)?;
    let module_ident = id.replace('-', "_");
    let fn_name = format!("{module_ident}_page");
    let rs_path = root.join("crates/app/src/pages").join(format!("{id}.rs"));
    let scss_path = root.join("crates/app/src/pages").join(format!("{id}.scss"));
    for existing in [&rs_path, &scss_path] {
        if existing.exists() {
            return Err(Error(format!(
                "refusing to overwrite existing file {}",
                existing.display()
            )));
        }
    }
    for path in [&rs_path, &scss_path] {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
    }
    let rs = format!(
        "use leptos::prelude::*;\n\n#[component]\npub fn {fn_name}() -> impl IntoView {{\n    view! {{\n        <section class=\"page-{id}\">\n            <h1>{title}</h1>\n        </section>\n    }}\n}}\n"
    );
    let scss = format!(".page-{id} {{\n  display: block;\n}}\n");
    fs::write(&rs_path, rs)?;
    fs::write(&scss_path, scss)?;
    Ok(format!(
        "created {} and {}; add page(\"{id}\", \"/{id}\", \"{title}\", \"TODO: page summary\") to SITE.pages",
        rs_path.display(),
        scss_path.display()
    ))
}

/// `check`, tests, `build` and, with `e2e`, Playwright; records and posts the result.
fn ci<F>(
    config: &XtaskConfig<'_>,
    env: Env,
    e2e: bool,
    options: BuildOptions,
    render_page: F,
) -> Result<PathBuf, Error>
where
    F: FnMut(&PageDef) -> Result<String, Error>,
{
    let project = config.project(env);
    let before = deploy::checked_commit(config.root);
    let outcome: Result<(), Error> = (|| {
        let suite = config.root.join("e2e");
        if e2e && !suite.is_dir() {
            return Err(Error("ci --e2e: this project has no e2e/ suite".into()));
        }
        if !options.skip_check {
            pipeline::check(&project)?;
        }
        pipeline::run(
            &project,
            &[step("cargo", config.root, ["test", "--workspace"])],
        )?;
        // fmt and clippy ran above, or the caller says they already have.
        let options = BuildOptions {
            skip_check: true,
            ..options
        };
        pipeline::build_opts(&project, options, render_page)?;
        if e2e {
            let npx = if cfg!(windows) { "npx.cmd" } else { "npx" };
            pipeline::run(&project, &[step(npx, &suite, ["playwright", "test"])])?;
        }
        Ok(())
    })();
    // The same commit, still clean: a checkout or an edit during the run voids the result.
    let commit = before.filter(|sha| deploy::checked_commit(config.root).as_ref() == Some(sha));
    // A partial run must not satisfy the status that guards `main`.
    let partial = options.test || options.skip_check;
    let passed = match (partial, e2e) {
        (true, _) => "pass partial",
        (false, true) => "pass e2e",
        (false, false) => "pass",
    };
    let stamp = record_ci(config.root, commit.as_deref(), passed, &outcome)?;
    match &commit {
        Some(sha) if !partial && (e2e || !config.root.join("e2e").is_dir()) => {
            deploy::post_status(config.root, sha, outcome.is_ok());
        }
        Some(_) => {}
        None => println!("note: local-ci status not posted (not a clean commit)"),
    }
    outcome.map(|()| stamp)
}

/// Runs an `xtask` [`Command`] with a custom page renderer for `Render::Build` pages.
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// Returns an error if the underlying pipeline stage, workspace command, or file write fails.
pub fn run_with<F>(
    config: &XtaskConfig<'_>,
    cmd: Command,
    mut render_page: F,
) -> Result<String, Error>
where
    F: FnMut(&PageDef) -> Result<String, Error>,
{
    match cmd {
        Command::Build {
            env,
            test,
            skip_check,
        } => {
            let options = BuildOptions { skip_check, test };
            let report = pipeline::build_opts(&config.project(env), options, render_page)?;
            Ok(format!(
                "built {} page(s) into {}/dist ({}, api={})",
                report.pages.len(),
                config.root.display(),
                report.env,
                report.api_mode
            ))
        }
        Command::Check { env } => {
            let findings = pipeline::check(&config.project(env))?;
            Ok(format!("check passed ({} warning(s))", findings.len()))
        }
        Command::Ci {
            env,
            e2e,
            test,
            skip_check,
        } => {
            let options = BuildOptions { skip_check, test };
            let stamp = ci(config, env, e2e, options, render_page)?;
            Ok(format!("ci passed (recorded at {})", stamp.display()))
        }
        Command::Deploy { env, prebuilt } => {
            if env == Env::Production {
                deploy::production_gate(config.root)?;
            }
            let project = config.project(env);
            let build_id = if prebuilt {
                pipeline::prebuilt(&project)?
            } else {
                pipeline::build_with(&project, render_page)?.build_id
            };
            let url = deploy::deploy(&project, &build_id)?;
            Ok(format!("deployed {build_id} to {url}"))
        }
        Command::Serve { env } => deploy::serve(&config.project(env)),
        Command::Seed { env } => deploy::seed(&config.project(env)),
        Command::Republish { env, url } => deploy::republish(&config.project(env), url.as_deref()),
        Command::Rollback { env } => deploy::rollback(&config.project(env)),
        Command::Release => deploy::release(config.root),
        Command::Doctor { env } => deploy::doctor(&config.project(env)),
        Command::Prerender { out } => {
            let public = out.unwrap_or_else(|| config.root.join("dist/public"));
            let written = finalise::prerender(&public, config.site, &mut render_page)?;
            Ok(format!(
                "prerendered {} file(s) into {}",
                written.len(),
                public.display()
            ))
        }
        Command::Finalise {
            env,
            spa,
            embedded,
            out,
        } => {
            let public = out.unwrap_or_else(|| config.root.join("dist/public"));
            let (shape, ..) = metadata(config.root)?;
            let client = if spa { Client::Csr } else { shape.client };
            let options = FinaliseOptions {
                env,
                client,
                pwa: shape.pwa && !embedded,
                build_id: build_id(config.root),
            };
            let output = finalise::finalise(&public, config.site, &options)?;
            Ok(format!(
                "finalised {} ({} warning(s))",
                public.display(),
                output.findings.len()
            ))
        }
        Command::Css { out } => {
            let path = out.unwrap_or_else(|| config.css_path.clone());
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let css = emit_kit_scss(config.site);
            let bytes = css.len();
            fs::write(&path, css)?;
            Ok(format!("wrote {bytes} bytes to {}", path.display()))
        }
        Command::NewPage { id, title } => scaffold_page(config.root, &id, &title),
    }
}

/// Runs an `xtask` [`Command`] using [`finalise::default_page_html`] for `Render::Build` pages.
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// As [`run_with`].
pub fn run(config: &XtaskConfig<'_>, cmd: Command) -> Result<String, Error> {
    run_with(config, cmd, |page| {
        Ok(finalise::default_page_html(config.site, page))
    })
}

/// The arguments for `tools/local-ci.sh`, if these ask for it: `ci` alone where the repo has
/// the script, or followed by the script's own flags. Any other `ci` flag keeps [`Command::Ci`].
fn local_ci_args<'a>(root: &Path, args: &'a [String]) -> Option<&'a [String]> {
    let (command, rest) = args.split_first()?;
    let shared = match rest.first().map(String::as_str) {
        Some(flag) => matches!(flag, "--quick" | "--with"),
        None => root.join("tools/local-ci.sh").is_file(),
    };
    (command == "ci" && shared).then_some(rest)
}

fn run_args<F>(config: &XtaskConfig<'_>, args: &[String], render_page: F) -> Result<String, Error>
where
    F: FnMut(&PageDef) -> Result<String, Error>,
{
    match local_ci_args(config.root, args) {
        Some(rest) => deploy::ci(config.root, rest),
        None => run_with(config, parse_args(args)?, render_page),
    }
}

/// Parses `std::env::args().skip(1)` and runs the matching `xtask` command with `render_page`.
///
/// `ci`, `ci --quick` and `ci --with "step"` run the repo's `tools/local-ci.sh`, which keeps
/// records and posts the status; so its `tools/ci-steps.sh` must not call `xtask ci` itself.
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// Returns an error if CLI parsing or execution fails.
pub fn main_with<F>(config: &XtaskConfig<'_>, render_page: F) -> Result<String, Error>
where
    F: FnMut(&PageDef) -> Result<String, Error>,
{
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_args(config, &args, render_page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Brand;

    #[test]
    fn parse_args_covers_every_subcommand_and_rejects_bad_input() {
        assert_eq!(
            parse_args_with_site_env(["build", "--env", "production"], None).unwrap(),
            Command::Build {
                env: Env::Production,
                test: false,
                skip_check: false
            }
        );
        assert_eq!(
            parse_args_with_site_env(["check"], None).unwrap(),
            Command::Check { env: Env::Preview }
        );
        assert_eq!(
            parse_args_with_site_env(
                ["ci", "--e2e", "--env", "dev", "--test", "--skip-check"],
                None
            )
            .unwrap(),
            Command::Ci {
                env: Env::Dev,
                e2e: true,
                test: true,
                skip_check: true
            }
        );
        assert_eq!(
            parse_args_with_site_env(["prerender", "--out", "out/pub"], None).unwrap(),
            Command::Prerender {
                out: Some(PathBuf::from("out/pub"))
            }
        );
        assert_eq!(
            parse_args_with_site_env(["finalise", "--spa", "--embedded"], None).unwrap(),
            Command::Finalise {
                env: Env::Preview,
                spa: true,
                embedded: true,
                out: None
            }
        );
        assert_eq!(
            parse_args_with_site_env(["css"], None).unwrap(),
            Command::Css { out: None }
        );
        assert_eq!(
            parse_args_with_site_env(["deploy", "--env", "preview", "--prebuilt"], None).unwrap(),
            Command::Deploy {
                env: Env::Preview,
                prebuilt: true
            }
        );
        assert_eq!(
            parse_args_with_site_env(["seed"], None).unwrap(),
            Command::Seed { env: Env::Dev }
        );
        assert_eq!(
            parse_args_with_site_env(["release"], None).unwrap(),
            Command::Release
        );
        assert_eq!(
            parse_args_with_site_env(
                [
                    "republish",
                    "--env",
                    "production",
                    "--url",
                    "https://x.test"
                ],
                None,
            )
            .unwrap(),
            Command::Republish {
                env: Env::Production,
                url: Some("https://x.test".into())
            }
        );
        for bad in [
            &["deploy"][..],
            &["rollback"],
            &["doctor", "x"],
            &["serve", "--prebuilt"],
            &["republish"],
            &["republish", "--env", "dev", "extra"],
        ] {
            assert!(parse_args_with_site_env(bad, None).is_err(), "{bad:?}");
        }
        assert_eq!(
            parse_args_with_site_env(["new-page", "pricing", "Pricing"], None).unwrap(),
            Command::NewPage {
                id: "pricing".to_string(),
                title: "Pricing".to_string()
            }
        );
        for bad in [&[][..], &["unknown"][..], &["build", "--nope"][..]] {
            assert!(parse_args_with_site_env(bad, None).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parse_args_honors_site_env_and_cli_override() {
        assert_eq!(
            parse_args_with_site_env(["build"], Some("production")).unwrap(),
            Command::Build {
                env: Env::Production,
                test: false,
                skip_check: false
            }
        );
        assert_eq!(
            parse_args_with_site_env(["check"], Some("production")).unwrap(),
            Command::Check {
                env: Env::Production
            }
        );
        assert_eq!(
            parse_args_with_site_env(["ci"], Some("production")).unwrap(),
            Command::Ci {
                env: Env::Production,
                e2e: false,
                test: false,
                skip_check: false
            }
        );
        assert_eq!(
            parse_args_with_site_env(["finalise"], Some("production")).unwrap(),
            Command::Finalise {
                env: Env::Production,
                spa: false,
                embedded: false,
                out: None
            }
        );
        assert_eq!(
            parse_args_with_site_env(["doctor"], Some("production")).unwrap(),
            Command::Doctor {
                env: Env::Production
            }
        );
        assert_eq!(
            parse_args_with_site_env(["serve"], Some("production")).unwrap(),
            Command::Serve {
                env: Env::Production
            }
        );
        assert_eq!(
            parse_args_with_site_env(["build"], Some("dev")).unwrap(),
            Command::Build {
                env: Env::Dev,
                test: false,
                skip_check: false
            }
        );
        assert_eq!(
            parse_args_with_site_env(["build", "--env", "preview"], Some("production")).unwrap(),
            Command::Build {
                env: Env::Preview,
                test: false,
                skip_check: false
            }
        );
        assert!(parse_args_with_site_env(["deploy"], Some("production")).is_err());
        assert!(parse_args_with_site_env(["build"], Some("bogus")).is_err());
    }

    #[test]
    fn ci_runs_the_repos_script_unless_given_the_older_flags() {
        let root = std::env::temp_dir().join(format!("xtask-ci-{}", std::process::id()));
        fs::create_dir_all(root.join("tools")).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(init.success());
        let args = |line: &[&str]| line.iter().map(|a| (*a).to_string()).collect::<Vec<_>>();
        let asks = |line: &[&str]| local_ci_args(&root, &args(line)).is_some();
        let config = XtaskConfig::new(&root, &SiteManifest::DEFAULTS, &[]);
        let go = |line: &[&str]| run_args(&config, &args(line), |_| Ok(String::new()));

        // Without the script, a bare `ci` is the older command.
        assert!(!asks(&["ci"]));
        let error = go(&["ci", "--quick"]).unwrap_err().to_string();
        assert!(error.contains("no tools/local-ci.sh"), "{error}");

        fs::write(
            root.join("tools/local-ci.sh"),
            "printf '[%s]' \"$@\" >ran\n",
        )
        .unwrap();
        assert!(asks(&["ci"]));
        assert!(!asks(&["ci", "--e2e", "--env", "production"]));
        assert!(!asks(&["check"]));
        assert!(!asks(&[]));
        go(&["ci", "--quick", "--with", "two words"]).unwrap();
        let ran = fs::read_to_string(root.join("ran")).unwrap();
        assert_eq!(ran, "[--quick][--with][two words]");
        assert!(go(&["nonsense"]).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_root_written_from_the_xtask_crate_is_tidied() {
        let given = Path::new("work/xtask/..");
        let config = XtaskConfig::new(given, &SiteManifest::DEFAULTS, &[]);
        assert_eq!(config.root, Path::new("work"));

        let nested = Path::new("work/repo/crates/xtask/../..");
        let config = XtaskConfig::new(nested, &SiteManifest::DEFAULTS, &[]);
        assert_eq!(config.root, Path::new("work/repo"));
    }

    #[test]
    fn emit_kit_scss_includes_tokens_motion_and_accent() {
        let site = SiteManifest {
            brand: Brand {
                accent: "#2d6cdf",
                ..Brand::EMPTY
            },
            ..SiteManifest::DEFAULTS
        };
        let css = emit_kit_scss(&site);
        assert!(css.contains("[data-theme=\"light\"]"));
        assert!(css.contains("prefers-reduced-motion"));
        assert!(css.contains("--sk-brand-accent: #2d6cdf;"));
        assert!(css.contains(".sk-draft"));
    }
}
