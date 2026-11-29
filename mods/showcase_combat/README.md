# Combat showcase

The simplest match that shows the combat mechanisms of engine API 0.2.26. It uses plain shapes and no art.
It is the modder's example for these four features (guide: `docs/modding/guide.md`, "Combat mechanisms of API 0.2.26").

| Feature | Where to look | What to see in the match |
| --- | --- | --- |
| Flight (G4) | `units/drone.ron` (`movement.layer`), `units/flak.ron` (`targets.layers`), `maps/arena.ron` (the wall) | The blue Attack Drones fly over the wall (ground units use the gap). The Tanks and Riflemen cannot hit a Drone (`layers` is `Ground` by default). Only the Flak Turret (`layers: Air`) shoots them. In the browser a Drone is drawn 5 units above the ground. |
| Status effects (G5) | `units/sapper.ron` (`weapon.on_hit`) | The EMP Sapper stuns a machine for 3 seconds (it cannot move or fire; a cyan marker shows above it) and slows every target to half speed for 5 seconds (an orange marker). A Rifleman is a person, so the stun does not apply to it. Select the unit: the Activity line shows the effect. |
| Take control (G6) | `units/hacker.ron` (`weapon.convert`) | The Hacker stays in range of a machine for 4 seconds, and the machine changes owner. Damage to the Hacker starts the channel again (`break_on_damage`). |
| Fields (G2) | `units/pylon.ron` (`field`) | A machine within 9 units of an own Grid Pylon does 6 more damage per hit, takes 3 less damage from each hit, and gets back 5 health each second. Select a Tank near the Pylon: the weapon line shows `(field +6)`. |

Both armies start with an attack-move order toward the other Headquarters (`start_order` in `maps/arena.ron`), so the match plays with no input. Run it with two computer players (see "Run many matches fast" in the guide). The match ends when one Headquarters dies.

The manifest licence is `LicenseRef-TBD`, as in the other packages of this repository. The two icons in `assets/` are the 1 by 1 pixel images of `mods/template`.
