#!/bin/sh
# Requires rustup target add wasm32-wasip2.
set -eu
cd "$(dirname "$0")/.."
# Check the guest independently. A workspace build unifies the desktop's
# features with the SDK's and cannot verify the standalone dependency graph.
guest_tree=$(cargo tree --locked -p demo-tools --target wasm32-wasip2 \
    --edges normal,build --prefix none --format '{p} features={f}')
printf '%s\n' "$guest_tree" | awk '
    $1 == "open-deveco-core" && /features=([^ ]*,)?ide(,| |$)/ { bad = 1 }
    $1 ~ /^open-deveco-/ && $1 != "open-deveco-core" && $1 != "open-deveco-plugin-sdk" { bad = 1 }
    $1 ~ /^(wasmtime|gpui|nsh-core)$/ { bad = 1 }
    bad { print "Unexpected guest dependency: " $0; exit 1 }
'
cargo build -p demo-tools --target wasm32-wasip2 --target-dir target/plugin-demo --release --locked -j 1
cp target/plugin-demo/wasm32-wasip2/release/extension.wasm examples/plugins/demo-tools/extension.wasm
cargo test -p open-deveco-desktop --test plugin_wasm --locked -j 1 -- --ignored --test-threads=1
cargo test -p open-deveco-desktop --bin open-deveco --locked -j 1 \
    vcs_guest_reads_a_real_repository_and_loses_access_when_disabled -- --ignored --test-threads=1
