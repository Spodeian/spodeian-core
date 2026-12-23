//! Egui visual styles and theme management adhering to WCAG 2.1 AAA contrast.
//!
//! **Stability: Stable** — semver-guaranteed since v1.0

use egui::{Color32, Context, Stroke, Visuals};
pub use spodeian_tokens::{ThemeMode, ThemePalette};

fn rgba([r, g, b, a]: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Builds `egui::Visuals` from a [`ThemePalette`] via [`ThemePalette::to_egui_rgba`].
#[must_use]
pub fn visuals_from_palette(mode: ThemeMode, palette: &ThemePalette) -> Visuals {
    let p = palette.to_egui_rgba();
    let mut visuals = if mode.is_dark() {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    let bg = rgba(p.background);
    let surface = rgba(p.surface);
    let border = rgba(p.border);
    let text_primary = rgba(p.text_primary);
    let text_secondary = rgba(p.text_secondary);
    let accent = rgba(p.accent);
    let error = rgba(p.error);

    let fg_width = if mode.is_high_contrast() { 1.5 } else { 1.0 };
    let border_width = if mode.is_high_contrast() { 2.0 } else { 1.0 };

    visuals.panel_fill = bg;
    visuals.window_fill = surface;
    visuals.faint_bg_color = surface;
    visuals.extreme_bg_color = bg;

    visuals.widgets.noninteractive.bg_fill = surface;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(fg_width, text_primary);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(border_width, border);

    visuals.widgets.inactive.bg_fill = surface;
    visuals.widgets.inactive.fg_stroke = Stroke::new(fg_width, text_secondary);
    visuals.widgets.inactive.bg_stroke = Stroke::new(border_width, border);

    visuals.widgets.hovered.bg_fill = surface;
    visuals.widgets.hovered.fg_stroke = Stroke::new(fg_width.max(1.5), accent);
    visuals.widgets.hovered.bg_stroke = Stroke::new(border_width, accent);

    visuals.widgets.active.bg_fill = surface;
    visuals.widgets.active.fg_stroke = Stroke::new(fg_width.max(1.5), text_primary);
    visuals.widgets.active.bg_stroke = Stroke::new(border_width, accent);

    visuals.selection.stroke = Stroke::new(border_width, accent);
    visuals.hyperlink_color = accent;
    visuals.error_fg_color = error;

    visuals
}

/// Applies an explicit [`ThemePalette`] to an egui [`Context`].
pub fn apply_palette(ctx: &Context, mode: ThemeMode, palette: &ThemePalette) {
    ctx.set_visuals(visuals_from_palette(mode, palette));
}

/// Applies the selected ThemeMode to an egui Context.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub fn apply_theme(ctx: &Context, mode: ThemeMode) {
    apply_palette(ctx, mode, &ThemePalette::for_mode(mode));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visuals_match_palette_for_all_modes() {
        for mode in [
            ThemeMode::Dark,
            ThemeMode::Light,
            ThemeMode::HighContrastDark,
            ThemeMode::HighContrastLight,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let p = palette.to_egui_rgba();
            let visuals = visuals_from_palette(mode, &palette);

            assert_eq!(visuals.dark_mode, mode.is_dark());
            assert_eq!(visuals.panel_fill, rgba(p.background));
            assert_eq!(visuals.window_fill, rgba(p.surface));
            assert_eq!(
                visuals.widgets.noninteractive.fg_stroke.color,
                rgba(p.text_primary)
            );
            assert_eq!(
                visuals.widgets.inactive.fg_stroke.color,
                rgba(p.text_secondary)
            );
            assert_eq!(
                visuals.widgets.noninteractive.bg_stroke.color,
                rgba(p.border)
            );
            assert_eq!(visuals.hyperlink_color, rgba(p.accent));
            assert_eq!(visuals.error_fg_color, rgba(p.error));
        }
    }
}
