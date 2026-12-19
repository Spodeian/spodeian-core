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

/// Cloudflare's two mail products: Email Sending signs for `cf-bounce` and keeps its SPF on
/// that subdomain; Email Routing signs with `cf2024-1` and uses the domain's own SPF.
const SENDING_SELECTOR: &str = "cf-bounce";
const ROUTING_SELECTOR: &str = "cf2024-1";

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

/// A sitemap's `<loc>` entries.
fn locs(xml: &str) -> impl Iterator<Item = &str> {
    xml.split("<loc>")
        .skip(1)
        .filter_map(|rest| rest.split("</loc>").next())
        .map(str::trim)
}

fn sitemap_paths(xml: &str) -> Vec<String> {
    locs(xml)
        .filter_map(|url| {
            let after = url.split_once("://")?.1;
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

/// A page's body, or `None` for a `404`. Anything else fails: an unreachable site hides which
/// URLs exist.
fn fetch(root: &Path, url: &str) -> Result<Option<String>, Error> {
    std::fs::create_dir_all(root.join("target"))?;
    let body = root.join("target/live-sitemap.xml");
    let status = read(
        root,
        "curl",
        &[
            "-sSL",
            "--max-time",
            "20",
            "-o",
            &body.to_string_lossy(),
            "-w",
            "%{http_code}",
            url,
        ],
    )?;
    match status.trim() {
        "200" => Ok(Some(std::fs::read_to_string(body)?)),
        "404" => Ok(None),
        other => Err(Error(format!("{url} answered {other}"))),
    }
}

/// DNS says the name does not exist, as opposed to a resolver that could not be asked.
fn nxdomain(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json).is_ok_and(|v| v["Status"] == 3)
}

/// Compares with the sitemap that is live now, which is what visitors and search engines hold.
pub(crate) fn no_lost_pages(root: &Path, site: &SiteManifest) -> Result<(), Error> {
    let url = format!("{}/sitemap.xml", site.base_url.trim_end_matches('/'));
    let mut xml = match fetch(root, &url) {
        Ok(Some(xml)) => xml,
        Ok(None) => {
            println!("note: {url} is not there yet, nothing to compare");
            return Ok(());
        }
        // curl's "could not resolve host" also covers a broken resolver, so ask again.
        Err(why) if why.to_string().contains("(6)") => {
            if nxdomain(&dns(root, host(site.base_url), "A")?) {
                println!("note: {url} does not resolve yet, nothing to compare");
                return Ok(());
            }
            return Err(why);
        }
        Err(why) => return Err(why),
    };
    if xml.contains("<sitemapindex") {
        let mut pages = String::new();
        for child in locs(&xml) {
            // The https:// requirement also keeps a hostile entry from reading as a curl option.
            if !child.starts_with("https://") {
                return Err(Error(format!(
                    "{url} lists a sitemap that is not https: {child}"
                )));
            }
            pages += &fetch(root, child)?
                .ok_or_else(|| Error(format!("{url} lists a missing sitemap: {child}")))?;
        }
        xml = pages;
    }
    let lost = lost_paths(&xml, site);
    if lost.is_empty() {
        Ok(())
    } else {
        Err(Error(format!(
            "these live URLs would break; add each to a page's aliases: {}",
            lost.join(", ")
        )))
    }
}

/// The names in `wrangler secret list`'s JSON.
fn secret_names(output: &str) -> Result<Vec<String>, Error> {
    let list: Vec<serde_json::Value> = output
        .find('[')
        .and_then(|i| serde_json::from_str(&output[i..]).ok())
        .ok_or_else(|| Error(format!("could not read `wrangler secret list`: {output}")))?;
    Ok(list
        .iter()
        .filter_map(|s| s["name"].as_str().map(str::to_string))
        .collect())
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
    let missing = missing(expected, &secret_names(&json)?);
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

pub(crate) const PREVIEW_ROUTES: &str =
    "wrangler.toml: preview must stay on workers.dev; give its environment `routes = []`";

/// The routes an environment ends up with: `route` and `routes` are inherited from the top
/// level unless the environment sets either.
pub(crate) fn routes<'a>(config: &'a toml::Value, environment: &str) -> Vec<&'a toml::Value> {
    let own = config
        .get("env")
        .and_then(|e| e.get(environment))
        .filter(|t| t.get("routes").is_some() || t.get("route").is_some());
    let table = own.unwrap_or(config);
    let many = table
        .get("routes")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten();
    many.chain(table.get("route")).collect()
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
    let mut problems = Vec::new();
    let custom = routes(&config, production).iter().any(|r| {
        r.get("pattern").and_then(toml::Value::as_str) == Some(host)
            && r.get("custom_domain").and_then(toml::Value::as_bool) == Some(true)
    });
    if !custom {
        problems.push(format!(
            "wrangler.toml: production needs a custom_domain route for {host}"
        ));
    }
    if !routes(&config, preview).is_empty() {
        problems.push(PREVIEW_ROUTES.into());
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
    let hsts = header(apex, "strict-transport-security").unwrap_or_default();
    let max_age = hsts.split(';').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("max-age")
            .then(|| value.trim().parse::<u64>().ok())?
    });
    if max_age.unwrap_or(0) == 0 {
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
    let records: Vec<&String> = spf.iter().filter(|r| r.starts_with("v=spf1")).collect();
    // `v=spf1 -all` says that nobody may send.
    let authorises = |record: &str| {
        record.split_whitespace().skip(1).any(|term| {
            let term = term.trim_start_matches('+');
            ["include:", "ip4:", "ip6:", "redirect=", "exists:"]
                .iter()
                .any(|p| term.starts_with(p))
                || matches!(term.split([':', '/']).next(), Some("a" | "mx"))
        })
    };
    if !matches!(records.as_slice(), [one] if authorises(one)) {
        problems.push(format!(
            "{domain} needs exactly one SPF record that authorises a sender"
        ));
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

/// The DNS-over-HTTPS JSON answer.
fn dns(root: &Path, name: &str, kind: &str) -> Result<String, Error> {
    let url = format!("https://cloudflare-dns.com/dns-query?name={name}&type={kind}");
    read(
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
    )
}

fn lookup(root: &Path, name: &str) -> Result<Vec<String>, Error> {
    Ok(txt_records(&dns(root, name, "TXT")?))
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
    let key = |selector: &str| lookup(root, &format!("{selector}._domainkey.{domain}"));
    let (spf_name, dkim) = if let Some(selector) = &shape.dkim_selector {
        (domain.to_string(), key(selector)?)
    } else {
        let sending = key(SENDING_SELECTOR)?;
        if sending.is_empty() {
            (domain.to_string(), key(ROUTING_SELECTOR)?)
        } else {
            (format!("{SENDING_SELECTOR}.{domain}"), sending)
        }
    };
    Ok(mail_problems(
        domain,
        &lookup(root, &spf_name)?,
        &dkim,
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
        let present =
            secret_names(" ⛅️ wrangler\n[{\"name\":\"A\",\"type\":\"secret_text\"}]").unwrap();
        assert!(secret_names("[wrangler] not logged in").is_err());
        assert_eq!(missing(&["A".into(), "B".into()], &present), ["B"]);
    }

    #[test]
    fn domain_routes() {
        let inherited = "[[routes]]\npattern = \"a.test\"\ncustom_domain = true\n[env.preview]\n";
        assert_eq!(
            route_problems(inherited, "a.test", "", "preview").unwrap(),
            [PREVIEW_ROUTES]
        );
        let good = format!("{inherited}routes = []\n");
        assert!(
            route_problems(&good, "a.test", "", "preview")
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
        let nobody = ["v=spf1 -all".to_string()];
        assert_eq!(mail_problems("a.test", &nobody, &dkim, &dmarc).len(), 1);
        assert!(nxdomain(r#"{"Status":3}"#) && !nxdomain(r#"{"Status":2}"#));
        let revoked = ["v=DKIM1; p=".to_string()];
        assert_eq!(mail_problems("a.test", &[], &revoked, &[]).len(), 3);
    }
}
