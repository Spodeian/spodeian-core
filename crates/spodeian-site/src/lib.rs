//! The site kit (`spodeian-site`): one `const` manifest per project.
//!
//! **Stability: Experimental**
//!
//! **Contexts: const | build | browser | worker | native**
#![deny(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(feature = "build")]
pub mod build;
#[cfg(feature = "client")]
pub mod client;
pub mod guard;
pub mod icons;
pub mod manifest;
pub mod prefs;
pub mod rt;
#[cfg(feature = "server")]
pub mod server;
mod validate;
#[cfg(feature = "web")]
pub mod web;
