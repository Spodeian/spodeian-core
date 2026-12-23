//! The icons both client sites draw: 24×24 line icons in the current text colour.
//!
//! **Stability: Experimental**
//!
//! **Contexts: const | build | browser | worker | native**

use alloc::{format, string::String};
/// One icon.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    any(feature = "build", feature = "client", feature = "server"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub enum Icon {
    /// Shield with checkmark icon.
    Shield,
    /// Brain / psychological care icon.
    Brain,
    /// Heart icon.
    Heart,
    /// Briefcase icon.
    Briefcase,
    /// Single user icon.
    User,
    /// Multiple users icon.
    Users,
    /// Map pin location icon.
    Location,
    /// Telephone handset icon.
    Phone,
    /// Envelope / email icon.
    Mail,
    /// Calendar booking icon.
    Calendar,
    /// Clock hours icon.
    Clock,
    /// Parking access icon.
    Parking,
    /// Checkmark icon.
    Check,
    /// Chevron right icon.
    ChevronRight,
    /// External link icon.
    ExternalLink,
    /// Plant / growth icon.
    Plant,
    /// Sparkles / Telehealth icon.
    Sparkles,
    /// Typography icon.
    Font,
    /// Confidentiality padlock icon.
    Lock,
    /// Graduation / qualifications icon.
    Graduation,
    /// Credit card / Medicare rebate icon.
    CreditCard,
    /// Clipboard / copy icon.
    Copy,
    /// Printer icon.
    Printer,
}

impl Icon {
    /// The `viewBox` every icon is drawn in.
    pub const VIEW_BOX: &str = "0 0 24 24";

    /// Every icon.
    pub const ALL: &[Self] = &[
        Self::Shield,
        Self::Brain,
        Self::Heart,
        Self::Briefcase,
        Self::User,
        Self::Users,
        Self::Location,
        Self::Phone,
        Self::Mail,
        Self::Calendar,
        Self::Clock,
        Self::Parking,
        Self::Check,
        Self::ChevronRight,
        Self::ExternalLink,
        Self::Plant,
        Self::Sparkles,
        Self::Font,
        Self::Lock,
        Self::Graduation,
        Self::CreditCard,
        Self::Copy,
        Self::Printer,
    ];

    /// The elements that go inside the `<svg>`.
    #[must_use]
    pub const fn body(self) -> &'static str {
        match self {
            Self::Shield => {
                r#"<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/><path d="m9 12 2 2 4-4"/>"#
            }
            Self::Brain => {
                r#"<path d="M9.5 2A2.5 2.5 0 0 1 12 4.5v15a2.5 2.5 0 0 1-4.96.44 2.5 2.5 0 0 1-2.96-3.08 3 3 0 0 1-.34-5.58 2.5 2.5 0 0 1 1.32-4.24 2.5 2.5 0 0 1 4.44-5.04z"/><path d="M14.5 2A2.5 2.5 0 0 0 12 4.5v15a2.5 2.5 0 0 0 4.96.44 2.5 2.5 0 0 0 2.96-3.08 3 3 0 0 0 .34-5.58 2.5 2.5 0 0 0-1.32-4.24 2.5 2.5 0 0 0-4.44-5.04z"/>"#
            }
            Self::Heart => {
                r#"<path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/>"#
            }
            Self::Briefcase => {
                r#"<rect width="20" height="14" x="2" y="7" rx="2"/><path d="M16 21V5a2 2 0 0 0-2-2h-4a2 2 0 0 0-2 2v16"/>"#
            }
            Self::User => {
                r#"<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>"#
            }
            Self::Users => {
                r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>"#
            }
            Self::Location => {
                r#"<path d="M20 10c0 4.993-5.539 10.193-7.399 11.799a1 1 0 0 1-1.202 0C9.539 20.193 4 14.993 4 10a8 8 0 0 1 16 0"/><circle cx="12" cy="10" r="3"/>"#
            }
            Self::Phone => {
                r#"<path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6 19.79 19.79 0 0 1-3.07-8.67A2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72 12.84 12.84 0 0 0 .7 2.81 2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45 12.84 12.84 0 0 0 2.81.7A2 2 0 0 1 22 16.92z"/>"#
            }
            Self::Mail => {
                r#"<rect width="20" height="16" x="2" y="4" rx="2"/><path d="m22 7-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7"/>"#
            }
            Self::Calendar => {
                r#"<path d="M8 2v4"/><path d="M16 2v4"/><rect width="18" height="18" x="3" y="4" rx="2"/><path d="M3 10h18"/>"#
            }
            Self::Clock => {
                r#"<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>"#
            }
            Self::Parking => {
                r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 17V7h4a3 3 0 0 1 0 6H9"/>"#
            }
            Self::Check => r#"<polyline points="20 6 9 17 4 12"/>"#,
            Self::ChevronRight => r#"<path d="m9 18 6-6-6-6"/>"#,
            Self::ExternalLink => {
                r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
            }
            Self::Plant => {
                r#"<path d="M12 10a6 6 0 0 0-6-6H3v2a6 6 0 0 0 6 6h3"/><path d="M12 14a6 6 0 0 1 6-6h3v2a6 6 0 0 1-6 6h-3"/><path d="M12 22V8"/>"#
            }
            Self::Sparkles => {
                r#"<path d="m12 3-1.912 5.813a2 2 0 0 1-1.275 1.275L3 12l5.813 1.912a2 2 0 0 1 1.275 1.275L12 21l1.912-5.813a2 2 0 0 1 1.275-1.275L21 12l-5.813-1.912a2 2 0 0 1-1.275-1.275L12 3Z"/>"#
            }
            Self::Font => {
                r#"<polyline points="4 7 4 4 20 4 20 7"/><line x1="9" x2="15" y1="20" y2="20"/><line x1="12" x2="12" y1="4" y2="20"/>"#
            }
            Self::Lock => {
                r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#
            }
            Self::Graduation => {
                r#"<path d="M22 10v6M2 10l10-5 10 5-10 5z"/><path d="M6 12v5c3 3 9 3 12 0v-5"/>"#
            }
            Self::CreditCard => {
                r#"<rect width="20" height="14" x="2" y="5" rx="2"/><line x1="2" x2="22" y1="10" y2="10"/>"#
            }
            Self::Copy => {
                r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
            }
            Self::Printer => {
                r#"<polyline points="6 9 6 2 18 2 18 9"/><path d="M6 18H4a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-2"/><rect width="12" height="8" x="6" y="14"/>"#
            }
        }
    }

    /// Line thickness; a few small marks are drawn heavier.
    #[must_use]
    pub const fn stroke_width(self) -> &'static str {
        match self {
            Self::Check | Self::ChevronRight => "2",
            _ => "1.75",
        }
    }

    /// A whole `<svg>` element, hidden from assistive technology: the text beside an icon
    /// carries its meaning. `class` must be a trusted constant; it is not escaped.
    #[must_use]
    pub fn svg(self, class: &'static str) -> String {
        format!(
            "<svg class=\"{class}\" viewBox=\"{}\" fill=\"none\" stroke=\"currentColor\" \
             stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" \
             aria-hidden=\"true\">{}</svg>",
            Self::VIEW_BOX,
            self.stroke_width(),
            self.body()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Icon;

    #[test]
    fn every_icon_draws_something() {
        assert_eq!(Icon::ALL.len(), 23);
        for icon in Icon::ALL {
            let svg = icon.svg("icon-svg");
            assert!(
                icon.body().starts_with('<') && icon.body().ends_with("/>"),
                "{icon:?}"
            );
            assert!(svg.starts_with("<svg class=\"icon-svg\"") && svg.ends_with("/></svg>"));
        }
    }
}
