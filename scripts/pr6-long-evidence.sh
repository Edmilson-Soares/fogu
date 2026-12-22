#!/bin/sh
# The long tier of the evidence of PR #6: everything that does not fit in the 5 minutes of
# scripts/pr6-quick-evidence.sh. It runs unattended, for hours: run it at the very end, before 0.9.0-beta.3 is
# published, with nothing else heavy on the machine. Each check is listed, with what it must give and about how
# long it takes, in notes/proposals/pr6-long-evidence.md.
#
# usage: scripts/pr6-long-evidence.sh LOGDIR     FOGU=compiler (default bin/fogu), OLD=compiler of 51b1cee
#        (optional: the checks that an old compiler must fail), REVIEW=folder with rev6c-tests... (default ..)
# Writes LOGDIR/long.log (one line per check) and LOGDIR/<check>.txt, and ends with one line:
# `pr6-long: PASS in N min` or `pr6-long: FAIL <checks> in N min`.
here=$(cd "$(dirname "$0")/.." && pwd)
out=${1:?usage: pr6-long-evidence.sh LOGDIR}
mkdir -p "$out"; out=$(cd "$out" && pwd)
fogu=${FOGU:-$here/bin/fogu}; case $fogu in /*) ;; *) fogu=$PWD/$fogu ;; esac
old=${OLD:-}
review=${REVIEW:-$(cd "$here/.." && pwd)}
log=$out/long.log; : >"$log"
failed=""
now() { perl -MTime::HiRes=time -e 'printf "%.1f", time'; }
check() { # name command...: runs one check, logs its time and result
  name=$1; shift
  s=$(now)
  ( "$@" ) >"$out/$name.txt" 2>&1; r=$?
  e=$(perl -e 'printf "%.1f", ($ARGV[1] - $ARGV[0]) / 60' "$s" "$(now)")
  if [ $r = 0 ]; then res=PASS; else res=FAIL; failed="$failed $name"; fi
  echo "$res $name: $e min, load $(uptime | sed 's/.*averages*: //')" | tee -a "$log"
}
# gm cmd...: runs cmd with libgmalloc, set in the child (`perl -e 'exec'` alone drops DYLD_*, as SIP wants)
gm() { GM=/usr/lib/libgmalloc.dylib perl -e '$pid = fork; if (!$pid) { $ENV{DYLD_INSERT_LIBRARIES} = $ENV{GM}; exec @ARGV } waitpid $pid, 0; exit($? >> 8)' "$@"; }
secs() { perl -e 'printf "%.1f", $ARGV[1] - $ARGV[0]' "$1" "$(now)"; }

bazel() { cd "$here" && scripts/bazel.sh test //... --test_timeout=3600; r=$?; .toolchain/bazel/bazelisk shutdown >/dev/null 2>&1; return $r; }
suite() { FOGU=$fogu sh "$here/tests/$1/run.sh"; }
regress6_full() { FOGU=$fogu sh "$here/tests/regress6/run.sh"; }

# 20 runs of gc_big_text, each `rss` at FOGU_CORES=1, 4 and 8
big_text_20() {
  r=0
  for k in $(seq 1 20); do FOGU=$fogu sh "$here/tests/regress6/run.sh" gc_big_text || r=1; done
  return $r
}
# 3 runs of the tests with a bound of time or of memory after a peak
bounds_3() {
  r=0
  for k in 1 2 3; do FOGU=$fogu sh "$here/tests/regress6/run.sh" gc_freq_x gc_small gc_after_peak gc_freq gc_xcore gc_live_rows gc_live_cycles || r=1; done
  return $r
}
# the old compiler must fail the bounds that this PR set (after a peak; the walk of the live rows)
old_fails() {
  [ -n "$old" ] || { echo "OLD not set: skipped"; return 0; }
  r=0
  if FOGU=$old sh "$here/tests/regress6/run.sh" gc_after_peak; then echo "51b1cee passes gc_after_peak"; r=1; fi
  return $r
}
# gc_lost_storm under libgmalloc with FOGU_MEMCHECK=1: 47 s at 1 and at 8 cores (451 s before 9581def)
lost_storm_gm() {
  [ -f "$review/rev6h-tests/gc_lost_storm.fg" ] || { echo "no rev6h-tests/gc_lost_storm.fg"; return 1; }
  cd "$out" && "$fogu" build -O2 "$review/rev6h-tests/gc_lost_storm.fg" -o storm >/dev/null || return 1
  r=0
  for c in 1 8; do
    s=$(now)
    FOGU_CORES=$c FOGU_MEMCHECK=1 gm perl -e 'alarm shift; exec @ARGV' 300 ./storm >o.storm 2>e.storm; g=$?
    t=$(secs "$s")
    echo "gc_lost_storm FOGU_CORES=$c libgmalloc: exit $g, $t s, $(grep -c GuardMalloc e.storm) GuardMalloc lines, $(grep 'strings live' e.storm)"
    [ $g = 0 ] && grep -qx "fogu: 0 strings live" e.storm && [ "$(echo "$t < 120" | bc)" = 1 ] || r=1
  done
  return $r
}
# every regress6 program that has an `out` or `error`, as the -O2 executable under libgmalloc with memcheck
gm_regress6() {
  cd "$here/tests/regress6" || return 1
  r=0
  for f in *.fg; do
    n=${f%.fg}
    grep -q '^\(out\|error\)' "$n.expect" || continue
    grep -qx nogmalloc "$n.expect" && continue
    "$fogu" build -O2 "$f" -o "$out/gm.exe" >/dev/null 2>&1 || { echo "FAIL $n: build"; r=1; continue; }
    FOGU_MEMCHECK=1 gm perl -e 'alarm shift; exec @ARGV' 600 "$out/gm.exe" >"$out/gm.out" 2>"$out/gm.err"; g=$?
    if [ $g -ge 124 ]; then echo "FAIL $n: exit $g under libgmalloc"; r=1
    elif grep -q '^out' "$n.expect" && ! grep -qx "fogu: 0 strings live" "$out/gm.err"; then echo "FAIL $n: memcheck: $(grep -m1 'fogu:' "$out/gm.err")"; r=1
    else echo "PASS $n"; fi
  done
  return $r
}
# hunts for hangs and lost results: 30 runs of gc_freq_x at 8 and at 4 cores, 100 of gc_freq at 8 and at 2
hang_hunt() {
  cd "$out" || return 1
  "$fogu" build -O2 "$here/tests/regress6/gc_freq_x.fg" -o fx >/dev/null || return 1
  "$fogu" build -O2 "$here/tests/regress6/gc_freq.fg" -o fq >/dev/null || return 1
  r=0
  for spec in "fx 8 30" "fx 4 30" "fq 8 100" "fq 2 100"; do
    set -- $spec; bad=0; worst=0
    for k in $(seq 1 "$3"); do
      s=$(now)
      if [ "$1" = fq ]; then a=40000; else a=""; fi
      FOGU_CORES=$2 FOGU_MEMCHECK=1 perl -e 'alarm shift; exec @ARGV' 60 "./$1" $a >h.out 2>h.err; g=$?
      w=$(secs "$s")
      [ $g = 0 ] && grep -qx "fogu: 0 strings live" h.err || { bad=$((bad + 1)); echo "  $1 FOGU_CORES=$2 run $k: exit $g, $w s"; }
      worst=$(echo "if ($w > $worst) $w else $worst" | bc)
    done
    echo "$1 FOGU_CORES=$2: $3 runs, $bad failures, worst ${worst} s"
    [ $bad = 0 ] || r=1
  done
  return $r
}
# the high-water program of the review: 400 MB held through a collection, dropped, then garbage cycles
hw_peak() {
  [ -f "$review/rev6h-tests/hw_peak.fg" ] || { echo "no rev6h-tests/hw_peak.fg: gc_after_peak covers it"; return 0; }
  cd "$out" && "$fogu" build -O2 "$review/rev6h-tests/hw_peak.fg" -o hw >/dev/null || return 1
  r=0
  for c in 1 4 8; do
    FOGU_CORES=$c /usr/bin/time -l ./hw 400 >/dev/null 2>e.hw; g=$?
    mb=$(sed -n 's/^ *\([0-9]*\)  *maximum resident set size.*/\1/p' e.hw | awk '{ print int($1 / 1048576) }')
    echo "hw_peak 400 FOGU_CORES=$c: exit $g, max RSS $mb MB (0.8.9: 415 MB; bound 450 MB)"
    [ $g = 0 ] && [ "$mb" -le 450 ] || r=1
  done
  return $r
}
diff089() { FOGU=$fogu sh "$here/scripts/diff089.sh" "$review/rev6c-tests" "$review/rev6e-tests" "$review/rev6f-tests" "$review/rev6g-tests"; }

start=$(now)
echo "pr6-long: $(cd "$here" && git rev-parse --short HEAD), fogu $(shasum "$fogu" | cut -c1-12), $(date '+%F %T')" | tee -a "$log"
check bazel bazel
for s in m1 m2 m3 m4 m5 any std; do check "suite_$s" suite $s; done
check regress6_full regress6_full
check gm_regress6 gm_regress6
check lost_storm_gm lost_storm_gm
check big_text_20 big_text_20
check bounds_3 bounds_3
check old_fails old_fails
check hang_hunt hang_hunt
check hw_peak hw_peak
check diff089 diff089
total=$(perl -e 'printf "%.0f", ($ARGV[1] - $ARGV[0]) / 60' "$start" "$(now)")
if [ -z "$failed" ]; then echo "pr6-long: PASS in $total min" | tee -a "$log"; else echo "pr6-long: FAIL$failed in $total min" | tee -a "$log"; exit 1; fi
