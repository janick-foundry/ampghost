#!/usr/bin/env bash
# Unpacks target/macos-build/AmpGhost.zip where no Homebrew can help it, starts
# it and fails when it does not keep running. Leaves the log and a screenshot
# in target/macos-build/smoke-test. Meant for a throwaway machine: it moves
# Homebrew away.
set -euo pipefail
cd "$(dirname "$0")/../.."

result=$PWD/target/macos-build/smoke-test
rm -rf "$result"
mkdir -p "$result"
ditto -x -k target/macos-build/AmpGhost.zip "$result"
sudo mv /opt/homebrew /opt/homebrew-away

open "$result/AmpGhost.app"
sleep 15
screencapture -x "$result/screen.png" || true
running=0
pgrep -x ampghost-bin || running=$?
cat "$result"/ampghost-*.txt
rm -rf "$result/AmpGhost.app"
exit "$running"
