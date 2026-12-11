//! The egui adapter for the site kit: the same manifest and preferences the Leptos shell
//! reads, drawn as egui widgets.
//!
//! **Stability: Experimental** · **Contexts: browser | native**

use egui::{Color32, Context, RichText, Theme, Ui};
use spodeian_persist::StorageDiagnostics;
use spodeian_site::manifest::{Nav, NoticeKind, SiteManifest};
use spodeian_site::prefs::{
    FontScale, MotionPreference, Preferences, SystemPreferences, ThemeMode,
};
use spodeian_tokens::{ColorRgba, ThemePalette};

/// What the shell remembers between frames. Save `prefs` with the app's own storage.
#[derive(Debug, Clone, Copy, Default)]
pub struct SiteUiState {
    /// The visitor's choices.
    pub prefs: Preferences,
    /// Whether the About window is open.
    pub about_open: bool,
}

fn system_preferences(ctx: &Context) -> SystemPreferences {
    #[cfg(target_arch = "wasm32")]
    let mut system = spodeian_site::web::system_preferences();
    #[cfg(not(target_arch = "wasm32"))]
    let mut system = SystemPreferences::default();
    if let Some(theme) = ctx.system_theme() {
        system.dark = Some(theme == Theme::Dark);
    }
    system
}

/// The palette for `mode`, with the brand accent. High contrast keeps its own accent.
fn palette_for(site: &SiteManifest, mode: ThemeMode) -> ThemePalette {
    let palette = ThemePalette::for_mode(mode);
    match Color32::from_hex(site.brand.accent) {
        Ok(c) if !mode.is_high_contrast() => {
            palette.with_accent(ColorRgba::rgb(c.r(), c.g(), c.b()))
        }
        _ => palette,
    }
}

/// Applies theme, brand accent, motion, dyslexia spacing and text size. Call every frame.
pub fn apply_prefs(ctx: &Context, site: &SiteManifest, prefs: &Preferences) {
    let system = system_preferences(ctx);
    let mode = prefs.theme_for(system, site.default_theme);
    ctx.set_theme(if mode.is_dark() {
        Theme::Dark
    } else {
        Theme::Light
    });
    crate::apply_palette(ctx, mode, &palette_for(site, mode));

    let reduced = prefs.motion_for(system) == MotionPreference::Reduced;
    let default = egui::Style::default();
    // shortcut: egui has no global letter spacing, so dyslexia mode only opens up the
    // layout until the Atkinson Hyperlegible font is embedded (P7 `dyslexia-font`).
    // shortcut: `colorblind` is not applied; egui has no colour filter.
    let wider = if prefs.dyslexia { 1.5 } else { 1.0 };
    ctx.all_styles_mut(|style| {
        style.animation_time = if reduced { 0.0 } else { default.animation_time };
        style.spacing.item_spacing = default.spacing.item_spacing * wider;
    });

    // Only on change, so the user's own Ctrl +/- zoom is not undone each frame.
    let id = egui::Id::unique("sk-font-scale");
    let scale = prefs.font_scale.value();
    if ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or(1.0) != scale {
        ctx.set_zoom_factor(scale);
        ctx.data_mut(|d| d.insert_temp(id, scale));
    }
}

/// The "Display" menu. Returns `true` when a choice changed, so the app can save it.
pub fn prefs_menu(ui: &mut Ui, prefs: &mut Preferences) -> bool {
    let before = *prefs;
    ui.menu_button("Display", |ui| {
        ui.label("Theme");
        for (label, theme) in [
            ("Match system", None),
            ("Light", Some(ThemeMode::Light)),
            ("Dark", Some(ThemeMode::Dark)),
            ("High contrast light", Some(ThemeMode::HighContrastLight)),
            ("High contrast dark", Some(ThemeMode::HighContrastDark)),
        ] {
            ui.radio_value(&mut prefs.theme, theme, label);
        }
        ui.separator();
        ui.label("Motion");
        for (label, motion) in [
            ("Match system", None),
            ("Full", Some(MotionPreference::Full)),
            ("Reduced", Some(MotionPreference::Reduced)),
        ] {
            ui.radio_value(&mut prefs.motion, motion, label);
        }
        ui.separator();
        ui.checkbox(&mut prefs.dyslexia, "Dyslexia-friendly spacing");
        let mut scale = prefs.font_scale.value();
        let slider = egui::Slider::new(&mut scale, FontScale::MIN..=FontScale::MAX)
            .step_by(0.25)
            .text("Text size");
        // Applying mid-drag would move the slider under the pointer.
        let response = ui.add(slider.update_while_editing(false));
        if response.changed() {
            prefs.font_scale = FontScale::new(scale);
        }
        if ui.button("Reset display settings").clicked() {
            *prefs = Preferences::default();
        }
    });
    *prefs != before
}

/// Brand name, primary pages, the display menu and the About button. Returns `true` when
/// a display preference changed.
pub fn site_top_bar(ui: &mut Ui, site: &SiteManifest, state: &mut SiteUiState) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.heading(site.brand.name);
        for page in site.pages.iter().filter(|p| p.nav == Nav::Primary) {
            ui.hyperlink_to(page.nav_label, page.path);
        }
        let changed = prefs_menu(ui, &mut state.prefs);
        if ui.button("About").clicked() {
            state.about_open = true;
        }
        changed
    })
    .inner
}

/// egui has no footer, so this window carries the footer's links, notices and owner.
pub fn about_window(ctx: &Context, site: &SiteManifest, open: &mut bool) {
    egui::Window::new(format!("About {}", site.brand.name))
        .open(open)
        .collapsible(false)
        .vscroll(true)
        .show(ctx, |ui| {
            if !site.brand.tagline.is_empty() {
                ui.label(site.brand.tagline);
            }
            for group in site.footer {
                ui.separator();
                ui.strong(group.title);
                for link in group.links {
                    ui.hyperlink_to(link.label, link.href);
                }
            }
            for page in site.pages.iter().filter(|p| p.nav == Nav::FooterOnly) {
                ui.hyperlink_to(page.nav_label, page.path);
            }
            for notice in site.notices {
                ui.separator();
                ui.strong(match notice.kind {
                    NoticeKind::Scope => "Service scope",
                    NoticeKind::Crisis => "Urgent help",
                    NoticeKind::Info => "Notice",
                });
                ui.label(notice.text);
            }
            let brand = &site.brand;
            let owner = if brand.legal_name.is_empty() {
                brand.name
            } else {
                brand.legal_name
            };
            ui.separator();
            if brand.abn.is_empty() {
                ui.small(owner);
            } else {
                ui.small(format!("{owner} · ABN {}", brand.abn));
            }
        });
}

/// Content that is not final, framed and labelled so nobody mistakes it for finished.
pub fn draft<R>(ui: &mut Ui, label: &str, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.group(|ui| {
        let warn = ui.visuals().warn_fg_color;
        ui.label(RichText::new(format!("Draft: {label}")).color(warn));
        add_contents(ui)
    })
    .inner
}

/// Where the app's data is kept and whether the browser may clear it.
pub fn storage_panel(ui: &mut Ui, diagnostics: &StorageDiagnostics) {
    ui.label(format!("Stored in: {}", diagnostics.backend.label()));
    ui.label(match diagnostics.is_persisted {
        Some(true) => "The browser keeps this data until you clear it.",
        Some(false) => "The browser may clear this data if space runs low.",
        None => "The browser has not said whether it keeps this data.",
    });
    if diagnostics.quota_bytes > 0 {
        let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
        ui.label(format!(
            "Using {:.1} MiB of {:.0} MiB",
            mib(diagnostics.usage_bytes),
            mib(diagnostics.quota_bytes)
        ));
    }
    if diagnostics.quota_exceeded {
        let error = ui.visuals().error_fg_color;
        ui.colored_label(error, "Storage is full: download a backup.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spodeian_site::manifest::Brand;

    const SITE: SiteManifest = SiteManifest {
        brand: Brand {
            name: "Test",
            accent: "#112233",
            ..Brand::EMPTY
        },
        ..SiteManifest::DEFAULTS
    };

    #[test]
    fn the_brand_accent_yields_to_high_contrast() {
        let accent = ColorRgba::rgb(0x11, 0x22, 0x33);
        assert_eq!(palette_for(&SITE, ThemeMode::Light).accent, accent);
        assert_ne!(
            palette_for(&SITE, ThemeMode::HighContrastDark).accent,
            accent
        );
    }

    #[test]
    fn preferences_reach_the_context_and_can_be_undone() {
        let ctx = Context::default();
        let chosen = Preferences {
            theme: Some(ThemeMode::Dark),
            motion: Some(MotionPreference::Reduced),
            dyslexia: true,
            ..Preferences::default()
        };
        apply_prefs(&ctx, &SITE, &chosen);
        let style = ctx.global_style();
        assert!(style.visuals.dark_mode);
        assert_eq!(style.animation_time, 0.0);
        assert!(style.spacing.item_spacing.y > egui::Style::default().spacing.item_spacing.y);

        apply_prefs(&ctx, &SITE, &Preferences::default());
        let style = ctx.global_style();
        assert!(
            !style.visuals.dark_mode,
            "the site's default theme is light"
        );
        assert_eq!(
            style.spacing.item_spacing,
            egui::Style::default().spacing.item_spacing
        );
    }

    #[test]
    fn the_shell_draws() {
        let mut state = SiteUiState {
            about_open: true,
            ..SiteUiState::default()
        };
        let mut output = Context::default().run_ui(egui::RawInput::default(), |ui| {
            site_top_bar(ui, &SITE, &mut state);
            about_window(ui.ctx(), &SITE, &mut state.about_open);
            draft(ui, "prices", |ui| ui.label("TBC"));
            storage_panel(ui, &StorageDiagnostics::default());
        });
        // No renderer takes the font atlas here.
        output.textures_delta.clear();
        assert!(state.about_open);
    }
}
