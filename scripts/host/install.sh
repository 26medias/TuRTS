#!/usr/bin/env bash
# Install or update the TuRTS match host on a fresh Debian or Ubuntu server. Run it as root, in the
# unpacked bundle (scripts/host/package-host.sh makes the bundle), with the domain as the argument:
#
#   sudo ./install.sh play.example.org
#
# What it does: checks the bundle, installs python3, curl and caddy from the distribution packages,
# makes the unprivileged user "turts", installs the bundle under /opt/turts, writes /etc/caddy/Caddyfile
# with the domain and /etc/turts/host.env, installs and starts the services (turts-host and caddy), waits
# until the launcher answers GET /api/health, and prints the address. It does not change the firewall:
# open TCP 80 and 443 yourself, and no other port.
#
# A second run is an update: it stops the launcher (SIGTERM: the launcher stops each running match
# server, so each match ends), replaces /opt/turts, and starts the launcher again. If the new launcher does
# not answer, it puts the old files back and starts them. /etc/turts/host.env keeps your TURTS_EXTRA_ARGS.
#
# Options (for a test on a private network; a real server needs none of them):
#   --no-tls       Caddy serves plain HTTP at http://DOMAIN (no certificate, no redirect to https).
#   --no-systemd   start the launcher and Caddy as plain processes (pid files in /run/turts, logs in
#                  /var/log/turts), for a container that has no systemd. Caddy runs as root in this mode.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PREFIX=/opt/turts
STATE=/var/lib/turts-host
CONF=/etc/turts
RUN=/run/turts
LOGS=/var/log/turts
LAUNCHER_PORT=8080
TLS=1
SYSTEMD=1
DOMAIN=""

say() { echo "install: $*"; }
die() { echo "install: $*" >&2; exit 1; }
usage() { echo "usage: sudo ./install.sh [--no-tls] [--no-systemd] DOMAIN" >&2; exit 2; }

while (($#)); do
    case "$1" in
        --no-tls) TLS=0; shift ;;
        --no-systemd) SYSTEMD=0; shift ;;
        -*) usage ;;
        *) [[ -z "$DOMAIN" ]] || usage; DOMAIN="$1"; shift ;;
    esac
done
[[ -n "$DOMAIN" ]] || usage
# A host name or an IP address: letters, digits, dots and hyphens. No scheme, no port, no path.
[[ "$DOMAIN" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$ && "$DOMAIN" != *..* ]] || die "'$DOMAIN' is not a domain name"
((EUID == 0)) || die "run it as root (sudo ./install.sh $DOMAIN)"
. /etc/os-release 2>/dev/null || die "no /etc/os-release"
[[ "${ID:-}" =~ ^(debian|ubuntu)$ || "${ID_LIKE:-}" == *debian* ]] || die "this script supports Debian and Ubuntu only (found: ${PRETTY_NAME:-unknown})"
for file in bin/turts_server bin/turts-pack dist/index.html games/games.json host/turts_host.py host/landing.html \
    Caddyfile turts-host.service version.json SHA256SUMS; do
    [[ -e "$HERE/$file" ]] || die "the bundle is incomplete: $file is missing"
done
(cd "$HERE" && sha256sum --check --quiet SHA256SUMS) || die "a file of the bundle does not match SHA256SUMS"

# --- packages -----------------------------------------------------------------------------------------------
say "installing python3, curl and caddy from the distribution packages"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends python3 curl ca-certificates caddy >/dev/null
command -v caddy >/dev/null || die "caddy is not installed"
CADDY_VERSION="$(caddy version | awk '{print $1}')"
say "caddy $CADDY_VERSION"

# --- user and folders ---------------------------------------------------------------------------------------
id turts >/dev/null 2>&1 || useradd --system --user-group --home-dir "$STATE" --no-create-home --shell /usr/sbin/nologin turts
install -d -o turts -g turts -m 0700 "$STATE"
install -d -m 0755 "$CONF"

# --- stop and start helpers ----------------------------------------------------------------------------------
alive() { # true for a running process; a zombie that nobody reaped (a container with no init) counts as stopped
    local state
    state="$(sed -n 's/^State:[[:space:]]*\(.\).*/\1/p' "/proc/$1/status" 2>/dev/null)"
    [[ -n "$state" && "$state" != Z ]]
}
pid_of() { # a pid file that names a live process whose command line contains the word, or nothing
    local file="$1" word="$2" pid
    [[ -f "$file" ]] || return 0
    pid="$(cat "$file" 2>/dev/null || true)"
    [[ "$pid" =~ ^[0-9]+$ ]] || return 0
    if tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | grep -q -- "$word"; then echo "$pid"; fi
}
stop_launcher() {
    local pid
    if ((SYSTEMD)); then
        systemctl stop turts-host 2>/dev/null || true
    else
        pid="$(pid_of "$RUN/host.pid" turts_host.py)"
        if [[ -n "$pid" ]]; then
            kill -TERM "$pid" || true
            for _ in $(seq 1 300); do alive "$pid" || break; sleep 0.1; done
            alive "$pid" && { say "the launcher did not stop in 30 s: killing it"; kill -KILL "$pid" || true; }
        fi
    fi
    # After a clean stop no match server is left. The launcher also stops leftovers by itself at its next start.
    if pgrep -f "^$PREFIX/bin/turts_server" >/dev/null 2>&1; then say "warning: a match server still runs; the launcher stops it at start"; fi
}
start_launcher() {
    if ((SYSTEMD)); then
        systemctl enable turts-host >/dev/null 2>&1
        systemctl restart turts-host
    else
        mkdir -p "$RUN" "$LOGS"
        setsid bash -c ". $CONF/host.env; echo \$\$ >$RUN/host.pid; exec setpriv --reuid=turts --regid=turts --init-groups /usr/bin/python3 $PREFIX/host/turts_host.py \$TURTS_HOST_ARGS \$TURTS_EXTRA_ARGS" \
            >>"$LOGS/host.log" 2>&1 </dev/null &
    fi
}
wait_health() {
    for _ in $(seq 1 150); do
        curl -fsS --max-time 2 "http://127.0.0.1:$LAUNCHER_PORT/api/health" >/dev/null 2>&1 && return 0
        sleep 0.2
    done
    return 1
}

# --- files --------------------------------------------------------------------------------------------------
say "copying the bundle to $PREFIX"
rm -rf "$PREFIX.new"
mkdir "$PREFIX.new"
cp -a "$HERE/bin" "$HERE/dist" "$HERE/games" "$HERE/host" "$HERE/version.json" "$PREFIX.new/"
chown -R root:root "$PREFIX.new"
chmod -R go-w "$PREFIX.new"

if [[ "$TLS" == 1 ]]; then SITE="$DOMAIN"; ORIGIN="https://$DOMAIN"; else SITE="http://$DOMAIN"; ORIGIN="http://$DOMAIN"; fi
EXTRA="$(sed -n 's/^TURTS_EXTRA_ARGS="\(.*\)"$/\1/p' "$CONF/host.env" 2>/dev/null || true)"
cat >"$CONF/host.env.new" <<ENV
# Written by install.sh (the bundle $(sed -n 's/.*"commit": *"\([^"]*\)".*/\1/p' "$HERE/version.json")). A new run of install.sh rewrites TURTS_HOST_ARGS and keeps TURTS_EXTRA_ARGS.
TURTS_HOST_ARGS="--prepared $PREFIX --out $STATE --port $LAUNCHER_PORT --routing prefix --public-origin $ORIGIN --trust-forwarded --games-file $PREFIX/games/games.json"
# Your own launcher options, for example: --max-matches 4 --idle-minutes 10 (turts_host.py --help)
TURTS_EXTRA_ARGS="$EXTRA"
ENV

CADDYFILE=/etc/caddy/Caddyfile
MARK="# Managed by the TuRTS install.sh"
install -d /etc/caddy
if [[ -f "$CADDYFILE" ]] && ! grep -q "^$MARK" "$CADDYFILE" && [[ ! -f "$CADDYFILE.before-turts" ]]; then
    cp -a "$CADDYFILE" "$CADDYFILE.before-turts"
    say "your earlier Caddyfile is saved as $CADDYFILE.before-turts"
fi
{ echo "$MARK. Domain: $DOMAIN. Do not edit: install.sh rewrites this file."; sed "s|{\$TURTS_SITE:localhost}|$SITE|" "$HERE/Caddyfile"; } >"$CADDYFILE.new"
grep -q "^$SITE {" "$CADDYFILE.new" || die "could not put the domain in the Caddyfile"
# stream_close_delay (keep open games when Caddy reloads its config) needs Caddy 2.7. An older package (Debian 12 and
# Ubuntu 24.04 have 2.6.2) refuses it, so the line is left out for an older Caddy. forward_auth needs 2.5.2.
CADDY_NUMBER="${CADDY_VERSION#v}"
if [[ "$(printf '%s\n' 2.7.0 "$CADDY_NUMBER" | sort -V | head -n1)" != 2.7.0 ]]; then
    sed -i '/stream_close_delay/d' "$CADDYFILE.new"
    say "caddy $CADDY_VERSION is older than 2.7: the Caddyfile has no stream_close_delay (a reload of Caddy then ends open games; install.sh restarts Caddy only when it updates, and the update ends all matches)"
fi
caddy validate --config "$CADDYFILE.new" --adapter caddyfile >/dev/null 2>"$CADDYFILE.check" \
    || { cat "$CADDYFILE.check" >&2; rm -f "$CADDYFILE.new" "$CADDYFILE.check"; die "caddy $CADDY_VERSION refuses the Caddyfile of the bundle (the bundle needs Caddy 2.5.2 or newer; see README.md)"; }
rm -f "$CADDYFILE.check"

# --- swap and start -----------------------------------------------------------------------------------------
say "stopping the launcher and its matches (if it runs)"
stop_launcher
rm -rf "$PREFIX.old"
[[ ! -d "$PREFIX" ]] || mv "$PREFIX" "$PREFIX.old"
mv "$PREFIX.new" "$PREFIX"
[[ ! -f "$CONF/host.env" ]] || cp -a "$CONF/host.env" "$CONF/host.env.old"
mv "$CONF/host.env.new" "$CONF/host.env"
mv "$CADDYFILE.new" "$CADDYFILE"
if ((SYSTEMD)); then
    install -m 0644 "$HERE/turts-host.service" /etc/systemd/system/turts-host.service
    systemctl daemon-reload
fi
say "starting the launcher"
start_launcher
if ! wait_health; then
    say "the new launcher does not answer GET /api/health"
    if [[ -d "$PREFIX.old" ]]; then
        say "putting the old files back"
        stop_launcher
        rm -rf "$PREFIX"; mv "$PREFIX.old" "$PREFIX"
        [[ ! -f "$CONF/host.env.old" ]] || mv "$CONF/host.env.old" "$CONF/host.env"
        start_launcher
        wait_health && say "the old version runs again"
    fi
    ((SYSTEMD)) && journalctl -u turts-host -n 20 --no-pager >&2 || tail -n 20 "$LOGS/host.log" >&2 || true
    die "update failed"
fi
rm -rf "$PREFIX.old" "$CONF/host.env.old"

say "starting caddy"
if ((SYSTEMD)); then
    systemctl enable caddy >/dev/null 2>&1
    systemctl restart caddy
else
    mkdir -p "$RUN" "$LOGS"
    old="$(pid_of "$RUN/caddy.pid" caddy)"
    if [[ -n "$old" ]]; then kill -TERM "$old" || true; for _ in $(seq 1 100); do alive "$old" || break; sleep 0.1; done; fi
    setsid bash -c "echo \$\$ >$RUN/caddy.pid; exec caddy run --config $CADDYFILE --adapter caddyfile" >>"$LOGS/caddy.log" 2>&1 </dev/null &
    for _ in $(seq 1 100); do curl -sS --max-time 1 -o /dev/null "http://127.0.0.1:2019/config/" 2>/dev/null && break; sleep 0.1; done
fi

VERSION="$(curl -fsS "http://127.0.0.1:$LAUNCHER_PORT/api/version" 2>/dev/null || echo unknown)"
say "done. Version: $VERSION"
say "URL: $ORIGIN/"
say "Open TCP 80 and 443 on the firewall (and no other port). Logs: journalctl -u turts-host -u caddy (or $LOGS in --no-systemd mode)."
