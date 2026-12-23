//! Static-site post-processing helpers for Content Security Policy inline-script hashing
//! and deterministic build-ID service-worker (`sw.js`) precache population.

use crate::WebUtilsError;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Placeholder replaced in `_headers` with `'sha256-...'` hashes of inline `<script>` tags.
pub const CSP_PLACEHOLDER: &str = "__INLINE_SCRIPT_HASHES__";

/// HTML attribute marking unresolved draft placeholder sections caught during static site builds.
pub const PLACEHOLDER_ATTR: &str = "data-spodeian-placeholder";

/// Recorded occurrence of an unresolved `data-spodeian-placeholder` section inside a rendered page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceholderMatch {
    /// Path to the HTML file containing the placeholder.
    pub file: PathBuf,
    /// Human-readable label from the `data-spodeian-placeholder` attribute value.
    pub label: String,
}

/// Extracts all `data-spodeian-placeholder="..."` attribute values from `html`.
pub fn find_placeholders(html: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find(PLACEHOLDER_ATTR) {
        let after_attr = &rest[pos + PLACEHOLDER_ATTR.len()..];
        let trimmed = after_attr.trim_start();
        let Some(after_eq) = trimmed.strip_prefix('=') else {
            rest = after_attr;
            continue;
        };
        let after_eq = after_eq.trim_start();
        let quote = match after_eq.as_bytes().first().copied() {
            Some(b'"') => '"',
            Some(b'\'') => '\'',
            _ => {
                found.push("Unresolved placeholder".to_string());
                rest = after_eq;
                continue;
            }
        };
        let inner = &after_eq[1..];
        let Some(end) = inner.find(quote) else {
            break;
        };
        let label = inner[..end].trim();
        found.push(if label.is_empty() {
            "Unresolved placeholder".to_string()
        } else {
            label.to_string()
        });
        rest = &inner[end + 1..];
    }
    found
}

/// Scans rendered `pages` for [`PLACEHOLDER_ATTR`]. Returns `Ok(matches)` in preview/dev mode
/// (`strict == false`), or `Err` listing every match in production (`strict == true`).
pub fn check_placeholders(
    pages: &[PathBuf],
    strict: bool,
) -> Result<Vec<PlaceholderMatch>, WebUtilsError> {
    let mut matches = Vec::new();
    for page in pages {
        let html = std::fs::read_to_string(page).map_err(|e| {
            WebUtilsError::Failed(format!("failed to read {}: {e}", page.display()))
        })?;
        for label in find_placeholders(&html) {
            matches.push(PlaceholderMatch {
                file: page.clone(),
                label,
            });
        }
    }
    if strict && !matches.is_empty() {
        let details = matches
            .iter()
            .map(|m| format!("{}: {}", m.file.display(), m.label))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(WebUtilsError::Failed(format!(
            "unresolved draft placeholders in production build: {details}"
        )));
    }
    Ok(matches)
}

/// Extracts Base64-encoded SHA-256 digests of every non-empty inline `<script>` body in `html`
/// (skipping external scripts that carry a `src=` attribute).
pub fn inline_script_hashes(html: &str) -> Vec<String> {
    let mut hashes = Vec::new();
    let mut rest = html;
    while let Some(open) = rest.find("<script") {
        let after_open = &rest[open..];
        let Some(tag_end) = after_open.find('>') else {
            break;
        };
        let tag = &after_open[..tag_end];
        let body_and_rest = &after_open[tag_end + 1..];
        let Some(close) = body_and_rest.find("</script>") else {
            break;
        };
        let body = &body_and_rest[..close];
        if !tag.contains(" src=") && !tag.contains("application/ld+json") && !body.is_empty() {
            let digest = Sha256::digest(body.as_bytes());
            hashes.push(base64::engine::general_purpose::STANDARD.encode(digest));
        }
        rest = &body_and_rest[close + "</script>".len()..];
    }
    hashes
}

/// Maps a static output file under `site_root` to its normalized URL path for service-worker
/// precaching, or `None` if the file should not be precached (`sw.js`, `_headers`, `.ts`, `.txt`).
pub fn precache_url(site_root: &Path, file: &Path) -> Option<String> {
    let relative = file.strip_prefix(site_root).ok()?;
    let path = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");

    if path == "sw.js" || path == "_headers" || path.ends_with(".ts") || path.ends_with(".txt") {
        return None;
    }

    Some(match path.as_str() {
        "index.html" => "/".to_string(),
        "404.html" => "/404.html".to_string(),
        other => match other.strip_suffix(".html") {
            // A folder's index is served at the folder, with its slash: a page cached
            // without it is never found again offline.
            Some(page) => match page.strip_suffix("/index") {
                Some(dir) => format!("/{dir}/"),
                None => format!("/{page}"),
            },
            None => format!("/{other}"),
        },
    })
}

fn site_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(site_files(&path));
        } else {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// Computes a deterministic 12-character SHA-256 content hash over all precacheable assets under
/// `site_root` (excluding any URLs starting with `exclude_prefixes`, such as lazy `studio_egui`
/// or `sandbox_worker` WASM bundles) and rewrites `'__BUILD_ID__'` and `/*__PRECACHE_URLS__*/ []`.
pub fn populate_service_worker_with_exclusions(
    site_root: &Path,
    exclude_prefixes: &[&str],
) -> std::io::Result<Option<String>> {
    let worker = site_root.join("sw.js");
    if !worker.exists() {
        return Ok(None);
    }

    let sw_text = std::fs::read_to_string(&worker)?;
    let needs_build_id = sw_text.contains("'__BUILD_ID__'");

    let mut urls = Vec::new();
    let mut digest = needs_build_id.then(Sha256::new);
    for file in site_files(site_root) {
        let Some(url) = precache_url(site_root, &file) else {
            continue;
        };
        if exclude_prefixes.iter().any(|p| url.starts_with(p)) {
            continue;
        }
        if let Some(hasher) = digest.as_mut() {
            hasher.update(url.as_bytes());
            hasher.update(std::fs::read(&file)?);
        }
        urls.push(url);
    }

    let build_id = digest.map(|hasher| {
        let final_digest = hasher.finalize();
        let mut full_hex = String::with_capacity(64);
        for byte in final_digest {
            let _ = write!(&mut full_hex, "{byte:02x}");
        }
        full_hex[..12].to_string()
    });

    let list = urls
        .iter()
        .map(|u| format!("'{u}'"))
        .collect::<Vec<_>>()
        .join(", ");

    let mut text = sw_text.replace("/*__PRECACHE_URLS__*/ []", &format!("[{list}]"));
    if let Some(id) = &build_id {
        text = text.replace("'__BUILD_ID__'", &format!("'{id}'"));
    }
    std::fs::write(&worker, text)?;

    Ok(build_id)
}

/// Computes a deterministic 12-character SHA-256 content hash over all precacheable assets under
/// `site_root` and rewrites `'__BUILD_ID__'` and `/*__PRECACHE_URLS__*/ []` inside `sw.js`.
pub fn populate_service_worker(site_root: &Path) -> std::io::Result<Option<String>> {
    populate_service_worker_with_exclusions(site_root, &[])
}

/// Returns every `.html` file under `dir`, sorted deterministically.
pub fn html_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(html_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "html") {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// Removes the per-render nonce added by SSR frameworks (`leptos_axum`) from `html` and normalizes
/// any nonce-based `crossorigin` attributes on modulepreload links to `"anonymous"`.
pub fn remove_nonce(html: &str) -> String {
    const MARKER: &str = " nonce=\"";
    let Some(start) = html.find(MARKER) else {
        return html.to_string();
    };
    let value_start = start + MARKER.len();
    let Some(len) = html[value_start..].find('"') else {
        return html.to_string();
    };
    let nonce = &html[value_start..value_start + len];
    html.replace(&format!(" nonce=\"{nonce}\""), "").replace(
        &format!(" crossorigin=\"{nonce}\""),
        " crossorigin=\"anonymous\"",
    )
}

/// Rewrites `page` in-place with [`remove_nonce`] so static pre-rendered builds are deterministic
/// and pair cleanly with hash-based Content Security Policy headers.
pub fn strip_nonce(page: &Path) -> std::io::Result<()> {
    let html = std::fs::read_to_string(page)?;
    std::fs::write(page, remove_nonce(&html))
}

/// Finalizes a static SSG build directory with optional lazy-asset `exclude_prefixes` skipped
/// from `sw.js` eager precaching.
pub fn finalise_static_site_with_exclusions(
    site_root: &Path,
    pages: &[PathBuf],
    exclude_prefixes: &[&str],
) -> std::io::Result<Option<String>> {
    let mut hashes = BTreeSet::new();
    for page in pages {
        let html = std::fs::read_to_string(page)?;
        hashes.extend(inline_script_hashes(&html));
    }

    let headers = site_root.join("_headers");
    if headers.exists() {
        let text = std::fs::read_to_string(&headers)?;
        let sources: Vec<String> = hashes.iter().map(|h| format!("'sha256-{h}'")).collect();
        let replacement = sources.join(" ");
        let mut updated = String::with_capacity(text.len());
        let mut changed = false;
        for line in text.split_inclusive('\n') {
            if !line.trim_start().starts_with('#') && line.contains(CSP_PLACEHOLDER) {
                updated.push_str(&line.replace(CSP_PLACEHOLDER, &replacement));
                changed = true;
            } else {
                updated.push_str(line);
            }
        }
        if changed {
            std::fs::write(&headers, updated)?;
        }
    }

    populate_service_worker_with_exclusions(site_root, exclude_prefixes)
}

/// Finalizes a static SSG build directory: rewrites [`CSP_PLACEHOLDER`] in `_headers` using
/// [`inline_script_hashes`] across `pages`, and populates `sw.js` via [`populate_service_worker`].
pub fn finalise_static_site(
    site_root: &Path,
    pages: &[PathBuf],
) -> std::io::Result<Option<String>> {
    finalise_static_site_with_exclusions(site_root, pages, &[])
}

/// Generates a deterministic XML sitemap (`sitemap.xml`) from `(path, priority)` route tuples.
pub fn generate_sitemap_xml(base_url: &str, routes: &[(&str, &str)]) -> String {
    let base = base_url.trim_end_matches('/');
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for &(path, priority) in routes {
        let normalized_path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        let _ = writeln!(
            xml,
            "  <url><loc>{base}{normalized_path}</loc><priority>{priority}</priority></url>"
        );
    }
    xml.push_str("</urlset>\n");
    xml
}

/// Generates a `robots.txt` directive advertising `base_url/sitemap.xml`.
pub fn generate_robots_txt(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    format!("User-agent: *\nAllow: /\nSitemap: {base}/sitemap.xml\n")
}

/// Generates `robots.txt`, disallowing all crawling when `noindex` is `true`.
pub fn generate_robots_txt_with_noindex(base_url: &str, noindex: bool) -> String {
    if noindex {
        "User-agent: *\nDisallow: /\n".to_string()
    } else {
        generate_robots_txt(base_url)
    }
}

/// Idempotently inserts `X-Robots-Tag: noindex, nofollow` under the top-level `/*` `_headers` rule.
pub fn apply_noindex_header(headers: &str) -> String {
    if headers.contains("X-Robots-Tag:") {
        return headers.to_string();
    }
    let newline = if headers.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = String::with_capacity(headers.len() + 36);
    let mut inserted = false;
    for segment in headers.split_inclusive('\n') {
        out.push_str(segment);
        if !inserted && segment.trim() == "/*" {
            out.push_str("  X-Robots-Tag: noindex, nofollow");
            out.push_str(newline);
            inserted = true;
        }
    }
    if !inserted {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(newline);
        }
        out.push_str("/*");
        out.push_str(newline);
        out.push_str("  X-Robots-Tag: noindex, nofollow");
        out.push_str(newline);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_every_nonce_and_fixes_crossorigin() {
        let html = r#"<link rel="modulepreload" href="/pkg/a.js" crossorigin="AbC123"><script type="module" nonce="AbC123">x()</script><script nonce="AbC123">y()</script>"#;
        assert_eq!(
            remove_nonce(html),
            r#"<link rel="modulepreload" href="/pkg/a.js" crossorigin="anonymous"><script type="module">x()</script><script>y()</script>"#
        );
    }

    #[test]
    fn leaves_pages_without_a_nonce_unchanged() {
        let html = "<html><body>plain</body></html>";
        assert_eq!(remove_nonce(html), html);
    }

    #[test]
    fn hashes_only_inline_scripts() {
        let html = r#"<script src="/pwa.js" defer></script><script>alert(1)</script><script type="module">x()</script>"#;
        let hashes = inline_script_hashes(html);
        assert_eq!(hashes.len(), 2);
        assert_eq!(hashes[0], "bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI=");
    }

    #[test]
    fn precache_urls_match_how_static_hosts_serve_files() {
        let root = Path::new("site");
        let url = |p: &str| precache_url(root, &root.join(p));
        assert_eq!(url("index.html").as_deref(), Some("/"));
        assert_eq!(url("about.html").as_deref(), Some("/about"));
        assert_eq!(url("app/index.html").as_deref(), Some("/app/"));
        assert_eq!(url("404.html").as_deref(), Some("/404.html"));
        assert_eq!(
            url("pkg/web.abc.wasm").as_deref(),
            Some("/pkg/web.abc.wasm")
        );
        assert_eq!(url("sw.js"), None);
        assert_eq!(url("_headers"), None);
        assert_eq!(url("pkg/web.d.abc.ts"), None);
        assert_eq!(url("fonts/OFL.txt"), None);
    }

    #[test]
    fn populate_service_worker_excludes_lazy_wasm_bundles() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(dir.path().join("index.html"), "<html></html>").unwrap();
        std::fs::write(pkg.join("web.wasm"), b"small").unwrap();
        std::fs::write(pkg.join("studio_egui.wasm"), b"lazy-studio").unwrap();
        std::fs::write(pkg.join("sandbox_worker.wasm"), b"lazy-worker").unwrap();
        std::fs::write(
            dir.path().join("sw.js"),
            "const BUILD = '__BUILD_ID__'; const PRECACHE = /*__PRECACHE_URLS__*/ [];",
        )
        .unwrap();

        let id = populate_service_worker_with_exclusions(
            dir.path(),
            &["/pkg/studio_egui", "/pkg/sandbox_worker"],
        )
        .unwrap()
        .unwrap();
        assert_eq!(id.len(), 12);

        let sw = std::fs::read_to_string(dir.path().join("sw.js")).unwrap();
        assert!(sw.contains("'/pkg/web.wasm'"));
        assert!(!sw.contains("studio_egui"));
        assert!(!sw.contains("sandbox_worker"));
    }

    #[test]
    fn populate_service_worker_skips_hashing_when_build_id_already_set() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("web.wasm"), b"small").unwrap();
        std::fs::write(
            dir.path().join("sw.js"),
            "const BUILD = 'deadbeef1234'; const PRECACHE = /*__PRECACHE_URLS__*/ [];",
        )
        .unwrap();

        let id = populate_service_worker(dir.path()).unwrap();
        assert_eq!(id, None);

        let sw = std::fs::read_to_string(dir.path().join("sw.js")).unwrap();
        assert!(sw.contains("const BUILD = 'deadbeef1234';"));
        assert!(sw.contains("'/pkg/web.wasm'"));
    }

    #[test]
    fn generates_sitemap_and_robots_txt() {
        let xml = generate_sitemap_xml(
            "https://edge.spodeian.trade/",
            &[("/", "1.0"), ("/analytics", "0.8"), ("about", "0.8")],
        );
        assert!(xml.contains("<loc>https://edge.spodeian.trade/</loc><priority>1.0</priority>"));
        assert!(
            xml.contains(
                "<loc>https://edge.spodeian.trade/analytics</loc><priority>0.8</priority>"
            )
        );
        assert!(
            xml.contains("<loc>https://edge.spodeian.trade/about</loc><priority>0.8</priority>")
        );

        let robots = generate_robots_txt("https://edge.spodeian.trade/");
        assert_eq!(
            robots,
            "User-agent: *\nAllow: /\nSitemap: https://edge.spodeian.trade/sitemap.xml\n"
        );
    }

    #[test]
    fn hashes_ignore_json_ld_blocks() {
        let html = r#"<script type="application/ld+json">{"@type":"WebSite"}</script><script>alert(1)</script>"#;
        let hashes = inline_script_hashes(html);
        assert_eq!(hashes, vec!["bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI="]);
    }

    #[test]
    fn finalise_preserves_csp_placeholder_in_comments() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("index.html");
        std::fs::write(&page, "<html><script>alert(1)</script></html>").unwrap();
        std::fs::write(
            dir.path().join("_headers"),
            "# comment mentioning __INLINE_SCRIPT_HASHES__\n/*\n  Content-Security-Policy: script-src 'self' __INLINE_SCRIPT_HASHES__\n",
        )
        .unwrap();

        finalise_static_site_with_exclusions(dir.path(), &[page], &[]).unwrap();

        let headers = std::fs::read_to_string(dir.path().join("_headers")).unwrap();
        assert!(headers.starts_with("# comment mentioning __INLINE_SCRIPT_HASHES__"));
        assert!(headers.contains("'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='"));
    }

    #[test]
    fn noindex_helpers_block_crawlers_and_insert_header_idempotently() {
        let blocked = generate_robots_txt_with_noindex("https://dev.spodeian.trade", true);
        assert_eq!(blocked, "User-agent: *\nDisallow: /\n");
        let allowed = generate_robots_txt_with_noindex("https://prod.spodeian.trade", false);
        assert!(allowed.contains("Allow: /"));

        let headers = "/*\n  X-Frame-Options: SAMEORIGIN\n";
        let updated = apply_noindex_header(headers);
        assert!(updated.contains("/*\n  X-Robots-Tag: noindex, nofollow\n  X-Frame-Options:"));
        assert_eq!(apply_noindex_header(&updated), updated);
    }

    #[test]
    fn placeholder_check_warns_in_dev_and_fails_in_production() {
        let dir = tempfile::tempdir().unwrap();
        let missing = check_placeholders(&[dir.path().join("gone.html")], false);
        assert!(missing.unwrap_err().to_string().contains("gone.html"));
        let page = dir.path().join("index.html");
        std::fs::write(
            &page,
            r#"<section data-spodeian-placeholder="Client testimonials pending"><p>TBD</p></section>"#,
        )
        .unwrap();

        let dev_matches = check_placeholders(std::slice::from_ref(&page), false).unwrap();
        assert_eq!(dev_matches.len(), 1);
        assert_eq!(dev_matches[0].label, "Client testimonials pending");

        let prod_err = check_placeholders(&[page], true).unwrap_err();
        assert!(prod_err.to_string().contains("Client testimonials pending"));

        let clean = dir.path().join("clean.html");
        std::fs::write(&clean, "<section><p>Ready</p></section>").unwrap();
        assert!(check_placeholders(&[clean], true).unwrap().is_empty());
    }
}
