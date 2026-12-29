#!/usr/bin/env bash
# Unpacks target/macos-build/AmpGhost.zip where no Homebrew can help it, starts
# it and lets a virtual MIDI port called KATANA come and go. Fails when the
# application does not keep running or does not notice the port. Leaves the log
# and a screenshot in target/macos-build/smoke-test. Meant for a throwaway
# machine: it moves Homebrew away.
set -euo pipefail
cd "$(dirname "$0")/../.."

result=$PWD/target/macos-build/smoke-test
rm -rf "$result"
mkdir -p "$result"
ditto -x -k target/macos-build/AmpGhost.zip "$result"
swiftc -o "$result/virtual-katana" build-aux/macos/virtual-katana.swift
sudo mv /opt/homebrew /opt/homebrew-away

open "$result/AmpGhost.app"
sleep 15
screencapture -x "$result/screen.png" || true
"$result/virtual-katana" 10
sleep 10

failed=0
pgrep -x ampghost-bin || { echo "the application does not run any more"; failed=1; }
cat "$result"/ampghost-*.txt
ports=$(sed -n 's/.*MIDI ports listed //p' "$result"/ampghost-*.txt | uniq)
printf 'port lists in order:\n%s\n' "$ports"
[[ $ports == *'inputs={}'*'inputs={"KATANA"}'*'inputs={}'* ]] || { echo "the port was not noticed coming and going"; failed=1; }
rm -rf "$result/AmpGhost.app" "$result/virtual-katana"
exit "$failed"
