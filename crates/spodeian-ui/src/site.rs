//! The egui adapter for the site kit: the same manifest and preferences the Leptos shell
//! reads, drawn as egui widgets.
//!
//! **Stability: Experimental** · **Contexts: browser | native**

use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{Color32, Context, PopupCloseBehavior, RichText, Theme, Ui};
#[cfg(feature = "persist")]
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

/// What [`apply_prefs`] last did, so it only touches what the visitor changed.
#[derive(Clone, Copy)]
struct Applied {
    mode: Option<ThemeMode>,
    /// The app's animation time, kept while motion is reduced.
    animation_time: Option<f32>,
    dyslexia: bool,
    font_scale: f32,
}

/// Applies theme, brand accent, motion, dyslexia spacing and text size. Call every frame:
/// it acts only on a change, so the app's own style and the user's zoom survive.
pub fn apply_prefs(ctx: &Context, site: &SiteManifest, prefs: &Preferences) {
    let id = egui::Id::unique("sk-applied");
    let mut applied = ctx.data(|d| d.get_temp(id)).unwrap_or(Applied {
        mode: None,
        animation_time: None,
        dyslexia: false,
        font_scale: 1.0,
    });
    let system = system_preferences(ctx);
    let mode = prefs.theme_for(system, site.default_theme);
    let reduced = prefs.motion_for(system) == MotionPreference::Reduced;
    let scale = prefs.font_scale.value();
    let mut changed = false;

    if applied.mode != Some(mode) {
        ctx.set_theme(if mode.is_dark() {
            Theme::Dark
        } else {
            Theme::Light
        });
        crate::apply_palette(ctx, mode, &palette_for(site, mode));
        applied.mode = Some(mode);
        changed = true;
    }
    if reduced != applied.animation_time.is_some() {
        let restore = applied.animation_time;
        applied.animation_time = reduced.then(|| ctx.global_style().animation_time);
        ctx.all_styles_mut(|style| {
            style.animation_time = if reduced {
                0.0
            } else {
                restore.unwrap_or(style.animation_time)
            };
        });
        changed = true;
    }
    // shortcut: egui has no global letter spacing, so beyond the font dyslexia mode only
    // opens up the layout; revisit if egui gains per-style letter spacing.
    // shortcut: `colorblind` is not applied; egui has no colour filter.
    if prefs.dyslexia != applied.dyslexia {
        let factor = if prefs.dyslexia { 1.5 } else { 1.0 / 1.5 };
        ctx.all_styles_mut(|style| style.spacing.item_spacing *= factor);
        #[cfg(feature = "dyslexia-font")]
        if !prefs.dyslexia {
            set_dyslexia_font(ctx, false);
        }
        applied.dyslexia = prefs.dyslexia;
        changed = true;
    }
    // Every frame while on, since an app's own `set_fonts` would drop it. egui ignores a font
    // it already has.
    #[cfg(feature = "dyslexia-font")]
    if prefs.dyslexia {
        set_dyslexia_font(ctx, true);
    }
    if scale != applied.font_scale {
        ctx.set_zoom_factor(scale);
        applied.font_scale = scale;
        changed = true;
    }

    if changed {
        // The frame's root `Ui` already copied the old style, so another frame is needed.
        ctx.data_mut(|d| d.insert_temp(id, applied));
        ctx.request_repaint();
    }
}

/// The name the embedded font is registered under.
#[cfg(feature = "dyslexia-font")]
const DYSLEXIA_FONT: &str = "sk-atkinson-hyperlegible";

/// Puts Atkinson Hyperlegible (SIL OFL 1.1, `assets/`) first for proportional text, or takes it
/// out again, keeping the app's other fonts.
#[cfg(feature = "dyslexia-font")]
fn set_dyslexia_font(ctx: &Context, on: bool) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    if on {
        // `add_font` merges with fonts the app has set but egui has not loaded yet.
        ctx.add_font(FontInsert::new(
            DYSLEXIA_FONT,
            egui::FontData::from_static(include_bytes!(
                "../assets/AtkinsonHyperlegible-Regular.ttf"
            )),
            vec![InsertFontFamily {
                family: egui::FontFamily::Proportional,
                priority: FontPriority::Highest,
            }],
        ));
        return;
    }
    // Fonts can't be read before the first pass, when no visitor can have switched this off.
    let mut fonts = if ctx.cumulative_pass_nr() == 0 {
        egui::FontDefinitions::default()
    } else {
        ctx.fonts(|fonts| fonts.definitions().clone())
    };
    fonts.font_data.remove(DYSLEXIA_FONT);
    for family in fonts.families.values_mut() {
        family.retain(|name| name != DYSLEXIA_FONT);
    }
    ctx.set_fonts(fonts);
}

/// The "Display" menu. Returns `true` when a choice changed, so the app can save it.
pub fn prefs_menu(ui: &mut Ui, prefs: &mut Preferences) -> bool {
    let before = *prefs;
    // Stays open while choosing: the default closes on any click inside.
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    MenuButton::new("Display").config(config).ui(ui, |ui| {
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
        ui.checkbox(&mut prefs.dyslexia, "Dyslexia-friendly text");
        // Applied on release: zooming mid-drag would move the slider under the pointer.
        let dragging = egui::Id::unique("sk-text-size");
        let mut scale = ui
            .data(|d| d.get_temp(dragging))
            .unwrap_or(prefs.font_scale.value());
        let slider = egui::Slider::new(&mut scale, FontScale::MIN..=FontScale::MAX)
            .step_by(0.25)
            .text("Text size");
        let response = ui.add(slider);
        if response.dragged() {
            ui.data_mut(|d| d.insert_temp(dragging, scale));
        } else {
            ui.data_mut(|d| d.remove_temp::<f32>(dragging));
            if response.drag_stopped() || response.changed() {
                prefs.font_scale = FontScale::new(scale);
            }
        }
        if ui.button("Reset display settings").clicked() {
            *prefs = Preferences::default();
        }
    });
    *prefs != before
}

/// Who is signed in, as the app last learned from the site's `me` route.
///
/// **Stability: Experimental** · **Contexts: browser | native**
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Account {
    /// Nobody, or not known yet.
    #[default]
    SignedOut,
    /// A member.
    SignedIn {
        /// Their name.
        handle: String,
    },
}

/// What the visitor chose in [`account_menu`]. The app makes the call (with
/// `spodeian_site::client`) and updates its [`Account`].
///
/// **Stability: Experimental** · **Contexts: browser | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccountAction {
    /// Open the sign-in page or dialog.
    SignIn,
    /// End this session.
    SignOut,
    /// Download everything held about the member.
    Export,
    /// Delete the account. Only returned after the member has typed their own name; post that
    /// name (the [`Account`]'s handle) as `{"handle": …}` to `DELETE_ACCOUNT`. The server may
    /// answer 401 "Sign in again to delete the account" when the session is older than ten
    /// minutes, so the app must handle that.
    Delete,
}

/// "Sign in" for nobody; for a member a menu with export, sign-out and delete. Deleting asks
/// for the member's name first. Returns the choice made this frame, if any.
pub fn account_menu(ui: &mut Ui, account: &Account) -> Option<AccountAction> {
    let typed = egui::Id::unique("sk-delete-name");
    let Account::SignedIn { handle } = account else {
        // However the member got signed out, a name typed earlier must not carry over.
        ui.data_mut(|d| d.remove_temp::<String>(typed));
        return ui
            .button("Sign in")
            .clicked()
            .then_some(AccountAction::SignIn);
    };
    let mut chosen = None;
    // Stays open while typing: the default closes on any click inside.
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let (_, menu) = MenuButton::new(format!("Account: {handle}"))
        .config(config)
        .ui(ui, |ui| {
            if ui.button("Export my data").clicked() {
                chosen = Some(AccountAction::Export);
            }
            if ui.button("Sign out").clicked() {
                chosen = Some(AccountAction::SignOut);
            }
            ui.separator();
            let mut name = ui.data(|d| d.get_temp::<String>(typed)).unwrap_or_default();
            let label = ui.label("Type your name to delete the account");
            let field = ui.text_edit_singleline(&mut name);
            field.labelled_by(label.id);
            let matches = name.trim().eq_ignore_ascii_case(handle);
            if ui
                .add_enabled(matches, egui::Button::new("Delete account"))
                .clicked()
            {
                chosen = Some(AccountAction::Delete);
            }
            ui.data_mut(|d| d.insert_temp(typed, name));
            if chosen.is_some() {
                ui.data_mut(|d| d.remove_temp::<String>(typed));
                ui.close();
            }
        });
    if menu.is_none() {
        // Closed with Escape or a click outside: the next opening starts empty, so a stray
        // click cannot find Delete already enabled.
        ui.data_mut(|d| d.remove_temp::<String>(typed));
    }
    chosen
}

fn href(site: &SiteManifest, path: &str) -> String {
    if cfg!(target_arch = "wasm32") || !path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{}{path}", site.base_url)
    }
}

/// Brand name, primary pages, the display menu and the About button. Returns `true` when
/// a display preference changed.
pub fn site_top_bar(ui: &mut Ui, site: &SiteManifest, state: &mut SiteUiState) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.heading(site.brand.name);
        for page in site.pages.iter().filter(|p| p.nav == Nav::Primary) {
            ui.hyperlink_to(page.nav_label, href(site, page.path));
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
                    ui.hyperlink_to(link.label, href(site, link.href));
                }
            }
            for page in site.pages.iter().filter(|p| p.nav == Nav::FooterOnly) {
                ui.hyperlink_to(page.nav_label, href(site, page.path));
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
#[cfg(not(spodeian_production))]
pub fn draft<R>(ui: &mut Ui, label: &str, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.group(|ui| {
        let warn = ui.visuals().warn_fg_color;
        ui.label(RichText::new(format!("Draft: {label}")).color(warn));
        add_contents(ui)
    })
    .inner
}

/// Where the app's data is kept and whether the browser may clear it.
#[cfg(feature = "persist")]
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

    #[cfg(feature = "dyslexia-font")]
    #[test]
    fn dyslexia_mode_swaps_the_font_in_and_out() {
        let ctx = Context::default();
        let frame = |prefs: &Preferences| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                apply_prefs(ui.ctx(), &SITE, prefs);
                ui.label("Legible");
            });
            output.textures_delta.clear();
        };
        let first = || {
            ctx.fonts(|fonts| {
                fonts.definitions().families[&egui::FontFamily::Proportional][0].clone()
            })
        };
        let on = Preferences {
            dyslexia: true,
            ..Preferences::default()
        };
        let off = Preferences::default();

        // Fonts the app set for itself, before the first frame.
        let mut own = egui::FontDefinitions::default();
        own.families
            .entry(egui::FontFamily::Name("brand".into()))
            .or_default()
            .push("Hack".to_owned());
        ctx.set_fonts(own);
        frame(&off);
        let usual = first();
        // New fonts take effect on the following frame.
        frame(&on);
        frame(&on);
        assert_eq!(first(), DYSLEXIA_FONT);
        // The app replaces its fonts while the mode is on.
        frame(&on);
        ctx.set_fonts(egui::FontDefinitions::default());
        for _ in 0..3 {
            frame(&on);
        }
        assert_eq!(first(), DYSLEXIA_FONT);
        ctx.set_fonts({
            let mut own = ctx.fonts(|fonts| fonts.definitions().clone());
            own.families
                .entry(egui::FontFamily::Name("brand".into()))
                .or_default()
                .push("Hack".to_owned());
            own
        });
        frame(&off);
        frame(&off);
        assert_eq!(first(), usual);
        ctx.fonts(|fonts| {
            let brand = egui::FontFamily::Name("brand".into());
            assert!(fonts.definitions().families.contains_key(&brand));
        });
    }

    #[test]
    fn the_apps_own_style_survives() {
        let ctx = Context::default();
        ctx.all_styles_mut(|style| {
            style.spacing.item_spacing = egui::vec2(10.0, 10.0);
            style.animation_time = 0.5;
        });
        let calm = Preferences {
            motion: Some(MotionPreference::Reduced),
            dyslexia: true,
            ..Preferences::default()
        };
        for prefs in [Preferences::default(), calm, calm, Preferences::default()] {
            apply_prefs(&ctx, &SITE, &prefs);
        }
        let style = ctx.global_style();
        assert_eq!(style.animation_time, 0.5);
        assert!((style.spacing.item_spacing.y - 10.0).abs() < 0.01);
    }

    #[test]
    fn a_typed_name_does_not_outlive_the_menu() {
        let typed = egui::Id::unique("sk-delete-name");
        let ctx = Context::default();
        let signed_in = Account::SignedIn {
            handle: "demo".into(),
        };
        let frame = |account: &Account| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert_eq!(account_menu(ui, account), None);
            });
            output.textures_delta.clear();
        };
        ctx.data_mut(|d| d.insert_temp(typed, "demo".to_string()));
        // The menu is closed, so the leftover is dropped.
        frame(&signed_in);
        assert_eq!(ctx.data(|d| d.get_temp::<String>(typed)), None);
        ctx.data_mut(|d| d.insert_temp(typed, "demo".to_string()));
        frame(&Account::SignedOut);
        assert_eq!(ctx.data(|d| d.get_temp::<String>(typed)), None);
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
            #[cfg(not(spodeian_production))]
            draft(ui, "prices", |ui| ui.label("TBC"));
            #[cfg(feature = "persist")]
            storage_panel(ui, &StorageDiagnostics::default());
        });
        // No renderer takes the font atlas here.
        output.textures_delta.clear();
        assert!(state.about_open);
    }
}
