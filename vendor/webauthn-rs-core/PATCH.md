# Patched `webauthn-rs-core` 0.6.2

Upstream: https://github.com/kanidm/webauthn-rs, MPL-2.0 (these files stay under it).

Changes: no `deny(warnings)` or unused import; every `SystemTime::now()` is `crate::now()`, which reads `Date.now()` on
`wasm32-unknown-unknown`; `js-sys` for that target; the `SPODEIAN_WASM_PATCH` marker.

A project that uses `spodeian-site/accounts` adds to its workspace `Cargo.toml`:

```toml
[patch.crates-io]
webauthn-rs-core = { git = "https://github.com/Spodeian/spodeian-core", tag = "<the tag it uses>" }
```

Licence text: https://mozilla.org/MPL/2.0/
