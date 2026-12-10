//! Pipeline stages 5–7 (migrate, deploy, smoke) and the `deploy`, `serve`, `seed`, `rollback`,
//! `release` and `doctor` commands (§11.1, §16.2). Everything goes through `wrangler`, `git`,
//! `gh` and `curl`.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build**

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, thread, time::Duration};

use super::launch;
use super::pipeline::{Error, Project, Report, Shape, build_id, metadata};
use crate::manifest::Env;

/// Node tools are `.cmd` shims on Windows, which `Command` only finds by their full name.
pub(crate) fn node_tool(root: &Path, name: &str) -> PathBuf {
    let file = if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_string()
    };
    // The version pinned in the project's package.json wins over a global install.
    let local = root.join("node_modules/.bin").join(&file);
    if local.is_file() { local } else { file.into() }
}

/// Runs a command in `dir`, showing it, and fails if it does.
fn call(dir: &Path, program: impl AsRef<Path>, args: &[&str]) -> Result<(), Error> {
    let program = program.as_ref();
    let line = format!("{} {}", program.display(), args.join(" "));
    println!("$ {line}");
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .status()
        .map_err(|e| Error(format!("could not start {line}: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error(format!("failed ({status}): {line}")))
    }
}

/// As [`call`], returning what the command printed.
pub(crate) fn read(dir: &Path, program: impl AsRef<Path>, args: &[&str]) -> Result<String, Error> {
    let program = program.as_ref();
    let line = format!("{} {}", program.display(), args.join(" "));
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| Error(format!("could not start {line}: {e}")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        Err(Error(format!("{line} failed: {stderr}")))
    }
}

/// The wrangler environment of a `SITE_ENV`; `""` is the top level.
fn wrangler_env(shape: &Shape, env: Env) -> String {
    let (key, default) = match env {
        Env::Production => ("production", ""),
        Env::Preview => ("preview", "preview"),
        Env::Dev => ("dev", "preview"),
    };
    shape
        .wrangler_envs
        .get(key)
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

/// The D1 bindings of one wrangler environment.
fn d1_bindings(root: &Path, environment: &str) -> Result<Vec<String>, Error> {
    let text = fs::read_to_string(root.join("wrangler.toml"))?;
    let config: toml::Value =
        toml::from_str(&text).map_err(|e| Error(format!("wrangler.toml: {e}")))?;
    let table = if environment.is_empty() {
        Some(&config)
    } else {
        config.get("env").and_then(|e| e.get(environment))
    };
    Ok(table
        .and_then(|t| t.get("d1_databases"))
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|db| db.get("binding")?.as_str().map(str::to_string))
        .collect())
}

fn is_clean(root: &Path) -> Result<bool, Error> {
    let status = read(
        root,
        "git",
        &["status", "--porcelain", "--untracked-files=all"],
    )?;
    Ok(status.trim().is_empty())
}

/// Production only takes a committed tree that is already on `main`.
pub(crate) fn production_gate(root: &Path) -> Result<(), Error> {
    if !is_clean(root)? {
        return Err(Error("production deploy refused: the tree is dirty".into()));
    }
    call(root, "git", &["fetch", "origin", "main"])?;
    call(
        root,
        "git",
        &["merge-base", "--is-ancestor", "HEAD", "origin/main"],
    )
    .map_err(|_| Error("production deploy refused: this commit is not on main".into()))
}

fn migrated_stamp(root: &Path) -> PathBuf {
    root.join("target/migrated").join(build_id(root))
}

/// Stage 5: applies D1 migrations before the Worker that needs them is uploaded.
fn migrate(root: &Path, shape: &Shape, env: Env) -> Result<(), Error> {
    if !shape.worker || !root.join("migrations").is_dir() {
        return Ok(());
    }
    // Production migrations must have passed on preview at the same commit (§15.4).
    if env == Env::Production && !migrated_stamp(root).is_file() {
        return Err(Error(
            "deploy this commit to preview first: its migrations have not run there".into(),
        ));
    }
    let environment = wrangler_env(shape, env);
    let wrangler = node_tool(root, "wrangler");
    for binding in d1_bindings(root, &environment)? {
        call(
            root,
            &wrangler,
            &[
                "d1",
                "migrations",
                "apply",
                &binding,
                "--remote",
                "--env",
                &environment,
            ],
        )?;
    }
    if env == Env::Preview {
        let stamp = migrated_stamp(root);
        fs::create_dir_all(root.join("target/migrated"))?;
        fs::write(stamp, "preview\n")?;
    }
    Ok(())
}

/// The Worker version serving now; `None` before the first deploy.
fn current_version(root: &Path, environment: &str) -> Option<String> {
    let json = read(
        root,
        node_tool(root, "wrangler"),
        &["deployments", "status", "--json", "--env", environment],
    )
    .ok()?;
    version_in(&json)
}

fn version_in(json: &str) -> Option<String> {
    let start = json.find('{')?;
    let value: serde_json::Value = serde_json::from_str(&json[start..]).ok()?;
    let versions = value["versions"].as_array()?;
    versions.iter().max_by_key(|v| v["percentage"].as_u64())?["version_id"]
        .as_str()
        .map(str::to_string)
}

fn workers_dev_url(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .find(|word| word.starts_with("https://") && word.contains(".workers.dev"))
        .map(|url| url.trim_end_matches('/').to_string())
}

/// Stages 5–7 on a finished build. Returns the URL that was checked.
pub(crate) fn deploy(project: &Project<'_>, report: &Report) -> Result<String, Error> {
    let root = project.root;
    let (shape, _) = metadata(root)?;
    let environment = wrangler_env(&shape, project.env);

    if project.env == Env::Production {
        launch::no_lost_pages(root, project.site)?;
        launch::secrets(root, &shape.secrets, &environment)?;
        let mail = launch::mail(root, &shape, project.site)?;
        if !mail.is_empty() {
            return Err(Error(format!(
                "email would land in spam: {}",
                mail.join("; ")
            )));
        }
    }

    // Recorded before anything changes, so a failed deploy can still be rolled back.
    let previous = current_version(root, &environment);
    let path = root.join("dist/report.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    json["previous_version"] = previous.into();
    fs::write(&path, serde_json::to_vec_pretty(&json)?)?;

    migrate(root, &shape, project.env)?;
    let output = read(
        root,
        node_tool(root, "wrangler"),
        &["deploy", "--env", &environment],
    )?;
    println!("{output}");
    let url = if project.env == Env::Production {
        project.site.base_url.trim_end_matches('/').to_string()
    } else {
        workers_dev_url(&output)
            .ok_or_else(|| Error("wrangler named no workers.dev URL to check".into()))?
    };
    smoke(project, &shape, report, &url)?;
    Ok(url)
}

/// What one request must show.
struct Expect<'a> {
    path: &'a str,
    /// Text the body must contain.
    body: Option<String>,
}

/// Stage 7: every sitemap page and `/api/health`, with the build, mode and `noindex` of the
/// environment.
fn smoke(project: &Project<'_>, shape: &Shape, report: &Report, url: &str) -> Result<(), Error> {
    let production = project.env == Env::Production;
    let mut wanted = vec![Expect {
        path: "/.well-known/spodeian-app.json",
        body: Some(format!("\"build\": \"{}\"", report.build_id)),
    }];
    wanted.extend(
        project
            .site
            .pages
            .iter()
            .filter(|p| p.sitemap.is_some() && !(p.draft && production))
            .map(|p| Expect {
                path: p.path,
                body: None,
            }),
    );
    if shape.worker {
        wanted.push(Expect {
            path: "/api/health",
            body: Some(format!("\"mode\":\"{}\"", report.api_mode)),
        });
    }
    fs::create_dir_all(project.root.join("target"))?;
    for expect in &wanted {
        let address = format!("{url}{}", expect.path);
        // A new deployment takes a few seconds to reach every edge.
        let mut result = fetch_once(project.root, &address, expect, production);
        for _ in 0..10 {
            if result.is_ok() {
                break;
            }
            thread::sleep(Duration::from_secs(3));
            result = fetch_once(project.root, &address, expect, production);
        }
        result?;
        println!("smoke ok: {address}");
    }
    Ok(())
}

fn fetch_once(
    root: &Path,
    address: &str,
    expect: &Expect<'_>,
    production: bool,
) -> Result<(), Error> {
    let (headers, body) = (
        root.join("target/smoke.headers"),
        root.join("target/smoke.body"),
    );
    let status = read(
        root,
        "curl",
        &[
            "-sSL",
            "--max-time",
            "20",
            "-D",
            &headers.to_string_lossy(),
            "-o",
            &body.to_string_lossy(),
            "-w",
            "%{http_code}",
            address,
        ],
    )?;
    judge(
        &status,
        &fs::read_to_string(headers)?,
        &String::from_utf8_lossy(&fs::read(body)?),
        expect.body.as_deref(),
        production,
    )
    .map_err(|why| Error(format!("smoke failed for {address}: {why}")))
}

/// Judges one response; `headers` may hold several blocks after redirects.
fn judge(
    status: &str,
    headers: &str,
    body: &str,
    wanted: Option<&str>,
    production: bool,
) -> Result<(), String> {
    if status.trim() != "200" {
        return Err(format!("status {status}"));
    }
    let last = headers
        .replace('\r', "")
        .trim_end()
        .rsplit("\n\n")
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let noindex = last
        .lines()
        .any(|l| l.starts_with("x-robots-tag:") && l.contains("noindex"));
    // API responses are not asset responses, so `_headers` does not apply to them.
    let is_api = body.starts_with('{') && body.contains("\"routes\"");
    if !is_api && noindex == production {
        return Err(if production {
            "production is marked noindex".into()
        } else {
            "preview is missing noindex".into()
        });
    }
    match wanted {
        Some(text) if !body.contains(text) => Err(format!("body lacks {text}")),
        _ => Ok(()),
    }
}

/// `xtask rollback`: restores the version recorded by the last deploy.
pub(crate) fn rollback(project: &Project<'_>) -> Result<String, Error> {
    let root = project.root;
    let (shape, _) = metadata(root)?;
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("dist/report.json"))?)?;
    let version = rollback_target(&report, project.env)?;
    let environment = wrangler_env(&shape, project.env);
    call(
        root,
        node_tool(root, "wrangler"),
        &[
            "rollback",
            &version,
            "--env",
            &environment,
            "--message",
            "xtask rollback",
            "--yes",
        ],
    )?;
    Ok(format!("rolled back to version {version}"))
}

fn rollback_target(report: &serde_json::Value, env: Env) -> Result<String, Error> {
    let wanted = match env {
        Env::Production => "production",
        Env::Preview => "preview",
        Env::Dev => "dev",
    };
    if report["env"] != wanted {
        return Err(Error(format!(
            "dist/report.json is from a {} build, not {wanted}",
            report["env"]
        )));
    }
    report["previous_version"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Error("dist/report.json records no previous version".into()))
}

/// `xtask serve`: `dist/` as deployed, with local bindings.
pub(crate) fn serve(project: &Project<'_>) -> Result<String, Error> {
    let (shape, _) = metadata(project.root)?;
    if project.env == Env::Production {
        return Err(Error("serve never uses production bindings".into()));
    }
    call(
        project.root,
        node_tool(project.root, "wrangler"),
        &["dev", "--env", &wrangler_env(&shape, project.env)],
    )?;
    Ok("server stopped".into())
}

/// `xtask seed`: `fixtures/seed/<BINDING>.sql` into D1 and `<BINDING>.json` into KV, in local
/// state for `--env dev` and in the preview bindings for `--env preview`.
pub(crate) fn seed(project: &Project<'_>) -> Result<String, Error> {
    let root = project.root;
    let (shape, _) = metadata(root)?;
    if project.env == Env::Production {
        return Err(Error("production is never seeded".into()));
    }
    let environment = wrangler_env(&shape, project.env);
    let place = if project.env == Env::Preview {
        "--remote"
    } else {
        "--local"
    };
    let wrangler = node_tool(root, "wrangler");
    let dir = root.join("fixtures/seed");
    let mut files: Vec<PathBuf> = match fs::read_dir(&dir) {
        Ok(entries) => entries
            .map(|e| e.map(|e| e.path()))
            .collect::<Result<_, _>>()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    files.sort();
    let mut loaded = 0;
    for file in files {
        let (Some(binding), Some(kind)) = (
            file.file_stem().and_then(|s| s.to_str()),
            file.extension().and_then(|s| s.to_str()),
        ) else {
            continue;
        };
        let path = file.to_string_lossy();
        let args: Vec<&str> = match kind {
            "sql" => vec!["d1", "execute", binding, "--file", &path, "--yes"],
            "json" => vec!["kv", "bulk", "put", &path, "--binding", binding],
            _ => continue,
        };
        let args = [args, vec![place, "--env", &environment]].concat();
        call(root, &wrangler, &args)?;
        loaded += 1;
    }
    Ok(format!("loaded {loaded} seed file(s)"))
}

/// `xtask release`: `ci --e2e` on `dev`'s head, then the `dev` → `main` PR. Never deletes `dev`.
pub(crate) fn release(
    root: &Path,
    ci: impl FnOnce() -> Result<(), Error>,
) -> Result<String, Error> {
    let branch = read(root, "git", &["branch", "--show-current"])?;
    if branch.trim() != "dev" {
        return Err(Error("release runs from the dev branch".into()));
    }
    if !is_clean(root)? {
        return Err(Error("release refused: the tree is dirty".into()));
    }
    call(root, "git", &["fetch", "origin", "dev"])?;
    let head = read(root, "git", &["rev-parse", "HEAD"])?;
    if head != read(root, "git", &["rev-parse", "origin/dev"])? {
        return Err(Error("release refused: dev differs from origin/dev".into()));
    }
    ci()?;
    let head = head.trim();
    let open = read(
        root,
        "gh",
        &[
            "pr", "list", "--base", "main", "--head", "dev", "--json", "number", "--jq", "length",
        ],
    )?;
    if open.trim() == "0" {
        call(
            root,
            "gh",
            &[
                "pr",
                "create",
                "--base",
                "main",
                "--head",
                "dev",
                "--title",
                "Release",
                "--body",
                "Opened by `xtask release` after `xtask ci --e2e` passed.",
            ],
        )?;
    }
    // Only the commit that was checked; never `--delete-branch` (§16.2).
    call(
        root,
        "gh",
        &["pr", "merge", "dev", "--merge", "--match-head-commit", head],
    )?;
    Ok(format!("released {head}"))
}

/// Posts the `local-ci` status, only for a clean tree whose root is the repository itself.
pub(crate) fn post_status(root: &Path, passed: bool) {
    let is_repo = read(root, "git", &["rev-parse", "--show-prefix"])
        .is_ok_and(|prefix| prefix.trim().is_empty());
    if !is_repo || !is_clean(root).unwrap_or(false) {
        println!("note: local-ci status not posted (not a clean repository root)");
        return;
    }
    let Ok(sha) = read(root, "git", &["rev-parse", "HEAD"]) else {
        return;
    };
    let state = if passed {
        "state=success"
    } else {
        "state=failure"
    };
    let path = format!("repos/{{owner}}/{{repo}}/statuses/{}", sha.trim());
    if read(
        root,
        "gh",
        &["api", &path, "-f", state, "-f", "context=local-ci"],
    )
    .is_err()
    {
        println!("note: local-ci status not posted (push the commit, then run again)");
    }
}

/// The versions of `name` in `Cargo.lock`.
fn locked(lock: &str, name: &str) -> Vec<String> {
    let wanted = format!("name = \"{name}\"");
    lock.split("[[package]]")
        .filter(|block| block.lines().any(|l| l.trim() == wanted))
        .filter_map(|block| {
            let line = block.lines().find(|l| l.starts_with("version = "))?;
            Some(line.split('"').nth(1)?.to_string())
        })
        .collect()
}

/// What `Cargo.lock` alone can show to be inconsistent.
fn lock_problems(lock: &str, cli: Option<&str>) -> Vec<String> {
    let mut problems = Vec::new();
    if let (Some(cli), [wanted, ..]) = (cli, locked(lock, "wasm-bindgen").as_slice())
        && cli != wanted
    {
        problems.push(format!(
            "wasm-bindgen CLI is {cli}, Cargo.lock has {wanted}"
        ));
    }
    let minor = |version: &String| version.split('.').take(2).collect::<Vec<_>>().join(".");
    let egui = locked(lock, "egui");
    if let Some(accesskit) = locked(lock, "egui-web-accesskit").first()
        && egui.iter().any(|v| minor(v) != minor(accesskit))
    {
        problems.push(format!(
            "egui {} and egui-web-accesskit {accesskit} differ in minor version",
            egui.join(", ")
        ));
    }
    problems
}

/// `xtask doctor`: this machine and clone can build and publish the project.
pub(crate) fn doctor(project: &Project<'_>) -> Result<String, Error> {
    let root = project.root;
    let (shape, _) = metadata(root)?;
    let mut problems = Vec::new();
    let version = |program: PathBuf| {
        read(root, program, &["--version"])
            .ok()
            .and_then(|out| out.split_whitespace().last().map(str::to_string))
    };
    let mut require = |program: PathBuf| {
        if version(program.clone()).is_none() {
            problems.push(format!("{} is not installed", program.display()));
        }
    };
    require(node_tool(root, "wrangler"));
    use super::pipeline::Client;
    match shape.client {
        Client::Islands | Client::Hydrate => require("cargo-leptos".into()),
        Client::Csr => require("trunk".into()),
        Client::None => {}
    }
    if shape.worker {
        require("worker-build".into());
    }
    if root.join("e2e").is_dir() {
        require("node".into());
    }
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap_or_default();
    problems.extend(lock_problems(
        &lock,
        version("wasm-bindgen".into()).as_deref(),
    ));
    let hooks = read(root, "git", &["config", "core.hooksPath"]).unwrap_or_default();
    if hooks.trim() != ".githooks" {
        problems.push("run: git config core.hooksPath .githooks".into());
    }
    if project.env == Env::Production {
        problems.extend(launch::domain(
            root,
            &shape,
            project.site,
            &wrangler_env(&shape, Env::Production),
            &wrangler_env(&shape, Env::Preview),
        )?);
    }
    if problems.is_empty() {
        Ok("doctor found no problems".into())
    } else {
        Err(Error(format!("doctor:\n  {}", problems.join("\n  "))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wrangler_output() {
        let status = r#"{"versions":[{"version_id":"a","percentage":10},{"version_id":"b","percentage":90}]}"#;
        assert_eq!(version_in(status).as_deref(), Some("b"));
        assert_eq!(version_in("no deployments"), None);
        let deploy = "Uploaded x\nDeployed x triggers\n  https://x.me.workers.dev\n";
        assert_eq!(
            workers_dev_url(deploy).as_deref(),
            Some("https://x.me.workers.dev")
        );
    }

    #[test]
    fn smoke_judges_status_build_and_noindex() {
        let preview = "HTTP/2 307\r\n\r\nHTTP/2 200\r\nx-robots-tag: noindex, nofollow\r\n\r\n";
        let open = "HTTP/2 200\r\ncontent-type: text/html\r\n\r\n";
        assert!(judge("200", preview, "build abc", Some("abc"), false).is_ok());
        assert!(judge("200", open, "", None, true).is_ok());
        assert!(judge("404", preview, "", None, false).is_err());
        assert!(judge("200", preview, "old", Some("abc"), false).is_err());
        assert!(judge("200", open, "", None, false).is_err());
        assert!(judge("200", preview, "", None, true).is_err());
    }

    #[test]
    fn rollback_needs_a_matching_report() {
        let report = serde_json::json!({ "env": "preview", "previous_version": "v1" });
        assert_eq!(rollback_target(&report, Env::Preview).unwrap(), "v1");
        assert!(rollback_target(&report, Env::Production).is_err());
        let first = serde_json::json!({ "env": "preview", "previous_version": null });
        assert!(rollback_target(&first, Env::Preview).is_err());
    }

    #[test]
    fn doctor_reads_the_lockfile() {
        let lock = "[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.130\"\n\n[[package]]\n\
                    name = \"egui\"\nversion = \"0.38.0\"\n\n[[package]]\n\
                    name = \"egui-web-accesskit\"\nversion = \"0.37.7\"\n";
        assert_eq!(lock_problems(lock, Some("0.2.127")).len(), 2);
        assert_eq!(lock_problems(lock, Some("0.2.130")).len(), 1);
    }
}
