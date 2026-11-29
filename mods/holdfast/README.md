# Holdfast

A short castle skirmish for the browser. Build up, hold the first attack, then destroy the enemy castle.
The computer opponent (the computer package, see below) builds, gathers, trains a mixed army, and attacks in waves. A match lasts about 8 to 15 minutes.

## The game

- Your five Villagers start the match cutting the nearest tree stand, as the workers of StarCraft 2 do. Each log gives one credit.
  To send them elsewhere, drag a box around them and right-click another tree stand.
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
- Both slots start equal: 200 credits, five Villagers (each has a `start_order` to gather from the nearest stand) and one Crossbowman, one Castle (`holdfast:base`, sight radius 26).
  The build area is 16; a building site needs its whole check area to be visible.
- Damage has three types and four armour classes (`combat.ron`): pierce, blade and crush against light, medium, heavy and structure.
- The computer has no map sight and no special castle: both sides use `holdfast:base`.
- The computer finds the player the way the standard computer players of StarCraft and Age of Empires 2 do. The map
  lists the start locations (`visibility.start_locations` in `maps/field.ron`), a fact that a person reads from the map.
  A squad with `search_starts: true` that sees no enemy walks to the nearest start location that the computer has not
  explored. Then it attacks what it sees.
- The computer profile (`bots/opponent.ron`) builds a Barracks, a Tower and a second Barracks, keeps seven Villagers, and sends its whole army when it has about 24 units.
  After a failed wave it rebuilds and attacks again.
- The computer plays a little differently each match (`variation` in `bots/opponent.ron`, API 0.2.23): each controller starts up to 30 seconds late,
  the army that starts the first attack changes by up to 18 percent (20 to 28 units), and equal targets are chosen by the seed.
- Art sources and licences are in `assets/CREDITS.md`.