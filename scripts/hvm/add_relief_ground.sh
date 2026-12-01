#!/usr/bin/env bash
# Dress the relief map of a copy of the package hvm (API 0.2.37): the cliff texture, the cliff look, the ramps, and
# the decoration and layers with the keep-outs of the height steps.
#
#     bash scripts/hvm/add_relief_ground.sh [PACKAGE_DIR]        (default: mods/hvm)
#
# Run it after the map has a `terrain:` block (the relief of the design agent). It is safe to run again: each step
# writes the same result a second time. It changes only these files of the package: assets/ground/cliff_rock.png,
# assets/assets.ron (one image line), manifest.ron (engine_api), assets/CREDITS.md (one line) and maps/front.ron
# (the block between the markers `// ground:begin` and `// ground:end`).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PKG="${1:-$ROOT/mods/hvm}"
grep -q "terrain: Some((" "$PKG/maps/front.ron" || { echo "the map has no terrain block: nothing to do" >&2; exit 1; }
python3 -I -B "$ROOT/scripts/hvm/make_cliff_texture.py" "$PKG/assets/ground"
python3 -I -B "$ROOT/scripts/hvm/make_ground_map.py" --map "$PKG/maps/front.ron"
if ! grep -q '"cliff_rock"' "$PKG/assets/assets.ron"; then
    sed -i '/"ground_gravel", path: "assets\/ground\/ground_gravel.png", nine_slice: None),/a\        (id: "cliff_rock", path: "assets/ground/cliff_rock.png", nine_slice: None),' "$PKG/assets/assets.ron"
fi
sed -i 's/engine_api: "^0\.2\.[0-9]*"/engine_api: "^0.2.37"/' "$PKG/manifest.ron"
if ! grep -q "cliff_rock.png" "$PKG/assets/CREDITS.md"; then
    printf '%s\n' 'Cliff texture (API 0.2.37): `assets/ground/cliff_rock.png` is made by `scripts/hvm/make_cliff_texture.py` (procedural: strata, wandering joints and filtered noise, seamless, 1024 by 1024; no image model and no outside file).' >> "$PKG/assets/CREDITS.md"
fi
