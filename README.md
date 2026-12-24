# Spodeian Core

[![CI](https://github.com/Spodeian/spodeian-core/actions/workflows/ci.yml/badge.svg)](https://github.com/Spodeian/spodeian-core/actions)
[![Docs](https://github.com/Spodeian/spodeian-core/actions/workflows/docs.yml/badge.svg)](https://spodeian.github.io/spodeian-core/)
[![License: PolyForm Noncommercial 1.0.0](https://img.shields.io/badge/license-PolyForm%20Noncommercial%201.0.0-blue.svg)](LICENSE.md)

**Shared libraries of the Spodeian ecosystem: parallelism, caching and persistence, design tokens, telemetry, export, web utilities, egui and Leptos UI, a site kit, provenance and auditing.**

---

## Member Crates (12-Crate Workspace)

| Crate | Version | Role |
| :--- | :--- | :--- |
| [`spodeian-parallel`](crates/spodeian-parallel) | `1.1.0` | Parallel iteration through Rayon on native targets, with a sequential fallback on WebAssembly. |
| [`spodeian-cache`](crates/spodeian-cache) | `1.4.1` | Multi-tier caching: bounded in-memory cache, Cache API and IndexedDB in browsers, content-addressed storage on native. |
| [`spodeian-persist`](crates/spodeian-persist) | `0.2.2` | State persistence: versioned schema migration, atomic file snapshots with backup recovery, a keyframe+delta commit store and browser storage diagnostics. |
| [`spodeian-tokens`](crates/spodeian-tokens) | `1.3.0` | Design tokens: high-contrast themes, colorblind-safe palettes, responsive layout constraints and KaTeX definitions. |
| [`spodeian-telemetry`](crates/spodeian-telemetry) | `1.3.0` | `tracing` and panic-hook initialisation for native and WASM, with an in-memory log ring buffer. |
| [`spodeian-export`](crates/spodeian-export) | `2.1.2` | Bounded serialisation: CSV/TSV, JSON, JSONL, SafeTensors, WAV, compressed BSON, ZIP archives and PNG text chunks. |
| [`spodeian-web-utils`](crates/spodeian-web-utils) | `1.3.2` | Web DOM and Worker utilities: downloads, clipboard, Tauri platform probes and PWA build post-processing. |
| [`spodeian-ui`](crates/spodeian-ui) | `1.5.0` | `egui` shell components: command palette, theming, accessibility presets, frame pacing and log viewer. |
| [`spodeian-leptos-ui`](crates/spodeian-leptos-ui) | `0.3.2` | Leptos and web UI view models: theme and dyslexia bridges, focus trapping, telemetry summaries and error-boundary recovery. |
| [`spodeian-site`](crates/spodeian-site) | `0.3.2` | The site kit (experimental): one `const` manifest that describes a site's pages, surfaces, API routes and rules. |
| [`spodeian-provenance`](crates/spodeian-provenance) | `0.2.1` | SPDX license verification, an asset and model-weight provenance ledger, and `ATTRIBUTIONS.txt` generation. |
| [`spodeian-audit`](crates/spodeian-audit) | `0.1.1` | Static auditor (`cargo-spodeian-audit`) for license scope, legal and privacy routes, cookies, CSP and leaked secrets. |

Domain-specific ML, statistics, and application crates live in separate repositories. The `spodeian-core` umbrella crate and its feature presets were removed: depend on the crates you use.

---

## Using the Crates

Depend on each crate by git, pinned to a release tag:

```toml
spodeian-cache = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^1.4.1" }
spodeian-ui = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.2.0", version = "^1.5.0" }
```

A project that enables `spodeian-site`'s `accounts` feature must also patch `webauthn-rs-core`
([`PATCH.md`](vendor/webauthn-rs-core/PATCH.md)).

Guides: [egui apps](docs/EGUI_APPS.md) and
[template integration](docs/TEMPLATE_INTEGRATION_GUIDE.md), and
[moving a Leptos site onto the kit](docs/MIGRATING.md).
API documentation: [latest release (`main`)](https://spodeian.github.io/spodeian-core/main/) ([`wasm32`](https://spodeian.github.io/spodeian-core/main/wasm/)) and [`dev`](https://spodeian.github.io/spodeian-core/dev/) ([`wasm32`](https://spodeian.github.io/spodeian-core/dev/wasm/)) ([index](https://spodeian.github.io/spodeian-core/)).

---

## Storage & Memory Architecture

`spodeian-cache` and `spodeian-persist` coordinate multi-tier storage across desktop and browser environments:

```
┌────────────────────────────────────────────────────────┐
│               In-Memory Tier (RAM)                     │
│  - Format: Native Rust structs (BoundedMemoryCache)    │
│  - Latency: Sub-microsecond (< 1 µs)                   │
│  - Bounded Capacity: Prevents browser & desktop OOM    │
└──────────────────────────┬─────────────────────────────┘
                           │ (Eviction / Sync Write-Through)
                           ▼
┌────────────────────────────────────────────────────────┐
│   Persistent Backing (IndexedDB / Cache API / Disk CAS)│
│  - Format: Versioned JSON/BSON + CAS Blobs             │
│  - Capacity: Multi-megabyte to gigabyte quota          │
│  - Migration: Schema upgrades via `StateMigrator`      │
└────────────────────────────────────────────────────────┘
```

---

## Testing & Quality Assurance

```bash
bash tools/local-ci.sh --quick   # changed crates and what depends on them; before merging into dev
bash tools/local-ci.sh           # everything; what main requires
```

The main checks in [`tools/ci-steps.sh`](tools/ci-steps.sh), run by hand over the whole workspace:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace --profile ci
cargo test --doc --workspace
cargo check --workspace --target wasm32-unknown-unknown
```

---

## Engineering Tenets

- **No unsafe code, no warnings**: `unsafe_code = "deny"` across the workspace, and clippy runs with `-D warnings`.
- **Documentation**: every public item is documented, and the docs workflow fails on broken or private doc links.
- **Accessibility**: theme text and status colours meet WCAG 2.1 AA, and high-contrast text meets AAA (tested in `spodeian-tokens`).

---

## License

Licensed under the [PolyForm Noncommercial License 1.0.0](LICENSE.md). You may use,
change and share this software for any noncommercial purpose. For a
commercial license, contact [Spodeian](https://github.com/Spodeian). Earlier
releases keep the license they were published under.
