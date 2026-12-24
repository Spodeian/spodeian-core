# Moving a Leptos site onto the kit

The steps taken to move a pre-rendered, hydrated Leptos site with an enquiry form and a
Cloudflare Worker onto `spodeian-site`, as released in v5.2.0. Do them in order, one pull
request each. Steps 2 to 4 each depend on the one before only through `xtask`.

**Not yet tried:** `xtask deploy` to a preview, `xtask rollback`, and the deploy workflows
running in GitHub Actions. Treat step 6 as a plan, and correct this file when you run it.

## Before you start

Save what the old build produces, so each step can be compared with it: the list of files it
publishes, the pages' HTML, and screenshots in all four themes.

## 1. Describe the site once

- Write `pub const SITE: SiteManifest` in `crates/shared/src/site.rs`: pages (path, title,
  description, label, nav slot, sitemap priority), footer links and notices. Add
  `const _: () = SITE.validate();`.
- Make the views, the navigation, the footer and the page metadata read from `SITE`.
- Give the 404 page its own entry, so the build renders it.

Done when every page's title and description come from `SITE`.

## 2. Build with `xtask`

- Add `crates/xtask`, which calls `spodeian_site::build::xtask::main_with` with an
  `XtaskConfig` and a `render(&PageDef)` function. For a hydrated site, `render` renders the
  app's own shell for that path.
- Render with `to_html_stream_in_order`, and add the server context's pending data as a
  `<script>` before `</body>`. Without it, error boundaries fail to hydrate.
- If you build the hashed file names yourself, take the newest `hash.txt`: a dev build leaves
  an older release one behind, and the pages then link to files that do not exist.
- A full build (without `--test`) needs `cargo-leptos`, `wasm-bindgen`, `worker-build` and a
  global `wrangler` on `PATH`, on your machine and in CI.
- Set `[workspace.metadata.spodeian]` (`client`, `worker`, `pwa`) in the root `Cargo.toml`.
- Point `wrangler.toml` at the new output: `main = "dist/worker/index.js"` and
  `[assets] directory = "dist/public"`.
- Keep `__INLINE_SCRIPT_HASHES__` in the `script-src` of `_headers`; the build fills it in.
- Change `tools/ci-steps.sh` to build with `cargo run -p xtask -- build --env preview`.

Done when `dist/public` has the same pages, sitemap and assets as the old build.

## 3. Mark unfinished copy

- Enable the render-mode features of `spodeian-leptos-ui` in the app crate
  (`spodeian-leptos-ui/ssr` under `ssr`, `spodeian-leptos-ui/hydrate` under `hydrate`).
  Without one of them `spodeian_leptos_ui::site`, and so `<Draft>`, does not exist.
- Allow the production flag in `[workspace.lints.rust]`:
  `unexpected_cfgs = { level = "warn", check-cfg = ["cfg(spodeian_production)"] }`.
- Wrap placeholder copy in `<Draft>`.

Done when `build --env production` fails while a draft is left, and passes without one.

## 4. Take the styles from the kit

- Generate the stylesheet with `cargo run -p xtask -- css`, `@use` it from the site's own
  SCSS, and map the `--sk-*` variables to the site's colours.
- Delete the site's rules that the kit now provides, such as screen-reader-only text and the
  skip link.
- Commit the generated file, and add a test that it equals
  `spodeian_site::build::xtask::emit_kit_scss(&SITE)`.

Done when the screenshots match in all four themes.

## 5. Move the API onto the kit's server

- Declare the routes in `SITE.api`, and serve them with `spodeian_site::server`'s `Router`,
  choosing the live or preview mailer by `API_MODE`.
- In `wrangler.toml`, set `API_MODE = "off"` by default and `"preview"` under `env.preview`,
  with a KV namespace and rate-limit namespace of its own. Replace any placeholder KV id
  with a real preview namespace before deploying.
- Make the browser tests run the preview Worker (`wrangler dev --env preview`).

Done when a preview enquiry appears in the outbox.

## 6. Deploy with `xtask`

- Change every workflow and script that publishes the site, including release and static
  deploys, to build with `xtask build`, then delete the old build script.
- Check the hosting provider's own build settings: one that still publishes the old output
  folder would publish an empty site.
- The kit's `sw.js` replaces the site's own and leaves its old caches in visitors'
  browsers; decide whether to clear them.
- Still to do on the first site: deploy a preview, rehearse a rollback, and record the CI
  build time.
