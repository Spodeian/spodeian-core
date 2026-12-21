//! Build-time tooling, called by a project's `xtask`. Needs the `build` feature.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build**

mod deploy;
pub mod finalise;
pub mod html;
mod launch;
pub mod pipeline;
pub mod xtask;
