#![deny(missing_docs)]
//! Universal egui components and application shell for Spodeian projects.
//!
//! **Stability: Stable** — semver-guaranteed since v1.0
//!
//! Provides responsive ScreenConstraints, WCAG 2.1 AAA accessible theming, and layout primitives.

pub mod accessibility;
pub mod command_palette;
pub mod layout;
#[cfg(feature = "telemetry")]
pub mod log_viewer;
pub mod pacing;
#[cfg(feature = "site")]
pub mod site;
pub mod task;
#[cfg(feature = "telemetry")]
pub mod telemetry_modal;
pub mod theme;
#[cfg(feature = "persist")]
/// Undo/redo history; lives in `spodeian-persist` so non-egui apps can use it too.
pub use spodeian_persist::undo;
#[cfg(feature = "accesskit")]
pub mod web;
pub mod widgets;

#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub use accessibility::{configure_accessible_focus, render_accessibility_panel};
#[doc = "**Stability: Experimental** — introduced in v3.0.0"]
pub use command_palette::{
    CommandEntry, CommandPaletteWidget, detect_shortcut_conflicts, normalize_shortcut_hint,
};
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub use layout::ScreenConstraints;
#[cfg(feature = "telemetry")]
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub use log_viewer::{LogConsoleWidget, LogLevelFilter};
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub use pacing::ReactiveFramePacer;
#[cfg(feature = "telemetry")]
#[doc = "**Stability: Experimental** — introduced in v3.0.0"]
pub use telemetry_modal::{render_kpi_card, render_telemetry_dashboard_modal};
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub use theme::{ThemeMode, apply_palette, apply_theme, visuals_from_palette};
#[cfg(feature = "persist")]
#[doc = "**Stability: Experimental** — introduced in v3.0.0"]
pub use undo::UndoStack;
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub use widgets::{AccessibleSlider, PerformanceMetricCard, ThemePickerWidget};
