# Proof of the server bundle (release 1 deploy)

Status: run on 2026-11-29 on one computer. No cloud command, no public tunnel, and no open port on a public address were used.

## What was run

```bash
bash scripts/host/package-host.sh /path/turts-host                       # from a clean, committed tree (commit 4c11bf5b1122)
tar xzf turts-host.tar.gz                                                # the proof used the unpacked archive
python3 scripts/host/deploy_proof.py /path/unpacked/turts-host /path/target/release/turts_client
```

`deploy_proof.py` builds a proof image from the image `ubuntu:24.04` (Ubuntu 24.04.5) and adds the native client
`turts_client` and three of its libraries (`libasound2t64`, `libudev1`, `libwayland-client0`). The client is in the proof image
only; the bundle has no client. It starts one container: no `--privileged`, `--init` (a process 1 that reaps), and one
published port, `127.0.0.1:<free port>:80`. It copies the bundle in and runs the install script inside. Docker 28.4.0
rootful, this computer. The container has no systemd, so `install.sh --no-systemd` starts the launcher and Caddy as plain
processes. The script removed the container and the image at its end (checked: 0 containers and 0 images left).

## Results: 28 of 28 checks passed (full log: `host-deploy-proof.log`)

| Check | Result |
| --- | --- |
| `install.sh --no-tls --no-systemd turts.test` in the fresh image (installs python3, curl and caddy 2.6.2 from the Ubuntu packages) | exit 0 |
| Landing page through Caddy; `/api/games` has Holdfast and Outpost with the manifest titles | 200 |
| `GET /api/health` and `GET /api/version` through Caddy | `{"ok": true}`; commit `4c11bf5b1122`, engine API 0.2.23, protocol 12 |
| Table count without `--max-matches` | 52 = 2 for each of the 26 CPUs |
| Ports that listen on an address other than loopback | only 80 |
| `POST /api/match` Holdfast and Outpost (computer mode), then the headless native client joins each through `/m/<token>` and `/w/<token>/` | welcomed, slot 0, both games |
| `/__auth` from outside, and a wrong token | 404 |
| Update: a Holdfast match runs with a client; `install.sh` runs again | exit 0 in 4.2 s; the client was disconnected; no match server left; the old token gives 404 (launcher and Caddy); a new match starts and a client joins it |
| `install.sh turts.localhost` (Caddy internal certificate authority) | exit 0; the certificate issuer is "Caddy Local Authority"; HTTP gives 308 to HTTPS; `POST /api/match` gives an https and a wss address; the advertisement through the token path gives 200; the WebSocket upgrade through TLS (curl, HTTP/1.1) gives `101 Switching Protocols` |
| `uninstall.sh --no-systemd` | files removed, processes stopped, the earlier Caddyfile is back |

The unit file: `systemd-analyze verify scripts/host/turts-host.service` prints nothing and exits 0 for the unit. The same
command on a copy with `Restart=sometimes` prints `Failed to parse service restart specifier, ignoring: sometimes` (it also
exits 0, so the check is the empty output, not the exit code).

## Defects that the proof found (and that are repaired)

The first run (`host-deploy-proof-red-first-run.log`) was red:

1. Caddy 2.6.2, the package of Ubuntu 24.04, refused `stream_close_delay` (Caddy 2.7 added it). `install.sh` now removes that one line for a Caddy
   older than 2.7 and says so. The Caddyfile of the repository is unchanged, so a Caddy 2.7 or newer keeps the line.
2. A second run of `install.sh` waited 30 seconds for a launcher that was a zombie (the container had no init, and `kill -0`
   is true for a zombie). `install.sh` now reads the process state and counts a zombie as stopped; the proof container uses `--init`.
3. The check for the end of an old launcher (`pgrep -f turts_host.py`) found its own command line. The pattern is now `[t]urts_host.py`.
4. The HTTP redirect check used `curl -L` with no redirect allowed and the WebSocket check used HTTP/2. Both were fixed in the proof script.

## NOT RUN

- Real TLS for a real domain (ACME, a public certificate). It needs a public name and the internet. Only the internal
  certificate authority of Caddy was used.
- The systemd service itself (`systemctl start turts-host`): the container has no systemd, and a start on this computer needs
  root. The unit file passed `systemd-analyze verify` only. `install.sh` without `--no-systemd` was not run.
- The native client over HTTPS and WSS: it uses the built-in web roots of `ureq` and does not trust a local certificate
  authority (`cannot fetch https://...: invalid peer certificate: UnknownIssuer`). curl proved the routes with the local CA.
- A browser (Chrome with WebGPU) against the bundle. The browser client files are in the bundle and are served (landing
  page, `dist/`), but no page of the bundle was opened in a browser in this proof.
- Caddy 2.11.9 on the bundle Caddyfile (the version of the host README): this proof used Caddy 2.6.2 only.
- Debian (only Ubuntu 24.04 was used).
