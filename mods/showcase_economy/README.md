# Economy showcase (API 0.2.25)

The smallest match that shows the economy mechanisms of the engine. It is made from `mods/template`. The units are plain shapes; no art file.
Each mechanism is a capability of the engine; this package only writes data. See "Economy mechanisms (API 0.2.25)" in
[docs/modding/guide.md](../../docs/modding/guide.md).

Pack it from a scratch copy (the packer writes `DIR.tar` next to `DIR`):

    S=$(mktemp -d); cp -a mods/showcase_economy "$S/showcase_economy"; turts-pack "$S/showcase_economy"

Watch two bots (see section 9 of the guide): copy the package, change `start_when: HumanPresent` to `MatchRunning` in `bots/opponent.ron`, pack, and run
`turts_server server.ron --bot 0,showcase_economy:opponent,1 --bot 1,showcase_economy:opponent,2 --max-speed --exit-at-match-end --stats stats.json`.

## What to look at

| Gap | Where | What you see |
| --- | --- | --- |
| G3 hard limit | `units/hq.ron`, `units/barracks.ron` (`producer.when_short`: `BlockStart`), `resources/food.ron` | The Headquarters provides 4 Food, each Worker and Fighter uses 1. The 4th unit does not start: the job list shows `Not enough: Food` until a Farm (`units/farm.ron`, provides 4) is finished. |
| G11 requires | `production/train_fighter.ron` (`requires: ["showcase_economy:armory"]`) | The Barracks button `Train Fighter` is disabled with the tooltip `Needs: Armory`. The server refuses the order (`prerequisites_missing`). Build an Armory with the Headquarters; the button turns on. |

| G13 upkeep | `units/fighter.ron` (`upkeep`: 1 credit each 5 s, `DisableWeapon`) | Each Fighter costs its owner 1 credit in each 5 seconds. The engine takes the sum for all Fighters in one payment. With no credits left, no Fighter fires until a later payment succeeds. |
| G15 source in range | `units/tower.ron` (`powered_by`: a Pylon within 10, `DisableWeapon`) | Each side starts with a Tower and no Pylon: the Tower does not fire. Build a Pylon near it (`units/pylon.ron`) and it fires; destroy the Pylon and it stops on the next tick. |

| G8 auto join | `utilities/power_line.ron` (`auto_join: Some(12.0)`), `units/hq.ron` (provides power 6), `units/barracks.ron` and `units/tower.ron` (use power 4 each) | Nobody draws a power line: the Headquarters, the Barracks and the Tower are within 12 metres, so they are one network. 6 power for 8 asked: the Barracks works at 1/4 until a Generator (`units/generator.ron`, power 6) is built near them. |

The computer player (`bots/opponent.ron`) builds an Armory, a Pylon and Farms, then trains Fighters.
