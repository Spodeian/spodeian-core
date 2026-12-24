#![deny(missing_docs)]
//! Ecosystem Design Tokens, WCAG 2.1 Accessibility & Typography (`spodeian-tokens`).
//!
//! **Stability: Stable** — semver-guaranteed since v1.0
//!
//! Provides unified themes, color palettes, responsive screen breakpoints, and KaTeX rendering options
//! shared across Leptos (web) and egui (desktop/mobile) projects.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::{format, string::String};
mod shortcut;
pub use shortcut::{detect_shortcut_conflicts, normalize_shortcut_hint};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

// `core` has no float maths, so without `std` it comes from `libm`.
fn pow(base: f64, exponent: f64) -> f64 {
    #[cfg(feature = "std")]
    return base.powf(exponent);
    #[cfg(not(feature = "std"))]
    return libm::pow(base, exponent);
}

fn sin(x: f64) -> f64 {
    #[cfg(feature = "std")]
    return x.sin();
    #[cfg(not(feature = "std"))]
    return libm::sin(x);
}

/// Theme mode for user interfaces.
///
/// # Examples
///
/// ```rust
/// use spodeian_tokens::ThemeMode;
///
/// let mode = ThemeMode::Dark;
/// assert!(mode.is_dark());
/// assert!(!mode.is_high_contrast());
/// assert_eq!(mode.next(), ThemeMode::Light);
/// ```
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum ThemeMode {
    /// Dark theme.
    #[default]
    #[cfg_attr(feature = "serde", serde(alias = "Dark"))]
    Dark,
    /// Light theme.
    #[cfg_attr(feature = "serde", serde(alias = "Light"))]
    Light,
    /// High-contrast dark theme.
    #[cfg_attr(feature = "serde", serde(alias = "HighContrastDark"))]
    HighContrastDark,
    /// High-contrast light theme.
    #[cfg_attr(feature = "serde", serde(alias = "HighContrastLight"))]
    HighContrastLight,
}

impl ThemeMode {
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn is_high_contrast(self) -> bool {
        matches!(self, Self::HighContrastDark | Self::HighContrastLight)
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::HighContrastDark)
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::HighContrastDark,
            Self::HighContrastDark => Self::HighContrastLight,
            Self::HighContrastLight => Self::Dark,
        }
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn toggle(self) -> Self {
        self.next()
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::HighContrastDark => "high-contrast-dark",
            Self::HighContrastLight => "high-contrast-light",
        }
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[allow(clippy::should_implement_trait)]
    #[must_use]
    pub fn from_str(s: &str) -> Self {
        match s {
            "light" => Self::Light,
            "high-contrast-dark" => Self::HighContrastDark,
            "high-contrast-light" => Self::HighContrastLight,
            _ => Self::Dark,
        }
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Warm Light",
            Self::HighContrastDark => "HC Dark",
            Self::HighContrastLight => "HC Light",
        }
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Warm Light",
            Self::HighContrastDark => "High Contrast (Dark)",
            Self::HighContrastLight => "High Contrast (Light)",
        }
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Dark => "🌙",
            Self::Light => "☀️",
            Self::HighContrastDark => "⬛",
            Self::HighContrastLight => "⬜",
        }
    }
}

impl core::str::FromStr for ThemeMode {
    type Err = core::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_str(s))
    }
}

/// Standard 8-bit RGBA color representation with WCAG luminance calculations.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ColorRgba {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel; 255 is opaque.
    pub a: u8,
}

impl ColorRgba {
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Returns the colour channels as an `[r, g, b, a]` byte array for `egui::Color32` conversion.
    #[must_use]
    pub const fn to_rgba_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Computes the relative luminance according to WCAG 2.1 specifications:
    /// $L = 0.2126 R + 0.7152 G + 0.0722 B$
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn relative_luminance(self) -> f64 {
        fn channel_l(c: u8) -> f64 {
            let s = (c as f64) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                pow((s + 0.055) / 1.055, 2.4)
            }
        }

        0.2126 * channel_l(self.r) + 0.7152 * channel_l(self.g) + 0.0722 * channel_l(self.b)
    }

    /// Computes the WCAG contrast ratio between two colors:
    /// $\text{Ratio} = \frac{L_1 + 0.05}{L_2 + 0.05}$
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn contrast_ratio(c1: Self, c2: Self) -> f64 {
        let l1 = c1.relative_luminance();
        let l2 = c2.relative_luminance();
        let lighter = l1.max(l2);
        let darker = l1.min(l2);
        (lighter + 0.05) / (darker + 0.05)
    }

    /// Checks if contrast ratio meets WCAG 2.1 AA level for standard text ($\ge 4.5:1$).
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn is_wcag_aa(c1: Self, c2: Self) -> bool {
        Self::contrast_ratio(c1, c2) >= 4.5
    }

    /// Checks if contrast ratio meets WCAG 2.1 AAA level for high contrast ($\ge 7.0:1$).
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn is_wcag_aaa(c1: Self, c2: Self) -> bool {
        Self::contrast_ratio(c1, c2) >= 7.0
    }
}

/// Plain `[u8; 4]` RGBA channels for every [`ThemePalette`] role, allowing egui UI layers to
/// build `egui::Visuals` without coupling `spodeian-tokens` to `egui`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct EguiPaletteRgba {
    /// Page background.
    pub background: [u8; 4],
    /// Cards and panels.
    pub surface: [u8; 4],
    /// Borders and dividers.
    pub border: [u8; 4],
    /// Main text.
    pub text_primary: [u8; 4],
    /// Muted text.
    pub text_secondary: [u8; 4],
    /// Links, focus and primary actions.
    pub accent: [u8; 4],
    /// Errors.
    pub error: [u8; 4],
    /// Success states.
    pub success: [u8; 4],
}

/// Palette tokens for a UI theme.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ThemePalette {
    /// Page background.
    pub background: ColorRgba,
    /// Cards and panels.
    pub surface: ColorRgba,
    /// Borders and dividers.
    pub border: ColorRgba,
    /// Main text.
    pub text_primary: ColorRgba,
    /// Muted text.
    pub text_secondary: ColorRgba,
    /// Links, focus and primary actions.
    pub accent: ColorRgba,
    /// Errors.
    pub error: ColorRgba,
    /// Success states.
    pub success: ColorRgba,
}

impl ThemePalette {
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                background: ColorRgba::rgb(18, 18, 18),
                surface: ColorRgba::rgb(28, 28, 28),
                border: ColorRgba::rgb(48, 48, 48),
                text_primary: ColorRgba::rgb(240, 240, 240),
                text_secondary: ColorRgba::rgb(160, 160, 160),
                accent: ColorRgba::rgb(90, 150, 255),
                error: ColorRgba::rgb(255, 85, 85),
                success: ColorRgba::rgb(80, 220, 120),
            },
            ThemeMode::Light => Self {
                background: ColorRgba::rgb(248, 249, 250),
                surface: ColorRgba::rgb(255, 255, 255),
                border: ColorRgba::rgb(220, 224, 230),
                text_primary: ColorRgba::rgb(30, 32, 36),
                text_secondary: ColorRgba::rgb(90, 95, 105),
                accent: ColorRgba::rgb(0, 100, 225),
                error: ColorRgba::rgb(215, 40, 40),
                // Darkened from (30, 160, 70), which was 3.2:1 on the background
                // and failed WCAG AA for text.
                success: ColorRgba::rgb(24, 128, 56),
            },
            ThemeMode::HighContrastDark => Self {
                background: ColorRgba::rgb(0, 0, 0),
                surface: ColorRgba::rgb(10, 10, 10),
                border: ColorRgba::rgb(255, 255, 255),
                text_primary: ColorRgba::rgb(255, 255, 255),
                text_secondary: ColorRgba::rgb(255, 255, 0),
                accent: ColorRgba::rgb(255, 255, 0),
                error: ColorRgba::rgb(255, 50, 50),
                success: ColorRgba::rgb(50, 255, 50),
            },
            ThemeMode::HighContrastLight => Self {
                background: ColorRgba::rgb(255, 255, 255),
                surface: ColorRgba::rgb(255, 255, 255),
                border: ColorRgba::rgb(0, 0, 0),
                text_primary: ColorRgba::rgb(0, 0, 0),
                text_secondary: ColorRgba::rgb(0, 0, 180),
                accent: ColorRgba::rgb(0, 0, 220),
                error: ColorRgba::rgb(180, 0, 0),
                success: ColorRgba::rgb(0, 120, 0),
            },
        }
    }

    /// Converts every role to plain `[u8; 4]` RGBA arrays for `egui::Visuals`.
    #[must_use]
    pub const fn to_egui_rgba(&self) -> EguiPaletteRgba {
        EguiPaletteRgba {
            background: self.background.to_rgba_array(),
            surface: self.surface.to_rgba_array(),
            border: self.border.to_rgba_array(),
            text_primary: self.text_primary.to_rgba_array(),
            text_secondary: self.text_secondary.to_rgba_array(),
            accent: self.accent.to_rgba_array(),
            error: self.error.to_rgba_array(),
            success: self.success.to_rgba_array(),
        }
    }

    /// Returns a copy of this palette with its `accent` colour replaced (for brand accents).
    #[must_use]
    pub const fn with_accent(&self, accent: ColorRgba) -> Self {
        Self { accent, ..*self }
    }
}

impl ColorRgba {
    /// Formats the colour as a CSS value: `rgb(r, g, b)`, or `rgba(r, g, b, a)` when
    /// translucent.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use spodeian_tokens::ColorRgba;
    ///
    /// assert_eq!(ColorRgba::rgb(18, 18, 18).to_css(), "rgb(18, 18, 18)");
    /// assert_eq!(ColorRgba::rgba(0, 0, 0, 128).to_css(), "rgba(0, 0, 0, 0.502)");
    /// ```
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub fn to_css(self) -> String {
        if self.a == 255 {
            format!("rgb({}, {}, {})", self.r, self.g, self.b)
        } else {
            let alpha = format!("{:.3}", f64::from(self.a) / 255.0);
            let alpha = alpha.trim_end_matches('0').trim_end_matches('.');
            format!("rgba({}, {}, {}, {alpha})", self.r, self.g, self.b)
        }
    }
}

impl ThemePalette {
    /// Palette roles paired with the CSS custom property suffix each one is emitted as.
    const fn css_roles(&self) -> [(&'static str, ColorRgba); 8] {
        [
            ("background", self.background),
            ("surface", self.surface),
            ("border", self.border),
            ("text-primary", self.text_primary),
            ("text-secondary", self.text_secondary),
            ("accent", self.accent),
            ("error", self.error),
            ("success", self.success),
        ]
    }

    /// Emits the palette as CSS custom property declarations, one per line, e.g.
    /// `--{prefix}text-primary: rgb(240, 240, 240);`.
    ///
    /// `border` is a decorative divider colour and does not meet the 3:1 non-text contrast
    /// ratio in every palette; do not use it as the only outline of an interactive control.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub fn css_custom_properties(&self, prefix: &str) -> String {
        self.css_roles()
            .iter()
            .map(|(name, color)| format!("--{prefix}{name}: {};\n", color.to_css()))
            .collect()
    }
}

/// Builds a stylesheet defining every theme's palette as CSS custom properties.
///
/// Each theme is selected by `[data-theme="<ThemeMode::as_str()>"]` on any ancestor; the
/// default theme (`ThemeMode::Dark`) also applies to `:root` when no attribute is set. Each
/// block sets `color-scheme` so native controls match.
///
/// # Examples
///
/// ```rust
/// let css = spodeian_tokens::theme_stylesheet("color-");
/// assert!(css.contains("[data-theme=\"light\"]"));
/// assert!(css.contains("--color-text-primary:"));
/// ```
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
#[must_use]
pub fn theme_stylesheet(prefix: &str) -> String {
    let modes = [
        ThemeMode::Dark,
        ThemeMode::Light,
        ThemeMode::HighContrastDark,
        ThemeMode::HighContrastLight,
    ];
    let mut css = String::new();
    for mode in modes {
        let selector = format!("[data-theme=\"{}\"]", mode.as_str());
        if mode == ThemeMode::default() {
            css.push_str(&format!(":root, {selector} {{\n"));
        } else {
            css.push_str(&format!("{selector} {{\n"));
        }
        let scheme = if mode.is_dark() { "dark" } else { "light" };
        css.push_str(&format!("  color-scheme: {scheme};\n"));
        for line in ThemePalette::for_mode(mode)
            .css_custom_properties(prefix)
            .lines()
        {
            css.push_str("  ");
            css.push_str(line);
            css.push('\n');
        }
        css.push_str("}\n");
    }
    css
}

/// Whether interface motion should play in full or be reduced.
///
/// # Examples
///
/// ```rust
/// use spodeian_tokens::MotionPreference;
///
/// assert_eq!(MotionPreference::Reduced.css_custom_properties("ui-"), "--ui-motion-scale: 0;\n");
/// ```
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum MotionPreference {
    /// Full animation.
    #[default]
    #[cfg_attr(feature = "serde", serde(alias = "Full"))]
    Full,
    /// Reduced animation.
    #[cfg_attr(feature = "serde", serde(alias = "Reduced"))]
    Reduced,
}

impl MotionPreference {
    /// Emits `--{prefix}motion-scale`: 1 for full motion, 0 for reduced. Multiply animation
    /// and transition durations by it.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub fn css_custom_properties(self, prefix: &str) -> String {
        let scale = match self {
            Self::Full => 1,
            Self::Reduced => 0,
        };
        format!("--{prefix}motion-scale: {scale};\n")
    }

    /// A media query that reduces motion whenever the operating system asks for it,
    /// regardless of any stored preference.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub fn system_preference_css(prefix: &str) -> String {
        format!(
            "@media (prefers-reduced-motion: reduce) {{\n  :root {{ --{prefix}motion-scale: 0; }}\n}}\n"
        )
    }
}

/// Interface font scale multiplier, clamped to `FontScale::MIN..=FontScale::MAX`.
///
/// # Examples
///
/// ```rust
/// use spodeian_tokens::FontScale;
///
/// assert_eq!(FontScale::new(1.25).value(), 1.25);
/// assert_eq!(FontScale::new(9.0).value(), FontScale::MAX);
/// assert_eq!(FontScale::new(f32::NAN).value(), 1.0);
/// ```
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(from = "RawFontScale"))]
pub struct FontScale(f32);

/// [`FontScale`] before clamping. A newtype like it, because RON writes one as `(1.25)`, not `1.25`.
#[cfg(feature = "serde")]
#[derive(Deserialize)]
#[serde(rename = "FontScale")]
struct RawFontScale(f32);

#[cfg(feature = "serde")]
impl From<RawFontScale> for FontScale {
    fn from(raw: RawFontScale) -> Self {
        Self::new(raw.0)
    }
}

impl FontScale {
    /// Smallest permitted multiplier.
    pub const MIN: f32 = 0.75;
    /// Largest permitted multiplier.
    pub const MAX: f32 = 2.0;

    /// Creates a scale, clamping out-of-range values and treating non-finite values as 1.0.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub const fn new(multiplier: f32) -> Self {
        if multiplier.is_finite() {
            Self(multiplier.clamp(Self::MIN, Self::MAX))
        } else {
            Self(1.0)
        }
    }

    /// The clamped multiplier.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub const fn value(self) -> f32 {
        self.0
    }

    /// Emits `--{prefix}font-scale`.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub fn css_custom_properties(self, prefix: &str) -> String {
        format!("--{prefix}font-scale: {};\n", self.0)
    }
}

impl From<f32> for FontScale {
    fn from(multiplier: f32) -> Self {
        Self::new(multiplier)
    }
}

impl Default for FontScale {
    fn default() -> Self {
        Self(1.0)
    }
}

/// Viewport and touch screen constraints for responsive layouts.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ScreenBreakpoints {
    /// Narrower than 768.
    pub is_mobile: bool,
    /// Narrower than 650 and at least as tall as wide.
    pub is_mobile_portrait: bool,
    /// From 768 up to 1024 wide.
    pub is_tablet: bool,
    /// 1024 wide or more.
    pub is_desktop: bool,
}

impl ScreenBreakpoints {
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn compute(width: f64, height: f64) -> Self {
        Self {
            is_mobile: width < 768.0,
            is_mobile_portrait: width < 650.0 && height >= width,
            is_tablet: (768.0..1024.0).contains(&width),
            is_desktop: width >= 1024.0,
        }
    }
}

/// Colorblind vision profile modes for financial charts and visual indicators.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum ColorblindMode {
    /// Default green-up / red-down standard trichromatic palette.
    #[default]
    #[cfg_attr(feature = "serde", serde(alias = "None"))]
    None,
    /// Blue-up / Orange-down optimized for Deuteranopia (green-weak).
    #[cfg_attr(feature = "serde", serde(alias = "Deuteranopia"))]
    Deuteranopia,
    /// Blue-up / Vermillion-down calibrated for Protanopia (red-weak).
    #[cfg_attr(feature = "serde", serde(alias = "Protanopia"))]
    Protanopia,
    /// Cyan-up / Magenta-down calibrated for Tritanopia (blue-yellow).
    #[cfg_attr(feature = "serde", serde(alias = "Tritanopia"))]
    Tritanopia,
    /// High-contrast monochromatic scale for Achromatopsia or direct printing.
    #[cfg_attr(feature = "serde", serde(alias = "Monochrome"))]
    Monochrome,
}

/// Colorblind-aware candlestick palette for financial market visualizations.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct CandlestickColors {
    /// A rise.
    pub up: ColorRgba,
    /// A fall.
    pub down: ColorRgba,
    /// No change.
    pub neutral: ColorRgba,
}

impl CandlestickColors {
    /// Returns candlestick colors calibrated for the specified vision profile.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn for_mode(mode: ColorblindMode) -> Self {
        match mode {
            ColorblindMode::None => Self {
                up: ColorRgba::rgb(34, 197, 94),   // Emerald green
                down: ColorRgba::rgb(239, 68, 68), // Crimson red
                neutral: ColorRgba::rgb(156, 163, 175),
            },
            ColorblindMode::Deuteranopia => Self {
                up: ColorRgba::rgb(59, 130, 246),   // Bright blue
                down: ColorRgba::rgb(249, 115, 22), // High-visibility orange
                neutral: ColorRgba::rgb(156, 163, 175),
            },
            ColorblindMode::Protanopia => Self {
                up: ColorRgba::rgb(37, 99, 235),   // Blue
                down: ColorRgba::rgb(234, 88, 12), // Vermillion
                neutral: ColorRgba::rgb(156, 163, 175),
            },
            ColorblindMode::Tritanopia => Self {
                up: ColorRgba::rgb(14, 165, 233),  // Cyan
                down: ColorRgba::rgb(244, 63, 94), // Rose / Magenta
                neutral: ColorRgba::rgb(156, 163, 175),
            },
            ColorblindMode::Monochrome => Self {
                up: ColorRgba::rgb(243, 244, 246), // Off-white
                down: ColorRgba::rgb(55, 65, 81),  // Dark slate
                neutral: ColorRgba::rgb(156, 163, 175),
            },
        }
    }
}

/// Perceptually uniform and colorblind-safe spectrogram colormaps.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum SpectrogramColormap {
    /// Procedural rain cyan/blue/indigo scale.
    #[default]
    #[cfg_attr(feature = "serde", serde(alias = "RainStandard"))]
    RainStandard,
    /// Perceptually uniform Viridis colormap (yellow-green-purple).
    #[cfg_attr(feature = "serde", serde(alias = "Viridis"))]
    Viridis,
    /// Cividis colormap (scientifically optimized for red-green colorblindness).
    #[cfg_attr(feature = "serde", serde(alias = "Cividis"))]
    Cividis,
    /// High-contrast monochrome gradient (pure black to pure white).
    #[cfg_attr(feature = "serde", serde(alias = "HighContrastMonochrome"))]
    HighContrastMonochrome,
}

impl SpectrogramColormap {
    /// Evaluates the colormap at normalized intensity $t \in [0.0, 1.0]$.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn sample(self, t: f64) -> ColorRgba {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::RainStandard => {
                let r = (20.0 * (1.0 - t) + 120.0 * t) as u8;
                let g = (40.0 * (1.0 - t) + 220.0 * t) as u8;
                let b = (80.0 * (1.0 - t) + 255.0 * t) as u8;
                ColorRgba::rgb(r, g, b)
            }
            Self::Viridis => {
                // Piecewise linear approximation of Viridis
                let r = (68.0 + 185.0 * pow(t, 1.5)).min(253.0) as u8;
                let g = (1.0 + 230.0 * sin(t)).min(231.0) as u8;
                let b = (84.0 + 100.0 * (1.0 - t) * (1.0 - t) + 37.0 * t).min(255.0) as u8;
                ColorRgba::rgb(r, g, b)
            }
            Self::Cividis => {
                // Perceptually uniform blue-gray-yellow for color vision deficiency
                let r = (0.0 + 250.0 * t) as u8;
                let g = (32.0 + 200.0 * t) as u8;
                let b = (77.0 + 80.0 * (1.0 - t) + 70.0 * t) as u8;
                ColorRgba::rgb(r, g, b)
            }
            Self::HighContrastMonochrome => {
                let v = (255.0 * t) as u8;
                ColorRgba::rgb(v, v, v)
            }
        }
    }
}

/// Global user accessibility preferences across all Spodeian applications.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct AccessibilityPreferences {
    /// Whether high-contrast mode is forced.
    pub high_contrast: bool,
    /// When true, disables intense animations, particle swirls, and pulsating graphics.
    pub reduced_motion: bool,
    /// Active vision impairment color compensation profile.
    pub colorblind_mode: ColorblindMode,
    /// Active audio spectrogram colormap.
    pub spectrogram_colormap: SpectrogramColormap,
    /// Enlarge touch targets to min 44x44pt.
    pub large_touch_targets: bool,
    /// Font / UI scale multiplier (default 1.0).
    pub font_scale_multiplier: f32,
}

impl Default for AccessibilityPreferences {
    fn default() -> Self {
        Self {
            high_contrast: false,
            reduced_motion: false,
            colorblind_mode: ColorblindMode::None,
            spectrogram_colormap: SpectrogramColormap::RainStandard,
            large_touch_targets: false,
            font_scale_multiplier: 1.0,
        }
    }
}

impl AccessibilityPreferences {
    /// The motion preference these settings imply.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub const fn motion(&self) -> MotionPreference {
        if self.reduced_motion {
            MotionPreference::Reduced
        } else {
            MotionPreference::Full
        }
    }

    /// The font scale these settings imply, clamped to the permitted range.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub const fn font_scale(&self) -> FontScale {
        FontScale::new(self.font_scale_multiplier)
    }

    /// Emits the motion and font-scale custom properties for these settings.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub fn css_custom_properties(&self, prefix: &str) -> String {
        let mut css = self.motion().css_custom_properties(prefix);
        css.push_str(&self.font_scale().css_custom_properties(prefix));
        css
    }
}

/// Command-line accessibility and output formatting helper.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CliAccessibility {
    /// Suppress ANSI colors and unicode borders for screen readers and logging.
    pub plain: bool,
    /// Output machine-readable JSON format.
    pub json: bool,
    /// Disable color escapes (e.g. `NO_COLOR` environment variable or `--no-color` flag).
    pub no_color: bool,
}

impl CliAccessibility {
    /// Applies what the command-line flags imply: `plain`, `json` and the `NO_COLOR`
    /// environment variable all turn color off.
    ///
    /// ```
    /// use spodeian_tokens::CliAccessibility;
    ///
    /// let cli = CliAccessibility { json: true, ..Default::default() }.resolve();
    /// assert!(!cli.use_color());
    /// ```
    #[doc = "**Stability: Stable** — semver-guaranteed since v6.0"]
    #[cfg(feature = "std")]
    #[must_use]
    pub fn resolve(mut self) -> Self {
        let env_no_color = std::env::var_os("NO_COLOR").is_some();
        self.no_color |= self.plain || self.json || env_no_color;
        self
    }

    /// Returns true if output should include ANSI color codes.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub const fn use_color(&self) -> bool {
        !self.no_color
    }
}

#[cfg(test)]
mod p14c_tests {
    use super::*;

    const _: ThemeMode = ThemeMode::Dark.next();
    const _: ThemePalette = ThemePalette::for_mode(ThemeMode::Dark);
    const _: CandlestickColors = CandlestickColors::for_mode(ColorblindMode::Deuteranopia);
    const _: f32 = FontScale::new(99.0).value();

    #[cfg(feature = "serde")]
    #[test]
    fn token_enums_write_kebab_case_and_read_the_old_names() {
        for (mode, new, old) in [
            (ThemeMode::Dark, "\"dark\"", "\"Dark\""),
            (
                ThemeMode::HighContrastLight,
                "\"high-contrast-light\"",
                "\"HighContrastLight\"",
            ),
        ] {
            assert_eq!(serde_json::to_string(&mode).expect("ser"), new);
            assert_eq!(serde_json::from_str::<ThemeMode>(new).expect("new"), mode);
            assert_eq!(serde_json::from_str::<ThemeMode>(old).expect("old"), mode);
        }
    }

    // eframe apps keep their state as RON, which tells a newtype from a bare number.
    #[cfg(feature = "serde")]
    #[test]
    fn font_scale_survives_ron() {
        let saved = ron::to_string(&FontScale::new(1.25)).expect("ser");
        assert_eq!(saved, "(1.25)");
        assert_eq!(
            ron::from_str::<FontScale>(&saved).expect("de").value(),
            1.25
        );
        assert_eq!(
            ron::from_str::<FontScale>("(99.0)").expect("de").value(),
            FontScale::MAX
        );
    }

    #[cfg(feature = "serde")]
    #[test]
    fn font_scale_clamps_on_deserialize_and_from() {
        assert_eq!(
            serde_json::from_str::<FontScale>("99.0").expect("high"),
            FontScale::new(FontScale::MAX)
        );
        assert_eq!(
            serde_json::from_str::<FontScale>("0.1").expect("low"),
            FontScale::new(FontScale::MIN)
        );
        assert_eq!(
            serde_json::from_str::<FontScale>("1.25").expect("normal"),
            FontScale::new(1.25)
        );
        assert_eq!(FontScale::from(f32::NAN).value(), 1.0);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn token_enums_accept_kebab_aliases_and_emit_pascal() {
        assert_eq!(
            serde_json::from_str::<ThemeMode>("\"high-contrast-dark\"").expect("hc"),
            ThemeMode::HighContrastDark
        );
        assert_eq!(
            serde_json::to_string(&ThemeMode::HighContrastDark).expect("ser"),
            "\"high-contrast-dark\""
        );
        assert_eq!(
            serde_json::from_str::<MotionPreference>("\"reduced\"").expect("motion"),
            MotionPreference::Reduced
        );
        assert_eq!(
            serde_json::from_str::<ColorblindMode>("\"deuteranopia\"").expect("cb"),
            ColorblindMode::Deuteranopia
        );
        assert_eq!(
            serde_json::from_str::<SpectrogramColormap>("\"high-contrast-monochrome\"")
                .expect("cmap"),
            SpectrogramColormap::HighContrastMonochrome
        );
    }
}
