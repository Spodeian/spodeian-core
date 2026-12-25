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
use super::pipeline::{Error, Project, Shape, api_mode, metadata};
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

fn wrangler_config(root: &Path) -> Result<toml::Value, Error> {
    let text = fs::read_to_string(root.join("wrangler.toml"))?;
    toml::from_str(&text).map_err(|e| Error(format!("wrangler.toml: {e}")))
}

/// The bindings of one kind in a wrangler environment, as `(binding, resource)`.
fn bindings(config: &toml::Value, environment: &str, kind: &str) -> Vec<(String, String)> {
    let table = if environment.is_empty() {
        Some(config)
    } else {
        config.get("env").and_then(|e| e.get(environment))
    };
    let (key, resource) = match kind {
        "d1_databases" => ("binding", "database_id"),
        "kv_namespaces" => ("binding", "id"),
        "ratelimits" => ("name", "namespace_id"),
        _ => ("binding", "bucket_name"),
    };
    table
        .and_then(|t| t.get(kind))
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .map(|entry| {
            let get = |k| entry.get(k).and_then(toml::Value::as_str).unwrap_or("");
            (get(key).to_string(), get(resource).to_string())
        })
        .collect()
}

/// Refuses a non-production environment that could reach production data (§15.4). Wrangler
/// only warns about a missing `[env.x]` and then uses the production bindings.
fn isolated(config: &toml::Value, preview: &str, production: &str) -> Result<(), Error> {
    if preview == production || preview.is_empty() {
        return Err(Error(
            "preview and production are the same environment".into(),
        ));
    }
    if config.get("env").and_then(|e| e.get(preview)).is_none() {
        return Err(Error(format!("wrangler.toml has no [env.{preview}]")));
    }
    // An inherited route would hand the production domain to the preview Worker.
    if !launch::routes(config, preview).is_empty() {
        return Err(Error(launch::PREVIEW_ROUTES.into()));
    }
    for kind in ["d1_databases", "kv_namespaces", "r2_buckets", "ratelimits"] {
        let theirs = bindings(config, production, kind);
        let ours = bindings(config, preview, kind);
        for (binding, resource) in &theirs {
            if !ours.iter().any(|(b, _)| b == binding) {
                return Err(Error(format!(
                    "[env.{preview}] lacks the binding {binding}"
                )));
            }
            if ours.iter().any(|(_, r)| r == resource) {
                return Err(Error(format!(
                    "[env.{preview}] shares a production resource ({binding})"
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn require_isolated(root: &Path, shape: &Shape, env: Env) -> Result<(), Error> {
    if env == Env::Production {
        return Ok(());
    }
    isolated(
        &wrangler_config(root)?,
        &wrangler_env(shape, env),
        &wrangler_env(shape, Env::Production),
    )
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

/// Stage 5: applies D1 migrations before the Worker that needs them is uploaded.
fn migrate(root: &Path, shape: &Shape, env: Env) -> Result<(), Error> {
    if !shape.worker || !root.join("migrations").is_dir() {
        return Ok(());
    }
    let config = wrangler_config(root)?;
    let wrangler = node_tool(root, "wrangler");
    let databases = |environment: &str| -> Result<Vec<String>, Error> {
        let found: Vec<String> = bindings(&config, environment, "d1_databases")
            .into_iter()
            .map(|(binding, _)| binding)
            .collect();
        if found.is_empty() {
            return Err(Error(format!(
                "there is a migrations/ folder but environment \"{environment}\" has no D1 database"
            )));
        }
        Ok(found)
    };
    // Production migrations must already have passed on preview (§15.4).
    if env == Env::Production {
        let preview = wrangler_env(shape, Env::Preview);
        for binding in databases(&preview)? {
            let pending = read(
                root,
                &wrangler,
                &[
                    "d1",
                    "migrations",
                    "list",
                    &binding,
                    "--remote",
                    "--env",
                    &preview,
                ],
            )?;
            if !pending.contains("No migrations to apply") {
                return Err(Error(
                    "deploy this commit to preview first: its migrations have not run there".into(),
                ));
            }
        }
    }
    let environment = wrangler_env(shape, env);
    for binding in databases(&environment)? {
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
pub(crate) fn deploy(project: &Project<'_>, build_id: &str) -> Result<String, Error> {
    let root = project.root;
    let (shape, ..) = metadata(root)?;
    let environment = wrangler_env(&shape, project.env);

    require_isolated(root, &shape, project.env)?;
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
    json["deployed_version"] = current_version(root, &environment).into();
    fs::write(&path, serde_json::to_vec_pretty(&json)?)?;
    let url = if project.env == Env::Production {
        project.site.base_url.trim_end_matches('/').to_string()
    } else {
        workers_dev_url(&output)
            .ok_or_else(|| Error("wrangler named no workers.dev URL to check".into()))?
    };
    smoke(project, &shape, build_id, &url)?;
    Ok(url)
}

/// Bundles the Worker without uploading it and checks its compressed size (§6.2 rule 10).
/// Returns the size in KiB.
pub(crate) fn worker_size(root: &Path, shape: &Shape, env: Env) -> Result<f64, Error> {
    let output = read(
        root,
        node_tool(root, "wrangler"),
        &["deploy", "--dry-run", "--env", &wrangler_env(shape, env)],
    )?;
    within_budget(&output, shape.worker_budget_kb.unwrap_or(2048))
}

/// Reads wrangler's `gzip: <n> KiB` (or MiB) and compares it with the budget. An unknown unit
/// fails, so a changed message cannot pass unread.
fn within_budget(output: &str, budget_kb: u32) -> Result<f64, Error> {
    let unread = || Error("wrangler named no compressed Worker size".into());
    let mut words = output
        .split_once("gzip:")
        .ok_or_else(unread)?
        .1
        .split_whitespace();
    let number: f64 = words
        .next()
        .and_then(|n| n.parse().ok())
        .ok_or_else(unread)?;
    let size = match words.next() {
        Some("KiB") => number,
        Some("MiB") => number * 1024.0,
        _ => return Err(unread()),
    };
    if size > f64::from(budget_kb) {
        return Err(Error(format!(
            "the Worker is {size} KiB compressed, over the {budget_kb} KiB budget"
        )));
    }
    println!("Worker: {size} KiB compressed (budget {budget_kb})");
    Ok(size)
}

/// What one request must show.
struct Expect<'a> {
    path: &'a str,
    /// Text the body must contain.
    body: Option<String>,
}

/// Stage 7: every sitemap page and `/api/health`, with the build, mode and `noindex` of the
/// environment.
fn smoke(project: &Project<'_>, shape: &Shape, build_id: &str, url: &str) -> Result<(), Error> {
    let production = project.env == Env::Production;
    let mut wanted = vec![Expect {
        path: "/.well-known/spodeian-app.json",
        body: Some(format!("\"build\": \"{build_id}\"")),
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
            body: Some(format!(
                "\"mode\":\"{}\"",
                api_mode(shape.worker, project.env)
            )),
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
    let (shape, ..) = metadata(root)?;
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("dist/report.json"))?)?;
    let environment = wrangler_env(&shape, project.env);
    let live = current_version(root, &environment);
    let version = rollback_target(&report, project.env, live.as_deref())?;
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

fn rollback_target(
    report: &serde_json::Value,
    env: Env,
    live: Option<&str>,
) -> Result<String, Error> {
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
    // A later deploy from elsewhere makes this record stale: it could skip several versions.
    if live.is_none() || report["deployed_version"].as_str() != live {
        return Err(Error(
            "something else has been deployed since this report; use `wrangler rollback`".into(),
        ));
    }
    report["previous_version"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Error("dist/report.json records no previous version".into()))
}

/// `xtask serve`: `dist/` as deployed, with local bindings.
pub(crate) fn serve(project: &Project<'_>) -> Result<String, Error> {
    let (shape, ..) = metadata(project.root)?;
    if project.env == Env::Production {
        return Err(Error("serve never uses production bindings".into()));
    }
    // `E2E_PORT` keeps two runs on one machine apart; tools/local-ci.sh sets it.
    let port = std::env::var("E2E_PORT").unwrap_or_else(|_| "8787".into());
    let environment = wrangler_env(&shape, project.env);
    call(
        project.root,
        node_tool(project.root, "wrangler"),
        &["dev", "--env", &environment, "--port", &port],
    )?;
    Ok("server stopped".into())
}

/// Calls the site's `profiles-republish` route with the Cloudflare Access service token from
/// `CF_ACCESS_CLIENT_ID` and `CF_ACCESS_CLIENT_SECRET`. The token goes to `curl` on its
/// standard input, so it is in no command line, log or output. Posts one batch after another
/// until every profile is done, sending a batch again after a failure that may pass.
pub(crate) fn republish(project: &Project<'_>, url: Option<&str>) -> Result<String, Error> {
    if project.env == Env::Dev {
        return Err(Error("republish is for preview or production".into()));
    }
    let route = project
        .site
        .api
        .iter()
        .find(|r| r.id == "profiles-republish")
        .ok_or_else(|| Error("the site has no profiles-republish route".into()))?;
    let base = url.unwrap_or(project.site.base_url).trim_end_matches('/');
    if !base.starts_with("https://") {
        return Err(Error(format!(
            "republish needs an https address, got {base}"
        )));
    }
    let var = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty() && !v.contains(['\n', '"', '\\']))
            .ok_or_else(|| Error(format!("set {name} to the Access service token")))
    };
    let config = format!(
        "header = \"CF-Access-Client-Id: {}\"\nheader = \"CF-Access-Client-Secret: {}\"\nheader = \"Origin: {base}\"\n",
        var("CF_ACCESS_CLIENT_ID")?,
        var("CF_ACCESS_CLIENT_SECRET")?
    );
    let target = format!("{base}{}", route.path);
    println!("$ POST {target}");
    in_batches(
        |body| post(&config, &target, body),
        || std::thread::sleep(std::time::Duration::from_secs(60)),
    )
}

/// `curl`'s exit codes for a connection that opened and then failed: cut short (18, 92),
/// timed out (28), answered nothing (52), or could not send or receive (55, 56). A wrong
/// address or certificate is not among them, as trying again would not help.
const DROPPED: [i32; 6] = [18, 28, 52, 55, 56, 92];

/// One `POST` of `body` with `curl`, its headers read from `config`: the status and the answer,
/// with status 0 and `curl`'s complaint when the connection dropped.
fn post(config: &str, target: &str, body: &str) -> Result<(u16, String), Error> {
    use std::io::Write as _;
    use std::process::Stdio;

    let mut child = Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            // A Worker has no time limit while its caller waits, and a batch can be 500 store
            // calls one after another. A shorter limit would stop every run at the same batch.
            "--max-time",
            "900",
            "-X",
            "POST",
        ])
        .args([
            "--header",
            "Content-Type: application/json",
            "--data-raw",
            body,
        ])
        .args(["--write-out", "\n%{http_code}", "-K", "-", target])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error(format!("could not start curl: {e}")))?;
    child
        .stdin
        .take()
        .ok_or_else(|| Error("curl has no input".into()))?
        .write_all(config.as_bytes())?;
    let out = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let answer = stdout
        .rsplit_once('\n')
        .and_then(|(body, status)| Some((status.parse().ok()?, body.trim().to_string())));
    match answer {
        Some(answer) if out.status.success() => Ok(answer),
        _ if out.status.code().is_some_and(|c| DROPPED.contains(&c)) => {
            Ok((0, String::from_utf8_lossy(&out.stderr).trim().to_string()))
        }
        _ => Err(Error(format!(
            "republish failed: {stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        ))),
    }
}

/// Sends batches until the route names no `next` one, and returns the total as the route
/// answers it. A batch the rate limit refused (429), the server failed (5xx) or the connection
/// dropped (0) is sent again after `wait`, three times at most; repeating one is safe.
fn in_batches(
    mut send: impl FnMut(&str) -> Result<(u16, String), Error>,
    mut wait: impl FnMut(),
) -> Result<String, Error> {
    let (mut total, mut waits, mut after) = (0, 0, None::<String>);
    loop {
        let (status, answer) = send(&serde_json::json!({ "after": after }).to_string())?;
        if matches!(status, 0 | 429 | 500..=599) && waits < 3 {
            waits += 1;
            println!("batch failed with {status}; waiting a minute");
            wait();
            continue;
        }
        let failed = || Error(format!("republish failed with {status}: {answer}"));
        if !(200..300).contains(&status) {
            return Err(failed());
        }
        let reply: serde_json::Value = serde_json::from_str(&answer).map_err(|_| failed())?;
        total += reply["republished"].as_u64().ok_or_else(failed)?;
        let next = reply["next"].as_str().map(str::to_string);
        if next.is_none() {
            return Ok(serde_json::json!({ "republished": total }).to_string());
        }
        // A cursor that does not move would never end.
        if next == after {
            return Err(failed());
        }
        (after, waits) = (next, 0);
    }
}

/// `xtask seed`: `fixtures/seed/<BINDING>.sql` into D1 and `<BINDING>.json` into KV, in local
/// state for `--env dev` and in the preview bindings for `--env preview`.
pub(crate) fn seed(project: &Project<'_>) -> Result<String, Error> {
    let root = project.root;
    let (shape, ..) = metadata(root)?;
    if project.env == Env::Production {
        return Err(Error("production is never seeded".into()));
    }
    require_isolated(root, &shape, project.env)?;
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

/// Runs `tools/<name>`, the script every repo shares, so `xtask` keeps no second set of rules.
/// Through a git alias, because `bash` on Windows may be WSL's rather than the one that came with git.
fn repo_script(root: &Path, name: &str, args: &[String]) -> Result<(), Error> {
    if !root.join("tools").join(name).is_file() {
        return Err(Error(format!("this project has no tools/{name}")));
    }
    let alias = format!("alias.kit-script=!bash tools/{name}");
    let mut command = vec!["-c", &alias, "kit-script"];
    command.extend(args.iter().map(String::as_str));
    call(root, "git", &command)
}

/// The local checks (ecosystem plan §11.4): `tools/local-ci.sh`.
pub(crate) fn ci(root: &Path, args: &[String]) -> Result<String, Error> {
    repo_script(root, "local-ci.sh", args)?;
    Ok("ci passed".into())
}

/// `dev` → `main` (ecosystem plan §11.4): `tools/release.sh`.
pub(crate) fn release(root: &Path) -> Result<String, Error> {
    repo_script(root, "release.sh", &[])?;
    Ok("release finished".into())
}

/// The commit a check result may describe: HEAD of a clean tree whose root is the repository.
pub(crate) fn checked_commit(root: &Path) -> Option<String> {
    let is_repo = read(root, "git", &["rev-parse", "--show-prefix"])
        .is_ok_and(|prefix| prefix.trim().is_empty());
    if !is_repo || !is_clean(root).unwrap_or(false) {
        return None;
    }
    let sha = read(root, "git", &["rev-parse", "HEAD"]).ok()?;
    Some(sha.trim().to_string())
}

/// Posts the `local-ci` status of `sha`.
pub(crate) fn post_status(root: &Path, sha: &str, passed: bool) {
    let state = if passed {
        "state=success"
    } else {
        "state=failure"
    };
    let path = format!("repos/{{owner}}/{{repo}}/statuses/{sha}");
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
    let (shape, ..) = metadata(root)?;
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
    fn a_batch_is_posted_with_its_headers_and_read_with_its_status() {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let target = format!("http://{}/", listener.local_addr().expect("address"));
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = Vec::new();
            let mut part = [0; 1024];
            while !request.ends_with(b"{\"after\":null}") {
                let read = stream.read(&mut part).expect("read");
                assert!(read > 0, "the request ended early");
                request.extend_from_slice(&part[..read]);
            }
            stream
                .write_all(
                    b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 4\r\n\
                      Connection: close\r\n\r\nwait",
                )
                .expect("answer");
            String::from_utf8(request).expect("utf8")
        });
        let answer = post("header = \"X-Staff: yes\"\n", &target, "{\"after\":null}");
        assert_eq!(answer.expect("answered"), (429, "wait".to_string()));
        let request = server.join().expect("server");
        assert!(request.starts_with("POST / "), "{request}");
        assert!(request.contains("X-Staff: yes"), "{request}");
        // A server that hangs up without answering may answer next time.
        let dropper = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
        let dropping = format!("http://{}/", dropper.local_addr().expect("address"));
        let server = std::thread::spawn(move || {
            let mut stream = dropper.accept().expect("curl connects").0;
            let mut request = [0; 1024];
            assert!(stream.read(&mut request).expect("read") > 0);
        });
        let (status, why) = post("", &dropping, "{}").expect("worth another try");
        assert_eq!(status, 0, "{why}");
        server.join().expect("server");
        // Nothing listens there any more.
        assert!(post("", &target, "{}").is_err());
    }

    #[test]
    fn batches_follow_the_cursor_and_wait_out_the_rate_limit() {
        let mut answers = [
            (200, r#"{"republished":100,"next":"rows:a"}"#),
            (429, "Too many requests."),
            (200, r#"{"republished":3,"next":null}"#),
        ]
        .into_iter();
        let (mut sent, mut waits) = (Vec::new(), 0);
        let total = in_batches(
            |body| {
                sent.push(body.to_string());
                let (status, answer) = answers.next().expect("one more");
                Ok((status, answer.to_string()))
            },
            || waits += 1,
        );
        assert_eq!(total.expect("done"), r#"{"republished":103}"#);
        assert_eq!(waits, 1);
        assert_eq!(
            sent,
            [
                r#"{"after":null}"#,
                r#"{"after":"rows:a"}"#,
                r#"{"after":"rows:a"}"#
            ]
        );
        // Each batch has its own three tries, whatever stopped the earlier ones.
        let mut answers = [
            (429, ""),
            (503, ""),
            (200, r#"{"republished":1,"next":"rows:a"}"#),
            (0, "curl: (52) Empty reply from server"),
            (500, ""),
            (200, r#"{"republished":1,"next":null}"#),
        ]
        .into_iter();
        let mut waits = 0;
        let total = in_batches(
            |_| {
                let (status, answer) = answers.next().expect("one more");
                Ok((status, answer.to_string()))
            },
            || waits += 1,
        );
        assert_eq!(total.expect("done"), r#"{"republished":2}"#);
        assert_eq!(waits, 4);
        // An answer without `next` is the whole job, as an older route gives it.
        let old = in_batches(|_| Ok((200, r#"{"republished":7}"#.into())), || {});
        assert_eq!(old.expect("done"), r#"{"republished":7}"#);
    }

    #[test]
    fn batches_stop_on_a_refusal_and_on_a_cursor_that_does_not_move() {
        for (status, answer) in [
            (403, "Staff only."),
            (429, "Too many requests."),
            (503, "Unavailable."),
            (0, "curl: (28) Operation timed out"),
            (200, "not json"),
            (200, "{}"),
            (200, r#"{"republished":1,"next":"rows:a"}"#),
        ] {
            let mut calls = 0;
            let failed = in_batches(
                |_| {
                    calls += 1;
                    Ok((status, answer.to_string()))
                },
                || {},
            );
            assert!(failed.is_err(), "{status} {answer}");
            assert!(calls <= 4, "{status} {answer}: {calls}");
        }
    }

    #[test]
    fn the_worker_budget_reads_wranglers_size() {
        let out = "Total Upload: 900.12 KiB / gzip: 304.50 KiB";
        assert_eq!(within_budget(out, 2048).unwrap(), 304.5);
        assert!(within_budget(out, 300).is_err());
        assert!(within_budget("gzip: 1.20 MiB", 1024).is_err());
        assert!(within_budget("gzip: 1.20 GiB", 2048).is_err());
        assert!(within_budget("no size here", 2048).is_err());
    }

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
        let report = serde_json::json!({
            "env": "preview", "previous_version": "v1", "deployed_version": "v2"
        });
        assert_eq!(
            rollback_target(&report, Env::Preview, Some("v2")).unwrap(),
            "v1"
        );
        assert!(rollback_target(&report, Env::Production, Some("v2")).is_err());
        assert!(rollback_target(&report, Env::Preview, Some("v3")).is_err());
        assert!(rollback_target(&report, Env::Preview, None).is_err());
        let first = serde_json::json!({
            "env": "preview", "previous_version": null, "deployed_version": "v2"
        });
        assert!(rollback_target(&first, Env::Preview, Some("v2")).is_err());
    }

    #[test]
    fn preview_cannot_reach_production_data() {
        let check = |text: &str| isolated(&toml::from_str(text).unwrap(), "preview", "");
        let top = "[[d1_databases]]\nbinding = \"DB\"\ndatabase_id = \"live\"\n";
        let own = "[[env.preview.d1_databases]]\nbinding = \"DB\"\ndatabase_id = \"test\"\n";
        assert!(check(&format!("{top}{own}")).is_ok());
        assert!(check("[env.preview]\n").is_ok());
        assert!(check(top).is_err(), "no [env.preview]");
        assert!(
            check(&format!("{top}[env.preview]\n")).is_err(),
            "lacks the binding"
        );
        let shared = own.replace("test", "live");
        assert!(
            check(&format!("{top}{shared}")).is_err(),
            "shares production"
        );

        let rl_live = "[[ratelimits]]\nname = \"RATE_10\"\nnamespace_id = \"1001\"\n";
        let rl_own = "[[env.preview.ratelimits]]\nname = \"RATE_10\"\nnamespace_id = \"1002\"\n";
        assert!(check(&format!("{rl_live}{rl_own}")).is_ok());
        assert!(
            check(&format!("{rl_live}{}", rl_own.replace("1002", "1001"))).is_err(),
            "shares production ratelimit namespace_id"
        );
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
