#!/usr/bin/env bash
# Usage: bump-dependent.sh <owner/repo> <branch> <new-tag>
# Opens (or updates) a PR in <owner/repo> that moves every spodeian-core git tag to <new-tag>.
# Needs GH_TOKEN (contents + pull requests on that repo) and git, cargo, gh.
# Replaced by `xtask bump-core` once P3d lands (plan §11.3).
set -euo pipefail
repo=$1 base=$2 tag=$3
work=$(mktemp -d)
bump="bump/spodeian-core-$tag"

gh auth setup-git   # lets plain `git push` use GH_TOKEN
gh repo clone "$repo" "$work" -- --branch "$base" --depth 1 -q
cd "$work"

# Only lines that point at spodeian-core's git URL carry the tag.
files=$(grep -rl --include=Cargo.toml 'Spodeian/spodeian-core' . | grep -v '/target/' || true)
if [ -z "$files" ]; then echo "$repo: no spodeian-core dependency"; exit 0; fi
# shellcheck disable=SC2086
sed -i -E "/Spodeian\/spodeian-core/ s/tag = \"v[0-9]+\.[0-9]+\.[0-9]+[^\"]*\"/tag = \"$tag\"/" $files
if git diff --quiet; then echo "$repo: already on $tag"; exit 0; fi

# Refresh only the core crates in the lock file.
# shellcheck disable=SC2086
crates=$(grep -h 'Spodeian/spodeian-core' $files | sed -E 's/^\s*([A-Za-z0-9_-]+)\s*=.*/\1/' | sort -u)
for c in $crates; do cargo update -p "$c" 2>&1 | tail -1 || true; done

git switch -q -c "$bump"
git add -A
git -c user.name="spodeian-bump" -c user.email="bump@users.noreply.github.com" commit -q -m "chore: spodeian-core $tag"
git push -q -f origin "$bump"
if gh pr view "$bump" --repo "$repo" >/dev/null 2>&1; then
  echo "$repo: PR already open"
else
  gh pr create --repo "$repo" --base "$base" --head "$bump" \
    --title "chore: spodeian-core $tag" \
    --body "Automated bump to spodeian-core $tag. Review the core changelog, run tools/local-ci.sh, then merge."
fi
# Checking and merging an older bump as well would be wasted work.
gh pr list --repo "$repo" --base "$base" --json number,headRefName \
  --jq '.[] | select(.headRefName | startswith("bump/spodeian-core-")) | select(.headRefName != "'"$bump"'") | .number' |
  while read -r old; do gh pr close "$old" --repo "$repo" --comment "Superseded by the $tag bump."; done
