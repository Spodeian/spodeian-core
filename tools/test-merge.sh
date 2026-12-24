#!/usr/bin/env bash
# Self-check of merge.sh and the commit-msg hook with a throwaway repository and a stand-in
# for `gh`: bash tools/test-merge.sh
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail() { echo "FAILED: $1"; cat "$tmp/out" 2>/dev/null; exit 1; }
export LOCAL_CI_SLOT_DIR="$tmp/slots" MERGE_POLL=${MERGE_POLL:-1} MERGE_STUB="$tmp/stub"
export GIT_CONFIG_GLOBAL="$tmp/gitconfig"
git config --global user.name test
git config --global user.email test@users.noreply.github.com
git config --global core.autocrlf false
git config --global init.defaultBranch dev

# gh answers from files in $MERGE_STUB, and "merges" by moving the base to the named commit.
mkdir "$tmp/bin" "$tmp/stub"
cat >"$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
answer() { cat "$MERGE_STUB/$1"; }
list() { # file: the item count, then the items of the page asked for
  local page=${path##*page=} items
  items=$(sed -n "$((page * 100 - 99)),$((page * 100))p" "$MERGE_STUB/$1" 2>/dev/null)
  [ -n "$items" ] && printf '%s\n' "$(printf '%s\n' "$items" | wc -l | tr -d ' ')" "$items" || echo 0
}
[ "$1" = api ] || exit 1 # GraphQL, as in a cloud session
path=$2
case $path in
  "repos/{owner}/{repo}/pulls/1")
    case $4 in
      .state) answer state ;;
      .draft) answer isDraft ;;
      .base.ref) answer baseRefName ;;
      .head.ref) answer headRefName ;;
      .head.sha) git rev-parse "origin/$(answer headRefName)" ;;
      .title) answer title ;;
      .body*) answer body ;;
      *full_name*) answer isCrossRepository ;;
      *) exit 1 ;;
    esac ;;
  "repos/{owner}/{repo}/pulls/1/reviews?"*) list reviews ;;
  "repos/{owner}/{repo}/issues/1/comments?"*) list comments ;;
  "repos/{owner}/{repo}/issues/1/comments")
    echo "${4#body=}" >>"$MERGE_STUB/posted"
    [ ! -f "$MERGE_STUB/retarget" ] || echo main >"$MERGE_STUB/baseRefName" ;;
  "repos/{owner}/{repo}/merges")
    git push -q origin "${6#head=}:refs/heads/${4#base=}" && echo "${6#head=}" >>"$MERGE_STUB/merged" ;;
  *) exit 1 ;;
esac
STUB
chmod +x "$tmp/bin/gh"
export PATH="$tmp/bin:$PATH"

git init -q --bare "$tmp/origin.git"
git clone -q "$tmp/origin.git" "$tmp/work" 2>/dev/null
cd "$tmp/work"
mkdir tools
cp "$here/shared/tools/local-ci.sh" "$here/shared/tools/merge.sh" tools/
echo 'step "outcome" test ! -f broken
step "nothing leaks into the checks" test -z "${MERGE_FROM_BASE:-}"' >tools/ci-steps.sh
git add -A && git commit -qm "chore: seed" && git push -q origin dev
git switch -q -c feature
echo change >change && git add -A && git commit -qm "chore: change" && git push -q origin feature

set_pr() { # title, review answer
  echo open >"$MERGE_STUB/state"
  echo false >"$MERGE_STUB/isDraft"
  echo dev >"$MERGE_STUB/baseRefName"
  echo feature >"$MERGE_STUB/headRefName"
  echo "$1" >"$MERGE_STUB/title"
  echo false >"$MERGE_STUB/isCrossRepository"
  # The real template, filled in under each comment as GitHub presents it.
  awk -v review="$2" '/^## / { if (name) print text; name = $0; text = "x"; if (name == "## Review needed") text = review }
    /-->$/ { print; print text; name = ""; next } { print }' \
    "$here/shared/.github/pull_request_template.md" >"$MERGE_STUB/body"
  : >"$MERGE_STUB/reviews"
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
set_pr "chore: change" "Not sure"
refused "yes or no" "an unclear review answer"
set_pr "chore: change" no
echo true >"$MERGE_STUB/isCrossRepository"
refused "from a fork" "a PR from a fork"
set_pr "chore: change" no
echo dev >"$MERGE_STUB/headRefName"
refused "not a feature branch" "a PR whose branch is dev"
set_pr "chore: change" no
echo main >"$MERGE_STUB/baseRefName"
refused "targets main" "a wrong base"
git -C "$tmp/origin.git" branch -m dev main && git fetch -q --prune
refused "targets main" "a merge into main in a repo without dev"
git -C "$tmp/origin.git" branch -m main dev && git fetch -q --prune
set_pr "chore: change" no
echo true >"$MERGE_STUB/isDraft"
refused "is a draft" "a draft"
# The PR changes while the checks run: this step does it, on the branch only.
echo 'fresh "change the PR" sh "$MERGE_STUB/during"' >>tools/ci-steps.sh
git commit -qam "ci: change" && git push -q origin feature
changed() { # command run during the checks, reason, description
  echo "$1" >"$MERGE_STUB/during"
  set_pr "ci: change" yes
  echo "OWNER Reviewed $(git rev-parse HEAD): pass" >"$MERGE_STUB/comments"
  refused "$2" "$3"
  grep -q "PASS change the PR" "$tmp/out" || fail "$3: it happens during the checks"
}
changed 'echo main >"$MERGE_STUB/baseRefName"' "no longer targets dev" "a base edited during the checks"
changed 'echo closed >"$MERGE_STUB/state"' "is not open" "a PR closed during the checks"
changed 'echo true >"$MERGE_STUB/isDraft"' "is a draft" "a PR made a draft during the checks"
changed 'git push -q -f origin HEAD~1:refs/heads/feature' "other commits" "a push during the checks"
git reset -q --hard HEAD~1 && git push -q -f origin feature
set_pr "chore: change" yes
refused "no review yet" "an unreviewed PR"
echo "NONE Reviewed $(git rev-parse HEAD): pass" >"$MERGE_STUB/comments"
refused "no review yet" "a review by an outsider"
echo "OWNER Reviewed $(git rev-parse HEAD): changes needed" >"$MERGE_STUB/comments"
refused "asks for changes" "a failed review"
printf 'OWNER Reviewed %s: pass\nOWNER Reviewed %s: fail\n' "$(git rev-parse HEAD)" "$(git rev-parse HEAD)" >"$MERGE_STUB/comments"
refused "asks for changes" "any verdict but pass, after a pass"
{ for _ in $(seq 100); do echo "OWNER Reviewed $(git rev-parse HEAD): pass"; done
  echo "OWNER Reviewed $(git rev-parse HEAD): changes needed"; } >"$MERGE_STUB/comments"
refused "asks for changes" "a failed review on the second page of comments"
echo "OWNER Reviewed $(git rev-parse HEAD): pass" >"$MERGE_STUB/comments"
printf 'MEMBER ann CHANGES_REQUESTED\nMEMBER ann COMMENTED\nMEMBER ann PENDING\n' >"$MERGE_STUB/reviews"
refused "requested changes" "a request for changes, then a comment and a pending review"
# An approval, or an outsider's request, gets as far as the next gate.
printf 'MEMBER ann CHANGES_REQUESTED\nMEMBER ann APPROVED\nNONE bob CHANGES_REQUESTED\n' >"$MERGE_STUB/reviews"
echo "OWNER Reviewed $(git rev-parse HEAD): changes needed" >"$MERGE_STUB/comments"
refused "asks for changes" "an approval lifts a request, and an outsider's does not block"
rm "$MERGE_STUB/reviews"
echo "OWNER Reviewed $(git rev-parse HEAD): pass" >"$MERGE_STUB/comments"
reviewed=$(git rev-parse HEAD)
echo more >>change && git commit -qam "chore: more" && git push -q origin feature
refused "after the review" "a change made after the review"
git reset -q --hard "$reviewed" && git push -q -f origin feature
git switch -q dev && echo aside >aside && git add -A && git commit -qm "chore: aside" && git push -q origin dev
git switch -q feature && git merge -q --no-commit origin/dev && echo sneaked >>change && git add -A &&
  git commit -qm "Merge branch dev" && git push -q origin feature
set_pr "chore: change" yes
echo "OWNER Reviewed $reviewed: pass" >"$MERGE_STUB/comments"
refused "after the review" "an edit hidden in a merge commit"

set_pr "chore: change" no
touch broken && git add -A && git commit -qm "chore: break" && git push -q origin feature
refused "checks failed" "a red PR"
git rm -q broken && git commit -qm "chore: mend" && git push -q origin feature
git branch -q keep
echo 'step "outcome" true' >tools/ci-steps.sh && git commit -qam "chore: weaker checks" && git push -q origin feature
set_pr "chore: change" no
refused "changes the checks" "a PR that edits its own checks"
sed -i '/it changes the checks/d' tools/merge.sh
git commit -qam "chore: no gate" && git push -q origin feature
set_pr "chore: change" no
refused "changes the checks" "a PR that loosens merge.sh is judged by the base's copy"
git reset -q --hard keep && git push -q -f origin feature

# dev has moved on: it is merged in, checked, and that commit is what gets merged.
git switch -q dev && echo other >other && git add -A && git commit -qm "chore: other" && git push -q origin dev
git switch -q feature
set_pr "chore: change" yes
echo "OWNER Reviewed $(git rev-parse HEAD): pass" >"$MERGE_STUB/comments"
merge || fail "a reviewed PR that is behind is brought up to date and merged"
[ "$(cat "$MERGE_STUB/merged")" = "$(git rev-parse HEAD)" ] || fail "the checked commit is the one merged"
git merge-base --is-ancestor origin/dev HEAD || fail "dev was merged into the branch"
grep -q "$(git rev-parse HEAD)" "$MERGE_STUB/posted" || fail "the result is posted on the PR"

# The base is edited after the last look at it.
echo late >late && git add -A && git commit -qm "chore: late" && git push -q origin feature
set_pr "chore: change" no
touch "$MERGE_STUB/retarget"
merge || fail "a base edited at the last moment does not stop the merge into dev"
rm "$MERGE_STUB/retarget"
git fetch -q origin
git merge-base --is-ancestor HEAD origin/dev || fail "it still merges into dev"
if git rev-parse -q --verify origin/main >/dev/null; then fail "nothing reaches main"; fi

# A held lock is waited for, then taken.
mkdir .git/merge.lock
sleep 120 &
holder=$!
echo $holder >.git/merge.lock/pid
set_pr "chore: change" no
: >"$tmp/out"
merge &
waiter=$!
for _ in $(seq 60); do
  grep -q "waiting for another merge" "$tmp/out" 2>/dev/null && break
  sleep 1
done
grep -q "waiting for another merge" "$tmp/out" || fail "it waits for the lock"
[ ! -f "$MERGE_STUB/merged" ] || fail "it does not merge while the lock is held"
kill $holder
wait $waiter || fail "a second merge runs after the first"

hook() { printf "$1" >"$tmp/msg" && bash "$here/shared/.githooks/commit-msg" "$tmp/msg" >"$tmp/out" 2>&1; }
hook 'chore: tidy\n' || fail "a plain chore passes"
hook 'fix(ui): keep zoom\n\nIt was lost on reload.\n' || fail "a fix with a body passes"
hook 'Merge branch dev\n' || fail "a merge commit passes"
if hook 'tidy things\n'; then fail "a message without a type is refused"; fi
if hook '\ntidy things\n'; then fail "a blank first line does not skip the check"; fi
if hook 'fix: keep zoom\n\nCo-Authored-By: a <a@b>\n'; then fail "a fix needs a reason, not only a trailer"; fi
if hook 'feat!: drop it\n\nNobody uses it.\n'; then fail "a breaking change needs its footer"; fi
if hook "chore: $(printf 'x%.0s' {1..70})\n"; then fail "a long subject is refused"; fi
echo "merge.sh and commit-msg: all checks passed"
