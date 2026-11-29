# Host capacity: how many matches one machine runs

Status: measured, not judged. The spec says to measure and not to promise (D57, D58, spec 13.2). The target machine of
D58 is 4 vCPU and 8 GB. This computer is not that machine, so the 4 vCPU numbers at the end are estimates.

## What was measured, and how

Tool: `scripts/host/measure_capacity.py` (Python 3 standard library). It starts N `turts_server` processes (one match
each, the Holdfast package, real time, 20 ticks each second) and pins them to a set of CPUs with `taskset`. After 100
or 120 seconds it reads the `--stats` file of each server: the compute time of each tick (p50, p99, max), the resident
memory and the entity count. It also reads the CPU time of each process from `/proc/<pid>/stat` and the busy time of the
pinned CPUs from `/proc/stat`. A step passes when the worst tick p99 of all servers is below 50 ms (one tick period at
20 Hz). The p99 covers all ticks since the start of the match (the server keeps the newest 65 536 ticks).

Shapes of match:

| Shape | What runs | Why |
| --- | --- | --- |
| `bots` | Two computer players (`--bot 0` and `--bot 1`; the package copy has `start_when: MatchRunning`) | The cost of the computer player alone |
| `client` | One computer player in slot 1 and one headless native client (`turts_client --headless`, no orders) in slot 0, the client on other CPUs | The shape of a public match: the server also sends snapshots and deltas to a client |
| `synthetic` | `--synthetic-units K`: K units, each with a new move target every 40 ticks, no bot, no client | A heavy match with a chosen number of units (a late match). It is a stress load, not a real game |

Machine: Intel Core i9-14900K (32 CPU threads, 26 online), Ubuntu 24.04, Linux 7.0.0-44. The server processes ran on
CPUs 16 to 19: four efficiency cores (4.4 GHz maximum, no sibling thread). The clients ran on CPUs 28 to 31. Other
agents used this computer at the same time: the load average was between 5 and 37 during the runs (the column "load" below is
the 1-minute value at the end of the step, and it includes the servers of the step itself; the first load average of the first run was 5.06). The column "pinned busy"
is the busy share of CPUs 16 to 19 and includes any other process on them. The runs were done on 2026-11-29, binaries of the
bundle of commit `faf62e76d891` (release builds; the host code of that commit). The raw records are in
`docs/measurements/host-capacity-raw/` (one JSON line for each step).

Commands (the folder `B` is the bundle that `scripts/host/package-host.sh` made):

```bash
M="python3 -B scripts/host/measure_capacity.py --server-bin B/bin/turts_server --pack B/bin/turts-pack --dist B/dist --cpus 16-19 --client-cpus 28-31"
$M --package mods/holdfast --mode bots --n 1,2,4,6,8 --seconds 100
$M --package mods/holdfast --mode client --client turts_client --n 4,8,16 --seconds 120
$M --package mods/holdfast --mode synthetic --synthetic-units 300 --n 4,8,16,24,32 --seconds 100
$M --package mods/holdfast --mode synthetic --synthetic-units 1000 --n 1,2,4,6 --seconds 100
```

## Results (4 CPUs: the efficiency cores 16 to 19)

Computer players only (`bots`, 100 s, about 23 entities each; the computer players are in the first 100 seconds of a match):

| Matches | tick p50 max (ms) | tick p99 worst (ms) | tick max worst (ms) | memory each (MB) | cores each | pinned busy | pass |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1 | 0.52 | 0.81 | 5.19 | 47 | 0.036 | 10 % | yes |
| 2 | 0.47 | 0.76 | 2.84 | 47 | 0.032 | 12 % | yes |
| 4 | 0.52 | 0.81 | 1.76 | 47 | 0.030 | 14 % | yes |
| 6 | 0.46 | 0.76 | 2.11 | 39 to 47 | 0.029 | 10 % | yes |
| 8 | 0.49 | 0.77 | 2.14 | 46 | 0.029 | 8 % | yes |

One computer player and one connected headless client (`client`, 120 s, about 20 entities each):

| Matches | tick p50 max (ms) | tick p99 worst (ms) | tick max worst (ms) | memory each (MB) | cores each | pinned busy | pass |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 4 | 0.53 | 1.81 | 4.98 | 48 | 0.054 | 37 % | yes |
| 8 | 0.54 | 2.08 | 26.67 | 48 | 0.050 | 26 % | yes |
| 16 | 0.53 | 4.08 | 12.08 | 48 | 0.062 | 39 % | yes |

Heavy matches, 300 synthetic units each (308 entities, `synthetic`, 100 s):

| Matches | tick p50 max (ms) | tick p99 worst (ms) | tick max worst (ms) | memory each (MB) | cores each | pinned busy | load | pass |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 4 | 6.8 | 14.1 | 37.9 | 47 | 0.145 | 19 % | 8.6 | yes |
| 8 | 10.0 | 18.5 | 76.6 | 47 | 0.145 | 32 % | 6.6 | yes |
| 16 | 18.8 | 30.6 | 99.4 | 47 | 0.147 | 60 % | 16.7 | yes |
| 24 | 27.9 | 46.0 | 146.4 | 47 | 0.145 | 88 % | 20.8 | yes (4 ms under the limit) |
| 32 | 49.2 | 92.5 | 111.6 | 47 | 0.122 | 98 % | 37.0 | **no** |

Very heavy matches, 1000 synthetic units each (1008 entities, `synthetic`, 100 s):

| Matches | tick p50 max (ms) | tick p99 worst (ms) | memory each (MB) | cores each | pinned busy | pass |
| ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1 | 49.1 | 59.5 | 50 | 0.905 | 38 % | **no** |
| 2 | 49.9 | 57.4 | 49 | 0.906 | 56 % | **no** |
| 4 | 51.6 | 60.4 | 50 | 0.912 | 92 % | **no** |
| 6 | 58.9 | 131.7 | 50 | 0.644 | 97 % | **no** |

## What the numbers say

- Memory is not the limit: about 47 to 50 MB for each match, also with 1000 entities. 8 GB holds more than 100 matches.
- A match of one computer player and one client costs 0.05 to 0.06 cores on average and has a tick p99 of 2 to 4 ms.
  16 of them on 4 CPUs used about 39 % of the CPUs.
- Heavy matches with 300 units cost 0.145 cores each. On 4 CPUs the tick p99 stays below 50 ms up to 24 matches (6 for each
  CPU) and is above it at 32. The step with 24 matches had the CPUs 88 % busy: that is the edge.
- One match with 1000 moving units uses 0.9 of a core and its tick p50 is 49 ms on this core: it is at the 50 ms limit
  alone. The tick is one thread. More CPUs do not help one such match, and D57 (1000 units, 1 map) does not fit on an
  efficiency core of this computer. This is a stress load (every unit gets a new target every 40 ticks); a measurement of a
  real late match with many units is NOT RUN.

## Default and estimate for 4 vCPU

Default: `DEFAULT_MATCHES_PER_VCPU = 2` in `scripts/host/turts_host.py`, so `--max-matches` is 8 on 4 vCPU and 2 on a 1
vCPU machine (the launcher counts the CPUs that the process may use). A `--max-matches` number wins. How the default
was chosen: it is one third of the heaviest rate that passed here (6 matches for each CPU with 300 units each). The rest is
room for what these runs did not measure: Caddy and TLS, the launcher, browser clients (a browser client costs the server
the same snapshot work as the headless client, but the bandwidth was not measured), and late matches that are heavier
than 300 units. It is a floor to start with, not a promise.

Estimate, not a measurement (the cost for each match from this computer; a cloud vCPU is a hyperthread of a different CPU and
can be slower or faster, so measure on the real server before you raise the number):

| Match kind | Cores each (measured here) | Matches on 4 vCPU at 70 % CPU |
| --- | ---: | ---: |
| Computer player and one client, early game | 0.05 to 0.06 | about 45 to 55 |
| 300 units | 0.145 | about 19 |
| 1000 units | 0.9 | 3, but each is at the 50 ms limit (so 0 that meet it, on this core) |

Memory for 8 matches: about 0.4 GB. The unit file has `MemoryMax=7G`.

## What was tried and did not work

- A bot-against-bot match with `--max-speed` and `--exit-at-match-end` (to measure the CPU time of a whole match in a few
  minutes) did not end: after 9 minutes of wall time the server had run 2.9 million ticks (41 hours of game time) with 14
  entities, and the match was still running. The computer players do not build in that mode (their decisions follow the wall clock, NOT TRACED). The mode `whole`
  of `measure_capacity.py` is left in the script; it measured nothing useful and gave no number here.
- The real-time matches of the first three tables are the first 100 to 120 seconds of a match. A whole match of 8 to 15
  minutes was not measured. So the first two tables show the start of a match, and the third and fourth tables show a
  stress at a fixed unit count.

## NOT RUN

- A 4 vCPU cloud machine (no cloud account is available now; D59).
- A real browser client for each match, and the network bandwidth of N matches.
- The late phase of a real match (many units from real play).
- 8 players, 5000 units, 2 maps (the second D58 case).
