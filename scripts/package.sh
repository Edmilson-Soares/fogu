#!/bin/sh
# Leaves dist/fogu-<version>-<platform>.tar.gz (.zip on Windows: the compiler, README, LICENSE, THIRD_PARTY_LICENSES
# and examples) and its sha256.
# The packaged compiler runs the examples before it is accepted. usage: scripts/package.sh linux-x86_64
set -eu
platform=${1:?usage: scripts/package.sh <platform>}
here=$(cd "$(dirname "$0")/.." && pwd)
cd "$here"
scripts/install.sh
version=$(bin/fogu --version | cut -d' ' -f2)
name=fogu-$version-$platform
rm -rf "dist/$name" "dist/$name.tar.gz"
mkdir -p "dist/$name"
case $platform in windows-*) exe=.exe ;; *) exe= ;; esac
cp "bin/fogu$exe" README.md "dist/$name/"
cp -R examples "dist/$name/"
[ ! -f LICENSE ] || cp LICENSE "dist/$name/"
# the notices of the code of others in the compiler and in the programs that it makes (CI checks that it is current)
cp THIRD_PARTY_LICENSES "dist/$name/"
scripts/smoke.sh "dist/$name/fogu$exe"
archive=$name.tar.gz
if [ -n "$exe" ]; then
    archive=$name.zip
    rm -f "dist/$archive"
    (cd dist && powershell -NoProfile -Command "Compress-Archive -Path '$name' -DestinationPath '$archive'")
else
    tar -czf "dist/$archive" -C dist "$name"
fi
rm -rf "dist/$name"
cd dist
if command -v sha256sum >/dev/null; then sha256sum "$archive"; else shasum -a 256 "$archive"; fi > "$archive.sha256"
cat "$archive.sha256"
