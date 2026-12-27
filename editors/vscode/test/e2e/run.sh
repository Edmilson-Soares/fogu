#!/usr/bin/env bash
# The tests that need VS Code itself. Not part of `npm test`, which needs no VS Code.
# Run after `npm run build`, with:
#   CODE  a VS Code executable (default: the macOS app)
#   FOGU  the fogu executable to use (default: `fogu` from the PATH); it is given to the
#         extension through the setting fogu.path
#   VSIX  for `installed`: the packaged extension to install and try
#   AUDIT=1  the feature tests print what works and what does not, and do not fail
#   FOGU_E2E_REPORT  a file where the feature tests write that table
#   QUIT, LIMIT  seconds that VS Code has to quit after a test (20), and for a test (900), before it is stopped
# `run.sh` runs all of them, each even if one before failed; `run.sh json`, `run.sh features`, `run.sh version`
# or `run.sh warning` one. `run.sh installed` is apart: it needs VSIX, and no `npm run build`.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
ext="$(cd "$here/../.." && pwd)"
code="${CODE:-/Applications/Visual Studio Code.app/Contents/MacOS/Code}"
fogu="${FOGU:-$(command -v fogu || true)}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# what every VS Code of the tests is told: no updates, no telemetry, no welcome page
base='"update.mode": "none", "telemetry.telemetryLevel": "off", "workbench.startupEditor": "none", "extensions.autoUpdate": false'

# one VS Code, with its own settings and extensions, for each test. It is started in the background; the test
# writes its result to a file, and VS Code is stopped, by its pid, if it has not quit QUIT seconds after that, or
# LIMIT seconds after it started.
quit="${QUIT:-20}"
limit="${LIMIT:-900}"
vscode() { # name workspace [settings, without the braces]
  mkdir -p "$tmp/$1/user/User"
  printf '{%s%s}' "$base" "${3:+, $3}" > "$tmp/$1/user/User/settings.json"
  cp -R "$2" "$tmp/$1/workspace"
  local log="$tmp/$1/log" result="$tmp/$1/result"
  # the tests need the folder of an extension: for a packaged one it is an empty one, so that only what was
  # installed is there
  local from="$ext" only=(--disable-extensions)
  [ -z "${installed:-}" ] || { from="$installed"; only=(); }
  # shellcheck disable=SC2086
  FOGU_E2E=1 FOGU_E2E_RESULT="$result" "$code" ${FOGU_E2E_ARGS:-} ${only[@]+"${only[@]}"} --skip-welcome --skip-release-notes --disable-workspace-trust \
    --user-data-dir "$tmp/$1/user" --extensions-dir "$tmp/$1/extensions" \
    --extensionDevelopmentPath="$from" --extensionTestsPath="$here/$1.cjs" "$tmp/$1/workspace" > "$log" 2>&1 &
  local pid=$! since=0 waited=0
  while kill -0 "$pid" 2>/dev/null; do
    if [ -f "$result" ] && [ $((since += 1)) -gt "$quit" ]; then
      echo "e2e: $1: VS Code ($pid) did not quit ${quit}s after the test: stopping it"
      break
    fi
    if [ $((waited += 1)) -gt "$limit" ]; then
      echo "e2e: $1: no result after ${limit}s: stopping VS Code ($pid)"
      break
    fi
    sleep 1
  done
  if kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    for _ in 1 2 3 4 5; do kill -0 "$pid" 2>/dev/null || break; sleep 1; done
    kill -9 "$pid" 2>/dev/null || true
  fi
  wait "$pid" 2>/dev/null || true
  # what the test printed, without what VS Code itself says
  grep -v -e '^\[' -e '\[main ' -e 'API proposal' -e 'DeprecationWarning' -e 'AgentHost' -e 'product.json' \
    -e 'package.json (LOSES)' -e 'EXTRA proposals' -e 'profile extensions' -e '^(Use `' -e '^$' "$log" || true
  if [ "$(cat "$result" 2>/dev/null)" != ok ]; then
    echo "e2e: $1 FAILED ($(cat "$result" 2>/dev/null || echo 'no result'))"
    return 1
  fi
}

failed=""
for t in ${1:-json features version warning}; do
  case "$t" in
    json)
      vscode json "$here/workspace" && echo "e2e: fogu.json and fogu.lock have JSON support" || failed="$failed json" ;;
    features)
      [ -n "$fogu" ] || { echo "e2e: set FOGU to a fogu 0.9 executable" >&2; exit 1; }
      vscode features "$here/project" "\"fogu.path\": \"$fogu\"" \
        && echo "e2e: types, completion, hover, signatures, definitions, errors, lenses, packages and the standard modules" || failed="$failed features" ;;
    version)
      # a fogu that is not 0.9: it is reported, with its path, and not used
      mkdir -p "$tmp/old"
      printf '#!/bin/sh\nif [ "$1" = --version ]; then echo "0.8.12"; exit 0; fi\necho "unknown command $1" >&2\nexit 1\n' > "$tmp/old/fogu"
      chmod +x "$tmp/old/fogu"
      vscode version "$here/project" "\"fogu.path\": \"$tmp/old/fogu\"" && echo "e2e: an old fogu is reported" || failed="$failed version" ;;
    warning)
      # a fogu 0.9 whose checks also print a warning
      [ -n "$fogu" ] || { echo "e2e: set FOGU to a fogu 0.9 executable" >&2; exit 1; }
      mkdir -p "$tmp/warns"
      printf '#!/bin/sh\nif [ "$1" = check ]; then "%s" "$@"; s=$?; echo '"'"'{"file":"app.fg","line":1,"column":1,"endLine":1,"endColumn":3,"message":"a warning from the fake fogu","severity":"warning"}'"'"'; exit $s; fi\nexec "%s" "$@"\n' "$fogu" "$fogu" > "$tmp/warns/fogu"
      chmod +x "$tmp/warns/fogu"
      vscode warning "$here/project" "\"fogu.path\": \"$tmp/warns/fogu\"" \
        && echo "e2e: a warning is shown as a warning, and a package is still found" || failed="$failed warning" ;;
    installed)
      { [ -n "$fogu" ] && [ -f "${VSIX:-}" ]; } || { echo "e2e: set FOGU to a fogu 0.9 executable, and VSIX to the .vsix" >&2; exit 1; }
      mkdir -p "$tmp/empty"
      echo '{"name": "empty", "publisher": "e2e", "version": "0.0.1", "engines": {"vscode": "*"}}' > "$tmp/empty/package.json"
      # the command `code`, which installs without a window
      # shellcheck disable=SC2086
      "${CODE_CLI:-/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code}" ${FOGU_E2E_ARGS:-} \
        --user-data-dir "$tmp/installed/user" --extensions-dir "$tmp/installed/extensions" --install-extension "$VSIX"
      installed="$tmp/empty" FOGU_E2E_VERSION="$(node -p "require('$ext/package.json').version")" \
        FOGU_E2E_EXTENSIONS="$tmp/installed/extensions" vscode installed "$here/project" "\"fogu.path\": \"$fogu\"" \
        && echo "e2e: the packaged extension installs and finds errors" || failed="$failed installed" ;;
    *) echo "e2e: unknown test $t" >&2; exit 1 ;;
  esac
done
[ -z "$failed" ] || { echo "e2e: failed:$failed" >&2; exit 1; }
