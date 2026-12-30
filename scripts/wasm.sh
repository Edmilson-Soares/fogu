#!/bin/sh
# Programs for WebAssembly: compiles those of the tests with `--target wasm32-wasi`, runs them with node and compares.
# A program that needs what WebAssembly does not have must be refused with the reason, and is listed; one that is
# neither refused nor the same is a failure. usage: scripts/wasm.sh [-O0 | -O2] [folder of tests | file.fg]...
set -u
root=$(cd "$(dirname "$0")/.." && pwd)
fogu=${FOGU:-$root/target/release/fogu}
levels="-O2 -O0"
case ${1:-} in -O*) levels=$1; shift ;; esac
[ $# -gt 0 ] || set -- m1 m2 m3 m4 m5 any std
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
fail=0; same=0; refused=0; ended=0; all=0
# every line of the message `$1` is in the errors `$2`
says() {
  while IFS= read -r line || [ -n "$line" ]; do
    grep -qF -- "$line" "$2" || return 1
  done < "$1"
}
# both say the same error of the program, or that no library has its function: there the linkers have other words
wrong() {
  if grep -q '^error: ' "$2"; then cmp -s "$1" "$2"; else grep -q 'no library has a function' "$1" && grep -q 'no library has a function' "$2"; fi
}
# These have tasks only at the end, which compute and send to a channel with room for all: they are the same program
# if they are called instead, and then the rest is tried too.
alone="crypto csv embedded functions jwt log password regex toml"
without_tasks() {
  rm -rf "$tmp/calls"; mkdir "$tmp/calls"
  sed 's/\([{ ]\)fg \([a-z]\)/\1\2/' "$1" > "$tmp/calls/$(basename "$1")"
  cp "${1%.fg}.out" "$tmp/calls/"
  [ ! -d "${1%.fg}" ] || cp -R "${1%.fg}" "$tmp/calls/"
  one "$tmp/calls/$(basename "$1")" "$2, its tasks as calls"
}
one() { # file, name
  f=$1; name=$2; base=${f%.fg}; test=$(basename "$name")
  case $test in cerr_*) return ;; esac # refused for every system, before it matters which
  all=$((all + 1)); stack=0
  [ -f "$base.msg" ] && grep -q 'stack overflow' "$base.msg" && stack=1
  for level in $levels; do
    rm -rf "$tmp/root"; mkdir -p "$tmp/root/tmp"
    if ! "$fogu" build "$f" --target wasm32-wasi $level -o "$tmp/app.wasm" >"$tmp/out" 2>"$tmp/err"; then
      if grep -q '^error: .*WebAssembly' "$tmp/err" && grep -q -- '--> ' "$tmp/err"; then
        echo "refused $name: $(sed -n 's/^error: //p' "$tmp/err" | head -1)"
        refused=$((refused + 1))
        case " $alone " in *" $test "*) without_tasks "$f" "$name" ;; esac
      elif ! "$fogu" build "$f" $level -o "$tmp/app" >/dev/null 2>"$tmp/own" && wrong "$tmp/own" "$tmp/err"; then
        same=$((same + 1)) # wrong for every system
      else
        echo "FAIL $name ($level) does not compile:"; head -20 "$tmp/err"; fail=1
      fi
      return
    fi
    FOGU_MEMCHECK=1 node "$root/scripts/wasm-run.mjs" --root "$tmp/root" "$tmp/app.wasm" </dev/null >"$tmp/out" 2>"$tmp/err"; got=$?
    if [ $stack = 1 ]; then
      # the system that runs it sees the end of the stack, and says it with its own words
      [ $got = 134 ] && grep -q 'call stack\|out of bounds' "$tmp/err" && continue
      echo "FAIL $name ($level): exit $got"; head -5 "$tmp/err"; fail=1; return
    fi
    case $test in err_*) want=1 ;; *) want=0 ;; esac
    ok=1
    [ $got = $want ] || ok=0
    [ ! -f "$base.out" ] || cmp -s "$tmp/out" "$base.out" || ok=0
    [ $want = 0 ] || [ ! -f "$base.msg" ] || says "$base.msg" "$tmp/err" || ok=0
    [ $want = 1 ] || grep -qx 'fogu: 0 strings live' "$tmp/err" || ok=0
    if [ $ok = 0 ]; then
      echo "FAIL $name ($level): exit $got"
      [ ! -f "$base.out" ] || diff "$base.out" "$tmp/out" | head -10
      head -5 "$tmp/err"; fail=1; return
    fi
  done
  if [ $stack = 1 ]; then echo "ended $name: $(tail -1 "$tmp/err")"; ended=$((ended + 1)); else same=$((same + 1)); fi
}
for what in "$@"; do
  case $what in
    *.fg) one "$what" "$(basename "$what" .fg)" ;;
    m5) for d in "$root"/tests/m5/*/; do d=${d%/}; one "$d/main.fg" "m5/$(basename "$d")"; done ;;
    *) for f in "$root/tests/$what"/*.fg; do one "$f" "$what/$(basename "$f" .fg)"; done ;;
  esac
done
echo "wasm: $all programs, $same the same, $refused refused, $ended ended by the system, failures=$fail"
exit $fail
