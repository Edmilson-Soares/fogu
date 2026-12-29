#!/bin/sh
# Programs compiled on one system to run on another (`fogu build --target`):
#   scripts/cross.sh build <target> <folder>     compiles the tests of the standard modules, with $FOGU
#   scripts/cross.sh native <target> <folder>    compiles examples/native, whose Rust is a library of its own beside
#                                                the runtime (rustup needs the target)
#   scripts/cross.sh run-native <folder>         runs those of `native`
#   scripts/cross.sh run <folder>                on the other system: runs them and compares
# FOGU_RUNNER is a program that runs them, such as qemu-arm.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
names="math bytes io json net http tls https signal time toml regex events crypto password jwt log csv sync"
case "${1:-}" in
  build)
    mkdir -p "$3"
    for name in $names; do
      for level in O0 O2; do "${FOGU:-$root/bin/fogu}" build "$root/tests/std/$name.fg" --target "$2" -$level -o "$3/$name-$level"; done
    done ;;
  native)
    mkdir -p "$3"
    folder=$(cd "$3" && pwd)
    fogu=${FOGU:-$root/bin/fogu}
    case $fogu in /*|?:*) ;; *) fogu=$PWD/$fogu ;; esac
    cd "$root/examples/native"
    for level in O0 O2; do "$fogu" build src/main.fg --target "$2" -$level -o "$folder/native-$2-$level"; done ;;
  run-native)
    fail=0
    found=
    for program in "$2"/native-*; do
      [ -f "$program" ] || continue
      found=1
      chmod +x "$program"
      # what the program says even if it ends badly: that is a failure too
      if got=$(${FOGU_RUNNER:-} "$program" </dev/null) && [ "$(printf %s "$got" | tr -d '\r')" = "5 707 fogu" ]; then
        echo "ok ${program##*/}"
      else
        echo "FAIL ${program##*/}: $got"; fail=1
      fi
    done
    [ -n "$found" ] || { echo "FAIL: $2 has no program of examples/native"; fail=1; }
    exit $fail ;;
  run)
    fail=0
    out=$(mktemp)
    for name in $names; do
      for level in O0 O2; do
        program=$2/$name-$level
        [ -f "$program.exe" ] && program=$program.exe
        chmod +x "$program"
        if ${FOGU_RUNNER:-} "$program" </dev/null >"$out" && cmp -s "$out" "$root/tests/std/$name.out"; then
          echo "ok $name-$level"
        else
          echo "FAIL $name-$level"; diff "$root/tests/std/$name.out" "$out" | head -10 || true; fail=1
        fi
      done
    done
    rm -f "$out"
    exit $fail ;;
  *) sed -n 2,8p "$0"; exit 2 ;;
esac
