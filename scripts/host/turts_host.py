#!/usr/bin/env python3
"""Public match host for TuRTS.

A visitor opens one web address and presses a button. This program then starts one turts_server
process for that match (the way dedicated-server games start one server for each match) and gives
the visitor the play address. It serves the landing page and the browser client. It starts no
server on its own initiative, and it stops a match server when nobody is connected any more.

Python 3 standard library only. Run it with --help for the options. See scripts/host/README.md.
"""
import argparse
import collections
import json
import mimetypes
import os
from pathlib import Path
import random
import re
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import quote, urlencode, urlsplit
from urllib.request import urlopen

HERE = Path(__file__).resolve().parent
# Matches at the same time for each vCPU when --max-matches is not given. Measured number: see
# docs/measurements/host-capacity.md.
DEFAULT_MATCHES_PER_VCPU = 2.0
MODES = ("computer", "friend")
# The server of a match does not need the environment of the launcher. Pass only these names, so a
# secret in the environment of the launcher never reaches a match process.
ENV_ALLOWED = ("PATH", "LANG", "LC_ALL", "RUST_LOG", "RUST_BACKTRACE")
MAX_BODY = 1024
SESSIONS_TAIL_BYTES = 64 * 1024
MIME = {".wasm": "application/wasm", ".js": "text/javascript", ".css": "text/css",
        ".html": "text/html; charset=utf-8", ".json": "application/json", ".ron": "text/plain"}
# Shown on the play page after a match ended: a result (Victory, Defeat, Draw), a surrender, or a
# player who did not come back. Two buttons: "Play again" (a new match of the same game and mode) and
# "Back to games" (the landing page). The page asks the host (GET /api/match/<token>, the token is the
# `match` value of the play address) whether the match is over, and it also reads the widget list of
# the game for a result text, so the buttons show even when the host cannot be reached.
AFTER_JS = r'''
(() => {
  const TOKEN = /^[A-Za-z0-9_-]{22,64}$/;
  const token = new URLSearchParams(location.search).get('match');
  const known = token && TOKEN.test(token) ? token : null;
  const box = document.createElement('div');
  box.id = 'after-match';
  // Hidden until a result: an inline display value would beat the hidden attribute, so the display is set here.
  box.style.cssText = 'position:fixed;left:50%;top:calc(50% + 94px);transform:translateX(-50%);z-index:1000;gap:12px;display:none';
  const style = 'padding:12px 24px;font:18px monospace;color:white;background:#215537;border:2px solid white;text-decoration:none;cursor:pointer';
  const again = document.createElement('a');
  again.id = 'play-again';
  again.href = '/';
  again.textContent = 'Play again';
  again.style.cssText = style;
  const back = document.createElement('a');
  back.id = 'back-to-games';
  back.href = '/';
  back.textContent = 'Back to games';
  back.style.cssText = style;
  box.append(again, back);
  document.body.append(box);
  let info = null;
  let busy = false;
  again.onclick = async event => {
    // Without the facts of the match the link goes to the landing page (the default href).
    if (!known || busy) return;
    event.preventDefault();
    busy = true;
    again.textContent = 'Starting...';
    try {
      const response = await fetch('/api/match', {
        method: 'POST', headers: {'Content-Type': 'application/json'},
        body: JSON.stringify({mode: info && info.mode, game: info && info.game, again: known}),
      });
      const data = await response.json();
      if (response.ok && data.url) { location.href = data.url; return; }
      again.textContent = (data.error && data.error.message) || 'Could not start. Try again.';
    } catch (_) { again.textContent = 'Could not start. Try again.'; }
    busy = false;
  };
  let shown = false;
  const show = () => { shown = true; box.style.display = 'flex'; };
  const timer = setInterval(async () => {
    if (shown) { clearInterval(timer); return; }
    try {
      if (known) {
        const response = await fetch('/api/match/' + known, {cache: 'no-store'});
        if (response.ok) {
          const data = await response.json();
          info = {mode: data.mode, game: data.game};
          if (data.state !== 'running') return show();
        }
      }
    } catch (_) { /* The host can be busy. Ask again. */ }
    try {
      if (typeof window.turts_ui !== 'function') return;
      const raw = window.turts_ui();
      const widgets = typeof raw === 'string' ? JSON.parse(raw) : raw;
      if (widgets.some(row => row.visible && ['Victory', 'Defeat', 'Draw'].includes(row.text))) show();
    } catch (_) { /* The game can still be loading. */ }
  }, 1000);
})();
'''


class HostError(Exception):
    """An error that has an HTTP status and a message that a visitor can read."""

    def __init__(self, status, code, message, retry_after=None):
        super().__init__(message)
        self.status = status
        self.code = code
        self.message = message
        self.retry_after = retry_after


GAME_NAME = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")
TOKEN_BITS_BYTES = 24  # 192 bits; secrets.token_urlsafe gives 32 characters
TOKEN_SHAPE = re.compile(r"^[A-Za-z0-9_-]{22,64}$")


MANIFEST_TITLE = re.compile(r'(?<![A-Za-z0-9_])title\s*:\s*"((?:[^"\\]|\\.)*)"')


def package_title(package):
    """The `title` field of the manifest of a package archive (.tar), or None: no title, or the file cannot be read.

    The text is the player-facing name of the game (API 0.2.22). The same field gives the title in the menu of
    the native client and in the lobby."""
    try:
        with tarfile.open(package) as archive:
            member = archive.extractfile("manifest.ron")
            text = member.read().decode("utf-8") if member else ""
    except (OSError, KeyError, tarfile.TarError, UnicodeDecodeError):
        return None
    text = "\n".join(line for line in text.splitlines() if not line.lstrip().startswith("//"))
    found = MANIFEST_TITLE.search(text)
    if not found:
        return None
    try:
        value = json.loads('"' + found.group(1) + '"')
    except ValueError:
        value = found.group(1)
    return value.strip() or None


class _Ron:
    """A small reader for the part of RON that a package file uses: structs, lists, tuples, strings, numbers, names.

    It exists so that the host can read the lobby options of a package (match.ron) with the Python standard
    library only. The packer has checked the file before. A file that this reader cannot read gives no options."""

    def __init__(self, text):
        self.text = text
        self.at = 0

    def skip(self):
        text = self.text
        while self.at < len(text):
            if text[self.at].isspace():
                self.at += 1
            elif text.startswith("//", self.at):
                end = text.find("\n", self.at)
                self.at = len(text) if end < 0 else end
            elif text.startswith("/*", self.at):
                end = text.find("*/", self.at)
                if end < 0:
                    raise ValueError("comment")
                self.at = end + 2
            else:
                break

    def value(self):
        self.skip()
        text = self.text
        if self.at >= len(text):
            raise ValueError("end")
        char = text[self.at]
        if char == '"':
            return self.string()
        if char == "[":
            return self.items("]")
        if char == "(":
            return self.items(")")
        if char == "{":
            return self.mapping()
        if char.isdigit() or char in "-+.":
            match = re.compile(r"[-+]?[0-9][0-9_]*(\.[0-9_]*)?([eE][-+]?[0-9]+)?|[-+]?\.[0-9]+").match(text, self.at)
            if not match:
                raise ValueError("number")
            self.at = match.end()
            raw = match.group(0).replace("_", "")
            return float(raw) if ("." in raw or "e" in raw.lower()) else int(raw)
        match = re.compile(r"[A-Za-z_][A-Za-z0-9_]*").match(text, self.at)
        if not match:
            raise ValueError("value")
        name = match.group(0)
        self.at = match.end()
        self.skip()
        if self.at < len(text) and text[self.at] == "(":
            return {"$variant": name, "$value": self.items(")")}
        if name == "true":
            return True
        if name == "false":
            return False
        return {"$variant": name, "$value": None} if name != "None" else None

    def string(self):
        end = self.at + 1
        text = self.text
        while end < len(text) and text[end] != '"':
            end += 2 if text[end] == "\\" else 1
        if end >= len(text):
            raise ValueError("string")
        raw = text[self.at:end + 1]
        self.at = end + 1
        return json.loads(raw)

    def mapping(self):
        self.at += 1
        result = {}
        while True:
            self.skip()
            if self.at >= len(self.text):
                raise ValueError("unclosed")
            if self.text[self.at] == "}":
                self.at += 1
                return result
            key = self.value()
            self.skip()
            if self.text[self.at] != ":":
                raise ValueError("map")
            self.at += 1
            result[key if isinstance(key, str) else json.dumps(key)] = self.value()
            self.skip()
            if self.at < len(self.text) and self.text[self.at] == ",":
                self.at += 1

    def items(self, close):
        self.at += 1
        fields, values = {}, []
        while True:
            self.skip()
            if self.at >= len(self.text):
                raise ValueError("unclosed")
            if self.text[self.at] == close:
                self.at += 1
                break
            match = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s*:").match(self.text, self.at)
            if match and close == ")":
                self.at = match.end()
                fields[match.group(1)] = self.value()
            else:
                values.append(self.value())
            self.skip()
            if self.at < len(self.text) and self.text[self.at] == ",":
                self.at += 1
        return fields if fields else values


def package_options(package):
    """The lobby options of a package (API 0.2.27): a list of {key, label, choices: [{key, label}], default, distinct}.

    The list is empty when the package has no option or when its match.ron cannot be read."""
    try:
        with tarfile.open(package) as archive:
            def read(name):
                member = archive.extractfile(name)
                return member.read().decode("utf-8") if member else ""
            manifest = _Ron(read("manifest.ron")).value()
            files = manifest["exports"].get("match") or []
            options = []
            for name in files:
                options = _Ron(read(name)).value().get("options") or []
                if options:
                    break
    except (OSError, KeyError, tarfile.TarError, UnicodeDecodeError, ValueError, AttributeError, TypeError):
        return []
    result = []
    for option in options:
        try:
            result.append({"key": option["key"], "label": option["label"], "default": option["default"],
                           "distinct": bool(option.get("distinct", False)),
                           "choices": [{"key": c["key"], "label": c["label"]} for c in option["choices"]]})
        except (KeyError, TypeError):
            return []
    return result


class Game:
    """One game that a visitor can start: a name for the API, texts for the landing page, a package archive.

    An empty title ("") takes the `title` of the package manifest, and the name of the game when the
    package has none. A title that you write is the title of this host: it wins over the package."""

    def __init__(self, name, title, description, package):
        if not GAME_NAME.match(name):
            raise ValueError(f"bad game name {name!r}: use 1 to 32 characters from a-z, 0-9, _ and -")
        self.package = Path(package).resolve()
        if title == "":
            title = package_title(self.package) or name
        if not title.strip() or len(title) > 60 or len(description) > 200:
            raise ValueError(f"game {name}: the title must be 1 to 60 characters and the description at most 200")
        self.name = name
        self.title = title.strip()
        self.description = description.strip()
        self.options = package_options(self.package)

    def public(self):
        """What the landing page may see. The package path stays private."""
        return {"name": self.name, "title": self.title, "description": self.description, "options": self.options}

    def slot_options(self, picks):
        """The --slot-option values for the picks of a computer match. picks is {"you": {option: choice},
        "computer": {...}} or None. Returns a list of "SLOT,OPTION,CHOICE" texts, or raises HostError.

        The names are checked against the options of the package; an option that is not named keeps its default."""
        if picks is None:
            return []
        if not isinstance(picks, dict) or set(picks) - {"you", "computer"}:
            raise HostError(HTTPStatus.BAD_REQUEST, "bad_options", 'The options must have only "you" and "computer".')
        if picks and not self.options:
            raise HostError(HTTPStatus.BAD_REQUEST, "bad_options", "This game has no options.")
        known = {o["key"]: o for o in self.options}
        chosen = {}
        for side, slot in (("you", 0), ("computer", 1)):
            side_picks = picks.get(side, {})
            if not isinstance(side_picks, dict):
                raise HostError(HTTPStatus.BAD_REQUEST, "bad_options", "Each side needs an object of choices.")
            for key, choice in side_picks.items():
                option = known.get(key)
                if option is None or choice not in [c["key"] for c in option["choices"]]:
                    raise HostError(HTTPStatus.BAD_REQUEST, "bad_options", "This option or choice does not exist.")
                chosen[(slot, key)] = choice
        for key, option in known.items():
            if option["distinct"] and chosen.get((0, key)) is not None and chosen.get((0, key)) == chosen.get((1, key)):
                raise HostError(HTTPStatus.BAD_REQUEST, "bad_options", f"Both sides cannot pick the same {option['label']}.")
        return [f"{slot},{key},{choice}" for (slot, key), choice in sorted(chosen.items())]


MAX_HANDLER_THREADS = 64
VERSION_FIELDS = ("commit", "engine_api", "protocol", "built_utc")


def read_version(prepared):
    """The facts of the bundle from <prepared>/version.json (written by scripts/host/package-host.sh).

    Only the known fields are kept, as short strings or numbers. A missing or bad file gives "unknown"."""
    try:
        data = json.loads((Path(prepared) / "version.json").read_text())
    except (OSError, ValueError):
        data = {}
    if not isinstance(data, dict):
        data = {}
    result = {}
    for field in VERSION_FIELDS:
        value = data.get(field)
        result[field] = value if isinstance(value, (int, str)) and not isinstance(value, bool) \
            and len(str(value)) <= 64 else "unknown"
    return result


def usable_cpus():
    """The number of CPUs that this process may use (a container or a taskset can set fewer than the machine has)."""
    try:
        return max(1, len(os.sched_getaffinity(0)))
    except (AttributeError, OSError):
        return max(1, os.cpu_count() or 1)


def capacity_from_cpus(per_vcpu, cpus=None):
    """Matches at the same time for a number of matches for each vCPU: at least 1."""
    return max(1, int(per_vcpu * (cpus if cpus is not None else usable_cpus())))


def load_games_file(path):
    """The games of a JSON file: {"games": [{"name", "title" (may be ""), "description", "package"}]}.

    A package path that is not absolute is relative to the folder of the file."""
    path = Path(path).resolve()
    data = json.loads(path.read_text())
    games = []
    for entry in data["games"]:
        games.append(Game(entry["name"], entry.get("title", ""), entry["description"], path.parent / entry["package"]))
    return games


class Config:
    """The settings of one launcher. The defaults are the values of the command line."""

    def __init__(self, prepared, out, **kw):
        self.prepared = Path(prepared).resolve()
        self.out = Path(out).resolve()
        self.max_matches = kw.get("max_matches", 8)
        self.per_address_matches = kw.get("per_address_matches", 3)
        self.idle_minutes = kw.get("idle_minutes", 5.0)
        self.first_join_minutes = kw.get("first_join_minutes", 15.0)
        self.max_match_minutes = kw.get("max_match_minutes", 180.0)
        self.rate_per_minute = kw.get("rate_per_minute", 6)
        self.port_base = kw.get("port_base", 21000)
        self.port_count = kw.get("port_count", 100)
        self.ws_offset = kw.get("ws_offset", 1000)
        self.routing = kw.get("routing", "direct")
        self.public_origin = kw.get("public_origin", "http://127.0.0.1:8080").rstrip("/")
        self.match_host = kw.get("match_host", "127.0.0.1")
        self.tick_hz = kw.get("tick_hz", 20)
        # server.ron disconnect_grace_secs. None: the default of turts_server.
        self.disconnect_grace_secs = kw.get("disconnect_grace_secs")
        self.finished_keep_seconds = kw.get("finished_keep_seconds", 3600.0)
        self.start_timeout = kw.get("start_timeout", 30.0)
        self.reap_interval = kw.get("reap_interval", 5.0)
        # A visitor that sends no request in this time loses the connection (a half-sent request must
        # not hold a thread). The server also serves at most max_handler_threads connections at once.
        # header_timeout is the short time for the request line and the headers, and for the wait of
        # the next request on an open connection. request_timeout is the time of each read of the body
        # and each write of the answer (a slow download is not cut by the short time).
        self.header_timeout = kw.get("header_timeout", 5.0)
        self.request_timeout = kw.get("request_timeout", 15.0)
        self.max_handler_threads = kw.get("max_handler_threads", MAX_HANDLER_THREADS)
        self.trust_forwarded = kw.get("trust_forwarded", False)
        self.keep_ended = kw.get("keep_ended", False)
        self.server_bin = Path(kw.get("server_bin") or self.prepared / "bin/turts_server")
        self.package = Path(kw.get("package") or self.prepared / "pack/skirmish.tar")
        self.games = kw.get("games") or [Game(
            "skirmish", "Skirmish", "Build a base and an army. The last team with a base wins.", self.package)]
        self.game_by_name = {game.name: game for game in self.games}
        self.dist = Path(kw.get("dist") or self.prepared / "dist")
        self.landing = Path(kw.get("landing") or HERE / "landing.html")
        self.version = kw.get("version") or read_version(self.prepared)


class RateLimiter:
    """At most limit events for each key in each window (seconds). A sliding window."""

    def __init__(self, limit, window, clock):
        self.limit = limit
        self.window = window
        self.clock = clock
        self.events = {}
        self.lock = threading.Lock()

    def allow(self, key):
        """Return (True, 0) or (False, seconds until the next event is allowed)."""
        now = self.clock()
        with self.lock:
            if len(self.events) > 10000:
                for stale in [k for k, v in self.events.items() if not v or now - v[-1] >= self.window]:
                    del self.events[stale]
            queue = self.events.setdefault(key, collections.deque())
            while queue and now - queue[0] >= self.window:
                queue.popleft()
            if len(queue) >= self.limit:
                return False, max(1, int(queue[0] + self.window - now) + 1)
            queue.append(now)
            return True, 0


class Ended:
    """What the host keeps of a match that is gone, so a play page can still ask about it (never for routing)."""

    def __init__(self, match, state, now):
        self.token = match.token
        self.game = match.game
        self.mode = match.mode
        self.slot_options = match.slot_options
        self.successor = match.successor
        self.state = state
        self.ended = now


class Match:
    def __init__(self, match_id, mode, owner, directory, http_port, ws_port, now, game=None, token=None):
        self.id = match_id
        self.game = game
        # The secret of this match. It is the only thing in a public address that selects the match
        # (the ports are never public). 192 bits from the operating system, never logged.
        self.token = token or secrets.token_urlsafe(TOKEN_BITS_BYTES)
        self.mode = mode
        self.owner = owner
        self.dir = directory
        self.http_port = http_port
        self.ws_port = ws_port
        self.created = now
        self.last_seen = now
        self.ever_connected = False
        self.process = None
        self.ready = False
        # The lobby choices of a computer match, as "SLOT,OPTION,CHOICE" texts for --slot-option (API 0.2.27).
        self.slot_options = []
        # The id of the match that "Play again" made from this one. A second player who asks for
        # "Play again" gets the same new match, so two friends meet again.
        self.successor = None

    @property
    def sessions_path(self):
        return self.dir / "stats.json.sessions.jsonl"


def active_sessions(path, tail_bytes=SESSIONS_TAIL_BYTES):
    """The number of connected player sessions in the newest owner_checkpoint of a match.

    turts_server writes this record once for each second when it runs with --stats
    (crates/turts_server/src/session_diagnostics.rs, owner_checkpoint). It returns None when
    the file has no checkpoint yet or cannot be read.
    """
    try:
        with open(path, "rb") as handle:
            handle.seek(0, os.SEEK_END)
            handle.seek(max(0, handle.tell() - tail_bytes))
            data = handle.read()
    except OSError:
        return None
    for line in reversed(data.splitlines()):
        try:
            record = json.loads(line)
        except ValueError:
            continue
        if isinstance(record, dict) and record.get("event") == "owner_checkpoint":
            epochs = record.get("active_epochs")
            return len(epochs) if isinstance(epochs, list) else None
    return None


def tcp_established(port):
    """The number of established TCP connections to a local listen port (Linux). None if unknown."""
    total = 0
    found = False
    for name in ("/proc/net/tcp", "/proc/net/tcp6"):
        try:
            lines = Path(name).read_text().splitlines()[1:]
        except OSError:
            continue
        found = True
        for line in lines:
            fields = line.split()
            if len(fields) > 3 and fields[3] == "01" and int(fields[1].rsplit(":", 1)[1], 16) == port:
                total += 1
    return total if found else None


class Host:
    """The match table. All state that a test needs is here, and the clock is injected."""

    def __init__(self, config, clock=time.monotonic):
        self.config = config
        self.clock = clock
        self.lock = threading.Lock()
        self.matches = {}
        self.closed = False
        self.limiter = RateLimiter(config.rate_per_minute, 60.0, clock)
        # Matches that ended: token -> what the play page may ask. Never used for routing.
        self.finished = collections.OrderedDict()
        self.again_lock = threading.Lock()
        self.log = lambda text: print(text, file=sys.stderr, flush=True)

    # ---- the addresses that a client uses -----------------------------------------------

    def match_urls(self, match):
        """The HTTP address and the WebSocket address of a match, as the browser sees them.

        prefix routing: the secret token is in the path and the proxy finds the ports by asking this
        launcher (resolve). direct routing: this computer only, the ports are in the address.
        """
        cfg = self.config
        if cfg.routing == "prefix":
            ws_origin = re.sub(r"^http", "ws", cfg.public_origin, count=1)
            return f"{cfg.public_origin}/m/{match.token}", f"{ws_origin}/w/{match.token}/"
        return f"http://{cfg.match_host}:{match.http_port}", f"ws://{cfg.match_host}:{match.ws_port}/"

    def resolve(self, kind, token):
        """The local port (int) for a public token, or None.

        kind "m" is the HTTP port of the match, kind "w" its WebSocket port. Only a match that is
        ready and whose server process runs can be resolved: a token of an ended match, or a token
        that no match has, gives None (the proxy then answers 404).
        """
        if kind not in ("m", "w") or not isinstance(token, str) or not TOKEN_SHAPE.match(token):
            return None
        with self.lock:
            matches = list(self.matches.values())
        found = None
        for match in matches:  # compare against every match: no early exit that depends on the token
            if secrets.compare_digest(match.token.encode(), token.encode()):
                found = match
        if found is None or not found.ready or found.process is None or found.process.poll() is not None:
            return None
        return found.http_port if kind == "m" else found.ws_port

    def play_url(self, server, ws, token):
        """The play address. `match` is the secret token again: the page uses it to ask whether the match is over."""
        query = {"server": server, "ws": ws, "match": token}
        return f"{self.config.public_origin}/play.html?" + urlencode(query, quote_via=quote)

    # ---- ports ---------------------------------------------------------------------------

    def ws_port_for(self, http_port):
        return http_port + self.config.ws_offset

    def _pick_ports(self, exclude):
        """A free port pair from the fixed range, at random (not in order). Called with the lock."""
        cfg = self.config
        candidates = [p for p in range(cfg.port_base, cfg.port_base + cfg.port_count) if p not in exclude]
        random.shuffle(candidates)
        for http_port in candidates:
            ws_port = self.ws_port_for(http_port)
            if self._free(http_port) and self._free(ws_port):
                return http_port, ws_port
        raise HostError(HTTPStatus.SERVICE_UNAVAILABLE, "busy", "All tables are busy. Try again in a few minutes.", 60)

    @staticmethod
    def _free(port):
        with socket.socket() as probe:
            # Same option as the server (Rust std sets it): a port in TIME_WAIT after an earlier match is free.
            probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            try:
                probe.bind(("127.0.0.1", port))
            except OSError:
                return False
        return True

    # ---- start ---------------------------------------------------------------------------

    def server_config(self, mode, http_port, ws_port, public_url, game):
        """The text of server.ron for one match. Computer: start at once. Friend: wait for two ready humans."""
        policy = "Immediate" if mode == "computer" else "AllSeatedReady(countdown_secs: 3)"
        fields = [("game_package", str(game.package)),
                  ("http_listen", f"127.0.0.1:{http_port}"), ("ws_listen", f"127.0.0.1:{ws_port}"),
                  ("public_url", public_url), ("static_dir", str(self.config.dist))]
        text = "(\n" + "".join(f"    {key}: {json.dumps(value)},\n" for key, value in fields)
        text += f"    tick_hz: {self.config.tick_hz},\n    start_policy: {policy},\n"
        if self.config.disconnect_grace_secs is not None:
            text += f"    disconnect_grace_secs: {int(self.config.disconnect_grace_secs)},\n"
        return text + ")\n"

    def server_argv(self, mode, directory, slot_options=()):
        # --exit-at-match-end: the server ends itself soon after the result, so the table is freed.
        argv = [str(self.config.server_bin), str(directory / "server.ron"), "--stats", str(directory / "stats.json"),
                "--exit-at-match-end"]
        if mode == "computer":
            argv += ["--computer-slot", "1"]
            for text in slot_options:
                argv += ["--slot-option", text]
        return argv

    def create_match(self, mode, owner, game=None, again=None, options=None):
        """Start one match server and return what the visitor needs. Raises HostError.

        game is the name of a game of the list. It may be left out only when the list has one game.
        again is the token of a match that is over: "Play again". The new match has the game and the mode
        of that match, and every player who asks with the same token gets the same new match.
        options (API 0.2.27) is {"you": {option: choice}, "computer": {...}} for a computer match: the side
        that each player takes. A friend match has no options here: each friend picks in the lobby.
        """
        if again is None:
            return self._create_match(mode, owner, game, options)
        if not isinstance(again, str) or not TOKEN_SHAPE.match(again):
            raise HostError(HTTPStatus.BAD_REQUEST, "bad_token", "This match is not known.")
        with self.again_lock:  # two friends press the button at the same time: one new match
            found = self._find_by_token(again)
            if found is None:
                raise HostError(HTTPStatus.NOT_FOUND, "no_such_match", "This match is too old. Start a new one.")
            kind, record = found
            if self._state(record) == "running":
                raise HostError(HTTPStatus.CONFLICT, "match_running", "This match is still running.")
            with self.lock:
                successor = self.matches.get(record.successor) if record.successor else None
            if successor is not None and successor.ready and successor.process.poll() is None:
                return self._describe(successor)
            result = self._create_match(record.mode, owner, record.game.name,
                                        slot_options=list(getattr(record, "slot_options", [])))
            record.successor = result["match_id"]
            return result

    def _create_match(self, mode, owner, game=None, options=None, slot_options=None):
        if mode not in MODES:
            raise HostError(HTTPStatus.BAD_REQUEST, "bad_mode", 'The mode must be "computer" or "friend".')
        cfg = self.config
        if game is None and len(cfg.games) == 1:
            game = cfg.games[0].name
        if game is None:
            raise HostError(HTTPStatus.BAD_REQUEST, "game_required", "Say which game to play.")
        if not isinstance(game, str) or game not in cfg.game_by_name:
            raise HostError(HTTPStatus.BAD_REQUEST, "unknown_game", "This game does not exist on this host.")
        chosen = cfg.game_by_name[game]
        if slot_options is None:
            if mode != "computer" and options:
                raise HostError(HTTPStatus.BAD_REQUEST, "bad_options",
                                "A match with a friend has no options here: each player picks in the lobby.")
            slot_options = chosen.slot_options(options)
        for attempt in range(3):
            with self.lock:
                if self.closed:
                    raise HostError(HTTPStatus.SERVICE_UNAVAILABLE, "closed", "The host is stopping.")
                if len(self.matches) >= cfg.max_matches:
                    raise HostError(HTTPStatus.SERVICE_UNAVAILABLE, "busy",
                                    "All tables are busy. Try again in a few minutes.", 60)
                if sum(1 for m in self.matches.values() if m.owner == owner) >= cfg.per_address_matches:
                    raise HostError(HTTPStatus.TOO_MANY_REQUESTS, "too_many",
                                    "You already have matches running. Finish or leave them first.", 60)
                used = set()
                for m in self.matches.values():
                    used.add(m.http_port)
                    used.add(m.ws_port - cfg.ws_offset)
                http_port, ws_port = self._pick_ports(used)
                match_id = secrets.token_hex(4)
                directory = cfg.out / "matches" / match_id
                match = Match(match_id, mode, owner, directory, http_port, ws_port, self.clock(), chosen)
                match.slot_options = list(slot_options)
                self.matches[match_id] = match  # the table is taken now, before the slow start
            try:
                self._start(match)
                return self._describe(match)
            except Exception as error:
                self._stop(match, "start failed")
                # A port that another program took between our check and the start: try other ports.
                if getattr(error, "code", "") != "port_taken" or attempt == 2:
                    raise
        raise AssertionError("unreachable")

    def _start(self, match):
        cfg = self.config
        server, _ws = self.match_urls(match)
        match.dir.mkdir(parents=True, exist_ok=False, mode=0o700)
        (match.dir / "server.ron").write_text(
            self.server_config(match.mode, match.http_port, match.ws_port, server, match.game))
        env = {k: os.environ[k] for k in ENV_ALLOWED if k in os.environ}
        log = (match.dir / "server.log").open("wb")
        try:
            match.process = subprocess.Popen(self.server_argv(match.mode, match.dir, match.slot_options), cwd=match.dir, stdout=log,
                                             stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=env,
                                             start_new_session=True)
        except OSError as error:
            raise HostError(HTTPStatus.INTERNAL_SERVER_ERROR, "spawn", "The match server could not start.") from error
        finally:
            log.close()
        (match.dir / "server.pid").write_text(str(match.process.pid) + "\n")
        deadline = time.monotonic() + cfg.start_timeout
        while time.monotonic() < deadline:
            if match.process.poll() is not None:
                text = (match.dir / "server.log").read_text(errors="replace")
                code = "port_taken" if "cannot bind" in text else "start"
                raise HostError(HTTPStatus.INTERNAL_SERVER_ERROR, code,
                                "The match server stopped while it started. Try again.")
            if self._advertised(match.http_port):
                match.ready = True
                self.log(f"match {match.id} started: game={match.game.name} mode={match.mode} "
                         f"ports={match.http_port},{match.ws_port}")
                return
            time.sleep(0.05)
        raise HostError(HTTPStatus.GATEWAY_TIMEOUT, "start_timeout", "The match server did not start in time. Try again.")

    @staticmethod
    def _advertised(port):
        try:
            with urlopen(f"http://127.0.0.1:{port}/advertisement.json", timeout=1) as response:
                value = json.load(response)
                return response.status == 200 and isinstance(value, dict) and bool(value.get("lockfile_hash"))
        except (OSError, ValueError):
            return False

    def _describe(self, match):
        server, ws = self.match_urls(match)
        url = self.play_url(server, ws, match.token)
        return {"match_id": match.id, "game": match.game.name, "mode": match.mode, "url": url,
                "share_url": url if match.mode == "friend" else None}

    # ---- state of a match ----------------------------------------------------------------

    @staticmethod
    def _result_over(match):
        """True when the match server wrote a result in its statistics file (match_state "over")."""
        try:
            data = json.loads((match.dir / "stats.json").read_text())
        except (OSError, ValueError):
            return False
        return isinstance(data, dict) and data.get("match_state") == "over"

    def _state(self, record):
        """"running", "over" (the match has a result) or "stopped" (it ended with no result: a crash, idle, time)."""
        if isinstance(record, Ended):
            return record.state
        if self._result_over(record):
            return "over"
        if record.process is not None and record.process.poll() is not None:
            return "over" if record.process.returncode == 0 else "stopped"
        return "running"

    def _find_by_token(self, token):
        """(live match or Ended record) for a secret token, or None. Compares against every record."""
        with self.lock:
            records = list(self.matches.values()) + list(self.finished.values())
        found = None
        for record in records:  # no early exit that depends on the token
            if secrets.compare_digest(record.token.encode(), token.encode()):
                found = record
        return None if found is None else ("ended" if isinstance(found, Ended) else "live", found)

    def match_info(self, token):
        """The answer of GET /api/match/<token>, or None. Only the holder of the secret token can ask."""
        if not isinstance(token, str) or not TOKEN_SHAPE.match(token):
            return None
        found = self._find_by_token(token)
        if found is None:
            return None
        record = found[1]
        return {"state": self._state(record), "game": record.game.name, "mode": record.mode}

    def _remember(self, match):
        """Keep a small record of a match that ends, for a while: the play page asks about it."""
        now = self.clock()
        with self.lock:
            self.finished[match.token] = Ended(match, self._state(match), now)
            keep = self.config.finished_keep_seconds
            for token in [t for t, e in self.finished.items() if now - e.ended > keep]:
                del self.finished[token]
            while len(self.finished) > 256:
                self.finished.popitem(last=False)

    # ---- stop ----------------------------------------------------------------------------

    def _stop(self, match, reason):
        """Stop the process group that this launcher started for the match, free its table and folder."""
        with self.lock:
            self.matches.pop(match.id, None)
        process = match.process
        if process is not None:
            if process.poll() is None:
                self._signal_group(process, signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    self._signal_group(process, signal.SIGKILL)
                    process.wait()
            else:
                process.wait()
        if match.ready:
            self._remember(match)
        self.log(f"match {match.id} stopped: {reason}")
        if not self.config.keep_ended:
            shutil.rmtree(match.dir, ignore_errors=True)

    @staticmethod
    def _signal_group(process, sig):
        try:
            os.killpg(process.pid, sig)  # the group of this process only: it was started with its own session
        except ProcessLookupError:
            pass

    def presence(self, match):
        """The number of connected clients of a match.

        Two sources, because the lobby of a friend match holds its two humans before they have a
        session (traced run: the lobby phase writes no session_added record): the player sessions
        in the private session file, and the established TCP connections to the WebSocket port.
        """
        return max(active_sessions(match.sessions_path) or 0, tcp_established(match.ws_port) or 0)

    def reap(self):
        """One pass of the reaper: stop every match that has ended, that nobody joined, or that nobody uses."""
        cfg = self.config
        now = self.clock()
        with self.lock:
            matches = list(self.matches.values())
        for match in matches:
            if not match.ready:
                continue  # still starting; create_match owns it
            if match.process.poll() is not None:
                self._stop(match, f"server exited with code {match.process.returncode}")
                continue
            if now - match.created > cfg.max_match_minutes * 60:
                self._stop(match, "time limit")
                continue
            if self.presence(match):
                match.ever_connected = True
                match.last_seen = now
                continue
            if match.ever_connected:
                if now - match.last_seen > cfg.idle_minutes * 60:
                    self._stop(match, "no client connected")
            elif now - match.created > cfg.first_join_minutes * 60:
                self._stop(match, "nobody joined")

    def close(self):
        """Stop the matches that this launcher started. Nothing else is touched."""
        with self.lock:
            self.closed = True
            matches = list(self.matches.values())
        for match in matches:
            self._stop(match, "launcher exit")

    def reap_stale(self):
        """Stop servers that an earlier launcher run left behind, and delete their folders.

        A pid file counts only when /proc/<pid>/cmdline names the server.ron of that folder, so a
        reused pid is never killed.
        """
        root = self.config.out / "matches"
        if not root.is_dir():
            return []
        stopped = []
        for directory in sorted(root.iterdir()):
            try:
                pid = int((directory / "server.pid").read_text().strip())
                cmdline = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
            except (OSError, ValueError):
                cmdline = []
                pid = 0
            if pid and str(directory / "server.ron").encode() in cmdline:
                try:
                    os.killpg(pid, signal.SIGTERM)
                except (ProcessLookupError, PermissionError):
                    pass
                stopped.append(pid)
            shutil.rmtree(directory, ignore_errors=True)
        return stopped

    def status(self):
        with self.lock:
            used = len(self.matches)
        return {"tables": self.config.max_matches, "busy": used, "free": max(0, self.config.max_matches - used),
                "version": self.config.version}


def accepted_encodings(header):
    """The content codings that a request accepts (q above 0). A tiny reading of Accept-Encoding."""
    accepted = {}
    for entry in header.split(","):
        parts = [p.strip() for p in entry.split(";")]
        if not parts[0]:
            continue
        quality = 1.0
        for part in parts[1:]:
            if part.lower().startswith("q="):
                try:
                    quality = float(part[2:])
                except ValueError:
                    quality = 0.0
        accepted[parts[0].lower()] = quality
    return {k for k, v in accepted.items() if v > 0}


def make_handler(host):
    cfg = host.config

    class Handler(BaseHTTPRequestHandler):
        server_version = "turts-host"
        protocol_version = "HTTP/1.1"
        # StreamRequestHandler sets this time on the socket: a read that waits longer raises
        # TimeoutError, and the connection closes (the half-sent request of a slow client).
        timeout = cfg.request_timeout

        def log_message(self, fmt, *args):  # no visitor address in the log
            pass

        # -- the time of a request that has not come yet
        def _tell_server(self, name):
            notify = getattr(self.server, name, None)  # a plain ThreadingHTTPServer has no such hook
            if notify is not None:
                notify(self.connection)

        def handle_one_request(self):
            # The connection has sent no complete request: the short header time runs, and when the
            # server is full it closes the oldest connection in this state (QuietServer).
            self.connection.settimeout(cfg.header_timeout)
            self._tell_server("note_waiting")
            super().handle_one_request()

        def parse_request(self):
            ok = super().parse_request()
            # The request line and the headers are complete: from here the body and the answer use
            # the longer time, and the connection is not an idle one.
            self._tell_server("note_busy")
            self.connection.settimeout(self.timeout)
            return ok

        # -- helpers
        def client_address_key(self):
            if cfg.trust_forwarded:
                forwarded = self.headers.get("X-Forwarded-For", "")
                if forwarded.strip():
                    return forwarded.split(",")[-1].strip()  # the entry that our own proxy added
            return self.client_address[0]

        def send_bytes(self, status, body, content_type, headers=None, send_body=True):
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            for key, value in (headers or {}).items():
                self.send_header(key, value)
            self.end_headers()
            if send_body:
                self.wfile.write(body)

        def send_json(self, status, value, headers=None):
            self.send_bytes(status, (json.dumps(value) + "\n").encode(), "application/json",
                            {"Cache-Control": "no-store", **(headers or {})})

        # -- routes
        def do_HEAD(self):
            self.route(False)

        def do_GET(self):
            self.route(True)

        def route(self, send_body):
            path = urlsplit(self.path).path
            if path == "/":
                try:
                    body = cfg.landing.read_bytes()
                except OSError:
                    return self.send_json(HTTPStatus.NOT_FOUND, {"error": {"code": "no_landing"}})
                return self.send_bytes(200, body, MIME[".html"], {"Cache-Control": "no-store"}, send_body)
            if path == "/favicon.ico":
                return self.send_bytes(204, b"", "image/x-icon", {"Cache-Control": "public, max-age=86400"}, False)
            if path == "/api/status":
                return self.send_json(200, host.status())
            if path == "/api/version":
                return self.send_json(200, cfg.version, {"Cache-Control": "no-store"})
            if path == "/api/health":
                problem = prepared_problem(cfg)
                if problem:
                    return self.send_json(503, {"ok": False, "problem": problem}, {"Cache-Control": "no-store"})
                return self.send_json(200, {"ok": True}, {"Cache-Control": "no-store"})
            if path == "/api/games":
                return self.send_json(200, {"games": [game.public() for game in cfg.games]})
            if path.startswith("/api/match/"):
                info = host.match_info(path[len("/api/match/"):])
                if info is None:
                    return self.send_json(HTTPStatus.NOT_FOUND, {"error": {"code": "no_such_match"}})
                return self.send_json(200, info)
            if path.startswith("/__auth/"):
                return self.serve_auth(path)
            if path == "/__host/after.js":
                return self.send_bytes(200, AFTER_JS.encode(), MIME[".js"], {"Cache-Control": "no-store"}, send_body)
            if path == "/play.html":
                return self.serve_play(send_body)
            return self.serve_static(path, send_body)

        def serve_auth(self, path):
            """The proxy asks here before it routes /m/<token>/ or /w/<token>/ (Caddy forward_auth).

            200 with X-Turts-Port: the local port on 127.0.0.1 that the proxy must use. 404: the token is
            wrong or the match has ended. The Caddyfile never lets a visitor reach this path.
            """
            parts = path.split("/")  # ["", "__auth", kind, token]
            target = host.resolve(parts[2], parts[3]) if len(parts) == 4 else None
            if target is None:
                return self.send_json(HTTPStatus.NOT_FOUND, {"error": {"code": "no_such_match"}})
            self.send_bytes(200, b"", "text/plain", {"X-Turts-Port": str(target), "Cache-Control": "no-store"})

        def serve_play(self, send_body):
            try:
                page = (cfg.dist / "index.html").read_bytes()
            except OSError:
                return self.send_json(HTTPStatus.NOT_FOUND, {"error": {"code": "no_client"}})
            page = page.replace(b"</body>", b'<script src="/__host/after.js"></script></body>')
            self.send_bytes(200, page, MIME[".html"], {"Cache-Control": "no-store"}, send_body)

        def serve_static(self, path, send_body):
            relative = path.lstrip("/")
            target = (cfg.dist / relative).resolve() if relative else None
            root = cfg.dist.resolve()
            if (target is None or "\0" in relative or not target.is_file()
                    or root not in target.parents):
                return self.send_json(HTTPStatus.NOT_FOUND, {"error": {"code": "not_found"}})
            content_type = MIME.get(target.suffix) or mimetypes.guess_type(target.name)[0] or "application/octet-stream"
            sidecar = target.with_name(target.name + ".gz")
            headers = {"Cache-Control": "public, max-age=3600", "Vary": "Accept-Encoding"}
            source = target
            if sidecar.is_file() and "gzip" in accepted_encodings(self.headers.get("Accept-Encoding", "")):
                source = sidecar
                headers["Content-Encoding"] = "gzip"
            self.send_response(200)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(source.stat().st_size))
            for key, value in headers.items():
                self.send_header(key, value)
            self.end_headers()
            if send_body:
                with source.open("rb") as handle:
                    shutil.copyfileobj(handle, self.wfile)

        def do_POST(self):
            if urlsplit(self.path).path != "/api/match":
                return self.send_json(HTTPStatus.NOT_FOUND, {"error": {"code": "not_found"}})
            owner = self.client_address_key()
            allowed, wait = host.limiter.allow(owner)
            if not allowed:
                return self.send_json(HTTPStatus.TOO_MANY_REQUESTS, {"error": {
                    "code": "rate_limit", "message": f"Too many requests. Try again in {wait} seconds."}},
                    {"Retry-After": str(wait)})
            if self.headers.get("Content-Type", "").split(";")[0].strip().lower() != "application/json":
                return self.send_json(HTTPStatus.UNSUPPORTED_MEDIA_TYPE,
                                      {"error": {"code": "content_type", "message": "Send application/json."}})
            try:
                length = int(self.headers.get("Content-Length", ""))
            except ValueError:
                return self.send_json(HTTPStatus.LENGTH_REQUIRED, {"error": {"code": "length"}})
            if length < 0 or length > MAX_BODY:
                return self.send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"error": {"code": "too_large"}})
            raw = self.rfile.read(length)
            body = None
            try:
                body = json.loads(raw)
                mode = body["mode"] if isinstance(body, dict) else None
            except (ValueError, KeyError):
                mode = None
            # "Play again" (the token of the old match) takes the mode from that match.
            again = body.get("again") if isinstance(body, dict) else None
            if again is not None:
                mode = "again"
            if mode not in MODES and again is None:
                return self.send_json(HTTPStatus.BAD_REQUEST, {"error": {
                    "code": "bad_mode", "message": 'The mode must be "computer" or "friend".'}})
            try:
                result = host.create_match(mode, owner, body.get("game"), again, body.get("options"))
            except HostError as error:
                extra = {"Retry-After": str(error.retry_after)} if error.retry_after else {}
                return self.send_json(error.status, {"error": {"code": error.code, "message": error.message}}, extra)
            self.send_json(HTTPStatus.CREATED, result)

    return Handler


class QuietServer(ThreadingHTTPServer):
    """A visitor that closes the page during a download is normal. Do not print a traceback for it."""
    daemon_threads = True

    def __init__(self, address, handler, max_threads=MAX_HANDLER_THREADS):
        super().__init__(address, handler)
        self._free_threads = threading.BoundedSemaphore(max_threads)
        # The connections that have sent no complete request, oldest first (a dict keeps the order
        # of insertion). They hold a thread each, for at most the header time.
        self._waiting = {}
        self._waiting_lock = threading.Lock()

    def note_waiting(self, connection):
        with self._waiting_lock:
            self._waiting.pop(connection, None)
            self._waiting[connection] = time.monotonic()

    def note_busy(self, connection):
        with self._waiting_lock:
            self._waiting.pop(connection, None)

    def _close_oldest_waiting(self):
        """Close the connection that has waited longest for a complete request. True when there was one.
        Its thread ends at once (the read returns) and frees its place."""
        with self._waiting_lock:
            if not self._waiting:
                return False
            oldest = next(iter(self._waiting))
            del self._waiting[oldest]
        try:
            oldest.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        return True

    def process_request(self, request, client_address):
        """One thread for each connection, and no more than max_threads at one time. At the cap the
        server closes the oldest connection that has sent no complete request and takes its place, so
        idle connections cannot lock every visitor out for as long as an attacker renews them. With
        no such connection (every thread is in a request) the new connection gets 503 and closes at
        once, and holds no thread."""
        if not self._free_threads.acquire(blocking=False) and not (
            self._close_oldest_waiting() and self._free_threads.acquire(timeout=1.0)
        ):
            try:
                request.settimeout(1.0)
                request.sendall(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n"
                                b"Retry-After: 5\r\nConnection: close\r\n\r\n")
            except OSError:
                pass
            self.shutdown_request(request)
            return
        self.note_waiting(request)
        try:
            super().process_request(request, client_address)
        except BaseException:
            self.note_busy(request)
            self._free_threads.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.note_busy(request)
            self._free_threads.release()

    def handle_error(self, request, client_address):
        if not isinstance(sys.exc_info()[1], (ConnectionError, TimeoutError)):
            super().handle_error(request, client_address)


def reaper_loop(host, stop):
    while not stop.wait(host.config.reap_interval):
        try:
            host.reap()
        except Exception as error:  # the reaper must not die
            host.log(f"reaper error: {error!r}")


def prepared_problem(config):
    """The first missing or wrong file of the bundle as text, or None when all is there."""
    checks = [("server executable", config.server_bin), ("browser client", config.dist / "index.html"),
              ("landing page", config.landing)]
    checks += [(f"package of game {game.name}", game.package) for game in config.games]
    for label, path in checks:
        if not path.is_file():
            return f"missing {label}"
    if not os.access(config.server_bin, os.X_OK):
        return "server executable is not executable"
    return None


def check_prepared(config):
    problem = prepared_problem(config)
    if problem:
        raise SystemExit(f"turts_host: {problem}")


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--prepared", required=True, type=Path,
                        help="prepared folder with bin/turts_server, pack/skirmish.tar and dist/")
    parser.add_argument("--out", type=Path, help="state folder for the match folders (default: a new temporary folder)")
    parser.add_argument("--bind", default="127.0.0.1", help="listen address (default 127.0.0.1)")
    parser.add_argument("--port", type=int, default=8080, help="listen port (default 8080; 0 picks a free port)")
    parser.add_argument("--public-origin", help="the address that visitors use, for example https://play.example.org "
                        "(default http://<bind>:<port>)")
    parser.add_argument("--routing", choices=("direct", "prefix"), default="direct",
                        help="direct: clients go to the match ports (this computer only). prefix: clients use "
                        "<origin>/m/<token> and <origin>/w/<token>/ (a secret token for each match) and a reverse "
                        "proxy routes them by asking this launcher (see Caddyfile)")
    parser.add_argument("--game", action="append", nargs=4, metavar=("NAME", "TITLE", "DESCRIPTION", "PACKAGE"),
                        help="a game that visitors can start: API name, title, one-line description, package "
                        "archive (.tar). An empty title (\"\") takes the title of the package manifest. "
                        "Repeat it for more games. Default: one game, skirmish, with "
                        "<prepared>/pack/skirmish.tar")
    parser.add_argument("--games-file", type=Path, help="a JSON file {\"games\": [{\"name\", \"title\", \"description\", "
                        "\"package\"}]} with more games (the package path is relative to the file; an empty title takes "
                        "the title of the package manifest). The games of --game and of this file are added together")
    parser.add_argument("--match-host", default="127.0.0.1", help="direct routing: host name in the match addresses")
    parser.add_argument("--max-matches", type=int, default=None,
                        help="matches at the same time (default: --matches-per-vcpu times the CPUs that this process "
                        "may use, at least 1)")
    parser.add_argument("--matches-per-vcpu", type=float, default=DEFAULT_MATCHES_PER_VCPU,
                        help="matches at the same time for each vCPU when --max-matches is not given (default "
                        f"{DEFAULT_MATCHES_PER_VCPU:g}; measured on one computer: docs/measurements/host-capacity.md)")
    parser.add_argument("--per-address-matches", type=int, default=3,
                        help="matches at the same time for one visitor address (default 3)")
    parser.add_argument("--idle-minutes", type=float, default=5.0,
                        help="stop a match when no client was connected for this long (default 5)")
    parser.add_argument("--first-join-minutes", type=float, default=15.0,
                        help="stop a match that no client joined within this time (default 15)")
    parser.add_argument("--max-match-minutes", type=float, default=180.0, help="longest match (default 180)")
    parser.add_argument("--rate-per-minute", type=int, default=6,
                        help="POST /api/match for each address in one minute (default 6)")
    parser.add_argument("--port-base", type=int, default=21000, help="first HTTP port of a match (default 21000)")
    parser.add_argument("--port-count", type=int, default=100,
                        help="number of HTTP ports; the WebSocket port is the HTTP port + 1000 (default 100)")
    parser.add_argument("--trust-forwarded", action="store_true",
                        help="use the last X-Forwarded-For entry as the visitor address. Use it only behind a "
                        "reverse proxy that sets this header")
    parser.add_argument("--keep-ended", action="store_true", help="keep the folder of an ended match (logs)")
    parser.add_argument("--tick-hz", type=int, default=20)
    parser.add_argument("--disconnect-grace-secs", type=int, default=None,
                        help="a human who is away longer than this is Defeated in a match of two humans "
                        "(server.ron disconnect_grace_secs; the host operator wins: when absent, the DisconnectedFor clause "
                        "of the package is used, and without one the default of turts_server)")
    args = parser.parse_args(argv)
    try:
        args.games = [Game(*values) for values in args.game or []]
        if args.games_file:
            args.games += load_games_file(args.games_file)
    except (ValueError, KeyError, TypeError, OSError) as error:
        parser.error(str(error))
    if len({game.name for game in args.games}) != len(args.games):
        parser.error("two games have the same name")
    if args.port_base + args.port_count + 1000 > 65536 or args.port_count < 1:
        parser.error("the port range does not fit below 65536")
    if args.matches_per_vcpu <= 0:
        parser.error("--matches-per-vcpu must be above 0")
    if args.max_matches is None:
        args.max_matches = min(args.port_count, capacity_from_cpus(args.matches_per_vcpu))
    if args.max_matches > args.port_count:
        parser.error("--max-matches cannot be above --port-count")
    return args


def main(argv=None):
    args = parse_args(argv)
    out = args.out or Path(tempfile.mkdtemp(prefix="turts-host-"))
    out.mkdir(parents=True, exist_ok=True, mode=0o700)
    config = Config(args.prepared, out, max_matches=args.max_matches, per_address_matches=args.per_address_matches,
                    idle_minutes=args.idle_minutes, first_join_minutes=args.first_join_minutes,
                    max_match_minutes=args.max_match_minutes, rate_per_minute=args.rate_per_minute,
                    port_base=args.port_base, port_count=args.port_count, routing=args.routing,
                    match_host=args.match_host, trust_forwarded=args.trust_forwarded,
                    keep_ended=args.keep_ended, tick_hz=args.tick_hz, games=args.games,
                    disconnect_grace_secs=args.disconnect_grace_secs)
    check_prepared(config)
    host = Host(config)
    stale = host.reap_stale()
    if stale:
        host.log(f"stopped {len(stale)} server(s) of an earlier run: {stale}")
    server = QuietServer((args.bind, args.port), make_handler(host), config.max_handler_threads)
    port = server.server_address[1]
    config.public_origin = (args.public_origin or f"http://{args.bind}:{port}").rstrip("/")
    stop = threading.Event()

    def on_signal(_signum, _frame):
        stop.set()
        threading.Thread(target=server.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, on_signal)
    signal.signal(signal.SIGINT, on_signal)
    threading.Thread(target=reaper_loop, args=(host, stop), daemon=True).start()
    print(f"LISTENING http://{args.bind}:{port} origin={config.public_origin} routing={config.routing} "
          f"games={','.join(g.name for g in config.games)} max_matches={config.max_matches} out={out}", flush=True)
    try:
        server.serve_forever()
    finally:
        stop.set()
        server.server_close()
        host.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
