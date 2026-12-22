# Moving an egui app onto the site kit

What `efficient-egui-template` did (plan P7b and P7c), as the reference guide for downstream egui applications. The template is the worked example; this note lists what to change
and what went wrong on the way. Use core v5.1.0 or later.

## Steps

1. **Layout.** Move the web entry crate to `crates/egui-app` (the package may keep its name).
   Static files (`favicon.*`, icons, `manifest.json`) move to `public/`. Delete the
   hand-written `sw.js` and `_headers`: `xtask build` writes them.
2. **Manifest.** Add `crates/shared/src/site.rs` with a `SiteManifest`: the static pages
   (description 50 to 160 characters), and the app as an egui surface at `Mount::Page("/app/")`.
3. **xtask.** Add `crates/xtask` (renders the pages, calls `spodeian_site::build`), the
   `cargo xtask` alias in `.cargo/config.toml`, and `[workspace.metadata.spodeian]`.
   Generate the stylesheet once: `cargo xtask css --out public/kit.css`.
4. **Trunk.** `public_url = "/app/"`, output `dist/trunk`, and absolute links in
   `index.html`. Wrap the canvas in `<main>` with a visually hidden `<h1>` holding the app's
   name. (`xtask` passes Trunk its own output directory.)
5. **App.** Enable the `spodeian-ui` features `site` and `accesskit`, and eframe's
   `accesskit`. Call `spodeian_ui::web::install_accesskit` once, hold a `SiteUiState`, apply it
   with `spodeian_ui::site::apply_prefs`, save with `spodeian_site::web::save_web`, and show
   `spodeian_ui::site::prefs_menu` where the theme controls were. Remove the app's own theme,
   dyslexia, motion and text size state.
6. **Worker** (if any). `/api/health` returns `mode` and `routes`; `wrangler.toml` points at
   `dist/worker` and `dist/public`, has `[env.preview]`, and has no `[build]` section or
   single page fallback.
7. **Tests.** Point the browser tests at `/app/` and copy the template's
   `e2e/tests/egui.spec.ts`, changing the four values at its top. It loads the app once
   (`test.describe.serial` + `beforeAll`) for the first-screen checks—time to first frame,
   the accessibility tree, and focus recovery—so the multi-megabyte WASM bundle is not
   reloaded per test, while spec files run in parallel (do not force `workers: 1` in
   `playwright.config.ts`). The button that disappears must take its egui id with it (the
   last row of a list, or a row keyed with `push_id`): egui numbers widgets by position, so
   otherwise the next one inherits the focus and the test passes without recovery.
8. **Deploy.** Local and CI checks run `cargo xtask build --test --skip-check` (fast
   non-LTO build without `wasm-opt`); previews use `--env preview` (thin LTO); releases and
   `static.yml` use `cargo xtask build|deploy --env production` (fat LTO; skip duplicating
   the site build in `ci.yml` on `push` when `static.yml` already builds it on `main`).

## Check by hand what the move can break

- **Old links.** `/` is now a static page. If links of the form `/#…` were shared, redirect
  them to `/app/` from the pages' `<head>`.
- **Installed apps.** Keep the old identity: give `manifest.json` `"id": "/"` when its
  `start_url` changes. Delete the old service worker's caches by name.
- **Saved settings.** Old theme and accessibility choices are not read by the new
  preferences. Either carry them over or say so in the changelog. A saved
  `font_scale_multiplier` must be reset to 1.0, or it overrides the text size.
- **Settings with no control.** Anything the old accessibility panel set that core's Display
  menu does not (colour vision) needs its own control, bound to the shared preference.
- **Production URL.** The smoke check after `deploy` asks `base_url`; set the real domain.
