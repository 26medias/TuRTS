#!/usr/bin/env python3
"""Prove the server bundle in a container of a fresh Ubuntu image. Python 3 standard library only.

  deploy_proof.py BUNDLE_DIR TURTS_CLIENT_BINARY [--image ubuntu:24.04] [--keep]

What it does (the container has no systemd, so install.sh runs with --no-systemd; the container is not privileged):
  1. builds a proof image: the base image plus the native client turts_client and its libraries. The client is in the
     proof image only. It is not in the bundle.
  2. starts a container. Its one published port is 127.0.0.1:<free port>:80 (this computer only).
  3. copies the bundle in and runs install.sh --no-tls --no-systemd turts.test (plain HTTP).
  4. checks the landing page, the games, /api/health, /api/version through Caddy; starts a Holdfast and an Outpost
     match with POST /api/match (computer mode); a headless native client joins each one through Caddy (/m/<token>,
     /w/<token>/) and must be welcomed in slot 0.
  5. update: a match runs, install.sh runs again, the match ends, a new match starts and a client joins it. An old token gives 404.
  6. runs install.sh --no-systemd turts.localhost (Caddy internal TLS, local certificate authority) and joins over HTTPS and WSS.
  7. uninstall.sh --no-systemd; removes the container and the image (unless --keep).
It prints one line for each check: PASS or FAIL. The exit code is 0 only when all pass.
"""
import argparse
import json
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from urllib.parse import parse_qs, urlsplit

RESULTS = []
# Run in the container: the TCP ports that listen on an address other than loopback (IPv4 and IPv6).
LISTEN_SCRIPT = """
import socket, struct
for name, size in (("/proc/net/tcp", 8), ("/proc/net/tcp6", 32)):
    try:
        lines = open(name).read().splitlines()[1:]
    except OSError:
        continue
    for line in lines:
        fields = line.split()
        if fields[3] != "0A":
            continue
        address, port = fields[1].split(":")
        loopback = address == "0100007F" if size == 8 else address in ("00000000000000000000000001000000", "0000000000000000FFFF00000100007F")
        if not loopback:
            print(name, int(port, 16))
"""


def check(name, ok, detail=""):
    RESULTS.append(bool(ok))
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"  [{detail}]" if detail else ""), flush=True)
    return ok


def run(argv, check_exit=True, timeout=600, **kw):
    done = subprocess.run(argv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=timeout, **kw)
    if check_exit and done.returncode != 0:
        raise SystemExit(f"command failed ({done.returncode}): {' '.join(argv)}\n{done.stdout}")
    return done


class Box:
    def __init__(self, container):
        self.name = container

    def sh(self, script, check_exit=True, timeout=600):
        return run(["docker", "exec", self.name, "bash", "-c", script], check_exit, timeout)

    def popen(self, script):
        return subprocess.Popen(["docker", "exec", self.name, "bash", "-c", script], stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True)

    def get(self, url, extra=""):
        done = self.sh(f"curl -sS --max-time 10 -o /tmp/body -w '%{{http_code}}' {extra} '{url}'; echo; cat /tmp/body", False)
        code, _, body = done.stdout.partition("\n")
        return code.strip(), body

    def post_match(self, base, game, mode="computer", extra=""):
        data = json.dumps({"mode": mode, "game": game})
        done = self.sh(f"curl -sS --max-time 60 -o /tmp/body -w '%{{http_code}}' {extra} -X POST -H 'Content-Type: application/json' "
                       f"-H 'Origin: {base}' -d '{data}' '{base}/api/match'; echo; cat /tmp/body", False)
        code, _, body = done.stdout.partition("\n")
        return code.strip(), body


def join(box, play_url, seconds=8, env=""):
    """A headless native client joins the match through the play address. Returns the report of the client."""
    query = parse_qs(urlsplit(play_url).query)
    server, ws = query["server"][0], query["ws"][0]
    box.sh("rm -f /tmp/client.json")
    done = box.sh(f"{env} turts_client --server '{server}' --ws '{ws}' --headless --run-secs {seconds} --out /tmp/client.json",
                  False, timeout=seconds + 60)
    try:
        report = json.loads(box.sh("cat /tmp/client.json", False).stdout)
    except ValueError:
        report = {"error": done.stdout[-300:]}
    return report, server


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("client", type=Path)
    parser.add_argument("--image", default="ubuntu:24.04")
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args()
    for path in (args.bundle / "install.sh", args.client):
        if not path.exists():
            sys.exit(f"missing: {path}")
    tag = f"turts-deploy-proof-{int(time.time())}"
    context = Path(tempfile.mkdtemp(prefix="turts-deploy-proof-"))
    started = False
    try:
        shutil.copy(args.client, context / "turts_client")
        (context / "Dockerfile").write_text(
            f"FROM {args.image}\n"
            "RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends libasound2t64 libudev1 libwayland-client0 >/dev/null "
            "&& rm -rf /var/lib/apt/lists/*\n"
            "COPY turts_client /usr/local/bin/turts_client\n"
            'CMD ["sleep", "infinity"]\n')
        run(["docker", "build", "-q", "-t", tag, str(context)])
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        run(["docker", "run", "-d", "--init", "--name", tag, "--add-host", "turts.test:127.0.0.1",
             "--add-host", "turts.localhost:127.0.0.1", "-p", f"127.0.0.1:{port}:80", tag])
        started = True
        box = Box(tag)
        print(f"container {tag}, published 127.0.0.1:{port}->80 only", flush=True)
        run(["docker", "cp", str(args.bundle), f"{tag}:/root/turts-host"])
        print(box.sh("head -2 /etc/os-release; ldd /usr/local/bin/turts_client | grep 'not found'; true").stdout)

        # --- 3. install over plain HTTP -------------------------------------------------------------------
        done = box.sh("bash /root/turts-host/install.sh --no-tls --no-systemd turts.test", False)
        print(done.stdout[-1500:])
        if not check("install.sh exit 0 (fresh image)", done.returncode == 0):
            return 1
        base = "http://turts.test"
        code, body = box.get(base + "/")
        check("landing page answers through Caddy", code == "200" and "TuRTS" in body, code)
        code, body = box.get(base + "/api/games")
        games = {g["name"]: g for g in json.loads(body)["games"]} if code == "200" else {}
        check("games list has Holdfast and Outpost with manifest titles",
              {n: g["title"] for n, g in games.items()} == {"holdfast": "Holdfast", "outpost": "Outpost"}, str(games)[:200])
        code, body = box.get(base + "/api/health")
        check("GET /api/health is ok through Caddy", code == "200" and json.loads(body) == {"ok": True}, body.strip())
        code, body = box.get(base + "/api/version")
        version = json.loads(body) if code == "200" else {}
        check("GET /api/version has commit, engine api, protocol", all(k in version and version[k] != "unknown" for k in
              ("commit", "engine_api", "protocol")), body.strip())
        code, body = box.get(base + "/api/status")
        cpus = int(box.sh("nproc").stdout.strip())
        tables = json.loads(body)["tables"] if code == "200" else None
        check("without --max-matches the table count is matches-per-vcpu (2) times the CPUs", tables == min(100, 2 * cpus),
              f"tables {tables}, CPUs {cpus}")
        listen = run(["docker", "exec", "-i", tag, "python3", "-I", "-"], False, input=LISTEN_SCRIPT).stdout.split("\n")
        public = sorted({int(row.split()[1]) for row in listen if row.strip()})
        check("only port 80 listens outside 127.0.0.1 (launcher, match servers and the Caddy admin port are loopback)", public == [80], str(public))
        code, body = box.get("http://127.0.0.1:8080/__auth/m/" + "a" * 32)
        check("an unknown token gives 404 at the auth path", code == "404", code)
        code, _ = box.get(base + "/__auth/m/" + "a" * 32)
        check("the auth path is closed from outside (Caddy 404)", code == "404", code)

        def play(game, base, extra="", env=""):
            code, body = box.post_match(base, game, extra=extra)
            if code != "201":
                check(f"POST /api/match {game}", False, f"{code} {body[:200]}")
                return None, None
            info = json.loads(body)
            report, server = join(box, info["url"], env=env)
            return info, (report, server)

        for game in ("holdfast", "outpost"):
            info, joined = play(game, base)
            if info:
                report, server = joined
                check(f"{game}: native client joined through {server.split('/m/')[0]}/m/<token> and /w/<token>/",
                      report.get("welcomed") is True and report.get("slot") == 0 and not report.get("rejected_reason"),
                      json.dumps({k: report.get(k) for k in ("welcomed", "slot", "rejected_reason", "error")})[:200])
                code, _ = box.get(server + "/advertisement.json")
                check(f"{game}: advertisement through Caddy token path", code == "200", code)

        # --- 5. update while a match runs -----------------------------------------------------------------
        code, body = box.post_match(base, "holdfast")
        if code != "201":
            check("POST /api/match before the update", False, body[:200])
            return 1
        old = json.loads(body)
        old_token = parse_qs(urlsplit(old["url"]).query)["match"][0]
        holder = box.popen(f"turts_client --server '{parse_qs(urlsplit(old['url']).query)['server'][0]}' "
                           f"--ws '{parse_qs(urlsplit(old['url']).query)['ws'][0]}' --headless --run-secs 90 --out /tmp/holder.json")
        time.sleep(6)
        running = box.sh("pgrep -fc '^/opt/turts/bin/turts_server' || true").stdout.strip()
        check("a match server runs before the update", running not in ("", "0"), running)
        t0 = time.time()
        done = box.sh("bash /root/turts-host/install.sh --no-tls --no-systemd turts.test", False)
        took = time.time() - t0
        print(done.stdout[-900:])
        check("second install.sh run (update) exit 0", done.returncode == 0, f"{took:.1f} s")
        holder.wait(timeout=100)
        report = json.loads(box.sh("cat /tmp/holder.json", False).stdout or "{}")
        check("the client of the old match was disconnected by the update", report.get("disconnected_after_connect") is True,
              str({k: report.get(k) for k in ("welcomed", "disconnected_after_connect")}))
        left = box.sh("pgrep -fc '^/opt/turts/bin/turts_server' || true").stdout.strip()
        check("no match server of the old launcher is left", left in ("", "0"), left)
        code, _ = box.get(f"{base}/api/match/{old_token}")
        check("the old token gives 404 after the update", code == "404", code)
        code, _ = box.get(parse_qs(urlsplit(old["url"]).query)["server"][0] + "/advertisement.json")
        check("the old match address gives 404 through Caddy", code == "404", code)
        info, joined = play("holdfast", base)
        if info:
            report, _ = joined
            check("a new match starts after the update and a client joins", report.get("welcomed") is True, "")
        box.sh("ls /opt; test ! -e /opt/turts.old && test ! -e /opt/turts.new && echo clean", False)

        # --- 6. internal TLS --------------------------------------------------------------------------------
        done = box.sh("bash /root/turts-host/install.sh --no-systemd turts.localhost", False)
        print(done.stdout[-700:])
        check("install.sh with TLS (Caddy internal certificate authority) exit 0", done.returncode == 0)
        time.sleep(2)
        ca = "/root/.local/share/caddy/pki/authorities/local/root.crt"
        box.sh(f"for i in $(seq 1 50); do test -f {ca} && break; sleep 0.2; done; test -f {ca}", False)
        https = "https://turts.localhost"
        code, body = box.get(https + "/api/health", f"--cacert {ca}")
        check("HTTPS: /api/health through Caddy with the local CA", code == "200", code)
        done = box.sh(f"curl -sv --max-time 10 -o /dev/null --cacert {ca} {https}/ 2>&1 | grep -i 'issuer:'", False)
        check("the certificate comes from the local certificate authority of Caddy", "Caddy Local Authority" in done.stdout, done.stdout.strip())
        code, _ = box.get("http://turts.localhost/api/health", "")
        check("HTTP redirects to HTTPS", code in ("308", "301", "302", "307"), code)
        # The native client uses ureq with the built-in web roots: it does not trust a local certificate authority, so
        # it cannot join over https here (NOT RUN). curl proves the routes with the CA instead.
        code, body = box.post_match(https, "outpost", extra=f"--cacert {ca}")
        info = json.loads(body) if code == "201" else None
        check("HTTPS: POST /api/match gives a https and wss play address", info is not None
              and parse_qs(urlsplit(info["url"]).query)["server"][0].startswith("https://")
              and parse_qs(urlsplit(info["url"]).query)["ws"][0].startswith("wss://"), code)
        if info:
            query = parse_qs(urlsplit(info["url"]).query)
            code, _ = box.get(query["server"][0] + "/advertisement.json", f"--cacert {ca}")
            check("HTTPS: the advertisement of the match through the token path", code == "200", code)
            wsurl = query["ws"][0].replace("wss://", "https://")
            done = box.sh(f"curl -sS --http1.1 --max-time 5 -o /dev/null -D - --cacert {ca} -H 'Connection: Upgrade' -H 'Upgrade: websocket' "
                          f"-H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' '{wsurl}' | head -1", False)
            check("WSS: the WebSocket upgrade through TLS and the token path gets 101", " 101" in done.stdout, done.stdout.strip()[:80])

        # --- 7. uninstall -----------------------------------------------------------------------------------
        done = box.sh("bash /root/turts-host/uninstall.sh --no-systemd", False)
        print(done.stdout[-400:])
        gone = box.sh("test ! -e /opt/turts && test ! -e /etc/turts && ! pgrep -f '[t]urts_host.py' && echo gone", False)
        check("uninstall.sh removes the files and stops the processes", done.returncode == 0 and "gone" in gone.stdout)
    finally:
        if started and not args.keep:
            subprocess.run(["docker", "rm", "-f", tag], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            subprocess.run(["docker", "rmi", "-f", tag], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        shutil.rmtree(context, ignore_errors=True)
    print(f"{sum(RESULTS)} of {len(RESULTS)} checks passed")
    return 0 if all(RESULTS) else 1


if __name__ == "__main__":
    sys.exit(main())
