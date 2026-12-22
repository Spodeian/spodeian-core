% Spodeian Core API Documentation

Shared Rust libraries of the Spodeian ecosystem: parallelism, caching and persistence, design
tokens, telemetry, bounded export, web utilities, `egui` and Leptos UI primitives, the site kit,
provenance tracking, and static auditing.

Each release is tagged `v<version>` on `main`. Depend on individual crates by git tag:

```toml
spodeian-cache = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.1.0", version = "^1.4.0" }
spodeian-ui = { git = "https://github.com/Spodeian/spodeian-core", tag = "v5.1.0", version = "^1.4.0" }
```

Use the bar at the top of any page to switch between `main` (latest release) and `dev`, and
between native and `wasm32-unknown-unknown` targets. When switching from a crate or module page,
the switcher tries the matching path on the target view first and falls back to that view's index
if the item does not exist there.
