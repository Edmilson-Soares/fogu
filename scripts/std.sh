#!/bin/sh
# Compiles crates/fogu-std for the targets of `fogu build` and leaves prebuilt/std.pack, which goes inside the compiler.
# usage: scripts/std.sh          this machine and the other targets that rustup has
#        scripts/std.sh --host   only this machine, which is quicker
#        scripts/std.sh --all    every target, as in the downloads (rustup adds what is missing)
#        scripts/std.sh --ready  it is already there (CI makes it once for every system)
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
cd "$here"
all="x86_64-unknown-linux-musl aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf arm-unknown-linux-musleabihf
x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu
x86_64-apple-darwin aarch64-apple-darwin x86_64-pc-windows-gnu x86_64-pc-windows-msvc"
if [ "${1:-}" = --ready ]; then
    ls -l prebuilt/std.pack
    exit 0
elif [ "${1:-}" = --all ]; then
    rustup target add $all
    targets=$all
elif [ "${1:-}" = --host ]; then
    targets=$(rustc -vV | sed -n 's/^host: //p')
else
    targets=
    for t in $all; do
        [ -d "$(rustc --print sysroot)/lib/rustlib/$t/lib" ] || continue
        case $t in *-windows-gnu) command -v zig x86_64-w64-mingw32-dlltool >/dev/null || continue ;; esac
        targets="$targets $t"
    done
fi
export MACOSX_DEPLOYMENT_TARGET=11.0
set --
for t in $targets; do
    out=target/fogu-std/$t/std
    flags=
    library=$out/libfogu_std.a
    case $t in
      # the index of the libraries of the system: MinGW has a program for it, and zig too
      *-windows-gnu)
        if ! command -v x86_64-w64-mingw32-dlltool >/dev/null; then
            command -v zig >/dev/null || { echo "std.sh: $t needs zig or MinGW" >&2; exit 1; }
            mkdir -p target/fogu-std
            printf '#!/bin/sh\nexec zig dlltool "$@"\n' > target/fogu-std/dlltool
            chmod +x target/fogu-std/dlltool
            # also for the libraries that this one uses
            export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C dlltool=$here/target/fogu-std/dlltool"
        fi ;;
      *-musl|*-musleabihf) set -- "$@" "$t/libunwind.a=$(rustc --print sysroot)/lib/rustlib/$t/lib/self-contained/libunwind.a" ;;
      *-msvc) flags="-C target-feature=+crt-static" library=$out/fogu_std.lib ;;
    esac
    cargo rustc --locked -q -p fogu-std --lib --profile std --crate-type staticlib --target "$t" --target-dir target/fogu-std -- $flags
    set -- "$@" "$t/libfogu_std.a=$library"
done
mkdir -p prebuilt
cargo run --locked -q --release -p std-pack --target-dir target/fogu-std -- prebuilt/std.pack "$@"
