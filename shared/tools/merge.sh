#!/usr/bin/env bash
# The only way a pull request gets into dev (ecosystem plan §18.5). The same file in every
# repo; change it in spodeian-core's shared/ folder.
#
#   bash tools/merge.sh <PR>    with the PR's branch checked out and pushed
#
# It takes the repo's merge lock, merges current dev into the branch, runs the quick checks,
# posts the result and merges exactly the commit it checked. A PR that says it needs a
# review also needs the line "Reviewed <commit>: pass" from the owner, a member or a
# collaborator, with nothing but merges of dev committed after that commit.
set -euo pipefail
pr=${1:?usage: bash tools/merge.sh <PR>}
cd "$(git rev-parse --show-toplevel)"
die() { echo "merge: $1" >&2; exit 1; }
field() { gh pr view "$pr" --json "$1" --jq ".$1" | tr -d '\r'; }

[ "$(field state)" = OPEN ] || die "#$pr is not open"
base=$(field baseRefName) branch=$(field headRefName) title=$(field title)
git fetch -q origin
want=dev
git rev-parse -q --verify origin/dev >/dev/null || want=main # a repo without dev
[ "$base" = "$want" ] || die "#$pr targets $base, not $want"
[[ $title =~ ^(feat|fix|perf|refactor|test|docs|ci|build|chore|revert)(\([^\)]*\))?!?:\ .+ ]] && [ ${#title} -le 72 ] ||
  die "the title must be 'type(scope): subject', 72 characters at most (plan §18.3)"

# The text under a template heading, without the template's comments.
body=$(field body)
section() {
  printf '%s\n' "$body" | sed 's/<!--[^>]*-->//g' |
    awk -v h="## $1" '$0 == h { on = 1; next } /^## / { on = 0 } on && NF'
}
for heading in "What and why" "Risk and undo" "Not checked" "Deploys" "Review needed"; do
  [ -n "$(section "$heading")" ] || die "fill in '## $heading' in the description"
done
review=$(section "Review needed" | head -1 | tr 'A-Z' 'a-z')
case $review in yes* | no*) ;; *) die "'## Review needed' must start with yes or no" ;; esac

[ "$(git branch --show-current)" = "$branch" ] || die "check out $branch first"
[ -z "$(git status --porcelain)" ] || die "commit or remove your changes first"
[ "$(git rev-parse HEAD)" = "$(field headRefOid)" ] || die "$branch and the PR differ; push or pull first"

# One merge at a time, across every worktree of this clone.
lock="$(git rev-parse --git-common-dir)/merge.lock" told=0
until mkdir "$lock" 2>/dev/null; do
  owner=$(cat "$lock/pid" 2>/dev/null || true)
  if [ -n "$owner" ] && ! kill -0 "$owner" 2>/dev/null; then
    rm -rf "$lock"
    continue
  fi
  [ $told = 1 ] || echo "merge: waiting for another merge in this repo (remove $lock if none is running)"
  told=1
  sleep "${MERGE_POLL:-5}"
done
trap 'rm -rf "$lock"' EXIT
echo $$ >"$lock/pid"

git fetch -q origin
if [ -n "$(field reviewDecision)" ] && [ "$(field reviewDecision)" = CHANGES_REQUESTED ]; then
  die "a reviewer requested changes"
fi
verdict=$(gh pr view "$pr" --json comments --jq '.comments[] | .authorAssociation as $a
    | .body | split("\n")[] | select(startswith("Reviewed ")) | $a + " " + .' |
  tr -d '\r' | sed -nE 's/^(OWNER|MEMBER|COLLABORATOR) Reviewed ([0-9a-f]{7,40}): (pass|changes needed)[[:space:]]*$/\2 \3/p' |
  tail -1)
case $verdict in
  *" changes needed") die "the latest review asks for changes" ;;
esac
if [[ $review == yes* ]]; then
  [ -n "$verdict" ] || die "no review yet: a comment must end 'Reviewed <commit>: pass'"
  reviewed=$(git rev-parse -q --verify "${verdict%% *}^{commit}") &&
    git merge-base --is-ancestor "$reviewed" HEAD || die "the reviewed commit is not on this branch"
  [ -z "$(git rev-list --no-merges "$reviewed..HEAD" "^origin/$base")" ] ||
    die "commits were added after the review; ask for another look"
fi

if ! git merge-base --is-ancestor "origin/$base" HEAD; then
  git merge -q --no-edit "origin/$base" || { git merge --abort; die "merging $base conflicts; resolve it on the branch"; }
fi
git push -q origin "HEAD:$branch"
head=$(git rev-parse HEAD)
bash tools/local-ci.sh --quick || die "the checks failed; nothing was merged"
records="$(git rev-parse --git-common-dir)/local-ci"
result=
for record in "$records/quick/$head" "$records/$head"; do
  [ -f "$record" ] && [ "$(head -1 "$record")" = pass ] && result=$(sed -n 2p "$record") && break
done
[ -n "$result" ] || die "no passing result was recorded for $head"
[ "$(git rev-parse HEAD)" = "$head" ] || die "the branch moved while the checks ran"
git fetch -q origin
git merge-base --is-ancestor "origin/$base" "$head" || die "$base moved during the checks; run this again"

gh pr comment "$pr" --body "\`bash tools/local-ci.sh --quick\` on \`$head\`: $result" >/dev/null
gh pr merge "$pr" --merge --match-head-commit "$head"
echo "merge: #$pr is in $base at $head"
