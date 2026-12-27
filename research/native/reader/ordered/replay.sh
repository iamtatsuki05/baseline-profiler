#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 2 ]]; then
    echo 'Usage: bash replay.sh TOKIO_STREAM DEPENDENCIES_STREAM' >&2
    exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
tmp=$(mktemp -d)
trap 'rm -r -- "$tmp"' EXIT
cp "$here/replay.rs" "$tmp/"
repo=$(git -C "$here" rev-parse --show-toplevel)
git -C "$repo" archive 399ceab src/native/collect.rs src/native/report.rs | tar -x -C "$tmp"
(
    cd "$tmp"
    GIT_CEILING_DIRECTORIES=$(dirname -- "$tmp")
    export GIT_CEILING_DIRECTORIES
    for name in ordered edges small; do
        if [[ "$name" != ordered ]]; then
            git apply --no-index "$here/$name.patch"
        fi
        sed -n '/^pub(super) struct Call {/,/^const DIRECT_SLOTS/{ /^const DIRECT_SLOTS/!p; }' \
            src/native/collect.rs > "$name.rs"
    done
    rustc --edition=2024 -O replay.rs -o replay
)
"$tmp/replay" "$1" "$2"
