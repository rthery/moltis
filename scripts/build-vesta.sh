#!/usr/bin/env bash
# Release build of the Vesta fork for macOS arm64: web UI assets, then the moltis
# binary with only the features Vesta uses. Output: target/release/moltis.
set -euo pipefail

FEATURES="web-ui,embedded-assets,agent,jemalloc,voice"

cd "$(dirname "$0")/.."
./scripts/build-web-assets.sh
cargo build --release -p moltis --no-default-features --features "$FEATURES"
target/release/moltis --version
