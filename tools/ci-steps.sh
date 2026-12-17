# This repo's checks. Sourced by tools/local-ci.sh, which explains `step`, `fresh`, `slow`,
# `skip`, `gap` and `missing`. GitHub Actions repeats them on `main` and release tags
# (.github/workflows/ci.yml), along with what one machine cannot run.

step "fmt" cargo fmt --all -- --check
step "clippy" cargo clippy "${PKGS[@]}" --all-targets -- -D warnings
# Not --all-targets: that also runs every benchmark as a test. clippy above still builds them.
step "tests" run_tests --profile ci
step "doc tests" cargo test --doc "${PKGS[@]}"
step "wasm32 check" cargo check "${PKGS[@]}" --target wasm32-unknown-unknown
# The scripts' own tests: a --quick run needs them only when something they read changed.
script_paths=(tools shared .githooks .github dependents.toml)
if [ $_quick = 0 ] || [ -z "$_base" ] ||
  [ -n "$(git diff --name-only "$_base" -- "${script_paths[@]}"
    git ls-files --others --exclude-standard -- "${script_paths[@]}")" ]; then
  step "bump script" bash tools/test-bump-dependent.sh
  step "merge script" env MERGE_POLL=0.1 bash tools/test-merge.sh
  step "runner" bash tools/test-local-ci.sh
else
  skip "script tests" "no script changed"
fi
step "shared copies" bash tools/shared.sh check

# Each feature on its own (plan §10.3), and the browser and Worker features on wasm32 (§10.4).
# `cargo check` leaves dev-dependencies out, so no feature is switched on by a test.
features() {
  local status=0 c f
  for c in site leptos-ui tokens ui; do
    in_scope "spodeian-$c" || continue
    for f in "" $(sed -n '/^\[features\]/,/^\[[^f]/s/^\([a-z0-9_-]*\) = .*/\1/p' "crates/spodeian-$c/Cargo.toml"); do
      [ "$f" = default ] && continue
      cargo check -p "spodeian-$c" --no-default-features ${f:+--features "$f"} || status=1
      case $c:$f in
        *:web | *:server | *:hydrate | *:csr | ui:accesskit | ui:site | site:accounts) cargo clippy -p "spodeian-$c" --features "$f" \
          --target wasm32-unknown-unknown -- -D warnings || status=1 ;;
      esac
    done
  done
  return $status
}
slow step "feature sets" features
# What a --quick run keeps of it: each of those crates with every feature off.
bare_features() {
  local status=0 c
  for c in site leptos-ui ui; do
    in_scope "spodeian-$c" || continue
    cargo check -p "spodeian-$c" --no-default-features || status=1
  done
  return $status
}
[ $_quick = 0 ] || step "bare features" bare_features

if [ -n "${CHROMEDRIVER:-}" ]; then
  slow step "wasm browser tests" env CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
    WASM_BINDGEN_TEST_TIMEOUT=120 cargo test --target wasm32-unknown-unknown --lib --tests \
    -p spodeian-cache -p spodeian-telemetry -p spodeian-web-utils -p spodeian-persist -p spodeian-ui \
    -p spodeian-site --features spodeian-site/web
else
  slow gap "wasm browser tests" "set CHROMEDRIVER to match your Chrome"
fi

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  slow gap "android check" "set ANDROID_NDK_HOME"
elif command -v cargo-ndk >/dev/null; then
  slow step "android check" cargo ndk -t arm64-v8a check --workspace
else
  slow missing "android check" cargo-ndk
fi

ios_crates=()
for c in cache export leptos-ui parallel persist site telemetry tokens ui web-utils; do
  ios_crates+=(-p "spodeian-$c")
done
if [ "$(uname)" = Darwin ]; then
  for target in aarch64-apple-ios aarch64-apple-ios-sim; do
    slow step "ios clippy $target" cargo clippy --target "$target" --all-targets "${ios_crates[@]}" -- -D warnings
  done
else
  skip "ios clippy" "needs macOS"
fi

if command -v npx >/dev/null; then
  slow step "fixture sites" bash tools/fixtures.sh
else
  slow missing "fixture sites" Node
fi

fresh "licences and advisories" cargo deny --all-features check licenses advisories bans

if command -v cargo-semver-checks >/dev/null; then
  # The target folder is outside the checkout because the deep paths in it pass Windows' 260
  # characters in a worktree; sharing it also keeps the build of main between worktrees.
  semver() {
    local status=0 c
    for c in cache export telemetry tokens ui web-utils; do
      CARGO_TARGET_DIR="$HOME/.cache/local-ci/semver" cargo semver-checks check-release -p "spodeian-$c" --baseline-rev origin/main || status=1
    done
    return $status
  }
  slow fresh "semver" semver
else
  slow missing "semver" cargo-semver-checks
fi
