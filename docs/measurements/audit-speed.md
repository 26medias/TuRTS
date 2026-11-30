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
