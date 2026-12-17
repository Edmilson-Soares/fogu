#!/usr/bin/env bash
# The test that needs VS Code itself: fogu.json and fogu.lock get JSON support
# when they are the first files opened. Not part of `npm test`, which needs no
# VS Code. Run after `npm run build`, with CODE set to a VS Code executable
# (default: the macOS app).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
ext="$(cd "$here/../.." && pwd)"
code="${CODE:-/Applications/Visual Studio Code.app/Contents/MacOS/Code}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
cp -R "$here/workspace" "$tmp/workspace"
"$code" --disable-extensions --skip-welcome --skip-release-notes --disable-workspace-trust \
  --user-data-dir "$tmp/user" --extensions-dir "$tmp/extensions" \
  --extensionDevelopmentPath="$ext" --extensionTestsPath="$here/json.cjs" "$tmp/workspace"
echo "e2e: fogu.json and fogu.lock have JSON support"
