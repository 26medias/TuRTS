#!/usr/bin/env python3
"""Measure how many matches one machine runs at the same time (D57, D58). Python 3 standard library only.

For each N in --n it starts N turts_server processes (one match each, the game of --package), lets them run for
--seconds, and reads the statistics that each server writes (--stats): the compute time of each tick (p50, p99,
max), the resident memory, and the CPU time that the process used. The servers are pinned to --cpus with taskset, so
a machine with many CPUs can stand in for a small server (for example --cpus 0-3 is 4 vCPU; note that two
threads of one core count as two CPUs). A step passes when the worst tick p99 of all servers is below --p99-ms.

Four shapes of match:
  bots     both slots are computer players (--bot 0,... and --bot 1,...). The package is copied to a scratch folder and
           its bot profile gets start_when: MatchRunning, because a bot waits for a human by default.
  whole    one bot-against-bot match runs to its end at --max-speed (no wall-clock pacing), once for each seed of --seeds.
           It gives the CPU time of a whole match, the peak entity count, and the tick times over the whole match. A match that
           a public host runs in real time uses (CPU seconds) / (match ticks / 20) cores on average.
  synthetic  N servers, each with --synthetic-units K (K units that get a new move target every 40 ticks), no bot, no
           client: a load of a late match at a chosen unit count, for N matches at the same time in real time.
  client   slot 1 is a computer player and a headless native client (--client PATH, pinned to --client-cpus) plays slot 0
           and sends no order. This is the shape of a public match (the server sends snapshots to a client).

The result is printed as JSON lines and as a table. The load average and the CPU model go in the first record.

  measure_capacity.py --server-bin bin/turts_server --pack bin/turts-pack --package mods/holdfast \
      --mode bots --n 1,2,4,6,8 --cpus 0-3 --seconds 150
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time


def free_ports(count):
    sockets = [socket.socket() for _ in range(count)]
    try:
        for s in sockets:
            s.bind(("127.0.0.1", 0))
        return [s.getsockname()[1] for s in sockets]
    finally:
        for s in sockets:
            s.close()


def cpu_model():
    for line in Path("/proc/cpuinfo").read_text().splitlines():
        if line.startswith("model name"):
            return line.split(":", 1)[1].strip()
    return "unknown"


def cpu_list(spec):
    result = set()
    for part in spec.split(","):
        low, _, high = part.partition("-")
        result.update(range(int(low), int(high or low) + 1))
    return sorted(result)


def busy_jiffies(cpus):
    """(busy, total) jiffies of the given CPUs from /proc/stat."""
    busy = total = 0
    for line in Path("/proc/stat").read_text().splitlines():
        name = line.split(" ", 1)[0]
        if name.startswith("cpu") and name[3:].isdigit() and int(name[3:]) in cpus:
            fields = [int(x) for x in line.split()[1:]]
            idle = fields[3] + fields[4]
            total += sum(fields[:8])
            busy += sum(fields[:8]) - idle
    return busy, total


def process_cpu_seconds(pid):
    try:
        fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")
    except (OSError, IndexError, ValueError):
        return None


def prepare_package(root, package, mode, pack_binary, scratch):
    """The .tar that the servers load. Mode bots: a copy whose bot profile starts with no human present."""
    name = Path(package).name
    work = scratch / name
    shutil.copytree(package, work)
    if mode == "bots":
        profile = work / "bots/opponent.ron"
        text = profile.read_text()
        if "start_when: HumanPresent" not in text:
            sys.exit("measure_capacity: the bot profile has no start_when: HumanPresent to change")
        profile.write_text(text.replace("start_when: HumanPresent", "start_when: MatchRunning"))
    subprocess.run([pack_binary, str(work)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return scratch / f"{name}.tar", name


def run_step(args, tar, game, count, scratch):
    cpus = cpu_list(args.cpus)
    procs = []
    clients = []
    folders = []
    try:
        for index in range(count):
            http_port, ws_port = free_ports(2)
            folder = scratch / f"n{count}-{index}"
            folder.mkdir()
            folders.append(folder)
            (folder / "server.ron").write_text(
                "(\n" + f'    game_package: "{tar}",\n    http_listen: "127.0.0.1:{http_port}",\n'
                f'    ws_listen: "127.0.0.1:{ws_port}",\n    public_url: "http://127.0.0.1:{http_port}",\n'
                f'    static_dir: "{args.dist}",\n    tick_hz: 20,\n    start_policy: Immediate,\n)\n')
            seed = 1000 + index
            argv = ["taskset", "-c", args.cpus, str(args.server_bin), str(folder / "server.ron"),
                    "--stats", str(folder / "stats.json")]
            profile = f"{game}:opponent"
            if args.mode == "bots":
                argv += ["--bot", f"0,{profile},{seed}", "--bot", f"1,{profile},{seed + 500}"]
            elif args.mode == "synthetic":
                argv += ["--synthetic-units", str(args.synthetic_units)]
            else:
                argv += ["--bot", f"1,{profile},{seed}"]
            procs.append(subprocess.Popen(argv, cwd=folder, stdout=(folder / "server.log").open("wb"),
                                          stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL))
            if args.mode == "client":
                deadline = time.time() + 30
                while time.time() < deadline and not (folder / "stats.json").exists():
                    time.sleep(0.1)
                clients.append(subprocess.Popen(
                    ["taskset", "-c", args.client_cpus, str(args.client), "--server", f"http://127.0.0.1:{http_port}",
                     "--ws", f"ws://127.0.0.1:{ws_port}", "--headless", "--run-secs", str(args.seconds + 60),
                     "--out", str(folder / "client.json")],
                    cwd=folder, stdout=(folder / "client.log").open("wb"), stderr=subprocess.STDOUT,
                    stdin=subprocess.DEVNULL))
        time.sleep(3)
        pids = [p.pid for p in procs]
        started = time.time()
        cpu0 = {pid: process_cpu_seconds(pid) for pid in pids}
        busy0 = busy_jiffies(cpus)
        load0 = Path("/proc/loadavg").read_text().split()[:3]
        time.sleep(args.seconds)
        busy1 = busy_jiffies(cpus)
        elapsed = time.time() - started
        cpu1 = {pid: process_cpu_seconds(pid) for pid in pids}
        load1 = Path("/proc/loadavg").read_text().split()[:3]
        time.sleep(1.5)  # the servers write their statistics once for each second
        stats = []
        for folder in folders:
            try:
                stats.append(json.loads((folder / "stats.json").read_text().splitlines()[-1]))
            except (OSError, ValueError, IndexError):
                stats.append(None)
        alive = sum(1 for p in procs if p.poll() is None)
        good = [s for s in stats if s]
        cores = [(cpu1[pid] - cpu0[pid]) / elapsed for pid in pids if cpu0[pid] is not None and cpu1[pid] is not None]
        record = {
            "n": count, "mode": args.mode, "cpus": args.cpus, "seconds": round(elapsed, 1),
            "servers_alive_at_end": alive, "stats_read": len(good),
            "tick_p50_ms_max": max((s["tick_p50_us"] for s in good), default=None),
            "tick_p99_ms_worst": max((s["tick_p99_us"] for s in good), default=None),
            "tick_max_ms_worst": max((s["tick_max_us"] for s in good), default=None),
            "resident_mb_mean": round(sum(s["resident_bytes"] for s in good) / max(1, len(good)) / 1e6, 1),
            "resident_peak_mb_max": round(max((s["resident_peak_bytes"] for s in good), default=0) / 1e6, 1),
            "entities_mean": round(sum(s["gameplay_entity_count"] for s in good) / max(1, len(good))),
            "ticks_min": min((s["ticks"] for s in good), default=None),
            "cores_per_match_mean": round(sum(cores) / max(1, len(cores)), 3),
            "pinned_cpu_busy_percent": round(100 * (busy1[0] - busy0[0]) / max(1, busy1[1] - busy0[1]), 1),
            "loadavg_before": load0, "loadavg_after": load1,
        }
        # The stats hold microseconds: the field names above say ms, so convert.
        for key in ("tick_p50_ms_max", "tick_p99_ms_worst", "tick_max_ms_worst"):
            if record[key] is not None:
                record[key] = round(record[key] / 1000.0, 2)
        record["pass"] = bool(good) and alive == count and len(good) == count and record["tick_p99_ms_worst"] < args.p99_ms
        return record
    finally:
        for p in clients + procs:
            if p.poll() is None:
                p.send_signal(signal.SIGTERM)
        for p in clients + procs:
            try:
                p.wait(timeout=10)
            except subprocess.TimeoutExpired:
                p.kill()
        for folder in folders:
            shutil.rmtree(folder, ignore_errors=True)


def run_whole(args, tar, game, seed, scratch):
    """One bot-against-bot match to its end at --max-speed, pinned to one CPU. Returns the record."""
    folder = scratch / f"whole-{seed}"
    folder.mkdir()
    http_port, ws_port = free_ports(2)
    (folder / "server.ron").write_text(
        "(\n" + f'    game_package: "{tar}",\n    http_listen: "127.0.0.1:{http_port}",\n'
        f'    ws_listen: "127.0.0.1:{ws_port}",\n    public_url: "http://127.0.0.1:{http_port}",\n'
        f'    static_dir: "{args.dist}",\n    tick_hz: 20,\n    start_policy: Immediate,\n)\n')
    profile = f"{game}:opponent"
    argv = ["taskset", "-c", args.cpus.split(",")[0].split("-")[0], str(args.server_bin), str(folder / "server.ron"),
            "--stats", str(folder / "stats.json"), "--bot", f"0,{profile},{seed}", "--bot", f"1,{profile},{seed + 500}",
            "--max-speed", "--exit-at-match-end"]
    started = time.time()
    process = subprocess.Popen(argv, cwd=folder, stdout=(folder / "server.log").open("wb"), stderr=subprocess.STDOUT,
                               stdin=subprocess.DEVNULL)
    peak = 0
    while process.poll() is None and time.time() - started < args.seconds:
        try:
            peak = max(peak, json.loads((folder / "stats.json").read_text().splitlines()[-1])["gameplay_entity_count"])
        except (OSError, ValueError, IndexError, KeyError):
            pass
        time.sleep(0.2)
    finished = process.poll() is not None
    if not finished:
        process.send_signal(signal.SIGTERM)
    _, status, usage = os.wait4(process.pid, 0)
    wall = time.time() - started
    try:
        last = json.loads((folder / "stats.json").read_text().splitlines()[-1])
    except (OSError, ValueError, IndexError):
        last = {}
    shutil.rmtree(folder, ignore_errors=True)
    ticks = last.get("match_end_tick") or last.get("ticks") or 0
    cpu = usage.ru_utime + usage.ru_stime
    return {"mode": "whole", "game": game, "seed": seed, "ended": finished and os.WEXITSTATUS(status) == 0,
            "match_end_tick": last.get("match_end_tick"), "match_seconds_at_20hz": round(ticks / 20, 1),
            "wall_seconds": round(wall, 1), "cpu_seconds": round(cpu, 2),
            "avg_cores_if_real_time": round(cpu / (ticks / 20), 4) if ticks else None,
            "tick_p50_ms": round(last.get("tick_p50_us", 0) / 1000, 3), "tick_p99_ms": round(last.get("tick_p99_us", 0) / 1000, 3),
            "tick_max_ms": round(last.get("tick_max_us", 0) / 1000, 3), "peak_entities": peak,
            "peak_rss_mb": round(usage.ru_maxrss / 1024, 1), "outcomes": last.get("match_outcomes")}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--server-bin", required=True, type=Path)
    parser.add_argument("--pack", required=True, help="the turts-pack binary")
    parser.add_argument("--package", required=True, type=Path, help="the package folder, for example mods/holdfast")
    parser.add_argument("--dist", required=True, type=Path, help="the browser client folder (static_dir)")
    parser.add_argument("--mode", choices=("bots", "client", "whole", "synthetic"), default="bots")
    parser.add_argument("--synthetic-units", type=int, default=300, help="mode synthetic: units for each match")
    parser.add_argument("--seeds", default="1,2,3", help="mode whole: bot seeds, one match for each")
    parser.add_argument("--client", type=Path, help="turts_client binary (mode client)")
    parser.add_argument("--n", default="1,2,4,8", help="match counts, for example 1,2,4,8")
    parser.add_argument("--cpus", default="0-3", help="CPUs of the servers (taskset list)")
    parser.add_argument("--client-cpus", default="8-11", help="CPUs of the clients (mode client)")
    parser.add_argument("--seconds", type=int, default=150, help="seconds of each step (mode whole: the longest wall time of a match)")
    parser.add_argument("--p99-ms", type=float, default=50.0)
    args = parser.parse_args()
    if args.mode == "client" and not args.client:
        parser.error("--mode client needs --client")
    scratch = Path(tempfile.mkdtemp(prefix="turts-capacity-"))
    try:
        tar, game = prepare_package(None, args.package, args.mode, args.pack, scratch)
        print(json.dumps({"cpu_model": cpu_model(), "machine_cpus": os.cpu_count(), "cpus": args.cpus,
                          "p99_limit_ms": args.p99_ms, "loadavg_start": Path("/proc/loadavg").read_text().split()[:3]}),
              flush=True)
        if args.mode == "whole":
            for seed in [int(x) for x in args.seeds.split(",")]:
                print(json.dumps(run_whole(args, tar, game, seed, scratch)), flush=True)
            return
        for count in [int(x) for x in args.n.split(",")]:
            record = run_step(args, tar, game, count, scratch)
            print(json.dumps(record), flush=True)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
