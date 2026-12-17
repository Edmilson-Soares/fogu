#!/bin/sh
# Implicit declaration by assignment ("compiler": {"implicit_variables": true} in fogu.json).
# The folder is a project with the option on; `quiet/` has it on without the warnings, `off/` has it off and
# `unset/` does not say. Like M3: programs run with JIT and native, with the same output and no leaks; `cerr_*`
# are refused with the text of `.msg`. Besides:
# - `name.warn`: the lines `warning: ...` of stderr, exactly and in order (without it: none);
# - `name.not`: a text that the error must not have;
# - `name.let`: the same program written with `let`, whose Fogu IR must be identical.
dir=$(cd "$(dirname "$0")" && pwd)
fogu=${FOGU:-$dir/../../target/release/fogu}
fail=0
tmp=$(mktemp -d)
warnings() { grep '^warning:' "$1" >"$tmp/warn"; if [ -f "$2" ]; then cmp -s "$tmp/warn" "$2"; else [ ! -s "$tmp/warn" ]; fi; }
for f in "$dir"/*.fg "$dir"/quiet/*.fg "$dir"/off/*.fg "$dir"/unset/*.fg; do
  name=${f#"$dir"/}; name=${name%.fg}
  case $(basename "$name") in
    cerr_*)
      $fogu jit "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
      if [ $got != 1 ] || ! grep -qF -- "$(cat "${f%.fg}.msg")" "$tmp/err" || ! warnings "$tmp/err" "${f%.fg}.warn" \
        || { [ -f "${f%.fg}.not" ] && grep -qF -- "$(cat "${f%.fg}.not")" "$tmp/err"; }; then
        echo "FAIL $name: exit $got"; head -12 "$tmp/err"; fail=1
      fi ;;
    *)
      for mode in "jit -O0" "jit -O2" "build run -O0" "build run -O2" "build run --gvn --sccp -O2" "build run --no-opt -O0"; do
        FOGU_MEMCHECK=1 $fogu $mode "$f" >"$tmp/out" 2>"$tmp/err"; got=$?
        if [ $got != 0 ] || ! cmp -s "$tmp/out" "${f%.fg}.out" || ! grep -qx "fogu: 0 strings live" "$tmp/err" || ! warnings "$tmp/err" "${f%.fg}.warn"; then
          echo "FAIL $name ($mode): exit $got"; diff "${f%.fg}.out" "$tmp/out" | head -10; head -12 "$tmp/err"; fail=1
        fi
      done
      if [ -f "${f%.fg}.let" ]; then
        # the twin has no declaration by assignment: outside the project it is the same program
        mkdir -p "$tmp/twin"; cp "${f%.fg}.let" "$tmp/twin/$(basename "$f")"
        $fogu jit --emit fogu-ir "$f" >"$tmp/ir1" 2>/dev/null && $fogu jit --emit fogu-ir "$tmp/twin/$(basename "$f")" >"$tmp/ir2"
        if [ $? != 0 ] || ! cmp -s "$tmp/ir1" "$tmp/ir2"; then
          echo "FAIL $name: the Fogu IR differs from that of $name.let"; diff "$tmp/ir1" "$tmp/ir2" | head -10; fail=1
        fi
      fi ;;
  esac
  echo "done $name"
done
rm -rf "$tmp"
exit $fail
