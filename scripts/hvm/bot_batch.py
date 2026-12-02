#!/usr/bin/env python3
"""Run computer-against-computer matches of one package, at most 4 server processes at one time, and count the
results by slot (QA lane "slot0", 2026-12-01).

    python3 -I -B scripts/hvm/bot_batch.py --server target/release/turts_server --packer target/release/turts-pack \
        --package mods/hvm --out /tmp/batch --jobs 4 --seeds 100:160 --pairs hh,mm [--run-ticks 5000]

A pair is two letters, the faction of slot 0 and of slot 1 (h = humans, m = machines; `--factions` renames them for
another package: `--factions h=humans,m=machines`). The seed of slot 0 is 1000 + i and the seed of slot 1 is 5000 + i;
`--swap-seeds` swaps them. The package is copied to the folder `--out`, the line `start_when: HumanPresent` of its bot
files is changed to `MatchRunning` in the copy (a bot waits for a person otherwise), the copy is packed with the packer,
and the folder `mods/...` is never written. One server.ron and one stats.json for each match are kept in `--out`.

The summary for each pair: wins of slot 0 and slot 1, draws, the chance of a count at least this uneven from a fair coin
(two-sided binomial, draws left out) and, with `--run-ticks`, the mean difference of the units alive in slot 0 and slot 1
at that tick with its t value (a match that stops at a tick has no winner).
"""
import argparse
import json
import math
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor


def binomial_two_sided(k, n):
    """P(a count at least as uneven as k of n | p = 1/2), two-sided."""
    if n == 0:
        return 1.0
    k = max(k, n - k)
    tail = sum(math.comb(n, i) for i in range(k, n + 1)) / 2**n
    return min(1.0, 2 * tail)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--server", required=True)
    ap.add_argument("--packer", required=True)
    ap.add_argument("--package", required=True, help="a package folder, for example mods/hvm")
    ap.add_argument("--out", required=True)
    ap.add_argument("--jobs", type=int, default=4, help="server processes at one time (at most 4)")
    ap.add_argument("--seeds", default="100:160", help="first:last (last not included)")
    ap.add_argument("--pairs", default="hh,mm")
    ap.add_argument("--factions", default="h=humans,m=machines")
    ap.add_argument("--run-ticks", type=int, default=0)
    ap.add_argument("--swap-seeds", action="store_true")
    ap.add_argument("--timeout", type=int, default=1500)
    args = ap.parse_args()
    if not 1 <= args.jobs <= 4:
        sys.exit("--jobs is 1 to 4")
    names = dict(item.split("=") for item in args.factions.split(","))
    first, last = (int(x) for x in args.seeds.split(":"))
    out = os.path.abspath(args.out)
    os.makedirs(out, exist_ok=True)
    copy = os.path.join(out, "package", os.path.basename(os.path.normpath(args.package)))
    shutil.rmtree(os.path.dirname(copy), ignore_errors=True)
    shutil.copytree(args.package, copy)
    for dirpath, _, files in os.walk(os.path.join(copy, "bots")):
        for name in files:
            path = os.path.join(dirpath, name)
            text = open(path).read()
            open(path, "w").write(text.replace("start_when: HumanPresent", "start_when: MatchRunning"))
    packed = subprocess.run([args.packer, copy], capture_output=True, text=True, check=True).stdout.split()[0]
    package_id = os.path.basename(copy)

    def one(job):
        pair, i = job
        f0, f1 = names[pair[0]], names[pair[1]]
        s0, s1 = (5000 + i, 1000 + i) if args.swap_seeds else (1000 + i, 5000 + i)
        folder = os.path.join(out, "%s_%d" % (pair, i))
        os.makedirs(folder, exist_ok=True)
        ron = os.path.join(folder, "server.ron")
        open(ron, "w").write(
            '(game_package: "%s", http_listen: "127.0.0.1:0", ws_listen: "127.0.0.1:0", '
            'public_url: "http://127.0.0.1:0", tick_hz: 20, match_seed: Some(1))' % packed
        )
        stats = os.path.join(folder, "stats.json")
        cmd = [
            args.server, ron,
            "--bot", "0,%s:%s,%d" % (package_id, f0, s0), "--bot", "1,%s:%s,%d" % (package_id, f1, s1),
            "--slot-option", "0,faction,%s" % f0, "--slot-option", "1,faction,%s" % f1,
            "--max-speed", "--stats", stats,
        ]
        cmd += ["--run-ticks", str(args.run_ticks)] if args.run_ticks else ["--exit-at-match-end"]
        try:
            subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=args.timeout, cwd=folder)
        except subprocess.TimeoutExpired:
            return pair, i, None
        try:
            return pair, i, json.load(open(stats))
        except (OSError, ValueError):
            return pair, i, None

    jobs = [(pair, i) for i in range(first, last) for pair in args.pairs.split(",")]
    results = {}
    with ThreadPoolExecutor(args.jobs) as pool:
        for pair, i, stats in pool.map(one, jobs):
            results.setdefault(pair, []).append((i, stats))
    for pair, rows in sorted(results.items()):
        w = [0, 0]
        draws = lost = 0
        diffs = []
        for _, stats in rows:
            if stats is None:
                lost += 1
                continue
            outcomes = {o["slot"]: o["outcome"] for o in stats["match_outcomes"]}
            if args.run_ticks:
                alive = {u["slot"]: sum(u["alive"].values()) for u in stats["unit_types"]}
                diffs.append(alive.get(0, 0) - alive.get(1, 0))
            elif outcomes.get(0) == "Victory":
                w[0] += 1
            elif outcomes.get(1) == "Victory":
                w[1] += 1
            else:
                draws += 1
        line = "%s (%s against %s): %d matches" % (pair, names[pair[0]], names[pair[1]], len(rows))
        if args.run_ticks:
            n = len(diffs)
            mean = sum(diffs) / n if n else 0.0
            sd = math.sqrt(sum((d - mean) ** 2 for d in diffs) / (n - 1)) if n > 1 else 0.0
            t = mean / (sd / math.sqrt(n)) if sd else 0.0
            line += ", at tick %d slot 0 has %+.2f units against slot 1 (t = %.2f)" % (args.run_ticks, mean, t)
        else:
            line += ", slot 0 won %d, slot 1 won %d, draws %d, chance of a count this uneven %.3f" % (
                w[0], w[1], draws, binomial_two_sided(w[0], w[0] + w[1]),
            )
        print(line + (", no result %d" % lost if lost else ""))


if __name__ == "__main__":
    main()
