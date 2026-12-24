#!/bin/sh
set -eu
cd "$(dirname "$0")"
# Use the Apple SDK linker even when the caller's shell puts a Nix cc first.
if [ "$(uname -s)" = Darwin ]; then
    export PATH="/usr/bin:/bin:$PATH"
fi
if [ ! -f web/dist/index.html ]; then
    echo "Build the web assets first with (cd web && bun install --frozen-lockfile && bun run build)" >&2
    exit 1
fi
exec cargo run --locked --bin prof -- serve "$@"
