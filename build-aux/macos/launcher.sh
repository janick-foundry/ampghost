#!/bin/bash
# Starts AmpGhost from its bundle: points GTK at the bundled data and keeps
# what the application prints in ~/Library/Logs/AmpGhost.log until the next
# start.
contents=$(cd "$(dirname "$0")/.." && pwd)
logs=$HOME/Library/Logs
mkdir -p "$logs"

export XDG_DATA_DIRS="$contents/Resources/share" NO_COLOR=1
exec "$contents/MacOS/ampghost-bin" "$@" >"$logs/AmpGhost.log" 2>&1
