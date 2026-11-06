#!/usr/bin/env bash
set -euo pipefail
# Packaging script for BD-TTS Linux packages (deb + AppImage) via cargo-packager.
# Run on Linux or WSL2. Requires: cargo, cargo-packager, dpkg-deb (deb), appimagetool (AppImage).

set -o pipefail

cd "$(dirname "$0")/.."

echo "BD-TTS Linux packaging" >&2

# Check prerequisites
if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo not found in PATH" >&2
    exit 1
fi

if ! command -v cargo-packager >/dev/null 2>&1; then
    echo "cargo-packager not found; installing..." >&2
    cargo install cargo-packager --locked || exit 1
fi

# Check platform
if [[ "$(uname -s)" != "Linux" ]]; then
    echo "This script should be run on Linux or WSL2" >&2
    exit 1
fi

# Build release
echo "Building release..." >&2
cargo build --release || exit 1

# Package
echo "Running cargo-packager..." >&2
cargo packager --release || exit 1

echo ""
echo "Packages:"
find dist/installers -type f -exec ls -lh {} \; 2>/dev/null | awk '{print $9, $5}'
echo ""
echo "Done."
