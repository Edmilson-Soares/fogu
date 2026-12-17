#!/usr/bin/env bash
# Makes the PNG, ICO and ICNS files of assets/branding/fogu from their SVGs
# (see scripts/branding.mjs). Needs Node 22.2 or later; installs the rasteriser,
# @resvg/resvg-js, in a temporary folder, never globally.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
version="2.6.2"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
npm install --silent --no-save --no-package-lock --prefix "$tmp" "@resvg/resvg-js@$version" >/dev/null
cp "$here/branding.mjs" "$tmp/branding.mjs"
# Run from the temporary folder, so the import finds the package; the paths come from FOGU_ROOT.
FOGU_ROOT="$(cd "$here/.." && pwd)" node "$tmp/branding.mjs"
