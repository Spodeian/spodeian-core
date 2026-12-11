# Mirrors the jobs of .github/workflows/ci.yml. Sourced by tools/local-ci.sh, which provides
# `step`, `skip` and `missing` (see there).
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 RUSTC_WRAPPER=""

step "fmt" cargo fmt --all -- --check
step "clippy" cargo clippy --workspace --all-targets -- -D warnings
step "tests" cargo nextest run --workspace --all-targets --profile ci
step "wasm32 check" cargo check --workspace --target wasm32-unknown-unknown

# Each feature on its own (plan §10.3), and the browser and Worker features on wasm32 (§10.4).
# `cargo check` leaves dev-dependencies out, so no feature is switched on by a test.
features() {
  local status=0 c f
  for c in site leptos-ui ui; do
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
step "feature sets" features

if [ -n "${CHROMEDRIVER:-}" ]; then
  step "wasm browser tests" env CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
    WASM_BINDGEN_TEST_TIMEOUT=120 cargo test --target wasm32-unknown-unknown --lib --tests \
    -p spodeian-cache -p spodeian-telemetry -p spodeian-web-utils -p spodeian-persist -p spodeian-ui \
    -p spodeian-site --features spodeian-site/web
else
  skip "wasm browser tests" "set CHROMEDRIVER to match your Chrome"
fi

if [ -n "${ANDROID_NDK_HOME:-}" ] && command -v cargo-ndk >/dev/null; then
  step "android check" cargo ndk -t arm64-v8a check --workspace
elif [ -z "${ANDROID_NDK_HOME:-}" ]; then
  skip "android check" "set ANDROID_NDK_HOME"
else
  missing "android check" cargo-ndk
fi

ios_crates=()
for c in cache export leptos-ui parallel persist site telemetry tokens ui web-utils; do
  ios_crates+=(-p "spodeian-$c")
done
if [ "$(uname)" = Darwin ]; then
  for target in aarch64-apple-ios aarch64-apple-ios-sim; do
    step "ios clippy $target" cargo clippy --target "$target" --all-targets "${ios_crates[@]}" -- -D warnings
  done
else
  skip "ios clippy" "needs macOS"
fi

if [ -d fixtures/node_modules ]; then
  step "fixture sites" bash tools/fixtures.sh
else
  skip "fixture sites" "run: npm ci --prefix fixtures"
fi

step "licences and advisories" cargo deny --all-features check licenses advisories bans

if command -v cargo-semver-checks >/dev/null; then
  semver() {
    local status=0 c
    for c in cache export telemetry tokens ui web-utils; do
      cargo semver-checks check-release -p "spodeian-$c" --baseline-rev origin/main || status=1
    done
    return $status
  }
  step "semver" semver
else
  missing "semver" cargo-semver-checks
fi
