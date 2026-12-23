#!/bin/sh
# The quick tier of the evidence of PR #6 (`any`, objects and maps of 0.8, the collector): about 5 minutes of
# machine time after the build, to validate the PR. The long tier is scripts/pr6-long-evidence.sh.
#
#   1. tests/regress6 with REGRESS_QUICK=1, but for depth_* (the long tier runs those): each program checked;
#      refused ones must be refused with their text; the others run with `fogu run` and FOGU_MEMCHECK=1
#      (4 groups at once)
#   2. tests/m1-m5 and std in two modes (jit -O2, build run -O2), m1, m4, m5 and std at FOGU_CORES=1 (what m4's
#      tasks print is in the order of one core), m2 and m3 at 4; tests/any in one mode (jit -O2) at FOGU_CORES=4
#   3. scripts/diff089.sh over rev6c, rev6e, rev6f and rev6g (0 DIFF, 0 FAIL)
#   4. the tests of the classes of round 6: each passes with FOGU, and fails with OLD (51b1cee)
#   5. one check of the collector for each of M1-M4: gc_big_text (rss at 4 cores), gc_after_peak (rsscmp
#      at 4 cores), gc_freq_x (timecmp at 4 cores), and libgmalloc on small programs
#
# usage: scripts/pr6-quick-evidence.sh LOGDIR     FOGU=new compiler (default bin/fogu), OLD=compiler of 51b1cee
# Each part has a time budget (they add up to 300 s) and is killed, with its tasks, when it is over: a part
# over its budget fails. Writes LOGDIR/quick.log and LOGDIR/<part>.txt, and ends with one line:
# `pr6-quick: PASS in N s` or `pr6-quick: FAIL <parts> in N s`.
here=$(cd "$(dirname "$0")/.." && pwd)
case $1 in --part) only=$2; shift 2 ;; *) only="" ;; esac
out=${1:?usage: pr6-quick-evidence.sh LOGDIR}
mkdir -p "$out"; out=$(cd "$out" && pwd)
fogu=${FOGU:-$here/bin/fogu}; case $fogu in /*) ;; *) fogu=$PWD/$fogu ;; esac
old=${OLD:-}
wt=$(cd "$here/.." && pwd)
log=$out/quick.log
failed=""
now() { perl -MTime::HiRes=time -e 'printf "%.1f", time'; }
# budget SECONDS cmd...: runs cmd in its own process group, and kills the whole group when the time is over
budget() {
  perl -e '$t = shift; $pid = fork; if (!$pid) { setpgrp(0, 0); exec @ARGV; exit 127 }
    $SIG{ALRM} = sub { kill -9, $pid; waitpid $pid, 0; exit 124 }; alarm $t; waitpid $pid, 0; exit($? >> 8)' "$@"
}
part() { # name seconds: runs the part (this script with --part name) within its budget
  name=$1; secs=$2
  s=$(now)
  budget "$secs" sh "$here/scripts/pr6-quick-evidence.sh" --part "$name" "$out" >"$out/$name.txt" 2>&1; r=$?
  e=$(perl -e 'printf "%.1f", $ARGV[1] - $ARGV[0]' "$s" "$(now)")
  [ $r = 124 ] && echo "$name: over its budget of $secs s" >>"$out/$name.txt"
  echo "$name: exit $r, $e s (budget $secs s), load $(uptime | sed 's/.*averages*: //')" | tee -a "$log"
  [ $r = 0 ] || failed="$failed $name"
}
regress6() {
  cd "$here/tests/regress6" || return 1
  ls *.fg | sed 's/\.fg$//' | grep -v '^depth_' | awk '{ print > ("'"$out"'/r6.group" (NR % 4)) }'
  for g in 0 1 2 3; do
    REGRESS_QUICK=1 FOGU=$fogu REGRESS_RESULTS=$out/r6.res$g sh run.sh $(cat "$out/r6.group$g") >"$out/r6.out$g" 2>&1 &
  done
  wait
  cat "$out"/r6.res? | grep -c '^PASS' | sed 's/^/PASS /'
  cat "$out"/r6.res? | grep '^FAIL' && return 1
  return 0
}

# a copy of a suite's run.sh that runs each program in the two modes, in a folder of links to the suite
prep_suite() { # suite modes (jit, build, or both) [folder]: links to the suite, with a run.sh of those modes
  s=$1; m=$2; d=$out/suites/${3:-$s}
  case $m in
    jit) loop='"jit -O2"'; list='jit:-O2' ;;
    build) loop='"build run -O2"'; list='build:run:-O2' ;;
    *) loop='"jit -O2" "build run -O2"'; list='jit:-O2 build:run:-O2' ;;
  esac
  mkdir -p "$d"
  for f in "$here/tests/$s"/*; do ln -s "$f" "$d/$(basename "$f")"; done
  rm "$d/run.sh"
  LOOP=$loop LIST=$list perl -pe 's/for mode in [^;]*; do/for mode in $ENV{LOOP}; do/; s/modes="(?!check)[^"]*"/modes="$ENV{LIST}"/' \
    "$here/tests/$s/run.sh" >"$d/run.sh"
}
run_suite() { # folder cores
  s=$1; n=$2; d=$out/suites/$s
  FOGU_CORES=$n FOGU=$fogu sh "$d/run.sh" >"$d/log" 2>&1; r=$?
  echo "$s FOGU_CORES=$n: exit $r, $(grep -c '^done' "$d/log") done, $(grep -c '^FAIL' "$d/log") FAIL lines"
  grep '^FAIL' "$d/log" | head -5
  return $r
}
suites() {
  rm -rf "$out/suites"
  for s in m1 m2 m3 m4 m5; do prep_suite $s both; done
  prep_suite std jit std-jit; prep_suite std build std-build
  prep_suite any jit
  {
    for s in m1 m4 m5 std-jit std-build; do run_suite $s 1 & done
    for s in m2 m3 any; do run_suite $s 4 & done
    wait
  } >"$out/suites.detail"
  cat "$out/suites.detail"
  ! grep -q 'exit [1-9]' "$out/suites.detail"
}

diff089() {
  FOGU=$fogu sh "$here/scripts/diff089.sh" "$wt/rev6c-tests" "$wt/rev6e-tests" "$wt/rev6f-tests" "$wt/rev6g-tests" | tail -1
}

# the tests of the classes of round 6
CLASS_TESTS="share_select_send_part share_select_send_any_field share_send_written_elem share_send_written_field
share_spawn_written_field share_spawn_written_part_loop share_part_message_struct share_send_call_result_ok
lost_alias_of_copy lost_callee_changes_copy lost_coalesce lost_early_return lost_from_any lost_getter_of_getter
lost_getter_pair lost_getter_via_local lost_loop_dedupe lost_loop_last_change lost_optional_struct
lost_param_any_arg lost_param_field lost_param_fn_value lost_param_grid_part lost_param_struct
lost_temporary_getter lost_to_any lost_written_let nil_narrow_field_compare moved_says_what_to_write
moved_sent_says_what_to_write readonly_closure_message readonly_closure_return_message
readonly_struct_loop_message share_param_any_message"
judge_one() { # compiler test: 0 if the test passes with that compiler (only its check and `fogu run`)
  b=$1; t=$2; dir=$here/tests/regress6
  e=$(head -1 "$dir/$t.expect")
  case $e in
    refuse*) "$b" check "$dir/$t.fg" >"$out/c.out" 2>&1 && return 1; grep -qF -- "${e#refuse }" "$out/c.out" ;;
    out*) "$b" run "$dir/$t.fg" >"$out/c.out" 2>/dev/null && cmp -s "$out/c.out" "$dir/$t.out" ;;
  esac
}
classes() {
  r=0
  for t in $CLASS_TESTS; do
    judge_one "$fogu" "$t" && new=pass || { new=FAIL; r=1; }
    if [ -n "$old" ]; then judge_one "$old" "$t" && { o=PASS; r=1; } || o=fails; else o=-; fi
    echo "$t new=$new 51b1cee=$o"
  done
  return $r
}

collector() {
  cd "$here/tests/regress6" || return 1
  b=$out/gc; mkdir -p "$b"; r=0
  for p in gc_big_text gc_after_peak gc_freq_x gc_xcore; do "$fogu" build -O2 "$p.fg" -o "$b/$p" >/dev/null || return 1; done
  kb() { sed -n 's/^ *\([0-9]*\)  *maximum resident set size.*/\1/p' "$1" | awk '{ print int($1 / 1024) }'; }
  cpu() { awk '$1 == "user" { u = $2 } $1 == "sys" { s = $2 } END { printf "%.2f", u + s }' "$1"; }
  # M1: gc_big_text, the bound of its expect (3 x max(RSS with 300, 20 MB), at most 100 MB)
  FOGU_CORES=4 /usr/bin/time -l "$b/gc_big_text" 300 >/dev/null 2>"$b/e1"; a=$(kb "$b/e1")
  FOGU_CORES=4 /usr/bin/time -l "$b/gc_big_text" 3000 >/dev/null 2>"$b/e2"; c=$(kb "$b/e2")
  base=$a; [ "$base" -lt 20480 ] && base=20480
  echo "M1 gc_big_text FOGU_CORES=4: 300 -> $a KB, 3000 -> $c KB (bound $((base * 3)) KB, cap 102400 KB)"
  [ "$c" -le $((base * 3)) ] && [ "$c" -le 102400 ] || r=1
  # M4: gc_after_peak, rsscmp 1.05 8 400,3000 400,0
  FOGU_CORES=4 /usr/bin/time -l "$b/gc_after_peak" 400 3000 >/dev/null 2>"$b/e3"; a=$(kb "$b/e3")
  FOGU_CORES=4 /usr/bin/time -l "$b/gc_after_peak" 400 0 >/dev/null 2>"$b/e4"; c=$(kb "$b/e4")
  lim=$(echo "$c * 1.05 + 8192" | bc | cut -d. -f1)
  echo "M4 gc_after_peak FOGU_CORES=4: 400,3000 -> $a KB, 400,0 -> $c KB (bound $lim KB)"
  [ "$a" -le "$lim" ] || r=1
  # M2: gc_freq_x, CPU with 200000 live rows at most 4 x that with 2000, at 4 cores
  FOGU_CORES=4 /usr/bin/time -p "$b/gc_freq_x" 200000 >/dev/null 2>"$b/e5"; a=$(cpu "$b/e5")
  FOGU_CORES=4 /usr/bin/time -p "$b/gc_freq_x" 2000 >/dev/null 2>"$b/e6"; c=$(cpu "$b/e6")
  [ "$(echo "$c < 0.5" | bc)" = 1 ] && c2=0.5 || c2=$c
  echo "M2 gc_freq_x FOGU_CORES=4: 200000 -> $a s, 2000 -> $c s (bound 4 x max(that, 0.5 s))"
  [ "$(echo "$a <= $c2 * 4" | bc)" = 1 ] || r=1
  # M3: libgmalloc on small programs (DYLD_INSERT_LIBRARIES set in the child, as regress6's limit.pl does)
  if [ -f /usr/lib/libgmalloc.dylib ]; then
    for p in "gc_xcore 1000" "gc_big_text 30"; do
      set -- $p; s=$(now)
      FOGU_MEMCHECK=1 GM=/usr/lib/libgmalloc.dylib perl -e '$pid = fork; if (!$pid) { $ENV{DYLD_INSERT_LIBRARIES} = $ENV{GM}; exec @ARGV } waitpid $pid, 0; exit($? >> 8)' "$b/$1" "$2" >"$b/o7" 2>"$b/e7"; g=$?
      echo "M3 $1 $2 under libgmalloc: exit $g, $(perl -e 'printf "%.1f", $ARGV[1] - $ARGV[0]' "$s" "$(now)") s, $(grep -c GuardMalloc "$b/e7") GuardMalloc lines, $(grep 'strings live' "$b/e7")"
      [ $g = 0 ] && grep -q "GuardMalloc" "$b/e7" && grep -qx "fogu: 0 strings live" "$b/e7" || r=1
    done
  fi
  return $r
}

if [ -n "$only" ]; then $only; exit $?; fi
: >"$log"
echo "pr6-quick: $(cd "$here" && git rev-parse --short HEAD), fogu $(shasum "$fogu" | cut -c1-12), $(date '+%F %T')" | tee -a "$log"
start=$(now)
# the budgets add up to 300 s: the quick tier never takes more than 5 minutes
part regress6 45
part suites 185
part diff089 45
part classes 10
part collector 15
total=$(perl -e 'printf "%.1f", $ARGV[1] - $ARGV[0]' "$start" "$(now)")
if [ -z "$failed" ]; then echo "pr6-quick: PASS in $total s" | tee -a "$log"; else echo "pr6-quick: FAIL$failed in $total s" | tee -a "$log"; exit 1; fi
