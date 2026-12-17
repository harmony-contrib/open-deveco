#!/bin/sh
# Build the grammar independently of the native IDE, then run the worker tests.
set -eu
cd "$(dirname "$0")/.."
./scripts/build-plugin-grammar.sh
cargo test --locked -p open-deveco-desktop --test grammar_wasm -j 1 -- --ignored --test-threads=1
