# Speed of the streaming audit (`turts_server --audit`), lane audit5, 2026-11-30

Recorded, not judged. Machine: 26 hardware threads (hybrid CPU), Linux 7.0.0, release build, one run for each figure. Package: `mods/hvm` copied to a scratch folder, `start_when: HumanPresent` changed to
`MatchRunning` in both bot profiles (`sed -i 's/start_when: HumanPresent/start_when: MatchRunning/' bots/humans.ron bots/machines.ron`), packed with `turts-pack`.

    turts_server server.ron --bot 0,hvm:humans,1037 --bot 1,hvm:machines,7053 --slot-option 0,faction,humans --slot-option 1,faction,machines \
        --max-speed --exit-at-match-end --stats stats.json --audit

Result of both builds: `AUDIT OK: 979706 records, 32161 ticks` (the same match: the audit changed no rule that the match uses).

| build | wall time | ticks each second | `tick_p50_us` | `tick_p99_us` | `tick_max_us` |
| --- | --- | --- | --- | --- | --- |
| `9b40d62c` (before) | 1,087 s | 29.6 | 29740 | 88429 | 182465 |
| catalog shared and left out, lookups without a `String`, decoder threads (the host still wrote the JSON) | 435 s | 73.9 | 13,036 | 27,130 | 41,279 |
| coder threads (the host only builds the records) | 389 s | 82.7 | 11,257 | 24,159 | 35,270 |
| + jemalloc | 162 s | 198.5 | 4,717 | 10,164 | 14,653 |
| + one M3 pass, memo of the maximum health (final) | 140.7 s | 228.6 | 4,044 | 8,420 | 14,393 |

Notes: the "before" run shared the machine with compiles (NOT TRACED: an idle run); the other runs were alone on the machine. `tick_p50_us` is the time of one tick of the host thread, including the wait on the queue.

The first 2,000 ticks (the same match, `--run-ticks 2000 --audit`, wall time with the start of the process): before 24.8 s; catalog shared and left out 10.0 s; + lookups and decoders 10.2 s; + coders 9.7 s; + jemalloc 4.1 s. Without `--audit`: 0.7 s.

Size of the log (300 ticks of the same match, `--economy-log`, before): 419 MB, 2,638 records; 374,597,831 bytes in 1,934 operation records, 58,035,662 in 300 tick records. A state is 97 KB, of which the catalog is 87 KB; after the repair 24.6 KB (late game).
The `before` state of an operation equals the `after` state of the operation before in 4,218 of 4,833 operations (600 ticks); the `after` equals the `before` in 1,734 (36 percent).

Where the time went (`perf record -e cpu-clock`, by thread):

| step | host thread | validator thread | decoders / coders |
| --- | --- | --- | --- |
| before (2,000 ticks) | 51 percent of the samples (write of the JSON, `audit_state`) | 49 percent (decode of the JSON, rules) | – |
| catalog shared, 6,000 ticks | 31 percent | 69 percent | – |
| + coders (2,000 ticks, CPU seconds) | 10.0 s | 3.8 s | 7.0 s (4 threads) |
| + jemalloc (2,000 ticks, CPU seconds) | 3.9 s | 2.4 s | 8.5 s (6 threads) |
| whole match, final allocator (CPU seconds of 140 s) | 316 s (before the last two changes; 82 percent of the wall time) | 231 s | 670 s (6 threads) |

Time of `audit_state` (timers, 9,000 ticks, before the last two changes): 64 us for each state; `world_view` 35 us (the clone of the ledger 1.3, owners and snapshot 3.0, the rows of the orders 10.5, `m3_world_view` 12.9, the rest 7.7), `m3_audit_state` 10.5 us.
Allocation: `heaptrack`, 300 ticks: 8.4 million calls. With the glibc allocator and `GLIBC_TUNABLES=glibc.malloc.arena_max=1` the 2,000 ticks took 25.0 s (9.7 s with the default); with `glibc.malloc.tcache_count=65000` 12.6 s.

## Lane audit6, 2026-11-30: shared states, terrain, and where the host thread goes now

Recorded, not judged. Same machine and package as above (the hvm copy with `start_when: MatchRunning`, seeds `--bot 0,hvm:humans,1037 --bot 1,hvm:machines,1044`, `--slot-option 0,faction,humans --slot-option 1,faction,machines`).
**The machine was not idle.** The exclusive lock `/tmp/turts-quiet-performance.lock` was taken for the base run (load average 16.5 when it was taken) and for the final run (load average 14.7: other jobs that do not use the lock were running);
the other lanes held the shared lock without a gap in between, so the final run needed a loop of non-blocking tries (a blocking wait of 20 minutes and two loops of 9 and 9.5 minutes did not get it; the fourth loop did, after 4.5 minutes).
The runs below without the lock had a load average of about 10 (26 hardware threads).

Full match (package `mods/hvm` at commit `8ed352bc`: 891,434 records, 26,087 ticks, `AUDIT OK` in every run, the same numbers as before the change):

| build | lock | wall | user CPU |
| --- | --- | --- | --- |
| `6b96b82d` (before) | exclusive | 136.8 s | 601 s |
| **this lane, final (commit `af68d065`)** | **exclusive** | **53.3 s** | **197 s** |
| `6b96b82d` (before) | none, load 10 | 170.9 s | 680 s |
| this lane, final (two runs of the same code; the second is the build of the commit, the first one is the build before a `cargo fmt` and two clippy rewrites) | none, load 10 | 53.4 s | 202 s |
| this lane, final | none, load 10 | 67.3 s | 226 s |

With the exclusive lock, before and after: 136.8 s and 53.3 s (2.6 times). Same load, no lock: 2.5 times (170.9 s and 67.3 s, one after the other). Three runs of the same code: 53.4, 53.3 and 67.3 s, by the load of the machine.
**The target of the lane (under 60 s) is met with the lock (53.3 s) and in one of the two runs without it. The machine was not idle (load 14.7 at the start of the run with the lock): an idle run was NOT RUN.**

Steps (6,000 ticks of the same match, `--audit`, process CPU seconds and wall seconds, the shared machine; `perf`, 499 Hz):

| step | user CPU | wall | host thread | coders | validator |
| --- | --- | --- | --- | --- | --- |
| before | 109.8 | 24.8 | 26.0 | 68.8 | 17.0 |
| a state is a handle; the `before` state is the `after` of the operation before (a reuse that tested "no system ran": wrong, see the spec section 12.2) | 57.3 | 17.2 | 16.8 | 31.7 | 8.9 |
| the reuse by the change ticks of the world (sound; `TURTS_AUDIT_VERIFY_REUSE` finds no difference) | 56.8 | 18.5 | 17.4 | 30.5 | 8.9 |
| no rows of unit orders in the world view | 53.2 | 15.6 | 15.2 | 30.8 | 6.9 |
| writes that change nothing no longer move a change tick (ledger, weapons, health), the resources of Bevy and of the host are not asked about | 35.1 | 12.4 | 12.1 | 17.7 | 5.2 |
| the log writes a state once, ring of 64, freed by a coder | 35.0 | 11.8 | 11.9 | 18.1 | 5.1 |
| the unit types, the durations and the sight rows are kept | 35.7 | 12.6 | 11.3 | 19.0 | 5.2 |
| the catalog is copied once for the tick in the gather system | | | 9.3 | 18.6 | 5.1 |

States of the first 3,000 ticks before the last two steps: 107,732 states asked for, 47,774 reused (the world was not written), 59,958 built; 19,022 of the built states were equal to the state before (a write that changed
nothing: `Weapons` and `EconomyLedger` in 7,849, a `MoveTarget` column in 4,953, once in each tick the clocks and the plumbing of the host). The first two kinds are gone; the `MoveTarget` writes stay
(`orders/writer.rs` reads `Changed<MoveTarget>`, so an insert of an equal value is not changed to a no-op here).

Size of the log (`--economy-log`): `showcase_industry` scripted match, 2,810 records: 55.6 MB (it was 92.6 MB with the columns shared and the states not, and about 3.9 GB with the columns in each state).
`quarry` 400 ticks: 5.6 MB (191.5 MB before).

The next cost: the host thread is still the limit (9.3 CPU seconds of the 6,000 ticks; the coders have 18.6 over 6 threads, the validator 5.1). About 40 percent of the host thread is `audit_state` (the world view 14 percent of the host,
the M3 rows 9 percent), 35 percent the simulation itself, 8 percent the question of the change ticks and the ring. What would give the next factor: the rows that follow the units (a state built from rows that the systems keep up to date,
not from a pass over every entity), and a stop of the inserts of equal values (`MoveTarget`) with a check that the writer of the orders does not need them.

### Re-measure on the current tree (repair of the review, 2026-11-30)

Package `mods/hvm` at commit `9b04198a` (it changed after the first measurement), tree `ba3805e8` plus this repair, seeds 1037 and 1044, humans against machines, `--audit`. Before: the build `6b96b82d` (release/v1 before the lane), built from `git archive` in its own target folder. Both builds give **555,763 records, 15,398 ticks, `AUDIT OK`**; with `TURTS_AUDIT_VERIFY_REUSE=1` the new build gives the same.

| build | lock | wall | user CPU |
| --- | --- | --- | --- |
| `6b96b82d` (before) | exclusive (load 6.5 when taken) | 78.1 s | 361 s |
| this lane, with the repair | exclusive (load 6.0 when taken) | 33.5 s | 112 s |
| `6b96b82d` (before) | none, load about 10 | 78.1 s | 359 s |
| this lane, with the repair | none, load about 10 | 33.3 s | 113 s |
| this lane, with the repair, `TURTS_AUDIT_VERIFY_REUSE=1` | none, load about 10 | 66.1 s | 148 s |

2.3 times with the lock. The machine was not idle (other jobs outside the lock): an idle run was NOT RUN.
