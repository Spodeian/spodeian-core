# Changelog

All notable changes to `spodeian-core` are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

## [Unreleased]

### Added

- `spodeian-site`: `Profiles::republish_batch` and `Republished` republish profiles a hundred at a
  time, resuming from a cursor.

### Fixed

- `cargo spodeian-audit`: a `--config` file that does not exist is now an error. It used to audit
  with the built-in rules without saying so.
- `spodeian-site`: a site with many members can republish. The `profiles-republish` route does one
  batch per request when given a body, and `xtask republish` posts them until none is left, waiting
  a minute and trying again (three times per batch) after the route's rate limit, a server error or
  a dropped connection. A request with no body still does everything at once.
- `spodeian-site`: `Profiles::take_down` removes files left at a handle that has no profile.

### Changed

- The list of repositories that get core bump PRs, and the workflow that opens them, moved to a
  private repository, so this repository no longer names private ones. Before the next release,
  `BUMP_TOKEN` must be a secret there. `scripts/bump-dependent.sh` stays here.
- `spodeian-audit`: `DocTruthConfig` presets now start with no `private_markers`, as the names are
  private. A caller that wants the visibility check sets them.
- `tools/release.sh` runs mutation tests (`cargo-mutants`) on the critical code changed since
  `main`, and a repo's `tools/release-steps.sh` where it has one. Core's builds both templates
  against the release when a commit is marked breaking. A repo with changed critical code needs
  `cargo-mutants` to release, or a listed `"mutation tests"` gap. `tools/coverage.sh` gains
  `critical <base>`.
- `spodeian-site`: `xtask ci` (alone, or with `--quick` / `--with "step name"`) now runs the repo's
  `tools/local-ci.sh`, where it has one. A repo's `tools/ci-steps.sh` must not call it. With the
  older flags (`--e2e`, `--env`, `--test`, `--skip-check`) it works as before, so `project.yml` and
  `templates/pre-push` are unchanged. `Command::Ci` goes in the next major version.
- The workspace is now licensed `MIT OR Apache-2.0` instead of PolyForm Noncommercial. Earlier releases keep their licence.
- `spodeian-site`: `xtask release` now runs the repo's `tools/release.sh`, so both release a commit
  the same way. A project needs that script (the templates ship it). It builds with the preview
  settings `ci-steps.sh` uses, not a production build; `xtask deploy` still gates production.
- `tools/coverage.sh`: a change that only adds `const` to functions needs no new test, as the run
  time is the same.

### Fixed
- `spodeian-site`: `xtask release` no longer refuses a `dev` that is behind `main` only by merge
  commits.
- `spodeian-site`: a client-rendered shell keeps `<meta charset>` ahead of the preference scripts.
- `spodeian-site`: with `pwa = true`, every page now registers the `sw.js` that `xtask` writes
  (not inside a Tauri window). A project's own registration can go.
- `spodeian-site`: `xtask check` and `build` pass `app/ssr`, `app/hydrate` and `web/hydrate` only
  where those features exist, so a project without them no longer needs `--skip-check`.
- `spodeian-site`: the wasm32 clippy of a client-rendered project lints `app`, `web`, what they
  depend on and the egui surfaces, not every member. A project without a `web` crate is linted as
  before. Islands and hydrate projects now lint their egui surfaces on wasm32 too.
- `spodeian-site`: a guard term found in a `.wasm` file says to declare the list with
  `GuardRules::for_build`; a struct literal in `SITE` ships the terms to the browser.

## [6.0.1] - 2026-12-24

No API changes: persist goes to 0.3.1, site to 0.4.1 and web-utils to 2.0.1.

### Changed

- `spodeian-persist`: migrating legacy keys, files or databases now leaves the originals in place, so
  rolling a release back still finds them. `AppStore::reset` deletes them with the primary state.

### Fixed

- `spodeian-site`'s `sw.js`: after a deploy a returning visitor could get the new HTML with the old
  JS or wasm. Code outside hashed names is now fetched network-first, and the precache stays as
  installed, so offline pages match their code.
- `spodeian-site`'s `sw.js`: offline, an address with a query now gets its page, and the 404 page
  no longer fails on hosts that redirect `/404.html`. Only the current build's cache is read.
  A visitor who already has the old worker can still see mixed builds after that first deploy,
  until they close all of the site's tabs.
- `spodeian-web-utils`: `_redirects` is no longer precached. A site with redirects could not install
  its service worker at all.
- `spodeian-site`: with `client = "islands"`, `finalise` gives Leptos's island loader an idle
  timeout in every page. Without one the islands can stay dead when the browser never goes idle.
  A site's own copy of this workaround can go.

## [6.0.0] - 2026-12-24

Breaking changes, so cache, telemetry, tokens, ui and web-utils go to 2.0.0, export to 3.0.0, and
persist, site and leptos-ui to the next 0.x minor. Parallel gains a feature (1.2.0); audit and
provenance only add to their APIs.

### Added (docs)

- `docs/MIGRATING.md`: how to move a hydrated Leptos site onto the kit.

### Breaking

- `spodeian-ui`'s license field is now `PolyForm-Noncommercial-1.0.0 AND OFL-1.1`, for the
  embedded font. A dependent's `cargo deny` fails until its `deny.toml` has the exception
  `{ crate = "spodeian-ui", allow = ["OFL-1.1"] }`.
- `spodeian-site`'s server traits and methods (stores, `Mailer`, `Outbox`, `Turnstile`, replay
  store, data holders, `Accounts::new`) return `SiteError` where they returned `String`. Implement
  them with `SiteError::backend(cause)`.
- A failing profile, moderation or upload store no longer shows its own error message to the
  visitor; they see a fixed sentence, and the message is logged by the store.
- Parameter order: `spodeian_site::web::apply_for_site(site, prefs)` and
  `spodeian_ui::render_telemetry_dashboard_modal(ctx, data, open)`.
- `spodeian-persist` has one `SaveOutcome`: `WebStateStore::take_outcome` now reports
  `Failed(StorageError)`, with a full quota as `StorageError::QuotaExceeded`, so its message text
  differs. It is no longer
  `Clone` or `PartialEq`.
- `LazyFile::set_content` returns `ExportError`, and the fallback parser given to
  `deserialize_with_fallback` returns `StorageError`.
- Pure functions across the workspace are `#[must_use]`, so ignoring a result now warns.
- `ThemeMode`, `ColorblindMode`, `MotionPreference` and `SpectrogramColormap` are now written in
  kebab-case (`"high-contrast-dark"`). The old PascalCase names are still read, so saved state
  loads, but a build on 5.x cannot read what 6.0 saves.
- `spodeian_site::build::{Report, Finding}` hold `Cow<'static, str>` where they held `&'static str`,
  implement `Deserialize`, and are `#[non_exhaustive]`.
- `spodeian-web-utils`' `pwa` placeholder scan (`PLACEHOLDER_ATTR`, `PlaceholderMatch`,
  `find_placeholders`, `check_placeholders`) is gone: use `spodeian_site::guard`, which also reports
  an unterminated attribute. Its `check_placeholders` takes `(name, html)` pairs and only returns
  what it found, so a caller must read its own files and fail a production build itself.
- `CliAccessibility::new(plain, json, no_color_flag)` is now
  `CliAccessibility { plain, json, no_color: no_color_flag }.resolve()`.
- `spodeian_leptos_ui::generate_json_ld_webapp` takes a `WebApp` with named fields.
- `export_to_csv`, `export_to_tsv` and `AsyncTieredStore`'s `get_many` and `remove_many` accept any
  string-like slices. A call that passes a literal empty slice may now need its type written.
- Browser code is behind a `web` feature in `spodeian-web-utils`, `spodeian-cache` and
  `spodeian-telemetry`. Turn it on if a wasm32 crate calls their browser functions or wants console
  logging and panic reports. `spodeian-persist` and `spodeian-ui` turn on what they use, as do
  `spodeian-leptos-ui`'s `hydrate` and `csr`.
- On wasm32 without `web` these are gone: `PreferentialStore`, `AsyncTieredStore` and the
  `spodeian_cache::web` module; `spodeian-web-utils`' download, clipboard and Tauri functions,
  `RuntimeTarget::detect`, `is_wasm_browser`, `has_webgpu_support` and `hardware_concurrency`.
  `init_telemetry` still runs, but writes no console output or panic report, including in a Worker.
- `spodeian-web-utils`' `pwa` module and `spodeian-export`'s `Directory` and `LazyFile` need the new
  `build` feature.
- `spodeian-leptos-ui` no longer depends on `spodeian-persist` or `spodeian-web-utils`, which it did
  not use.
- `spodeian-ui`'s `undo`, `UndoStack` and `site::storage_panel` need the new `persist` feature; its
  `log_viewer` and `telemetry_modal` need `telemetry`. The crate no longer depends on
  `spodeian-web-utils` or `serde`, and turns on `spodeian-telemetry/web` only with `telemetry`.
  The dashboard's copy button now uses egui's clipboard, so it also works in native apps.
- `spodeian-leptos-ui`'s `TelemetrySummary` and `telemetry_kpi_cards` need the new `telemetry`
  feature.
- `spodeian-site` pulls `tokio` only with the new `rt` feature (which `native` turns on). Without it,
  only `rt::now` and `rt::Instant` exist outside wasm32.
- `spodeian-site` is `no_std` (with `alloc`) without its new default `std` feature. If you turn
  default features off and use `rt`, ask for `std` or `rt`; serde impls are behind the new default
  `serde` feature.
- `spodeian-tokens`' serde impls are behind a default-on `serde` feature. Ask for it if you turn
  default features off.

### Changed

- Functions across the workspace that can be `const` now are.
- Every public item is documented, and each crate denies `missing_docs`.
- `cargo spodeian-audit --doc-truth <public|private|template>` runs the documentation checks,
  also available as `audit_doc_truth_workspace`.
- Every crate now states its minimum Rust version (`rust-version = "1.98.1"`).
- Shared dependencies (`serde`, `serde_json`, `thiserror`, `tracing`, `sha2`) no longer turn their
  default features on for the whole workspace; each crate asks for what it needs. `tracing`'s
  `attributes` feature is no longer switched on for you; ask for it if you use `#[instrument]`.
- `spodeian-parallel` has a `std` feature, implied by `parallel`. The crate is `no_std` without it.

### Fixed

- `tools/merge.sh` blocks on any latest review verdict other than `pass`. Before, a `fail`
  comment was ignored.
- A published-file store that fails is now logged.
- The coverage gate no longer asks for tests of a changed attribute line, and removes a coverage build
  folder that cargo cannot clean instead of counting its stale results.
- `spodeian-export` builds with `safetensors` or `jsonl` on its own; `safetensors` did not compile
  at all.
- `tools/merge.sh` reads and comments on pull requests through GitHub's REST API, so it runs where
  GraphQL is blocked (cloud agent sessions). It reads every page of comments and reviews.

### Added

- `spodeian-ui`'s `dyslexia-font` feature, on by default, embeds Atkinson Hyperlegible (54 KB,
  SIL OFL 1.1): with the `site` kit, dyslexia mode now changes the proportional font too.
- Newly issued sign-in links and session tokens in `spodeian_site::server` are held in a wrapper
  that is zeroed on drop and redacts `Debug`; the in-memory session lookup compares in constant
  time.
- `RattDictionary`'s getters and `LedgerRecord::is_tombstoned` are `const fn`.
- `spodeian-tokens` has `normalize_shortcut_hint` and `detect_shortcut_conflicts`; the egui and
  Leptos kits now share them.
- `CliAccessibility` implements `Default`.
- `estimate_storage_quota` and `request_storage_persistence` also answer in a Web Worker.
- `trigger_text_download_or_log`, `trigger_binary_download_or_log` and `copy_to_clipboard_or_log`
  in `spodeian-web-utils`. The old names stay.

## [5.2.0] - 2026-12-23

New API in most crates. `spodeian-parallel` is 1.1.0, `spodeian-tokens` and `spodeian-telemetry` 1.3.0,
`spodeian-ui` 1.5.0, `spodeian-site` and `spodeian-leptos-ui` 0.3.2, `spodeian-persist` 0.2.2, `spodeian-audit`
0.1.1, and `spodeian-cache`, `spodeian-export`, `spodeian-provenance` and `spodeian-web-utils` go up one patch.
No API was removed. Some things are stricter; see Changed.

### Added

- Rust API documentation (`cargo doc`) for both `main` and `dev`, built for both native
  and `wasm32-unknown-unknown` targets (`/main/`, `/main/wasm/`, `/dev/`, `/dev/wasm/`),
  is now published to GitHub Pages (`https://spodeian.github.io/spodeian-core/`) via
  `.github/workflows/docs.yml`, generated by the excluded Rust tool `tools/doc-site` with
  native `rustdoc` theming, search, `docs/API_DOCS.md` overview, and an in-page
  branch/target switcher bar.
- `spodeian-ui`: `task::{Task, CancelToken}` for background work with `Drop` cancellation
  and `ctx.request_repaint()`, plus `web::release_focus_for(canvas_id)` to key web
  surfaces by `canvas_id` instead of a single `OnceCell`.
- `spodeian-site`: `rt::spawn_background` for `Send` background futures outside a Tokio
  runtime; `spodeian-telemetry`: `server` feature to disable the global `RingBufferLayer`.
- `spodeian-parallel`: `par_map_min`, `par_for_each_min`, `recommended_threads`, and
  `init_pool_for_env` (respecting `RAYON_NUM_THREADS` and `LOCAL_CI_SLOTS`), plus
  parallel execution in `spodeian-site::build::finalise`, `spodeian-audit::audit_workspace`,
  and `spodeian-export` (`dir_walk`, `zip_archive::pack_zip_entries`).
- `spodeian-site`: `xtask check` and `xtask build` now run the §15.4 preview-binding
  isolation check for Worker projects (`worker = true`) and check `ratelimits`
  `namespace_id`s in addition to D1/KV/R2 bindings.
- `spodeian-leptos-ui`: `site::Draft` component (`#[cfg(not(spodeian_production))]`) with
  `data-spodeian-placeholder`, paired with `.sk-draft` / `.sk-draft-ribbon` styles in
  `spodeian-site::build::xtask::emit_kit_scss`.
- `spodeian-site`: `xtask::parse_args` now honours `SITE_ENV` (`dev`, `preview`,
  `production`/`prod`) as the default environment for `build`, `check`, `ci`, `finalise`,
  `doctor`, and `serve` when `--env` is omitted.
- `spodeian-site`: `SiteManifest::page(&self, id: &str)` const lookup helper and
  `GuardRules::for_build` (strips guard terms on non-test `wasm32` builds so forbidden
  words are not compiled into shipped `.wasm` binaries).
- `spodeian-site`: `build::html` renders pages and `Block`s to static HTML without `leptos`, and
  `SURFACE_LOADER_JS` is the one copy of the surface loader.
- `spodeian-audit`: `doc_truth::{DocTruthConfig, audit_doc_truth}` finds private names in public docs,
  crates missing from the README table, broken relative links and template leftovers.
- `spodeian-tokens`: the token enums also read kebab-case names, and most getters are `const fn`.
  `spodeian-persist`: `StorageDiagnostics` has serde. `spodeian-site`: so do `Preferences`, `Icon` and `ApiMode`.
- `tools/local-ci.sh` fails when an ignore in `deny.toml` is past its `review by YYYY-MM-DD` date, and
  `tools/deny-baseline.toml` is a starting `deny.toml`. Both reach every repo with the bump.
- `tools/local-ci.sh` adds each step's time and result to `.git/local-ci/times.tsv`, so slow steps can be
  compared across runs.

### Changed

- `spodeian-site`: the account, profile and moderation routes refuse a request body with a field they do
  not know. Core's own pages send none; a project with its own client should check what it sends.
- `spodeian-parallel`: on the web, and without the `parallel` feature, slice methods now need `Sync` items to
  read and `Send` items to change or sort, and sort closures must be `Fn + Sync`, as native builds with the
  feature always did.
- `spodeian-site`: `xtask check` and `build` fail for a Worker project whose preview is missing, or shares a
  binding or route with production, and an unknown `SITE_ENV` is an error.
- `spodeian-ui`: `site::draft` is left out of builds with `--cfg spodeian_production`.
- `spodeian-web-utils`: `pwa::populate_service_worker` returns `Ok(None)` when `sw.js` has no `'__BUILD_ID__'`
  to fill in. It still writes the list of files to cache.
- `spodeian-tokens`: a stored `FontScale` outside the allowed range is brought into it when read.

### Fixed

- `spodeian-site`: `rt::spawn` no longer panics outside a Tokio runtime: it runs the task there and
  then, blocking until it ends. Inside a runtime it still needs a `tokio::task::LocalSet`.
- `spodeian-parallel`: sequential/`wasm32` fallback `par_sort` / `par_sort_by` now use
  stable sorting and align `Send`/`Sync` bounds with Rayon; `spodeian-web-utils::pwa::populate_service_worker_with_exclusions`
  skips reading/hashing assets when `'__BUILD_ID__'` is already substituted; `spodeian-site::guard`
  uses a single case-insensitive scan without full-string `.to_lowercase()` allocations;
  `spodeian-site::build::finalise` reads each HTML page once across all checks.
- `spodeian-site`: `XtaskConfig::new` now strips multiple trailing `..` components
  (e.g. `crates/xtask/../..`) when normalizing the workspace root for Trunk,
  `spodeian-leptos-ui`: `render_document` now drains `SsrSharedContext::pending_data()`
  into a `<script>` before `</body>` so `<ErrorBoundary>` hydration has `__SERIALIZED_ERRORS`,
  and `spodeian-ui::site::draft` is now gated with `#[cfg(not(spodeian_production))]`.
- `spodeian-site`: `dist/.well-known/spodeian-app.json` now uses the project's
  `Cargo.toml` version (`[workspace.package].version` or `[package].version`) instead of
  `spodeian-site`'s crate version, and `finalise` no longer duplicates `'wasm-unsafe-eval'`
  in `_headers` when already present.
- `tools/local-ci.sh` runs a step once more, with half the jobs, when it failed for lack of memory.

### Removed

- `dependents.toml`: removed standalone crates.io libraries (`egui-web-accesskit` and
  `egui-focus-recovery`) from `[[tooling]]` so they remain independent of the Spodeian
  ecosystem's shared tooling and bump sync (D17).

## [5.1.0] - 2026-12-20

`spodeian-site` and `spodeian-leptos-ui` are 0.3.1; the other crates did not change. Nothing here is breaking.

### Added

- `tools/local-ci.sh` checks committed work in `_worktrees/<repo>--local-ci`, one folder per repo
  that stays built, where a `_worktrees` folder exists beside or above the main checkout.
  Separate workspaces inside the repo, such as fixture sites, stay built too.
- `tools/local-ci.sh`: `reads "paths" step ...` in `tools/ci-steps.sh` names all that a step reads, so
  that it runs again only when one of those files changes.
- `spodeian-site`: `UserData::account_deleted`, called for every holder once the account is gone. It
  erases again by default, so data saved while the account was being deleted (an upload, say) goes too.

### Changed

- `tools/local-ci.sh --quick` builds nothing when only text changed: `docs/`, `.github/`, and Markdown or
  licence files at the top of the repo. If a `.rs` file names the text or its folder, that
  crate and its dependents are checked. Before, a `README.md` edit checked the whole repo.

### Fixed

- `spodeian-leptos-ui`: Escape and Tab leave an embedded egui surface that is drawing slowly. Pressed
  soon after the keyboard entered it, they could be undone when egui caught up.
- `tools/local-ci.sh`: a run that was killed no longer keeps its share of the cores. Every later run
  on the machine used half of them, until two ran at once.
- `tools/local-ci.sh` names the linker `rust-lld.exe` instead of by its full path, so that a cargo
  config can give everyday builds the same value; a different one rebuilds every dependency.
- `spodeian-site`: three rarer ways a deleted or taken-down member's profile could stay public. An edit
  that lands while the account is being deleted is cleaned up after it; a takedown counts even if
  only its first write went through; and `Profiles::republish_all` now removes profile files whose
  account or profile is gone, which a failed clean-up may have left. It lists `/u/` and `/data/u/`
  to find them, so nothing else may be published at a profile's own address there.
  A project with its own `ProfileStore` should do as its documentation now asks: report `removed` when
  the handle has a takedown and, if it keeps accounts too, refuse `put` once the account is gone.

## [5.0.0] - 2026-12-19

`spodeian-site` and `spodeian-leptos-ui` are 0.3, `spodeian-tokens` 1.2, `spodeian-persist` 0.2.1
and `spodeian-export` 2.1.1. Breaking changes are marked below.

### Added

- `spodeian-site`: `xtask build` and `xtask ci` take `--test` (unoptimised, never deployable) and
  `--skip-check`; `xtask deploy --prebuilt` uploads the finished `dist/` of the commit, and
  `project.yml` now builds once. Preview builds use thin LTO, 16 codegen units and `opt-level = "s"`.
  **Breaking:** `Command::Build`, `Ci` and `Deploy` have new fields.
- `spodeian-persist`: `OpenOptions::with_dir` chooses the folder a native `AppStore` keeps its state
  in; Android and iOS need it.
- `spodeian-leptos-ui`: turning on both `csr` and `hydrate` is now a compile error with a clear message, and
  docs.rs builds with `ssr`. **Breaking** for a build that turned on both.
- `spodeian-tokens`: a `std` feature, on by default. Without it the crate is `no_std` with `alloc`, and `CliAccessibility::new` is left out.
- One-page `AGENTS.md` (with `CLAUDE.md` pointing to it), shared by every repo; the copy refuses to overwrite a repo's own.
- The files every repo shares live in `shared/`. The bump PR brings them with their checksums, and
  `local-ci.sh` fails a repo that edited one in place.
- `tools/repo.toml` with coverage of changed lines by class, quick runs that check only the changed
  crates and their dependents, `local-ci.sh --with`, and limits that stop a run on a full disk.
- `tools/merge.sh`, a `commit-msg` hook and a pull request template, shared by every repo (plan
  §18.5). `merge.sh` is the way into `dev`, and never merges into `main`.

### Changed

- `tools/release.sh` no longer takes `--accept-gaps`. It lets a check this machine cannot run through
  only while `tools/repo.toml` lists it under `[[gap]]` with a reason and a review date that has not
  passed. **Breaking** for a script that still passes the flag.
- `spodeian-export`: the Vorbis comment decoder reads its length words with checked reads instead of `unwrap`, so a cut-short block is an error as before.
- `xtask ci` no longer runs `cargo fmt` and `clippy` a second time inside its build step.

### Fixed

- `spodeian-site`: a member's public profile no longer comes back when the account is deleted or the
  profile taken down while `Profiles::republish_all` runs, or when something publishes it in the
  middle of the deletion. A handle claimed meanwhile keeps its new owner's files. Republishing now
  reads each row again before and after writing: two more D1 queries per profile.
- `spodeian-persist`: on iOS, `resolve_app_data_dir` is under `Library/Application Support`. It
  pointed into the top of the app's container, where a device lets nothing be written.
- `spodeian-site`, `spodeian-leptos-ui`: an emailed sign-in link now carries its address
  (`#{token}.{address}`), `SignIn` shows that address before it posts, and `email-link-finish`
  takes `{"token","email"}` and refuses any other address. **Breaking:** the server and the
  pages must be rebuilt together, and links sent before the upgrade no longer work. Someone can no longer send a
  signed-out visitor their own link and have it pass as the visitor's (P12-3). Links go only
  to printable-ASCII addresses, so none can look like another on the page; a member with an
  internationalised address can no longer ask for one.
- `spodeian-site`: after a sign-out, another open tab of the site could write the account's
  browser data back. `forgetAccount` now marks the account signed out (in the IndexedDB database
  `{site}.out`), and the new `saveForAccount` (`web::accounts::save_for_account`) refuses writes
  from a tab that learned of the member before that. Both take a Web Lock where the browser has
  them, so a write under way finishes before the data is removed (P12-1).
- `tools/local-ci.sh`: incremental builds and `rust-lld` linking make a warm one-crate quick run
  in core take 54 s instead of 127 s; a change inside a fixture site no longer widens a quick run.
- `tools/local-ci.sh`: a passed step is no longer reused after a change in `docs/` or `.github/`, and
  `tools/coverage.sh` no longer fails a critical file that holds nothing to run (re-exports only).
- `spodeian-site`: on sites sharing a cookie domain, the shared preferences cookie now wins over a
  site's own `localStorage`, so a change made on one app is not undone by another.
- `tools/local-ci.sh`: runs fewer build jobs when free memory is low, so a good commit no longer
  fails for lack of it.
- `spodeian-persist`: `OpenOptions::with_legacy_keys` no longer drops a database set by
  `with_legacy_database`.
- `spodeian-site` server: a request from a plain-`http` page on the same host no longer passes the
  `Origin` check of an HTTPS site.
- `scripts/bump-dependent.sh`: moves the version requirements along with the tag, and fails without
  opening a PR when the dependencies do not resolve. The v4.4.0 bump broke three dependents this way.

## [4.4.0] - 2026-12-12

`spodeian-site` and `spodeian-leptos-ui` are 0.2, `spodeian-ui` 1.4 and `spodeian-web-utils`
1.3.1. An implementation of `AccountStore` or `PublishStore` outside core needs the new methods.

### Fixed

- `xtask build --env production` no longer fails on `{{` or `{%` found in compiled wasm
  (closure names and format strings), which stopped every egui app's production build.
- The service worker precaches `dir/index.html` as `/dir/`, so an app served from a folder
  (egui at `/app/`) opens offline.
- `ReactiveFramePacer` no longer treats a focused window as input, so a focused egui app drops
  to its idle repaint rate instead of redrawing continuously.
- `install_accesskit` names eframe's hidden text box, so full-page egui apps no longer expose an
  unlabelled field to screen readers (only embedded surfaces were covered).

### Added

- Publish on write (plan §15.9): `Router::serve(prefix, store)` hands out published files
  (`GET`/`HEAD`, plain paths only, `nosniff`, 60-second cache) from a `PublishStore`
  (`R2Published` in a Worker, `MemoryPublished` in tests); `fill` fills a page template
  with escaped title, description, canonical and `<noscript>` text. `Profiles` (route id
  `PROFILE_EDIT`, `ProfileStore` with `D1Profiles`/`MemoryProfiles`, migration
  `0004_profiles.sql`) saves a member's bio and publishes `/u/{handle}` and
  `/data/u/{handle}.json`; it is registered with `Passkeys::holds`, so export includes the
  profile and deleting the account unpublishes both files. Fixture `site-accounts` shows it
  on R2 and D1.
- Image uploads (plan §15.9): `Uploads` (route id `UPLOAD`) checks type from the bytes (PNG,
  JPEG, WebP; SVG and HTML refused), that the claimed type matches, size, and dimensions
  (`Limits`), then stores under a random name in a per-member folder served by `Router::serve`
  as the checked type with `nosniff`. Export lists a member's files and deleting the account
  deletes them. `check_image` and `sniff_image` can be used on their own. `PublishStore` gains
  `list(prefix)`; an implementation outside core must add it. Headers are read, not pixels.
- Moderation (plan §15.9): `Moderation` with routes `REPORT`, `BLOCK`/`UNBLOCK`, `MUTE`/`UNMUTE`,
  `RELATIONS` (the member's own lists) and, for staff, `QUEUE` and `RESOLVE`. Taking a profile
  down (`Profiles::take_down`) deletes its files, keeps bulk republish from bringing it back and
  stops the member editing it. `ModerationStore` with `D1Moderation` and `MemoryModeration`,
  migration `0005_moderation.sql`; blocks and mutes are in the member's export and erased with
  the account, and reports lose their reporter. Blocks are lists the client applies; there is
  no content to hide yet.
- `xtask republish --env preview|production [--url https://…]`: calls the site's
  `profiles-republish` route with the Cloudflare Access service token in `CF_ACCESS_CLIENT_ID`
  and `CF_ACCESS_CLIENT_SECRET` (given to `curl` on stdin, never on a command line).
- `Profiles::republish_all` and the admin route `PROFILES_REPUBLISH`: rebuilds every published
  profile file from D1, identical to the first publish (`ProfileStore::list` pages by account
  id). A project calls it after changing its page template.
- `spodeian_leptos_ui::site::SignIn` and `AccountMenu`: passkey sign-in with an emailed-link
  fallback, and export, sign-out and delete, as plain markup plus one inline script (no wasm).
  Events `sk-account-changed` and `sk-account-ending` tell the app and other tabs.
  `spodeian_site::FORGET_ACCOUNT_JS`. Fixture `site-accounts`.
- `spodeian_ui::site::account_menu`, with `Account` and `AccountAction`: sign in, or export,
  sign out and delete (after typing the name), for the egui adapter.
- Accounts: `EXPORT` (everything held about the signed-in member, as a download) and
  `DELETE_ACCOUNT` (the member types their own name; their account, passkeys and sessions go
  in one transaction). `Passkeys::holds` registers a `UserData` for other places that keep a
  member's data, so export includes it and deletion erases it first. `AccountStore` gains
  `account` and `delete_user`; an implementation outside core must add them.

## [4.3.0] - 2026-12-12

`spodeian-ui` is 1.3. Everything below is for the site kit and is new; nothing existing changes.

### Added

- `Blocks`: the content blocks drawn as a page body, for projects that write no views.
- `spodeian_site::client`: `Endpoint` and `ApiClient`, a typed call to the site's Worker from
  the browser, and with feature `native` from desktop and mobile apps (`ApiClient::at`).
- `spodeian_site::web::bridge`: typed messages between a page and a surface.
- Embedded egui surfaces: the `EguiSurface` component and `spodeian_ui::web::run_surface`
  (feature `surface`). Tab and Escape leave a surface, and skip links pass it.
- `spodeian-site` feature `accounts`: passkey register and sign-in (`server::Passkeys`,
  `D1Accounts`, `ACCOUNTS_SCHEMA`). A project using it must patch `webauthn-rs-core`; see
  `vendor/webauthn-rs-core/PATCH.md`.
- Sessions: a `__Host-` cookie, `me`, session list, ending and sign-out routes, and
  `web::accounts::forget_account`. `Auth::Session` routes now work.
- Emailed one-time sign-in links (`Passkeys::email_links`), the fallback to passkeys.
- Accounts: Turnstile on registering and on asking for a link (`Passkeys::new` takes one);
  signed-in routes are rate-limited per account as well as per address.

## [4.2.0] - 2026-12-11

`spodeian-ui` is 1.2.

### Added

- `spodeian-ui`: the `site` feature (`site_top_bar`, `prefs_menu`, `about_window`,
  `apply_prefs`, `draft`, `storage_panel`) and the `accesskit` feature
  (`web::install_accesskit`).

### Changed

- **egui 0.38** (from 0.36). Apps must move `egui` and `eframe` together with this release.
  eframe 0.38 also saves web apps when the tab closes.

## [4.1.0] - 2026-12-11

`spodeian-persist` is 0.2: a dependent that asks for `^0.1` must ask for `^0.2`.

### Added

- `spodeian-persist`: `StoreHandle`, a non-async `AppStore` for egui, and
  `OpenOptions::with_legacy_database` to move a `WebStateStore` record into `AppStore`.
- `xtask deploy` refuses a Worker over `worker-budget-kb` (default 2048 KiB, compressed), before uploading it.
- `tools/fixtures.sh`, which `local-ci` runs when the fixtures' packages are installed.
- `fixtures/`: static, hydrate, islands (with a Worker), CSR and egui-web sites with a shared Playwright suite (plan §14.1).
- `xtask build` bundles `crates/api` with `worker-build` into `dist/worker`, and puts the preference scripts into a CSR project's shell.
- `spodeian-leptos-ui` `site` module (features `ssr`, `hydrate`, `csr`): `SiteShell`, `SiteNav`, `SiteFooter`, `PrefsControls`, `PageMeta` and `render_document`. `spodeian-site` gains `prefs::controls_script` and shell styles in `_kit.scss`, so the controls and the menu need no wasm.
- The `pre-push` hook that projects get (`crates/spodeian-site/templates/pre-push`), reusable `lib.yml` and `project.yml` workflows, and a per-feature check in `tools/ci-steps.sh`.
- `spodeian-site` pre-launch checks: page aliases become `301` rules; a production deploy refuses to break a live URL, to run without its Worker secrets or to send mail without SPF, DKIM and DMARC; `doctor --env production` checks the domain.
- `spodeian-site` `xtask`: `deploy` (migrations, `wrangler deploy`, smoke check), `serve`, `seed`, `rollback`, `release` and `doctor`; `ci --e2e` and the `local-ci` status. `.well-known/spodeian-app.json` names the build.
- `spodeian-site` 0.1.0 (Experimental): the `manifest` types of the site kit and the compile-time `SiteManifest::validate()`; the `prefs`, `guard` and `icons` modules; behind the `build` feature, the first two stages of the publish pipeline (content checks, formatting and lints, client build) and `dist/report.json`.
- `spodeian-site` `server` feature: `ApiMode`, a router built from `SITE.api` (same-origin, auth and body-size checks, all failing closed), problem+json errors, `/api/health`, and a `worker` 0.9 adapter; the enquiry route with live (Cloudflare Email) and preview (KV outbox) mailers; per-route rate limits, Turnstile and honeypot, and `Idempotency-Key` replay.

### Fixed

- `spodeian-persist`: natively, a save file that exists but cannot be read is now an
  error from `AppStore::open`, not an empty store that the next save would overwrite.
- `spodeian-persist`: state saved with a newer `SCHEMA` is refused, and legacy
  migration removes only the copies it could read.
- `xtask build` now copies `public/` and the cargo-leptos output into `dist/public`.
- The generated CSP allows `wasm-unsafe-eval` for builds that ship wasm.
- `xtask css` writes a header comment that is valid CSS.
- A static site may ship the wasm of an egui app mounted on its own path.
- A workspace root written as `<crate>/..` is tidied, which Trunk needs.

## [3.5.1] - 2026-12-01

### Fixed
- `spodeian-ui` 1.0.2: `ReactiveFramePacer::new` (and `Default`) panicked in browsers with "time not implemented on this platform", because `std::time::Instant::now()` is unsupported on `wasm32-unknown-unknown`. Any egui web app that created a pacer crashed on startup. It now uses `web_time::Instant` (`performance.now()` in browsers, `std::time::Instant` elsewhere). Found by the egui template's new end-to-end tests.

## [3.5.0] - 2026-11-29

### Added
- `spodeian-telemetry` 1.2.0: on Android, logs go to logcat (`paranoid-android`); on iOS, to the unified system log (`tracing-oslog`). Both are tagged with the app name. Before, mobile logs went to stdout, which Android discards.
- `spodeian-web-utils` 1.2.0: `invoke_tauri_command(command, args_json)` calls a Tauri v2 command from a wasm webview and returns its JSON result; outside Tauri it returns `WebUtilsError::Unavailable`. The README and integration guide named it `invoke_tauri_ipc`, which never existed.
- CI checks the crates the templates use for `aarch64-apple-ios` and the simulator on a macOS runner (the iOS target was installed but never built).

### Changed
- `UndoStack` moved from `spodeian-ui` (which requires egui) to `spodeian-persist` 0.1.3, so Leptos and other non-egui apps can use it. `spodeian_ui::UndoStack` and `spodeian_ui::undo` re-export it, so existing code keeps working (`spodeian-ui` 1.0.1). Its semver gate warns instead of failing on `module_missing` and `struct_missing`, because cargo-semver-checks reports items re-exported from another crate as removed.
- `docs/TEMPLATE_INTEGRATION_GUIDE.md` and the README match the current templates: two templates, `include_desktop`/`include_mobile`, `invoke_tauri_command`, tag v3.5.0.

## [3.4.0] - 2026-11-28

### Added
- `spodeian-persist` 0.1.2: `WebStateStore` (wasm32) keeps an app's serialized state as one IndexedDB record. It is loaded once at open and saved in the background: one write at a time, bursts coalesced, unchanged states skipped, and results reported through `take_loaded` / `take_outcome` plus an `on_change` callback for repaints. Saves queued before the load finishes never overwrite saved state. `LegacyLocations` lists local storage keys and IndexedDB databases from earlier code, which are cleared after the first successful save. `settled()` and `read_saved_state` support tests and tools.

### Fixed
- Apps using `save_state_multi_tier` on the web wrote state over 16 KB only to IndexedDB (or the Cache API), which `load_state_multi_tier_keys` never reads, so a reload restored an older local storage copy. `WebStateStore` replaces that path; the old functions are unchanged for compatibility.

## [3.3.0] - 2026-11-28

### Added
- `spodeian-cache` 1.3: `ContentAddressedStorage::collect_garbage` deletes content no named reference points at, keeping anything written in the last `GARBAGE_GRACE` (60 s) so a concurrent write is never swept. `put` of content that already exists now refreshes its timestamp for the same reason.

### Fixed
- `spodeian-cache`: overwriting or removing a named reference left the old content on disk forever, so native `AsyncTieredStore`, `PreferentialStore` and `TieredMemoryStore` directories grew with every update. They now collect garbage when opened; keep unnamed content out of their directories.
- `spodeian-persist` 0.1.1: native `save_state_multi_tier` without a disk path stored a new file under `<temp>/<cas_namespace>` on every save and never removed any. It now keeps one named entry per key and sweeps superseded copies, including ones left by earlier versions. With a disk path it no longer writes the unused CAS copy as well.

## [3.2.0] - 2026-11-28

### Added
- `spodeian-cache` 1.2: batch operations that run in one IndexedDB transaction: `IndexedDbStore::{put_many_bytes, get_many_bytes, delete_many}` and `AsyncTieredStore::{put_many, get_many, remove_many}`. Loading or saving N records costs one transaction instead of N sequential ones.

### Changed
- `spodeian-cache`: `PreferentialStore` repeat saves of a key to the same tier no longer delete it again from the tiers read after that one (the first save per session still does). A save still always clears tiers that would shadow the new value.

## [3.1.0] - 2026-11-23

### Added
- `spodeian-core`: Added `preset-egui`, `preset-leptos-edge`, `preset-leptos-desktop`, `kernel`, `wgpu`, and `schema` feature flags, plus `docs/TEMPLATE_INTEGRATION_GUIDE.md`.
- `spodeian-forecast`: Added GARCH(1,1) QMLE and Holt linear parameter estimation (`fit`).
- `spodeian-stats`: Added MacKinnon ADF critical values and p-value approximation.
- `spodeian-ui` / `spodeian-leptos-ui` / `spodeian-web-utils` / `spodeian-export` / `spodeian-parallel` / `sml-kernel`: Added searchable `CommandPalette`, PWA/share-link web helpers, SVG/HTML export helpers, parallel sweep helpers, and WGSL compute context utilities.

## [3.0.1] - 2026-11-17

### Fixed
- `spodeian-forecast`: `Garch11::filter_and_forecast` returned a first forecast two steps ahead. `filtered[t]` is now the variance of `residuals[t]` (`filtered[0]` is the sample variance) and `forecasts[0]` is the one-step-ahead variance. Covered by tests against hand-computed values.

## [3.0.0] - 2026-11-14

### Added
- `spodeian-persist`: versioned JSON/RON app-state persistence, backup recovery, and schema migration helpers.
- `spodeian-leptos-ui`: Leptos 0.8 theme/dyslexia DOM bridges, modal focus trapping, telemetry summary formatting, and `ErrorBoundaryRecovery`.
- `spodeian-provenance`: whole-token SPDX/CC `LicenseVerifier`, unified `LedgerRecord`, and deterministic `ATTRIBUTIONS.txt` renderer.
- `spodeian-stats`: normal/Student-t/chi2 CDF & quantiles, OLS/WLS/Ridge/Huber/HAC regressions, Jarque-Bera, ADF, KPSS, Ljung-Box, Hurst, and Engle-Granger cointegration.
- `spodeian-forecast`: Holt linear ETS, `KalmanFilter1D`, `Garch11`, split-conformal intervals, pinball loss, and Gaussian CRPS.
- `spodeian-audio`: pure-Rust WAV PCM 16/24/32f encoder/decoder, linear resampling, acoustic quality metrics, and zero-allocation tanh soft-clipper.
- `sml-runtime`: `SELF_OPTIMIZING_META_INTEGRATOR_WGSL` kernel, `test_meta_proptest_invariants`, and `sml_meta_bench`.
- `sml-py-bridge`: `PySelfOptimizingMeta`, `py_meta_integrate`, and `spodeian_ml_optim.py`.

### Changed
- Separated `AI-Examples` curriculum crates (`sml-candle`, `sml-tools`, curriculum `kernels/`/`weights/`) out of `spodeian-core` into a private repository.
- Salvaged `dir_walk` (`dir2txt`) and `serde_compat` (`u64_i64_compat`) into `spodeian-export`.

### Removed
- Removed deprecated shim crates `spodeian-ml-utils` and `spodeian-lake`.
