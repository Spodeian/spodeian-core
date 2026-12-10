//! Checks before a site goes live (§12.2): moved pages, Worker secrets, the domain and email
//! deliverability.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build**

use std::fmt::Write as _;
use std::path::Path;

use super::deploy::{node_tool, read};
use super::pipeline::{Error, Shape};
use crate::manifest::{Effect, PageDef, SiteManifest};

/// Cloudflare Email Routing signs with this selector.
const DKIM_SELECTOR: &str = "cf2024-1";

/// `_redirects`: a permanent redirect from every alias to its page.
pub(crate) fn redirects(pages: &[PageDef]) -> String {
    let mut out = String::new();
    for page in pages {
        for alias in page.aliases {
            let _ = writeln!(out, "{alias} {} 301", page.path);
        }
    }
    out
}

/// The paths of a sitemap's `<loc>` entries.
fn sitemap_paths(xml: &str) -> Vec<String> {
    xml.split("<loc>")
        .skip(1)
        .filter_map(|rest| rest.split("</loc>").next())
        .filter_map(|url| {
            let after = url.trim().split_once("://")?.1;
            Some(after.find('/').map_or("/", |i| &after[i..]).to_string())
        })
        .collect()
}

/// Live URLs that this build would break: neither a page nor an alias.
fn lost_paths(live_sitemap: &str, site: &SiteManifest) -> Vec<String> {
    sitemap_paths(live_sitemap)
        .into_iter()
        .filter(|old| {
            !site
                .pages
                .iter()
                .any(|p| (p.path == old && !p.draft) || p.aliases.contains(&old.as_str()))
        })
        .collect()
}

/// Compares with the sitemap that is live now, which is what visitors and search engines hold.
pub(crate) fn no_lost_pages(root: &Path, site: &SiteManifest) -> Result<(), Error> {
    let url = format!("{}/sitemap.xml", site.base_url.trim_end_matches('/'));
    std::fs::create_dir_all(root.join("target"))?;
    let body = root.join("target/live-sitemap.xml");
    let status = read(
        root,
        "curl",
        &[
            "-sS",
            "--max-time",
            "20",
            "-o",
            &body.to_string_lossy(),
            "-w",
            "%{http_code}",
            &url,
        ],
    );
    match status.as_deref().map(str::trim) {
        Ok("200") => {
            let lost = lost_paths(&std::fs::read_to_string(body)?, site);
            if lost.is_empty() {
                Ok(())
            } else {
                Err(Error(format!(
                    "these live URLs would break; add each to a page's aliases: {}",
                    lost.join(", ")
                )))
            }
        }
        Ok("404") => {
            println!("note: {url} is not there yet, nothing to compare");
            Ok(())
        }
        // Failing closed: an unreachable site hides which URLs exist.
        Ok(other) => Err(Error(format!("{url} answered {other}"))),
        // curl's "could not resolve host": the domain has never been set up.
        Err(why) if why.to_string().contains("(6)") => {
            println!("note: {url} does not resolve yet, nothing to compare");
            Ok(())
        }
        Err(why) => Err(Error(why.to_string())),
    }
}

/// The names in `wrangler secret list`'s JSON.
fn secret_names(json: &str) -> Vec<String> {
    json.find('[')
        .and_then(|i| serde_json::from_str::<serde_json::Value>(&json[i..]).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| s["name"].as_str().map(str::to_string))
        .collect()
}

fn missing<'a>(expected: &'a [String], present: &[String]) -> Vec<&'a str> {
    expected
        .iter()
        .filter(|name| !present.contains(name))
        .map(String::as_str)
        .collect()
}

/// Fails unless every secret in `[workspace.metadata.spodeian] secrets` is set on the Worker.
/// Values are never read.
pub(crate) fn secrets(root: &Path, expected: &[String], environment: &str) -> Result<(), Error> {
    if expected.is_empty() {
        return Ok(());
    }
    let json = read(
        root,
        node_tool(root, "wrangler"),
        &["secret", "list", "--format", "json", "--env", environment],
    )?;
    let missing = missing(expected, &secret_names(&json));
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Error(format!(
            "set these with `wrangler secret put`: {}",
            missing.join(", ")
        )))
    }
}

/// The host of `https://host/...`.
fn host(url: &str) -> &str {
    let after = url.split_once("://").map_or(url, |(_, rest)| rest);
    after.split('/').next().unwrap_or(after)
}

/// What `wrangler.toml` says about domains: production serves the site's host on a custom
/// domain, and preview stays on `workers.dev`.
fn route_problems(
    config: &str,
    host: &str,
    production: &str,
    preview: &str,
) -> Result<Vec<String>, Error> {
    let config: toml::Value =
        toml::from_str(config).map_err(|e| Error(format!("wrangler.toml: {e}")))?;
    let table = |environment: &str| {
        if environment.is_empty() {
            Some(&config)
        } else {
            config.get("env").and_then(|e| e.get(environment))
        }
    };
    let routes = |environment: &str| -> Vec<&toml::Value> {
        let t = table(environment);
        let many = t
            .and_then(|t| t.get("routes"))
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten();
        many.chain(t.and_then(|t| t.get("route"))).collect()
    };
    let mut problems = Vec::new();
    let custom = routes(production).iter().any(|r| {
        r.get("pattern").and_then(toml::Value::as_str) == Some(host)
            && r.get("custom_domain").and_then(toml::Value::as_bool) == Some(true)
    });
    if !custom {
        problems.push(format!(
            "wrangler.toml: production needs a custom_domain route for {host}"
        ));
    }
    if !routes(preview).is_empty() {
        problems.push("wrangler.toml: preview must stay on workers.dev, without routes".into());
    }
    Ok(problems)
}

/// What the live responses of the apex and `www` show.
fn http_problems(apex: &str, www: &str, host: &str) -> Vec<String> {
    let header = |response: &str, name: &str| {
        response.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    };
    let mut problems = Vec::new();
    if header(apex, "strict-transport-security").is_none() {
        problems.push(format!("{host} sends no Strict-Transport-Security header"));
    }
    let status = www.split_whitespace().nth(1).unwrap_or_default();
    let target = header(www, "location").unwrap_or_default();
    let to_apex = target.starts_with("https://") && self::host(&target) == host;
    if !matches!(status, "301" | "308") || !to_apex {
        problems.push(format!(
            "www.{host} does not permanently redirect to {host}"
        ));
    }
    problems
}

/// The TXT strings in a DNS-over-HTTPS JSON answer.
fn txt_records(json: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v["Answer"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|a| a["type"] == 16)
        // Long records arrive as several quoted strings.
        .filter_map(|a| Some(a["data"].as_str()?.replace("\" \"", "").replace('"', "")))
        .collect()
}

fn mail_problems(domain: &str, spf: &[String], dkim: &[String], dmarc: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    if spf.iter().filter(|r| r.starts_with("v=spf1")).count() != 1 {
        problems.push(format!("{domain} needs exactly one SPF record"));
    }
    // `p=` with nothing after it is a revoked key.
    if !dkim.iter().any(|r| {
        r.split(';')
            .any(|tag| tag.trim().strip_prefix("p=").is_some_and(|k| !k.is_empty()))
    }) {
        problems.push(format!("{domain} has no DKIM key"));
    }
    if !dmarc.iter().any(|r| r.starts_with("v=DMARC1")) {
        problems.push(format!("_dmarc.{domain} has no DMARC record"));
    }
    problems
}

fn lookup(root: &Path, name: &str) -> Result<Vec<String>, Error> {
    let url = format!("https://cloudflare-dns.com/dns-query?name={name}&type=TXT");
    let json = read(
        root,
        "curl",
        &[
            "-sS",
            "--max-time",
            "20",
            "-H",
            "accept: application/dns-json",
            &url,
        ],
    )?;
    Ok(txt_records(&json))
}

/// SPF, DKIM and DMARC of the sending domain, if any route sends email.
pub(crate) fn mail(root: &Path, shape: &Shape, site: &SiteManifest) -> Result<Vec<String>, Error> {
    if !site.api.iter().any(|r| r.effects.contains(&Effect::Email)) {
        return Ok(Vec::new());
    }
    let domain = shape
        .mail_domain
        .as_deref()
        .unwrap_or_else(|| host(site.base_url));
    let selector = shape.dkim_selector.as_deref().unwrap_or(DKIM_SELECTOR);
    Ok(mail_problems(
        domain,
        &lookup(root, domain)?,
        &lookup(root, &format!("{selector}._domainkey.{domain}"))?,
        &lookup(root, &format!("_dmarc.{domain}"))?,
    ))
}

/// `doctor --env production`: routes, HSTS, the `www` redirect and email records.
pub(crate) fn domain(
    root: &Path,
    shape: &Shape,
    site: &SiteManifest,
    production: &str,
    preview: &str,
) -> Result<Vec<String>, Error> {
    let host = host(site.base_url);
    let config = std::fs::read_to_string(root.join("wrangler.toml"))?;
    let mut problems = route_problems(&config, host, production, preview)?;
    // A site that does not answer yet is itself the problem to report.
    let head =
        |url: String| read(root, "curl", &["-sSI", "--max-time", "20", &url]).unwrap_or_default();
    problems.extend(http_problems(
        &head(format!("https://{host}/")),
        &head(format!("https://www.{host}/")),
        host,
    ));
    problems.extend(mail(root, shape, site)?);
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::page;

    const SITE: SiteManifest = SiteManifest {
        pages: &[
            page("home", "/", "Home", "x"),
            page("classes", "/classes", "Classes", "x").aliases(&["/lessons"]),
        ],
        ..SiteManifest::DEFAULTS
    };

    #[test]
    fn aliases_become_301s() {
        assert_eq!(redirects(SITE.pages), "/lessons /classes 301\n");
    }

    #[test]
    fn a_removed_url_without_an_alias_is_found() {
        let xml = "<urlset><url><loc>https://a.test/</loc></url><url><loc>https://a.test/lessons\
                   </loc></url><url><loc>https://a.test/gone</loc></url></urlset>";
        assert_eq!(lost_paths(xml, &SITE), ["/gone"]);
    }

    #[test]
    fn a_missing_secret_is_named() {
        let present = secret_names(" ⛅️ wrangler\n[{\"name\":\"A\",\"type\":\"secret_text\"}]");
        assert_eq!(missing(&["A".into(), "B".into()], &present), ["B"]);
    }

    #[test]
    fn domain_routes() {
        let good = "[[routes]]\npattern = \"a.test\"\ncustom_domain = true\n[env.preview]\n";
        assert!(
            route_problems(good, "a.test", "", "preview")
                .unwrap()
                .is_empty()
        );
        let bad = "[env.preview]\nroute = \"b.test/*\"\n";
        assert_eq!(
            route_problems(bad, "a.test", "", "preview").unwrap().len(),
            2
        );
    }

    #[test]
    fn domain_responses() {
        let apex = "HTTP/2 200\r\nStrict-Transport-Security: max-age=63072000\r\n";
        let www = "HTTP/2 301\r\nlocation: https://a.test/\r\n";
        assert!(http_problems(apex, www, "a.test").is_empty());
        let elsewhere = "HTTP/2 302\r\nlocation: https://a.test.evil.test/\r\n";
        assert_eq!(
            http_problems("HTTP/2 200\r\n", elsewhere, "a.test").len(),
            2
        );
    }

    #[test]
    fn email_records() {
        let answer = r#"{"Answer":[{"type":16,"data":"\"v=DKIM1; k=rsa; p=AB\" \"CD\""}]}"#;
        let dkim = txt_records(answer);
        assert_eq!(dkim, ["v=DKIM1; k=rsa; p=ABCD"]);
        let spf = ["v=spf1 include:_spf.mx.cloudflare.net ~all".to_string()];
        let dmarc = ["v=DMARC1; p=none".to_string()];
        assert!(mail_problems("a.test", &spf, &dkim, &dmarc).is_empty());
        let revoked = ["v=DKIM1; p=".to_string()];
        assert_eq!(mail_problems("a.test", &[], &revoked, &[]).len(), 3);
    }
}
