//! Documentation-truth checks for ecosystem visibility boundaries, workspace member tables,
//! relative markdown links, and template residue.

use crate::{AuditFinding, FindingSeverity};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Configuration for [`audit_doc_truth`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DocTruthConfig {
    /// Checks that nothing private is named.
    pub is_public_repo: bool,
    /// Skips the template-residue check, as this repository is a template.
    pub is_template_repo: bool,
    /// Strings a public repository must not contain.
    pub private_markers: Vec<String>,
    /// Strings left over from a template that a real project must not contain.
    pub template_residue_markers: Vec<String>,
    /// Checks the README against the workspace members.
    pub check_workspace_members: bool,
    /// Checks that relative Markdown links resolve.
    pub check_relative_links: bool,
}

impl Default for DocTruthConfig {
    fn default() -> Self {
        Self::public_repo()
    }
}

impl DocTruthConfig {
    /// Preset for public library or application repositories.
    #[must_use]
    pub fn public_repo() -> Self {
        Self {
            is_public_repo: true,
            is_template_repo: false,
            private_markers: default_private_markers(),
            template_residue_markers: default_template_residue_markers(),
            check_workspace_members: true,
            check_relative_links: true,
        }
    }

    /// Preset for private repositories (skips visibility boundary checks).
    #[must_use]
    pub fn private_repo() -> Self {
        Self {
            is_public_repo: false,
            ..Self::public_repo()
        }
    }

    /// Preset for public template repositories (skips template-residue checks).
    #[must_use]
    pub fn template_repo() -> Self {
        Self {
            is_public_repo: true,
            is_template_repo: true,
            ..Self::public_repo()
        }
    }
}

fn default_private_markers() -> Vec<String> {
    [
        "sml-",
        "sml_",
        "spodeian-ml",
        "spodeian-labs",
        "spodeian-stats",
        "spodeian-forecast",
        "spodeian-crypto",
        "RainAI",
        "ai-designer",
        "algebra-engine",
        "Risky-Business",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn default_template_residue_markers() -> Vec<String> {
    [
        "Serverless & Desktop Template",
        "efficient-egui-template",
        "efficient-leptos-template",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

#[derive(Debug, Deserialize)]
struct WorkspaceMembersStub {
    workspace: Option<WorkspaceSectionStub>,
}

#[derive(Debug, Deserialize)]
struct WorkspaceSectionStub {
    members: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct PackageDescStub {
    package: Option<PackageSectionStub>,
}

#[derive(Debug, Deserialize)]
struct PackageSectionStub {
    description: Option<String>,
}

/// Runs documentation-truth checks over `(relative_path -> utf8_content)` across native and `wasm32`.
#[must_use]
pub fn audit_doc_truth(
    files: &BTreeMap<String, String>,
    config: &DocTruthConfig,
) -> Vec<AuditFinding> {
    let mut findings = Vec::new();
    let normalized: BTreeMap<String, &str> = files
        .iter()
        .map(|(k, v)| (k.replace('\\', "/"), v.as_str()))
        .collect();

    if config.is_public_repo {
        check_visibility(&normalized, &config.private_markers, &mut findings);
    }
    if config.check_workspace_members {
        check_workspace_members(&normalized, &mut findings);
    }
    if config.check_relative_links {
        check_relative_links(&normalized, &mut findings);
    }
    if !config.is_template_repo {
        check_template_residue(&normalized, &config.template_residue_markers, &mut findings);
    }
    findings
}

fn check_visibility(
    files: &BTreeMap<String, &str>,
    markers: &[String],
    findings: &mut Vec<AuditFinding>,
) {
    for (path, content) in files {
        if path.contains("tests/fixtures/") || path == "CHANGELOG.md" {
            continue;
        }
        if path.ends_with(".md") || path.ends_with("Cargo.toml") {
            scan_lines_for_markers(path, content, markers, false, findings);
        } else if path.ends_with(".rs") {
            scan_lines_for_markers(path, content, markers, true, findings);
        }
    }
}

fn scan_lines_for_markers(
    path: &str,
    content: &str,
    markers: &[String],
    rustdoc_only: bool,
    findings: &mut Vec<AuditFinding>,
) {
    for (idx, line) in content.lines().enumerate() {
        if rustdoc_only {
            let trimmed = line.trim_start();
            if !trimmed.starts_with("///") && !trimmed.starts_with("//!") {
                continue;
            }
        }
        for marker in markers {
            if line.contains(marker.as_str()) {
                findings.push(AuditFinding {
                    rule_id: "DOC_VISIBILITY_LEAK".into(),
                    severity: FindingSeverity::Error,
                    path: path.to_string(),
                    message: format!(
                        "line {} references private marker `{marker}` in a public repo",
                        idx + 1
                    ),
                });
            }
        }
    }
}

fn check_workspace_members(files: &BTreeMap<String, &str>, findings: &mut Vec<AuditFinding>) {
    let (Some(cargo_toml), Some(readme)) = (files.get("Cargo.toml"), files.get("README.md")) else {
        return;
    };
    let Ok(parsed) = toml::from_str::<WorkspaceMembersStub>(cargo_toml) else {
        return;
    };
    let Some(members) = parsed.workspace.and_then(|w| w.members) else {
        return;
    };
    for member in members {
        let crate_name = member.rsplit('/').next().unwrap_or(member.as_str());
        if !readme.contains(crate_name) {
            findings.push(AuditFinding {
                rule_id: "DOC_MISSING_WORKSPACE_MEMBER".into(),
                severity: FindingSeverity::Error,
                path: "README.md".into(),
                message: format!(
                    "workspace member `{member}` (`{crate_name}`) is not listed in root README.md"
                ),
            });
        }
    }
}

fn check_relative_links(files: &BTreeMap<String, &str>, findings: &mut Vec<AuditFinding>) {
    for (path, content) in files {
        if !path.ends_with(".md") {
            continue;
        }
        let mut in_fence = false;
        for (idx, line) in content.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            for target in extract_markdown_link_targets(line) {
                if target.is_empty()
                    || target.starts_with('#')
                    || target.starts_with("http://")
                    || target.starts_with("https://")
                    || target.starts_with("mailto:")
                {
                    continue;
                }
                let clean = target
                    .split('#')
                    .next()
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .trim();
                if clean.is_empty() {
                    continue;
                }
                if let Some(resolved) = resolve_relative_path(path, clean) {
                    let dir_prefix = format!("{resolved}/");
                    let exists = resolved.is_empty()
                        || files.contains_key(&resolved)
                        || files.keys().any(|k| k.starts_with(&dir_prefix));
                    if !exists {
                        findings.push(AuditFinding {
                            rule_id: "DOC_BROKEN_RELATIVE_LINK".into(),
                            severity: FindingSeverity::Error,
                            path: path.clone(),
                            message: format!(
                                "line {} links to missing relative target `{target}` (`{resolved}`)",
                                idx + 1
                            ),
                        });
                    }
                }
            }
        }
    }
}

fn extract_markdown_link_targets(line: &str) -> Vec<&str> {
    let mut targets = Vec::new();
    let mut rest = line;
    while let Some(open_bracket) = rest.find('[') {
        let after_bracket = &rest[open_bracket + 1..];
        let Some(close_bracket) = after_bracket.find("](") else {
            rest = after_bracket;
            continue;
        };
        let after_paren = &after_bracket[close_bracket + 2..];
        let Some(close_paren) = after_paren.find(')') else {
            break;
        };
        let target = after_paren[..close_paren]
            .split_whitespace()
            .next()
            .unwrap_or("");
        targets.push(target);
        rest = &after_paren[close_paren + 1..];
    }
    targets
}

fn resolve_relative_path(source_path: &str, target: &str) -> Option<String> {
    // A leading `/` means the repository root.
    let mut parts: Vec<&str> = match source_path.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() && !target.starts_with('/') => {
            parent.split('/').collect()
        }
        _ => Vec::new(),
    };
    for seg in target.trim_end_matches('/').split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn check_template_residue(
    files: &BTreeMap<String, &str>,
    markers: &[String],
    findings: &mut Vec<AuditFinding>,
) {
    for (path, content) in files {
        if path == "README.md" {
            for marker in markers {
                if content.contains(marker.as_str()) {
                    findings.push(AuditFinding {
                        rule_id: "DOC_TEMPLATE_RESIDUE".into(),
                        severity: FindingSeverity::Error,
                        path: path.clone(),
                        message: format!("README.md retains template marker `{marker}`"),
                    });
                }
            }
        } else if path.ends_with("Cargo.toml")
            && let Ok(parsed) = toml::from_str::<PackageDescStub>(content)
            && let Some(desc) = parsed.package.and_then(|p| p.description)
        {
            for marker in markers {
                if desc.contains(marker.as_str()) {
                    findings.push(AuditFinding {
                        rule_id: "DOC_TEMPLATE_RESIDUE".into(),
                        severity: FindingSeverity::Error,
                        path: path.clone(),
                        message: format!("package description retains template marker `{marker}`"),
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_check_catches_leaks_and_allows_private_repos() {
        let mut files = BTreeMap::new();
        files.insert(
            "docs/GUIDE.md".to_string(),
            "Use `sml-kernel` from `spodeian-ml`.".to_string(),
        );
        files.insert(
            "src/lib.rs".to_string(),
            "/// Integrates with `RainAI`.\npub fn ok() {}\n".to_string(),
        );
        files.insert(
            "tests/fixtures/rainai_legacy.json".to_string(),
            "RainAI".to_string(),
        );

        let public_findings = audit_doc_truth(&files, &DocTruthConfig::public_repo());
        assert_eq!(public_findings.len(), 3);
        assert!(
            public_findings
                .iter()
                .all(|f| f.rule_id == "DOC_VISIBILITY_LEAK")
        );

        let private_findings = audit_doc_truth(&files, &DocTruthConfig::private_repo());
        assert!(private_findings.is_empty());
    }

    #[test]
    fn workspace_members_and_relative_links_checked() {
        let mut files = BTreeMap::new();
        files.insert(
            "Cargo.toml".to_string(),
            "[workspace]\nmembers = [\"crates/alpha\", \"crates/beta\"]\n".to_string(),
        );
        files.insert(
            "README.md".to_string(),
            "# Workspace\n- [alpha](crates/alpha)\n- [missing](docs/nope.md)\n```\n[ignored](nope.md)\n```\n[ext](https://example.com)\n[anchor](#top)\n[root](./)\n"
                .to_string(),
        );
        files.insert(
            "crates/alpha/README.md".to_string(),
            "# alpha\n[up](../..) [top](/README.md)".to_string(),
        );

        let findings = audit_doc_truth(&files, &DocTruthConfig::public_repo());
        assert!(
            findings
                .iter()
                .any(|f| f.rule_id == "DOC_MISSING_WORKSPACE_MEMBER" && f.message.contains("beta"))
        );
        assert!(
            findings
                .iter()
                .any(|f| f.rule_id == "DOC_BROKEN_RELATIVE_LINK"
                    && f.message.contains("docs/nope.md"))
        );
        assert!(
            !findings
                .iter()
                .any(|f| f.message.contains("crates/alpha") || f.message.contains("ignored"))
        );
        let broken = findings
            .iter()
            .filter(|f| f.rule_id == "DOC_BROKEN_RELATIVE_LINK")
            .count();
        assert_eq!(broken, 1, "{findings:?}");
    }

    #[test]
    fn template_residue_checked_unless_template_repo() {
        let mut files = BTreeMap::new();
        files.insert(
            "README.md".to_string(),
            "# My App\nBuilt from efficient-egui-template.\n".to_string(),
        );
        files.insert(
            "crates/desktop/Cargo.toml".to_string(),
            "[package]\nname = \"desktop\"\ndescription = \"Native desktop runner for the Serverless & Desktop Template\"\n"
                .to_string(),
        );

        let app_findings = audit_doc_truth(&files, &DocTruthConfig::public_repo());
        assert_eq!(app_findings.len(), 2);
        assert!(
            app_findings
                .iter()
                .all(|f| f.rule_id == "DOC_TEMPLATE_RESIDUE")
        );

        let tmpl_findings = audit_doc_truth(&files, &DocTruthConfig::template_repo());
        assert!(tmpl_findings.is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn spodeian_core_passes_doc_truth_audit() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let mut files = BTreeMap::new();
        for name in [
            "Cargo.toml",
            "README.md",
            "LICENSE-APACHE",
            "LICENSE-MIT",
            "CHANGELOG.md",
            "tools/ci-steps.sh",
            "vendor/webauthn-rs-core/PATCH.md",
        ] {
            let p = root.join(name);
            if let Ok(text) = std::fs::read_to_string(&p) {
                files.insert(name.to_string(), text);
            }
        }
        if let Ok(entries) = std::fs::read_dir(root.join("crates")) {
            for entry in entries.flatten() {
                let crate_dir = entry.path();
                let cname = entry.file_name().to_string_lossy().into_owned();
                for f in ["Cargo.toml", "README.md"] {
                    let p = crate_dir.join(f);
                    if let Ok(text) = std::fs::read_to_string(&p) {
                        files.insert(format!("crates/{cname}/{f}"), text);
                    }
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir(root.join("docs")) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("md")
                    && let Ok(text) = std::fs::read_to_string(&p)
                {
                    let fname = entry.file_name().to_string_lossy().into_owned();
                    files.insert(format!("docs/{fname}"), text);
                }
            }
        }
        let findings = audit_doc_truth(&files, &DocTruthConfig::public_repo());
        assert!(
            findings.is_empty(),
            "spodeian-core doc-truth findings: {findings:#?}"
        );
    }
}
