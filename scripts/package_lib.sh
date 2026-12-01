#!/usr/bin/env bash
# Sourced by scripts/package-desktop.sh and scripts/host/package-host.sh: the one way to pack the release games.
#
#   pack_release_games TURTS_PACK_BINARY OUT_GAMES_DIR
#
# Needs ROOT (the repository). Each game of RELEASE_GAMES is copied from mods/ to a scratch folder and packed
# there with the given turts-pack, so no .tar is ever left in mods/. The archives go to OUT_GAMES_DIR as
# <name>.tar. The release games are the games that the desktop folder and the server bundle both carry.
RELEASE_GAMES=(hvm holdfast outpost)

pack_release_games() {
    local packer="$1" out="$2" scratch game
    mkdir -p "$out"
    scratch="$(mktemp -d "${TMPDIR:-/tmp}/turts-pack-games.XXXXXX")"
    for game in "${RELEASE_GAMES[@]}"; do
        cp -a "$ROOT/mods/$game" "$scratch/$game"
        "$packer" "$scratch/$game" >/dev/null
        install -m 0644 "$scratch/$game.tar" "$out/$game.tar"
    done
    rm -rf "$scratch"
}
