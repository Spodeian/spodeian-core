# Fixture sites

Small projects that use the kit the way a real one does (plan §6.2 rule 7).

```
npm ci --prefix fixtures        # once: Playwright, axe, wrangler
cd fixtures/site-static
cargo xtask css --out public/kit.css
cargo xtask build               # into dist/
cd e2e && npx playwright test   # serves with `xtask serve`; BASE_URL=… tests a deployment
```

| Fixture | Shape |
|---|---|
| `site-static` | pre-rendered pages, no wasm |
| `site-hydrate` | pre-rendered pages, hydrated whole |
| `site-islands` | two islands and one Worker route (needs `worker-build`) |
| `site-csr` | client-side app (needs Trunk) |
| `site-egui` | static pages around an egui app at `/app/` (needs Trunk) |
| `site-accounts` | static pages with `SignIn` and `AccountMenu` against a Worker with passkeys, profiles, moderation and image uploads on local D1, R2 and KV (Chromium only: a virtual authenticator stands in for a passkey). It is the community fixture of plan P12l and runs locally; it is never deployed |
