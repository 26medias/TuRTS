# Research showcase (API 0.2.31)

The smallest match that shows every effect of a technology on a stat (`StatModifier`). The units are plain shapes; no art file. It is made from
`mods/showcase_bots`. See "Research effects (API 0.2.31)" in [docs/modding/guide.md](../../docs/modding/guide.md) for the rules.

Pack it from a scratch copy (the packer writes `DIR.tar` next to `DIR`):

    S=$(mktemp -d); cp -a mods/showcase_research "$S/showcase_research"; turts-pack "$S/showcase_research"

Both sides start with a Command post, three Workers, and six Riflemen. Slot 0 also has a Medic. Each side has 600 metal. Build a Laboratory
(Command post, "Laboratory"); it researches the 12 technologies (60 metal and 6 seconds each, one at a time).

## What to look at

| Technology | Effect (`technologies/`) | What you see |
| --- | --- | --- |
| Swift boots | `MoveSpeed` Rifleman +25 percent | The speed of a Rifleman is 4.0, then 5.0, with the marker `(upgraded)`. All Riflemen change at once. |
| Far sight | `SightRadius` Rifleman +4 (`Add(4000)`) | The sight of a Rifleman is 12, then 16: the fog opens farther. |
| Thick hide | `MaxHealth` Rifleman +20 | The maximum is 100, then 120. A hurt Rifleman gets +20 health too (never above 120). A new Rifleman has 120. |
| Long barrel | `WeaponRange` Rifleman +1.5 | The range is 6.0, then 7.5. The Rifleman fires from farther away. |
| Quick trigger | `WeaponCooldown` Rifleman -25 percent | The time between shots goes from 800 ms (16 ticks) to 600 ms (12 ticks). |
| Fast drill | `ProductionTime` Barracks -30 percent (every recipe); Command post, `train_worker` only, -20 percent | The Rifleman takes 4.2 s instead of 6 s. The Worker takes 4 s. The Medic still takes 5 s (the recipe filter). The menu row shows the new time and the word `Upgraded`. |
| Rich pylons | `SupplyProvided` Pylon, food +2 | A Pylon gives 8 food instead of 6: the Pylon that stands and a new one. |
| Wide survey | `BuildRadius` Command post +10 | A site can stand 10 farther from the Command post (the radius is 14, then 24, from the edge). |
| Bulk buying | `RecipeCost` Barracks, `train_rifle`, metal -20 percent | A Rifleman costs 40 metal instead of 50. The cancel of a job gives back 40. |
| Fast hands | `GatherRate` Worker +50 percent | A Worker gathers 6 ore each second instead of 4. |
| Big backpack | `CarryAmount` Worker +10 | The Worker carries 20 instead of 10. |
| Field medicine | `RepairRate` Medic +2 health each second | The Medic repairs 6 health each second instead of 4. |

Select a Rifleman, the Command post or a Barracks after a research: the panel at the top left shows the new value with `(upgraded)` beside it
(`PrimaryUpgraded` in `interface/hud.ron`). The menu rows show `Upgraded` (`ItemField::Upgraded`).

The guide (F1) has two pages for the lobby option `style` of `match.ron`: "economy" and "army". Each choice shows its own first steps
(`guide[].visible` with `SlotOption`).

The computer player (`bots/opponent.ron`) builds a Laboratory and researches 11 of the technologies one after the other (the Medic technology is for a
person). Watch two bots (see section 9 of the guide): copy the package, pack, and run
`turts_server server.ron --bot 0,showcase_research:opponent,1 --bot 1,showcase_research:opponent,2 --max-speed --exit-at-match-end --stats stats.json`.

Tests: `cargo test --release -p turts_pack --test research_effects --test research_validation` (each test says which defect makes it red), and
`cargo test --release -p turts_client --lib widgets::sources` for the panel and the menu.

The audit follows the research: `turts_server ... --audit` checks a match of this package (the line at the end names the technologies that it checked), and
`cargo test --release -p turts_server --test engine_audit_research` runs a scripted match with all 12 technologies, once for each stat with an engine that gives a wrong value
(the audit must stop it). The audit does not accept a player Repair order yet, so the Medic repairs next to its target in that match.
