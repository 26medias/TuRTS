"""Tests of the public match host (scripts/host/turts_host.py). Python 3 standard library only.

Run: python3 -B -m unittest discover -s tests/host -v
Each test names the defect that turns it red. The match servers here are tests/host/fake_server.py:
the launcher logic runs for real, with real processes, ports and files.
"""
import gzip
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.parse
import urllib.request
from http.server import ThreadingHTTPServer

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/host"))
import turts_host as th  # noqa: E402

FAKE = Path(__file__).resolve().parent / "fake_server.py"
BASE = 31000  # a port range that the real launcher does not use (HTTP 31000.., WebSocket 32000..)


class Clock:
    def __init__(self):
        self.now = 1000.0

    def __call__(self):
        return self.now

    def advance(self, seconds):
        self.now += seconds


def make_fake_server(directory):
    """An executable that runs fake_server.py with this Python."""
    path = directory / "turts_server"
    path.write_text(f"#!/bin/sh\nexec {sys.executable} -B {FAKE} \"$@\"\n")
    path.chmod(0o755)
    return path


class HostCase(unittest.TestCase):
    """A launcher with a fake match server, a fake clock and a private state folder."""

    config_args = {}

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="turts-host-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        (self.tmp / "dist").mkdir()
        (self.tmp / "dist/index.html").write_text("<html><body>game</body></html>")
        (self.tmp / "landing.html").write_text("<html>landing</html>")
        (self.tmp / "pack").mkdir()
        (self.tmp / "pack/skirmish.tar").write_bytes(b"x")
        self.clock = Clock()
        args = dict(port_base=BASE, port_count=20, server_bin=make_fake_server(self.tmp),
                    landing=self.tmp / "landing.html", start_timeout=15.0, reap_interval=3600)
        args.update(self.config_args)
        self.config = th.Config(self.tmp, self.tmp / "out", **args)
        self.host = th.Host(self.config, clock=self.clock)
        self.host.log = lambda text: None
        self.addCleanup(self.host.close)

    def match(self, match_id):
        return self.host.matches[match_id]

    def set_clients(self, match_id, count):
        """Write the checkpoint line that turts_server writes once a second (active_epochs)."""
        line = json.dumps({"event": "owner_checkpoint", "active_epochs": [{"slot": i} for i in range(count)]})
        with open(self.match(match_id).sessions_path, "a") as handle:
            handle.write(line + "\n")

    def alive(self, match):
        return match.process.poll() is None


class TablesAndPorts(HostCase):
    config_args = {"max_matches": 8}

    def test_ports_are_distinct_in_range_and_the_ws_port_follows_the_rule(self):
        # Red if a pair that another match uses is handed out again, or the range or the offset is wrong.
        made = [self.host.create_match("computer", f"a{i}") for i in range(8)]
        ports = [(m.http_port, m.ws_port) for m in self.host.matches.values()]
        self.assertEqual(len(made), 8)
        self.assertEqual(len({p for p, _ in ports}), 8)
        for http_port, ws_port in ports:
            self.assertTrue(BASE <= http_port < BASE + 20)
            self.assertEqual(ws_port, http_port + 1000)
            self.assertTrue(th.Host._advertised(http_port))

    def test_all_tables_busy_answer_and_a_stopped_match_frees_a_table(self):
        # Red if the limit is not checked (a 3rd server starts) or a stopped match keeps its table.
        self.config.max_matches = 2
        first = self.host.create_match("computer", "a")
        self.host.create_match("computer", "b")
        with self.assertRaises(th.HostError) as raised:
            self.host.create_match("computer", "c")
        self.assertEqual(raised.exception.status, 503)
        self.assertEqual(raised.exception.code, "busy")
        self.assertIn("All tables are busy", raised.exception.message)
        self.assertEqual(len(self.host.matches), 2)
        self.host._stop(self.match(first["match_id"]), "test")
        self.host.create_match("computer", "c")

    def test_range_exhausted_before_the_match_limit(self):
        # Red if an exhausted port range crashes, or leaves a reserved table behind.
        self.config.port_count = 1
        self.host.create_match("computer", "a")
        with self.assertRaises(th.HostError) as raised:
            self.host.create_match("computer", "b")
        self.assertEqual(raised.exception.code, "busy")
        self.assertEqual(len(self.host.matches), 1)

    def test_one_address_cannot_take_all_tables(self):
        # Red if the per-address limit is missing: one visitor could fill the host.
        self.config.per_address_matches = 2
        self.host.create_match("computer", "same")
        self.host.create_match("friend", "same")
        with self.assertRaises(th.HostError) as raised:
            self.host.create_match("computer", "same")
        self.assertEqual(raised.exception.status, 429)
        self.host.create_match("computer", "other")

    def test_failed_start_leaves_no_table_no_process_no_folder(self):
        # Red if a server that exits during start keeps its table (the host would fill with dead matches).
        broken = self.tmp / "broken"
        broken.write_text("#!/bin/sh\necho boom\nexit 3\n")
        broken.chmod(0o755)
        self.config.server_bin = broken
        with self.assertRaises(th.HostError) as raised:
            self.host.create_match("computer", "a")
        self.assertEqual(raised.exception.code, "start")
        self.assertEqual(self.host.matches, {})
        self.assertEqual(list((self.config.out / "matches").iterdir()), [])

    def test_port_taken_between_check_and_start_is_retried(self):
        # Red if there is no retry: a port race would turn into an error for the visitor.
        (self.config.out / "matches").mkdir(parents=True)
        (self.config.out / "matches/fail_once").write_text("")
        result = self.host.create_match("computer", "a")
        self.assertEqual(len(self.host.matches), 1)
        self.assertTrue(result["url"].startswith("http://127.0.0.1:8080/play.html?"))

    def test_unknown_mode_is_refused_before_any_process_starts(self):
        # Red if a bad mode starts a server.
        with self.assertRaises(th.HostError) as raised:
            self.host.create_match("tournament", "a")
        self.assertEqual(raised.exception.status, 400)
        self.assertEqual(self.host.matches, {})


class ServerConfig(HostCase):
    def record(self, match):
        return json.loads((match.dir / "record.json").read_text())

    def test_computer_mode_starts_at_once_with_the_computer_in_slot_1(self):
        # Red if the modes are swapped: a computer match must not wait in a lobby (the server refuses a
        # public bot with a lobby policy, crates/turts_server/src/main.rs).
        result = self.host.create_match("computer", "a")
        record = self.record(self.match(result["match_id"]))
        self.assertIn("start_policy: Immediate", record["config"])
        self.assertEqual(record["argv"][record["argv"].index("--computer-slot") + 1], "1")
        self.assertIsNone(result["share_url"])

    def test_friend_mode_waits_for_two_ready_humans_and_has_no_computer(self):
        # Red if a friend match has a computer player, or starts before both humans are ready.
        result = self.host.create_match("friend", "a")
        record = self.record(self.match(result["match_id"]))
        self.assertIn("start_policy: AllSeatedReady(countdown_secs: 3)", record["config"])
        self.assertNotIn("--computer-slot", record["argv"])
        self.assertEqual(result["share_url"], result["url"])

    def test_match_runs_in_its_own_folder_with_a_clean_environment(self):
        # Red if the match runs in the launcher folder (private terrain files would collide) or if the
        # environment of the launcher, with its secrets, reaches the match process.
        os.environ["TURTS_HOST_TEST_SECRET"] = "s3cret"
        self.addCleanup(os.environ.pop, "TURTS_HOST_TEST_SECRET", None)
        result = self.host.create_match("computer", "a")
        record = self.record(self.match(result["match_id"]))
        self.assertEqual(Path(record["cwd"]).resolve(), self.match(result["match_id"]).dir.resolve())
        self.assertNotIn("TURTS_HOST_TEST_SECRET", record["env"])

    def test_prefix_routing_puts_the_port_in_the_path_and_uses_wss_behind_https(self):
        # Red if the public address has the wrong prefix, or a page on https gets a ws:// address
        # (the browser blocks mixed content).
        self.config.routing = "prefix"
        self.config.public_origin = "https://play.example.org"
        result = self.host.create_match("computer", "a")
        match = self.match(result["match_id"])
        record = self.record(match)
        self.assertIn(f'public_url: "https://play.example.org/m/{match.token}"', record["config"])
        self.assertIn("server=https%3A%2F%2Fplay.example.org%2Fm%2F" + match.token, result["url"])
        self.assertIn("ws=wss%3A%2F%2Fplay.example.org%2Fw%2F" + match.token + "%2F", result["url"])
        self.assertTrue(result["url"].startswith("https://play.example.org/play.html?"))
        # The server still listens on 127.0.0.1 only.
        self.assertIn(f'http_listen: "127.0.0.1:{match.http_port}"', record["config"])


class Reaper(HostCase):
    config_args = {"idle_minutes": 5, "first_join_minutes": 15, "max_match_minutes": 180}

    def test_a_match_that_nobody_joins_is_stopped_after_the_first_join_time(self):
        # Red if the reaper never stops an empty match (cost), or stops it before the time (a friend is late).
        match = self.match(self.host.create_match("friend", "a")["match_id"])
        self.clock.advance(14 * 60)
        self.host.reap()
        self.assertTrue(self.alive(match))
        self.clock.advance(2 * 60)
        self.host.reap()
        self.assertEqual(self.host.matches, {})
        self.assertFalse(self.alive(match))

    def test_a_connected_match_is_never_stopped_for_idleness(self):
        # Red if the reaper ignores the presence: a running match would be killed under the players.
        match = self.match(self.host.create_match("computer", "a")["match_id"])
        self.set_clients(match.id, 1)
        for _ in range(12):
            self.clock.advance(10 * 60)
            self.host.reap()
        self.assertTrue(self.alive(match))
        self.assertIn(match.id, self.host.matches)

    def test_a_match_is_stopped_after_the_idle_time_when_the_last_client_leaves(self):
        # Red if idle time counts from creation, not from the last client, or the idle time is ignored.
        match = self.match(self.host.create_match("computer", "a")["match_id"])
        self.set_clients(match.id, 2)
        self.clock.advance(60 * 60)
        self.host.reap()
        self.set_clients(match.id, 0)
        self.clock.advance(60)
        self.host.reap()
        self.clock.advance(4 * 60)
        self.host.reap()
        self.assertTrue(self.alive(match), "4 minutes after the last client left: still inside the idle time")
        self.clock.advance(2 * 60)
        self.host.reap()
        self.assertEqual(self.host.matches, {})
        self.assertFalse(self.alive(match))

    def test_a_client_in_the_lobby_counts_as_connected_before_it_has_a_session(self):
        # Red if only the session file counts: two friends who wait in the lobby (no session yet,
        # traced run) would lose their match after the first-join time.
        match = self.match(self.host.create_match("friend", "a")["match_id"])
        client = socket.create_connection(("127.0.0.1", match.ws_port))
        self.addCleanup(client.close)
        time.sleep(0.2)
        self.clock.advance(40 * 60)
        self.host.reap()
        self.assertTrue(self.alive(match))
        self.assertTrue(match.ever_connected)
        client.close()
        time.sleep(0.2)
        self.clock.advance(60)
        self.host.reap()
        self.clock.advance(6 * 60)
        self.host.reap()
        self.assertEqual(self.host.matches, {}, "the match ends after the idle time when the client is gone")

    def test_a_returning_client_resets_the_idle_time(self):
        # Red if a reconnect (same identity gets its slot back) does not keep the match.
        match = self.match(self.host.create_match("computer", "a")["match_id"])
        self.set_clients(match.id, 1)
        self.host.reap()
        self.set_clients(match.id, 0)
        self.clock.advance(4 * 60)
        self.host.reap()
        self.set_clients(match.id, 1)
        self.clock.advance(60)
        self.host.reap()
        self.set_clients(match.id, 0)
        self.clock.advance(4 * 60)
        self.host.reap()
        self.assertTrue(self.alive(match))

    def test_the_longest_match_time_stops_even_a_connected_match(self):
        # Red if there is no upper bound: a client that never leaves would hold a table forever.
        match = self.match(self.host.create_match("computer", "a")["match_id"])
        for _ in range(19):
            self.set_clients(match.id, 1)
            self.clock.advance(10 * 60)
            self.host.reap()
        self.assertEqual(self.host.matches, {})
        self.assertFalse(self.alive(match))

    def test_a_server_that_exited_frees_its_table(self):
        # Red if a crashed match server keeps its table.
        match = self.match(self.host.create_match("computer", "a")["match_id"])
        os.killpg(match.process.pid, signal.SIGKILL)
        match.process.wait()
        self.host.reap()
        self.assertEqual(self.host.matches, {})

    def test_a_stopped_match_deletes_its_folder_unless_kept(self):
        # Red if match folders (with private terrain data) pile up on the disk.
        match = self.match(self.host.create_match("computer", "a")["match_id"])
        self.assertTrue(match.dir.is_dir())
        self.host._stop(match, "test")
        self.assertFalse(match.dir.exists())

    def test_the_sessions_reader(self):
        # Red if the reader takes the first checkpoint instead of the newest, miscounts, or fails on a cut line.
        path = self.tmp / "s.jsonl"
        self.assertIsNone(th.active_sessions(path))
        lines = [json.dumps({"event": "boot_start"}),
                 json.dumps({"event": "owner_checkpoint", "active_epochs": [1, 2]}),
                 json.dumps({"event": "session_removed"}),
                 json.dumps({"event": "owner_checkpoint", "active_epochs": [1]})]
        path.write_text("\n".join(lines) + "\n")
        self.assertEqual(th.active_sessions(path), 1)
        path.write_text("\n".join(lines[:2]) + "\n")
        self.assertEqual(th.active_sessions(path), 2)
        path.write_text('{"event": "owner_checkpoint", "active_e')  # a cut line only
        self.assertIsNone(th.active_sessions(path))
        # A file larger than the tail: the first line is cut, the newest checkpoint still reads.
        path.write_text("x" * 5000 + "\n" + lines[1] + "\n")
        self.assertEqual(th.active_sessions(path, tail_bytes=300), 2)


def spawn_bystander(argv):
    return subprocess.Popen(argv, start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class Ownership(HostCase):
    def test_close_stops_only_the_processes_that_the_launcher_started(self):
        # Red if close() kills by name or pattern (pkill): a copy of the same server that another
        # operator or another launcher runs must survive.
        started = [self.match(self.host.create_match("computer", f"a{i}")["match_id"]) for i in range(3)]
        other_dir = self.tmp / "foreign"
        other_dir.mkdir()
        (other_dir / "server.ron").write_text(
            f'http_listen: "127.0.0.1:{BASE + 40}"\nws_listen: "127.0.0.1:{BASE + 1040}"\n')
        foreign = subprocess.Popen([str(self.config.server_bin), str(other_dir / "server.ron")], cwd=other_dir,
                                   start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        sleeper = spawn_bystander(["sleep", "300"])
        self.addCleanup(lambda: (foreign.kill(), sleeper.kill(), foreign.wait(), sleeper.wait()))
        time.sleep(0.5)
        self.host.close()
        for match in started:
            self.assertFalse(self.alive(match))
        self.assertIsNone(foreign.poll(), "a server of another operator was stopped")
        self.assertIsNone(sleeper.poll())
        with self.assertRaises(th.HostError):
            self.host.create_match("computer", "late")  # a closing host starts nothing

    def test_stale_servers_of_an_earlier_run_are_stopped_but_a_reused_pid_is_not(self):
        # Red if the stale reaper trusts the pid file alone: it would kill an unrelated process
        # that got the pid by reuse.
        root = self.config.out / "matches"
        stale_dir, reused_dir = root / "stale", root / "reused"
        for directory in (stale_dir, reused_dir):
            directory.mkdir(parents=True)
        (stale_dir / "server.ron").write_text(
            f'http_listen: "127.0.0.1:{BASE + 41}"\nws_listen: "127.0.0.1:{BASE + 1041}"\n')
        stale = subprocess.Popen([str(self.config.server_bin), str(stale_dir / "server.ron")], cwd=stale_dir,
                                 start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        innocent = spawn_bystander(["sleep", "300"])
        self.addCleanup(lambda: (stale.kill(), innocent.kill(), stale.wait(), innocent.wait()))
        (stale_dir / "server.pid").write_text(f"{stale.pid}\n")
        (reused_dir / "server.pid").write_text(f"{innocent.pid}\n")
        time.sleep(0.5)
        stopped = self.host.reap_stale()
        self.assertEqual(stopped, [stale.pid])
        stale.wait(timeout=5)
        self.assertIsNone(innocent.poll())
        self.assertEqual(list(root.iterdir()), [])


class HttpCase(HostCase):
    """A launcher that also answers HTTP on a free local port."""

    config_args = {"rate_per_minute": 100, "max_matches": 8, "per_address_matches": 20}

    def setUp(self):
        super().setUp()
        self.start_http()

    def start_http(self):
        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), th.make_handler(self.host))
        self.httpd.daemon_threads = True
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.addCleanup(self.httpd.server_close)
        self.addCleanup(self.httpd.shutdown)
        self.base = f"http://127.0.0.1:{self.httpd.server_address[1]}"

    def request(self, path, method="GET", body=None, headers=None):
        request = urllib.request.Request(self.base + path, data=body, method=method, headers=headers or {})
        try:
            with urllib.request.urlopen(request, timeout=20) as response:
                return response.status, dict(response.headers), response.read()
        except urllib.error.HTTPError as error:
            return error.code, dict(error.headers), error.read()

    def post(self, value, headers=None):
        data = value if isinstance(value, bytes) else json.dumps(value).encode()
        merged = {"Content-Type": "application/json", **(headers or {})}
        return self.request("/api/match", "POST", data, merged)


class Http(HttpCase):
    def test_landing_page_has_both_buttons_and_the_webgpu_check(self):
        # Red if the real landing page lacks a button or the WebGPU check (a visitor without WebGPU
        # would start a match and see a black page).
        self.config.landing = ROOT / "scripts/host/landing.html"
        status, headers, body = self.request("/")
        text = body.decode()
        self.assertEqual(status, 200)
        for needle in ("Play against the computer", "Play with a friend", "navigator.gpu", "requestAdapter",
                       "WebGPU"):
            self.assertIn(needle, text)
        self.assertEqual(headers["Cache-Control"], "no-store")

    def test_post_computer_returns_a_play_url_whose_server_answers(self):
        # Red if the launcher answers before the match server runs: the first fetch of the browser would fail.
        status, _, body = self.post({"mode": "computer"})
        self.assertEqual(status, 201)
        result = json.loads(body)
        self.assertRegex(result["url"], r"^http://127\.0\.0\.1:\d+/play\.html\?server=")
        match = self.match(result["match_id"])
        self.assertTrue(th.Host._advertised(match.http_port))

    def test_bad_requests_are_refused_and_start_nothing(self):
        # Red if a bad mode, a form post (cross-site CSRF), or a large body can start or stall a match.
        self.assertEqual(self.post({"mode": "x"})[0], 400)
        self.assertEqual(self.post({"nomode": 1})[0], 400)
        self.assertEqual(self.post(b"not json")[0], 400)
        self.assertEqual(self.post(b"[1]")[0], 400)
        self.assertEqual(self.request("/api/match", "POST", b"mode=computer",
                                      {"Content-Type": "application/x-www-form-urlencoded"})[0], 415)
        self.assertEqual(self.post(b"{" + b" " * 2000 + b"}")[0], 413)
        self.assertEqual(self.request("/api/match", "GET")[0], 404)
        self.assertEqual(self.host.matches, {})

    def test_busy_answer_over_http_is_503_with_the_plain_message(self):
        # Red if "all tables are busy" is not shown to the visitor as a clear answer.
        self.config.max_matches = 1
        self.assertEqual(self.post({"mode": "computer"})[0], 201)
        status, headers, body = self.post({"mode": "friend"}, {"X-Forwarded-For": "9.9.9.9"})
        self.assertEqual(status, 503)
        self.assertIn("All tables are busy", json.loads(body)["error"]["message"])
        self.assertIn("Retry-After", headers)

    def test_rate_limit_for_each_address_and_a_spoofed_header_does_not_help(self):
        # Red if the limit is missing, is shared by all addresses, or trusts X-Forwarded-For when the
        # launcher is not behind a proxy (anyone could pick a new "address" for each request).
        self.host.limiter.limit = 6
        codes = [self.post({"mode": "x"}, {"X-Forwarded-For": f"1.2.3.{i}"})[0] for i in range(7)]
        self.assertEqual(codes[:6], [400] * 6)
        self.assertEqual(codes[6], 429, "the 7th request in one minute must be refused")
        status, headers, _ = self.post({"mode": "x"}, {"X-Forwarded-For": "7.7.7.7"})
        self.assertEqual(status, 429)
        self.assertGreater(int(headers["Retry-After"]), 0)
        self.clock.advance(61)
        self.assertEqual(self.post({"mode": "x"})[0], 400, "the window has passed")

    def test_behind_a_proxy_each_forwarded_address_has_its_own_limit(self):
        # Red if all visitors behind the proxy share one bucket (the proxy address): one visitor
        # would lock out the others.
        self.config.trust_forwarded = True
        self.host.limiter.limit = 6
        for _ in range(6):
            self.assertEqual(self.post({"mode": "x"}, {"X-Forwarded-For": "5.5.5.5"})[0], 400)
        self.assertEqual(self.post({"mode": "x"}, {"X-Forwarded-For": "5.5.5.5"})[0], 429)
        self.assertEqual(self.post({"mode": "x"}, {"X-Forwarded-For": "6.6.6.6"})[0], 400)
        # The last entry is the one that our proxy added; an earlier entry is client-controlled.
        self.assertEqual(self.post({"mode": "x"}, {"X-Forwarded-For": "8.8.8.8, 5.5.5.5"})[0], 429)

    def test_play_page_is_the_client_page_plus_the_play_again_link(self):
        # Red if the player has no way back after Victory or Defeat.
        status, _, body = self.request("/play.html")
        self.assertEqual(status, 200)
        self.assertIn(b'<script src="/__host/after.js"></script></body>', body)
        status, _, js = self.request("/__host/after.js")
        self.assertIn(b"Victory", js)

    def test_static_files_gzip_types_and_no_path_escape(self):
        # Red if a path escapes the client folder (a read of any file of the computer), if gzip is
        # served to a client that did not ask, or if wasm gets a wrong type (the browser refuses it).
        dist = self.config.dist
        (dist / "game.wasm").write_bytes(b"\0asm" + b"a" * 5000)
        (dist / "game.wasm.gz").write_bytes(gzip.compress(b"\0asm" + b"a" * 5000))
        (self.tmp / "secret.txt").write_text("secret")
        status, headers, body = self.request("/game.wasm", headers={"Accept-Encoding": "gzip"})
        self.assertEqual((status, headers["Content-Encoding"], headers["Content-Type"]),
                         (200, "gzip", "application/wasm"))
        self.assertEqual(gzip.decompress(body), b"\0asm" + b"a" * 5000)
        status, headers, body = self.request("/game.wasm", headers={"Accept-Encoding": "identity"})
        self.assertNotIn("Content-Encoding", headers)
        self.assertEqual(body, b"\0asm" + b"a" * 5000)
        status, headers, body = self.request("/game.wasm", headers={"Accept-Encoding": "gzip;q=0"})
        self.assertNotIn("Content-Encoding", headers)
        for path in ("/../secret.txt", "/%2e%2e/secret.txt", "/..%2fsecret.txt", "//etc/passwd", "/nope",
                     "/dist/../../secret.txt"):
            self.assertEqual(self.request(path)[0], 404, path)
        raw_status = subprocess.run(["curl", "-s", "-o", "/dev/null", "-w", "%{http_code}", "--path-as-is",
                                     self.base + "/../secret.txt"], capture_output=True, text=True).stdout
        self.assertEqual(raw_status, "404")


class LobbyOptions(HttpCase):
    """API 0.2.27, G1: the lobby options of a package reach the landing page and the match server."""

    def setUp(self):
        super().setUp()
        import tarfile
        package = self.tmp / "showcase.tar"
        with tarfile.open(package, "w") as archive:
            for name in ("manifest.ron", "match.ron"):
                archive.add(ROOT / "mods/showcase_factions" / name, arcname=name)
        self.game = th.Game("showcase", "Showcase", "Factions.", package)
        self.config.games = [self.game]
        self.config.game_by_name = {"showcase": self.game}

    def test_the_options_of_the_package_are_read_from_its_match_file(self):
        # Red if the reader cannot parse match.ron: the landing page would show no choice for a game that has one.
        self.assertEqual(self.game.options, [{
            "key": "faction", "label": "Faction", "default": "builders", "distinct": False,
            "choices": [{"key": "builders", "label": "Builders"}, {"key": "rushers", "label": "Rushers"}]}])
        self.assertEqual(self.game.public()["options"], self.game.options)
        self.assertEqual(th.package_options(self.tmp / "pack/skirmish.tar"), [], "a file that is not a package gives none")

    def test_a_computer_match_passes_the_picks_to_the_server_as_slot_options(self):
        # Red if the host drops the picks: the player would get the default side, whatever the page showed.
        status, _, body = self.post({"mode": "computer", "game": "showcase", "options": {
            "you": {"faction": "rushers"}, "computer": {"faction": "builders"}}})
        self.assertEqual(status, 201, body)
        match = self.match(json.loads(body)["match_id"])
        argv = json.loads((match.dir / "record.json").read_text())["argv"]
        picks = [argv[i + 1] for i, text in enumerate(argv) if text == "--slot-option"]
        self.assertEqual(picks, ["0,faction,rushers", "1,faction,builders"])
        self.assertEqual(argv[argv.index("--computer-slot") + 1], "1")

    def test_no_picks_pass_no_slot_option(self):
        # Red if the host invents a pick: a package with no pick must keep its own defaults.
        status, _, body = self.post({"mode": "computer", "game": "showcase"})
        self.assertEqual(status, 201, body)
        argv = json.loads((self.match(json.loads(body)["match_id"]).dir / "record.json").read_text())["argv"]
        self.assertNotIn("--slot-option", argv)

    def test_a_pick_that_the_package_does_not_have_is_refused_and_starts_nothing(self):
        # Red if a typo or a made-up choice reaches the server command line.
        for options in ({"you": {"faction": "pirates"}}, {"you": {"side": "rushers"}}, {"me": {}}, "rushers"):
            status, _, body = self.post({"mode": "computer", "game": "showcase", "options": options})
            self.assertEqual(status, 400, options)
            self.assertEqual(json.loads(body)["error"]["code"], "bad_options")
        self.assertEqual(self.host.matches, {})

    def test_a_friend_match_has_no_picks_in_the_call(self):
        # Red if the host accepts picks for a match that two people pick in the lobby: the picks would be lost.
        status, _, body = self.post({"mode": "friend", "game": "showcase", "options": {"you": {"faction": "rushers"}}})
        self.assertEqual(status, 400, body)
        self.assertEqual(self.host.matches, {})

    def test_a_mirror_is_refused_only_when_the_option_is_distinct(self):
        # Red if the host lets both sides take one choice of a distinct option: the server would refuse to start.
        same = {"you": {"faction": "rushers"}, "computer": {"faction": "rushers"}}
        self.assertEqual(self.post({"mode": "computer", "game": "showcase", "options": same})[0], 201)
        self.game.options[0]["distinct"] = True
        status, _, body = self.post({"mode": "computer", "game": "showcase", "options": same})
        self.assertEqual(status, 400, body)

    def test_the_landing_page_shows_the_choices_and_sends_them(self):
        # Red if the page has no selects for the options or does not put them in the request.
        text = (ROOT / "scripts/host/landing.html").read_text()
        for needle in ("game.options", "select.dataset.option", "body.options = options", "'computer'"):
            self.assertIn(needle, text)
        # Red if a change of a selector does not go through the rule that landing_picks.js checks.
        self.assertIn("choose(option, picks, touched, who, select.value)", text)
        self.assertIn("startPicks(option, picks)", text)

    def test_the_computer_starts_on_the_other_choice_and_follows_until_touched(self):
        # Red if, with two choices, the default match is a mirror, or the computer does not follow the
        # player, or it follows after a person set it, or a game with more choices changes (tests/host/landing_picks.js).
        node = shutil.which("node")
        self.assertIsNotNone(node, "node is needed to run the rule of the landing page")
        done = subprocess.run([node, str(ROOT / "tests/host/landing_picks.js")], capture_output=True, text=True, timeout=60)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)


class MatchEnd(HttpCase):
    """A match with a result: the server exits by itself, the table is freed, and the page can ask the host."""

    def make(self, mode="computer", owner="a"):
        result = self.host.create_match(mode, owner)
        match = self.match(result["match_id"])
        return match, result

    def finish(self, match):
        """What turts_server does at the end of a match: write the result, then exit after a short delay."""
        (match.dir / "stats.json").write_text(json.dumps({"match_state": "over", "match_end_tick": 7}))
        match.process.wait(timeout=10)

    def info(self, match):
        return self.request(f"/api/match/{match.token}")

    def test_every_match_server_is_started_to_exit_at_the_match_end(self):
        # Red if the launcher does not pass --exit-at-match-end: the server of a finished match would
        # run until the idle time (5 minutes) and hold its table.
        for mode in ("computer", "friend"):
            match, _ = self.make(mode, mode)
            record = json.loads((match.dir / "record.json").read_text())
            self.assertIn("--exit-at-match-end", record["argv"], mode)

    def test_a_result_ends_the_server_and_the_reaper_frees_the_table_but_the_page_can_still_ask(self):
        # Red if the table stays after the server exited, if the page cannot learn that the match is over
        # (after the table is gone), or if the token of the ended match still routes.
        match, result = self.make()
        token = match.token
        status, _, body = self.info(match)
        self.assertEqual((status, json.loads(body)["state"]), (200, "running"))
        self.finish(match)
        status, _, body = self.info(match)  # the result is in stats.json; the host has not reaped yet
        self.assertEqual(json.loads(body)["state"], "over")
        self.host.reap()
        self.assertEqual(self.host.matches, {}, "the table is free")
        self.assertFalse(match.dir.exists(), "the folder is gone")
        status, _, body = self.request(f"/api/match/{token}")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body), {"state": "over", "game": "skirmish", "mode": "computer"})
        self.assertIsNone(self.host.resolve("m", token), "an ended match never routes")
        self.assertEqual(self.host.status()["free"], self.config.max_matches)

    def test_a_server_that_was_stopped_with_no_result_is_reported_as_stopped(self):
        # Red if a crash is reported as "over" (the page would say the match ended well) or as "running".
        match, _ = self.make()
        os.killpg(match.process.pid, signal.SIGKILL)
        match.process.wait()
        self.host.reap()
        status, _, body = self.request(f"/api/match/{match.token}")
        self.assertEqual((status, json.loads(body)["state"]), (200, "stopped"))

    def test_only_the_exact_token_can_ask_about_a_match(self):
        # Red if the match id, a port, a short or altered token answers: a stranger could read the state.
        match, _ = self.make()
        token = match.token
        for bad in (match.id, str(match.http_port), token[:-1], token[:-1] + ("A" if token[-1] != "A" else "B"),
                    token + "A", "x" * 32, "", "../" + token):
            self.assertEqual(self.request(f"/api/match/{bad}")[0], 404, bad)
        self.assertEqual(self.request(f"/api/match/{token}")[0], 200)
        self.finish(match)
        self.host.reap()
        # The changed last character must differ from the real one (a token that ends in "A" made this line
        # ask with the real token: 1 run in 64 failed with 200).
        altered = token[:-1] + ("A" if token[-1] != "A" else "B")
        self.assertEqual(self.request(f"/api/match/{altered}")[0], 404)

    def test_the_record_of_an_ended_match_is_kept_for_a_while_only(self):
        # Red if the records pile up for ever (memory), or vanish at once (the page could not show its buttons).
        match, _ = self.make()
        self.finish(match)
        self.host.reap()
        self.assertEqual(self.info(match)[0], 200)
        self.clock.advance(self.config.finished_keep_seconds + 1)
        later, _ = self.make(owner="b")
        self.finish(later)
        self.host.reap()
        self.assertEqual(self.info(match)[0], 404)
        self.assertEqual(self.info(later)[0], 200)

    def test_play_again_gives_two_friends_the_same_new_match_with_the_same_game_and_mode(self):
        # Red if "Play again" starts one match for each friend (they could not meet), uses another mode or
        # game, or starts a match when the old one still runs.
        match, _ = self.make("friend", "first")
        status, _, body = self.post({"again": match.token})
        self.assertEqual((status, json.loads(body)["error"]["code"]), (409, "match_running"))
        self.finish(match)
        self.host.reap()
        status, _, body = self.post({"again": match.token, "mode": "computer"}, {"X-Forwarded-For": "1.1.1.1"})
        self.assertEqual(status, 201, body)
        first = json.loads(body)
        self.assertEqual((first["mode"], first["game"]), ("friend", "skirmish"), "the mode of the old match")
        self.assertEqual(first["share_url"], first["url"])
        self.assertNotIn(match.token, first["url"])
        # The second friend, from another address, asks with the same old token.
        self.host.limiter.limit = 100
        status, _, body = self.post({"again": match.token}, {"X-Forwarded-For": "2.2.2.2"})
        self.assertEqual(status, 201, body)
        self.assertEqual(json.loads(body)["match_id"], first["match_id"], "the same new match")
        self.assertEqual(len(self.host.matches), 1)
        # The new match has its own token: asking again about it runs into "still running".
        new = self.match(first["match_id"])
        self.assertNotEqual(new.token, match.token)
        self.assertEqual(self.post({"again": new.token})[0], 409)

    def test_play_again_refuses_an_unknown_or_malformed_token(self):
        # Red if any string starts a match: "Play again" is for the players of an ended match only.
        self.assertEqual(self.post({"again": "x" * 32})[0], 404)
        self.assertEqual(self.post({"again": "short"})[0], 400)
        self.assertEqual(self.post({"again": 7})[0], 400)
        self.assertEqual(self.post({"again": "../../etc/passwd"})[0], 400)
        self.assertEqual(self.host.matches, {})

    def test_play_again_works_after_the_old_match_is_gone_and_starts_a_new_one_if_the_first_ended(self):
        # Red if the old record is needed in the table: the reaper has already removed the old match.
        match, _ = self.make("computer", "a")
        self.finish(match)
        self.host.reap()
        self.assertEqual(self.host.matches, {})
        status, _, body = self.post({"again": match.token})
        self.assertEqual(status, 201, body)
        first = json.loads(body)
        self.assertEqual(first["mode"], "computer")
        # That new match ends too, and a later "Play again" on the OLD token makes a fresh one.
        self.finish(self.match(first["match_id"]))
        self.host.reap()
        status, _, body = self.post({"again": match.token})
        self.assertEqual(status, 201, body)
        self.assertNotEqual(json.loads(body)["match_id"], first["match_id"])

    def test_the_play_address_carries_the_token_and_the_page_script_uses_it(self):
        # Red if the page cannot learn its match (no "match" in the address), or the buttons are missing,
        # or "Play again" does not send the old token, or "Back to games" does not go to the landing page.
        match, result = self.make()
        query = dict(part.split("=", 1) for part in result["url"].split("?", 1)[1].split("&"))
        self.assertEqual(query["match"], match.token)
        status, _, js = self.request("/__host/after.js")
        text = js.decode()
        for needle in ("Play again", "Back to games", "'/api/match/'", "again: known", "get('match')",
                       "data.state !== 'running'", "href = '/'"):
            self.assertIn(needle, text)
        # Red if the buttons are on the screen before the result: they would cover the Ready button of the
        # lobby (found in the first real run: a click on Ready left the game). An inline display value beats the
        # hidden attribute, so the box must start with display:none and show with display = 'flex'.
        self.assertIn("display:none", text)
        self.assertIn("box.style.display = 'flex'", text)
        self.assertNotIn("display:flex", text)
        self.assertNotIn("box.hidden", text)

    def test_the_grace_time_reaches_server_ron_only_when_the_operator_sets_it(self):
        # Red if the option is lost (the default of the server then applies without a word) or written
        # when nobody set it (a wrong key would stop every server).
        match, _ = self.make()
        self.assertNotIn("disconnect_grace_secs", (match.dir / "record.json").read_text())
        self.config.disconnect_grace_secs = 12
        later, _ = self.make(owner="b")
        self.assertIn("disconnect_grace_secs: 12,", json.loads((later.dir / "record.json").read_text())["config"])
        args = th.parse_args(["--prepared", str(self.tmp), "--disconnect-grace-secs", "9"])
        self.assertEqual(args.disconnect_grace_secs, 9)


class TokenRouting(HttpCase):
    """The public address of a match holds a secret token. The proxy asks the launcher which port it is."""

    config_args = {"rate_per_minute": 100, "max_matches": 8, "per_address_matches": 20, "port_count": 1}

    def make(self, mode="computer", owner="a"):
        self.config.routing = "prefix"
        self.config.public_origin = "https://play.example.org"
        result = self.host.create_match(mode, owner)
        return self.match(result["match_id"]), result

    def test_only_the_exact_token_routes_and_every_other_token_is_refused(self):
        # Red if any token other than the exact one is accepted: a prefix compare, a compare of the first
        # characters only, a port number, the match id, or "no token check" would let a stranger join.
        match, _ = self.make()
        token = match.token
        self.assertEqual(self.host.resolve("m", token), match.http_port)
        self.assertEqual(self.host.resolve("w", token), match.ws_port)
        wrong = [token[:-1], token[:-1] + ("A" if token[-1] != "A" else "B"), token + "A", token[1:], "",
                 "x" * len(token), str(match.http_port), str(match.ws_port), match.id, token.lower() + "!",
                 token[:22], token + "/", "../" + token, None, 12345, b"bytes"]
        for position in range(len(token)):  # one character wrong, at each position
            flipped = "A" if token[position] != "A" else "B"
            wrong.append(token[:position] + flipped + token[position + 1:])
        for bad in wrong:
            for kind in ("m", "w"):
                self.assertIsNone(self.host.resolve(kind, bad), (kind, bad))
        self.assertIsNone(self.host.resolve("x", token), "an unknown kind")
        self.assertIsNone(self.host.resolve(None, token))
        # The same through the HTTP path that the proxy uses.
        status, headers, _ = self.request(f"/__auth/m/{token}")
        self.assertEqual((status, headers["X-Turts-Port"]), (200, str(match.http_port)))
        status, headers, _ = self.request(f"/__auth/w/{token}")
        self.assertEqual((status, headers["X-Turts-Port"]), (200, str(match.ws_port)))
        self.assertEqual(headers["Cache-Control"], "no-store")
        last = "A" if token[-1] != "A" else "B"  # never the real last character
        for path in (f"/__auth/m/{token[:-1]}{last}", f"/__auth/m/{match.http_port}", "/__auth/m/", "/__auth/m",
                     "/__auth/", "/__auth", f"/__auth/q/{token}", f"/__auth/m/{token}/extra", f"/__auth/m//{token}"):
            status, headers, _ = self.request(path)
            self.assertEqual(status, 404, path)
            self.assertNotIn("X-Turts-Port", headers, path)

    def test_the_token_of_an_ended_match_never_routes_again_even_when_its_ports_are_reused(self):
        # Red if a token outlives its match: a stale token -> port map would route a stranger, who kept an
        # old link, into the next match that gets the same ports (port_count is 1, so the ports are reused).
        first, _ = self.make()
        old = first.token
        old_port = first.http_port
        self.assertEqual(self.host.resolve("m", old), old_port)  # the proxy asks while the match lives
        self.assertEqual(self.host.resolve("w", old), first.ws_port)
        self.assertEqual(self.request(f"/__auth/m/{old}")[0], 200)
        self.host._stop(first, "test")
        self.assertIsNone(self.host.resolve("m", old))
        self.assertEqual(self.request(f"/__auth/m/{old}")[0], 404)
        second, _ = self.make(owner="b")
        self.assertEqual(second.http_port, old_port, "the test needs the same ports")
        self.assertNotEqual(second.token, old)
        self.assertIsNone(self.host.resolve("m", old))
        self.assertIsNone(self.host.resolve("w", old))
        self.assertEqual(self.request(f"/__auth/w/{old}")[0], 404)
        self.assertEqual(self.host.resolve("m", second.token), old_port)

    def test_a_match_that_stopped_but_is_not_reaped_yet_does_not_route(self):
        # Red if resolve trusts the table alone: after a crash the proxy would send visitors to a dead port
        # (or to another program that took it) until the reaper pass.
        match, _ = self.make()
        os.killpg(match.process.pid, signal.SIGKILL)
        match.process.wait()
        self.assertIn(match.id, self.host.matches)
        self.assertIsNone(self.host.resolve("m", match.token))

    def test_a_match_that_is_still_starting_does_not_route(self):
        # Red if a token routes before the server answers.
        match, _ = self.make()
        match.ready = False
        self.assertIsNone(self.host.resolve("m", match.token))

    def test_the_token_is_long_random_unique_and_the_only_selector_in_the_public_address(self):
        # Red if the token is short (guessable), repeats, or the port is still in the public address.
        self.config.port_count = 20
        self.config.max_matches = 8
        tokens = set()
        for i in range(6):
            match, result = self.make(owner=f"o{i}")
            self.assertRegex(match.token, r"^[A-Za-z0-9_-]{32}$")  # 24 random bytes, 192 bits
            tokens.add(match.token)
            query = dict(part.split("=", 1) for part in result["url"].split("?", 1)[1].split("&"))
            server = urllib.parse.unquote(query["server"])
            ws = urllib.parse.unquote(query["ws"])
            self.assertEqual(server, f"https://play.example.org/m/{match.token}")
            self.assertEqual(ws, f"wss://play.example.org/w/{match.token}/")
            self.assertNotIn(f"/m/{match.http_port}", server)
            self.assertNotIn(str(match.ws_port) + "/", ws)
        self.assertEqual(len(tokens), 6)

    def test_the_proxy_file_asks_the_launcher_and_names_no_port(self):
        # Red if the Caddyfile routes by a port in the path again, drops the check with the launcher,
        # lets a visitor reach the auth path, or deletes the port header after the check (Caddy runs
        # request_header after forward_auth, which made every valid token a 502 in the first run).
        text = (ROOT / "scripts/host/Caddyfile").read_text()
        code = "\n".join(line for line in text.splitlines() if not line.strip().startswith("#"))
        self.assertEqual(code.count("forward_auth"), 2)
        self.assertEqual(code.count("copy_headers X-Turts-Port"), 2)
        self.assertIn("uri /__auth/m/{re.match.1}", code)
        self.assertIn("uri /__auth/w/{re.ws.1}", code)
        self.assertNotIn("request_header", code)
        self.assertRegex(code, r"@internal path /__auth /__auth/\*\s+handle @internal \{\s+respond 404")
        self.assertNotRegex(code, r"2[12]0[0-9]{2}", "no match port range in the proxy file")
        self.assertNotIn("re.match.1}\n", code.split("reverse_proxy", 1)[1].split("\n")[0])

    def test_the_proxy_expressions_accept_exactly_token_shaped_paths(self):
        # Red if the regular expression is wider than a token (a port number or a short word would reach
        # the check), or narrower than the tokens that the launcher makes.
        text = (ROOT / "scripts/host/Caddyfile").read_text()
        found = dict(re.findall(r"path_regexp (\w+) (\S+)", text))
        http_re, ws_re = re.compile(found["match"]), re.compile(found["ws"])
        import secrets
        for _ in range(300):
            token = secrets.token_urlsafe(th.TOKEN_BITS_BYTES)
            self.assertTrue(http_re.match(f"/m/{token}/advertisement.json"), token)
            self.assertTrue(ws_re.match(f"/w/{token}/"), token)
        for path in ("/m/21005/a", "/m/short/a", "/m/" + "a" * 21 + "/a", "/m/" + "a" * 65 + "/a", "/m/" + "a" * 32,
                     "/m//a", "/m/" + "a" * 31 + ".x/a", "/x/m/" + "a" * 32 + "/a", "/m/" + "a" * 32 + "x"):
            self.assertFalse(http_re.match(path), path)
            self.assertFalse(ws_re.match(path.replace("/m/", "/w/", 1)), path)


class Games(HttpCase):
    """The launcher takes a list of games. Each has a name, a title, a description and a package."""

    def setUp(self):
        super().setUp()
        for name in ("one", "two"):
            (self.tmp / "pack" / f"{name}.tar").write_bytes(b"x" * 10)
        self.config.games = [th.Game("one", "Game One", "The first game.", self.tmp / "pack/one.tar"),
                             th.Game("two", "Game Two", "The second game.", self.tmp / "pack/two.tar")]
        self.config.game_by_name = {game.name: game for game in self.config.games}

    def test_each_game_starts_its_own_package(self):
        # Red if every match gets the first package, or the response names the wrong game.
        for name in ("one", "two"):
            status, _, body = self.post({"mode": "computer", "game": name})
            self.assertEqual(status, 201, body)
            result = json.loads(body)
            self.assertEqual(result["game"], name)
            record = json.loads((self.match(result["match_id"]).dir / "record.json").read_text())
            self.assertIn(f'game_package: "{self.tmp}/pack/{name}.tar"', record["config"])

    def test_an_unknown_or_missing_game_is_a_400_and_starts_nothing(self):
        # Red if an unknown game falls back to another game, or is a 500, or a missing name picks a game
        # when several exist.
        for body in ({"mode": "computer", "game": "nope"}, {"mode": "computer", "game": ""},
                     {"mode": "computer", "game": 7}, {"mode": "computer", "game": ["one"]},
                     {"mode": "computer", "game": "../one"}, {"mode": "computer"}):
            status, _, raw = self.post(body)
            self.assertEqual(status, 400, body)
            self.assertIn(json.loads(raw)["error"]["code"], ("unknown_game", "game_required"))
        self.assertEqual(self.host.matches, {})

    def test_one_game_may_be_left_out_of_the_request(self):
        # Red if the single default game stops working without a "game" field.
        self.config.games = self.config.games[:1]
        self.config.game_by_name = {"one": self.config.games[0]}
        status, _, body = self.post({"mode": "friend"})
        self.assertEqual(status, 201)
        self.assertEqual(json.loads(body)["game"], "one")

    def test_the_list_of_games_shows_texts_and_never_a_path(self):
        # Red if the package path of the server (private) reaches the landing page.
        status, _, body = self.request("/api/games")
        self.assertEqual(status, 200)
        games = json.loads(body)["games"]
        self.assertEqual([g["name"] for g in games], ["one", "two"])
        self.assertEqual(games[0], {"name": "one", "title": "Game One", "description": "The first game.", "options": []})
        self.assertNotIn(str(self.tmp), body.decode())
        self.assertNotIn("package", body.decode())

    def test_game_values_are_checked_and_the_command_line_builds_the_list(self):
        # Red if a bad name (path characters, upper case) is accepted: the name is used in the API only,
        # but a name must stay a plain word. Also red if the repeated --game option is lost.
        for bad in ("", "One", "a/b", "../x", "x" * 33, "-x", "a b"):
            with self.assertRaises(ValueError, msg=bad):
                th.Game(bad, "T", "D", "p.tar")
        with self.assertRaises(ValueError):
            th.Game("ok", " ", "D", "p.tar")
        argv = ["--prepared", str(self.tmp), "--game", "one", "One", "First.", "a.tar",
                "--game", "two", "Two", "Second.", "b.tar"]
        args = th.parse_args(argv)
        self.assertEqual([g.name for g in args.games], ["one", "two"])
        self.assertEqual(args.games[1].package.name, "b.tar")
        with self.assertRaises(SystemExit):  # two games with one name
            th.parse_args(["--prepared", str(self.tmp), "--game", "one", "A", "a", "a.tar",
                           "--game", "one", "B", "b", "b.tar"])
        self.assertEqual([g.name for g in th.Config(self.tmp, self.tmp / "o").games], ["skirmish"])

    def test_an_empty_title_takes_the_title_of_the_package_manifest(self):
        # Red if the host ignores the manifest `title` (API 0.2.22: the card then shows the game name), if a
        # title that the operator writes does not win, or if a commented-out title is read.
        import io
        import tarfile

        def package(name, manifest):
            path = self.tmp / f"{name}.tar"
            data = manifest.encode()
            with tarfile.open(path, "w") as archive:
                info = tarfile.TarInfo("manifest.ron")
                info.size = len(data)
                archive.addfile(info, io.BytesIO(data))
            return path

        titled = package("titled", '(id: "holdfast", title: "Holdfast: the \\"siege\\"", version: "0.1.0")')
        commented = package("commented", '(id: "x",\n // title: "Old name"\n version: "0.1.0")')
        plain = package("plain", '(id: "plain", version: "0.1.0")')
        self.assertEqual(th.Game("a", "", "D", titled).title, 'Holdfast: the "siege"')
        self.assertEqual(th.Game("b", "", "D", commented).title, "b")
        self.assertEqual(th.Game("c", "", "D", plain).title, "c")
        self.assertEqual(th.Game("d", "My Title", "D", titled).title, "My Title")
        self.assertEqual(th.Game("e", "", "D", self.tmp / "missing.tar").title, "e")
        args = th.parse_args(["--prepared", str(self.tmp), "--game", "a", "", "First.", str(titled)])
        self.assertEqual(args.games[0].title, 'Holdfast: the "siege"')

    def test_the_landing_page_builds_a_card_with_both_buttons_for_each_game(self):
        # Red if the page does not read the list of games, or does not send the game name with the request.
        text = (ROOT / "scripts/host/landing.html").read_text()
        for needle in ("/api/games", "Play against the computer", "Play with a friend", "JSON.stringify(body)", "textContent"):
            self.assertIn(needle, text)
        self.assertNotIn("innerHTML", text, "game texts must not be inserted as HTML")



class CappedHttpCase(HttpCase):
    """A launcher with the thread cap (QuietServer) on a free local port."""

    CAP = 16

    def start_http(self):
        self.httpd = th.QuietServer(("127.0.0.1", 0), th.make_handler(self.host), self.CAP)
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.addCleanup(self.httpd.server_close)
        self.addCleanup(self.httpd.shutdown)
        self.base = f"http://127.0.0.1:{self.httpd.server_address[1]}"

    @staticmethod
    def handler_threads():
        return sum(1 for thread in threading.enumerate() if "process_request_thread" in thread.name)

    def waiting_connections(self):
        """The connections that have sent no complete request (the server closes the oldest of them at the cap)."""
        with self.httpd._waiting_lock:
            return len(self.httpd._waiting)


class SlowClients(CappedHttpCase):
    """L4: a client that sends half a request must not hold a thread for ever."""

    config_args = {"rate_per_minute": 100, "max_matches": 8, "per_address_matches": 20,
                   "header_timeout": 2.0, "request_timeout": 2.0, "max_handler_threads": CappedHttpCase.CAP}

    def test_half_sent_requests_hold_at_most_the_thread_cap_and_the_timeout_frees_them(self):
        # Red on a launcher with no socket timeout and no thread cap: 26 idle connections hold 26
        # threads (above the cap of 16) and none of them is closed by the server.
        cap = self.CAP
        port = self.httpd.server_address[1]
        sockets = []
        for _ in range(cap + 10):
            sock = socket.create_connection(("127.0.0.1", port))
            sock.sendall(b"GET /api/games HTTP/1.1\r\nHost: x\r\n")  # no blank line: the request is not complete
            sockets.append(sock)
        self.addCleanup(lambda: [sock.close() for sock in sockets])
        time.sleep(0.4)
        self.assertLessEqual(self.handler_threads(), cap, "the thread cap")
        time.sleep(2.0 + 1.5)
        self.assertEqual(self.handler_threads(), 0, "the timeout frees every thread")
        open_sockets = 0
        for sock in sockets:
            sock.settimeout(0.05)
            try:
                sock.recv(1024)  # b"" (closed) or the 503 of a connection over the cap
            except socket.timeout:
                open_sockets += 1
            except OSError:
                pass
        self.assertEqual(open_sockets, 0, "the server closed every idle connection")
        status, _, _ = self.request("/api/games")
        self.assertEqual(status, 200, "a normal request works after the idle ones are gone")


class CapOfRequestsInProgress(CappedHttpCase):
    """A request in progress is not an idle connection: at the cap the server answers 503 and keeps it.

    This is a class of its own because the time of a body is long here (120 seconds). In `SlowClients`
    the body time is 2 seconds, and on a loaded computer the first holder could time out before the
    last holder had its thread: the test then waited for a state that never came.
    """

    config_args = {"rate_per_minute": 100, "max_matches": 8, "per_address_matches": 20,
                   "header_timeout": 2.0, "request_timeout": 120.0, "max_handler_threads": CappedHttpCase.CAP}

    def test_a_connection_over_the_cap_gets_503_at_once_when_every_thread_is_in_a_request(self):
        # Red when the cap is missing: the extra connection waits with no answer. The holders have sent
        # complete headers and wait for a body (a request in progress): the server does not close
        # them for the new connection (only a connection that sent no complete request is closed).
        cap = self.CAP
        port = self.httpd.server_address[1]
        holders = []
        for _ in range(cap):
            sock = socket.create_connection(("127.0.0.1", port))
            sock.sendall(b"POST /api/match HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n"
                         b"Content-Length: 10\r\n\r\n")
            holders.append(sock)
        self.addCleanup(lambda: [sock.close() for sock in holders])
        # Wait for the state that the test is about, not for a time: every holder has a thread AND the
        # server has read its complete headers (it is then a request in progress, no longer a waiting
        # connection). A thread that exists but has not read the headers yet (a loaded computer) is
        # still a waiting connection, and the server closes it for the new connection: the extra
        # connection then gets a thread and waits, and the 503 never comes. The old test waited 0.2
        # seconds and for the thread count only, and failed on a loaded computer. The body time of this
        # class is 120 seconds, so that no holder times out while the others come up.
        deadline = time.monotonic() + 20.0
        while (self.handler_threads() < cap or self.waiting_connections()) and time.monotonic() < deadline:
            time.sleep(0.02)
        self.assertEqual(self.handler_threads(), cap, "every holder has a thread")
        self.assertEqual(self.waiting_connections(), 0, "every holder is a request in progress")
        extra = socket.create_connection(("127.0.0.1", port))
        self.addCleanup(extra.close)
        # The 503 is sent at once, so a long limit costs no time when it works. A limit that is too
        # short makes the test depend on the load of the computer.
        extra.settimeout(10.0)
        self.assertTrue(extra.recv(1024).startswith(b"HTTP/1.1 503"))


class IdleFlood(HttpCase):
    """C: idle connections must not lock every visitor out, and the header time is not the body time."""

    CAP = 16
    HEADER = 1.0
    BODY = 6.0
    config_args = {"rate_per_minute": 1000, "max_matches": 8, "per_address_matches": 100,
                   "header_timeout": HEADER, "request_timeout": BODY, "max_handler_threads": CAP}

    def start_http(self):
        self.httpd = th.QuietServer(("127.0.0.1", 0), th.make_handler(self.host), self.CAP)
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.addCleanup(self.httpd.server_close)
        self.addCleanup(self.httpd.shutdown)
        self.base = f"http://127.0.0.1:{self.httpd.server_address[1]}"

    def test_a_flood_of_idle_sockets_does_not_lock_out_status_and_match_requests(self):
        # Red on the launcher with the hard cap of 16 threads: the first 16 idle sockets hold every
        # thread for the whole header time, and each new connection (the visitor too) gets 503. 300
        # idle sockets are open, and an attacker renews them all the time.
        port = self.httpd.server_address[1]
        held = []
        self.addCleanup(lambda: [sock.close() for sock in held])
        for _ in range(300):
            held.append(socket.create_connection(("127.0.0.1", port)))
        stop = threading.Event()

        def renew():
            while not stop.is_set():
                try:
                    held.append(socket.create_connection(("127.0.0.1", port)))
                except OSError:
                    pass
                time.sleep(0.01)

        flooder = threading.Thread(target=renew, daemon=True)
        flooder.start()
        self.addCleanup(flooder.join)
        self.addCleanup(stop.set)
        time.sleep(0.3)
        answers = [self.request("/api/status")[0] for _ in range(5)]
        self.assertEqual(answers, [200] * 5, "/api/status answers during the flood")
        status, _, body = self.post({"mode": "computer"})
        self.assertEqual(status, 201, body)

    def test_the_header_time_is_short_and_the_body_time_is_not(self):
        # Red when one time serves both: an idle socket would live for BODY seconds (6), or the
        # slow body below (sent after 2 s) would be cut at HEADER seconds (1).
        port = self.httpd.server_address[1]
        idle = socket.create_connection(("127.0.0.1", port))
        self.addCleanup(idle.close)
        idle.settimeout(3.0)
        started = time.monotonic()
        self.assertEqual(idle.recv(1024), b"", "the server closes a connection that sent nothing")
        self.assertLess(time.monotonic() - started, 2.5, "it closed after the header time, not the body time")
        body = b'{"mode": "nope"}'
        slow = socket.create_connection(("127.0.0.1", port))
        self.addCleanup(slow.close)
        slow.sendall(b"POST /api/match HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n"
                     b"Content-Length: " + str(len(body)).encode() + b"\r\n\r\n")
        time.sleep(self.HEADER + 1.0)  # longer than the header time, shorter than the body time
        slow.sendall(body)
        slow.settimeout(3.0)
        self.assertTrue(slow.recv(1024).startswith(b"HTTP/1.1 400"), "the slow body is read and answered")


class Deploy(HttpCase):
    """The facts that an operator needs on a server: health, version, capacity, and the games file."""

    def write_version(self, **fields):
        (self.tmp / "version.json").write_text(json.dumps(fields))
        self.config.version = th.read_version(self.tmp)

    def test_version_endpoint_gives_the_bundle_facts(self):
        # Red if GET /api/version does not exist (404), or it names no commit, API version or protocol.
        self.write_version(commit="abc1234", engine_api="0.2.23", protocol=12, built_utc="2026-11-29T00:00:00Z")
        status, headers, body = self.request("/api/version")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body), {"commit": "abc1234", "engine_api": "0.2.23", "protocol": 12,
                                            "built_utc": "2026-11-29T00:00:00Z"})
        self.assertEqual(headers["Cache-Control"], "no-store")
        self.assertEqual(json.loads(self.request("/api/status")[2])["version"]["commit"], "abc1234")

    def test_version_without_a_file_or_with_a_bad_file_says_unknown_and_never_echoes_other_fields(self):
        # Red if a missing file is a crash or a 500, or a field that is not in the list (a path, a secret) reaches the answer.
        self.assertEqual(th.read_version(self.tmp)["commit"], "unknown")
        self.write_version(commit="x" * 200, engine_api=["0.2"], protocol=True, secret="do-not-show")
        value = json.loads(self.request("/api/version")[2])
        self.assertEqual(value, {"commit": "unknown", "engine_api": "unknown", "protocol": "unknown",
                                 "built_utc": "unknown"})
        (self.tmp / "version.json").write_text("not json")
        self.assertEqual(th.read_version(self.tmp)["protocol"], "unknown")

    def test_health_is_200_when_the_bundle_is_whole_and_503_when_a_file_is_gone(self):
        # Red if /api/health does not exist, or it says ok while the server executable or the client is missing.
        status, _, body = self.request("/api/health")
        self.assertEqual((status, json.loads(body)), (200, {"ok": True}))
        (self.tmp / "dist/index.html").unlink()
        status, _, body = self.request("/api/health")
        self.assertEqual(status, 503)
        self.assertEqual(json.loads(body), {"ok": False, "problem": "missing browser client"})
        self.assertNotIn(str(self.tmp), body.decode(), "no path of this computer in the answer")

    def test_capacity_follows_the_cpus_and_an_explicit_number_wins(self):
        # Red if the default ignores the CPUs, rounds to 0, or --max-matches does not win.
        self.assertEqual(th.capacity_from_cpus(1.5, 4), 6)
        self.assertEqual(th.capacity_from_cpus(0.1, 2), 1)
        original = th.usable_cpus
        th.usable_cpus = lambda: 3
        self.addCleanup(setattr, th, "usable_cpus", original)
        base = ["--prepared", str(self.tmp)]
        self.assertEqual(th.parse_args(base + ["--matches-per-vcpu", "2"]).max_matches, 6)
        self.assertEqual(th.parse_args(base + ["--matches-per-vcpu", "2", "--max-matches", "5"]).max_matches, 5)
        self.assertEqual(th.parse_args(base + ["--matches-per-vcpu", "2", "--port-count", "4"]).max_matches, 4)

    def test_games_file_adds_games_with_the_title_of_the_manifest(self):
        # Red if --games-file is unknown, a relative package path is read from the wrong folder, or an empty
        # title does not take the manifest title.
        import tarfile
        (self.tmp / "games").mkdir()
        with tarfile.open(self.tmp / "games/one.tar", "w") as archive:
            data = b'(id: "one", title: "Game One", version: "0.1.0")'
            info = tarfile.TarInfo("manifest.ron")
            info.size = len(data)
            archive.addfile(info, __import__("io").BytesIO(data))
        (self.tmp / "games/games.json").write_text(json.dumps(
            {"games": [{"name": "one", "title": "", "description": "First.", "package": "one.tar"}]}))
        args = th.parse_args(["--prepared", str(self.tmp), "--games-file", str(self.tmp / "games/games.json")])
        self.assertEqual([g.public() for g in args.games],
                         [{"name": "one", "title": "Game One", "description": "First.", "options": []}])
        self.assertEqual(args.games[0].package, (self.tmp / "games/one.tar").resolve())


class Bundle(unittest.TestCase):
    """scripts/host/package-host.sh --no-build with fake binaries: the layout of the bundle and its facts."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="turts-bundle-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        release = self.tmp / "target/release"
        release.mkdir(parents=True)
        for name, body in (("turts_server", "#!/bin/sh\nexit 0\n"), ("turts-pack", '#!/bin/sh\necho fake-package > "$1.tar"\n')):
            (release / name).write_text(body)
            (release / name).chmod(0o755)
        (self.tmp / "dist").mkdir()
        (self.tmp / "dist/index.html").write_text("<html></html>")
        (self.tmp / "dist/app.wasm").write_bytes(b"wasm" * 5000)
        self.out = self.tmp / "bundle"
        self.env = {**os.environ, "CARGO_TARGET_DIR": str(self.tmp / "target"), "TURTS_CLIENT_DIST": str(self.tmp / "dist")}

    def package(self, out=None):
        return subprocess.run(["bash", str(ROOT / "scripts/host/package-host.sh"), str(out or self.out), "--no-build"],
                              env=self.env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)

    def test_the_bundle_has_every_file_and_the_facts_of_the_source(self):
        # Red if a file of the bundle is missing, the games file lacks a release game or a description, version.json
        # does not carry the engine API and protocol versions of the source, or SHA256SUMS does not match the files.
        done = self.package()
        self.assertEqual(done.returncode, 0, done.stdout)
        for name in ("bin/turts_server", "bin/turts-pack", "dist/index.html", "dist/app.wasm.gz", "games/holdfast.tar",
                     "games/outpost.tar", "games/games.json", "host/turts_host.py", "host/landing.html", "Caddyfile",
                     "turts-host.service", "install.sh", "uninstall.sh", "README.md", "version.json", "SHA256SUMS"):
            self.assertTrue((self.out / name).exists(), name)
        for name in ("install.sh", "uninstall.sh", "bin/turts_server", "bin/turts-pack"):
            self.assertTrue(os.access(self.out / name, os.X_OK), name)
        games = json.loads((self.out / "games/games.json").read_text())["games"]
        self.assertEqual([g["name"] for g in games], ["hvm", "holdfast", "outpost"])
        self.assertTrue(all(g["title"] == "" and 0 < len(g["description"]) <= 200 and g["package"] == g["name"] + ".tar"
                            for g in games))
        version = json.loads((self.out / "version.json").read_text())
        api = re.search(r'ENGINE_API_VERSION: &str = "([^"]+)"', (ROOT / "crates/turts_mod_api/src/lib.rs").read_text()).group(1)
        protocol = int(re.search(r"NET_PROTOCOL_VERSION: u32 = (\d+)", (ROOT / "crates/turts_net_protocol/src/lib.rs").read_text()).group(1))
        self.assertEqual((version["engine_api"], version["protocol"]), (api, protocol))
        self.assertTrue(re.match(r"^[0-9a-f]{12}(-dirty)?$", version["commit"]) or version["commit"] == "unknown", version["commit"])
        check = subprocess.run(["sha256sum", "--check", "--quiet", "SHA256SUMS"], cwd=self.out, capture_output=True, text=True)
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertTrue(Path(str(self.out) + ".tar.gz").is_file())
        listing = subprocess.run(["tar", "tzf", str(self.out) + ".tar.gz"], capture_output=True, text=True).stdout
        self.assertIn("bundle/install.sh", listing)
        self.assertEqual([p for g in ("holdfast", "outpost") for p in (ROOT / "mods" / g).glob("*.tar")], [], "no .tar is left in mods/")
        self.assertEqual(list((ROOT / "mods").glob("*.tar")), [], "no .tar is left in mods/")

    def test_the_games_file_is_read_by_the_launcher_and_a_non_empty_folder_is_refused(self):
        # Red if games.json is a shape that --games-file cannot read, or an existing non-empty OUT is overwritten.
        self.assertEqual(self.package().returncode, 0)
        args = th.parse_args(["--prepared", str(self.out), "--games-file", str(self.out / "games/games.json")])
        self.assertEqual([g.name for g in args.games], ["hvm", "holdfast", "outpost"])
        self.assertEqual(args.games[0].package, (self.out / "games/hvm.tar").resolve())
        again = self.package()
        self.assertEqual(again.returncode, 2, again.stdout)
        self.assertIn("not empty", again.stdout)

    def test_a_missing_binary_stops_the_script_with_a_message(self):
        # Red if the script goes on with no server binary (a bundle that cannot start a match).
        (self.tmp / "target/release/turts_server").unlink()
        done = self.package()
        self.assertEqual(done.returncode, 1, done.stdout)
        self.assertIn("turts_server is missing", done.stdout)


if __name__ == "__main__":
    unittest.main()
