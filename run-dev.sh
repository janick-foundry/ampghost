#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

log=target/ampghost-dev.log
mkdir -p target
printf 'log: %s\n' "$PWD/$log" >&2

schemas=target/gsettings-schemas
mkdir -p "$schemas"
glib-compile-schemas --strict --targetdir="$schemas" crates/ampghost-gtk/data
export GSETTINGS_SCHEMA_DIR="$PWD/$schemas"

cargo run -p ampghost-gtk --features dev -- "$@" 2>&1 \
    | tee >(sed -u 's/\x1b\[[0-9;]*m//g' >"$log")
