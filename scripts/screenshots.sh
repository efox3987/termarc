#!/usr/bin/env bash
# Regenerate the README screenshots (docs/screenshots/*.svg) from the games themselves.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo run -q --release -p delve --example screenshots > /dev/null
cargo run -q --release -p cavefall --example screenshots > /dev/null
cargo run -q --release -p deepcore --example screenshots > /dev/null
ls -l docs/screenshots
