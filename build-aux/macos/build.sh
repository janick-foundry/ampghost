#!/usr/bin/env bash
# Builds AmpGhost on a Mac with Homebrew and packs it with its libraries:
# target/macos-build/AmpGhost.zip
set -euo pipefail
cd "$(dirname "$0")/../.."

work=$PWD/target/macos-build
mkdir -p "$work"

brew install --quiet gtk4 libadwaita adwaita-icon-theme gettext librsvg pkgconf python
prefix=$(brew --prefix)

rustup toolchain install
GETTEXT_DIR=$(brew --prefix gettext)
export GETTEXT_DIR
export MACOSX_DEPLOYMENT_TARGET=15.0
export RUSTFLAGS="-Clink-arg=-headerpad_max_install_names"
cargo build --locked --release -p ampghost-gtk

"$prefix/bin/python3" build-aux/macos/package.py "$work" target/release/ampghost "$prefix"
printf '%s\n' "$work/AmpGhost.zip"
