#!/usr/bin/env bash
# Self-check of what a quick run covers, --with, the disk limit and the coverage gate, in a
# throwaway workspace with no dependencies: bash tools/test-local-ci.sh
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail() { echo "FAILED: $1"; cat "$tmp/out" 2>/dev/null; exit 1; }
export LOCAL_CI_SLOT_DIR="$tmp/slots" LOCAL_CI_FREE_KB=99999999 GIT_CONFIG_GLOBAL="$tmp/gitconfig"
unset LOCAL_CI_SLOT LOG
git config --global user.name test
git config --global user.email test@users.noreply.github.com
git config --global core.autocrlf false
git config --global init.defaultBranch dev

git init -q --bare "$tmp/origin.git"
git clone -q "$tmp/origin.git" "$tmp/work" 2>/dev/null
cd "$tmp/work"
mkdir -p tools a/src b/src
cp "$here/shared/tools/local-ci.sh" "$here/shared/tools/coverage.sh" tools/
printf '[workspace]\nresolver = "3"\nmembers = ["a", "b"]\n' >Cargo.toml
printf '[package]\nname = "a"\nversion = "0.1.0"\nedition = "2024"\n' >a/Cargo.toml
printf '[package]\nname = "b"\nversion = "0.1.0"\nedition = "2024"\n[dependencies]\na = { path = "../a" }\n' >b/Cargo.toml
touch a/src/lib.rs b/src/lib.rs
cat >tools/ci-steps.sh <<'STEPS'
step "scope" echo "${PKGS[@]}"
slow step "heavy" true
STEPS
cargo generate-lockfile -q --offline
printf 'target\n' >.gitignore
git add -A && git commit -qm seed && git push -q origin dev

run() { bash tools/local-ci.sh "$@" >"$tmp/out" 2>&1; }
change() { # file
  git switch -q -C t origin/dev
  mkdir -p "$(dirname "$1")" && echo "// x" >>"$1" && git add -A && git commit -qm "$1"
}
only() { grep -qx "only: $1" "$tmp/out" || fail "$2"; }

change b/src/lib.rs && run --quick || fail "a quick run passes"
only "-p b" "a change to b checks b"
[ -f ".git/local-ci/quick/$(git rev-parse HEAD)" ] && [ ! -f ".git/local-ci/$(git rev-parse HEAD)" ] ||
  fail "a narrowed run never counts as a full one"
change a/src/lib.rs && run --quick --with heavy || fail "a quick run with a slow step passes"
only "-p a -p b" "a change to a checks what depends on it too"
grep -q '^PASS heavy' "$tmp/out" || fail "--with runs the named slow step"
[ ! -f ".git/local-ci/$(git rev-parse HEAD)" ] || fail "narrowed with every step run is still not full"
change tools/note && run --quick || fail "a tools change passes"
if grep -q '^only:' "$tmp/out"; then fail "a change under tools/ checks everything"; fi
git switch -q dev && run --quick || fail "dev passes"
change CHANGELOG.md && run --quick || fail "a changelog change passes"
grep -q '^KEEP scope' "$tmp/out" || fail "text does not rerun code"

if LOCAL_CI_FREE_KB=1000 run; then fail "a nearly full disk refuses to start"; fi
grep -q '15 GB' "$tmp/out" || fail "and says why"
LOCAL_CI_FREE_KB=20000000 run --quick && grep -q '30 GB' "$tmp/out" || fail "a filling disk is noted"

# The coverage gate, on a hand-written report.
printf 'kind = "library"\n\n[classes]\ncritical = [\n  "a/",\n]\nstandard = ["b/"]\n' >tools/repo.toml
bash tools/coverage.sh check >"$tmp/out" || fail "known keys pass"
git add -A && git commit -qm settings
base=$(git rev-parse HEAD)
printf 'fn one() {}\nfn two() {}\nfn odd() {} // no-cover: needs a device\n' >a/src/lib.rs
printf 'SF:C:\\x\\a\\src\\lib.rs\nDA:1,3\nDA:2,0\nDA:3,0\nend_of_record\n' >"$tmp/lcov"
if bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out"; then fail "half-covered critical lines fail"; fi
grep -q 'critical: 50% of 2 changed lines' "$tmp/out" || fail "an excused line is not counted"
grep -q 'a/src/lib.rs:2' "$tmp/out" || fail "the uncovered line is named"
sed -i 's/DA:2,0/DA:2,1/' "$tmp/lcov"
bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out" || fail "covered lines pass"
echo 'colour = "red"' >tools/repo.toml
if bash tools/coverage.sh check >"$tmp/out"; then fail "an unknown key is refused"; fi
echo "local-ci.sh and coverage.sh: all checks passed"
