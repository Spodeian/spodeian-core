//! Pipeline stages 3 and 4: pre-render HTML, write `sitemap.xml` / `robots.txt` / `_headers` /
//! `sw.js` / `.well-known/spodeian-app.json`, check embedded egui surfaces, and scan built artifacts.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build**

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use spodeian_web_utils::pwa::{
    CSP_PLACEHOLDER, generate_robots_txt, generate_sitemap_xml, inline_script_hashes,
    populate_service_worker, remove_nonce,
};

use super::pipeline::{Client, Error, Finding, verdict};
use crate::guard::{self, Severity};
use crate::manifest::{Env, Mount, PageDef, Render, SiteManifest};

/// Attribute placed on embedded egui surface placeholders so `finalise` can verify every
/// `Mount::Embedded` surface is mounted on at least one built page.
///
/// **Stability: Experimental** · **Contexts: build**
pub const SURFACE_ATTR: &str = "data-spodeian-surface";

const SW_TEMPLATE: &str = include_str!("sw.js");
/// Leptos's island loader waits for an idle callback with no timeout, which may never come, and
/// the islands then stay dead. It is a module, so this runs first from anywhere in `<head>`.
const IDLE_TIMEOUT: &str = "<script>(function(){var idle=window.requestIdleCallback;\
    if(idle)window.requestIdleCallback=function(c){return idle.call(window,c,{timeout:200})}})();\
    </script>";
/// Registers the `sw.js` this stage writes. Not inside a Tauri window: the app already holds every
/// file, and a cached copy would outlive an app update.
const SW_REGISTER: &str = "<script>if('serviceWorker' in navigator&&!window.__TAURI_INTERNALS__)\
    addEventListener('load',function(){navigator.serviceWorker.register('/sw.js')\
    .catch(function(e){console.warn('service worker',e)})})</script>";
const LEFTOVER_TOKENS: [&str; 4] = [
    "__BUILD_ID__",
    "__PRECACHE_URLS__",
    "__INLINE_SCRIPT_HASHES__",
    "__SITE_ID__",
];
const DEFAULT_HEADERS: &str = "\
/*
  X-Frame-Options: DENY
  X-Content-Type-Options: nosniff
  Referrer-Policy: strict-origin-when-cross-origin
  Content-Security-Policy: default-src 'self'; script-src 'self' __INLINE_SCRIPT_HASHES__; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'
";

/// Options for [`finalise`].
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone)]
pub struct FinaliseOptions {
    /// Target environment (`Dev`, `Preview`, `Production`).
    pub env: Env,
    /// Leptos browser runtime shape.
    pub client: Client,
    /// Whether to emit and populate `sw.js`, and register it from every page.
    pub pwa: bool,
    /// Build identifier (typically the short git SHA); when empty or `"unknown"`, a content hash
    /// is computed by `populate_service_worker`.
    pub build_id: String,
}

/// Summary returned by [`finalise`].
///
/// **Stability: Experimental** · **Contexts: build**
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FinaliseOutput {
    /// Placeholder, guard, link, surface, and static-mode findings discovered in `dist/public`.
    pub findings: Vec<Finding>,
    /// `Mount::Embedded` surface names left unchecked because the manifest includes `Render::Edge`
    /// pages whose HTML is not pre-rendered at build time.
    pub unchecked_surfaces: Vec<&'static str>,
}

#[derive(Serialize)]
struct AppManifest<'a> {
    id: &'a str,
    name: &'a str,
    tagline: &'a str,
    url: &'a str,
    version: &'a str,
    build: &'a str,
}

/// Renders every `Render::Build` page into `public`, strips per-render nonces, and asserts the
/// §6.2 rule 4 hydration whitespace invariant (no leading whitespace or text inside `<body>`).
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// Returns an error if `render_page` fails, `<body>` has leading whitespace before its first child
/// element, or writing the HTML file fails.
pub fn prerender<F>(
    public: &Path,
    site: &SiteManifest,
    mut render_page: F,
) -> Result<Vec<PathBuf>, Error>
where
    F: FnMut(&PageDef) -> Result<String, Error>,
{
    let mut written = Vec::new();
    for page in site.pages {
        if !matches!(page.render, Render::Build) {
            continue;
        }
        let html = remove_nonce(&render_page(page)?);
        check_body_first_child(page.path, &html)?;
        let out_path = page_output_path(public, page.path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&out_path, html)?;
        written.push(out_path);
    }
    Ok(written)
}

/// Minimal fallback HTML5 document used when [`super::pipeline::build`] runs without a custom
/// Leptos renderer.
///
/// **Stability: Experimental** · **Contexts: build**
#[must_use]
pub fn default_page_html(site: &SiteManifest, page: &PageDef) -> String {
    let title = escape_html(page.title);
    let site_name = escape_html(site.brand.name);
    let desc = escape_html(page.description);
    let full_title = if site.brand.name.is_empty() {
        title.clone()
    } else {
        format!("{title} — {site_name}")
    };
    let script = crate::prefs::head_script(site);
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>{full_title}</title><meta name=\"description\" content=\"{desc}\">\
         <script>{script}</script></head>\
         <body><main><h1>{title}</h1><p>{desc}</p></main></body></html>"
    )
}

/// Stage 4: writes `sitemap.xml`, `robots.txt`, `.well-known/spodeian-app.json`, `_headers`, and
/// (when `options.pwa`) `sw.js`, verifies expected pages and embedded surfaces, and scans all built
/// HTML/JSON/JS/WASM artifacts.
///
/// **Stability: Experimental** · **Contexts: build**
///
/// # Errors
/// Returns an error on I/O failure or if any unallowed error finding remains.
pub fn finalise(
    public: &Path,
    site: &SiteManifest,
    options: &FinaliseOptions,
) -> Result<FinaliseOutput, Error> {
    let (output, result) = finalise_with_report(public, site, options);
    result.map(|()| output)
}

pub(crate) fn finalise_with_report(
    public: &Path,
    site: &SiteManifest,
    options: &FinaliseOptions,
) -> (FinaliseOutput, Result<(), Error>) {
    finalise_with_version(public, site, options, None)
}

pub(crate) fn finalise_with_version(
    public: &Path,
    site: &SiteManifest,
    options: &FinaliseOptions,
    app_version: Option<&str>,
) -> (FinaliseOutput, Result<(), Error>) {
    let mut output = FinaliseOutput::default();
    if let Err(err) = run_finalise(public, site, options, app_version, &mut output) {
        return (output, Err(err));
    }
    let res = verdict(&output.findings);
    (output, res)
}

fn run_finalise(
    public: &Path,
    site: &SiteManifest,
    options: &FinaliseOptions,
    app_version: Option<&str>,
    output: &mut FinaliseOutput,
) -> Result<(), Error> {
    fs::create_dir_all(public)?;

    // 1. Expected build pages (§9.3).
    for page in site.pages {
        if matches!(page.render, Render::Build) && page.sitemap.is_some() {
            let path = page_output_path(public, page.path);
            if !path.is_file() {
                output.findings.push(error_finding(
                    page.id,
                    format!("expected rendered page missing at {}", path.display()),
                ));
            }
        }
    }

    // 2. sitemap.xml.
    let routes: Vec<(&str, &str)> = site
        .pages
        .iter()
        .filter(|p| !(p.draft && options.env == Env::Production))
        .filter_map(|p| p.sitemap.map(|priority| (p.path, priority)))
        .collect();
    fs::write(
        public.join("sitemap.xml"),
        generate_sitemap_xml(site.base_url, &routes),
    )?;

    let redirects = super::launch::redirects(site.pages);
    if !redirects.is_empty() {
        let path = public.join("_redirects");
        // Rules the project keeps by hand stay first: the first match wins.
        let mut all = if path.exists() {
            fs::read_to_string(&path)?
        } else {
            String::new()
        };
        if !all.is_empty() && !all.ends_with('\n') {
            all.push('\n');
        }
        all.push_str(&redirects);
        fs::write(path, all)?;
    }

    // 3. robots.txt.
    let robots = if options.env == Env::Production {
        generate_robots_txt(site.base_url)
    } else {
        "User-agent: *\nDisallow: /\n".to_string()
    };
    fs::write(public.join("robots.txt"), robots)?;

    // 4. .well-known/spodeian-app.json (§5.4).
    let well_known = public.join(".well-known");
    fs::create_dir_all(&well_known)?;
    let app_manifest = AppManifest {
        id: site.id,
        name: site.brand.name,
        tagline: site.brand.tagline,
        url: site.base_url,
        version: app_version.unwrap_or(env!("CARGO_PKG_VERSION")),
        build: &options.build_id,
    };
    fs::write(
        well_known.join("spodeian-app.json"),
        serde_json::to_vec_pretty(&app_manifest)?,
    )?;

    let files = collect_files(public)?;
    let html_paths: Vec<PathBuf> = files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "html"))
        .cloned()
        .collect();
    // Before the CSP hashes and the service worker's build ID are taken from the pages.
    let html_docs: Vec<(String, String)> = spodeian_parallel::par_map_min(&html_paths, 4, |page| {
        let mut html = fs::read_to_string(page)?;
        let scripts = [
            (options.client == Client::Islands, IDLE_TIMEOUT),
            (options.pwa, SW_REGISTER),
        ];
        let mut changed = false;
        for (wanted, script) in scripts {
            if wanted
                && !html.contains(script)
                && let Some(head_end) = html.find("</head>")
            {
                html.insert_str(head_end, script);
                changed = true;
            }
        }
        if changed {
            fs::write(page, &html)?;
        }
        std::io::Result::Ok((rel_path(public, page), html))
    })
    .into_iter()
    .collect::<Result<Vec<_>, _>>()?;

    // 5. _headers (CSP inline script hashes + non-production noindex).
    let mut hashes = BTreeSet::new();
    for (_, html) in &html_docs {
        hashes.extend(inline_script_hashes(html));
    }
    let headers_path = public.join("_headers");
    let raw_headers = if headers_path.exists() {
        fs::read_to_string(&headers_path)?
    } else {
        DEFAULT_HEADERS.to_string()
    };
    let sources: Vec<String> = hashes.iter().map(|h| format!("'sha256-{h}'")).collect();
    let mut sources = sources.join(" ");
    // Browsers refuse to compile wasm under a `script-src` that doesn't say so.
    if (options.client != Client::None || !site.egui.is_empty())
        && !raw_headers.contains("'wasm-unsafe-eval'")
    {
        sources = format!("'wasm-unsafe-eval' {sources}");
    }
    let mut headers = raw_headers.replace(CSP_PLACEHOLDER, &sources);
    if options.env != Env::Production {
        headers = guard::apply_noindex_header(&headers);
    }
    fs::write(&headers_path, &headers)?;

    // 6. sw.js (§7.3).
    let sw_path = public.join("sw.js");
    if options.pwa {
        let mut sw = SW_TEMPLATE.replace("__SITE_ID__", site.id);
        if !options.build_id.is_empty() && options.build_id != "unknown" {
            sw = sw.replace("__BUILD_ID__", &options.build_id);
        }
        fs::write(&sw_path, sw)?;
        let _ = populate_service_worker(public)?;
    } else if sw_path.exists() {
        fs::remove_file(&sw_path)?;
    }

    // Refresh file list after writing sitemap/robots/_headers/sw.js.
    let files = collect_files(public)?;

    // 7. Static no-wasm rule (§6.2 rule 9).
    if options.client == Client::None {
        for file in &files {
            if file.extension().is_some_and(|e| e == "wasm") {
                let rel = rel_path(public, file);
                // Embedded surfaces go under `egui/`, a page-mounted one under its own path.
                let in_egui = site.egui.iter().any(|s| match s.mount {
                    Mount::Embedded => rel.starts_with("egui/"),
                    // The `/` stops `/app` also allowing `apple/`.
                    Mount::Page(url) => match url.trim_matches('/') {
                        "" => true,
                        dir => rel.starts_with(&format!("{dir}/")),
                    },
                });
                if !in_egui {
                    output.findings.push(error_finding(
                        rel,
                        "client = none build must not ship Leptos wasm".to_string(),
                    ));
                }
            }
        }
        for (rel, html) in &html_docs {
            if html.contains("/pkg/") {
                output.findings.push(error_finding(
                    rel.clone(),
                    "client = none HTML must not reference /pkg/".to_string(),
                ));
            }
        }
    }

    // 8. Embedded-surface check (§6.4).
    let mut mounted_surfaces = BTreeSet::new();
    for (_, html) in &html_docs {
        for name in find_attr_values(html, SURFACE_ATTR) {
            mounted_surfaces.insert(name);
        }
    }
    let has_edge = site
        .pages
        .iter()
        .any(|p| matches!(p.render, Render::Edge { .. }));
    for surface in site.egui {
        if matches!(surface.mount, Mount::Embedded) && !mounted_surfaces.contains(surface.name) {
            if has_edge {
                output.unchecked_surfaces.push(surface.name);
            } else {
                output.findings.push(error_finding(
                    surface.name,
                    "embedded surface is not mounted in any built page".to_string(),
                ));
            }
        }
    }
    for name in &mounted_surfaces {
        let known = site
            .egui
            .iter()
            .any(|s| matches!(s.mount, Mount::Embedded) && s.name == name);
        if !known {
            output.findings.push(error_finding(
                name.clone(),
                "page mounts an embedded surface not listed in SITE.egui".to_string(),
            ));
        }
    }

    // 9. Artifact scans (§9.3).
    let strict_copy = options.env == Env::Production;
    let html_findings = spodeian_parallel::par_map_min(&html_docs, 4, |(rel, html)| {
        let mut found = Vec::new();
        scan_guard_text(html, rel, site, strict_copy, &mut found);
        for label in guard::find_placeholders(html) {
            found.push(Finding {
                location: rel.clone(),
                problem: format!("placeholder \"{label}\""),
                warning: !strict_copy,
                allowed: None,
            });
        }
        scan_leftover_tokens(html, rel, &mut found);
        scan_internal_links(html, rel, public, &mut found);
        found
    });
    for found in html_findings {
        output.findings.extend(found);
    }

    let non_html_files: Vec<PathBuf> = files
        .into_iter()
        .filter(|file| file.extension().and_then(|e| e.to_str()) != Some("html"))
        .collect();
    let asset_findings = spodeian_parallel::par_map_min(&non_html_files, 4, |file| {
        let mut found = Vec::new();
        let rel = rel_path(public, file);
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
        match ext {
            "json" | "js" => {
                let text = fs::read_to_string(file)?;
                scan_guard_text(&text, &rel, site, strict_copy, &mut found);
                if ext == "js" {
                    scan_leftover_tokens(&text, &rel, &mut found);
                }
            }
            "wasm" => {
                let bytes = fs::read(file)?;
                // Compiled Rust names closures `{{closure}}`, so template syntax means
                // nothing in a binary; the copy checks still apply.
                let text = extract_wasm_strings(&bytes)
                    .replace("{{", "  ")
                    .replace("{%", "  ");
                scan_guard_text(&text, &rel, site, strict_copy, &mut found);
                // The other way a term gets here: the manifest's own list, compiled in.
                for f in &mut found {
                    f.problem.push_str(
                        " (compiled in; if only the guard list names it, build that list \
                         with GuardRules::for_build)",
                    );
                }
            }
            _ if name == "_headers" => {
                let text = fs::read_to_string(file)?;
                scan_leftover_tokens(&text, &rel, &mut found);
            }
            _ => {}
        }
        Ok::<Vec<Finding>, Error>(found)
    });
    for res in asset_findings {
        output.findings.extend(res?);
    }

    Ok(())
}

fn scan_guard_text(
    text: &str,
    location: &str,
    site: &SiteManifest,
    strict_copy: bool,
    findings: &mut Vec<Finding>,
) {
    for f in guard::check_text(text, location, &site.guard) {
        findings.push(Finding {
            location: location.to_string(),
            problem: format!("\"{}\"", f.pattern),
            warning: !strict_copy || f.severity == Severity::Warning,
            allowed: f.allowed.map(Into::into),
        });
    }
}

fn scan_leftover_tokens(text: &str, location: &str, findings: &mut Vec<Finding>) {
    for token in LEFTOVER_TOKENS {
        if text.contains(token) {
            findings.push(error_finding(
                location,
                format!("leftover build token \"{token}\""),
            ));
        }
    }
}

fn scan_internal_links(html: &str, location: &str, public: &Path, findings: &mut Vec<Finding>) {
    for attr in ["href", "src"] {
        for raw in find_attr_values(html, attr) {
            if !raw.starts_with('/') || raw.starts_with("//") {
                continue;
            }
            let path_part = raw.split(['#', '?']).next().unwrap_or("");
            if path_part.is_empty() || path_part == "/api" || path_part.starts_with("/api/") {
                continue;
            }
            if !resolves_in_public(public, path_part) {
                findings.push(error_finding(
                    location,
                    format!("broken internal link \"{raw}\""),
                ));
            }
        }
    }
}

fn resolves_in_public(public: &Path, path: &str) -> bool {
    let trimmed = path.trim_start_matches('/');
    if trimmed.is_empty() {
        return public.join("index.html").is_file();
    }
    if path.ends_with('/') {
        return public
            .join(trimmed.trim_end_matches('/'))
            .join("index.html")
            .is_file();
    }
    let direct = public.join(trimmed);
    if direct.is_file() {
        return true;
    }
    let as_html = public.join(format!("{trimmed}.html"));
    if as_html.is_file() {
        return true;
    }
    public.join(trimmed).join("index.html").is_file()
}

fn page_output_path(public: &Path, path: &str) -> PathBuf {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return public.join("index.html");
    }
    if path.ends_with('/') {
        return public.join(trimmed).join("index.html");
    }
    if trimmed.ends_with(".html") {
        return public.join(trimmed);
    }
    public.join(format!("{trimmed}.html"))
}

fn check_body_first_child(page_path: &str, html: &str) -> Result<(), Error> {
    let lower = html.to_ascii_lowercase();
    let Some(body_start) = lower.find("<body") else {
        return Err(Error(format!("rendered page {page_path} has no <body>")));
    };
    let Some(gt_rel) = html[body_start..].find('>') else {
        return Err(Error(format!(
            "rendered page {page_path} has an unclosed <body> tag"
        )));
    };
    let after = &html[body_start + gt_rel + 1..];
    if !after.starts_with('<') {
        return Err(Error(format!(
            "rendered page {page_path} has whitespace or text before <body>'s first child"
        )));
    }
    Ok(())
}

fn find_attr_values(html: &str, attr: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find(attr) {
        let before_ok = pos == 0
            || rest[..pos]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_whitespace() || c == '<');
        let after = &rest[pos + attr.len()..];
        if !before_ok {
            rest = after;
            continue;
        }
        let Some(after_eq) = after.trim_start().strip_prefix('=') else {
            rest = after;
            continue;
        };
        let after_eq = after_eq.trim_start();
        let Some(quote) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'') else {
            rest = after_eq;
            continue;
        };
        let inner = &after_eq[1..];
        let Some(end) = inner.find(quote) else {
            break;
        };
        values.push(inner[..end].trim().to_string());
        rest = &inner[end + 1..];
    }
    values
}

fn extract_wasm_strings(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut run = Vec::new();
    for &b in bytes {
        if (0x20..=0x7e).contains(&b) {
            run.push(b);
        } else {
            if run.len() >= 4
                && let Ok(s) = std::str::from_utf8(&run)
            {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(s);
            }
            run.clear();
        }
    }
    if run.len() >= 4
        && let Ok(s) = std::str::from_utf8(&run)
    {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(s);
    }
    out
}

fn collect_files(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut found = Vec::new();
    collect_files_inner(dir, &mut found)?;
    found.sort();
    Ok(found)
}

fn collect_files_inner(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), Error> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_files_inner(&path, found)?;
        } else {
            found.push(path);
        }
    }
    Ok(())
}

fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn error_finding(location: impl Into<String>, problem: String) -> Finding {
    Finding {
        location: location.into(),
        problem,
        warning: false,
        allowed: None,
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::manifest::{Brand, EguiSurface, GuardRules, Nav, Trust, page};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "spodeian-site-finalise-{}-{name}-{id}",
            std::process::id()
        ));
        if dir.exists() {
            fs::remove_dir_all(&dir).unwrap();
        }
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const HOME: PageDef = page(
        "home",
        "/",
        "Home",
        "Weekly pottery classes and weekend workshops for adults.",
    )
    .nav(Nav::Primary)
    .sitemap("1.0");
    const ABOUT: PageDef = page(
        "about",
        "/about",
        "About",
        "Meet the studio teachers and read about the kilns we use.",
    )
    .sitemap("0.8");
    const DRAFT_PAGE: PageDef = page(
        "draft",
        "/draft",
        "Draft",
        "Upcoming studio schedule still being drafted for next term.",
    )
    .sitemap("0.5")
    .draft();

    const SITE: SiteManifest = SiteManifest {
        id: "pottery",
        brand: Brand {
            name: "Pottery",
            tagline: "Clay studio",
            ..Brand::EMPTY
        },
        base_url: "https://pottery.test",
        pages: &[HOME, ABOUT],
        ..SiteManifest::DEFAULTS
    };

    fn opts(env: Env, pwa: bool) -> FinaliseOptions {
        FinaliseOptions {
            env,
            client: Client::None,
            pwa,
            build_id: "abc123def456".to_string(),
        }
    }

    #[test]
    fn pwa_pages_register_the_service_worker_once() {
        let public = temp_dir("register");
        prerender(&public, &SITE, |p| Ok(default_page_html(&SITE, p))).unwrap();
        for _ in 0..2 {
            finalise(&public, &SITE, &opts(Env::Production, true)).unwrap();
        }
        let html = fs::read_to_string(public.join("index.html")).unwrap();
        assert_eq!(html.matches(SW_REGISTER).count(), 1, "{html}");
        let headers = fs::read_to_string(public.join("_headers")).unwrap();
        for hash in inline_script_hashes(SW_REGISTER) {
            assert!(headers.contains(&hash), "{headers}");
        }

        let plain = temp_dir("no-register");
        prerender(&plain, &SITE, |p| Ok(default_page_html(&SITE, p))).unwrap();
        finalise(&plain, &SITE, &opts(Env::Production, false)).unwrap();
        let html = fs::read_to_string(plain.join("index.html")).unwrap();
        assert!(!html.contains("serviceWorker"), "{html}");
    }

    #[test]
    fn prerender_strips_nonces_and_rejects_body_whitespace() {
        let public = temp_dir("prerender");
        let files = prerender(&public, &SITE, |p| {
            Ok(format!(
                "<!doctype html><html><head></head><body><main><h1>{}</h1>\
                 <script nonce=\"sec123\">console.log(1)</script></main></body></html>",
                p.title
            ))
        })
        .unwrap();
        assert_eq!(files.len(), 2);
        let index = fs::read_to_string(public.join("index.html")).unwrap();
        assert!(!index.contains("nonce="));
        assert!(public.join("about.html").is_file());

        let err = prerender(&public, &SITE, |_| {
            Ok("<!doctype html><html><body>\n  <main></main></body></html>".to_string())
        })
        .unwrap_err();
        assert!(err.to_string().contains("whitespace"), "{err}");
    }

    #[test]
    fn finalise_writes_expected_artifacts_for_prod_and_preview() {
        let prod_dir = temp_dir("prod");
        const WITH_DRAFT: SiteManifest = SiteManifest {
            pages: &[HOME, DRAFT_PAGE],
            ..SITE
        };
        prerender(&prod_dir, &SITE, |p| {
            Ok(format!(
                "<!doctype html><html><head><script>init()</script></head>\
                 <body><main><h1>{}</h1><a href=\"/\">Home</a></main></body></html>",
                p.title
            ))
        })
        .unwrap();
        finalise(&prod_dir, &SITE, &opts(Env::Production, true)).unwrap();

        let sitemap = fs::read_to_string(prod_dir.join("sitemap.xml")).unwrap();
        assert!(sitemap.contains("https://pottery.test/"));
        assert!(sitemap.contains("https://pottery.test/about"));
        let robots = fs::read_to_string(prod_dir.join("robots.txt")).unwrap();
        assert!(robots.contains("Allow: /"));
        let headers = fs::read_to_string(prod_dir.join("_headers")).unwrap();
        assert!(headers.contains("'sha256-"));
        assert!(!headers.contains("X-Robots-Tag"));
        assert!(!headers.contains("__INLINE_SCRIPT_HASHES__"));

        let sw = fs::read_to_string(prod_dir.join("sw.js")).unwrap();
        assert!(sw.contains("pottery-sw-"));
        assert!(sw.contains("abc123def456"));
        assert!(sw.contains("'/about'"));
        assert!(!sw.contains("__BUILD_ID__"));
        assert!(!sw.contains("__PRECACHE_URLS__"));
        assert!(!sw.contains("__SITE_ID__"));

        let app_json = fs::read_to_string(prod_dir.join(".well-known/spodeian-app.json")).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&app_json).unwrap();
        assert_eq!(parsed["id"], "pottery");
        assert_eq!(parsed["url"], "https://pottery.test");

        // Preview keeps noindex, Disallow: /, omits sw.js when pwa = false, and drops draft from prod sitemap.
        let prev_dir = temp_dir("preview");
        fs::write(prev_dir.join("sw.js"), "// stale").unwrap();
        prerender(&prev_dir, &WITH_DRAFT, |p| {
            Ok(default_page_html(&WITH_DRAFT, p))
        })
        .unwrap();
        finalise(&prev_dir, &WITH_DRAFT, &opts(Env::Preview, false)).unwrap();
        assert!(!prev_dir.join("sw.js").exists());
        assert!(
            fs::read_to_string(prev_dir.join("robots.txt"))
                .unwrap()
                .contains("Disallow: /")
        );
        assert!(
            fs::read_to_string(prev_dir.join("_headers"))
                .unwrap()
                .contains("X-Robots-Tag: noindex, nofollow")
        );
        let prev_sitemap = fs::read_to_string(prev_dir.join("sitemap.xml")).unwrap();
        assert!(prev_sitemap.contains("/draft"));

        // Only a build that ships wasm may compile it.
        let allows = |client| {
            let options = FinaliseOptions {
                client,
                ..opts(Env::Preview, false)
            };
            fs::remove_file(prev_dir.join("_headers")).unwrap();
            finalise(&prev_dir, &WITH_DRAFT, &options).unwrap();
            fs::read_to_string(prev_dir.join("_headers"))
                .unwrap()
                .contains("'wasm-unsafe-eval'")
        };
        assert!(!allows(Client::None));
        assert!(allows(Client::Hydrate));
    }

    #[test]
    fn embedded_surface_check_enforces_mount_unless_edge_page_exists() {
        const WITH_SURFACE: SiteManifest = SiteManifest {
            egui: &[EguiSurface {
                name: "chart",
                mount: Mount::Embedded,
                fallback: "Chart",
            }],
            ..SITE
        };
        let dir = temp_dir("surface-unused");
        prerender(&dir, &WITH_SURFACE, |p| {
            Ok(default_page_html(&WITH_SURFACE, p))
        })
        .unwrap();
        let err = finalise(&dir, &WITH_SURFACE, &opts(Env::Production, false)).unwrap_err();
        assert!(err.to_string().contains("content check"), "{err}");

        // Mounted on index.html -> passes.
        let ok_dir = temp_dir("surface-mounted");
        prerender(&ok_dir, &WITH_SURFACE, |p| {
            Ok(format!(
                "<!doctype html><html><body><div data-spodeian-surface=\"chart\">{}</div></body></html>",
                p.title
            ))
        })
        .unwrap();
        let out = finalise(&ok_dir, &WITH_SURFACE, &opts(Env::Production, false)).unwrap();
        assert!(out.unchecked_surfaces.is_empty());

        // Edge page present -> unused embedded surface goes to unchecked_surfaces.
        const WITH_EDGE: SiteManifest = SiteManifest {
            pages: &[
                HOME,
                ABOUT,
                page(
                    "edge",
                    "/edge",
                    "Edge",
                    "Dynamic edge page with embedded surface checked at runtime.",
                )
                .render(Render::Edge {
                    why: Trust::Private,
                }),
            ],
            ..WITH_SURFACE
        };
        let edge_dir = temp_dir("surface-edge");
        prerender(&edge_dir, &WITH_EDGE, |p| {
            Ok(default_page_html(&WITH_EDGE, p))
        })
        .unwrap();
        let out = finalise(&edge_dir, &WITH_EDGE, &opts(Env::Production, false)).unwrap();
        assert_eq!(out.unchecked_surfaces, ["chart"]);

        // Unknown mounted surface -> fails.
        let extra_dir = temp_dir("surface-unknown");
        prerender(&extra_dir, &SITE, |p| {
            Ok(format!(
                "<!doctype html><html><body><div data-spodeian-surface=\"ghost\">{}</div></body></html>",
                p.title
            ))
        })
        .unwrap();
        assert!(finalise(&extra_dir, &SITE, &opts(Env::Production, false)).is_err());
    }

    #[test]
    fn artifact_scan_catches_filler_wasm_links_placeholders_and_static_wasm() {
        const GUARDED: SiteManifest = SiteManifest {
            guard: GuardRules::NONE,
            ..SITE
        };

        // 1. Placeholder + lorem fails in Production, warns in Preview.
        let dir = temp_dir("scan-copy");
        prerender(&dir, &GUARDED, |_| {
            Ok(
                "<!doctype html><html><body><main><p data-spodeian-placeholder=\"wip\">Lorem</p>\
                <p>Please provide your name</p></main></body></html>"
                    .to_string(),
            )
        })
        .unwrap();
        let preview = finalise(&dir, &GUARDED, &opts(Env::Preview, false)).unwrap();
        assert!(preview.findings.iter().all(|f| f.warning));
        assert!(preview.findings.len() >= 3);
        assert!(finalise(&dir, &GUARDED, &opts(Env::Production, false)).is_err());

        // 2. Wasm binary strings are scanned.
        let wasm_dir = temp_dir("scan-wasm");
        prerender(&wasm_dir, &GUARDED, |p| Ok(default_page_html(&GUARDED, p))).unwrap();
        fs::write(wasm_dir.join("app.wasm"), b"\0\x01\x02lorem ipsum\0\x03").unwrap();
        let (out, res) = finalise_with_report(
            &wasm_dir,
            &GUARDED,
            &FinaliseOptions {
                env: Env::Production,
                client: Client::Csr,
                pwa: false,
                build_id: String::new(),
            },
        );
        assert!(res.is_err());
        assert!(
            out.findings
                .iter()
                .any(|f| f.location == "app.wasm" && f.problem.contains("lorem"))
        );
        fs::write(wasm_dir.join("app.wasm"), b"\0app::{{closure}} {% x\0").unwrap();
        let csr = FinaliseOptions {
            client: Client::Csr,
            ..opts(Env::Production, false)
        };
        finalise(&wasm_dir, &GUARDED, &csr).unwrap();

        // 3. Broken internal link fails even in Preview.
        let link_dir = temp_dir("scan-links");
        prerender(&link_dir, &GUARDED, |_| {
            Ok("<!doctype html><html><body><a href=\"/missing\">Bad</a></body></html>".to_string())
        })
        .unwrap();
        let (out, res) = finalise_with_report(&link_dir, &GUARDED, &opts(Env::Preview, false));
        assert!(res.is_err());
        assert!(
            out.findings
                .iter()
                .any(|f| f.problem.contains("broken internal link"))
        );

        // 4. Static Client::None rejects .wasm and /pkg/ references.
        let static_dir = temp_dir("scan-static-wasm");
        prerender(&static_dir, &GUARDED, |_| {
            Ok(
                "<!doctype html><html><body><script src=\"/pkg/app.js\"></script></body></html>"
                    .to_string(),
            )
        })
        .unwrap();
        fs::create_dir_all(static_dir.join("pkg")).unwrap();
        fs::write(static_dir.join("pkg/app.js"), "// clean").unwrap();
        fs::write(static_dir.join("pkg/app.wasm"), b"\0asm").unwrap();
        let (out, res) = finalise_with_report(&static_dir, &GUARDED, &opts(Env::Preview, false));
        assert!(res.is_err());
        assert!(
            out.findings
                .iter()
                .any(|f| f.problem.contains("Leptos wasm"))
        );
        assert!(out.findings.iter().any(|f| f.problem.contains("/pkg/")));
    }

    #[test]
    fn islands_pages_give_the_loader_an_idle_timeout_the_csp_allows() {
        let dir = std::env::temp_dir().join(format!("finalise-idle-{}", std::process::id()));
        let page = "<html><head><title>a</title></head><body></body></html>";
        let site = SiteManifest { pages: &[], ..SITE };
        for client in [Client::Islands, Client::Hydrate] {
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("index.html"), page).unwrap();
            let options = FinaliseOptions {
                env: Env::Preview,
                client,
                pwa: false,
                build_id: "b".into(),
            };
            // Twice: `xtask finalise` can run over a finished folder.
            for _ in 0..2 {
                finalise_with_report(&dir, &site, &options).1.unwrap();
            }
            let html = fs::read_to_string(dir.join("index.html")).unwrap();
            let headers = fs::read_to_string(dir.join("_headers")).unwrap();
            if client == Client::Islands {
                assert_eq!(html.matches(IDLE_TIMEOUT).count(), 1);
                assert!(html.contains(&format!("{IDLE_TIMEOUT}</head>")));
                for hash in inline_script_hashes(&html) {
                    assert!(headers.contains(&hash), "{headers}");
                }
            } else {
                assert_eq!(html, page);
            }
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn does_not_duplicate_wasm_unsafe_eval_in_existing_headers() {
        let dir = temp_dir("headers-wasm-eval");
        prerender(&dir, &SITE, |p| Ok(default_page_html(&SITE, p))).unwrap();
        fs::write(
            dir.join("_headers"),
            "/*\n  Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval' __INLINE_SCRIPT_HASHES__\n",
        )
        .unwrap();
        finalise(
            &dir,
            &SITE,
            &FinaliseOptions {
                env: Env::Production,
                client: Client::Hydrate,
                pwa: false,
                build_id: "abc123".to_string(),
            },
        )
        .unwrap();
        let headers = fs::read_to_string(dir.join("_headers")).unwrap();
        assert_eq!(
            headers.matches("'wasm-unsafe-eval'").count(),
            1,
            "{headers}"
        );
    }

    #[test]
    fn parallel_finalise_produces_deterministic_findings_across_assets() {
        let dir = temp_dir("parallel-scan");
        const PAGES: &[PageDef] = &[
            HOME,
            page(
                "a",
                "/a",
                "A",
                "First extra page with enough characters to validate cleanly.",
            ),
            page(
                "b",
                "/b",
                "B",
                "Second extra page with enough characters to validate cleanly.",
            ),
            page(
                "c",
                "/c",
                "C",
                "Third extra page with enough characters to validate cleanly.",
            ),
            page(
                "d",
                "/d",
                "D",
                "Fourth extra page with enough characters to validate cleanly.",
            ),
        ];
        let site = SiteManifest {
            pages: PAGES,
            guard: GuardRules {
                forbidden: &["forbidden"],
                ..GuardRules::NONE
            },
            ..SITE
        };
        prerender(&dir, &site, |p| {
            Ok(format!(
                "<!doctype html><html><body><h1>{}</h1>{}</body></html>",
                p.title,
                if p.id == "c" { "forbidden" } else { "clean" }
            ))
        })
        .unwrap();
        fs::write(dir.join("a.js"), "// clean").unwrap();
        fs::write(dir.join("b.json"), "{\"k\":\"clean\"}").unwrap();
        fs::write(dir.join("c.js"), "const x = '__BUILD_ID__';").unwrap();
        fs::write(dir.join("d.wasm"), b"\0forbidden\0").unwrap();

        let (out, res) = finalise_with_report(&dir, &site, &opts(Env::Production, false));
        assert!(res.is_err());
        let locs: Vec<&str> = out.findings.iter().map(|f| f.location.as_str()).collect();
        assert!(locs.contains(&"c.html"), "{locs:?}");
        assert!(locs.contains(&"c.js"), "{locs:?}");
        assert!(locs.contains(&"d.wasm"), "{locs:?}");
    }
}
