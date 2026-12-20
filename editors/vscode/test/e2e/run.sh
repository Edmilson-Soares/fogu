#!/usr/bin/env bash
# The tests that need VS Code itself. Not part of `npm test`, which needs no VS Code.
# Run after `npm run build`, with:
#   CODE  a VS Code executable (default: the macOS app)
#   FOGU  the fogu executable to use (default: `fogu` from the PATH); it is given to the
#         extension through the setting fogu.path
#   AUDIT=1  the feature tests print what works and what does not, and do not fail
#   FOGU_E2E_REPORT  a file where the feature tests write that table
# `run.sh` runs all of them; `run.sh json`, `run.sh features` or `run.sh version` one.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
ext="$(cd "$here/../.." && pwd)"
code="${CODE:-/Applications/Visual Studio Code.app/Contents/MacOS/Code}"
fogu="${FOGU:-$(command -v fogu || true)}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# one VS Code, with its own settings and extensions, for each test
vscode() { # name workspace [settings]
  mkdir -p "$tmp/$1/user/User"
  printf '%s' "${3:-{\}}" > "$tmp/$1/user/User/settings.json"
  cp -R "$2" "$tmp/$1/workspace"
  "$code" --disable-extensions --skip-welcome --skip-release-notes --disable-workspace-trust \
    --user-data-dir "$tmp/$1/user" --extensions-dir "$tmp/$1/extensions" \
    --extensionDevelopmentPath="$ext" --extensionTestsPath="$here/$1.cjs" "$tmp/$1/workspace"
}

for t in ${1:-json features version}; do
  case "$t" in
    json)
      vscode json "$here/workspace"
      echo "e2e: fogu.json and fogu.lock have JSON support" ;;
    features)
      [ -n "$fogu" ] || { echo "e2e: set FOGU to a fogu 0.9 executable" >&2; exit 1; }
      vscode features "$here/project" "{\"fogu.path\": \"$fogu\"}"
      echo "e2e: types, completion, hover, signatures, definitions, errors, lenses, packages and the standard modules" ;;
    version)
      # a fogu that is not 0.9: it is reported, with its path, and not used
      mkdir -p "$tmp/old"
      printf '#!/bin/sh\nif [ "$1" = --version ]; then echo "fogu 0.8.12"; exit 0; fi\necho "unknown command $1" >&2\nexit 1\n' > "$tmp/old/fogu"
      chmod +x "$tmp/old/fogu"
      vscode version "$here/project" "{\"fogu.path\": \"$tmp/old/fogu\"}"
      echo "e2e: an old fogu is reported" ;;
    *) echo "e2e: unknown test $t" >&2; exit 1 ;;
  esac
done
