# Spodeian Template & Ecosystem Integration Guide

How the two application templates, `efficient-leptos-template` and `efficient-egui-template`,
use the `spodeian-core` crates. The templates are still on core v5.2.0, and this guide describes
them as they are on that release: its snippets and features do not apply to v6.0.0.

---

## 1. Choosing the Right Template

| Template | Primary Use Case | Crates Included | Deployment Targets |
|---|---|---|---|
| **`efficient-leptos-template`**, edge mode (`-d include_desktop=false`) | Content sites, SEO landing pages, static dashboards, interactive calculators, PWAs | `shared`, `app`, `web`, `ssg`, `api` (optional) | Static SSR + WASM hydration on Cloudflare or another static host |
| **`efficient-leptos-template`**, desktop mode (default) | Apps that ship **both** a pre-rendered website **and** a Tauri v2 app sharing one DOM UI | `shared`, `app`, `web`, `ssg`, `desktop`, `api` (optional) | The web release above **and** Windows/macOS/Linux plus Android/iOS (`-d include_mobile=false` drops mobile) |
| **`efficient-egui-template`** | Custom 2D/3D viewports, CAD/audio/science workstations, high-FPS plotting, immediate-mode canvases | `shared`, `app`, `egui-app`, `xtask`, `desktop` (optional), `api` (optional) | Native desktop (`winit` + `wgpu`/`glow`), a static site with the WASM app at `/app/`, Android/iOS (`-d include_mobile=false` drops them) |

`crates/api` is a JSON API on a Cloudflare Worker, served under `/api/*` next to the static files.

---

## 2. Consuming `spodeian-core`

Each crate is a separate git dependency, pinned to a release tag. There is no umbrella crate:
depend on the crates you use. The templates declare them once, in the root `Cargo.toml`:

```toml
[workspace.dependencies]
# Both templates
spodeian-parallel  = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^1.1.0" }
spodeian-tokens    = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^1.3.0" }
spodeian-telemetry = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^1.3.0" }
spodeian-export    = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^2.1.2" }
spodeian-web-utils = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^1.3.2" }
spodeian-persist   = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^0.2.2" }
spodeian-leptos-ui = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^0.3.2" }
# Leptos template
spodeian-cache     = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^1.4.1" }
# egui template
spodeian-ui        = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^1.5.0" }
spodeian-site      = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^0.3.2" }
```

A member crate then takes what it needs, with the features it needs:

```toml
[dependencies]
spodeian-ui = { workspace = true, features = ["site"] }
```

| Crate | Features the templates enable |
|---|---|
| `spodeian-ui` | `site` (egui adapter for the site kit), `accesskit` (`spodeian_ui::web::install_accesskit`) |
| `spodeian-site` | `web` (browser runtime), `build` (only in `xtask`) |
| `spodeian-leptos-ui` | `ssr` (egui template's `xtask`, which renders the static pages) |

The [root README](../README.md) lists every crate. Enabling `spodeian-site`'s `accounts` feature
also needs a `webauthn-rs-core` patch ([`PATCH.md`](../vendor/webauthn-rs-core/PATCH.md)).

---

## 3. Parallel Compute Across Native `rayon` and `wasm32` (`spodeian-parallel`)

Browser WebAssembly without `SharedArrayBuffer` cannot run Rayon's worker threads.
`spodeian-parallel` gives the same code a sequential fallback there:

```rust
use spodeian_parallel::prelude::*;

pub fn harmonic_batch(inputs: &[f32]) -> Vec<f32> {
    // Rayon on native targets (desktop, Tauri, SSR), a sequential iterator on wasm32.
    inputs.par_iter().map(|&x| (x * 2.5).sin()).collect()
}
```

The prelude also has `join`, `current_num_threads()` and `is_hardware_parallel()`. Both templates
keep their parallel work in `crates/shared`. The Leptos template also enables `+simd128` for
`wasm32` in `.cargo/config.toml`; the egui template does not.

---

## 4. WebGPU Graphics & WGSL Compute

The egui template draws with `wgpu` by default. For hardware without Vulkan, Metal, DirectX 12 or
WebGPU, build with `glow` instead:
`--no-default-features --features accesskit,persistence,glow`.

Core has no GPU compute crate; WGSL compute kernels live in downstream crates, and neither template depends on them. In a browser, `spodeian_web_utils::has_webgpu_support()` tells
you whether `navigator.gpu` exists before you start an async GPU setup.

---

## 5. Tauri v2 IPC Bridge (`efficient-leptos-template`, desktop mode)

Heavy local compute belongs in the Rust backend, `crates/desktop/src/lib.rs`, as a
`#[tauri::command]` listed in `tauri::generate_handler!`:

```rust
#[tauri::command]
pub fn compute_harmonic_sweep_native(
    config: shared::ParametricPreviewConfig,
    multipliers: Vec<f32>,
    samples: usize,
) -> Vec<Vec<(f32, f32)>> {
    config.batch_harmonic_sweep(&multipliers, samples)
}
```

`crates/app/src/tauri_bridge.rs` re-exports the two calls the UI needs from
`spodeian-web-utils`. Arguments go in as a JSON object (or `""` for none) and the result comes
back as JSON text:

```rust
use spodeian_web_utils::{invoke_tauri_command, is_tauri_desktop};

pub async fn native_runtime_summary() -> Option<String> {
    // `false` in a normal browser: stay there and compute in WASM through `shared`.
    if !is_tauri_desktop() {
        return None;
    }
    invoke_tauri_command("desktop_runtime_summary", "").await.ok()
}
```

---

## 6. Shared State, Storage and Logging

- `spodeian_persist::UndoStack` is the bounded undo/redo history for any UI framework
  (`spodeian_ui::UndoStack` re-exports it for egui apps with the `persist` feature).
- The Leptos template stores state with `spodeian-cache` (`PreferentialStore`,
  `AsyncTieredStore`). The egui template uses `spodeian_persist::WebStateStore` in the browser.
- `spodeian_telemetry::init_default()` logs to stdout on desktop, the browser console on the web,
  logcat on Android and the unified system log (os_log) on iOS.

---

## 7. Building the Static Web Release

### Leptos template

`scripts/build-web.sh` runs `cargo leptos build --release` (the `ssg` binary with `ssr`, the `web`
bundle with `hydrate`), then `ssg`, which renders every route into `target/site` and finishes the
output with `spodeian_web_utils::pwa`:

```rust
use spodeian_web_utils::pwa::{
    finalise_static_site, generate_robots_txt, generate_sitemap_xml, html_files, strip_nonce,
};
use std::path::Path;

fn finish(site: &Path, base_url: &str) -> std::io::Result<()> {
    let pages = html_files(site);
    for page in &pages {
        strip_nonce(page)?; // per-request nonces mean nothing in a static file
    }
    let routes = [("/", "1.0"), ("/about", "0.8")]; // (path, sitemap priority)
    std::fs::write(site.join("sitemap.xml"), generate_sitemap_xml(base_url, &routes))?;
    std::fs::write(site.join("robots.txt"), generate_robots_txt(base_url))?;
    // Puts the inline script hashes into `_headers` and the precache list into `sw.js`.
    finalise_static_site(site, &pages)?;
    Ok(())
}
```

The template's `_headers` sets the CSP (no `unsafe-eval`, inline scripts allowed by hash) and
long-lived caching for the content-hashed files under `/pkg/`.

### egui template

`cargo xtask build` uses the site kit (`spodeian-site` with `build`) to write the static pages and
the app at `/app/` into `dist/public`. See [Moving an egui app onto the site kit](EGUI_APPS.md).
