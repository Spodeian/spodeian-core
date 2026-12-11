#!/usr/bin/env bash
# Builds every fixture site and runs the shared Playwright suite against each (plan §6.2 r7).
# Needs `npm ci --prefix fixtures`, Playwright Chromium and Firefox, wrangler, cargo-leptos, Trunk and
# worker-build.
set -euo pipefail
cd "$(dirname "$0")/../fixtures"
# `xtask build` calls wrangler to measure a Worker.
export PATH="$PWD/node_modules/.bin:$PATH"
for site in site-*; do
  echo "== $site"
  (
    cd "$site"
    cargo xtask css --out public/kit.css
    cargo xtask build --env preview
    cd e2e
    npx --no-install playwright test
  )
done

echo "== worker-passkeys"
(cd worker-passkeys/e2e && npx --no-install playwright test)
