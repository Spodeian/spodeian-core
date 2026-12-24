#!/usr/bin/env bash
# Self-check of what a quick run covers, --with, the disk limit and the coverage gate, in a
# throwaway workspace with no dependencies: bash tools/test-local-ci.sh
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail() { echo "FAILED: $1"; cat "$tmp/out" 2>/dev/null; exit 1; }
export LOCAL_CI_SLOT_DIR="$tmp/slots" LOCAL_CI_FREE_KB=99999999 GIT_CONFIG_GLOBAL="$tmp/gitconfig"
export JOBS="$tmp/jobs"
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
step "check" cargo check "${PKGS[@]}"
if [ $_text_only = 1 ]; then # all four must be left out
  step "fmt" cargo fmt --all --check
  step "clippy" cargo clippy
  step "doc" cargo test --doc
  step "unit" run_tests
fi
fresh "fresh" cargo check
fresh "jobs" bash -c 'echo "$CARGO_BUILD_JOBS" >"$JOBS"'
# Fails as an out-of-memory build would on its first try, recording the jobs each try had.
[ -z "${OOM:-}" ] || fresh "oom" bash -c 'echo "$CARGO_BUILD_JOBS" >>"$JOBS.oom"
  [ "$(wc -l <"$JOBS.oom")" -gt 1 ] || { echo "error: crate a required to be available in rlib format"; exit 1; }'
[ -z "${BROKEN:-}" ] || fresh "broken" bash -c 'echo "$CARGO_BUILD_JOBS" >>"$JOBS.broken"; echo "error[E0308]"; exit 1'
in_scope a && step "a only" true
reads "a Cargo.toml" step "reads a" true
reads "a gone" step "reads gone" true
scoped() { ! in_scope a || ! grep -q bad a/src/bad.rs 2>/dev/null; }
reads "a b" step "function" scoped
step "plain" true
slow step "heavy" true
slow step "tests" run_tests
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
change a/src/lib.rs && run --quick --with heavy --with tests ||
  fail "a quick run with slow steps passes, and changed crates may have no tests"
only "-p a -p b" "a change to a checks what depends on it too"
grep -q '^PASS heavy' "$tmp/out" || fail "--with runs the named slow step"
[ ! -f ".git/local-ci/$(git rev-parse HEAD)" ] || fail "narrowed with every step run is still not full"
change tools/note && run --quick || fail "a tools change passes"
if grep -q '^only:' "$tmp/out"; then fail "a change under tools/ checks everything"; fi
if run --quick --with tests; then fail "a whole repo without tests fails"; fi
grep -q '^FAIL tests' "$tmp/out" || fail "because of its tests step"
git switch -q dev && run --quick || fail "dev passes"
change CHANGELOG.md && { run || true; }
grep -q '^KEEP scope' "$tmp/out" || fail "the changelog does not rerun code"
change b/src/unseen.rs && run --quick
grep -q '^KEEP reads a ' "$tmp/out" || fail "a step is kept when nothing it reads changed"
grep -q '^PASS reads gone' "$tmp/out" || fail "unless one of its paths does not exist"
change a/src/unseen.rs && run --quick
grep -q '^PASS reads a ' "$tmp/out" || fail "and runs again when something it reads did"
echo '// y' >b/src/dirty.rs && run --quick
grep -q '^KEEP reads a ' "$tmp/out" || fail "uncommitted work elsewhere does not rerun it"
echo '// y' >a/src/dirty.rs && run --quick
grep -q '^PASS reads a ' "$tmp/out" || fail "but uncommitted work in what it reads does"
rm a/src/dirty.rs b/src/dirty.rs
echo '// z' >a/src/dirty.rs && git add a/src/dirty.rs && run --quick
grep -q '^PASS reads a ' "$tmp/out" || fail "staged work too"
git rm -qf a/src/dirty.rs
change b/src/env.rs && _paths=a run --quick
grep -q '^PASS plain' "$tmp/out" || fail "_paths in the environment changes nothing"
# A function may look at the crates in scope: what it passed for some says nothing about the rest.
git switch -q -C t origin/dev && echo '// bad' >a/src/bad.rs && git add -A && git commit -qm "bad a"
git push -q origin t:refs/heads/broken && git update-ref refs/remotes/origin/dev HEAD
echo '// x' >b/src/scope.rs && git add -A && git commit -qm "only b"
run --quick && grep -q '^PASS function' "$tmp/out" || fail "a function passes for the crates in scope"
if run; then :; fi
grep -q '^FAIL function' "$tmp/out" || fail "and is run again for all of them"
git fetch -q origin +dev:refs/remotes/origin/dev && git switch -q -C t origin/dev
for text in CHANGELOG.md README.md LICENSE docs/big.md .github/note.yml; do
  change $text && run --quick || fail "a change to $text passes"
  for name in check fmt clippy doc unit; do
    grep -q "^SKIP $name (only text changed)" "$tmp/out" || fail "a change to $text leaves out $name"
  done
  grep -q '^PASS fresh' "$tmp/out" || fail "but not a step that is always fresh"
  if grep -q 'a only' "$tmp/out"; then fail "and puts no crate in scope"; fi
done
grep -q '^PASS scope' "$tmp/out" || fail "a step may read text, so a change there reruns it"
[ ! -f ".git/local-ci/$(git rev-parse HEAD)" ] || fail "a text-only run never counts as a full one"
run || true # not all pass: no tests here
grep -q '^PASS scope' "$tmp/out" || fail "nor its steps as passed for the code"
run --quick --with heavy || fail "a text change with a slow step passes"
grep -Eq '^(PASS|KEEP) heavy' "$tmp/out" && grep -Eq '^(PASS|KEEP) check' "$tmp/out" || fail "--with checks everything"
change README.md && echo '// x' >>b/src/lib.rs && git commit -qam both && run --quick || fail "text and code pass"
only "-p b" "text beside code widens nothing"
change e2e/README.md && run --quick || fail "other text passes"
if grep -q '^only' "$tmp/out"; then fail "only text at the top is left out"; fi
# Code that reads the text is checked, with what depends on it; a comment is not reading.
git switch -q dev
echo 'pub const R: &str = include_str!("../../README.md");' >b/src/lib.rs
printf '// LICENSE.md\npub const D: &str = "docs/";\n' >a/src/lib.rs
echo hello >README.md && git add -A && git commit -qm reader && git push -q origin dev
change README.md && run --quick || fail "a change to included text passes"
only "-p b" "the crate that includes a text file is checked"
change docs/big.md && run --quick || fail "a change below a folder code names passes"
only "-p a -p b" "a crate that reads docs/ is checked"
change LICENSE.md && run --quick || fail "a file named in a comment passes"
grep -q '^only text' "$tmp/out" || fail "a comment is not reading"
reads() { # line of Rust, text file, what it shows
  git switch -q dev && mkdir -p docs
  echo "$1" >b/src/lib.rs && : >a/src/lib.rs && echo hello >"$2"
  git add -A && git commit -qm reads && git push -q origin dev
  change "$2" && run --quick || fail "$3: passes"
  only "-p b" "$3"
}
reads 'pub const D: &str = "../docs";' docs/big.md "a folder named without a slash is read"
reads 'pub const C: &str = include_str!("../../CHANGELOG.md");' CHANGELOG.md "an included changelog is read"
reads 'pub const R: &str = "../NOTES.md";' Notes.md "case does not matter"
reads '/// ```
/// assert!(!include_str!("../../README.md").is_empty());
/// ```
pub fn f() {}' README.md "a doc test that includes text reads it"
change docs/tool.rs && run --quick || fail "code under docs/ passes"
if grep -q '^only' "$tmp/out"; then fail "but is not text"; fi
git switch -q -C t origin/dev && mkdir -p fixtures/site/src b/src/m &&
  echo '// x' >fixtures/site/src/main.rs && echo '// x' >>b/src/lib.rs && echo '// x' >b/src/m/two.rs &&
  git add -A && git commit -qm fixture && run --quick || fail "a fixture site change passes"
only "-p b" "a fixture site widens nothing"

# Dependents through a feature only, moved files, crates cargo cannot place, unknown --with.
git switch -q dev
mkdir -p c/src && touch c/src/lib.rs
printf '[package]\nname="c"\nversion = "0.1.0"\nedition = "2024"\n[features]\nx = ["dep:a"]\n[dependencies]\na = { path = "../a", optional = true }\n' >c/Cargo.toml
sed -i 's/"b"\]/"b", "c"]/' Cargo.toml && cargo generate-lockfile -q --offline
echo "// kept" >b/src/moved.rs
git add -A && git commit -qm third && git push -q origin dev
change a/src/lib.rs && run --quick || fail "a change with a feature dependent passes"
only "-p a -p b -p c" "a dependent behind a feature is checked"
change c/src/lib.rs && run --quick || fail "a crate with unspaced name passes"
only "-p c" "an unspaced name is read"
git switch -q -C t origin/dev && git mv b/src/moved.rs c/src/moved.rs && git commit -qm move
run --quick || fail "a move passes"
only "-p b -p c" "both ends of a move are checked"
if run --quick --with nothing; then fail "an unknown --with step is refused"; fi
git switch -q dev

# A slot left by a killed run takes no share of the cores; one in use does.
cores=$(nproc 2>/dev/null || sysctl -n hw.ncpu)
mkdir -p "$LOCAL_CI_SLOT_DIR/2" && echo 999999 >"$LOCAL_CI_SLOT_DIR/2/pid"
LOCAL_CI_MEMINFO=none run --quick && [ "$(cat "$JOBS")" = "$cores" ] || fail "a dead run's slot takes no cores"
bash -c 'sleep 60; :' local-ci >/dev/null 2>&1 &
echo $! >"$LOCAL_CI_SLOT_DIR/2/pid"
LOCAL_CI_MEMINFO=none run --quick && [ "$(cat "$JOBS")" = $(((cores + 1) / 2)) ] || fail "a live one takes half"
kill $! && rm -r "$LOCAL_CI_SLOT_DIR/2"

# A build that ran out of memory is tried once more with half the jobs; a real failure is not.
OOM=1 LOCAL_CI_MEMINFO=none run --quick || fail "an out-of-memory failure passes on the retry"
grep -qE $'\t(quick|full)\t[0-9]+\tpass\toom$' .git/local-ci/times.tsv || fail "records what the step cost"
grep -q '^RETRY oom' "$tmp/out" && grep -q '^PASS oom' "$tmp/out" || fail "and says it retried"
[ "$(sed -n 2p "$JOBS.oom")" = $((cores > 1 ? cores / 2 : 1)) ] || fail "with half the jobs"
if BROKEN=1 run --quick; then fail "a real failure still fails"; fi
[ "$(wc -l <"$JOBS.broken")" = 1 ] && ! grep -q '^RETRY' "$tmp/out" || fail "without a retry"

if LOCAL_CI_FREE_KB=1000 run; then fail "a nearly full disk refuses to start"; fi
grep -q '15 GB' "$tmp/out" || fail "and says why"
LOCAL_CI_FREE_KB=20000000 run --quick && grep -q '30 GB' "$tmp/out" || fail "a filling disk is noted"

# The folder that stays built: used once there is a _worktrees folder, for committed work only.
mkdir "$tmp/_worktrees"
warm="$tmp/_worktrees/work--local-ci"
checked() { [ "$(git -C "$warm" rev-parse HEAD)" = "$(git rev-parse "$1")" ] || fail "$2"; }
git switch -q -C t origin/dev
printf '#[test]\nfn t() { assert_eq!(1, 2); }\n' >b/src/lib.rs && git commit -qam "a failing test"
printf '#[test]\nfn t() { assert_eq!(1, 1); }\n' >b/src/lib.rs && git commit -qam "passes now"
run --quick --with tests || fail "a commit passes in the warm folder"
grep -q '^checking in .*work--local-ci' "$tmp/out" && grep -q '^PASS tests' "$tmp/out" || fail "and was checked there"
checked t "at the commit asked for"
[ -f ".git/local-ci/quick/$(git rev-parse t)" ] && [ ! -d .git/local-ci/checks.lock ] || fail "its result is recorded and the lock given back"
echo broken >>"$warm/b/src/lib.rs" && touch "$warm/b/src/extra.rs"
git checkout -q --detach t~1
if run --quick --with tests; then fail "an older commit's failure is not hidden by the newer build"; fi
grep -q '^FAIL tests' "$tmp/out" || fail "because its test fails"
checked t~1 "in the warm folder"
[ -z "$(git -C "$warm" status --porcelain)" ] || fail "changes left in the warm folder are discarded"
git switch -q t
GIT_DIR="$(git rev-parse --absolute-git-dir)" run --quick --with tests || fail "a run from a git hook passes"
checked t "and switches the warm folder"
[ "$(git branch --show-current)" = t ] && [ -z "$(git status --porcelain)" ] || fail "never the caller's"
mkdir .git/local-ci/checks.lock && echo 999999 >.git/local-ci/checks.lock/pid
run --quick || fail "a dead run's lock is taken over"
echo '// x' >>b/src/lib.rs && run --quick || fail "uncommitted work passes"
if grep -q '^checking in' "$tmp/out"; then fail "and is checked where it is"; fi
grep -q '^note: checking here because of uncommitted' "$tmp/out" || fail "and says so"
git checkout -q b/src/lib.rs
rm -rf "$warm" && run --quick || fail "a deleted warm folder is made again"
checked t "at the right commit"
# What an earlier commit left there must not help a later one, even if git ignores it.
echo '*.gen' >>"$(git rev-parse --git-common-dir)/info/exclude"
touch "$warm/b/old.gen" && mkdir -p "$warm"/{,b/}target/{site,tmp,debug/deps} "$warm/gone/target/debug/deps"
touch "$warm"/{,b/}target/{old,site/old,tmp/old,debug/old.exe,debug/deps/kept} "$warm/gone/target/debug/deps/old"
git init -q "$warm/nested" && touch "$warm/nested/file"
echo '*.txt text eol=crlf' >.gitattributes && printf 'a\n' >b/eol.txt && git add . && git commit -qm "crlf"
run --quick || fail "leftovers do not stop a run"
[ -z "$(find "$warm" -name 'old*')" ] && [ ! -e "$warm/nested" ] || fail "and are removed"
[ -e "$warm/target/debug/deps/kept" ] && [ -e "$warm/b/target/debug/deps/kept" ] ||
  fail "but cargo's output stays, a nested workspace's too"
echo '/target' >.gitignore && git commit -qam "ignores only its own target" && run --quick
[ ! -e "$warm/b/target" ] && [ -f ".git/local-ci/quick/$(git rev-parse HEAD)" ] ||
  fail "unless the commit does not ignore it, which would stop the result being recorded"
echo target >.gitignore && git commit -qam "ignores every target"
echo '*.txt text eol=lf' >.gitattributes && git commit -qam "lf" && run --quick || fail "new line-ending rules pass"
if grep -q $'\r' "$warm/b/eol.txt"; then fail "and reach files that did not change"; fi
# Somebody's own work in a folder of that name.
git -C "$warm" switch -q -c someone && echo mine >"$warm/b/mine"
run --quick && grep -q '^note: could not use' "$tmp/out" && [ -f "$warm/b/mine" ] || fail "a branch checked out there is left alone"
git worktree remove --force "$warm" && git worktree add -q --detach "$warm" && echo mine >"$warm/b/mine"
run --quick && grep -q '^note: could not use' "$tmp/out" && [ -f "$warm/b/mine" ] || fail "and so is a worktree the script did not make"
git worktree remove --force "$warm" && mkdir "$warm" && echo mine >"$warm/file"
run --quick || fail "a folder that is not this repo's is left alone"
grep -q '^note: could not use' "$tmp/out" && grep -qx mine "$warm/file" || fail "and the checks run in place"
rm -rf "$tmp/_worktrees"
git switch -q dev

# The coverage gate, on a hand-written report.
printf 'kind = "library"\n\n[classes]\ncritical = [\n  "a/",\n]\nstandard = ["b/"]\n' >tools/repo.toml
bash tools/coverage.sh check >"$tmp/out" || fail "known keys pass"
git add -A && git commit -qm settings
base=$(git rev-parse HEAD)
judged() { [ "$(bash tools/coverage.sh judged "$base")" = "$1" ] || fail "$2"; }
judged no "nothing changed has no figure to meet"
mkdir -p "$tmp/t/llvm-cov-target" && bash tools/coverage.sh clean "$tmp/t" && [ ! -d "$tmp/t/llvm-cov-target" ] ||
  fail "an untagged coverage folder is removed"
mkdir -p "$tmp/t/llvm-cov-target" && touch "$tmp/t/llvm-cov-target/CACHEDIR.TAG" && bash tools/coverage.sh clean "$tmp/t" &&
  [ -d "$tmp/t/llvm-cov-target" ] || fail "a tagged one is kept"
printf '#[cfg(unix)]\n  #![allow(dead_code)]\n#[must_use]\n' >a/src/attr.rs && git add -N a/src/attr.rs
judged no "a lone attribute is nothing to run"
echo '#[inline] fn f() {}' >>a/src/attr.rs
judged yes "but code after one is"
git rm -qf a/src/attr.rs
mkdir -p a/tests && echo 'fn t() {}' >a/tests/only.rs && git add -N a/tests/only.rs
judged no "nor does a change to tests alone"
echo 'fn s() {}' >c/src/s.rs && git add -N c/src/s.rs
judged yes "an unlisted path is standard"
cp tools/repo.toml "$tmp/classes" && printf 'surface = ["c/"]\n' >>tools/repo.toml
judged no "surface code has no figure"
git rm -qf a/tests/only.rs c/src/s.rs && cp "$tmp/classes" tools/repo.toml
printf 'fn one() {}\nfn two() {}\nfn odd() {} // no-cover: needs a device\n' >a/src/lib.rs
root=$(git rev-parse --show-toplevel)
printf 'SF:%s/a/src/lib.rs\nDA:1,3\nDA:2,0\nDA:3,0\nend_of_record\n' "$root" >"$tmp/lcov"
if bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out"; then fail "half-covered critical lines fail"; fi
grep -q 'critical: 50% of 2 changed lines' "$tmp/out" || fail "an excused line is not counted"
grep -q 'a/src/lib.rs:2' "$tmp/out" || fail "the uncovered line is named"
sed -i 's/DA:2,0/DA:2,1/' "$tmp/lcov"
bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out" || fail "covered lines pass"
: >"$tmp/empty"
if bash tools/coverage.sh gate "$tmp/empty" "$base" >"$tmp/out"; then fail "an empty report fails"; fi
echo 'fn extra() {}' >a/src/web.rs && git add -N a/src/web.rs
if bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out"; then fail "unmeasured critical code fails"; fi
git -c diff.noprefix=true config diff.noprefix true
if bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out"; then fail "a user's diff settings change nothing"; fi
echo '// no-cover-file: browser only' >>a/src/web.rs
mkdir -p a/tests && echo 'fn t() {}' >a/tests/t.rs && git add -N a/tests/t.rs
bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out" || fail "an excused file and test code pass"
printf 'pub use crate::web::{\n    extra, // fn( in a comment\n};\n' >a/src/reexport.rs && git add -N a/src/reexport.rs
bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out" || fail "a critical file with nothing to run passes"
echo 'static S: std::sync::LazyLock<u8> = std::sync::LazyLock::new(|| 1);' >>a/src/reexport.rs
if bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out"; then fail "but not one with a closure"; fi
printf 'pub use a::b;\nconst U: &str = "https://x";\nroutes! { get => h }\n' >a/src/reexport.rs
if bash tools/coverage.sh gate "$tmp/lcov" "$base" >"$tmp/out"; then fail "nor one with a macro call"; fi
git rm -qf a/src/reexport.rs
# Adding "const" to a function needs no test, however rustfmt wraps it; anything more does.
printf 'pub fn k(a: u8) -> u8 {\n    a\n}\nunsafe fn u() {}\npub fn long(a: u8) {}\n' >a/src/c.rs
git add -A && git commit -qm plain
plain=$(git rev-parse HEAD)
only_const() { [ "$(bash tools/coverage.sh judged "$plain")" = "$1" ] || fail "$2"; }
sed -i 's/pub fn k/pub const fn k/; s/unsafe fn u/const unsafe fn u/' a/src/c.rs
sed -i 's/^pub fn long(a: u8) {}/pub const fn long(\n    a: u8,\n) {}/' a/src/c.rs
only_const no "adding const alone is nothing to test"
sed -i 's/^    a$/    a + 1/' a/src/c.rs
only_const yes "but a changed body beside it is judged"
printf 'pub const fn k(a: u8) -> u16 {\n    a\n}\nunsafe fn u() {}\npub fn long(a: u8) {}\n' >a/src/c.rs
only_const yes "and so is a signature that changes more than const"
printf 'pub fn k(a: u8) -> u8 {\n    a\n}\nunsafe fn u() {}\npub fn long(a: u8) {}\nconst fn new() {}\n' >a/src/c.rs
only_const yes "and a new const fn"
printf 'pub const fn k(a: u8) -> u8 {\n    a\n}\nunsafe fn u() {}\npub fn long(a: u8) {} // x\n' >a/src/c.rs
only_const yes "a hunk holding a comment is judged"
printf 'pub fn k(a: u8)\n    -> u8 {\n    a\n}\nunsafe fn u() {}\npub fn long(a: u8) {}\n' >a/src/c.rs
only_const yes "and so is a change of layout alone"
git checkout -q a/src/c.rs

printf '[classes]\n  critcal = ["a/"]\n' >tools/repo.toml
if bash tools/coverage.sh check >"$tmp/out"; then fail "a misspelled class is refused"; fi
echo 'colour = "red"' >tools/repo.toml
if bash tools/coverage.sh check >"$tmp/out"; then fail "an unknown key is refused"; fi
printf 'coverage = 50\n' >tools/repo.toml
printf 'LF:100\nLH:49\n' >"$tmp/total"
bash tools/coverage.sh total "$tmp/total" >"$tmp/out" || fail "a point below passes"
printf 'LF:100\nLH:48\n' >"$tmp/total"
if bash tools/coverage.sh total "$tmp/total" >"$tmp/out"; then fail "more than a point below fails"; fi
echo 'kind = "library"' >tools/repo.toml
bash tools/coverage.sh total "$tmp/total" >"$tmp/out" || fail "a repo with no figure is not judged"
# A repo's own agent instructions are never overwritten by the shared ones.
mkdir "$tmp/own" && git init -q "$tmp/own" && echo mine >"$tmp/own/CLAUDE.md"
if bash "$here/tools/shared.sh" copy "$tmp/own" >"$tmp/out" 2>&1; then fail "an own CLAUDE.md stops the copy"; fi
grep -qx mine "$tmp/own/CLAUDE.md" && [ ! -f "$tmp/own/AGENTS.md" ] || fail "and nothing is written"
rm "$tmp/own/CLAUDE.md"
bash "$here/tools/shared.sh" copy "$tmp/own" >"$tmp/out" 2>&1 || fail "a repo without one gets both"
bash "$here/tools/shared.sh" copy "$tmp/own" >"$tmp/out" 2>&1 || fail "and can be updated"
# Expiring ignores in deny.toml: comments and future dates pass; past dates fail.
printf '# { id = "RUSTSEC-2020-0001", reason = "example; review by 2020-01-01" }\nignore = [{ id = "RUSTSEC-2099-0001", reason = "waiting; review by 2099-01-01" }]\n' >deny.toml
git add deny.toml && git commit -qm "add valid deny.toml"
run --quick >"$tmp/out" 2>&1 || fail "commented and future deny ignores pass"
printf 'ignore = [{ id = "RUSTSEC-2020-0001", reason = "stale; review by 2020-01-01" }]\n' >deny.toml
git add deny.toml && git commit -qm "add expired deny.toml"
if run --quick >"$tmp/out" 2>&1; then fail "expired deny ignore fails"; fi
grep -q 'deny.toml ignore expired' .git/local-ci/logs/deny_ignore_expiry.log || fail "expired deny ignore explains why"
git rm -qf deny.toml && git commit -qm "remove temp deny.toml"
echo "local-ci.sh, coverage.sh and shared.sh: all checks passed"
