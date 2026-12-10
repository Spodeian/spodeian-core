//! Compile-time checks of a [`SiteManifest`](crate::manifest::SiteManifest).

use crate::manifest::{Auth, Method, Mount, Nav, SiteManifest, Trust};

impl SiteManifest {
    /// Checks everything that can be checked from consts. Add
    /// `const _: () = SITE.validate();` so a broken manifest doesn't compile.
    ///
    /// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
    ///
    /// # Panics
    /// Panics (at compile time, in a `const`) naming the first broken rule and the entry:
    /// duplicate page or route ids and paths; a page path without `/`; no `/` page; an alias that is
    /// malformed, repeated or a page's path; a
    /// description outside 50–160 characters; a `Primary` page with no `nav_label`; a draft
    /// page when built with `--cfg spodeian_production`; an egui surface mounted on a page's
    /// path; a route with no `Trust` reason, a `GET` justified only by `SharedWrite`, or a
    /// `Private` route open to the public.
    pub const fn validate(&self) {
        let mut has_root = false;
        let mut i = 0;
        while i < self.pages.len() {
            let page = &self.pages[i];
            if !matches!(page.path.as_bytes(), [b'/', ..]) {
                fail("page path must start with '/': ", page.id);
            }
            has_root |= same(page.path, "/");
            // Each alias becomes a `_redirects` line, which wins over the page files.
            let mut a = 0;
            while a < page.aliases.len() {
                let alias = page.aliases[a];
                if !is_path(alias) {
                    fail("alias must start with '/' and have no spaces: ", page.id);
                }
                let mut j = 0;
                while j < self.pages.len() {
                    let other = &self.pages[j];
                    if same(alias, other.path) {
                        fail("alias is a page's path: ", alias);
                    }
                    let mut k = if j == i { a + 1 } else { 0 };
                    while j >= i && k < other.aliases.len() {
                        if same(alias, other.aliases[k]) {
                            fail("duplicate alias: ", alias);
                        }
                        k += 1;
                    }
                    j += 1;
                }
                a += 1;
            }
            let len = chars(page.description);
            if len < 50 || len > 160 {
                fail("page description must be 50-160 characters: ", page.id);
            }
            if matches!(page.nav, Nav::Primary) && page.nav_label.is_empty() {
                fail("Primary page needs a nav_label: ", page.id);
            }
            if cfg!(spodeian_production) && page.draft {
                fail("draft page in a production build: ", page.id);
            }
            let mut j = i + 1;
            while j < self.pages.len() {
                if same(page.id, self.pages[j].id) {
                    fail("duplicate page id: ", page.id);
                }
                if same(page.path, self.pages[j].path) {
                    fail("duplicate page path: ", page.path);
                }
                j += 1;
            }
            let mut s = 0;
            while s < self.egui.len() {
                if let Mount::Page(path) = self.egui[s].mount
                    && same(path, page.path)
                {
                    fail("egui surface mounted on a page's path: ", path);
                }
                s += 1;
            }
            i += 1;
        }
        if !has_root {
            fail("no page has the path '/': ", self.id);
        }

        let mut i = 0;
        while i < self.api.len() {
            let route = &self.api[i];
            if route.why.is_empty() {
                fail("API route has no Trust reason: ", route.id);
            }
            let mut shared_write_only = true;
            let mut private = false;
            let mut w = 0;
            while w < route.why.len() {
                shared_write_only &= matches!(route.why[w], Trust::SharedWrite);
                private |= matches!(route.why[w], Trust::Private);
                w += 1;
            }
            if shared_write_only && matches!(route.method, Method::Get) {
                fail("GET route justified only by SharedWrite: ", route.id);
            }
            if private && matches!(route.auth, Auth::Public) {
                fail("Private route must not be Auth::Public: ", route.id);
            }
            let mut j = i + 1;
            while j < self.api.len() {
                if same(route.id, self.api[j].id) {
                    fail("duplicate API route id: ", route.id);
                }
                if route.method as u8 == self.api[j].method as u8
                    && same(route.path, self.api[j].path)
                {
                    fail("duplicate API method and path: ", route.path);
                }
                j += 1;
            }
            i += 1;
        }
    }
}

/// Starts with `/` and has no space or control character.
const fn is_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] <= b' ' {
            return false;
        }
        i += 1;
    }
    matches!(bytes, [b'/', ..])
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Characters, not bytes: counts every byte that doesn't continue a UTF-8 sequence.
const fn chars(s: &str) -> usize {
    let bytes = s.as_bytes();
    let (mut i, mut n) = (0, 0);
    while i < bytes.len() {
        if bytes[i] & 0xC0 != 0x80 {
            n += 1;
        }
        i += 1;
    }
    n
}

/// `panic!` takes only one string in a const, so join the two parts by hand.
const fn fail(what: &str, which: &str) -> ! {
    let mut buf = [0u8; 256];
    let mut n = 0;
    let parts = [what.as_bytes(), which.as_bytes()];
    let mut p = 0;
    while p < parts.len() {
        let mut i = 0;
        while i < parts[p].len() && n < buf.len() {
            buf[n] = parts[p][i];
            n += 1;
            i += 1;
        }
        p += 1;
    }
    match core::str::from_utf8(buf.split_at(n).0) {
        Ok(message) => panic!("{}", message),
        // Only if truncation split a character.
        Err(_) => panic!("{}", what),
    }
}

#[cfg(test)]
mod tests {
    use crate::manifest::{PageDef, SiteManifest, page};

    const DESCRIPTION: &str = "A description that is comfortably longer than fifty characters.";

    #[test]
    #[should_panic(expected = "alias is a page's path")]
    fn an_alias_may_not_shadow_a_page() {
        const PAGES: &[PageDef] = &[page("home", "/", "Home", DESCRIPTION).aliases(&["/"])];
        SiteManifest {
            pages: PAGES,
            ..SiteManifest::DEFAULTS
        }
        .validate();
    }

    #[test]
    #[should_panic(expected = "duplicate alias")]
    fn an_alias_is_used_once() {
        const PAGES: &[PageDef] = &[
            page("home", "/", "Home", DESCRIPTION).aliases(&["/old"]),
            page("b", "/b", "B", DESCRIPTION).aliases(&["/old"]),
        ];
        SiteManifest {
            pages: PAGES,
            ..SiteManifest::DEFAULTS
        }
        .validate();
    }
}
