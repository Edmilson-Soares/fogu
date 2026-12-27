#!/bin/sh
# Runs the programs of tests/m4 again and again with 1 to 16 cores: each time the output has to be the one
# written down, and no value may stay alive. What is written is a record: commit, machine, and for each program how many passed.
# A run over the limit is a TIMEOUT, not a failure of the program and not a pass.
#   usage: scripts/repeat.sh [--times N] [--limit SECONDS] [program...]
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
fogu=${FOGU:-$here/target/release/fogu}
times=5; limit=60
while :; do case $1 in --times) times=$2; shift 2 ;; --limit) limit=$2; shift 2 ;; *) break ;; esac; done
# with several cores the order of what tasks print is not fixed: these are the programs whose output does not depend on it
[ $# -gt 0 ] || set -- cores deep_cores results results_cores shared
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
echo "commit $(git -C "$here" rev-parse --short HEAD 2>/dev/null || echo unknown), $("$fogu" --version), $(uname -sm), $(getconf _NPROCESSORS_ONLN) threads, load $(uptime | sed 's/.*averages*: *//')"
bad=0
for name in "$@"; do
  src=$here/tests/m4/$name.fg
  "$fogu" build -O2 "$src" -o "$tmp/$name" >"$tmp/log" 2>&1 || { echo "FAIL $name: does not build"; head -5 "$tmp/log"; bad=1; continue; }
  ok=0; failed=0; late=0; cores=1
  while [ $cores -le 16 ]; do
    i=0
    while [ $i -lt "$times" ]; do
      i=$((i+1)); got=0
      FOGU_CORES=$cores FOGU_MEMCHECK=1 perl -e 'alarm shift; exec @ARGV' "$limit" "$tmp/$name" >"$tmp/out" 2>"$tmp/err" </dev/null || got=$?
      if [ $got = 142 ]; then late=$((late+1)); echo "TIMEOUT $name: $cores cores, run $i"
      elif [ $got = 0 ] && cmp -s "$tmp/out" "$here/tests/m4/$name.out" && grep -qx "fogu: 0 strings live" "$tmp/err"; then ok=$((ok+1))
      else failed=$((failed+1)); echo "FAIL $name: $cores cores, run $i, exit $got"; diff "$here/tests/m4/$name.out" "$tmp/out" | head -5; tail -2 "$tmp/err"; fi
    done
    cores=$((cores+1))
  done
  echo "$name: $ok of $((16*times)) passed, $failed failed, $late over ${limit}s"
  [ $failed = 0 ] && [ $late = 0 ] || bad=1
done
exit $bad
