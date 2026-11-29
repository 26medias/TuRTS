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
- Games: `--game NAME TITLE DESCRIPTION PACKAGE.tar` adds a game to the list; repeat it for more. Without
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
  `--max-match-minutes` (default 180). The server has no signal for "the match ended" that the host can
  read (it never exits by itself; `crates/turts_server/src/main.rs`, only `--run-ticks` ends it), so the
  end of a match is seen as "no client connected". After Victory or Defeat the page shows a "Play again" link.
- Connected clients are read from the private session file that `turts_server --stats` writes once for each
  second (`stats.json.sessions.jsonl`, record `owner_checkpoint`, field `active_epochs`).
- At exit (SIGTERM or Ctrl+C) the launcher stops only the process groups that it started. At start it
  stops servers that a crashed earlier run of the launcher left (a server counts only when its
  command line names the `server.ron` of a folder under `--out`).
- Limits: `--max-matches` (default 8) answers "All tables are busy" with status 503;
  `--per-address-matches` (default 3) and `--rate-per-minute` (default 6 for each address) answer 429.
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

## Run it on a server with a domain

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
