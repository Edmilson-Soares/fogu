#!/bin/sh
# Stops `fogu test` (the first ancestor of this shell whose command is `... fogu test ...`) for $1 seconds:
# a helper in a process group of its own sends SIGCONT later, so that it outlives the group of the test.
p=$PPID
while [ "${p:-1}" -gt 1 ]; do
  case $(ps -o command= -p "$p") in *"fogu test "*) break ;; esac
  p=$(ps -o ppid= -p "$p" | tr -d ' ')
done
[ "${p:-1}" -gt 1 ] || { echo "no fogu test above"; exit 1; }
perl -e 'setpgrp(0, 0); exit if fork; sleep $ARGV[1]; kill "CONT", $ARGV[0]' "$p" "$1" </dev/null >/dev/null 2>&1
echo "stopping $p: $(ps -o command= -p $p)" >&2; kill -STOP "$p"
