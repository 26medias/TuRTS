# TuRTS server bundle

This folder holds everything that a server needs to host the browser game: the match server, the packer,
the browser client, the release games, the launcher, the landing page, the Caddy file, the systemd unit,
`install.sh` and `uninstall.sh`. `version.json` names the source commit, the engine API version and the
protocol version of the build. The launcher shows it at `GET /api/version`.

## What you need

- A fresh Debian or Ubuntu server (x86-64) and root access. The match server needs only libc6 and libgcc-s1.
- A domain name with an A (and AAAA) record that points to the server.
- TCP ports 80 and 443 open on the firewall. Open no other port: the launcher and the match servers listen on 127.0.0.1 only.
- 4 vCPU and 8 GB is the benchmark target (spec D58). See `docs/measurements/host-capacity.md` of the source tree for the numbers.

## Install

```bash
tar xzf turts-host.tar.gz && cd turts-host
sudo ./install.sh play.example.org
```

`install.sh` checks `SHA256SUMS`, installs python3, curl and caddy with `apt-get`, makes the user `turts` (no login,
no shell), copies the bundle to `/opt/turts`, writes `/etc/caddy/Caddyfile` and `/etc/turts/host.env`, starts
`turts-host` and `caddy`, waits until `GET /api/health` answers, and prints the address. Caddy gets the TLS
certificate by itself when the domain points to the server (this needs port 80 and 443 reachable from the internet).

## Update

Copy the new bundle to the server and run `sudo ./install.sh play.example.org` again. The script stops the launcher
(SIGTERM). The launcher stops each match server, so every running match ends. Then the script replaces `/opt/turts`,
starts the launcher, and waits for `/api/health`. If the new launcher does not answer, the script puts the old files
back. Your `TURTS_EXTRA_ARGS` in `/etc/turts/host.env` stay.

## Settings

`/etc/turts/host.env` has two lines. `TURTS_HOST_ARGS` is written by `install.sh`. `TURTS_EXTRA_ARGS` is yours, for
example `--max-matches 4` or `--idle-minutes 10`. `python3 /opt/turts/host/turts_host.py --help` lists the options.
Without `--max-matches` the launcher allows `--matches-per-vcpu` times the number of CPUs (the default is the measured
number of `docs/measurements/host-capacity.md`). After a change: `sudo systemctl restart turts-host`.

## Check

- `curl https://play.example.org/api/health` gives `{"ok": true}` (503 with a reason when a file of the bundle is gone).
- `curl https://play.example.org/api/version` gives the commit and the versions of the bundle.
- `curl https://play.example.org/api/status` gives the tables (free and busy) and the version.
- Logs: `journalctl -u turts-host -u caddy`.

## Caddy version

The Caddyfile was tested with Caddy 2.11.9 (a binary of the Caddy project, host README) and with Caddy 2.6.2, the
package of Ubuntu 24.04 (the proof of the bundle, `docs/measurements/host-deploy-proof.md`). It uses `forward_auth`
(Caddy 2.5.2 and newer) and `stream_close_delay` (Caddy 2.7 and newer; it keeps open games when Caddy reloads its
configuration). `install.sh` reads `caddy version`. For a Caddy older than 2.7 (Debian 12 and Ubuntu 24.04 have 2.6.2) it
leaves out the `stream_close_delay` line and says so; then a reload of Caddy ends open games, so use `restart` only when
no match runs (an update of the bundle ends all matches anyway). `install.sh` runs `caddy validate` before it changes
anything and stops with a message when the installed Caddy refuses the file. For Caddy older than 2.5.2: install a
newer Caddy from the Caddy project package repository (https://caddyserver.com/docs/install), then run `install.sh`
again. `install.sh` does not add a repository.

## Remove

`sudo ./uninstall.sh` stops the services and removes `/opt/turts`, `/etc/turts` and the Caddyfile (your earlier
Caddyfile comes back). It keeps the user, the state folder and the packages. `--purge` also removes the user and the
state folder.

## Test on a private network

`install.sh --no-tls DOMAIN` serves plain HTTP. `install.sh --no-systemd DOMAIN` starts plain processes (for a container
with no systemd; pid files in `/run/turts`, logs in `/var/log/turts`). Use `uninstall.sh --no-systemd` to remove them.
Do not use these options on a public server.
