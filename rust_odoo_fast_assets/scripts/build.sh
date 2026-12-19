#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARCH="$(uname -m)"
TARGET_DIR="$ROOT/bin/$ARCH"
mkdir -p "$TARGET_DIR"

cd "$ROOT/rust"
unset CARGO_TARGET_DIR
cargo build --release
cp "$ROOT/rust/target/release/rust_odoo_fast_assets" "$TARGET_DIR/rust_odoo_fast_assets"
chmod +x "$TARGET_DIR/rust_odoo_fast_assets"

echo "Built $TARGET_DIR/rust_odoo_fast_assets"
