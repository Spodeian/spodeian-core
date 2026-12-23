#![forbid(unsafe_code)]
#![deny(missing_docs)]
//! Static Spodeian ecosystem auditor verifying business-practice alignment, license-vs-income
//! scope, mandatory legal/privacy routes, policy version alignment, AI-content disclosure,
//! marketing health-claim lints, essential-only cookies, safe DOM/CSP headers,
//! constant-time crypto defaults, and production secret hygiene (`spodeian-audit.toml`).

pub mod doc_truth;
pub use doc_truth::{DocTruthConfig, audit_doc_truth};

use serde::{Deserialize, Serialize};
use spodeian_provenance::LicenseVerifier;
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use thiserror::Error;

/// Target product & monetization scope governing what audit rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectScope {
    /// An application.
    App,
    /// A website.
    Website,
    /// A commercial product: license scope rules apply.
    CommercialForProfit,
    /// A non-profit project.
    NonProfit,
    /// A personal project with no income: legal routes, policy documents and AI disclosure are not
    /// required.
    ZeroIncomePersonal,
}

/// Severity of an [`AuditFinding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FindingSeverity {
    /// Fails the audit.
    Error,
    /// Reported without failing the audit.
    Warning,
}

/// A single static audit finding tied to a rule code and virtual or filesystem path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditFinding {
    /// Stable rule code, such as `AUDIT_WEAK_CSP`.
    pub rule_id: String,
    /// Whether the finding fails the audit.
    pub severity: FindingSeverity,
    /// File the finding is in, or a placeholder such as `<export>`.
    pub path: String,
    /// What is wrong, for a person to read.
    pub message: String,
}

/// Aggregated audit outcome returned by [`audit_virtual_files`] or `audit_workspace` (native only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditReport {
    /// Project scope the rules are applied for.
    pub scope: ProjectScope,
    /// Number of files the audit was given.
    pub files_scanned: usize,
    /// Everything the rules reported.
    pub findings: Vec<AuditFinding>,
}

impl AuditReport {
    /// Returns `true` when zero `Error`-severity findings occurred.
    #[must_use]
    pub fn passed(&self) -> bool {
        !self
            .findings
            .iter()
            .any(|f| f.severity == FindingSeverity::Error)
    }
}

/// Errors loading or parsing `spodeian-audit.toml` or walking workspace directories.
#[derive(Debug, Error)]
pub enum AuditError {
    /// Reading a file or directory failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// `spodeian-audit.toml` is not a valid configuration.
    #[error("invalid spodeian-audit.toml configuration: {0}")]
    ConfigParse(#[from] toml::de::Error),
}

/// Policy document check pairing a required web/app route with its canonical markdown document
/// and optional expected version (also verified against `<NAME>_VERSION` constants in code).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyVersionCheck {
    /// Name of the policy, also the prefix of its `<NAME>_VERSION` constant.
    pub name: String,
    /// Route the app or site must link.
    pub route: String,
    /// Path of the policy's markdown document.
    pub document_path: String,
    /// Version the document must state; if unset, a `<NAME>_VERSION` constant in code must match
    /// the version the document states.
    #[serde(default)]
    pub expected_version: Option<String>,
}

/// Workspace configuration typically loaded from `spodeian-audit.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditConfig {
    /// Project scope the rules are applied for.
    pub scope: ProjectScope,
    /// Crate names or `prefix*` patterns allowed under any license in a commercial scope;
    /// `workspace` waives the workspace license check.
    pub first_party_commercial_allow: Vec<String>,
    /// Crates published as SDKs: they need a permissive license and must not depend on the
    /// ecosystem's internal crates.
    pub public_sdk_crates: Vec<String>,
    /// In a commercial scope, lets a crate itself declare an LGPL license.
    pub allow_dynamic_lgpl_on_desktop: bool,
    /// Routes every project except a zero-income one must have.
    pub require_legal_routes: Vec<String>,
    /// Checks that `Set-Cookie` headers in Rust code use `__Host-`, `HttpOnly` and `Secure`.
    pub essential_cookies_only: bool,
    /// Reports known third-party trackers.
    pub ban_third_party_scripts: bool,
    /// Reports `.set_inner_html(` calls, `inner_html=` not set from an upper-case constant, and
    /// `'unsafe-inline'` or `'unsafe-eval'` in `_headers`.
    pub ban_runtime_inner_html: bool,
    /// Requires the constant-time hardening feature where a cryptography dependency turns its
    /// defaults off.
    pub require_constant_time_crypto: bool,
    /// Requires a machine-readable AI-generated marker in export paths.
    pub require_ai_content_disclosure: bool,
    /// Strings that count as such a marker, matched without regard to case.
    pub ai_disclosure_markers: Vec<String>,
    /// Policies whose route, document and version are checked.
    pub require_policy_documents: Vec<PolicyVersionCheck>,
    /// Reports unverified health and medical claims.
    pub lint_health_claims: bool,
    /// Phrases that count as such a claim.
    pub banned_claim_phrases: Vec<String>,
    /// Path prefixes the claim lint skips.
    pub claim_lint_ignore_paths: Vec<String>,
    /// Reports a noncommercial workspace license in a commercial scope.
    pub check_workspace_license_consistency: bool,
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self::commercial_default()
    }
}

fn default_ai_disclosure_markers() -> Vec<String> {
    vec![
        "ai_generated".into(),
        "AI-Generated".into(),
        "c2pa".into(),
        "digitalSourceType".into(),
        "trainedAlgorithmicMedia".into(),
    ]
}

fn default_banned_claim_phrases() -> Vec<String> {
    vec![
        "treats insomnia".into(),
        "cures insomnia".into(),
        "treats tinnitus".into(),
        "cures tinnitus".into(),
        "clinically proven".into(),
        "medical treatment".into(),
        "therapeutic treatment".into(),
        "cures anxiety".into(),
        "treats anxiety".into(),
        "prevents sleep disorder".into(),
        "fda approved".into(),
        "medical device".into(),
    ]
}

fn default_claim_lint_ignore_paths() -> Vec<String> {
    vec!["docs/legal/".into(), "spodeian-audit.toml".into()]
}

impl AuditConfig {
    /// Default hardened configuration matching a closed-source `CommercialForProfit` product.
    #[must_use]
    pub fn commercial_default() -> Self {
        Self {
            scope: ProjectScope::CommercialForProfit,
            first_party_commercial_allow: vec!["spodeian-*".into(), "sml-*".into()],
            public_sdk_crates: vec!["guest-abi".into(), "charx-plugin-sdk".into()],
            allow_dynamic_lgpl_on_desktop: true,
            require_legal_routes: vec![
                "/legal/privacy".into(),
                "/legal/terms".into(),
                "/legal/cookies".into(),
                "/legal/takedown".into(),
                "/about/credits".into(),
            ],
            essential_cookies_only: true,
            ban_third_party_scripts: true,
            ban_runtime_inner_html: true,
            require_constant_time_crypto: true,
            require_ai_content_disclosure: false,
            ai_disclosure_markers: default_ai_disclosure_markers(),
            require_policy_documents: Vec::new(),
            lint_health_claims: false,
            banned_claim_phrases: default_banned_claim_phrases(),
            claim_lint_ignore_paths: default_claim_lint_ignore_paths(),
            check_workspace_license_consistency: true,
        }
    }

    /// Hardened `CommercialForProfit` configuration enabling generative-AI export disclosure
    /// and marketing health-claim lints.
    #[must_use]
    pub fn commercial_ai_default() -> Self {
        Self {
            require_ai_content_disclosure: true,
            lint_health_claims: true,
            ..Self::commercial_default()
        }
    }

    /// Parses `spodeian-audit.toml` text.
    pub fn from_toml_str(src: &str) -> Result<Self, AuditError> {
        Ok(toml::from_str(src)?)
    }
}

fn matches_glob_prefix(patterns: &[String], name: &str) -> bool {
    patterns.iter().any(|pat| {
        if let Some(prefix) = pat.strip_suffix('*') {
            name.starts_with(prefix)
        } else {
            name == pat
        }
    })
}

fn strip_cfg_test_tail(rs_source: &str) -> &str {
    if let Some(idx) = rs_source.find("#[cfg(test)]") {
        &rs_source[..idx]
    } else {
        rs_source
    }
}

fn is_upper_const_ident(expr: &str) -> bool {
    let token = expr
        .trim_start()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && token.chars().any(|c| c.is_ascii_uppercase())
}

#[derive(Deserialize)]
struct ManifestStub {
    package: Option<PackageStub>,
    workspace: Option<WorkspaceStub>,
    dependencies: Option<BTreeMap<String, toml::Value>>,
}

#[derive(Deserialize)]
struct WorkspaceStub {
    package: Option<WorkspacePackageStub>,
}

#[derive(Deserialize)]
struct WorkspacePackageStub {
    license: Option<String>,
}

#[derive(Deserialize)]
struct PackageStub {
    name: Option<String>,
    license: Option<toml::Value>,
}

fn resolve_package_license<'a>(
    val: Option<&'a toml::Value>,
    workspace_license: Option<&'a str>,
) -> Option<&'a str> {
    match val? {
        toml::Value::String(s) => Some(s.as_str()),
        toml::Value::Table(tbl) if tbl.get("workspace").and_then(|v| v.as_bool()) == Some(true) => {
            workspace_license
        }
        _ => None,
    }
}

fn is_noncommercial_license_label(lic: &str) -> bool {
    let lower = lic.to_ascii_lowercase();
    lower.contains("noncommercial")
        || lower.contains("non-commercial")
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == "nc")
}

/// Extracts `MAJOR.MINOR[.PATCH]` from a policy document header line mentioning `version`.
#[must_use]
pub fn extract_policy_version(text: &str) -> Option<String> {
    for line in text.lines().take(60) {
        let lower = line.to_ascii_lowercase();
        let Some(pos) = lower.find("version") else {
            continue;
        };
        let rest = &line[pos + "version".len()..];
        let trimmed = rest.trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, '*' | '_' | ':' | '=' | '`')
        });
        let after_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let token: String = after_v
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let ver = token.trim_matches('.');
        if !ver.is_empty() && ver.contains('.') && ver.split('.').all(|seg| !seg.is_empty()) {
            return Some(ver.to_string());
        }
    }
    None
}

fn policy_const_prefix(name: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    out.trim_end_matches('_').to_string()
}

fn extract_const_version(corpus: &str, const_name: &str) -> Option<String> {
    for line in corpus.lines() {
        let Some(pos) = line.find(const_name) else {
            continue;
        };
        let after = &line[pos + const_name.len()..];
        let Some(eq_pos) = after.find('=') else {
            continue;
        };
        let rhs = &after[eq_pos + 1..];
        let quote = if rhs.contains('"') { '"' } else { '\'' };
        if let Some(start) = rhs.find(quote) {
            let tail = &rhs[start + 1..];
            if let Some(end) = tail.find(quote) {
                let raw = tail[..end].trim();
                let ver = raw
                    .strip_prefix('v')
                    .or_else(|| raw.strip_prefix('V'))
                    .unwrap_or(raw);
                if !ver.is_empty() {
                    return Some(ver.to_string());
                }
            }
        }
    }
    None
}

fn has_preceding_negation(line_lower: &str, match_byte_idx: usize) -> bool {
    let prefix = &line_lower[..match_byte_idx];
    let window: String = prefix
        .chars()
        .rev()
        .take(28)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    [
        "not ", "no ", "never ", "neither ", "non-", "avoid ", "prohibit", "without ",
    ]
    .iter()
    .any(|neg| window.contains(neg))
}

/// Runs all enabled business-practice, license, AI disclosure, policy-alignment, health-claim,
/// cookie/tracker, CSP/DOM, and secret checks over an in-memory map of
/// `(relative_path -> utf8_content)`. Works on both native and `wasm32`.
#[must_use]
pub fn audit_virtual_files(files: &BTreeMap<String, String>, config: &AuditConfig) -> AuditReport {
    let mut findings = Vec::new();
    let sw_verifier = LicenseVerifier::software_and_weights_commercial_default();
    let mut combined_route_corpus = String::new();
    let mut normalized_files: BTreeMap<String, String> = BTreeMap::new();
    let mut workspace_license: Option<String> = None;

    for (path, content) in files {
        let norm_path = path.replace('\\', "/");
        if norm_path.ends_with("Cargo.toml")
            && let Ok(manifest) = toml::from_str::<ManifestStub>(content)
            && let Some(ws_lic) = manifest
                .workspace
                .and_then(|w| w.package)
                .and_then(|p| p.license)
        {
            let waived = manifest
                .package
                .as_ref()
                .and_then(|p| p.name.as_deref())
                .is_some_and(|n| matches_glob_prefix(&config.first_party_commercial_allow, n))
                || matches_glob_prefix(&config.first_party_commercial_allow, "workspace");

            if config.check_workspace_license_consistency
                && matches!(config.scope, ProjectScope::CommercialForProfit)
                && !waived
                && is_noncommercial_license_label(&ws_lic)
            {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_SCOPE_LICENSE_MISMATCH".into(),
                    severity: FindingSeverity::Error,
                    path: norm_path.clone(),
                    message: format!(
                        "`[workspace.package]` declares noncommercial license `{ws_lic}` under CommercialForProfit scope"
                    ),
                });
            }
            if workspace_license.is_none() {
                workspace_license = Some(ws_lic);
            }
        }
        normalized_files.insert(norm_path, content.clone());
    }

    let mut export_corpus = String::new();
    let mut has_explicit_export_files = false;
    let mut all_live_code = String::new();

    for (norm_path, content) in &normalized_files {
        if norm_path.ends_with("Cargo.toml") {
            audit_manifest(
                norm_path,
                content,
                workspace_license.as_deref(),
                config,
                &sw_verifier,
                &mut findings,
            );
        }

        if norm_path.ends_with(".rs") {
            let live = strip_cfg_test_tail(content);
            combined_route_corpus.push_str(live);
            combined_route_corpus.push('\n');
            all_live_code.push_str(live);
            all_live_code.push('\n');
            if norm_path.contains("export")
                || live.contains("encode_wav")
                || live.contains("export_")
            {
                has_explicit_export_files = true;
                export_corpus.push_str(live);
                export_corpus.push('\n');
            }
            audit_rust_source(norm_path, live, config, &mut findings);
            if config.lint_health_claims {
                audit_health_claims(norm_path, live, config, &mut findings);
            }
        } else if norm_path.ends_with(".html")
            || norm_path.ends_with(".js")
            || norm_path.ends_with(".ts")
            || norm_path.ends_with("_headers")
        {
            combined_route_corpus.push_str(content);
            combined_route_corpus.push('\n');
            all_live_code.push_str(content);
            all_live_code.push('\n');
            if norm_path.contains("export") {
                has_explicit_export_files = true;
                export_corpus.push_str(content);
                export_corpus.push('\n');
            }
            audit_web_asset(norm_path, content, config, &mut findings);
            if config.lint_health_claims {
                audit_health_claims(norm_path, content, config, &mut findings);
            }
        } else if norm_path.ends_with(".md") {
            if config.lint_health_claims {
                audit_health_claims(norm_path, content, config, &mut findings);
            }
        } else if norm_path.ends_with("wrangler.toml") || norm_path.ends_with("tauri.conf.json") {
            audit_deploy_config(norm_path, content, &mut findings);
        }
    }

    if !matches!(config.scope, ProjectScope::ZeroIncomePersonal) {
        for route in &config.require_legal_routes {
            if !combined_route_corpus.contains(route.as_str()) {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_MISSING_LEGAL_ROUTE".into(),
                    severity: FindingSeverity::Error,
                    path: "<workspace>".into(),
                    message: format!(
                        "required route `{route}` not found in app/ssg routes or static HTML"
                    ),
                });
            }
        }

        for check in &config.require_policy_documents {
            if !combined_route_corpus.contains(check.route.as_str()) {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_MISSING_LEGAL_ROUTE".into(),
                    severity: FindingSeverity::Error,
                    path: "<workspace>".into(),
                    message: format!(
                        "policy `{}` route `{}` not found in app/ssg routes or static HTML",
                        check.name, check.route
                    ),
                });
            }

            let doc_key = check.document_path.replace('\\', "/");
            let Some(doc_text) = normalized_files.get(&doc_key) else {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_MISSING_POLICY_DOC".into(),
                    severity: FindingSeverity::Error,
                    path: doc_key,
                    message: format!("required policy document for `{}` is missing", check.name),
                });
                continue;
            };

            let doc_ver = extract_policy_version(doc_text);
            if let Some(expected) = &check.expected_version
                && doc_ver.as_deref() != Some(expected.as_str())
            {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_POLICY_VERSION_MISMATCH".into(),
                    severity: FindingSeverity::Error,
                    path: doc_key.clone(),
                    message: format!(
                        "policy `{}` document version `{}` does not match expected `{expected}`",
                        check.name,
                        doc_ver.as_deref().unwrap_or("<missing>")
                    ),
                });
            }

            let const_name = format!("{}_VERSION", policy_const_prefix(&check.name));
            if let Some(code_ver) = extract_const_version(&all_live_code, &const_name) {
                let target_ver = check.expected_version.as_deref().or(doc_ver.as_deref());
                if target_ver.is_some_and(|tv| tv != code_ver) {
                    findings.push(AuditFinding {
                        rule_id: "AUDIT_POLICY_VERSION_MISMATCH".into(),
                        severity: FindingSeverity::Error,
                        path: doc_key,
                        message: format!(
                            "`{const_name}` in code (`{code_ver}`) does not match policy document version (`{}`)",
                            target_ver.unwrap_or("<missing>")
                        ),
                    });
                }
            }
        }
    }

    if config.require_ai_content_disclosure
        && !matches!(config.scope, ProjectScope::ZeroIncomePersonal)
    {
        let haystack = if has_explicit_export_files {
            &export_corpus
        } else {
            &all_live_code
        };
        let lower = haystack.to_ascii_lowercase();
        let has_marker = config
            .ai_disclosure_markers
            .iter()
            .any(|m| !m.is_empty() && lower.contains(&m.to_ascii_lowercase()));
        if !has_marker {
            findings.push(AuditFinding {
                rule_id: "AUDIT_MISSING_AI_DISCLOSURE".into(),
                severity: FindingSeverity::Error,
                path: "<export>".into(),
                message: "no machine-readable AI-generated disclosure marker found in export paths"
                    .into(),
            });
        }
    }

    AuditReport {
        scope: config.scope,
        files_scanned: files.len(),
        findings,
    }
}

fn audit_health_claims(
    path: &str,
    content: &str,
    config: &AuditConfig,
    findings: &mut Vec<AuditFinding>,
) {
    if config
        .claim_lint_ignore_paths
        .iter()
        .any(|ig| path.starts_with(ig.as_str()) || path == ig.as_str())
    {
        return;
    }

    for (line_idx, line) in content.lines().enumerate() {
        let lower = line.to_ascii_lowercase();
        for phrase in &config.banned_claim_phrases {
            let needle = phrase.to_ascii_lowercase();
            if needle.is_empty() {
                continue;
            }
            if let Some(pos) = lower.find(&needle)
                && !has_preceding_negation(&lower, pos)
            {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_UNVERIFIED_HEALTH_CLAIM".into(),
                    severity: FindingSeverity::Error,
                    path: path.into(),
                    message: format!(
                        "line {} contains prohibited health/medical claim `{phrase}`",
                        line_idx + 1
                    ),
                });
            }
        }
    }
}

fn audit_manifest(
    path: &str,
    content: &str,
    workspace_license: Option<&str>,
    config: &AuditConfig,
    sw_verifier: &LicenseVerifier,
    findings: &mut Vec<AuditFinding>,
) {
    let Ok(manifest) = toml::from_str::<ManifestStub>(content) else {
        return;
    };
    let Some(pkg) = manifest.package else {
        return;
    };
    let pkg_name = pkg.name.as_deref().unwrap_or("<unnamed>");
    let is_public_sdk = config.public_sdk_crates.iter().any(|c| c == pkg_name);
    let resolved_lic = resolve_package_license(pkg.license.as_ref(), workspace_license);

    if is_public_sdk {
        if let Some(deps) = &manifest.dependencies {
            for dep in deps.keys() {
                if dep.starts_with("spodeian-") || dep.starts_with("sml-") {
                    findings.push(AuditFinding {
                        rule_id: "AUDIT_SDK_PROPRIETARY_DEP".into(),
                        severity: FindingSeverity::Error,
                        path: path.into(),
                        message: format!(
                            "public SDK crate `{pkg_name}` must not depend on noncommercial/first-party crate `{dep}`"
                        ),
                    });
                }
            }
        }
        let lic = resolved_lic.unwrap_or("");
        if !sw_verifier.is_allowed(lic) {
            findings.push(AuditFinding {
                rule_id: "AUDIT_SDK_LICENSE".into(),
                severity: FindingSeverity::Error,
                path: path.into(),
                message: format!(
                    "public SDK crate `{pkg_name}` has non-permissive license `{lic}`"
                ),
            });
        }
    } else if matches!(config.scope, ProjectScope::CommercialForProfit)
        && let Some(lic) = resolved_lic
    {
        let is_proprietary = lic.contains("Proprietary") || lic == "UNLICENSED";
        let is_first_party = matches_glob_prefix(&config.first_party_commercial_allow, pkg_name);
        let is_lgpl = lic.to_uppercase().contains("LGPL") && config.allow_dynamic_lgpl_on_desktop;
        if !is_proprietary && !is_first_party && !is_lgpl && !sw_verifier.is_allowed(lic) {
            findings.push(AuditFinding {
                rule_id: "AUDIT_COMMERCIAL_LICENSE_LEAK".into(),
                severity: FindingSeverity::Error,
                path: path.into(),
                message: format!(
                    "crate `{pkg_name}` declares `{lic}`, which is disallowed in CommercialForProfit without first_party_commercial_allow waiver"
                ),
            });
        }
    }

    if config.require_constant_time_crypto
        && let Some(deps) = &manifest.dependencies
        && let Some(crypto_val) = deps.get("spodeian-crypto")
        && let Some(tbl) = crypto_val.as_table()
        && tbl.get("default-features").and_then(|v| v.as_bool()) == Some(false)
    {
        let has_ct = tbl
            .get("features")
            .and_then(|v| v.as_array())
            .is_some_and(|arr| {
                arr.iter()
                    .any(|f| f.as_str() == Some("constant-time-hardened"))
            });
        if !has_ct {
            findings.push(AuditFinding {
                rule_id: "AUDIT_CRYPTO_NOT_HARDENED".into(),
                severity: FindingSeverity::Error,
                path: path.into(),
                message: "`spodeian-crypto` disables default-features without enabling `constant-time-hardened`".into(),
            });
        }
    }
}

fn audit_rust_source(
    path: &str,
    live: &str,
    config: &AuditConfig,
    findings: &mut Vec<AuditFinding>,
) {
    if config.ban_runtime_inner_html {
        if live.contains(".set_inner_html(") {
            findings.push(AuditFinding {
                rule_id: "AUDIT_UNSAFE_DOM_INNER_HTML".into(),
                severity: FindingSeverity::Error,
                path: path.into(),
                message: "forbidden `.set_inner_html(` call in live Rust code".into(),
            });
        }
        let mut rest = live;
        while let Some(pos) = rest.find("inner_html=") {
            let after = &rest[pos + "inner_html=".len()..];
            if !is_upper_const_ident(after) {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_UNSAFE_RUNTIME_INNER_HTML".into(),
                    severity: FindingSeverity::Error,
                    path: path.into(),
                    message:
                        "Leptos `inner_html=` must reference an uppercase compile-time CONST script"
                            .into(),
                });
                break;
            }
            rest = after;
        }
    }

    if config.essential_cookies_only {
        for needle in ["Set-Cookie:", "set-cookie:"] {
            if let Some(pos) = live.find(needle) {
                let line_end = live[pos..].find('\n').map_or(live.len(), |n| pos + n);
                let line = &live[pos..line_end];
                if !line.contains("__Host-")
                    || !line.contains("HttpOnly")
                    || !line.contains("Secure")
                {
                    findings.push(AuditFinding {
                        rule_id: "AUDIT_NON_ESSENTIAL_COOKIE".into(),
                        severity: FindingSeverity::Error,
                        path: path.into(),
                        message: "cookies must use strict `__Host-` prefix with `HttpOnly` and `Secure` attributes".into(),
                    });
                }
            }
        }
    }

    if config.ban_third_party_scripts {
        for tracker in [
            "cloudflareinsights.com",
            "google-analytics.com",
            "googletagmanager.com",
            "connect.facebook.net",
            "hotjar.com",
        ] {
            if live.contains(tracker) {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_THIRD_PARTY_TRACKER".into(),
                    severity: FindingSeverity::Error,
                    path: path.into(),
                    message: format!("third-party tracker `{tracker}` violates privacy policy"),
                });
            }
        }
    }
}

fn audit_web_asset(
    path: &str,
    content: &str,
    config: &AuditConfig,
    findings: &mut Vec<AuditFinding>,
) {
    if config.ban_third_party_scripts {
        for tracker in [
            "cloudflareinsights.com",
            "google-analytics.com",
            "googletagmanager.com",
            "connect.facebook.net",
            "hotjar.com",
        ] {
            if content.contains(tracker) {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_THIRD_PARTY_TRACKER".into(),
                    severity: FindingSeverity::Error,
                    path: path.into(),
                    message: format!("third-party tracker `{tracker}` forbidden in web asset"),
                });
            }
        }
    }

    if path.ends_with("_headers") && config.ban_runtime_inner_html {
        for unsafe_tok in ["'unsafe-inline'", "'unsafe-eval'"] {
            if content.contains(unsafe_tok) {
                findings.push(AuditFinding {
                    rule_id: "AUDIT_WEAK_CSP".into(),
                    severity: FindingSeverity::Error,
                    path: path.into(),
                    message: format!("`_headers` CSP contains forbidden directive `{unsafe_tok}`"),
                });
            }
        }
    }
}

fn audit_deploy_config(path: &str, content: &str, findings: &mut Vec<AuditFinding>) {
    for secret_prefix in ["sk_live_", "rk_live_", "ghp_"] {
        if content.contains(secret_prefix) {
            findings.push(AuditFinding {
                rule_id: "AUDIT_HARDCODED_SECRET".into(),
                severity: FindingSeverity::Error,
                path: path.into(),
                message: format!(
                    "possible secret token matching `{secret_prefix}` committed to deploy config"
                ),
            });
        }
    }
}

/// Recursively walks `root` on native platforms and runs [`audit_virtual_files`].
#[cfg(not(target_arch = "wasm32"))]
pub fn audit_workspace(root: &Path, config: &AuditConfig) -> Result<AuditReport, AuditError> {
    Ok(audit_virtual_files(&read_workspace(root, false)?, config))
}

/// Runs [`audit_doc_truth`] over the files of the repository at `root`.
///
/// **Stability: Experimental**. **Contexts: native, build**.
///
/// # Errors
///
/// Returns [`AuditError::Io`] when a directory cannot be read.
#[cfg(not(target_arch = "wasm32"))]
pub fn audit_doc_truth_workspace(
    root: &Path,
    config: &DocTruthConfig,
) -> Result<Vec<AuditFinding>, AuditError> {
    Ok(audit_doc_truth(&read_workspace(root, true)?, config))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_workspace(root: &Path, every_path: bool) -> Result<BTreeMap<String, String>, AuditError> {
    fn collect(
        base: &Path,
        dir: &Path,
        out: &mut Vec<(String, std::path::PathBuf, bool)>,
        every_path: bool,
    ) -> Result<(), AuditError> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if path.is_dir() {
                if matches!(
                    name_str.as_ref(),
                    "target" | ".git" | "node_modules" | "dist"
                ) {
                    continue;
                }
                collect(base, &path, out, every_path)?;
            } else {
                let text = matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("toml" | "rs" | "html" | "js" | "ts" | "json" | "md")
                ) || name_str == "_headers";
                if text || every_path {
                    let rel = path
                        .strip_prefix(base)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .to_string();
                    out.push((rel, path, text));
                }
            }
        }
        Ok(())
    }

    let mut entries = Vec::new();
    collect(root, root, &mut entries, every_path)?;
    let files: BTreeMap<String, String> =
        spodeian_parallel::par_map_min(&entries, 16, |(rel, path, text)| {
            if *text {
                std::fs::read_to_string(path)
                    .ok()
                    .map(|text| (rel.clone(), text))
            } else {
                Some((rel.clone(), String::new()))
            }
        })
        .into_iter()
        .flatten()
        .collect();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passing_fixture() -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        files.insert(
            "Cargo.toml".into(),
            "[package]\nname = \"ai-chat-edge\"\nlicense = \"LicenseRef-Proprietary\"\n".into(),
        );
        files.insert(
            "crates/guest-abi/Cargo.toml".into(),
            "[package]\nname = \"guest-abi\"\nlicense = \"MIT OR Apache-2.0\"\n".into(),
        );
        files.insert(
            "crates/app/src/routes.rs".into(),
            r#"
            const THEME_PREPAINT_SCRIPT: &str = "ok";
            pub const ROUTES: &[&str] = &["/legal/privacy", "/legal/terms", "/legal/cookies", "/legal/takedown", "/about/credits"];
            pub fn render_head() { let _ = "<script inner_html=THEME_PREPAINT_SCRIPT>"; }
            "#
            .into(),
        );
        files.insert(
            "crates/web/public/_headers".into(),
            "/*\n  Content-Security-Policy: script-src 'self' __INLINE_SCRIPT_HASHES__; worker-src 'self'\n".into(),
        );
        files
    }

    #[test]
    fn clean_commercial_workspace_passes() {
        let files = passing_fixture();
        let report = audit_virtual_files(&files, &AuditConfig::commercial_default());
        assert!(
            report.passed(),
            "unexpected findings: {:?}",
            report.findings
        );
    }

    #[test]
    fn catches_trackers_runtime_inner_html_weak_csp_and_bad_license() {
        let mut files = passing_fixture();
        files.insert(
            "crates/bad-dep/Cargo.toml".into(),
            "[package]\nname = \"third-party-nc\"\nlicense = \"PolyForm-Noncommercial-1.0.0\"\n"
                .into(),
        );
        files.insert(
            "crates/guest-abi/Cargo.toml".into(),
            "[package]\nname = \"guest-abi\"\nlicense = \"MIT\"\n[dependencies]\nspodeian-cache = \"1\"\n".into(),
        );
        files.insert(
            "crates/web/public/_headers".into(),
            "/*\n  Content-Security-Policy: script-src 'self' 'unsafe-inline' https://cloudflareinsights.com\n".into(),
        );
        files.insert(
            "crates/app/src/xss.rs".into(),
            "pub fn bad(el: &str, user_html: &str) { let _ = (el, \"<div inner_html=user_html>\"); el.set_inner_html(user_html); }".into(),
        );

        let report = audit_virtual_files(&files, &AuditConfig::commercial_default());
        assert!(!report.passed());
        let ids: Vec<&str> = report.findings.iter().map(|f| f.rule_id.as_str()).collect();
        assert!(ids.contains(&"AUDIT_COMMERCIAL_LICENSE_LEAK"));
        assert!(ids.contains(&"AUDIT_SDK_PROPRIETARY_DEP"));
        assert!(ids.contains(&"AUDIT_THIRD_PARTY_TRACKER"));
        assert!(ids.contains(&"AUDIT_WEAK_CSP"));
        assert!(ids.contains(&"AUDIT_UNSAFE_DOM_INNER_HTML"));
        assert!(ids.contains(&"AUDIT_UNSAFE_RUNTIME_INNER_HTML"));
    }

    #[test]
    fn zero_income_scope_skips_commercial_and_route_gates() {
        let mut files = BTreeMap::new();
        files.insert(
            "Cargo.toml".into(),
            "[package]\nname = \"hobby\"\nlicense = \"PolyForm-Noncommercial-1.0.0\"\n".into(),
        );
        let cfg = AuditConfig {
            scope: ProjectScope::ZeroIncomePersonal,
            ..AuditConfig::commercial_default()
        };
        let report = audit_virtual_files(&files, &cfg);
        assert!(report.passed(), "unexpected: {:?}", report.findings);
    }

    #[test]
    fn commercial_ai_rules_pass_when_disclosed_aligned_and_clean() {
        let mut files = passing_fixture();
        files.insert(
            "crates/app/src/export.rs".into(),
            "pub fn write_meta() -> &'static str { \"ai_generated=true\" }\npub const PRIVACY_POLICY_VERSION: &str = \"2.0\";\n".into(),
        );
        files.insert(
            "PRIVACY_POLICY.md".into(),
            "# Privacy Policy\n\n**Version:** 2.0\n".into(),
        );
        files.insert(
            "README.md".into(),
            "# Product\n\nProcedural ambient sound generator. Not a medical device.\n".into(),
        );

        let mut cfg = AuditConfig::commercial_ai_default();
        cfg.require_policy_documents.push(PolicyVersionCheck {
            name: "privacy_policy".into(),
            route: "/legal/privacy".into(),
            document_path: "PRIVACY_POLICY.md".into(),
            expected_version: Some("2.0".into()),
        });

        let report = audit_virtual_files(&files, &cfg);
        assert!(
            report.passed(),
            "unexpected findings: {:?}",
            report.findings
        );
    }

    #[test]
    fn catches_missing_ai_disclosure_policy_version_mismatch_health_claims_and_workspace_nc_license()
     {
        let mut files = passing_fixture();
        files.insert(
            "Cargo.toml".into(),
            "[workspace.package]\nlicense = \"PolyForm-Noncommercial-1.0.0\"\n".into(),
        );
        files.insert(
            "crates/app/src/export.rs".into(),
            "pub fn export_wav() {}\npub const PRIVACY_POLICY_VERSION: &str = \"1.0\";\n".into(),
        );
        files.insert(
            "PRIVACY_POLICY.md".into(),
            "# Privacy Policy\n\n**Version:** 2.0\n".into(),
        );
        files.insert(
            "README.md".into(),
            "# Landing\n\nOur sound engine treats insomnia and is clinically proven.\n".into(),
        );

        let mut cfg = AuditConfig::commercial_ai_default();
        cfg.require_policy_documents.push(PolicyVersionCheck {
            name: "privacy_policy".into(),
            route: "/legal/privacy".into(),
            document_path: "PRIVACY_POLICY.md".into(),
            expected_version: Some("2.0".into()),
        });

        let report = audit_virtual_files(&files, &cfg);
        assert!(!report.passed());
        let ids: Vec<&str> = report.findings.iter().map(|f| f.rule_id.as_str()).collect();
        assert!(ids.contains(&"AUDIT_SCOPE_LICENSE_MISMATCH"));
        assert!(ids.contains(&"AUDIT_MISSING_AI_DISCLOSURE"));
        assert!(ids.contains(&"AUDIT_POLICY_VERSION_MISMATCH"));
        assert!(ids.contains(&"AUDIT_UNVERIFIED_HEALTH_CLAIM"));
    }

    #[test]
    fn health_claim_lint_allows_explicit_disclaimers() {
        let mut files = passing_fixture();
        files.insert(
            "crates/app/src/export.rs".into(),
            "pub fn export_wav() -> &'static str { \"AI-Generated\" }".into(),
        );
        files.insert(
            "README.md".into(),
            "This app is not a medical device and never treats insomnia or cures tinnitus.\n"
                .into(),
        );

        let report = audit_virtual_files(&files, &AuditConfig::commercial_ai_default());
        assert!(
            report.passed(),
            "unexpected findings: {:?}",
            report.findings
        );
    }

    #[test]
    fn audit_workspace_reads_many_files_in_parallel_matching_virtual() {
        let root = std::env::temp_dir().join(format!("spodeian-audit-par-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("crates/app/src")).unwrap();
        std::fs::create_dir_all(root.join("crates/web/public")).unwrap();
        let fixture = passing_fixture();
        for (rel, text) in &fixture {
            let path = root.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, text).unwrap();
        }
        for i in 0..16 {
            std::fs::write(
                root.join(format!("crates/app/src/mod_{i}.rs")),
                format!("pub fn f_{i}() -> usize {{ {i} }}\n"),
            )
            .unwrap();
        }

        let report = audit_workspace(&root, &AuditConfig::commercial_default()).unwrap();
        assert!(report.passed(), "{:?}", report.findings);
        std::fs::write(root.join("run.sh"), "").unwrap();
        std::fs::write(root.join("README.md"), "[ok](run.sh) [gone](missing.md)\n").unwrap();
        let findings = audit_doc_truth_workspace(&root, &DocTruthConfig::public_repo()).unwrap();
        let broken: Vec<_> = findings.iter().map(|f| f.message.as_str()).collect();
        assert_eq!(broken.len(), 1, "{broken:?}");
        assert!(broken[0].contains("missing.md"), "{broken:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
