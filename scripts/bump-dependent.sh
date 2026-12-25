#!/usr/bin/env bash
# Usage: bump-dependent.sh <owner/repo> <branch> <new-tag>
# Opens (or updates) a PR in <owner/repo> that moves every spodeian-core git tag to <new-tag>,
# with the version requirements to match, and brings core's shared files with it. Opens none if
# the dependencies would not resolve.
# Run by the private repository that holds the list of dependents.
# Self-check: bash tools/test-bump-dependent.sh
# Needs GH_TOKEN (contents + pull requests on that repo) and git, cargo, gh.
# Replaced by `xtask bump-core` once P3d lands (plan §11.3).
set -euo pipefail
repo=$1 base=$2 tag=$3
work=$(mktemp -d) core=$(mktemp -d)
bump="bump/spodeian-core-$tag"

gh auth setup-git   # lets plain `git push` use GH_TOKEN
gh repo clone "$repo" "$work" -- --branch "$base" --depth 1 -q
cd "$work"

git clone -q --depth 1 --branch "$tag" https://github.com/Spodeian/spodeian-core "$core"

# Only lines that point at spodeian-core's git URL carry the tag. A repo listed only for the
# shared files has none.
files=$(grep -rl --include=Cargo.toml 'Spodeian/spodeian-core' . | grep -v '/target/' || true)
if [ -n "$files" ]; then
  # shellcheck disable=SC2086
  sed -i -E "/Spodeian\/spodeian-core/ s/tag = \"v[0-9]+\.[0-9]+\.[0-9]+[^\"]*\"/tag = \"$tag\"/" $files
  # A requirement such as `^0.1.0` would not accept a crate that is 0.2.0 at the new tag.
  # shellcheck disable=SC2086
  crates=$(sed -nE 's/^\s*([A-Za-z0-9_-]+)\s*=.*Spodeian\/spodeian-core.*tag = .*/\1/p' $files | sort -u)
  for c in $crates; do
    v=$(sed -nE '/^version = "/{s/.*"(.*)".*/\1/p;q}' "$core/crates/$c/Cargo.toml")
    [ -n "$v" ] || { echo "::error::$repo: cannot read the version of $c at $tag; no PR opened"; exit 1; }
    # shellcheck disable=SC2086
    sed -i -E "/^\s*$c\s*=.*Spodeian\/spodeian-core/ s/version = \"[^\"]*\"/version = \"^$v\"/" $files
  done
  if ! git diff --quiet; then
    # Refreshes only what the edits changed in the lock file, and proves the result resolves.
    for f in $files; do
      cargo update --workspace --manifest-path "$f" ||
        { echo "::error::$repo: $f does not resolve with spodeian-core $tag (cargo's error is above); no PR opened"; exit 1; }
    done
  fi
fi
# The tag's own shared files (plan §18.8). Older tags have none.
[ ! -f "$core/tools/shared.sh" ] || bash "$core/tools/shared.sh" copy . ||
  { echo "::error::shared files not copied into this repo; no bump PR (see the message above)"; exit 1; }
if [ -z "$(git status --porcelain)" ]; then echo "$repo: already on $tag"; exit 0; fi

git switch -q -c "$bump"
git add -A
git -c user.name="spodeian-bump" -c user.email="bump@users.noreply.github.com" commit -q -m "chore: spodeian-core $tag"
git push -q -f origin "$bump"
if gh pr view "$bump" --repo "$repo" >/dev/null 2>&1; then
  echo "$repo: PR already open"
else
  gh pr create --repo "$repo" --base "$base" --head "$bump" \
    --title "chore: spodeian-core $tag" \
    --body "## What and why
Automated bump to spodeian-core $tag, with core's shared files.

## Risk and undo
A change in core can break this repo. Undo by reverting the merge.

## Not checked
Nothing has run yet. tools/merge.sh runs the checks for a pull request into dev; for one into main, run tools/local-ci.sh.

## Deploys
No.

## Review needed
no, unless this repo is a live client site or the core changelog names a breaking change: then change this to yes."
fi
# Checking and merging an older bump as well would be wasted work.
gh pr list --repo "$repo" --base "$base" --json number,headRefName \
  --jq '.[] | select(.headRefName | startswith("bump/spodeian-core-")) | select(.headRefName != "'"$bump"'") | .number' |
  while read -r old; do gh pr close "$old" --repo "$repo" --comment "Superseded by the $tag bump."; done
