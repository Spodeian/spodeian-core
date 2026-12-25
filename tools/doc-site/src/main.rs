//! `doc-site`: builds the pages that join the rustdoc of `main` and `dev`, native and wasm32,
//! into one site. `.github/workflows/docs.yml` runs its subcommands in this order:
//!
//! - `banner` writes the version switcher that rustdoc injects into every page.
//! - `branch-index` writes one view's index page and `meta.json`.
//! - `root-index` writes the landing page from the four `meta.json` files.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde::{Deserialize, Serialize};

/// A library crate as listed on an index page: its package name, lib target name (with `-` as `_`),
/// version and description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CrateEntry {
    name: String,
    lib: String,
    version: String,
    description: String,
}

/// File names rustdoc gave the shared assets in `static.files/`; each carries a hash, so they are
/// looked up rather than assumed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Assets {
    normalize_css: String,
    rustdoc_css: String,
    noscript_css: Option<String>,
    storage_js: String,
    main_js: String,
    search_js: Option<String>,
    stringdex_js: Option<String>,
    settings_js: Option<String>,
    favicon_png: Option<String>,
    favicon_svg: Option<String>,
    rust_logo_svg: Option<String>,
}

/// What one branch and target build of the docs contains. `branch-index` writes it to `meta.json`,
/// and `root-index` reads the four of them back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct BranchMeta {
    #[serde(rename = "ref")]
    git_ref: String,
    target: String,
    sha: String,
    version: String,
    tag: String,
    crates: Vec<CrateEntry>,
    assets: Assets,
}

/// The part of `cargo metadata` output this tool reads.
#[derive(Debug, Deserialize)]
struct CargoMetadata {
    packages: Vec<CargoPackage>,
}

/// One package in `cargo metadata` output.
#[derive(Debug, Deserialize)]
struct CargoPackage {
    name: String,
    version: String,
    description: Option<String>,
    targets: Vec<CargoTarget>,
}

/// One build target of a package; `kind` tells libraries from the rest.
#[derive(Debug, Deserialize)]
struct CargoTarget {
    name: String,
    kind: Vec<String>,
}

const VIEWS: [(&str, &str, &str, &str); 4] = [
    ("main", "native", "/main/", "main (native)"),
    ("main", "wasm", "/main/wasm/", "main (wasm32)"),
    ("dev", "native", "/dev/", "dev (native)"),
    ("dev", "wasm", "/dev/wasm/", "dev (wasm32)"),
];

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if let Err(err) = run(&args) {
        eprintln!("doc-site: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Dispatches the subcommand (`banner`, `branch-index` or `root-index`) with its flags.
fn run(args: &[String]) -> Result<(), String> {
    let Some((cmd, rest)) = args.split_first() else {
        return Err("usage: doc-site <banner|branch-index|root-index> [options]".into());
    };
    let flags = parse_flags(rest)?;
    match cmd.as_str() {
        "banner" => cmd_banner(&flags),
        "branch-index" => cmd_branch_index(&flags),
        "root-index" => cmd_root_index(&flags),
        other => Err(format!("unknown subcommand: {other}")),
    }
}

/// Parses `--name value` pairs into a map keyed without the dashes. A repeated flag keeps its last
/// value; a bare word or a flag with no value is an error.
fn parse_flags(args: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    let mut i = 0;
    while i < args.len() {
        let key = args[i]
            .strip_prefix("--")
            .ok_or_else(|| format!("expected --flag, got '{}'", args[i]))?;
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("missing value for --{key}"))?;
        map.insert(key.to_owned(), val.clone());
        i += 2;
    }
    Ok(map)
}

/// The value of flag `key`, or an error naming it.
fn require_flag<'a>(flags: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, String> {
    flags
        .get(key)
        .map(String::as_str)
        .ok_or_else(|| format!("missing required flag --{key}"))
}

/// Turns a base path into either an empty string (the site root) or `/path` with no trailing slash.
fn normalize_base_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "/" {
        String::new()
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    }
}

/// Escapes `&`, `<`, `>` and both quote characters, for text and attribute values.
fn escape_html(text: &str) -> String {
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

/// Writes a file, creating its parent directories first.
fn write_file(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("failed to write {}: {e}", path.display()))
}

/// Reads a file as UTF-8, naming the path in the error.
fn read_file(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))
}

/// Runs a program and returns its standard output. A non-zero exit is an error carrying its
/// standard error.
fn run_stdout(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run {program}: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{program} exited with {}: {}",
            output.status,
            stderr.trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("non-UTF-8 output from {program}: {e}"))
}

/// The `<style>` block for the version switcher bar, which also moves rustdoc's sidebar and top bar
/// below it.
fn render_banner_header() -> &'static str {
    r#"<style>
:root { --spodeian-bar-h: 2.25rem; }
html { scroll-padding-top: var(--spodeian-bar-h); }
body.rustdoc { padding-top: var(--spodeian-bar-h); }
.spodeian-doc-bar {
  position: fixed; top: 0; left: 0; right: 0; height: var(--spodeian-bar-h); z-index: 200;
  box-sizing: border-box; display: flex; align-items: center; gap: 0.75rem; padding: 0 1rem;
  overflow-x: auto; white-space: nowrap; font: 0.875rem/1 var(--font-family);
  background: var(--sidebar-background-color); color: var(--main-color);
  border-bottom: 1px solid var(--sidebar-border-color, var(--border-color));
}
.spodeian-doc-bar a {
  color: inherit; text-decoration: none; padding: 0.25rem 0.45rem; border-radius: 3px;
}
.spodeian-doc-bar a:hover, .spodeian-doc-bar a:focus-visible { text-decoration: underline; }
.spodeian-doc-bar a[aria-current="page"] {
  font-weight: 700; background: var(--main-background-color);
  box-shadow: inset 0 0 0 1px var(--border-color);
}
.spodeian-doc-brand { font-weight: 600; margin-right: 0.25rem; }
body.rustdoc > nav.sidebar {
  top: var(--spodeian-bar-h); height: calc(100vh - var(--spodeian-bar-h));
}
body.rustdoc > rustdoc-topbar { top: var(--spodeian-bar-h); }
@media (max-width: 700px) {
  body.rustdoc > nav.sidebar {
    top: calc(var(--topbar-height, 45px) + var(--spodeian-bar-h));
    height: calc(100vh - var(--topbar-height, 45px) - var(--spodeian-bar-h));
  }
}
</style>
"#
}

/// The version switcher bar, linking the four views under `base_path`. `active` is the `(ref,
/// target)` being viewed, or `None` on the root page.
///
/// On a view page it adds a script that tries the same page in the chosen view and falls back to
/// that view's index.
fn render_banner_before(base_path: &str, active: Option<(&str, &str)>) -> String {
    let base = normalize_base_path(base_path);
    let mut out = String::new();
    out.push_str("<nav class=\"spodeian-doc-bar\" aria-label=\"Documentation versions\">");
    if active.is_none() {
        let _ = write!(
            out,
            "<a class=\"spodeian-doc-brand\" href=\"{}/\" aria-current=\"page\">Spodeian Core</a>",
            escape_html(&base)
        );
    } else {
        let _ = write!(
            out,
            "<a class=\"spodeian-doc-brand\" href=\"{}/\">Spodeian Core</a>",
            escape_html(&base)
        );
    }

    for (view_ref, view_target, suffix, label) in VIEWS {
        let href = format!("{base}{suffix}");
        let is_current = active == Some((view_ref, view_target));
        if is_current {
            let _ = write!(
                out,
                "<a href=\"{}\" aria-current=\"page\">{}</a>",
                escape_html(&href),
                escape_html(label)
            );
        } else if active.is_some() {
            let _ = write!(
                out,
                "<a href=\"{}\" data-spodeian-switch=\"1\">{}</a>",
                escape_html(&href),
                escape_html(label)
            );
        } else {
            let _ = write!(
                out,
                "<a href=\"{}\">{}</a>",
                escape_html(&href),
                escape_html(label)
            );
        }
    }
    out.push_str("</nav>");

    if active.is_some() {
        // Progressive enhancement: try the same crate/module path before falling back to index.
        out.push_str(
            r#"<script>(()=>{const n=document.querySelector(".spodeian-doc-bar");if(!n)return;let b=false;n.addEventListener("click",async e=>{const a=e.target.closest&&e.target.closest("a[data-spodeian-switch]");if(!a||b||e.defaultPrevented||e.button!==0||e.metaKey||e.ctrlKey||e.shiftKey||e.altKey||location.protocol==="file:")return;const m=document.querySelector('meta[name="rustdoc-vars"]');const r=new URL((m&&m.dataset.rootPath)||"./",location.href);const rel=location.pathname.startsWith(r.pathname)?location.pathname.slice(r.pathname.length):"";if(!rel||rel==="index.html")return;e.preventDefault();b=true;const u=new URL(rel+location.search+location.hash,a.href);const c=new AbortController();const t=setTimeout(()=>c.abort(),1200);try{const s=await fetch(u.href,{method:"HEAD",signal:c.signal});location.assign(s.ok?u.href:a.href);}catch{location.assign(a.href);}finally{clearTimeout(t);b=false;}});})();</script>"#,
        );
    }
    out.push('\n');
    out
}

/// `banner`: writes the header and before-content fragments that rustdoc injects into every page of
/// one view.
fn cmd_banner(flags: &BTreeMap<String, String>) -> Result<(), String> {
    let git_ref = require_flag(flags, "ref")?;
    let target = require_flag(flags, "target")?;
    let base_path = require_flag(flags, "base-path")?;
    let header_out = Path::new(require_flag(flags, "header-out")?);
    let before_out = Path::new(require_flag(flags, "before-out")?);

    write_file(header_out, render_banner_header())?;
    write_file(
        before_out,
        &render_banner_before(base_path, Some((git_ref, target))),
    )?;
    Ok(())
}

/// The alphabetically first file in `static_dir` whose name starts with `prefix` and ends with
/// `suffix`, if any.
fn find_asset(static_dir: &Path, prefix: &str, suffix: &str) -> Result<Option<String>, String> {
    let mut matches = Vec::new();
    for entry in fs::read_dir(static_dir)
        .map_err(|e| format!("failed to read {}: {e}", static_dir.display()))?
    {
        let entry = entry.map_err(|e| format!("failed to read dir entry: {e}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(prefix) && name.ends_with(suffix) {
            matches.push(name);
        }
    }
    matches.sort();
    Ok(matches.into_iter().next())
}

/// Like `find_asset`, but a missing asset is an error.
fn require_asset(static_dir: &Path, prefix: &str, suffix: &str) -> Result<String, String> {
    find_asset(static_dir, prefix, suffix)?.ok_or_else(|| {
        format!(
            "missing asset matching {prefix}*{suffix} in {}",
            static_dir.display()
        )
    })
}

/// Finds the assets in a rustdoc output directory. The two stylesheets and the storage and main
/// scripts are required; the rest are optional.
fn discover_assets(doc_dir: &Path) -> Result<Assets, String> {
    let static_dir = doc_dir.join("static.files");
    Ok(Assets {
        normalize_css: require_asset(&static_dir, "normalize-", ".css")?,
        rustdoc_css: require_asset(&static_dir, "rustdoc-", ".css")?,
        noscript_css: find_asset(&static_dir, "noscript-", ".css")?,
        storage_js: require_asset(&static_dir, "storage-", ".js")?,
        main_js: require_asset(&static_dir, "main-", ".js")?,
        search_js: find_asset(&static_dir, "search-", ".js")?,
        stringdex_js: find_asset(&static_dir, "stringdex-", ".js")?,
        settings_js: find_asset(&static_dir, "settings-", ".js")?,
        favicon_png: find_asset(&static_dir, "favicon-32x32-", ".png")?,
        favicon_svg: find_asset(&static_dir, "favicon-", ".svg")?,
        rust_logo_svg: find_asset(&static_dir, "rust-logo-", ".svg")?,
    })
}

/// The `version` set under `[workspace.package]`, read line by line.
fn parse_workspace_version(cargo_toml: &str) -> Option<String> {
    let mut in_section = false;
    for raw_line in cargo_toml.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.package]";
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(rest) = line.strip_prefix("version") {
            let rest = rest.trim_start();
            if let Some(val) = rest.strip_prefix('=') {
                let val = val.trim().trim_matches('"');
                if !val.is_empty() {
                    return Some(val.to_owned());
                }
            }
        }
    }
    None
}

/// The page head in rustdoc's own shape, from `<!DOCTYPE html>` to `</head>`, so rustdoc's styles
/// and scripts work on the pages this tool writes. `root_prefix` leads from the page to the
/// directory holding `static.files/`.
fn render_rustdoc_head(
    title: &str,
    description: &str,
    root_prefix: &str,
    assets: &Assets,
    extra_header: &str,
) -> String {
    let static_prefix = format!("{root_prefix}static.files/");
    let mut out = String::new();
    let _ = write!(
        out,
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\
         <meta name=\"generator\" content=\"rustdoc\">\
         <meta name=\"description\" content=\"{desc}\">\
         <title>{title}</title>\
         <link rel=\"stylesheet\" href=\"{st}{norm}\">\
         <link rel=\"stylesheet\" href=\"{st}{css}\">\
         <meta name=\"rustdoc-vars\" data-root-path=\"{root}\" data-static-root-path=\"{st}\" \
         data-themes=\"\" data-resource-suffix=\"\"",
        desc = escape_html(description),
        title = escape_html(title),
        st = escape_html(&static_prefix),
        norm = escape_html(&assets.normalize_css),
        css = escape_html(&assets.rustdoc_css),
        root = escape_html(root_prefix),
    );
    if let Some(search) = &assets.search_js {
        let _ = write!(out, " data-search-js=\"{}\"", escape_html(search));
    }
    if let Some(stringdex) = &assets.stringdex_js {
        let _ = write!(out, " data-stringdex-js=\"{}\"", escape_html(stringdex));
    }
    if let Some(settings) = &assets.settings_js {
        let _ = write!(out, " data-settings-js=\"{}\"", escape_html(settings));
    }
    let _ = write!(
        out,
        "><script src=\"{st}{storage}\"></script>\
         <script defer src=\"{root}crates.js\"></script>\
         <script defer src=\"{st}{main}\"></script>",
        st = escape_html(&static_prefix),
        root = escape_html(root_prefix),
        storage = escape_html(&assets.storage_js),
        main = escape_html(&assets.main_js),
    );
    if let Some(noscript) = &assets.noscript_css {
        let _ = write!(
            out,
            "<noscript><link rel=\"stylesheet\" href=\"{st}{ns}\"></noscript>",
            st = escape_html(&static_prefix),
            ns = escape_html(noscript),
        );
    }
    if let Some(png) = &assets.favicon_png {
        let _ = write!(
            out,
            "<link rel=\"alternate icon\" type=\"image/png\" href=\"{st}{png}\">",
            st = escape_html(&static_prefix),
            png = escape_html(png),
        );
    }
    if let Some(svg) = &assets.favicon_svg {
        let _ = write!(
            out,
            "<link rel=\"icon\" type=\"image/svg+xml\" href=\"{st}{svg}\">",
            st = escape_html(&static_prefix),
            svg = escape_html(svg),
        );
    }
    out.push_str(extra_header);
    out.push_str("</head>");
    out
}

/// The index page for one branch and target, listing its crates.
fn render_branch_index(meta: &BranchMeta, banner_header: &str, banner_before: &str) -> String {
    let target_label = if meta.target == "wasm" {
        "wasm32"
    } else {
        "native"
    };
    let title = if meta.version.is_empty() {
        format!(
            "Spodeian Core — {} ({target_label}, {})",
            meta.git_ref, meta.sha
        )
    } else {
        format!(
            "Spodeian Core — {} ({target_label}, {}, {})",
            meta.git_ref, meta.version, meta.sha
        )
    };
    let desc = format!(
        "Rust API documentation for Spodeian Core ({}, {target_label}).",
        meta.git_ref
    );

    let mut out = render_rustdoc_head(&title, &desc, "./", &meta.assets, banner_header);
    out.push_str("<body class=\"rustdoc mod sys\">");
    out.push_str("<a class=\"skip-main-content\" href=\"#main-content\">Skip to main content</a>");
    out.push_str(banner_before);
    out.push_str("<rustdoc-topbar><h2><a href=\"#\">Spodeian Core</a></h2></rustdoc-topbar>");
    out.push_str("<nav class=\"sidebar\"><div class=\"sidebar-crate\">");
    if let Some(logo) = &meta.assets.rust_logo_svg {
        let _ = write!(
            out,
            "<a class=\"logo-container\" href=\"./index.html\"><img class=\"rust-logo\" \
             src=\"./static.files/{}\" alt=\"Rust logo\"></a>",
            escape_html(logo)
        );
    }
    let _ = write!(
        out,
        "<h2><a href=\"./index.html\">Spodeian Core</a><span class=\"version\">{}</span></h2>\
         </div><div class=\"version\">{} · {} · {}</div>\
         <div class=\"sidebar-elems\"><section id=\"rustdoc-toc\"><h3>Crates</h3>\
         <ul class=\"block\">",
        escape_html(if meta.version.is_empty() {
            &meta.git_ref
        } else {
            &meta.version
        }),
        escape_html(&meta.git_ref),
        escape_html(target_label),
        escape_html(&meta.sha),
    );
    for c in &meta.crates {
        let _ = write!(
            out,
            "<li><a href=\"./{lib}/index.html\">{name}</a></li>",
            lib = escape_html(&c.lib),
            name = escape_html(&c.name),
        );
    }
    out.push_str("</ul></section></div></nav>");
    out.push_str("<div class=\"sidebar-resizer\" title=\"Drag to resize sidebar\"></div>");
    out.push_str("<main><div class=\"width-limiter\"><section id=\"main-content\" class=\"content\" tabindex=\"-1\">");
    let _ = write!(
        out,
        "<div class=\"main-heading\"><h1>Spodeian Core <span>{} · {}</span></h1>\
         <rustdoc-toolbar></rustdoc-toolbar>\
         <span class=\"sub-heading\">{}commit <code>{}</code></span></div>",
        escape_html(&meta.git_ref),
        escape_html(target_label),
        if meta.version.is_empty() {
            String::new()
        } else {
            format!("{} · ", escape_html(&meta.version))
        },
        escape_html(&meta.sha),
    );
    out.push_str("<h2 id=\"crates\" class=\"section-header\">Workspace Crates<a href=\"#crates\" class=\"anchor\">§</a></h2>");
    out.push_str("<dl class=\"item-table\">");
    for c in &meta.crates {
        let _ = write!(
            out,
            "<dt><a class=\"mod\" href=\"./{lib}/index.html\">{name}</a> \
             <span class=\"version\">{ver}</span></dt><dd>{desc}</dd>",
            lib = escape_html(&c.lib),
            name = escape_html(&c.name),
            ver = escape_html(&c.version),
            desc = escape_html(&c.description),
        );
    }
    out.push_str("</dl></section></div></main></body></html>\n");
    out
}

/// `branch-index`: run at the repository root after `cargo doc`. Writes `meta.json` and
/// `index.html` into the doc directory for the library crates that were documented.
///
/// The version is the latest git tag on `main`, otherwise the workspace version.
fn cmd_branch_index(flags: &BTreeMap<String, String>) -> Result<(), String> {
    let git_ref = require_flag(flags, "ref")?;
    let target = require_flag(flags, "target")?;
    let doc_dir = Path::new(require_flag(flags, "doc-dir")?);
    let _base_path = require_flag(flags, "base-path")?;
    let banner_header = read_file(Path::new(require_flag(flags, "banner-header")?))?;
    let banner_before = read_file(Path::new(require_flag(flags, "banner-before")?))?;

    let metadata_json = run_stdout("cargo", &["metadata", "--no-deps", "--format-version", "1"])?;
    let metadata: CargoMetadata =
        serde_json::from_str(&metadata_json).map_err(|e| format!("invalid cargo metadata: {e}"))?;
    let sha = run_stdout("git", &["rev-parse", "--short", "HEAD"])?
        .trim()
        .to_owned();
    let tag = if git_ref == "main" {
        run_stdout("git", &["describe", "--tags", "--abbrev=0"])
            .ok()
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };

    let cargo_toml = read_file(Path::new("Cargo.toml"))?;
    let workspace_version = parse_workspace_version(&cargo_toml).unwrap_or_default();
    let version = if !tag.is_empty() {
        tag.clone()
    } else if !workspace_version.is_empty() {
        format!("v{workspace_version}")
    } else {
        String::new()
    };

    let mut crates = Vec::new();
    for pkg in metadata.packages {
        let Some(lib_target) = pkg.targets.iter().find(|t| {
            t.kind
                .iter()
                .any(|k| matches!(k.as_str(), "lib" | "rlib" | "proc-macro"))
        }) else {
            continue;
        };
        let lib = lib_target.name.replace('-', "_");
        if !doc_dir.join(&lib).join("index.html").is_file() {
            continue;
        }
        crates.push(CrateEntry {
            name: pkg.name,
            lib,
            version: pkg.version,
            description: pkg.description.unwrap_or_default().trim().to_owned(),
        });
    }
    crates.sort_by(|a, b| a.name.cmp(&b.name));

    let assets = discover_assets(doc_dir)?;
    let meta = BranchMeta {
        git_ref: git_ref.to_owned(),
        target: target.to_owned(),
        sha,
        version,
        tag,
        crates,
        assets,
    };

    let json = serde_json::to_string_pretty(&meta)
        .map_err(|e| format!("failed to serialize meta: {e}"))?;
    write_file(&doc_dir.join("meta.json"), &(json + "\n"))?;
    write_file(
        &doc_dir.join("index.html"),
        &render_branch_index(&meta, &banner_header, &banner_before),
    )?;
    Ok(())
}

/// The content of a page rustdoc rendered from Markdown, without its title and surrounding
/// document.
fn extract_rustdoc_md_body(html: &str) -> String {
    let body_start = if let Some(h1_idx) = html.find("<h1 class=\"title\">") {
        html[h1_idx..]
            .find("</h1>")
            .map(|end| h1_idx + end + "</h1>".len())
            .unwrap_or(h1_idx)
    } else if let Some(ie_idx) = html.find("<![endif]-->") {
        ie_idx + "<![endif]-->".len()
    } else if let Some(b_idx) = html.find("<body") {
        html[b_idx..]
            .find('>')
            .map(|end| b_idx + end + 1)
            .unwrap_or(0)
    } else {
        0
    };
    let rest = &html[body_start..];
    let body_end = rest.find("</body>").unwrap_or(rest.len());
    rest[..body_end].trim().to_owned()
}

/// The version and commit shown on a branch card, or the commit alone when there is no version.
fn badge(meta: &BranchMeta) -> String {
    if meta.version.is_empty() {
        meta.sha.clone()
    } else {
        format!("{} · {}", meta.version, meta.sha)
    }
}

/// A crate's native and wasm32 links for one branch in the root table, or a dash when it was built
/// for neither.
fn branch_cell(prefix: &str, native_c: Option<&CrateEntry>, wasm_c: Option<&CrateEntry>) -> String {
    let mut parts = Vec::new();
    if let Some(c) = native_c {
        parts.push(format!(
            "<a href=\"./{prefix}/{}/index.html\">native</a>",
            escape_html(&c.lib)
        ));
    }
    if let Some(c) = wasm_c {
        parts.push(format!(
            "<a href=\"./{prefix}/wasm/{}/index.html\">wasm32</a>",
            escape_html(&c.lib)
        ));
    }
    if parts.is_empty() {
        "—".into()
    } else {
        parts.join(" / ")
    }
}

/// The root landing page: the overview, a card for each branch and a table of every crate in any of
/// the four views.
fn render_root_index(
    base_path: &str,
    main_native: &BranchMeta,
    main_wasm: &BranchMeta,
    dev_native: &BranchMeta,
    dev_wasm: &BranchMeta,
    overview_fragment: &str,
) -> String {
    let mn: BTreeMap<&str, &CrateEntry> = main_native
        .crates
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let mw: BTreeMap<&str, &CrateEntry> = main_wasm
        .crates
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let dn: BTreeMap<&str, &CrateEntry> = dev_native
        .crates
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let dw: BTreeMap<&str, &CrateEntry> = dev_wasm
        .crates
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();

    let all_names: BTreeSet<&str> = mn
        .keys()
        .chain(mw.keys())
        .chain(dn.keys())
        .chain(dw.keys())
        .copied()
        .collect();

    let extra_css = format!(
        "{}<style>
.spodeian-cards {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(15rem, 1fr)); gap: 1rem; margin: 1.25rem 0 1.5rem; }}
.spodeian-card {{ padding: 0.9rem 1.1rem; border: 1px solid var(--border-color); border-radius: 6px; background: var(--sidebar-background-color); }}
.spodeian-card h2 {{ margin: 0 0 0.25rem; font-size: 1.1rem; border: none; }}
.spodeian-card p {{ margin: 0 0 0.5rem; font-size: 0.9rem; opacity: 0.85; }}
.spodeian-card a {{ margin-right: 1rem; }}
.spodeian-table {{ width: 100%; border-collapse: collapse; margin-top: 0.75rem; }}
.spodeian-table th, .spodeian-table td {{ text-align: left; padding: 0.55rem 0.5rem; border-bottom: 1px solid var(--border-color); vertical-align: top; }}
.spodeian-table th {{ font-weight: 600; }}
</style>\n",
        render_banner_header()
    );

    let mut out = render_rustdoc_head(
        "Spodeian Core API Documentation",
        "Rust API documentation for Spodeian Core (main and dev, native and wasm32).",
        "./main/",
        &main_native.assets,
        &extra_css,
    );
    out.push_str("<body class=\"rustdoc mod sys\">");
    out.push_str("<a class=\"skip-main-content\" href=\"#main-content\">Skip to main content</a>");
    out.push_str(&render_banner_before(base_path, None));
    out.push_str("<rustdoc-topbar><h2><a href=\"#\">Spodeian Core</a></h2></rustdoc-topbar>");
    out.push_str("<nav class=\"sidebar\"><div class=\"sidebar-crate\">");
    if let Some(logo) = &main_native.assets.rust_logo_svg {
        let _ = write!(
            out,
            "<a class=\"logo-container\" href=\"./index.html\"><img class=\"rust-logo\" \
             src=\"./main/static.files/{}\" alt=\"Rust logo\"></a>",
            escape_html(logo)
        );
    }
    let _ = write!(
        out,
        "<h2><a href=\"./index.html\">Spodeian Core</a><span class=\"version\">{}</span></h2>\
         </div><div class=\"sidebar-elems\">\
         <section><h3>Versions</h3><ul class=\"block\">\
         <li><a href=\"./main/\">main (native)</a></li>\
         <li><a href=\"./main/wasm/\">main (wasm32)</a></li>\
         <li><a href=\"./dev/\">dev (native)</a></li>\
         <li><a href=\"./dev/wasm/\">dev (wasm32)</a></li>\
         </ul></section>\
         <section id=\"rustdoc-toc\"><h3>Crates</h3><ul class=\"block\">",
        escape_html(&main_native.version)
    );
    for name in &all_names {
        let target_href = mn
            .get(name)
            .map(|c| format!("./main/{}/index.html", c.lib))
            .or_else(|| dn.get(name).map(|c| format!("./dev/{}/index.html", c.lib)))
            .or_else(|| {
                mw.get(name)
                    .map(|c| format!("./main/wasm/{}/index.html", c.lib))
            })
            .or_else(|| {
                dw.get(name)
                    .map(|c| format!("./dev/wasm/{}/index.html", c.lib))
            });
        if let Some(href) = target_href {
            let _ = write!(
                out,
                "<li><a href=\"{}\">{}</a></li>",
                escape_html(&href),
                escape_html(name)
            );
        }
    }
    out.push_str("</ul></section></div></nav>");
    out.push_str("<div class=\"sidebar-resizer\" title=\"Drag to resize sidebar\"></div>");
    out.push_str("<main><div class=\"width-limiter\"><section id=\"main-content\" class=\"content\" tabindex=\"-1\">");
    out.push_str("<div class=\"main-heading\"><h1>Spodeian Core API Documentation</h1><rustdoc-toolbar></rustdoc-toolbar></div>");
    if !overview_fragment.is_empty() {
        let _ = write!(out, "<div class=\"docblock\">{overview_fragment}</div>");
    }
    let _ = write!(
        out,
        "<section class=\"spodeian-cards\" aria-label=\"Documentation branches\">\
         <div class=\"spodeian-card\"><h2>Latest Release (<code>main</code>)</h2>\
         <p>{}</p><a href=\"./main/\">Native docs</a><a href=\"./main/wasm/\">wasm32 docs</a></div>\
         <div class=\"spodeian-card\"><h2>Development (<code>dev</code>)</h2>\
         <p>{}</p><a href=\"./dev/\">Native docs</a><a href=\"./dev/wasm/\">wasm32 docs</a></div>\
         </section>",
        escape_html(&badge(main_native)),
        escape_html(&badge(dev_native)),
    );
    out.push_str("<h2 id=\"crates\" class=\"section-header\">Workspace Crates<a href=\"#crates\" class=\"anchor\">§</a></h2>");
    out.push_str("<table class=\"spodeian-table\"><thead><tr><th>Crate</th><th>Version</th><th>main</th><th>dev</th><th>Description</th></tr></thead><tbody>");
    for name in &all_names {
        let mc_n = mn.get(name).copied();
        let mc_w = mw.get(name).copied();
        let dc_n = dn.get(name).copied();
        let dc_w = dw.get(name).copied();
        let Some(primary) = dc_n.or(dc_w).or(mc_n).or(mc_w) else {
            continue;
        };
        let _ = write!(
            out,
            "<tr><td><code>{}</code></td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape_html(name),
            escape_html(&primary.version),
            branch_cell("main", mc_n, mc_w),
            branch_cell("dev", dc_n, dc_w),
            escape_html(&primary.description),
        );
    }
    out.push_str("</tbody></table></section></div></main></body></html>\n");
    out
}

/// Reads a `meta.json` written by `branch-index`.
fn load_meta(path: &Path) -> Result<BranchMeta, String> {
    let raw = read_file(path)?;
    serde_json::from_str(&raw).map_err(|e| format!("invalid {}: {e}", path.display()))
}

/// `root-index`: writes the site's `index.html` from the four views' metadata and the overview
/// page, plus `.nojekyll` so GitHub Pages serves the files as they are.
fn cmd_root_index(flags: &BTreeMap<String, String>) -> Result<(), String> {
    let site_dir = PathBuf::from(require_flag(flags, "site-dir")?);
    let base_path = require_flag(flags, "base-path")?;
    let overview_html = read_file(Path::new(require_flag(flags, "overview-html")?))?;

    write_file(&site_dir.join(".nojekyll"), "")?;
    let main_native = load_meta(&site_dir.join("main/meta.json"))?;
    let main_wasm = load_meta(&site_dir.join("main/wasm/meta.json"))?;
    let dev_native = load_meta(&site_dir.join("dev/meta.json"))?;
    let dev_wasm = load_meta(&site_dir.join("dev/wasm/meta.json"))?;
    let fragment = extract_rustdoc_md_body(&overview_html);

    write_file(
        &site_dir.join("index.html"),
        &render_root_index(
            base_path,
            &main_native,
            &main_wasm,
            &dev_native,
            &dev_wasm,
            &fragment,
        ),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta(git_ref: &str, target: &str) -> BranchMeta {
        BranchMeta {
            git_ref: git_ref.into(),
            target: target.into(),
            sha: "abc1234".into(),
            version: "v5.1.0".into(),
            tag: if git_ref == "main" {
                "v5.1.0".into()
            } else {
                String::new()
            },
            crates: vec![CrateEntry {
                name: "spodeian-cache".into(),
                lib: "spodeian_cache".into(),
                version: "1.4.0".into(),
                description: "Caching <engine> & store".into(),
            }],
            assets: Assets {
                normalize_css: "normalize-1.css".into(),
                rustdoc_css: "rustdoc-2.css".into(),
                noscript_css: Some("noscript-3.css".into()),
                storage_js: "storage-4.js".into(),
                main_js: "main-5.js".into(),
                search_js: Some("search-6.js".into()),
                stringdex_js: Some("stringdex-7.js".into()),
                settings_js: Some("settings-8.js".into()),
                favicon_png: Some("favicon-32x32-9.png".into()),
                favicon_svg: Some("favicon-0.svg".into()),
                rust_logo_svg: Some("rust-logo-a.svg".into()),
            },
        }
    }

    #[test]
    fn escapes_html_entities() {
        assert_eq!(
            escape_html("<a href=\"x\">'&'</a>"),
            "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;"
        );
    }

    #[test]
    fn normalizes_base_paths() {
        assert_eq!(normalize_base_path("/"), "");
        assert_eq!(normalize_base_path(""), "");
        assert_eq!(normalize_base_path("spodeian-core/"), "/spodeian-core");
        assert_eq!(normalize_base_path("/spodeian-core/"), "/spodeian-core");
    }

    #[test]
    fn extracts_markdown_body_after_title() {
        let html = "<!DOCTYPE html><body><!--[if lte IE 8]>old<![endif]--><h1 class=\"title\">T</h1><p>Hello</p></body></html>";
        assert_eq!(extract_rustdoc_md_body(html), "<p>Hello</p>");

        let no_h1 = "<body><!--[if lte IE 8]>old<![endif]--><p>Body</p></body>";
        assert_eq!(extract_rustdoc_md_body(no_h1), "<p>Body</p>");
    }

    #[test]
    fn parses_workspace_version_only_from_workspace_package() {
        let toml = "[package]\nversion = \"0.0.1\"\n[workspace.package]\nversion = \"5.1.0\"\n";
        assert_eq!(parse_workspace_version(toml).as_deref(), Some("5.1.0"));
    }

    #[test]
    fn banner_marks_active_view_and_adds_switch_attr() {
        let html = render_banner_before("/spodeian-core/", Some(("dev", "wasm")));
        assert!(html.contains("href=\"/spodeian-core/\""));
        assert!(html.contains(
            "<a href=\"/spodeian-core/dev/wasm/\" aria-current=\"page\">dev (wasm32)</a>"
        ));
        assert!(html.contains("href=\"/spodeian-core/main/\" data-spodeian-switch=\"1\""));
        assert!(html.contains("AbortController"));
    }

    #[test]
    fn branch_index_uses_rustdoc_shell_and_escapes_description() {
        let meta = sample_meta("main", "native");
        let before = render_banner_before("/spodeian-core", Some(("main", "native")));
        let html = render_branch_index(&meta, render_banner_header(), &before);
        assert!(html.contains("rustdoc-2.css"));
        assert!(html.contains("<rustdoc-toolbar></rustdoc-toolbar>"));
        assert!(html.contains("href=\"./spodeian_cache/index.html\""));
        assert!(html.contains("Caching &lt;engine&gt; &amp; store"));
        assert!(html.contains("spodeian-doc-bar"));
    }

    #[test]
    fn root_index_links_all_four_views_and_embeds_overview() {
        let html = render_root_index(
            "/spodeian-core",
            &sample_meta("main", "native"),
            &sample_meta("main", "wasm"),
            &sample_meta("dev", "native"),
            &sample_meta("dev", "wasm"),
            "<p>Overview text</p>",
        );
        assert!(html.contains("data-root-path=\"./main/\""));
        assert!(html.contains("<rustdoc-toolbar></rustdoc-toolbar>"));
        assert!(html.contains("<p>Overview text</p>"));
        assert!(html.contains("./main/spodeian_cache/index.html"));
        assert!(html.contains("./main/wasm/spodeian_cache/index.html"));
        assert!(html.contains("./dev/spodeian_cache/index.html"));
        assert!(html.contains("./dev/wasm/spodeian_cache/index.html"));
        assert!(html.contains("class=\"spodeian-card\""));
    }
}
