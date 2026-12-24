//! Keeps placeholder, filler and forbidden text out of a site.
//!
//! These functions work on strings; reading files is the build pipeline's job.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | browser | worker | native**

pub use crate::manifest::{Allow, GuardRules};
use alloc::{string::String, string::ToString, vec::Vec};

/// Attribute that draft markers put on their wrapper element.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
pub const PLACEHOLDER_ATTR: &str = "data-spodeian-placeholder";

/// Never real copy, so it fails the build. Like all filler, matched case-insensitively as
/// whole words.
const BROKEN: &[&str] = &["lorem", "ipsum", "dolor sit amet", "{{", "{%"];

/// Usually filler but sometimes real wording ("Please provide your name", a to-do app, an
/// input hint such as `you@example.com`), so it only warns.
const SUSPECT: &[&str] = &[
    "todo",
    "tbd",
    "fixme",
    "xxx",
    "example.com",
    "example.org",
    "@example.",
    "0400 000 000",
    "00 0000 0000",
    "your name",
    "company name",
    "jane doe",
    "john doe",
    "123 main st",
];

/// Scheduler and social home pages: fine with an account path, probably filler without one,
/// so a warning.
const BARE_HOMEPAGES: &[&str] = &[
    "https://cal.com",
    "https://calendly.com",
    "https://facebook.com",
];

/// How much a [`Finding`] matters.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Fails the build.
    Error,
    /// Reported only: it may well be real wording.
    Warning,
}

/// A filler or forbidden term found in a text.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The term that matched.
    pub pattern: &'static str,
    /// Whether it fails the build.
    pub severity: Severity,
    /// `Some(reason)` when [`GuardRules::allow`] lets it through here; print it, don't fail.
    pub allowed: Option<&'static str>,
}

/// Finds forbidden terms (anywhere, even inside words), the built-in filler, the project's
/// `deny_patterns` and bare home-page links in `text`. The project's own terms and text that
/// is never real copy are errors; the rest are warnings. `location` is the file or const id
/// that [`GuardRules::allow`] entries refer to.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn check_text(text: &str, location: &str, rules: &GuardRules) -> Vec<Finding> {
    let mut lowered_text = None;
    let words = |patterns: &'static [&'static str], lowered: &mut Option<String>| {
        patterns
            .iter()
            .filter(|pattern| has_word_ci(text, pattern, lowered))
            .copied()
            .collect::<Vec<_>>()
    };
    let mut errors: Vec<(&'static str, Severity)> = rules
        .forbidden
        .iter()
        .filter(|term| contains_ci(text, term, &mut lowered_text))
        .map(|&pattern| (pattern, Severity::Error))
        .collect();
    for pattern in words(BROKEN, &mut lowered_text)
        .into_iter()
        .chain(words(rules.deny_patterns, &mut lowered_text))
    {
        errors.push((pattern, Severity::Error));
    }
    let warnings = words(SUSPECT, &mut lowered_text)
        .into_iter()
        .chain(
            BARE_HOMEPAGES
                .iter()
                .filter(|url| has_bare_url_ci(text, url))
                .copied(),
        )
        .map(|pattern| (pattern, Severity::Warning));
    errors
        .into_iter()
        .chain(warnings)
        .map(|(pattern, severity)| Finding {
            pattern,
            severity,
            allowed: rules
                .allow
                .iter()
                .find(|a| a.location == location && a.pattern.eq_ignore_ascii_case(pattern))
                .map(|a| a.reason),
        })
        .collect()
}

/// The required terms that none of `texts` contains (case-insensitive).
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn missing_required<'a>(
    texts: impl IntoIterator<Item = &'a str>,
    rules: &GuardRules,
) -> Vec<&'static str> {
    let mut missing = rules.required.to_vec();
    for text in texts {
        let mut lowered = None;
        missing.retain(|term| !contains_ci(text, term, &mut lowered));
    }
    missing
}

fn find_ascii_ci_from(haystack: &str, needle: &str, start: usize) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || start + n.len() > h.len() {
        return None;
    }
    (start..=h.len() - n.len())
        .find(|&i| haystack.is_char_boundary(i) && h[i..i + n.len()].eq_ignore_ascii_case(n))
}

fn contains_ci(haystack: &str, needle: &str, lowered_haystack: &mut Option<String>) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.is_ascii() {
        return find_ascii_ci_from(haystack, needle, 0).is_some();
    }
    let lower = lowered_haystack.get_or_insert_with(|| haystack.to_lowercase());
    lower.contains(&needle.to_lowercase())
}

/// `needle` in `haystack`, not inside a longer word ("todo" is not in "mastodon").
fn has_word_ci(haystack: &str, needle: &str, lowered_haystack: &mut Option<String>) -> bool {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    if needle.is_empty() {
        return false;
    }
    if needle.is_ascii() {
        let joined_before_needed = word(needle.chars().next());
        let joined_after_needed = word(needle.chars().next_back());
        let mut pos = 0;
        while let Some(at) = find_ascii_ci_from(haystack, needle, pos) {
            let joined_before = joined_before_needed && word(haystack[..at].chars().next_back());
            let joined_after =
                joined_after_needed && word(haystack[at + needle.len()..].chars().next());
            if !joined_before && !joined_after {
                return true;
            }
            pos = at + 1;
        }
        return false;
    }
    let lower = lowered_haystack.get_or_insert_with(|| haystack.to_lowercase());
    let needle_lower = needle.to_lowercase();
    lower.match_indices(&needle_lower).any(|(at, _)| {
        let joined_before =
            word(needle_lower.chars().next()) && word(lower[..at].chars().next_back());
        let joined_after = word(needle_lower.chars().next_back())
            && word(lower[at + needle_lower.len()..].chars().next());
        !joined_before && !joined_after
    })
}

fn has_bare_url_ci(haystack: &str, url: &str) -> bool {
    let mut pos = 0;
    while let Some(at) = find_ascii_ci_from(haystack, url, pos) {
        let rest = &haystack[at + url.len()..];
        let rest = rest.strip_prefix('/').unwrap_or(rest);
        if rest
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || "\"'<)".contains(c))
        {
            return true;
        }
        pos = at + 1;
    }
    false
}

/// The labels of every [`PLACEHOLDER_ATTR`] in an HTML document.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn find_placeholders(html: &str) -> Vec<String> {
    const UNLABELLED: &str = "Unresolved placeholder";
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find(PLACEHOLDER_ATTR) {
        let after_attr = &rest[pos + PLACEHOLDER_ATTR.len()..];
        let Some(after_eq) = after_attr.trim_start().strip_prefix('=') else {
            // No value: a mention in a selector or script, not a draft wrapper.
            rest = after_attr;
            continue;
        };
        let after_eq = after_eq.trim_start();
        let Some(quote) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            found.push(UNLABELLED.to_string());
            rest = after_eq;
            continue;
        };
        let inner = &after_eq[1..];
        let Some(end) = inner.find(quote) else {
            found.push(UNLABELLED.to_string());
            break;
        };
        let label = inner[..end].trim();
        found.push(if label.is_empty() { UNLABELLED } else { label }.to_string());
        rest = &inner[end + 1..];
    }
    found
}

/// Every placeholder in `pages` (name and HTML), as `(name, label)`. A production build fails
/// if this isn't empty; a preview prints it.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn check_placeholders<'a>(
    pages: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<(&'a str, String)> {
    pages
        .into_iter()
        .flat_map(|(name, html)| find_placeholders(html).into_iter().map(move |l| (name, l)))
        .collect()
}

/// Adds `X-Robots-Tag: noindex, nofollow` under `/*` in a `_headers` file, once.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn apply_noindex_header(headers: &str) -> String {
    const TAG: &str = "  X-Robots-Tag: noindex, nofollow";
    if headers.contains("X-Robots-Tag:") {
        return headers.to_string();
    }
    let newline = if headers.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = String::with_capacity(headers.len() + 40);
    let mut inserted = false;
    for segment in headers.split_inclusive('\n') {
        out.push_str(segment);
        if !inserted && segment.trim() == "/*" {
            if !segment.ends_with('\n') {
                out.push_str(newline);
            }
            out.extend([TAG, newline]);
            inserted = true;
        }
    }
    if !inserted {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(newline);
        }
        out.extend(["/*", newline, TAG, newline]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patterns(text: &str, rules: &GuardRules) -> Vec<&'static str> {
        check_text(text, "here", rules)
            .into_iter()
            .map(|f| f.pattern)
            .collect()
    }

    /// Behaviour That Works' `test_strict_non_clinical_separation`.
    #[test]
    fn non_clinical_separation() {
        const RULES: GuardRules = GuardRules {
            forbidden: &[
                "psychologist",
                "ahpra",
                "maps",
                "medicare",
                "mhtp",
                "loubris",
                "leah dique",
                "halaxy",
                "psyba",
            ],
            ..GuardRules::NONE
        };
        assert_eq!(patterns("Book through HALAXY today", &RULES), ["halaxy"]);
        // Substrings count, as in the site's test.
        assert_eq!(patterns("Roadmaps", &RULES), ["maps"]);
        assert!(patterns("Workshops and coaching for teams", &RULES).is_empty());
    }

    /// The counselling site's "not monitored 24/7" tests.
    #[test]
    fn required_notice() {
        const RULES: GuardRules = GuardRules {
            required: &["not monitored 24/7"],
            ..GuardRules::NONE
        };
        assert!(missing_required(["Home", "Not monitored 24/7: call 000"], &RULES).is_empty());
        assert_eq!(
            missing_required(["Home", "Call us any time"], &RULES),
            ["not monitored 24/7"]
        );
    }

    #[test]
    fn filler_is_matched_as_whole_words() {
        let none = GuardRules::NONE;
        assert_eq!(patterns("TODO: write this", &none), ["todo"]);
        assert_eq!(patterns("mail me@example.net", &none), ["@example."]);
        assert_eq!(patterns("Hello {{ name }}", &none), ["{{"]);
        assert!(patterns("Mastodon, loremaster, counterexample.com", &none).is_empty());
        for bare in [
            "https://cal.com",
            "href=\"https://calendly.com/\"",
            "https://facebook.com now",
        ] {
            assert_eq!(patterns(bare, &none).len(), 1, "{bare}");
        }
        assert!(patterns("https://cal.com/pottery https://facebook.community", &none).is_empty());
    }

    #[test]
    fn only_what_can_never_be_real_copy_is_an_error() {
        const RULES: GuardRules = GuardRules {
            forbidden: &["medicare"],
            deny_patterns: &["coming soon"],
            ..GuardRules::NONE
        };
        let severities = |text| {
            check_text(text, "here", &RULES)
                .into_iter()
                .map(|f| f.severity)
                .collect::<Vec<_>>()
        };
        for text in ["Lorem", "{% if %}", "Medicare", "Coming soon"] {
            assert_eq!(severities(text), [Severity::Error], "{text}");
        }
        for text in [
            "Please provide your name",
            "YOUR NAME",
            "TODO",
            "you@example.com",
            "https://cal.com",
        ] {
            assert!(!severities(text).is_empty(), "{text}");
            assert!(
                severities(text).iter().all(|s| *s == Severity::Warning),
                "{text}"
            );
        }
    }

    #[test]
    fn allow_applies_only_to_its_location() {
        const RULES: GuardRules = GuardRules {
            deny_patterns: &["coming soon"],
            allow: &[Allow {
                pattern: "coming soon",
                location: "events",
                reason: "real wording",
            }],
            ..GuardRules::NONE
        };
        let allowed = |location| check_text("Coming soon", location, &RULES)[0].allowed;
        assert_eq!(allowed("events"), Some("real wording"));
        assert_eq!(allowed("home"), None);
    }

    /// The Behaviour That Works pre-renderer's placeholder check.
    #[test]
    fn placeholders() {
        let html = r#"<section data-spodeian-placeholder="Client testimonials pending"></section>
            <style>[data-spodeian-placeholder] {}</style><div data-spodeian-placeholder=x></div><p data-spodeian-placeholder=''></p>"#;
        assert_eq!(
            check_placeholders([
                ("index.html", html),
                ("about.html", "<p>fine</p>"),
                (
                    "broken.html",
                    r#"<div data-spodeian-placeholder="unclosed></div>"#
                ),
            ]),
            [
                ("index.html", "Client testimonials pending".to_string()),
                ("index.html", "Unresolved placeholder".to_string()),
                ("index.html", "Unresolved placeholder".to_string()),
                ("broken.html", "Unresolved placeholder".to_string()),
            ]
        );
    }

    /// Both sites' pre-renderers' noindex header.
    #[test]
    fn noindex_header_is_added_once() {
        let updated = apply_noindex_header("/*\n  X-Frame-Options: SAMEORIGIN\n");
        assert!(updated.starts_with("/*\n  X-Robots-Tag: noindex, nofollow\n  X-Frame-Options:"));
        assert_eq!(apply_noindex_header(&updated), updated);
        assert_eq!(
            apply_noindex_header("/*"),
            "/*\n  X-Robots-Tag: noindex, nofollow\n"
        );
        assert_eq!(
            apply_noindex_header("/api/*\r\n  A: b"),
            "/api/*\r\n  A: b\r\n/*\r\n  X-Robots-Tag: noindex, nofollow\r\n"
        );
    }

    #[test]
    fn case_insensitive_scan_handles_utf8_and_non_ascii_terms() {
        const RULES: GuardRules = GuardRules {
            forbidden: &["café"],
            ..GuardRules::NONE
        };
        assert_eq!(patterns("Café—TODO item", &RULES), ["café", "todo"]);
        assert!(patterns("naïve—mastodon", &RULES).is_empty());
    }
}
