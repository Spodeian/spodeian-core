#!/usr/bin/env bash
# Builds fixture sites and runs the shared Playwright suite against each (plan §6.2 r7).
#
#   bash tools/fixtures.sh          all of them, FIXTURE_JOBS (default 3) at a time
#   bash tools/fixtures.sh <site>   one of them
#
# Needs Node, Playwright Chromium and Firefox, cargo-leptos, Trunk and worker-build.
set -euo pipefail
cd "$(dirname "$0")/../fixtures"

if [ -n "${1:-}" ]; then
  # `xtask build` calls wrangler to measure a Worker.
  export PATH="$PWD/node_modules/.bin:$PATH"
  cd "$1"
  if [ "$1" != worker-passkeys ]; then
    cargo xtask css --out public/kit.css
    cargo xtask build --env preview
  fi
  cd e2e
  # Its own results folder: each run empties the one it uses.
  npx --no-install playwright test --output test-results
  exit
fi

# A fresh worktree has no packages; reinstall only when the lock file changed.
packages=$(git hash-object package-lock.json)
if [ "$(cat node_modules/.lock-hash 2>/dev/null)" != "$packages" ]; then
  npm ci
  echo "$packages" >node_modules/.lock-hash
fi

logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
sites=(site-* worker-passkeys)
running=0 failed=0 port=${E2E_PORT:-8800}
for site in "${sites[@]}"; do
  if [ $running -ge "${FIXTURE_JOBS:-3}" ]; then
    wait -n || true
    running=$((running - 1))
  fi
  {
    status=0
    E2E_PORT=$port bash ../tools/fixtures.sh "$site" >"$logs/$site.log" 2>&1 || status=$?
    echo $status >"$logs/$site.status"
  } &
  running=$((running + 1))
  port=$((port + 1))
done
wait
for site in "${sites[@]}"; do
  status=$(cat "$logs/$site.status" 2>/dev/null || echo unknown)
  echo "== $site: exit $status"
  cat "$logs/$site.log"
  [ "$status" = 0 ] || failed=1
done
exit $failed
