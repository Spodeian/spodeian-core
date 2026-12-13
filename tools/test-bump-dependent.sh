#!/usr/bin/env bash
# Self-check of scripts/bump-dependent.sh with throwaway repositories, a stand-in for `gh` and
# no network: bash tools/test-bump-dependent.sh
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail() { echo "FAILED: $1"; cat "$tmp/out"; exit 1; }
# Windows programs such as cargo need a drive path.
root=$(cygpath -m "$tmp" 2>/dev/null || echo "$tmp")
export TMPDIR="$tmp" CARGO_HOME="$root/cargo" CARGO_NET_GIT_FETCH_WITH_CLI=true
export GIT_CONFIG_GLOBAL="$root/gitconfig"
git config --global user.name test
git config --global user.email test@users.noreply.github.com
git config --global core.autocrlf false
git config --global init.defaultBranch dev
git config --global advice.detachedHead false
git config --global "url.file://$root/core.insteadOf" https://github.com/Spodeian/spodeian-core

# Core: v2.0.0 moves the crate to 0.2.0, v3.0.0 drops a feature the dependent uses.
git init -q "$tmp/core"
mkdir -p "$tmp/core/crates/spodeian-demo/src"
touch "$tmp/core/crates/spodeian-demo/src/lib.rs"
printf '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n' >"$tmp/core/Cargo.toml"
release() { # tag, crate version, features
  printf '[package]\nname = "spodeian-demo"\nversion = "%s"\nedition = "2024"\n\n[features]\n%s\n' \
    "$2" "$3" >"$tmp/core/crates/spodeian-demo/Cargo.toml"
  git -C "$tmp/core" add -A
  git -C "$tmp/core" commit -qm "$1" ${4:-}
  git -C "$tmp/core" tag "$1"
}
release v1.0.0 0.1.0 'extra = []'
release v1.1.0 0.1.0 'extra = []' --allow-empty # the last tag without shared files
mkdir -p "$tmp/core/tools" "$tmp/core/shared/tools"
cp "$here/tools/shared.sh" "$tmp/core/tools/"
echo 'echo shared' >"$tmp/core/shared/tools/local-ci.sh"
echo 'echo release' >"$tmp/core/shared/tools/release.sh"
release v2.0.0 0.2.0 'extra = []'
release v3.0.0 0.3.0 ''

# A dependent on v1.0.0.
git init -q "$tmp/seed"
mkdir "$tmp/seed/src"
touch "$tmp/seed/src/lib.rs"
cat >"$tmp/seed/Cargo.toml" <<'TOML'
[package]
name = "dependent"
version = "9.9.9"
edition = "2024"

[dependencies]
spodeian-demo = { git = "https://github.com/Spodeian/spodeian-core", tag = "v1.0.0", version = "^0.1.0", features = ["extra"] }
TOML
(cd "$tmp/seed" && cargo generate-lockfile -q && git add -A && git commit -qm seed)
git clone -q --bare "$tmp/seed" "$tmp/dependent.git"
# A repo that takes only the shared files.
git init -q "$tmp/plain"
echo plain >"$tmp/plain/README.md"
(cd "$tmp/plain" && git add -A && git commit -qm seed)
git clone -q --bare "$tmp/plain" "$tmp/tooling.git"

mkdir "$tmp/bin"
cat >"$tmp/bin/gh" <<STUB
#!/usr/bin/env bash
case "\$1 \$2" in
  "repo clone") git clone "\${@:6}" "file://$root/\${3#*/}.git" "\$4" ;;
  "pr view") exit 1 ;;
  "pr create") echo "\$*" >>"$tmp/prs" ;;
esac
STUB
chmod +x "$tmp/bin/gh"
touch "$tmp/prs"
bump() { PATH="$tmp/bin:$PATH" bash "$here/scripts/bump-dependent.sh" Spodeian/dependent dev "$1" >"$tmp/out" 2>&1; }
pushed() { git -C "$tmp/dependent.git" show "bump/spodeian-core-$1:$2" 2>/dev/null; }

bump v2.0.0 || fail "a crate's 0.1 to 0.2 move can be bumped"
pushed v2.0.0 Cargo.toml | grep -q 'tag = "v2.0.0", version = "^0.2.0", features = \["extra"\]' ||
  fail "the tag and the version requirement move together"
pushed v2.0.0 Cargo.toml | grep -q '^version = "9.9.9"' || fail "other versions are left alone"
pushed v2.0.0 Cargo.lock | grep -q 'tag=v2.0.0' || fail "the lock file moves to the new tag"
[ "$(grep -c 'pr create' "$tmp/prs")" -eq 1 ] || fail "one PR is opened"
grep -q '## Review needed' "$tmp/prs" || fail "the bump PR fills in the template merge.sh asks for"
if pushed v2.0.0 tools/release.sh >/dev/null; then fail "a repo with no release script is not given one"; fi
pushed v2.0.0 tools/local-ci.sh | grep -q 'echo shared' || fail "the shared files come with the bump"
pushed v2.0.0 tools/shared.sums | grep -q 'tools/local-ci.sh' || fail "their checksums come too"

PATH="$tmp/bin:$PATH" bash "$here/scripts/bump-dependent.sh" Spodeian/tooling dev v2.0.0 >"$tmp/out" 2>&1 ||
  fail "a repo with no core dependency takes the shared files"
git -C "$tmp/tooling.git" ls-tree -r "bump/spodeian-core-v2.0.0" | grep -q '^100755 .*tools/local-ci.sh' ||
  fail "its shared scripts arrive as programs"
PATH="$tmp/bin:$PATH" bash "$here/scripts/bump-dependent.sh" Spodeian/tooling bump/spodeian-core-v2.0.0 v2.0.0 \
  >"$tmp/out" 2>&1 && grep -q 'already on v2.0.0' "$tmp/out" || fail "nothing to change opens no PR"
bump v1.1.0 || fail "a tag without shared files can still be bumped to"
if pushed v1.1.0 tools/shared.sums >/dev/null; then fail "an older tag brings no shared files"; fi

if bump v3.0.0; then fail "a bump that does not resolve must fail"; fi
grep -q 'does not resolve with spodeian-core v3.0.0' "$tmp/out" || fail "the failure says why"
[ -z "$(pushed v3.0.0 Cargo.toml)" ] || fail "a bump that does not resolve is not pushed"
[ "$(grep -c 'pr create' "$tmp/prs")" -eq 3 ] || fail "a bump that does not resolve opens no PR"
echo "bump-dependent.sh: all checks passed"
