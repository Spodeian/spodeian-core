# `spodeian-site`

The site kit. Each project writes one `pub const SITE: SiteManifest`; routes, navigation,
sitemap, meta tags and checks are generated from it.

**Stability: Experimental** until both client sites, the portal and one egui app use it.

The default features build for native, `wasm32-unknown-unknown`,
Android and iOS.

Without the default `std` feature the crate is `no_std` (with `alloc`): the manifest, validation,
preference scripts, icons and content guard. The default `serde` feature adds `Serialize` /
`Deserialize`. `rt` adds the async runtime facade outside wasm32.

The `build` feature adds `build::pipeline`, for a project's `xtask`. It reads
`[workspace.metadata.spodeian]` from the workspace `Cargo.toml`.
`xtask build --test` compiles unoptimised for tests, `--skip-check` leaves out fmt and clippy,
and `xtask deploy --prebuilt` uploads the `dist/` already built from this commit.
