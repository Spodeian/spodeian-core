//! `cargo spodeian-audit`: runs the `spodeian-audit` checks over a repository.
//!
//! It audits `--root` (the current directory) with the config file from `--config`, which
//! defaults to `<root>/spodeian-audit.toml`. If that default file does not exist, the built-in
//! commercial defaults are used; a file named with `--config` must load, or the audit fails.
//! `--doc-truth <public|private|template>` checks the documentation instead and ignores the config.
//! It exits with failure when there is an error-level finding or the audit cannot run.
//! On `wasm32` it only prints the usage.

#![forbid(unsafe_code)]
// A command-line tool: what it prints is its output.
#![allow(clippy::print_stdout, clippy::print_stderr)]

#[cfg(not(target_arch = "wasm32"))]
use spodeian_audit::{
    AuditConfig, AuditFinding, DocTruthConfig, FindingSeverity, audit_doc_truth_workspace,
    audit_workspace,
};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::process::ExitCode;

/// Prints the usage text.
fn print_help() {
    println!(
        "cargo-spodeian-audit — Static Spodeian Ecosystem & Business Practice Auditor\n\
         \nUSAGE:\n  cargo spodeian-audit [--root <DIR>] [--config <spodeian-audit.toml>]\n\
         \x20 cargo spodeian-audit --doc-truth <public|private|template> [--root <DIR>]\n"
    );
}

/// Prints each finding to standard error with its severity, rule, path and message.
#[cfg(not(target_arch = "wasm32"))]
fn print_findings(findings: &[AuditFinding]) {
    for f in findings {
        let tag = match f.severity {
            FindingSeverity::Error => "ERROR",
            FindingSeverity::Warning => "WARN",
        };
        eprintln!("[{tag}] {} ({}): {}", f.rule_id, f.path, f.message);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> ExitCode {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|a| a == "spodeian-audit") {
        let _ = args.next();
    }

    let mut root = PathBuf::from(".");
    let mut config_path: Option<PathBuf> = None;

    let mut doc_truth: Option<DocTruthConfig> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            "--doc-truth" => {
                doc_truth = Some(match args.next().as_deref() {
                    Some("public") => DocTruthConfig::public_repo(),
                    Some("private") => DocTruthConfig::private_repo(),
                    Some("template") => DocTruthConfig::template_repo(),
                    _ => {
                        eprintln!("error: --doc-truth takes public, private or template");
                        return ExitCode::FAILURE;
                    }
                });
            }
            "--root" => {
                let Some(val) = args.next() else {
                    eprintln!("error: --root requires a directory path");
                    return ExitCode::FAILURE;
                };
                root = PathBuf::from(val);
            }
            "--config" => {
                let Some(val) = args.next() else {
                    eprintln!("error: --config requires a file path");
                    return ExitCode::FAILURE;
                };
                config_path = Some(PathBuf::from(val));
            }
            other => {
                eprintln!("unknown argument: {other}");
                print_help();
                return ExitCode::FAILURE;
            }
        }
    }

    if let Some(config) = doc_truth {
        return match audit_doc_truth_workspace(&root, &config) {
            Ok(findings) => {
                print_findings(&findings);
                if findings
                    .iter()
                    .any(|f| f.severity == FindingSeverity::Error)
                {
                    ExitCode::FAILURE
                } else {
                    println!("spodeian-audit: documentation PASS");
                    ExitCode::SUCCESS
                }
            }
            Err(e) => {
                eprintln!("spodeian-audit failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    // A named file must load; only the implicit one may be missing.
    let named = config_path.is_some();
    let cfg_path = config_path.unwrap_or_else(|| root.join("spodeian-audit.toml"));
    let config = if named || cfg_path.exists() {
        match std::fs::read_to_string(&cfg_path)
            .map_err(spodeian_audit::AuditError::from)
            .and_then(|s| AuditConfig::from_toml_str(&s))
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("failed to load {}: {e}", cfg_path.display());
                return ExitCode::FAILURE;
            }
        }
    } else {
        AuditConfig::commercial_default()
    };

    match audit_workspace(&root, &config) {
        Ok(report) => {
            println!(
                "spodeian-audit: scanned {} files under scope {:?}",
                report.files_scanned, report.scope
            );
            print_findings(&report.findings);
            if report.passed() {
                println!("spodeian-audit: PASS (0 errors)");
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("spodeian-audit failed: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() -> ExitCode {
    print_help();
    ExitCode::SUCCESS
}
