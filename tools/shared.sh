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
sums() { files | while IFS= read -r f; do echo "$(sum "$src/$f") $f"; done; }

case ${1:-} in
  copy)
    dest=${2:?usage: bash tools/shared.sh copy <repo>}
    files | while IFS= read -r f; do
      mkdir -p "$dest/$(dirname "$f")"
      cp "$src/$f" "$dest/$f"
      # So that a repo which commits from Windows still records the scripts as programs.
      case $f in *.sh | .githooks/*) git -C "$dest" add --chmod=+x -- "$f" ;; esac
    done
    mkdir -p "$dest/tools"
    sums >"$dest/tools/shared.sums"
    ;;
  check)
    dest=$(dirname "$src") status=0
    sums | diff - <(tr -d '\r' <"$dest/tools/shared.sums") >/dev/null ||
      { echo "tools/shared.sums is stale"; status=1; }
    while IFS= read -r f; do
      [ "$(sum "$src/$f")" = "$(sum "$dest/$f")" ] || { echo "$f differs from shared/$f"; status=1; }
    done < <(files)
    [ $status = 0 ] || echo "run: bash tools/shared.sh copy ."
    exit $status
    ;;
  *) echo "usage: bash tools/shared.sh copy <repo> | check" >&2; exit 2 ;;
esac
