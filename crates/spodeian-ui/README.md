# `spodeian-ui`

[![License: PolyForm Noncommercial 1.0.0](https://img.shields.io/badge/license-PolyForm%20Noncommercial%201.0.0-blue.svg)](../../LICENSE.md)
[![Status](https://img.shields.io/badge/stability-stable%20(v1.0)-success.svg)]()

**Universal egui UI shell components, responsive layout constraints, and diagnostic viewers.**

---

## Overview

`spodeian-ui` provides standardized UI components built on `egui`:

- **Responsive Screen Constraints (`ScreenConstraints`)**: Dynamic layout classification (`is_mobile`, `is_mobile_portrait`, `is_ultra_tight`) for responsive dashboards.
- **Log Console Widget (`LogConsoleWidget`)**: High-performance scrolling diagnostic log viewer consuming `spodeian-telemetry::LogRingBuffer`.
- **Reactive Frame Pacer (`ReactiveFramePacer`)**: Dynamic FPS throttle dropping to low idle refresh when inputs are stationary, saving CPU and laptop battery.
- **Accessible Theme Manager**: Applies WCAG AAA dark/light styling and high-contrast outlines directly to `egui::Context`.

---

## Quickstart

```rust
use spodeian_ui::ScreenConstraints;

let constraints = ScreenConstraints::from_dimensions(600.0, 800.0);
if constraints.is_mobile {
    // Switch to single-column stacked layout
}
```

## Features

- `persist`: `undo`, `UndoStack` and `site::storage_panel`.
- `telemetry`: the log viewer and telemetry dashboard.
- `dyslexia-font` (default): embeds Atkinson Hyperlegible for the `site` kit's dyslexia mode. The
  font is © Braille Institute of America under the [SIL Open Font License
  1.1](assets/AtkinsonHyperlegible-OFL.txt); ship that notice with an app that includes it.
- `site`, `accesskit`, `surface`: the site kit adapter, AccessKit wiring and the in-page runner.
