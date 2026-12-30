#!/bin/sh
# Compiles crates/fogu-std for the targets of `fogu build` and leaves prebuilt/std.pack, which goes inside the compiler.
# usage: scripts/std.sh          this machine and the other targets that rustup has
#        scripts/std.sh --host   only this machine, which is quicker
#        scripts/std.sh --all    every target, as in the downloads (rustup adds what is missing)
#        scripts/std.sh --ready  it is already there (CI makes it once for every system)
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
cd "$here"
host=$(rustc -vV | sed -n 's/^host: //p')
all="x86_64-unknown-linux-musl aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf arm-unknown-linux-musleabihf
x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu
x86_64-apple-darwin aarch64-apple-darwin x86_64-pc-windows-gnu x86_64-pc-windows-msvc wasm32-wasip1"
# `ring`, the cryptography of TLS, has C and assembly. Can the C compiler of this machine make them? For the
# other targets it is zig.
compiles_c() {
    case $1 in
      "$host") ;;
      *-apple-darwin) [ "$(uname -s)" = Darwin ] ;;
      wasm32-*) ;; # there is no network, and no `ring`
      *) false ;;
    esac
}
# A program in target/fogu-std/<name> that calls zig; what comes after the name goes before its arguments.
tool() {
    name=$1
    shift
    mkdir -p target/fogu-std
    cat > "target/fogu-std/$name" <<END
#!/bin/sh
# the target and the folders of the system have other names for zig, and the debug information of C only takes space
skip=
for a do
    shift
    [ -z "\$skip" ] || { skip=; continue; }
    case \$a in --target=*|-g*) ;; -isysroot) skip=1 ;; *) set -- "\$@" "\$a" ;; esac
done
exec zig $* "\$@"
END
    chmod +x "target/fogu-std/$name"
}
use_zig() {
    command -v zig >/dev/null || { echo "std.sh: $1 needs zig (https://ziglang.org/download)" >&2; exit 1; }
    archiver=ar
    case $1 in # as in src/driver/target.rs
      x86_64-unknown-linux-musl) c="x86_64-linux-musl" ;;
      aarch64-unknown-linux-musl) c="aarch64-linux-musl" ;;
      armv7-*) c="arm-linux-musleabihf -mcpu=generic+v7a+vfp3d16-neon" ;;
      arm-*) c="arm-linux-musleabihf -mcpu=arm1176jzf_s" ;;
      x86_64-unknown-linux-gnu) c="x86_64-linux-gnu.2.28" ;;
      aarch64-unknown-linux-gnu) c="aarch64-linux-gnu.2.28" ;;
      x86_64-apple-darwin) c="x86_64-macos.11.0" ;;
      aarch64-apple-darwin) c="aarch64-macos.11.0" ;;
      *-windows-gnu) c="x86_64-windows-gnu" ;;
      # zig has no headers of Microsoft: those of MinGW do, as `ring` only takes names from them, and not functions
      # (the folder is made absolute: zig from pip says it relative to the folder where it runs, and cc runs elsewhere)
      *-msvc) c="x86_64-windows-msvc -U_MSC_VER -D__GNUC__=4 -isystem $(cd "$(zig env | sed -n 's/.*lib_dir[^"]*"\([^"]*\)".*/\1/p')" && pwd)/libc/include/any-windows-any" archiver=lib ;;
    esac
    tool "cc-$1" cc -target $c
    tool "ar-$1" $archiver
    v=$(echo "$1" | tr - _)
    # only so that nobody looks for the one of Xcode
    case $1 in *-apple-darwin) export SDKROOT="$here" ;; esac
    export "CC_$v=$here/target/fogu-std/cc-$1" "AR_$v=$here/target/fogu-std/ar-$1"
}
# `fogu build` has to give the linker every library of Windows that the runtime asks for, as rustc says them in $2
# (`-lws2_32` or `ws2_32.lib`). Some linkers add a few by themselves, so a missing one only fails with the others.
check_libraries() {
    given=$(sed -n 's/^const WINDOWS_LIBRARIES.*= &\[\(.*\)\];$/\1/p' src/driver/toolchain.rs | tr -d '",')
    needed=$(sed -n 's/.*native-static-libs: *//p' "$2")
    [ -n "$given" ] && [ -n "$needed" ] || { echo "std.sh: $1: the libraries of Windows are not known" >&2; return 1; }
    for l in $needed; do
        l=${l#-l}
        l=${l%.lib}
        case $l in
          # the C library of Microsoft (the second one has `printf` for old objects, which the runtime does not call)
          /defaultlib:libcmt|legacy_stdio_definitions) continue ;;
          # the library of Rust has these imports inside (raw-dylib), and zig has no such file
          synchronization) continue ;;
        esac
        case " $given " in
          *" -l$l "*) ;;
          *) echo "std.sh: the runtime for $1 needs the library $l: add it to WINDOWS_LIBRARIES in src/driver/toolchain.rs" >&2; return 1 ;;
        esac
    done
}
if [ "${1:-}" = --ready ]; then
    ls -l prebuilt/std.pack
    exit 0
elif [ "${1:-}" = --all ]; then
    rustup target add $all
    targets=$all
elif [ "${1:-}" = --host ]; then
    targets=$host
else
    targets=
    for t in $all; do
        [ -d "$(rustc --print sysroot)/lib/rustlib/$t/lib" ] || continue
        compiles_c "$t" || command -v zig >/dev/null || continue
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
      # the index of the libraries of the system, also for the libraries that this one uses
      *-windows-gnu)
        tool dlltool dlltool
        export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C dlltool=$here/target/fogu-std/dlltool" ;;
      *-musl|*-musleabihf) set -- "$@" "$t/libunwind.a=$(rustc --print sysroot)/lib/rustlib/$t/lib/self-contained/libunwind.a" ;;
      *-msvc) flags="-C target-feature=+crt-static" library=$out/fogu_std.lib ;;
      # and its C library, which no system has
      wasm32-*) for f in crt1-command.o libc.a; do set -- "$@" "$t/$f=$(rustc --print sysroot)/lib/rustlib/$t/lib/self-contained/$f"; done ;;
    esac
    compiles_c "$t" || use_zig "$t"
    library() { cargo rustc --locked -q -p fogu-std --lib --profile std --crate-type staticlib --target "$t" --target-dir target/fogu-std "$@"; }
    case $t in *-windows-*)
        library() {
            said=target/fogu-std/$t/native-static-libs
            mkdir -p "target/fogu-std/$t"
            cargo rustc --locked -q -p fogu-std --lib --profile std --crate-type staticlib --target "$t" --target-dir target/fogu-std "$@" --print native-static-libs 2> "$said" || { cat "$said" >&2; return 1; }
            grep -v "native-static-libs:\|link against the following native artifacts" "$said" >&2 || true
            check_libraries "$t" "$said"
        } ;;
    esac
    # there the linker does not take TLS out of the programs that do not use it
    case $t in *-apple-darwin|*-windows-*)
        library --no-default-features -- $flags
        cp "$library" "$out/without_tls.a"
        set -- "$@" "$t/libfogu_std_without_tls.a=$out/without_tls.a" ;;
    esac
    library -- $flags
    set -- "$@" "$t/libfogu_std.a=$library"
done
mkdir -p prebuilt
cargo run --locked -q --release -p std-pack --target-dir target/fogu-std -- prebuilt/std.pack "$@"
