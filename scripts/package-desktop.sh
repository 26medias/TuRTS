#!/usr/bin/env bash
# Make a folder that a person can copy to another Linux computer and run with no server and no
# web address (spec D41, solo play). The folder holds:
#
#   turts_client            the native client (a window with the game menu when you start it with no options)
#   turts_server            the headless server; the client starts it as a child process
#   games/holdfast.tar      game packages (made by turts-pack); the menu lists every .tar in games/
#   games/outpost.tar
#   README.txt              how to start it and the system libraries it needs
#
# The client reads no file of the source tree at run time: the shaders are inside the executable, the
# models, sounds and fonts come from the game package, and the default font is in the executable.
#
#   scripts/package-desktop.sh OUT_DIR [--no-build]
#
# OUT_DIR must not exist or must be empty. Without --no-build the script builds each binary with its
# own cargo command (a workspace build would unify the client features into the server). CARGO_TARGET_DIR
# names the target folder (default: target in the repository). The games are packed from scratch copies,
# so no .tar is left in mods/.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
GAMES=(holdfast outpost)

usage() {
    echo "usage: scripts/package-desktop.sh OUT_DIR [--no-build]" >&2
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

TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
if [[ -e "$OUT" ]] && [[ -n "$(ls -A "$OUT" 2>/dev/null || true)" ]]; then
    echo "package-desktop: $OUT exists and is not empty" >&2
    exit 2
fi

if ((BUILD)); then
    (cd "$ROOT" && cargo build --release --locked -p turts_server)
    (cd "$ROOT" && cargo build --release --locked -p turts_client)
    (cd "$ROOT" && cargo build --release --locked -p turts_pack)
fi
for binary in turts_client turts_server turts-pack; do
    [[ -x "$TARGET/release/$binary" ]] || { echo "package-desktop: $TARGET/release/$binary is missing (build it, or run without --no-build)" >&2; exit 1; }
done

mkdir -p "$OUT/games"
install -m 0755 "$TARGET/release/turts_client" "$OUT/turts_client"
install -m 0755 "$TARGET/release/turts_server" "$OUT/turts_server"

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/turts-package-desktop.XXXXXX")"
trap 'rm -rf "$SCRATCH"' EXIT
for game in "${GAMES[@]}"; do
    cp -a "$ROOT/mods/$game" "$SCRATCH/$game"
    "$TARGET/release/turts-pack" "$SCRATCH/$game" >/dev/null
    install -m 0644 "$SCRATCH/$game.tar" "$OUT/games/$game.tar"
done

cat >"$OUT/README.txt" <<'README'
TuRTS: play alone against the computer
======================================

Start the game
--------------
Run ./turts_client with no options. A window opens with a menu. It lists the games in the folder
"games" next to the program. Press "Play against the computer" to start a match. Press "Quit" or
close the window to stop. The program starts the server (./turts_server) by itself, on this computer
only (127.0.0.1), and stops it when you leave. You need no web address and no network.

Keep turts_client, turts_server and the folder "games" together. To add a game, copy its .tar package
(made by turts-pack) into "games".

Sound is off at the start. Press F10 in the match for the settings menu, where you can switch it on.
Your settings are in ~/.config/turts/settings.json.

From a terminal
---------------
  ./turts_client --solo games/holdfast.tar          play a package directly, with no menu
  ./turts_client --help                             all options

System libraries
----------------
Linux on x86-64 with a GPU that has a Vulkan driver. Debian or Ubuntu package names:

  libasound2 libudev1 libwayland-client0        needed to start the program
  libvulkan1 and a Vulkan driver                 the NVIDIA driver, or mesa-vulkan-drivers
  libx11-6 libxcursor1 libxi6 libxrandr2 libxkbcommon0 libxkbcommon-x11-0
                                                 the window (X11); libwayland-cursor0 for Wayland
  libgcc-s1 libc6                                 normally installed

The server needs only libc6 and libgcc-s1. This list comes from the libraries that the programs link
(ldd) and the libraries that the window and graphics code load at run time. It was checked on Ubuntu;
other systems may use other package names.

Sound devices: if the computer has no sound device the game still runs, with no sound.
README

echo "package-desktop: $OUT"
(cd "$OUT" && find . -type f | sort | xargs sha256sum && du -sh .)
if command -v ldd >/dev/null; then
    missing="$(ldd "$OUT/turts_client" 2>&1 | grep 'not found' || true)"
    [[ -z "$missing" ]] || { echo "package-desktop: missing libraries on this computer:"; echo "$missing"; }
fi
