//! Runs the `cargo-spodeian-audit` binary.
#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;
use std::process::{Command, Output};

fn audit(root: &Path, extra: &[&str]) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_cargo-spodeian-audit"))
        .arg("--root")
        .arg(root)
        .args(extra)
        .output()
}

#[test]
fn a_named_config_must_exist_but_the_implicit_one_need_not() -> std::io::Result<()> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("audit-config");
    std::fs::create_dir_all(&root)?;

    let missing = root.join("mistyped.toml");
    let named = audit(&root, &["--config", &missing.to_string_lossy()])?;
    let stderr = String::from_utf8_lossy(&named.stderr);
    assert!(!named.status.success());
    assert!(stderr.contains("failed to load"), "{stderr}");

    // An empty root still fails the default rules, so only the config handling is checked.
    let implicit = audit(&root, &[])?;
    let stdout = String::from_utf8_lossy(&implicit.stdout);
    assert!(stdout.contains("scanned 0 files"), "{stdout}");
    Ok(())
}
