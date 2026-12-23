//! The crate's error type.
//!
//! **Stability: Experimental** · **Contexts: build | browser | worker | native**

use alloc::string::{String, ToString};

/// Why a store, an outside service or the runtime behind the site kit failed.
///
/// What a visitor is told is a problem built by the handler; this is what gets logged.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SiteError {
    /// A store or an outside service (database, bucket, mail, verification) failed.
    #[error("{0}")]
    Backend(String),
    /// The site is set up wrongly, such as an origin that is not a URL.
    #[error("configuration: {0}")]
    Config(String),
}

impl SiteError {
    /// A [`Self::Backend`] carrying the cause's message, for `map_err`.
    #[must_use]
    pub fn backend(cause: impl ToString) -> Self {
        Self::Backend(cause.to_string())
    }
}
