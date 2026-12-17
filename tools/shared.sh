#!/usr/bin/env bash
# The files every repo shares (ecosystem plan §18.8). Edit them in shared/, never in place.
#
#   bash tools/shared.sh copy <repo>   put them in <repo>, with their checksums
#   bash tools/shared.sh check         core's own copies and checksums match shared/
#
# local-ci.sh fails a repo whose copy differs from tools/shared.sums.
set -eu
src=$(cd "$(dirname "$0")/.." && pwd)/shared
files() { (cd "$src" && find . -type f | sed 's|^\./||' | LC_ALL=C sort); }
# Line endings are ignored, so a CRLF checkout has the same sums.
sum() { tr -d '\r' <"$1" | git hash-object --stdin; }
sums() { while IFS= read -r f; do echo "$(sum "$src/$f") $f"; done; }

case ${1:-} in
  copy)
    dest=${2:?usage: bash tools/shared.sh copy <repo>}
    # A repo may have written its own agent instructions; they are not ours to overwrite.
    for f in AGENTS.md CLAUDE.md; do
      [ ! -f "$dest/$f" ] || tr -d '\r' 2>/dev/null <"$dest/tools/shared.sums" | grep -q " $f\$" ||
        { echo "$f is the repo's own: move what it says elsewhere, delete it, then copy again" >&2; exit 1; }
    done
    # release.sh merges dev into main, so a repo that has none (no dev branch) is not given one.
    list=$(files | while IFS= read -r f; do
      [ "$f" != tools/release.sh ] || [ -f "$dest/$f" ] || continue
      echo "$f"
    done)
    while IFS= read -r f; do
      mkdir -p "$dest/$(dirname "$f")"
      cp "$src/$f" "$dest/$f"
      case $f in
        # The first for Linux, where git reads the mode from disk; the second for Windows.
        *.sh | .githooks/*) chmod +x "$dest/$f" && git -C "$dest" add --chmod=+x -- "$f" ;;
      esac
    done <<<"$list"
    mkdir -p "$dest/tools"
    sums <<<"$list" >"$dest/tools/shared.sums"
    ;;
  check)
    dest=$(dirname "$src") status=0
    files | sums | diff - <(tr -d '\r' <"$dest/tools/shared.sums") >/dev/null ||
      { echo "tools/shared.sums is stale"; status=1; }
    while IFS= read -r f; do
      [ "$(sum "$src/$f")" = "$(sum "$dest/$f")" ] || { echo "$f differs from shared/$f"; status=1; }
    done < <(files)
    [ $status = 0 ] || echo "run: bash tools/shared.sh copy ."
    exit $status
    ;;
  *) echo "usage: bash tools/shared.sh copy <repo> | check" >&2; exit 2 ;;
esac
