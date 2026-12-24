//! Published files (plan §15.9): what a trusted write makes public is stored as files, and
//! one generic route serves them. The Worker never renders a public page.
//!
//! [`Router::serve`](super::Router::serve) answers `GET` and `HEAD` under a path prefix from a
//! [`PublishStore`], with no business logic. [`fill`] turns the build's page template into the
//! HTML file for one page.
//!
//! **Stability: Experimental** · **Contexts: build | worker | native**

use crate::SiteError;
use std::{cell::RefCell, collections::BTreeMap};

use super::LocalFuture;

/// One published file.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    /// The bytes.
    pub body: Vec<u8>,
    /// Its `Content-Type`, such as `application/json`.
    pub content_type: String,
}

/// Where published files live: R2 in a Worker (`R2Published`), memory in tests.
///
/// Keys are paths such as `/u/alice`, as the browser asks for them.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait PublishStore {
    /// The file at `key`.
    fn get<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Result<Option<Published>, SiteError>>;
    /// Writes (or replaces) the file at `key`.
    fn put<'a>(&'a self, key: &'a str, file: Published) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Removes the file at `key`; nothing if there is none.
    fn delete<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Every key that starts with `prefix`, in order.
    fn list<'a>(&'a self, prefix: &'a str) -> LocalFuture<'a, Result<Vec<String>, SiteError>>;
}

impl<T: PublishStore> PublishStore for std::rc::Rc<T> {
    fn get<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Result<Option<Published>, SiteError>> {
        (**self).get(key)
    }

    fn put<'a>(&'a self, key: &'a str, file: Published) -> LocalFuture<'a, Result<(), SiteError>> {
        (**self).put(key, file)
    }

    fn delete<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        (**self).delete(key)
    }

    fn list<'a>(&'a self, prefix: &'a str) -> LocalFuture<'a, Result<Vec<String>, SiteError>> {
        (**self).list(prefix)
    }
}

/// Published files in memory.
///
/// **Stability: Experimental** · **Contexts: build | native**
#[derive(Debug, Default)]
pub struct MemoryPublished(RefCell<BTreeMap<String, Published>>, std::cell::Cell<bool>);

impl MemoryPublished {
    /// Makes the next `delete` fail once, to test retries.
    pub fn fail_next_delete(&self) {
        self.1.set(true);
    }

    /// The keys now published, in order.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.0.borrow().keys().cloned().collect()
    }
}

impl PublishStore for MemoryPublished {
    fn get<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Result<Option<Published>, SiteError>> {
        Box::pin(async move { Ok(self.0.borrow().get(key).cloned()) })
    }

    fn put<'a>(&'a self, key: &'a str, file: Published) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            self.0.borrow_mut().insert(key.to_string(), file);
            Ok(())
        })
    }

    fn delete<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            if self.1.replace(false) {
                return Err(SiteError::backend("store unavailable"));
            }
            self.0.borrow_mut().remove(key);
            Ok(())
        })
    }

    fn list<'a>(&'a self, prefix: &'a str) -> LocalFuture<'a, Result<Vec<String>, SiteError>> {
        Box::pin(async move {
            Ok(self
                .0
                .borrow()
                .keys()
                .filter(|k| k.starts_with(prefix))
                .cloned()
                .collect())
        })
    }
}

/// Whether `path` is one this module will look up: only the characters a published path can
/// hold, with no `..` and no empty segment, so a request cannot reach another key.
#[must_use]
pub fn safe_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 200
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
        && path
            .split('/')
            .skip(1)
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

/// What goes into a page template.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, Copy)]
pub struct PageFields<'a> {
    /// `<title>` and `og:title`.
    pub title: &'a str,
    /// The meta and `og:description` text.
    pub description: &'a str,
    /// The page's absolute address.
    pub canonical: &'a str,
    /// Text for `<noscript>`, so a reader without JavaScript still gets the content.
    pub noscript: &'a str,
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Fills `{{title}}`, `{{description}}`, `{{canonical}}` and `{{noscript}}` in the build's page
/// template with HTML-escaped text. It is string filling in one pass, so a value that
/// contains `{{…}}` is not filled again.
#[must_use]
pub fn fill(template: &str, fields: &PageFields<'_>) -> String {
    let mut out = String::with_capacity(template.len() + 256);
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        match &after[..end] {
            "title" => out.push_str(&escape(fields.title)),
            "description" => out.push_str(&escape(fields.description)),
            "canonical" => out.push_str(&escape(fields.canonical)),
            "noscript" => out.push_str(&escape(fields.noscript)),
            other => {
                out.push_str("{{");
                out.push_str(other);
                out.push_str("}}");
            }
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(target_arch = "wasm32")]
pub use r2::R2Published;

#[cfg(target_arch = "wasm32")]
mod r2 {
    use super::{LocalFuture, PublishStore, Published};
    use crate::SiteError;
    use worker::{Bucket, HttpMetadata};

    /// Published files in an R2 bucket. A key `/u/alice` is the object `u/alice`.
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub struct R2Published(pub Bucket);

    fn object(key: &str) -> &str {
        key.trim_start_matches('/')
    }

    fn text(error: worker::Error) -> SiteError {
        worker::console_error!("publish: {error}");
        SiteError::backend(error)
    }

    impl PublishStore for R2Published {
        fn get<'a>(
            &'a self,
            key: &'a str,
        ) -> LocalFuture<'a, Result<Option<Published>, SiteError>> {
            Box::pin(async move {
                let Some(found) = self.0.get(object(key)).execute().await.map_err(text)? else {
                    return Ok(None);
                };
                let content_type = found
                    .http_metadata()
                    .content_type
                    .unwrap_or_else(|| "application/octet-stream".into());
                let body = match found.body() {
                    Some(body) => body.bytes().await.map_err(text)?,
                    None => Vec::new(),
                };
                Ok(Some(Published { body, content_type }))
            })
        }

        fn put<'a>(
            &'a self,
            key: &'a str,
            file: Published,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async move {
                let metadata = HttpMetadata {
                    content_type: Some(file.content_type),
                    ..HttpMetadata::default()
                };
                self.0
                    .put(object(key), file.body)
                    .http_metadata(metadata)
                    .execute()
                    .await
                    .map(|_| ())
                    .map_err(text)
            })
        }

        fn delete<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async move { self.0.delete(object(key)).await.map_err(text) })
        }

        fn list<'a>(&'a self, prefix: &'a str) -> LocalFuture<'a, Result<Vec<String>, SiteError>> {
            Box::pin(async move {
                let mut keys = Vec::new();
                let mut cursor: Option<String> = None;
                loop {
                    let mut request = self.0.list().prefix(object(prefix));
                    if let Some(cursor) = &cursor {
                        request = request.cursor(cursor);
                    }
                    let page = request.execute().await.map_err(text)?;
                    keys.extend(page.objects().iter().map(|o| format!("/{}", o.key())));
                    match page.cursor() {
                        Some(next) if page.truncated() => cursor = Some(next),
                        _ => return Ok(keys),
                    }
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELDS: PageFields<'static> = PageFields {
        title: "Alice <b>& co</b>",
        description: "\"hi\" {{title}}",
        canonical: "https://x.test/u/alice",
        noscript: "bio",
    };

    #[test]
    fn filling_escapes_and_does_not_refill() {
        let page = fill(
            "<title>{{title}}</title><meta content=\"{{description}}\">{{noscript}}{{unknown}}{{",
            &FIELDS,
        );
        assert_eq!(
            page,
            "<title>Alice &lt;b&gt;&amp; co&lt;/b&gt;</title>\
             <meta content=\"&quot;hi&quot; {{title}}\">bio{{unknown}}{{"
        );
    }

    #[test]
    fn only_plain_paths_are_looked_up() {
        for good in ["/u/alice", "/data/u/alice.json", "/a-b_c/d.e"] {
            assert!(safe_path(good), "{good}");
        }
        for bad in [
            "",
            "u/alice",
            "/",
            "/u//alice",
            "/u/../x",
            "/u/./x",
            "/u/a b",
            "/u/%2e",
            "/u/é",
            "/u/alice/",
        ] {
            assert!(!safe_path(bad), "{bad}");
        }
    }
}
