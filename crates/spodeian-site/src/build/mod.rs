//! Build-time tooling, called by a project's `xtask`. Needs the `build` feature.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build**

// What the site pipeline prints is its output.
#![allow(clippy::print_stdout, clippy::print_stderr)]

mod deploy;
pub mod finalise;
pub mod html;
mod launch;
pub mod pipeline;
pub mod xtask;
