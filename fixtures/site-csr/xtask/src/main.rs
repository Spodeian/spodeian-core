//! The CSR fixture's `xtask`.

use std::path::Path;
use std::process::ExitCode;

use shared::SITE;
use spodeian_site::build::finalise::default_page_html;
use spodeian_site::build::xtask::{XtaskConfig, main_with};

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    match main_with(&XtaskConfig::new(&root, &SITE, &[]), |page| {
        Ok(default_page_html(&SITE, page))
    }) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
