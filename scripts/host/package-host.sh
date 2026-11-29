#!/usr/bin/env bash
# Make the server bundle: one folder (and OUT.tar.gz) with everything that a server needs to host
# the browser game. Copy the .tar.gz to a fresh Debian or Ubuntu server and run install.sh in it.
#
#   scripts/host/package-host.sh OUT [--no-build]
#
#   bin/turts_server, bin/turts-pack   the match server and the packer (release builds)
#   dist/                              the browser client, with .gz sidecars
#   games/*.tar, games/games.json      the release games (holdfast, outpost), packed by bin/turts-pack of this
#                                      folder; games.json has the descriptions of scripts/host/games.tsv, and the
#                                      title of each game comes from the title of its package manifest
#   host/turts_host.py, host/landing.html, Caddyfile, turts-host.service, install.sh, uninstall.sh, README.md
#   version.json                       source commit, engine API version, protocol version, build time
#                                      (the launcher shows it at GET /api/version)
#
# The build is the prepare step of the browser runs (scripts/mc-browser.sh --prepare; the same cargo and trunk
# commands and the same gzip sidecars), so there is one build path. The desktop folder uses the same
# game packing (scripts/package_lib.sh). OUT must not exist or must be empty. CARGO_TARGET_DIR names the
# target folder (default: target in the repository). The prepare step needs a clean, committed tree.
# --no-build takes the release binaries from the target folder and the browser client from
# crates/turts_client_web/dist (or TURTS_CLIENT_DIST), builds nothing, and does not check that they match the source.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$ROOT/scripts/package_lib.sh"

usage() {
    echo "usage: scripts/host/package-host.sh OUT [--no-build]" >&2
    exit 2
}
(($# >= 1)) || usage
OUT="$1"
shift
BUILD=1
while (($#)); do
    case "$1" in
        --no-build) BUILD=0; shift ;;
        *) usage ;;
    esac
done
if [[ -e "$OUT" ]] && [[ -n "$(ls -A "$OUT" 2>/dev/null || true)" ]]; then
    echo "package-host: $OUT exists and is not empty" >&2
    exit 2
fi
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
export CARGO_TARGET_DIR="$TARGET"
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/turts-package-host.XXXXXX")"
trap 'rm -rf "$SCRATCH"' EXIT

mkdir -p "$OUT/bin" "$OUT/games" "$OUT/host"
if ((BUILD)); then
    # No Chrome and no Node are needed for the build (the prepare step starts neither).
    TURTS_BUILD_ONLY=1 bash "$ROOT/scripts/mc-browser.sh" mods/holdfast --prepare "$SCRATCH/prepared" >"$SCRATCH/prepare.log" 2>&1 \
        || { cat "$SCRATCH/prepare.log" >&2; exit 1; }
    cp "$SCRATCH/prepared/bin/turts_server" "$SCRATCH/prepared/bin/turts-pack" "$OUT/bin/"
    cp -a "$SCRATCH/prepared/dist" "$OUT/dist"
else
    for binary in turts_server turts-pack; do
        [[ -x "$TARGET/release/$binary" ]] || { echo "package-host: $TARGET/release/$binary is missing (build it, or run without --no-build)" >&2; exit 1; }
        cp "$TARGET/release/$binary" "$OUT/bin/"
    done
    CLIENT_DIST="${TURTS_CLIENT_DIST:-$ROOT/crates/turts_client_web/dist}"
    [[ -f "$CLIENT_DIST/index.html" ]] || { echo "package-host: $CLIENT_DIST is missing (run trunk build --release in crates/turts_client_web)" >&2; exit 1; }
    cp -a "$CLIENT_DIST" "$OUT/dist"
    python3 -B "$ROOT/scripts/compress_web.py" "$OUT/dist" >/dev/null
fi
chmod 0755 "$OUT/bin/turts_server" "$OUT/bin/turts-pack"

# The games, packed by the packer of this folder (the one that a modder can run on the server).
pack_release_games "$OUT/bin/turts-pack" "$OUT/games"
python3 -I -B - "$ROOT/scripts/host/games.tsv" "$OUT/games/games.json" "${RELEASE_GAMES[@]}" <<'PYGAMES'
import json, sys
tsv, out, *names = sys.argv[1:]
rows = dict(line.rstrip("\n").split("\t", 1) for line in open(tsv) if line.strip())
games = []
for name in names:
    if name not in rows or not 0 < len(rows[name]) <= 200:
        raise SystemExit(f"package-host: scripts/host/games.tsv needs a description of 1 to 200 characters for {name}")
    games.append({"name": name, "title": "", "description": rows[name], "package": f"{name}.tar"})
json.dump({"games": games}, open(out, "w"), indent=2)
open(out, "a").write("\n")
PYGAMES

# The files of the host: the launcher, the landing page, the proxy and service files, the scripts, the text.
install -m 0644 "$ROOT/scripts/host/turts_host.py" "$ROOT/scripts/host/landing.html" "$OUT/host/"
install -m 0644 "$ROOT/scripts/host/Caddyfile" "$ROOT/scripts/host/turts-host.service" "$OUT/"
install -m 0755 "$ROOT/scripts/host/install.sh" "$ROOT/scripts/host/uninstall.sh" "$OUT/"
install -m 0644 "$ROOT/scripts/host/BUNDLE-README.md" "$OUT/README.md"

# version.json: what the launcher shows at GET /api/version.
commit="$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)"
if [[ -n "$(git -C "$ROOT" status --porcelain --untracked-files=no 2>/dev/null)" ]]; then commit="$commit-dirty"; fi
engine_api="$(sed -n 's/^pub const ENGINE_API_VERSION: &str = "\(.*\)";/\1/p' "$ROOT/crates/turts_mod_api/src/lib.rs")"
protocol="$(sed -n 's/^pub const NET_PROTOCOL_VERSION: u32 = \([0-9]*\);/\1/p' "$ROOT/crates/turts_net_protocol/src/lib.rs")"
[[ -n "$engine_api" && -n "$protocol" ]] || { echo "package-host: cannot read the API or protocol version from the source" >&2; exit 1; }
python3 -I -B - "$OUT/version.json" "$commit" "$engine_api" "$protocol" <<'PYVERSION'
import datetime, json, sys
out, commit, engine_api, protocol = sys.argv[1:]
built = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
json.dump({"commit": commit, "engine_api": engine_api, "protocol": int(protocol), "built_utc": built}, open(out, "w"))
open(out, "a").write("\n")
PYVERSION

(cd "$OUT" && find . -type f ! -name SHA256SUMS | sort | xargs sha256sum >SHA256SUMS)
OUT_ABS="$(cd "$OUT" && pwd)"
tar -C "$(dirname "$OUT_ABS")" -czf "$OUT_ABS.tar.gz" "$(basename "$OUT_ABS")"
echo "package-host: $OUT_ABS"
echo "package-host: $OUT_ABS.tar.gz"
cat "$OUT/version.json"
du -sh "$OUT" "$OUT_ABS.tar.gz"
