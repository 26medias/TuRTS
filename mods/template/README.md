# Template game

The smallest complete game package: one Headquarters, one Worker, one ore node, one Barracks, one Fighter,
a computer opponent, a HUD, key bindings, one map, and a win rule (destroy the enemy Headquarters).

The file `scripts/main.rn` is a small script that the server runs during the match: a wave of fighters for the second side every 60 seconds, a
message line about it (top right of the screen), and a bounty for each kill (see "scripts/" in the guide).

Copy this folder to start a new game. The guide is [docs/modding/guide.md](../../docs/modding/guide.md).
A finished game made from this template is [mods/outpost](../outpost).

Play: train Workers at the Headquarters, right-click ore to mine, train Fighters at the Barracks,
right-click an enemy to attack.

## Art and licence

No art file is needed. The visuals are plain shapes (`visuals/`). The four icons in `assets/` are 1 by 1 pixel
placeholder images, the same bytes as `mods/base/assets/icon_order_*.png`. The manifest licence is
`LicenseRef-TBD`, as in the other packages of this repository.
