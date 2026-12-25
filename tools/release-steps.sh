#!/usr/bin/env bash
# Core's own release check (ecosystem plan §18.6), run by tools/release.sh: before a breaking
# change can be tagged, builds a Leptos and an egui dependent against this checkout.
#
#   bash tools/release-steps.sh <base>   breaking means a commit since <base> marked as one
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
base=${1:?usage: bash tools/release-steps.sh <base>}
# commit-msg holds every commit to these two marks.
if ! git log --format=%B "$base..HEAD" | grep -E '^[a-z]+(\([^)]*\))?!: |^BREAKING CHANGE: ' >/dev/null; then
  echo "dependents build: no breaking change"
  exit 0
fi
core=$(pwd -W 2>/dev/null || pwd)
url=https://github.com/Spodeian/spodeian-core
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Kept between releases, so only what changed is built again.
export CARGO_TARGET_DIR="$HOME/.cache/local-ci/dependents"
wasm=--target=wasm32-unknown-unknown

take() { # template
  git clone -q --depth 1 --branch dev "https://github.com/Spodeian/$1" "$work/$1"
  cd "$work/$1"
  # The tags become this checkout. The version requirements go too: a breaking release moves them.
  sed -i -E "
    /^webauthn-rs-core *=/ s#git = \"$url\", tag = \"[^\"]*\"#path = \"$core/vendor/webauthn-rs-core\"#
    s#^([A-Za-z0-9_-]+)( *=.*)git = \"$url\", tag = \"[^\"]*\"#\\1\\2path = \"$core/crates/\\1\"#
    \\#path = \"$core/# s#, *version = \"[^\"]*\"##
  " Cargo.toml
  # A dependency left on a tag would pass without testing this checkout.
  if grep -rn --include=Cargo.toml "git = \"$url" .; then
    echo "$1: the lines above still point at a tag"
    return 1
  fi
}

take efficient-leptos-template
cargo check -p shared -p app -p xtask --all-targets --features app/ssr
cargo check -p app -p web "$wasm" --features app/hydrate,web/hydrate
cargo check -p api --all-targets
cargo check -p api "$wasm"

take efficient-egui-template
cargo check --workspace --exclude desktop --all-targets --all-features
cargo check -p app -p shared -p egui-app "$wasm"
[ ! -f crates/api/Cargo.toml ] || cargo check -p api "$wasm"
echo "dependents build: both templates build against this checkout"
