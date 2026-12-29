#!/bin/bash
# Starts AmpGhost from its bundle: points GTK at the bundled data and writes
# what the application prints to a file next to the bundle.
contents=$(cd "$(dirname "$0")/.." && pwd)
logs=$(cd "$contents/../.." && pwd)
[ -w "$logs" ] || logs=$HOME/Library/Logs

export XDG_DATA_DIRS="$contents/Resources/share"
export RUST_LOG="${RUST_LOG:-debug}" NO_COLOR=1

exec "$contents/MacOS/ampghost-bin" "$@" >"$logs/ampghost-$(date +%Y%m%d-%H%M%S).txt" 2>&1
