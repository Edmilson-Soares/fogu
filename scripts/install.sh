#!/bin/sh
# Builds the compiler and leaves it in lang/bin/fogu. usage: scripts/install.sh
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$here/bin"
case "$(uname -s)" in MINGW*|MSYS*) # Bazel is not set up for Windows
    # with the target explicit: without it, llvm-sys looks for static system libraries
    "$here/scripts/std.sh" ${FOGU_STD:-}
    (cd "$here" && cargo build --release --locked --target x86_64-pc-windows-msvc)
    cp -f "$here/target/x86_64-pc-windows-msvc/release/fogu.exe" "$here/bin/fogu.exe"
    exec "$here/bin/fogu.exe" --version ;;
esac
"$here/scripts/bazel.sh" build //:fogu
cp -f "$("$here/scripts/bazel.sh" info bazel-bin 2>/dev/null)/fogu" "$here/bin/fogu.new"
chmod 755 "$here/bin/fogu.new"
mv -f "$here/bin/fogu.new" "$here/bin/fogu"
"$here/bin/fogu" --version
