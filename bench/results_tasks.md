# Cost of many tasks that wait

CPU time (user + system) in ms, median of 3 runs, on one core, by `bench/tasks.py -l 20`. macOS x86_64, 27 December 2026.

- **before**: 0.9.0-beta.1.
- **channels**: only the queue of each channel changed. Those who wait are in a doubly linked list, and adding or removing one no longer goes through all the others.
- **now**: also the timers, in a binary heap in which each one knows its place, and file, name and process calls made by other threads.

| case | tasks | before | channels | now |
|---|---|---|---|---|
| one channel, closed | 1000 | 30 | 14 | 14 |
| one channel, closed | 10000 | 13046 | 106 | 106 |
| one channel, closed | 100000 | over 20 s | 1067 | 1056 |
| many senders | 1000 | 22 | 14 | 14 |
| many senders | 10000 | 6663 | 100 | 100 |
| many senders | 100000 | over 20 s | 1042 | 1092 |
| timeouts, only added | 1000 | 16 | 15 | 14 |
| timeouts, only added | 10000 | 331 | 360 | 100 |
| timeouts, only added | 100000 | over 20 s | over 20 s | 1420 |
| timeouts, cancelled together | 1000 | 22 | 19 | 17 |
| timeouts, cancelled together | 10000 | 1476 | 706 | 124 |
| timeouts, cancelled together | 100000 | over 20 s | over 20 s | 1119 |
| timeouts, cancelled one by one | 1000 | 21 | 16 | 15 |
| timeouts, cancelled one by one | 10000 | 1180 | 456 | 108 |
| timeouts, cancelled one by one | 100000 | over 20 s | over 20 s | 1113 |
| timeouts that end | 1000 | 84 | 95 | 80 |
| timeouts that end | 10000 | 763 | 743 | 233 |
| timeouts that end | 100000 | 9612 | 9471 | 1445 |

From 10,000 to 100,000 tasks the time now grows about as much as the number of tasks: between 6 and 14 times. Before, only that of the last case did.

"over 20 s" is the limit of the script: the run was stopped, and its real time is not known. Part of the time of these runs was shared with a build on the same machine, which changes CPU time little, but may explain differences of a few percent.
