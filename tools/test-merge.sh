#!/usr/bin/env bash
# Self-check of merge.sh and the commit-msg hook with a throwaway repository and a stand-in
# for `gh`: bash tools/test-merge.sh
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail() { echo "FAILED: $1"; cat "$tmp/out" 2>/dev/null; exit 1; }
export LOCAL_CI_SLOT_DIR="$tmp/slots" MERGE_POLL=1 MERGE_STUB="$tmp/stub"
export GIT_CONFIG_GLOBAL="$tmp/gitconfig"
git config --global user.name test
git config --global user.email test@users.noreply.github.com
git config --global core.autocrlf false
git config --global init.defaultBranch dev

# gh answers from files in $MERGE_STUB, and "merges" by moving dev to the named commit.
mkdir "$tmp/bin" "$tmp/stub"
cat >"$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
case "$1 $2" in
  "pr view")
    case $5 in
      headRefOid) git rev-parse "origin/$(cat "$MERGE_STUB/headRefName")" ;;
      comments) cat "$MERGE_STUB/comments" ;;
      *) cat "$MERGE_STUB/$5" ;;
    esac ;;
  "pr comment") echo "$5" >>"$MERGE_STUB/posted" ;;
  "pr merge") git push -q origin "$6:refs/heads/dev" && echo "$6" >>"$MERGE_STUB/merged" ;;
  api*) exit 1 ;;
esac
STUB
chmod +x "$tmp/bin/gh"
export PATH="$tmp/bin:$PATH"

git init -q --bare "$tmp/origin.git"
git clone -q "$tmp/origin.git" "$tmp/work" 2>/dev/null
cd "$tmp/work"
mkdir tools
cp "$here/shared/tools/local-ci.sh" "$here/shared/tools/merge.sh" tools/
echo 'step "outcome" test ! -f broken' >tools/ci-steps.sh
git add -A && git commit -qm "chore: seed" && git push -q origin dev
git switch -q -c feature
echo change >change && git add -A && git commit -qm "chore: change" && git push -q origin feature

set_pr() { # title, review answer
  echo OPEN >"$MERGE_STUB/state"
  echo dev >"$MERGE_STUB/baseRefName"
  echo feature >"$MERGE_STUB/headRefName"
  echo "$1" >"$MERGE_STUB/title"
  printf '## What and why\nx\n## Risk and undo\nx\n## Not checked\nNothing\n## Deploys\nNo\n## Review needed\n<!-- yes or no -->\n%s\n' \
    "$2" >"$MERGE_STUB/body"
  : >"$MERGE_STUB/reviewDecision"
  : >"$MERGE_STUB/comments"
  rm -f "$MERGE_STUB/merged"
}
merge() { bash tools/merge.sh 1 >"$tmp/out" 2>&1; }
refused() { # reason expected in the output, description
  if merge; then fail "$2 is refused"; fi
  grep -q "$1" "$tmp/out" || fail "$2: says why"
  [ ! -f "$MERGE_STUB/merged" ] || fail "$2: nothing is merged"
}

set_pr "did some things" no
refused "the title" "a bad title"
set_pr "chore: change" ""
refused "Review needed" "an unfilled template"
set_pr "chore: change" no
echo main >"$MERGE_STUB/baseRefName"
refused "targets main" "a wrong base"
set_pr "chore: change" yes
refused "no review yet" "an unreviewed PR"
echo "NONE Reviewed $(git rev-parse HEAD): pass" >"$MERGE_STUB/comments"
refused "no review yet" "a review by an outsider"
echo "OWNER Reviewed $(git rev-parse HEAD): changes needed" >"$MERGE_STUB/comments"
refused "asks for changes" "a failed review"
echo "OWNER Reviewed $(git rev-parse HEAD): pass" >"$MERGE_STUB/comments"
reviewed=$(git rev-parse HEAD)
echo more >>change && git commit -qam "chore: more" && git push -q origin feature
refused "after the review" "a change made after the review"

set_pr "chore: change" no
touch broken && git add -A && git commit -qm "chore: break" && git push -q origin feature
refused "checks failed" "a red PR"
git rm -q broken && git commit -qm "chore: mend" && git push -q origin feature

# dev has moved on: it is merged in, checked, and that commit is what gets merged.
git switch -q dev && echo other >other && git add -A && git commit -qm "chore: other" && git push -q origin dev
git switch -q feature
set_pr "chore: change" yes
echo "OWNER Reviewed $(git rev-parse HEAD): pass" >"$MERGE_STUB/comments"
merge || fail "a reviewed PR that is behind is brought up to date and merged"
[ "$(cat "$MERGE_STUB/merged")" = "$(git rev-parse HEAD)" ] || fail "the checked commit is the one merged"
git merge-base --is-ancestor origin/dev HEAD || fail "dev was merged into the branch"
grep -q "$(git rev-parse HEAD)" "$MERGE_STUB/posted" || fail "the result is posted on the PR"

# A held lock is waited for, then taken.
mkdir .git/merge.lock
sleep 3 &
echo $! >.git/merge.lock/pid
set_pr "chore: change" no
merge || fail "a second merge runs after the first"
grep -q "waiting for another merge" "$tmp/out" || fail "it waits for the lock"

hook() { printf "$1" >"$tmp/msg" && bash "$here/shared/.githooks/commit-msg" "$tmp/msg" >"$tmp/out" 2>&1; }
hook 'chore: tidy\n' || fail "a plain chore passes"
hook 'fix(ui): keep zoom\n\nIt was lost on reload.\n' || fail "a fix with a body passes"
hook 'Merge branch dev\n' || fail "a merge commit passes"
if hook 'tidy things\n'; then fail "a message without a type is refused"; fi
if hook 'fix: keep zoom\n\nCo-Authored-By: a <a@b>\n'; then fail "a fix needs a reason, not only a trailer"; fi
if hook 'feat!: drop it\n\nNobody uses it.\n'; then fail "a breaking change needs its footer"; fi
if hook "chore: $(printf 'x%.0s' {1..70})\n"; then fail "a long subject is refused"; fi
echo "merge.sh and commit-msg: all checks passed"
