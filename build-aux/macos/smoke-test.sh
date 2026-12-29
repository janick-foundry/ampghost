#!/usr/bin/env bash
# Unpacks target/macos-build/AmpGhost.zip where no Homebrew can help it, starts
# it and lets a virtual Katana come and go. Fails when the application does not
# keep running or does not connect and disconnect. Leaves the log and
# screenshots in target/macos-build/smoke-test. Meant for a throwaway machine:
# it moves Homebrew away.
set -euo pipefail
cd "$(dirname "$0")/../.."

result=$PWD/target/macos-build/smoke-test
log=$HOME/Library/Logs/AmpGhost.log
rm -rf "$result"
mkdir -p "$result"
ditto -x -k target/macos-build/AmpGhost.zip "$result"
swiftc -o "$result/virtual-katana" build-aux/macos/virtual-katana.swift
sudo mv /opt/homebrew /opt/homebrew-away

open --env RUST_LOG=debug "$result/AmpGhost.app"
sleep 10
screencapture -x "$result/1-before.png" || true
"$result/virtual-katana" 18 &
sleep 14
screencapture -x "$result/2-connected.png" || true
wait
sleep 10
screencapture -x "$result/3-after.png" || true

failed=0
pgrep -x ampghost-bin || { echo "the application does not run any more"; failed=1; }
cat "$log"
cp "$log" "$result"
ports=$(sed -n 's/.*MIDI ports listed //p' "$log" | uniq)
printf 'port lists in order:\n%s\n' "$ports"
[[ $ports == *'inputs={}'*'inputs={"KATANA"}'*'inputs={}'* ]] || { echo "the port was not noticed coming and going"; failed=1; }
for event in "Katana connected" "Katana disconnected"; do
    grep -q "$event" "$log" || { echo "missing: $event"; failed=1; }
done
rm -rf "$result/AmpGhost.app" "$result/virtual-katana"
exit "$failed"
