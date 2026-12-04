#!/usr/bin/env bash
file=$(jq -r '.tool_response.filePath // .tool_input.file_path // empty')
root=${CLAUDE_PROJECT_DIR:-}
[ -n "$root" ] || exit 0
case "$file" in
    "$root"/crates/*.rs) cd "$root" && cargo fmt --all 2>/dev/null ;;
esac
exit 0
