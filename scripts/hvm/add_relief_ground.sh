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
# The cliff image: the painted texture of scripts/hvm/art when it is there (made with an image model and checked for
# seams by a person-style look at a 3 by 3 tiling), else the procedural one of make_cliff_texture.py.
if [[ -f "$ROOT/scripts/hvm/art/cliff_rock.png" ]]; then
    install -m 0644 "$ROOT/scripts/hvm/art/cliff_rock.png" "$PKG/assets/ground/cliff_rock.png"
    CLIFF_CREDIT='Cliff texture (API 0.2.37): `assets/ground/cliff_rock.png` (1024 by 1024, seamless) was generated with the OpenAI image model gpt-image-2.6-sunburst from a text prompt of the engine session on 2026-12-01, then desaturated and darkened to fit the ground (source copy: `scripts/hvm/art/cliff_rock.png`). No outside file.'
else
    python3 -I -B "$ROOT/scripts/hvm/make_cliff_texture.py" "$PKG/assets/ground"
    CLIFF_CREDIT='Cliff texture (API 0.2.37): `assets/ground/cliff_rock.png` is made by `scripts/hvm/make_cliff_texture.py` (procedural: strata, wandering joints and filtered noise, seamless, 1024 by 1024; no image model and no outside file).'
fi
# The ground of the ramps (API 0.2.38): a lighter packed earth made from the road image of the package.
python3 -I -B "$ROOT/scripts/hvm/make_ramp_texture.py" "$PKG/assets/ground"
python3 -I -B "$ROOT/scripts/hvm/make_ground_map.py" --map "$PKG/maps/front.ron"
if ! grep -q '"cliff_rock"' "$PKG/assets/assets.ron"; then
    sed -i '/"ground_gravel", path: "assets\/ground\/ground_gravel.png", nine_slice: None),/a\        (id: "cliff_rock", path: "assets/ground/cliff_rock.png", nine_slice: None),' "$PKG/assets/assets.ron"
fi
if ! grep -q '"ground_ramp"' "$PKG/assets/assets.ron"; then
    sed -i '/"cliff_rock", path: "assets\/ground\/cliff_rock.png", nine_slice: None),/a\        (id: "ground_ramp", path: "assets/ground/ground_ramp.png", nine_slice: None),' "$PKG/assets/assets.ron"
fi
sed -i 's/engine_api: "^0\.2\.[0-9]*"/engine_api: "^0.2.37"/' "$PKG/manifest.ron"
if ! grep -q "cliff_rock.png" "$PKG/assets/CREDITS.md"; then
    printf '%s\n' "$CLIFF_CREDIT" >> "$PKG/assets/CREDITS.md"
fi
if ! grep -q "ground_ramp.png" "$PKG/assets/CREDITS.md"; then
    printf '%s\n' 'Ramp ground (API 0.2.38): `assets/ground/ground_ramp.png` is made by `scripts/hvm/make_ramp_texture.py` from `road_dirt.png` (a brighter and warmer copy of the same pixels; no image model and no outside file).' >> "$PKG/assets/CREDITS.md"
fi
