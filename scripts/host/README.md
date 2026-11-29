# TuRTS public match host

A small service for release 1: a visitor opens one web address, presses "Play against the computer"
or "Play with a friend", and plays one skirmish in the browser.

How shipped games and web services do this: a launcher starts one dedicated match server for each
match and stops it when the match is over. This host does the same. One `turts_server` process is one
match (rooms inside one server are cut for release 1). The launcher, `turts_host.py`, is Python 3 with
the standard library only.

## What runs

```
browser --https--> Caddy (TLS, one address) --+--> /            turts_host.py   (landing page, /api/match, browser client)
                                              +--> /m/<token>/ turts_server HTTP port of that match (127.0.0.1)
                                              +--> /w/<token>/ turts_server WebSocket port of that match (127.0.0.1)
```

The token is a secret for each match: 24 random bytes from the operating system (192 bits, 32 characters).
The port of a match is never in a public address. For each `/m/` and `/w/` request, Caddy first asks the
launcher (`forward_auth` to `/__auth/<kind>/<token>`). The launcher answers 404 for a wrong token or for a match
that ended, and Caddy sends that 404 to the visitor. For a live match it answers 200 with the header
`X-Turts-Port`, and Caddy uses it as the port of the upstream address. A new match needs no Caddy change, and
Caddy can reach only the ports that the launcher names. The Caddyfile answers 404 for `/__auth` from outside.

- `turts_host.py` listens on 127.0.0.1. `POST /api/match {"mode":"computer"|"friend","game":"<name>"}` takes a free
  port pair from a fixed range, writes `server.ron` in a new match folder, starts
  `turts_server`, waits until `/advertisement.json` answers, and returns the play address.
- Games: `--game NAME TITLE DESCRIPTION PACKAGE.tar` adds a game to the list; repeat it for more. An empty
  TITLE (`""`) takes the `title` of the package manifest (API 0.2.22; the name of the game if the package has none).
  A TITLE that you write is the title of this host and wins over the package. Without
  `--game` the list has one game, `skirmish`, with `<prepared>/pack/skirmish.tar`. `GET /api/games` gives name,
  title and description (never the path). The landing page shows one card for each game with the two buttons.
  An unknown game is a 400. All games use the same browser client (`dist/`) and the same `turts_server`. The
  computer button starts `--computer-slot 1`, so a game without a public computer profile fails to start with
  "The match server stopped while it started" (needs decision: a per-game list of modes).
- The computer match uses `start_policy: Immediate` and `--computer-slot 1`. The friend match uses
  `AllSeatedReady(countdown_secs: 3)`: both humans press Ready. The link that the creator sends is the
  play address.
- A match server stops when: its process exits; no client was connected for `--idle-minutes` (default 5);
  nobody joined within `--first-join-minutes` (default 15); or the match is older than
  `--max-match-minutes` (default 180).
- The end of a match. Every match server starts with `--exit-at-match-end`: when the match has a result (a
  victory rule decided it, also after a surrender or a player who did not come back) the server writes the
  result in its `--stats` file, waits 2 seconds so that the clients get the final snapshot, and exits with
  code 0. The reaper (every `reap_interval`, 5 seconds) sees the exit, frees the table and deletes the
  match folder, so a match is gone about 2 to 7 seconds after its result. A game needs a victory rule: the
  server refuses `--exit-at-match-end` for a package that has none.
- The play address has a third value, `match=<token>` (the secret token of the match). The play page uses it to ask
  `GET /api/match/<token>`: `{"state": "running" | "over" | "stopped", "game": ..., "mode": ...}`. "over": the match has a
  result. "stopped": the host stopped it with no result (crash, idle, time limit). The answer stays for
  `finished_keep_seconds` (1 hour, at most 256 matches) after the table is freed; it is never used for routing, so the
  token of an ended match still gives 404 at `/__auth`. A wrong or short token gives 404.
- After a result (Victory, Defeat, Draw, a surrender, a player who did not come back) the play page shows two
  buttons: "Play again" and "Back to games". "Play again" sends `POST /api/match {"again": "<old token>"}`: a new match
  with the same game and mode. Two friends who press it get the same new match (the first request makes it, the
  second returns it), so they meet in one lobby. It is refused with 409 while the old match runs, and with 404 when
  the old token is unknown or older than 1 hour. "Back to games" goes to the landing page.
- A human who is away from a match of two humans for longer than the grace time is Defeated with the reason "disconnected", and the other human wins. A reload of the
  page inside the time takes the slot back. A match against the computer has no such rule. The grace time: the host
  operator wins. When `--disconnect-grace-secs` is given, the launcher writes `disconnect_grace_secs` in `server.ron` and that value is
  used. When it is not given, the launcher writes nothing, and the clause `DisconnectedFor(secs: N)` of the game package is used; when
  the package has none, the default of `turts_server` (45 seconds) is used. The page of the other player shows "Your opponent is away"
  with the seconds that are left, when the package has that line (Holdfast does).
- Connected clients (the idle stop) are read from the private session file that `turts_server --stats` writes once for each
  second (`stats.json.sessions.jsonl`, record `owner_checkpoint`, field `active_epochs`).
- At exit (SIGTERM or Ctrl+C) the launcher stops only the process groups that it started. At start it
  stops servers that a crashed earlier run of the launcher left (a server counts only when its
  command line names the `server.ron` of a folder under `--out`).
- Limits: `--max-matches` (default 8) answers "All tables are busy" with status 503;
  `--per-address-matches` (default 3) and `--rate-per-minute` (default 6 for each address) answer 429.
- Slow clients: a connection that sends no complete request in 15 seconds is closed, and the launcher serves at most 64 connections at one time.
  At the cap (`Config.max_handler_threads`, 64) the launcher closes the OLDEST connection that has sent no complete request and takes its place, so idle sockets cannot lock visitors out; only when every thread is inside a request does a new connection get 503 at once (it holds no thread). A connection has `Config.header_timeout` (5 s) to send the request line and the headers, and the same time to wait for its next request; the body and the answer use `Config.request_timeout` (15 s) for each read and write.
  Measure before you raise them (spec 13.2, D58: 4 vCPU and 8 GB; capacity is not known).
- The match servers get a clean environment (PATH, LANG, LC_ALL, RUST_LOG, RUST_BACKTRACE only).

## Prepared folder

The launcher needs a folder with `bin/turts_server`, `pack/skirmish.tar` and `dist/` (the trunk output with
`.gz` sidecars). `scripts/mc_prepare.py` makes it (see `scripts/skirmish_share.py`, which uses the same folder).
The launcher builds nothing.

## Run it on this computer

```bash
python3 scripts/host/turts_host.py --prepared /path/to/prepared --port 8080
# open http://127.0.0.1:8080/ in Chrome or Edge with WebGPU
```

Direct routing is the default: the page talks to the match ports on 127.0.0.1 (21000 to 21099, and
22000 to 22099). This works on this computer only. For a friend match on the same computer, open the link
in a second browser tab (each tab is one player).

## Deploy on a server in three commands

How shipped web games do it: build one release folder on a build machine, copy it to the server, and run one install
script. The folder is the server bundle: `scripts/host/package-host.sh` makes it from the source tree (it runs the
prepare step of the browser runs, so there is one build path), and `install.sh` in the bundle sets up the server.

1. On the build machine, in a clean, committed source tree (the first build takes 10 to 20 minutes):

   ```bash
   bash scripts/host/package-host.sh /tmp/turts-host
   ```

   This writes the folder `/tmp/turts-host` and the archive `/tmp/turts-host.tar.gz`: `bin/turts_server`, `bin/turts-pack`,
   `dist/` (the browser client with .gz sidecars), `games/*.tar` (Holdfast and Outpost, packed by the `turts-pack` of
   the folder), the launcher, the landing page, the Caddyfile, the systemd unit, `install.sh`, `uninstall.sh`, a README
   and `version.json`. `--no-build` uses the binaries that are already built.
2. Copy the archive to the server (a fresh Debian or Ubuntu with a domain name that points to it; TCP 80 and 443 open):

   ```bash
   scp /tmp/turts-host.tar.gz root@SERVER:
   ```

3. On the server, as root, with the domain as the one argument:

   ```bash
   tar xzf turts-host.tar.gz && cd turts-host && ./install.sh play.example.org
   ```

   `install.sh` installs python3, curl and caddy from the distribution packages, makes the user `turts`, installs the
   bundle in `/opt/turts`, writes `/etc/caddy/Caddyfile` and `/etc/turts/host.env`, starts `turts-host` and `caddy`, waits for
   `GET /api/health`, and prints the address. To update, run steps 1 to 3 again (a new bundle, the same command): the
   script stops the launcher, every running match ends, the files are replaced, and the launcher starts again. If the new
   launcher does not answer, the old files come back. `./uninstall.sh` removes it.

Caddy: the Caddyfile was tested with Caddy 2.11.9 (a binary of the Caddy project) and with Caddy 2.6.2, the package of
Ubuntu 24.04 (the proof, below). The Caddyfile needs 2.5.2 (`forward_auth`); `stream_close_delay` needs 2.7, and
`install.sh` leaves that one line out for an older Caddy (a package of Debian 12 or Ubuntu 24.04 is 2.6.2). `install.sh`
runs `caddy validate` before it changes anything. If the package is older than 2.5.2, install a newer Caddy from
https://caddyserver.com/docs/install and run `install.sh` again. Details: `BUNDLE-README.md` (README.md in the bundle).

Endpoints of the launcher for the operator: `GET /api/health` (200 `{"ok": true}`, or 503 with the reason when a file of the
bundle is missing), `GET /api/version` (`commit`, `engine_api`, `protocol`, `built_utc` from `version.json`), and
`GET /api/status` (`tables`, `busy`, `free` and `version`).

Capacity: without `--max-matches` the launcher allows `--matches-per-vcpu` (default in `DEFAULT_MATCHES_PER_VCPU`) times the CPUs
that it may use. The number and the method are in `docs/measurements/host-capacity.md`. A `--max-matches` number wins.
Games: `--games-file FILE` adds the games of a JSON file (`games/games.json` of the bundle); the title of a game comes
from its package manifest, the description from `scripts/host/games.tsv`.

## Proof of the bundle

`python3 scripts/host/deploy_proof.py BUNDLE_DIR TURTS_CLIENT` runs `install.sh --no-systemd` in a container of a fresh
Ubuntu image (not privileged; one published port, on 127.0.0.1 only), starts a Holdfast and an Outpost match through
Caddy, joins each with the headless native client (it is in the proof image only), runs the update with a match
running, and runs the HTTPS and WSS path with the internal certificate authority of Caddy. The results are in
`docs/measurements/host-deploy-proof.md`. Real TLS for a real domain (ACME) is
NOT RUN: it needs a public name and the internet.

## Run it on a server with a domain (by hand)

1. DNS: an A (and AAAA) record for the domain that points to the server. Open TCP 80 and 443 on the
   firewall. Do not open 8080, 21000-21099 or 22000-22099 (or your own range): everything else listens on 127.0.0.1.
2. Install Python 3 (tested with 3.12) and Caddy v2 (tested with 2.11.9).
3. Copy `scripts/host/turts_host.py` and `scripts/host/landing.html` to `/opt/turts/host/`, and the prepared
   folder to `/opt/turts/play/`.
4. Copy `scripts/host/turts-host.service` to `/etc/systemd/system/`, change the user, the paths and
   `--public-origin https://<your domain>`, then `systemctl enable --now turts-host`.
5. Run Caddy with `scripts/host/Caddyfile`: `TURTS_SITE=<your domain> caddy run --config Caddyfile`
   (or install the file as `/etc/caddy/Caddyfile` and replace `{$TURTS_SITE...}` with the domain). Caddy gets
   a TLS certificate by itself. The launcher must run with `--routing prefix --public-origin https://<domain> --trust-forwarded`.

The port range (`--port-base`, `--port-count`) is private to the launcher. The Caddyfile does not name it.

The operator supplies: a domain name and DNS, a machine (4 vCPU and 8 GB is the benchmark target), TCP 80
and 443, a prepared build, and an unprivileged user. Nothing else.

## Tests

```bash
python3 -B -m unittest discover -s tests/host -v
```

The tests use `tests/host/fake_server.py` as the match server, with real processes, ports and files.

## Known limits

- Anyone who has the link of a match can join it (the token is the only secret; the server has no
  password). Do not log full play addresses. The launcher does not.
- The token of an ended match gives 404. The ports of an ended match are reused, but never under the old token.
- A running match is lost when the launcher host restarts. Saves are not part of release 1.
- The launcher serves the browser client itself, from one Python process. For many visitors let Caddy
  serve `dist/` with `file_server { precompressed gzip }`, or put a CDN in front.
- Visitor addresses are used for the rate limit in memory only. The launcher does not log them. Caddy does,
  by its own settings.
