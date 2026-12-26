#!/usr/bin/env bash
# Build the isolated variants in a fresh directory. Do not patch the checkout.
set -euo pipefail
umask 077
if [[ $# != 2 || $(uname -sm) != 'Linux x86_64' ]]; then
    echo 'Usage on Linux x86-64: bash build.sh BASE_CHECKOUT NEW_DIRECTORY' >&2
    exit 2
fi
lab=$(cd -- "$(dirname -- "$0")" && pwd -P)
base=$(cd -- "$1" && pwd -P)
test -s "$base/web/dist/index.html"
mkdir -- "$2"
out=$(cd -- "$2" && pwd -P)
mkdir -p "$out/build/web" "$out/build/python/baseline_profiler" "$out/build/research/qa" "$out/build/examples"
cd "$out/build"
cp -R "$base/src" .
cp "$base"/{Cargo.lock,Cargo.toml,build.rs} .
cp -R "$base/web/dist" web/
cp "$base"/python/baseline_profiler/{__init__,_runner}.py python/baseline_profiler/
cp "$base/research/qa/demo.json" research/qa/
cp "$base/examples/image-batch.json" examples/
export CARGO_TARGET_DIR="$PWD/target"
# Keep patch paths relative to this copy even if the caller chose a directory inside a checkout.
export GIT_CEILING_DIRECTORIES="$out"
git apply --no-index --check "$lab/adapter.patch"
cargo build --release --locked --offline
cp target/release/prof "$out/current"
cp "$lab"/{audit,paired,service}.rs "$lab/../fit.rs" src/native/
git apply --no-index "$lab/adapter.patch"
for mode in writer reader; do
    deferred=false
    if [[ "$mode" == reader ]]; then deferred=true; fi
    {
        echo "pub const DEFER: bool = $deferred;"
        cat "$lab/bank.rs"
    } > src/native/bank.rs
    cargo build --release --locked --offline
    cp target/release/prof "$out/$mode"
done
for mode in packed common; do
    git apply --no-index "$lab/$mode.patch"
    cargo build --release --locked --offline
    cp target/release/prof "$out/$mode"
    cargo test --release --locked --offline --bin prof native::bank:: -- --nocapture
    git apply --no-index --reverse "$lab/$mode.patch"
done
