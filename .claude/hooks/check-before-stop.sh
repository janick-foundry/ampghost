#!/usr/bin/env bash
set -u
cat >/dev/null
cd "${CLAUDE_PROJECT_DIR:-$(cd "$(dirname "$0")/../.." && pwd)}" || exit 0
watched=(crates Cargo.toml Cargo.lock check.sh deny.toml build-aux .cargo ':(exclude,glob)**/*.md')
if [ -z "$(git status --porcelain -- "${watched[@]}" 2>/dev/null)" ]; then
    exit 0
fi
git_dir=$(git rev-parse --git-dir 2>/dev/null) || exit 0
passed="$git_dir/ampghost-check-passed"
failed="$git_dir/ampghost-check-failed"
state=$(git ls-files -z --cached --others --exclude-standard -- "${watched[@]}" \
    | xargs -0 sha256sum 2>/dev/null | sha256sum | cut -d' ' -f1)
if [ "$(cat "$passed" 2>/dev/null)" = "$state" ]; then
    exit 0
fi
if [ "$(cat "$failed" 2>/dev/null)" = "$state" ]; then
    printf '{"systemMessage": "./check.sh failed for these sources the last time it ran and was not run again."}\n'
    exit 0
fi
if output=$(./check.sh 2>&1); then
    printf '%s\n' "$state" >"$passed"
    rm -f "$failed"
    exit 0
fi
printf '%s\n' "$state" >"$failed"
{
    printf './check.sh failed. Fix the cause before finishing; do not change check.sh or the lint settings to get past it.\n\n'
    printf '%s\n' "$output" \
        | awk '/^==> /{step=""} {step=step $0 "\n"} END{printf "%s", step}' \
        | tail -n 60
} >&2
exit 2
