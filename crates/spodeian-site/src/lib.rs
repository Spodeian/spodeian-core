//! The site kit (`spodeian-site`): one `const` manifest per project.
//!
//! **Stability: Experimental**
//!
//! **Contexts: const | build | browser | worker | native**
//!
//! **Tier:** 1 without the default `std` feature: the manifest, validation, preference scripts,
//! icons and content guard need only `alloc`. `rt`, `client`, `server`, `web` and `build` need `std`.
#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

extern crate alloc;

#[cfg(feature = "build")]
pub mod build;
#[cfg(feature = "client")]
pub mod client;
#[cfg(feature = "std")]
mod error;
#[cfg(feature = "std")]
pub use error::SiteError;
pub mod guard;
pub mod icons;
pub mod manifest;
pub mod prefs;
#[cfg(feature = "std")]
pub mod rt;
#[cfg(feature = "server")]
pub mod server;
mod validate;

/// Browser code that removes an account's local data (`forgetAccount`, an ES module), and
/// guards every write of it (`saveForAccount`), for pages that inline it, such as the sign-in
/// components.
pub const FORGET_ACCOUNT_JS: &str = include_str!("forget.js");
/// Browser code that lazily loads an embedded egui surface and lets Tab/Escape leave it.
/// Replace `NAME` with the surface name before embedding in an inline `<script type="module">`.
pub const SURFACE_LOADER_JS: &str = include_str!("surface.js");
#[cfg(feature = "web")]
pub mod web;
