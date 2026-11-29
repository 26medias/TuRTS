#!/usr/bin/env bash
# Remove what install.sh made: the services, /opt/turts, /etc/turts and the Caddyfile of install.sh (your earlier
# Caddyfile comes back if install.sh saved one). It keeps the user "turts", the state folder /var/lib/turts-host and the
# packages (python3, caddy). --purge also removes the user and the state folder. --no-systemd is the form for a
# container with no systemd (see install.sh).
#
#   sudo ./uninstall.sh [--purge] [--no-systemd]
set -euo pipefail
PURGE=0
SYSTEMD=1
while (($#)); do
    case "$1" in
        --purge) PURGE=1; shift ;;
        --no-systemd) SYSTEMD=0; shift ;;
        *) echo "usage: sudo ./uninstall.sh [--purge] [--no-systemd]" >&2; exit 2 ;;
    esac
done
((EUID == 0)) || { echo "uninstall: run it as root" >&2; exit 1; }
say() { echo "uninstall: $*"; }
alive() { # a zombie that nobody reaped (a container with no init) counts as stopped
    local state
    state="$(sed -n 's/^State:[[:space:]]*\(.\).*/\1/p' "/proc/$1/status" 2>/dev/null)"
    [[ -n "$state" && "$state" != Z ]]
}
stop_plain() { # a pid file, a word that the command line must contain
    local pid
    pid="$(cat "$1" 2>/dev/null || true)"
    [[ "$pid" =~ ^[0-9]+$ ]] || return 0
    tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | grep -q -- "$2" || return 0
    kill -TERM "$pid" || true
    for _ in $(seq 1 300); do alive "$pid" || break; sleep 0.1; done
    ! alive "$pid" || kill -KILL "$pid" || true
}
if ((SYSTEMD)); then
    systemctl disable --now turts-host 2>/dev/null || true
    rm -f /etc/systemd/system/turts-host.service
    systemctl daemon-reload 2>/dev/null || true
else
    stop_plain /run/turts/host.pid turts_host.py
    stop_plain /run/turts/caddy.pid caddy
    rm -rf /run/turts /var/log/turts
fi
CADDYFILE=/etc/caddy/Caddyfile
if [[ -f "$CADDYFILE" ]] && grep -q "^# Managed by the TuRTS install.sh" "$CADDYFILE"; then
    if [[ -f "$CADDYFILE.before-turts" ]]; then mv "$CADDYFILE.before-turts" "$CADDYFILE"; say "your earlier Caddyfile is back"; else rm -f "$CADDYFILE"; fi
    if ((SYSTEMD)); then systemctl reload caddy 2>/dev/null || systemctl restart caddy 2>/dev/null || true; fi
fi
rm -rf /opt/turts /opt/turts.new /opt/turts.old /etc/turts
if ((PURGE)); then
    rm -rf /var/lib/turts-host
    id turts >/dev/null 2>&1 && userdel turts 2>/dev/null || true
    say "removed the user and the state folder"
fi
say "done. python3 and caddy stay installed (apt-get remove caddy removes caddy)."
