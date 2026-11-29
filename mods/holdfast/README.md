# Holdfast

A short castle skirmish for the browser. Build up, hold the first attack, then destroy the enemy castle.
The computer opponent (the computer package, see below) builds, gathers, trains a mixed army, and attacks in waves. A match lasts about 8 to 15 minutes.

## The game

- Drag a box around your Villagers and right-click a tree stand. Each log gives one credit.
  The near stands run dry after about ten minutes. Take the stands in the middle of the map.
- Select the castle. Train Villagers, then build a Barracks and a Tower.
  Right-click a tree stand with the castle selected: that stand is the rally point, and each new Villager goes there and cuts timber with no further order.
- Train Crossbowmen, Swordsmen and Warriors at the Barracks.
  Crossbowmen beat Warriors. Swordsmen beat Crossbowmen. Warriors beat Swordsmen and break buildings.
- Fog of war is on. You see only what your units and buildings see.
- Lose your castle and you lose the match. Destroy the enemy castle to win.

Keys: left-click selects, drag a box for a group, right-click moves, gathers or attacks.
With the castle selected: V trains a Villager, B places a Barracks, T places a Tower. With a Barracks selected: X trains a
Crossbowman, W a Swordsman, F a Warrior. The key shows on each button. A hint line at the bottom of the map teaches the first
steps and goes away when you did them. An alert line says when a Villager is idle (a click selects it), when a building is
finished, when a training queue is empty, and when you cannot pay ("Not enough credits.").
Arrow keys or the screen edge pan. The wheel zooms. Space centres on the selection.
Ctrl and a digit set a group. J jumps to the last attack alert. F1 shows the guide. F10 opens the menu.

## Design notes (package data only)

- Package id `holdfast`. It is a copy of the Skirmish package with new content. The Skirmish package is unchanged.
- Map `maps/field.ron`: 128 by 96, fog of war (`visibility`), three tree stands for each player and five neutral stands.
- Both slots start equal: 200 credits, five Villagers and one Crossbowman, one Castle (`holdfast:base`, sight radius 26).
  The build area is 16; a building site needs its whole check area to be visible.
- Damage has three types and four armour classes (`combat.ron`): pierce, blade and crush against light, medium, heavy and structure.
- The computer profile (`bots/opponent.ron`) builds a Barracks, a Tower and a second Barracks, keeps five Villagers,
  and sends its whole army when it has 16 units. After a failed wave it rebuilds and attacks again. The profile is the only
  place that sets how hard the computer is. The slot data (`maps/field.ron`) is equal for both slots.
- The computer cannot scout: the bot API has no scouting goal and no fixed attack target. A squad moves only to a
  target that its slot sees or remembers (`crates/turts_bot/src/controllers/squads.rs`, lines 91 to 103). A computer with the
  normal castle never sees a player who sits still. So there are two packages from one source:
  - **Friend package** (`mods/holdfast` as it is): two equal Castles, sight 26 each. Use it for "Play with a friend".
    The computer button of this package gives a computer that builds and defends but never attacks. Do not offer it.
  - **Computer package**: the same files, but the computer's castle is the unit `holdfast:keep` (same look, same rules,
    sight radius 100). Make it with the commands below. A package has exactly one map, so a second package is the only way.
    A person who joins slot 1 of this package sees the whole map: use it for the computer match only.

        S=$(mktemp -d); cp -a mods/holdfast "$S/holdfast"
        sed -i 's/(unit: "holdfast:base", owner_slot: 1/(unit: "holdfast:keep", owner_slot: 1/' "$S/holdfast/maps/field.ron"
        turts-pack "$S/holdfast"   # writes $S/holdfast.tar
- Art sources and licences are in `assets/CREDITS.md`.
