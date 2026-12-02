#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo install --path . --locked
bin="$(command -v ccview-rs || echo "$HOME/.cargo/bin/ccview-rs")"
codesign --force -s - -i dev.ccview-rs -r='designated => identifier "dev.ccview-rs"' "$bin"
codesign -v -R='identifier "dev.ccview-rs"' "$bin"
echo "installed and signed $bin"
