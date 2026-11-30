# Humans against Machines: game design for release 1

Date: 2026-11-29. Status: **Proposed** (mod policy; no person approved the rules yet).
Owner: game designer seat. Source of the setting and the roster: the art handoff
`/home/julien/Data/work-dir/TuRTS/art-models/HANDOFF.md` (sections 2 and 4, CEO decisions of 2026-11-29).

Every number in this document is a **first proposal for balance runs (P)**. It is not decided.
Each engine claim cites the code or a package. `NOT TRACED` marks a claim that nobody checked.

---

## 1. The game in one page

A post-apocalyptic world. Two factions fight over metal fields in the ruins.

- **Humans have a supply problem.** Each soldier eats food. Each vehicle burns fuel. MASERs and
  lasers need reactor power. Humans can build anywhere they can see.
- **Machines have a network problem.** Machines build only inside their grid of pylons. Each unit
  uses compute. Each building uses energy. Inside the grid, Machine units repair themselves.
- **You win** when the enemy has no command center left: no Field HQ for Humans, no Compute core
  for Machines. You cannot build a second one. (Command & Conquer: lose the base core, lose the game.)
- **Match length target:** Stage A, 10 to 15 minutes. Stage B, 20 to 30 minutes
  (Age of Empires 2 and StarCraft 2 ladder games last about this long).

### As Humans

- **First 30 seconds.** Your three Supply trucks already drive to the metal field
  (StarCraft 2 start: workers start at work). You select the Field HQ and train a fourth truck.
  The first choice: a Farm (more food, so more units later) or a Barracks (soldiers now).
- **First 5 minutes.** You build Farms to raise the food limit, a Barracks, then a Vehicle
  workshop. Rifle infantry hold the field. EMP sappers kill robots fast. The first loss is
  usually a Supply truck that a robot dog catches far from the HQ.
- **Last 5 minutes.** Battle tanks with EMP sappers push into the Machine grid. You kill pylons
  first: each dead pylon removes Machine compute and grid repair. Then you kill the Compute core.

### As Machines

- **First 30 seconds.** Your Haulers mine. You select the Compute core. The first choice: a Pylon
  toward the next metal field (more compute, more grid) or a Power plant (energy for an Assembler).
- **First 5 minutes.** Pylons extend the grid. You build an Assembler inside it. Robot dogs scout
  and raid Supply trucks. Humanoid robots hold the grid edge, where they repair between fights.
- **Last 5 minutes.** Sentient tanks lead the attack. You extend pylons toward the Human base so
  that your army can fall back and repair. You kill Farms to stop Human production, then the HQ.

### Industry references for each main choice

| Choice | Shipped game that does it this way |
| --- | --- |
| Food from Farms is the unit limit | Warcraft 3 farms; Age of Empires 2 houses; StarCraft supply depots |
| Build only inside a pylon field | StarCraft (Protoss pylons) |
| Low energy slows production and turns off defences | Command & Conquer: Red Alert (low power) |
| Command center builds from a distance; lose it, lose the game | Command & Conquer (construction yard) |
| Harvester trucks carry ore to a drop-off | Command & Conquer harvesters; Age of Empires 2 mining camp |
| Damage type against armour class | Command & Conquer warheads; Age of Empires 2 bonuses |
| Engineers build, repair, and dig cover | Company of Heroes (pioneers, sandbags, tank traps); Supreme Commander engineers |
| Belts move ore to a factory | Factorio |
| Supply connected to the base gives strength | Company of Heroes (territory linked to the HQ) |
| A unit takes an enemy unit after a time near it | Age of Empires 2 (monk conversion) |
| Research gives stat upgrades | Age of Empires 2 (blacksmith) |

---

## 2. Two playable stages

### How a person picks a faction (both stages)

The engine gives each slot the units that the map puts there. A game has exactly one map
(`docs/modding/guide.md:457`), and the first person takes slot 0 (`docs/modding/guide.md:274`).
There is no lobby choice of faction (gap G1). So release 1 ships **two packages with the same
rules**: `hvm_humans` (slot 0 Humans, slot 1 Machines) and `hvm_machines` (slot 0 Machines,
slot 1 Humans). Each package has one computer profile, for the faction of slot 1, because
`--computer-slot` needs exactly one profile (`docs/modding/guide.md:274`). Two people can play
either package. Both computer profiles exist, so each faction has a computer opponent.

### Stage A: "first skirmish"

Goal: the smallest fun match with both factions, buildable in days with today's engine.
Everything in Stage A uses data files that existing packages use, plus one small script.

#### Resources (Stage A)

| Resource | Kind | How you get it | How you spend it |
| --- | --- | --- | --- |
| Metal ore | Item (carried) | Trucks and Haulers gather it at ore nodes (`neutral/metal_ore_node.glb`) | Delivered to the HQ or Core, it becomes Metals |
| Metals | Balance (both factions) | 1 Metals for each ore delivered (`drop_off` Convert, `mods/holdfast/units/base.ron`) | All units and buildings |
| Food (Humans) | Supply, slot scope | Field HQ gives 6, each Farm gives 8 | Each Human unit uses food. Over the limit: Barracks, Workshop and HQ train at 1/10 speed |
| Compute (Machines) | Supply, slot scope | Compute core gives 8, each Pylon gives 2 | Each Machine unit uses compute. Over the limit: Assembler and Core train at 1/10 speed |
| Energy (Machines) | Supply, slot scope | Compute core gives 4, each Power plant gives 10 | Pylons, Assembler, Beam turret. Short: Assembler at 1/4 speed, Beam turrets do not fire |

Engine path: `provides`, `consumes` (`crates/turts_mod_api/src/schema.rs:497`, `:500`); `when_short`
with `Rate` for a producer and `Disable` for a weapon (`crates/turts_mod_runtime/src/operating_validation.rs:97-141`);
`mods/stockyard/units/tower.ron` and `soldier.ron` use slot supply today. A slot is short when it
uses more than it has (`crates/turts_rules/src/supply.rs:18`). Payment: `ChargeOnQueue`, cancel
refunds 1/1 queued, 1/2 running (as `mods/template/production/train_fighter.ron`).

#### Humans (Stage A)

| Unit | Role | Cost (Metals) | Time | Health | Speed | Weapon: range, damage, type, cooldown | Armour | Food | Strong against | Weak against | Needs |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Field HQ | Command center: trains trucks, builds all, takes ore | start only | - | 5000 | - | none | structure, flat 3 | gives 6 | - | tanks | - |
| Supply truck | Gathers ore, 10 a trip, 1 a second | 50 | 12 s | 150 | 4.2 | none | light | 1 | - | robot dog | HQ |
| Farm | Food limit +8 | 75 | 20 s | 400 | - | none | structure | gives 8 | - | robot dog, tanks | HQ |
| Barracks | Trains infantry | 150 | 30 s | 900 | - | none | structure | - | - | tanks | HQ |
| Vehicle workshop | Trains tanks | 200 | 40 s | 1100 | - | none | structure | - | - | tanks | HQ |
| Gun turret | Defence | 120 | 30 s | 700 | - | 9 m, 15, bullet, 0.8 s | structure, flat 2 | - | dogs, robots | tanks | HQ |
| Rifle infantry | Basic soldier | 50 | 10 s | 100 | 3.8 | 6 m, 12, bullet, 0.8 s | infantry | 1 | dogs, robots | tanks | Barracks |
| EMP sapper | Kills machines | 80 | 14 s | 90 | 3.6 | 5 m, 32, emp, 1.6 s | infantry | 1 | robots, tanks, pylons | humanoid robots in numbers | Barracks |
| Battle tank | Main armour | 250 | 25 s | 480 | 3.4 | 8 m, 50, shell, 2.2 s | vehicle, flat 2 | 3 | tanks, buildings | EMP sappers | Workshop |

Human buildings use `placement.in_build_area: false`: a building can go anywhere that the slot sees
(`crates/turts_mod_api/src/schema.rs:682`; the area test runs only when the flag is true,
`crates/turts_rules/src/placement.rs:136`; the site must be in sight, `docs/modding/guide.md:883`). The HQ builds without a builder (`Autonomous`, `schema.rs:667`).

#### Machines (Stage A)

| Unit | Role | Cost (Metals) | Time | Health | Speed | Weapon: range, damage, type, cooldown | Armour | Compute / Energy | Strong against | Weak against | Needs |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Compute core | Command center: trains Haulers, builds all, takes ore; grid radius 14 m | start only | - | 5000 | - | none | structure, flat 3 | gives 8 / gives 4 | - | tanks, EMP | - |
| Hauler | Gathers ore, 12 a trip, 1 a second | 55 | 12 s | 170 | 3.8 | none | light | 1 / - | - | rifles | Core |
| Pylon | Grid: build radius 9 m, compute +2 | 30 | 8 s | 200 | - | none | structure, tag grid | gives 2 / uses 1 | - | EMP sappers | grid |
| Power plant | Energy +10 | 100 | 25 s | 600 | - | none | structure | - / gives 10 | - | tanks | grid |
| Assembler | Trains all combat units | 150 | 30 s | 1000 | - | none | structure | - / uses 3 | - | tanks | grid |
| Beam turret | Defence | 130 | 30 s | 650 | - | 9 m, 18, beam, 0.9 s | structure, flat 2 | - / uses 2 | infantry, trucks | EMP sappers | grid |
| Humanoid robot | Basic soldier | 55 | 10 s | 110 | 3.6 | 6 m, 12, bullet, 0.8 s | frame | 1 / - | infantry | EMP sappers | Assembler |
| Robot dog | Fast scout and raider; sight 16 m | 40 | 7 s | 75 | 6.0 | melee, 9, bite, 0.6 s | frame | 1 / - | Supply trucks, sappers | rifles, turrets | Assembler |
| Sentient tank | Main armour | 260 | 25 s | 520 | 3.2 | 8 m, 45, beam, 2.0 s | vehicle, flat 2 | 3 / - | tanks, buildings | EMP sappers | Assembler |

Machine buildings use `in_build_area: true`. The Compute core and every finished Pylon are build
sources: the engine takes any own finished unit that has `build_area` (`crates/turts_sim/src/economy/construction.rs:148-157`).

#### Damage types and armour classes (Stage A)

Damage = weapon damage × cell. A missing cell is 1/1 (`docs/modding/damage.md`). Minimum damage 1.

| Damage \ Armour | infantry | frame | light | vehicle | structure |
| --- | --- | --- | --- | --- | --- |
| bullet (rifles, robots, gun turret) | 1 | 1 | 1/2 | 1/3 | 1/4 |
| emp (sapper) | 1/4 | 2 | 3/2 | 3/2 | 1/2, +40 against tag grid |
| shell (battle tank) | 1/2 | 3/4 | 1 | 3/2 | 1 |
| beam (sentient tank, beam turret) | 3/4 | 3/4 | 1 | 3/2 | 1 |
| bite (robot dog) | 3/2 | 1/2 | 3/2 | 1/4 | 1/4 |

The bonus against a tag uses `weapon.bonus` and `armour.tags` (`schema.rs:374`, `:529`).

#### Tech tree (Stage A)

- Humans: Field HQ → Supply truck, Farm, Barracks, Vehicle workshop, Gun turret.
  Barracks → Rifle infantry, EMP sapper. Vehicle workshop → Battle tank.
- Machines: Compute core → Hauler, Pylon, Power plant, Assembler, Beam turret.
  Assembler → Humanoid robot, Robot dog, Sentient tank.
- No research in Stage A.

#### The one script (Stage A): grid repair

Rule: a Machine unit inside 9 m of an own finished Pylon, or 14 m of its Compute core, gets back
2 health each second. Outside the grid it does not repair.
Engine path: `register_area` for each Pylon when it is finished, `area_entered` and `area_left`
events, a repeating timer, and `heal` (`docs/modding/guide.md:1391`, `:1399`). At most 64 areas
for the match (`docs/modding/guide.md:1399`): with two Machine players, 31 pylons each.
Measure the cost of one call against the limit of 4,000 instructions (`docs/modding/guide.md:1415`)
with 100 Machine units. `NOT TRACED`: if `remove_area` sends `area_left` to the units inside.

#### Map (Stage A)

- 128 × 96 m, flat, fog of war (cell 2 m), start locations given (`schema.rs:852`, `crates/turts_mod_api/src/visibility.rs:29-38`).
- Starts: west (16, 48) and east (112, 48). Each start: HQ or Core, 3 trucks or Haulers that start
  at work (`spawn_order`, `docs/modding/guide.md:658`), 200 Metals.
- Ore: 3 nodes of 1,500 at 10 to 14 m from each start; 2 nodes of 2,000 at about 30 m from each
  start; 4 nodes of 2,500 in the middle. One node type only.
- No neutral units (gap G10).

#### Computer opponent (Stage A)

Both profiles use the stock controllers of `mods/holdfast/bots/opponent.ron`.
- Humans: keep 7 trucks; `EnsureSupply` food with Farms (`crates/turts_mod_api/src/bots.rs:168-185`);
  build Barracks, then Workshop, then 1 Gun turret; keep 8 rifles, 4 sappers, 3 tanks; attack at
  15 units with `search_starts`.
- Machines: keep 7 Haulers; `EnsureSupply` compute with Pylons and energy with Power plants; build
  Assembler, then 1 Beam turret; keep 4 dogs, 8 humanoids, 3 tanks; attack at 15 units.
- `NOT TRACED`: that the computer finds a site inside a pylon radius. Holdfast proves only a
  build area around the castle. Test it first.

#### Win rule (Stage A)

`match.ron`: `LastTeamStanding(defeat: [KeyUnitsLost(units: ["hvm:field_hq", "hvm:compute_core"]), DisconnectedFor(secs: 60)])`.
One group with both types: a slot loses when it has no living unit of the group
(`docs/modding/guide.md`, "match.ron"; `schema.rs:1224`).

#### HUD (Stage A)

- Top bar: Metals; Food used / limit; Compute used / limit; Energy used / made (`Value::Supply`,
  `crates/turts_mod_api/src/interface.rs:322`). Each package shows its slot-0 faction first. The HUD
  cannot test the faction of the player (gap G14).
- Alerts: "Food limit reached", "Not enough energy", "Compute limit reached" (`AlertTrigger::SupplyShort`, `interface.rs:829`).
- Command card, Humans: HQ (Supply truck; build Farm, Barracks, Workshop, Gun turret);
  Barracks (Rifle, EMP sapper); Workshop (Battle tank); units (Move, Stop, Attack, Gather); Surrender.
- Command card, Machines: Core (Hauler; build Pylon, Power plant, Assembler, Beam turret);
  Assembler (Humanoid, Dog, Sentient tank); units (Move, Stop, Attack, Gather); Surrender.
- The placement ghost of a Machine building shows the grid rings (build-area rings exist, README "HUD" row).

### Stage B: "full roster"

Stage B keeps all of Stage A and adds every other model of the handoff. Some rules need an
engine addition. For each one, the table says what Stage B does until the addition exists.

#### Added resources (Stage B)

| Resource | Kind | How you get it | How you spend it |
| --- | --- | --- | --- |
| Fuel (Humans) | Supply, slot scope (network scope after G8) | Fuel refinery gives 6 | Tank 2, Laser air defence 1, Engineer truck 1. Short: Workshop at 1/4 speed |
| Power (Humans) | Supply, slot scope | Reactor gives 8 | MASER trooper 1, Laser air defence 2. Short: their weapons do not fire |
| Fissionables (Humans) | Balance | Supply trucks gather uranium at deposit nodes (`neutral/deposit_marker.glb`), 100 at start | Reactor, research |
| Lithium (Machines) | Balance | Haulers gather lithium; the Lithium extractor is the drop-off (Age of Empires 2 mining camp) | Drones, Hacker, research, batteries (script) |
| Ore on the belt (Machines) | Item in the Assembler | A map-placed drill, belt and arm feed the Assembler (Factorio; `mods/forge/maps/proving_ground.ron`) | Attack drones and Scan drones pay part of their cost from it (`CostSource::ProducerInventory`, `schema.rs:726`) |
| Metals from the ground (Machines) | Balance | The Constructor strip-mines metal ground (terrain tool, output `SlotBalances`, `mods/terrain_stockyard_ridge/tools/borer.ron`) | As Metals |

#### Added units and buildings (Stage B)

| Unit | Role | Cost | Time | Health | Speed | Weapon | Armour | Upkeep | Strong against | Weak against | Needs |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| MASER trooper | Kills drones and robot swarms | 90 M | 15 s | 100 | 3.6 | 6 m, 14, maser, 0.7 s | infantry | food 1, power 1 | drones, robots | tanks | Barracks; Reactor for power |
| Surveyor | Finds uranium; sight 22 m | 60 M | 12 s | 70 | 4.0 | none | infantry | food 1 | - | everything | Barracks |
| Engineer truck | Builds Reactor and Salvage lab; repairs vehicles and buildings; digs trenches, raises berms | 150 M | 20 s | 350 | 3.6 | none | light | food 1, fuel 1 | - | dogs, drones | Workshop |
| Laser air defence | Kills drones | 220 M | 22 s | 300 | 3.4 | 10 m, 30, laser, 1.0 s | vehicle | food 2, fuel 1, power 2 | drones | robots, tanks | Workshop; Reactor |
| Fuel refinery | Fuel +6 | 150 M | 30 s | 700 | - | none | structure | - | - | tanks | HQ |
| Reactor | Power +8 | 200 M, 50 F | 40 s | 900 | - | none | structure | - | - | tanks | Engineer truck |
| Salvage lab | Research | 150 M | 30 s | 800 | - | none | structure | - | - | tanks | Engineer truck |
| Scan drone | Scout; sight 24 m | 60 M, 10 L, 2 ore | 10 s | 60 | 7.0 | none | drone | compute 1 | - | lasers | Assembler |
| Attack drone | Kills tanks | 150 M, 20 L, 6 ore | 18 s | 160 | 6.0 | 6 m, 22, shell, 1.2 s | drone | compute 2 | tanks, trucks | lasers, MASERs | Assembler |
| Constructor | Builds Lithium extractor and Research node; repairs; levels ground; strip-mines | 120 M | 15 s | 300 | 3.0 | none | light | compute 1 | - | rifles | Core |
| Hacker | Takes Human vehicles (script) | 150 M, 30 L | 20 s | 120 | 4.5 | none | frame | compute 2 | tanks, trucks | rifles, MASERs | Assembler |
| Lithium extractor | Lithium drop-off | 120 M | 25 s | 600 | - | none | structure | energy 1 | - | tanks | Constructor |
| Research node | Research | 200 M, 40 L | 35 s | 800 | - | none | structure | compute 4, energy 2 | - | tanks | Constructor |
| Belt segment | Carries ore 4 a second | map only (G7) | - | 150 | - | none | structure | - | - | everything | map |

M = Metals, F = Fissionables, L = Lithium, ore = ore items in the Assembler. An empty Reactor
cell means: no special weakness. Repair: `repairer` (`schema.rs:690`); building by a unit: `NeedsBuilder`
(`schema.rs:667`); terrain tools: `schema.rs:454`, `crates/turts_mod_api/src/terrain.rs:163-174`.

Stage B changes to Stage A units: the Battle tank uses fuel 2 (food 2, not 3). The Vehicle workshop
also trains the Engineer truck and the Laser air defence.

#### What each Stage B rule does on the field

- **Trenches and berms.** The Engineer truck digs soil (into its cargo) and fills it to make a berm.
  A berm of 2 steps stops tanks (wide movement class) but not infantry (`mods/quarry/README.md`,
  `mods/quarry/units/crawler.ron`). `NOT TRACED`: a height bonus to range or damage; none is known.
- **Strip-mining.** The Constructor digs a metal layer and the Metals go to the balance.
  The geology is seeded and private (`terrain.rs:61-85`). The dig leaves a pit that blocks tanks.
- **Discovery.** Uranium and lithium deposits sit far from the starts, hidden by fog. The Surveyor
  and the Scan drone have the longest sight. A true survey of buried deposits needs gap G9.
- **Research.** `TechnologyDef` gives weapon damage and armour modifiers only (`schema.rs:401-425`).
  Humans (Salvage lab, Metals + Fissionables): Hardened rounds (rifle and gun turret +3);
  Tuned coils (MASER +5) after it; Salvaged plating (tank flat armour +2); Focused pulse (EMP +8).
  Machines (Research node, Metals + Lithium): Alloy frames (frame units flat +2); Beam focus
  (sentient tank +10, beam turret +5) after it; Swarm logic (attack drone +6); Overclock (humanoid +3).
  One research at a time in each building. Cancel: 1/1 queued, 1/2 running (as `mods/forge/technologies/hardened_shells.ron`).
- **Battery drain (script).** Every 10 s, each Machine combat unit outside the grid costs 1 Lithium.
  At 0 Lithium, a unit outside the grid loses 3 health every 2 s. Engine path: `add_balance` with a
  negative amount and `damage` (`docs/modding/guide.md:1391-1396`). Measure the call cost.
- **Hacking (script).** A Hacker that stays within 3 m of an enemy Human vehicle for 8 s takes it
  (`change_owner`, `docs/modding/guide.md:1400`). A Human infantry unit within 5 m of the vehicle
  stops the hack. The script polls once a second with `units` queries (64 queries a call). The vehicle
  keeps its upkeep rows, now on the Machine side (`crates/turts_sim/src/gameops/apply.rs:498-555`);
  Machines have no food or fuel limit, so a taken tank still fires.
- **Neutral objects.** Ore nodes and deposit markers are nodes and need no owner. The Feral machine
  and the Wild boar need gap G10.

#### Damage types and armour classes (Stage B)

Stage B adds the class drone and the types maser and laser. Minimum damage becomes 0, so that
cell 0 makes a drone immune to tank shells (`docs/modding/damage.md`, "immunity").

| Damage \ Armour | infantry | frame | light | vehicle | drone | structure |
| --- | --- | --- | --- | --- | --- | --- |
| bullet | 1 | 1 | 1/2 | 1/3 | 1/2 | 1/4 |
| emp | 1/4 | 2 | 3/2 | 3/2 | 2 | 1/2, +40 grid |
| shell (tank, attack drone) | 1/2 | 3/4 | 1 | 3/2 | 0 | 1 |
| beam | 3/4 | 3/4 | 1 | 3/2 | 1/2 | 1 |
| bite | 3/2 | 1/2 | 3/2 | 1/4 | 0 | 1/4 |
| maser | 3/2 | 3/2 | 1 | 1/2 | 2 | 1/4 |
| laser | 1/2 | 1/2 | 1/2 | 1/4 | 3 | 1/4 |

`NOT TRACED`: if a tank still picks a drone as a target when its damage is 0.

#### Tech tree (Stage B)

- Humans: HQ → Supply truck, Farm, Barracks, Vehicle workshop, Gun turret, Fuel refinery.
  Barracks → Rifle, EMP sapper, MASER trooper, Surveyor. Workshop → Battle tank, Engineer truck,
  Laser air defence. Engineer truck → Reactor, Salvage lab (and every other Human building).
  Salvage lab → the four Human technologies. A MASER trooper without a Reactor does not fire.
- Machines: Core → Hauler, Constructor, Pylon, Power plant, Assembler, Beam turret.
  Assembler → Humanoid, Dog, Sentient tank, Hacker, Scan drone, Attack drone.
  Constructor → Lithium extractor, Research node (and every other Machine building).
  Research node → the four Machine technologies.
- The engine has no "needs building X" rule (gap G11). The gate is the builder: only the
  Engineer truck and the Constructor have the advanced buildings in their lists.

#### Map (Stage B)

- 160 × 120 m with terrain: two plateaus with ramps, a ridge in the middle, seeded geology
  (soil, metal layer, hard rock) as in `mods/quarry/maps/field.ron`. Fog of war.
- Starts west and east, as in Stage A. Each start has 4 ore nodes and 100 Fissionables.
- The Machine start has a map-placed belt line: a drill on an ore node, 6 belt pieces, an arm
  into the Assembler (`map.belts`, `schema.rs:871`). So the Machine start also places its Assembler.
- 2 lithium node groups near each start, 4 uranium deposits in the far corners, 4 ore nodes in
  the middle. With G10: 3 Feral machines guard the middle ore; 6 boars walk the north and south.
- `NOT TRACED`: the computer players on a terrain map. Holdfast has no terrain.

#### Computer opponent (Stage B)

- Humans: as Stage A, plus `EnsureSupply` fuel (Refinery) and power (Reactor, built by an
  Engineer truck); keep 4 MASER troopers and 2 Laser air defence; Gather uranium when it sees it.
- Machines: as Stage A, plus a Lithium extractor and `Gather` lithium; keep 4 attack drones.
- The computer does not research, dig, route utilities, survey, or hack: the bot recipes are
  only `Produce` and `Construct` (`bots.rs:141-144`), bots do not use utilities (`README.md:265`),
  and a squad role needs a weapon, so the Hacker, Surveyor and Scan drone stay at home.
  This is a finding: the computer cannot use every unit (spec 17). Gaps G8 and G12.

#### Win rule and match scripts (Stage B)

Same key-unit rule as Stage A. Scripts: grid repair, battery drain, hacking. With
`Scripted` only if a later rule needs it; Stage B keeps `LastTeamStanding`.

#### HUD (Stage B)

- Top bar adds Fuel, Power, Fissionables (Humans) and Lithium (Machines).
- Script lines: `List(source: Messages)` for "Grid lost", "Batteries empty", "Vehicle hacked"
  (`docs/modding/guide.md`, scripts section).
- Command cards add: Barracks (MASER trooper, Surveyor); Workshop (Engineer truck, Laser air
  defence); Engineer truck (build Reactor, Salvage lab and all; Repair; Dig; Fill); Salvage lab
  (4 technologies); Assembler (Hacker, Scan drone, Attack drone); Constructor (build Lithium
  extractor, Research node and all; Repair; Strip-mine; Level); Research node (4 technologies).
- The utility view (key U, `mods/utility_yard/README.md`) when G8 exists.

### Models: where each one is used

| Model | Stage |
| --- | --- |
| `human/field_hq`, `supply_truck`, `farm`, `barracks`, `vehicle_workshop`, `gun_turret`, `rifle_infantry`, `emp_sapper`, `battle_tank` | A |
| `machine/compute_core`, `hauler`, `pylon`, `power_plant`, `assembler`, `beam_turret`, `humanoid_robot`, `robot_dog`, `sentient_tank` | A |
| `neutral/metal_ore_node` | A |
| `human/maser_trooper`, `surveyor`, `engineer_truck`, `laser_air_defence`, `fuel_refinery`, `reactor`, `salvage_lab` | B |
| `machine/scan_drone`, `attack_drone`, `constructor`, `hacker`, `belt_segment`, `lithium_extractor`, `research_node` | B |
| `neutral/deposit_marker` (the uranium node) | B |
| `neutral/feral_machine`, `neutral/wild_boar` | B, only with G10 |

Left out, with the reason:
- `human/survey_scanner` (prop): the engine has no prop that a unit puts down while it works (G16).
- `human/weapon_rifle`, `weapon_maser`, `weapon_emp`, `machine/weapon_machine_rifle`: they must hang
  from a hand bone. Nobody checked that the client can do this (handoff section 6, `NOT TRACED`).
- The map belt line also needs a drill and an arm. The handoff has no drill model and no separate arm.
  Proposal: ask the art session for two small models, or reuse `belt_segment` for the arm.

---

## 3. The asymmetry as rules that a player sees

| Rule | Example from play | Engine today? |
| --- | --- | --- |
| Humans build anywhere they see; Machines build only inside the grid | You move a Hauler to a far field. You cannot place a Power plant there until a Pylon stands near it. | Yes: `in_build_area` and `build_area` (`schema.rs:515`, `:682`) |
| Each Human unit eats food; Farms raise the limit | You have 14 food used of 14. You queue a rifle. It trains at 1/10 speed until you finish a Farm. | Yes, as a slow-down (`when_short` Rate). A hard stop needs G3 |
| Each Machine unit uses compute; Pylons raise the limit | An EMP sapper kills 3 Pylons. You lose 6 compute and your Assembler slows down. | Yes |
| Machine buildings need energy | Your Power plant dies. Your Beam turrets stop. The Assembler builds at 1/4 speed. | Yes (`mods/utility_yard/units/workshop.ron` for Rate; weapon Disable, `operating_validation.rs:122`) |
| Machine units repair inside the grid | Your robots fall back to a Pylon and get back 2 health each second. | Yes, by script (Stage A) |
| Machine units fight at 100 % inside the grid and 75 % outside | A Sentient tank deals 45 near a Pylon and 33 outside. | **No**: needs G2. The script cannot change damage |
| Machine units outside the grid drain Lithium | A raid of 10 robots far from the grid costs 1 Lithium each every 10 s. | Yes, by script (Stage B) |
| Human vehicles burn fuel | You have 3 tanks (6 fuel) and 1 Refinery (6). A fourth tank trains at 1/4 speed. | Yes, as a slow-down. Upkeep that stops a moving tank: no (G13) |
| MASERs and lasers need reactor power | Your Reactor dies. Your MASER troopers stop firing. | Yes (weapon `Disable`) |
| EMP shuts down grid sections | An EMP sapper hits a Pylon for (32 + 40) × 1/2 = 36 a shot and kills it in 6 shots. | Partly: bonus damage, yes. A stun: no (G5). A section that goes dark: no (G8, G15) |
| Drones fly over tanks | A tank cannot hurt an attack drone; only lasers, MASERs, EMP and bullets can. | Partly: immunity by damage table, yes. Flight over walls and units: no (G4) |
| A Hacker takes a Human vehicle | A Hacker waits next to your tank for 8 s; the tank changes colour and turns on you. | Yes, by script (`change_owner`) |

---

## 4. Engine gap list

| Id | Gap | Who needs it | Smallest engine addition | What the game does until it exists |
| --- | --- | --- | --- | --- |
| G1 | No faction choice in the lobby | Both stages | A lobby option that the script reads in `init` (spec 6.6 settings) | Two packages: `hvm_humans`, `hvm_machines` |
| G2 | No weapon or armour bonus inside an area | Machine grid strength | A unit `field` (radius, effects) that gives `WeaponModifier`/`ArmourModifier` to own units inside it | Grid repair script |
| G3 | No hard unit limit (`BlockStart` is reserved, `operating_validation.rs:135-140`) | Food, compute | Build `BlockStart` for producers | Rate 1/10 while short |
| G4 | No flight; targets filter only by slot (`schema.rs:323`) | Drones | A movement layer `Air` that ignores ground obstacles, and a target filter by layer | Drones are ground units; damage table makes them immune to shells and bites |
| G5 | No stun or status effect | EMP sapper | An `on_hit` effect: stop weapon and movement for N seconds | EMP deals bonus damage to frames and pylons |
| G6 | No take-control order | Hacker | A weapon effect `Convert` after N seconds of channel | Script with `change_owner` |
| G7 | Players cannot build drills, belts or arms (`construction.rs:264-266`) | Machine logistics | Allow these as construction output, with a belt drag | One belt line placed by the map |
| G8 | Bots do not use utility networks (`README.md:265`) | Fuel network, power grid | Ports that join an own network inside a radius by themselves (no route order) | Fuel and energy are slot supply |
| G9 | No survey of buried deposits (cut from release 1, `README.md:273`) | Surveyor, Scan drone | A `survey` capability that reveals buried columns in a radius to the own slot | Deposits are surface nodes hidden by fog |
| G10 | No neutral owner; 2 slots by default (`crates/turts_mod_api/src/lib.rs:92`) | Feral machine, Wild boar | A neutral owner that is hostile to all and is never a team | No creatures |
| G11 | No "needs a building or a technology" rule on a recipe (`schema.rs:797`) | Tech tree | `requires: [unit or technology]` on a recipe | The builder gates the building |
| G12 | Bots do not research (`bots.rs:141-144`) | Both research buildings | A `Research` bot recipe kind | The computer plays without upgrades |
| G13 | No upkeep that drains over time on a moving unit; no ammo refill for a moving unit | Fuel, food upkeep | A `upkeep` row: a balance cost each period, with a `when_short` effect | Supply limit only |
| G14 | The HUD cannot test the faction of the player (`interface.rs:463-490`) | Top bar | A predicate `OwnHas(unit type)` | One bar with all resources |
| G15 | A building does not lose power when its grid source dies | Pylons | Recheck the build source each tick and add a `when_unpowered` effect | No effect; only compute and repair are lost |
| G16 | No prop placed during work | Survey scanner | A visual `work` prop | Model left out |

---

## 5. Questions for the CEO

1. **Who can play Machines in Stage A?** Example: you open the game menu and see "Humans against
   Machines (you are Humans)" and "(you are Machines)". *Recommended:* two menu entries, both
   factions playable and both with a computer opponent. *Other answer* (Machines are computer only
   first): one package, one computer profile, about one day less work; you cannot play Machines.
2. **Does food keep soldiers alive, or only let you train them?** Example: your Farms burn; do your
   rifles starve? *Recommended:* food only limits training. *Other answer:* needs G13, or a script
   that damages infantry when food is short; matches get harder to read.
3. **Is the unit limit a hard stop or a slow-down?** Example: food 14 of 14, you queue a rifle.
   *Recommended:* slow-down (1/10 speed) now, hard stop when G3 exists. *Other answer:* G3 first.
4. **How are Machines "stronger inside the grid"?** Example: robots fight next to a Pylon.
   *Recommended:* Stage A, repair 2 health a second inside the grid (script); later G2, 100 % damage
   inside and 75 % outside. *Other answer:* G2 before Stage A; Stage A waits for the engine.
5. **Is a hacked vehicle taken for ever?** Example: a Hacker takes your tank at minute 12.
   *Recommended:* for ever, and Human infantry within 5 m stops the hack. *Other answer:* for 60 s;
   the script then gives it back; stronger, but more to explain.
6. **Air units: fake now or real later?** Example: an attack drone flies over a berm.
   *Recommended:* in Stage B drones move on the ground and tanks cannot hit them; true flight is G4.
   *Other answer:* no drones until G4; the Laser air defence and the MASER lose their purpose.
7. **Do mirror matches (Humans against Humans, Machines against Machines) go in release 1?**
   *Recommended:* yes, in Stage B, as two more map files; the rules do not change. The Hacker has
   no target in a Machine mirror. *Other answer:* cut them; release 1 has only Humans against Machines.
8. **Do neutral creatures go in release 1?** Example: Feral machines guard the middle ore.
   *Recommended:* only if G10 is built; else cut them. *Other answer:* an engine task for G10 in Stage B.

---

## 6. Not in release 1

- A third playable faction, or the ASI as a playable side.
- More than two players or teams (the default is 2 slots, `lib.rs:92`).
- A campaign, story missions, or lore beyond the handoff.
- Naval units; underground movement (spec 3.2 exclusions).
- True flight (unless G4 is built), stun (unless G5), neutral creatures (unless G10).
- Players that build belts (unless G7); the survey of buried deposits (unless G9).
- Hand weapons on figures, the survey scanner prop, team colour on the new models (handoff section 5).
- Saves, replays as a product, spectators (cut by the CEO on 2026-11-28, `README.md`, "Not built").

---

## 7. Research tree (game design session, 2026-11-29)

Status: **Proposed**. It replaces the research paragraph of Stage B in section 2. Every number is a first
value for balance runs. The engine session confirmed the effect kinds (`game-design/REQUESTS.md`, answer 1.1):
unlock by `requires` on a recipe (G11), and a `StatModifier` for movement speed, sight radius, maximum health,
weapon range, weapon cooldown, production time, the supply a unit type provides and the build radius a unit
type gives. Weapon damage and armour exist today. The data names are provisional until that lane is merged.

Shipped games that do it this way: Age of Empires 2 (blacksmith lines of two steps; a university technology
that changes range), StarCraft (an upgrade building; a technology that unlocks a unit ability), Command &
Conquer Generals (a small number of strong upgrades, each with a clear picture in play).

Rules for both factions:

- One research building for each faction. One technology at a time in each building; a second building
  researches in parallel.
- Three lines of two steps, plus one unlock. Step 2 needs step 1 of its line. Seven technologies for a faction.
- A technology changes what a player sees in a fight or in the base in one sentence. No technology gives less
  than 10 % of a value.
- Cancel: all of the cost back while it waits, half while it runs.

### What research costs

| Faction | Building | Cost | How the player gets it |
| --- | --- | --- | --- |
| Humans | Salvage lab | Metals and **Salvage** | Salvage is a new balance. Each Machine unit that Humans destroy gives Salvage (script bounty, as `mods/outpost`): frame unit 3, vehicle 10, building 15. A Human player who fights gets research; one who hides does not. In a mirror match the same rule applies to Human wrecks. |
| Machines | Research node | Metals and Lithium; the node holds 4 Compute while it stands | Lithium comes from Haulers at lithium fields. The Compute held by the node is army that the player cannot build: research competes with unit count. |

Fissionables stay the cost of the Reactor and of reactor-powered units; they do not pay for research.

### Humans: Salvage lab

| Line | Step 1 | Step 2 |
| --- | --- | --- |
| Supply | **Field rations**: each Farm gives 10 food (was 8). 100 M, 20 S, 40 s | **Fuel discipline**: each Fuel refinery gives 8 fuel (was 6). 150 M, 40 S, 50 s |
| Firepower | **Hardened rounds**: Rifle infantry and Gun turret damage +3. 100 M, 20 S, 40 s | **Tuned coils**: MASER trooper damage +5 and range +2 m. 150 M, 50 S, 60 s |
| Armour | **Salvaged plating**: Battle tank flat armour +2. 120 M, 30 S, 45 s | **Field workshops**: Vehicle workshop trains 20 % faster. 150 M, 50 S, 60 s |
| Unlock | **Laser optics**: the Vehicle workshop can train the Laser air defence. 150 M, 40 S, 50 s | |

M = Metals, S = Salvage. The EMP sapper gets no damage technology: its strength is the stun (G5), and a
stronger EMP removes the Machine player's answer.

### Machines: Research node

| Line | Step 1 | Step 2 |
| --- | --- | --- |
| Network | **Mesh network**: Pylon build radius 22 m (was 18). 100 M, 20 L, 40 s | **Distributed compute**: each Pylon gives 3 compute (was 2). 150 M, 50 L, 60 s |
| Frames | **Alloy frames**: Humanoid robot and Robot dog flat armour +2. 100 M, 20 L, 40 s | **Overclock**: Humanoid robot and Robot dog move 15 % faster. 150 M, 40 L, 50 s |
| Weapons | **Beam focus**: Sentient tank damage +10; Beam turret range +4 m. 120 M, 30 L, 45 s | **Swarm logic**: Attack drone fires 20 % faster. 150 M, 50 L, 60 s |
| Unlock | **Intrusion protocols**: the Assembler can build the Hacker. 150 M, 40 L, 50 s | |

L = Lithium.

### What each line does to the asymmetry

- Humans research their supply problem away a little (food, fuel) or hit harder. Salvage ties research to
  fights, so a Human player must leave the base.
- Machines research their network larger (radius, compute) or their swarm faster. Research holds Compute, so
  a Machine player chooses between a bigger army now and a better army later.

### Questions for the operator (asked with the first play of Stage B, not before)

1. Salvage from kills as the Human research resource. Other answer: research costs Metals and Fissionables
   only, with no new resource.
2. Seven technologies for each faction. Other answer: four (one line less and no unlock), for a shorter match.

### What the computer does

The computer player lane adds a research recipe kind (G12). Until it is merged, the computer does not research,
and the balance runs of Stage B run without technologies on both sides.


## 8. The lithium chain: Machine industry with belts and arms (game design session, 2026-11-30)

Status: **Proposed** (operator idea of 2026-11-30, made concrete here). It replaces two Stage B rules: "Lithium (Machines)"
as a balance that Haulers drop at the Lithium extractor, and the map-placed belt line into the Assembler. Every number is a
first value for play.

**Why.** Factorio and Satisfactory make the factory the game: a chain that the player lays out, that can break, and that the
enemy can cut. In an RTS this gives the Machines an economy that looks and plays different from the Humans, and gives the
Humans a target that is not the army: a raid on a belt stops tank production. The Machines are the faction that recycles,
so the chain fits the setting.

**What the engine has today** (traced on `release/v1`, 4c8c988e):
- A drop-off can keep items: `DropOffEffect::Store` (`crates/turts_mod_api/src/schema.rs:275`).
- An arm (`inserter`) takes from the unit behind it and gives to the unit in front of it. An end is a belt piece or any unit
  with `inventory`; on the take side a unit with `output_inventory` gives from that (`crates/turts_sim/src/economy/inserter.rs:240-259`).
- A machine runs one recipe from its input items to its output items (`MachineDef`, `schema.rs:353`).
- A unit recipe can take part of its cost from the items in its producer (`CostSource::ProducerInventory`, `schema.rs:1041`).
- Players build drills, belts and arms since API 0.2.28: drag a belt, R turns a piece (guide, "Logistics that a player builds").
  The model-less demos are `mods/forge` (a map-placed line) and `mods/showcase_industry` (a line that the player lays).

**The chain.**

| Step | Unit | Rule |
| --- | --- | --- |
| 1 | **E-waste heap** (neutral node) | Item `hvm:e_waste` (broken electronics). 2 heaps near each Machine start, 2 in the contested centre, 3000 items each. |
| 2 | **Hauler** | Gathers metal ore and e-waste (one item type for each trip). |
| 3 | **Scrap depot** (Machine building, 100 Metals) | Drop-off: e-waste is stored (`Store`, capacity 200); metal ore is converted to Metals, as at the Core. Built near the heaps. |
| 4 | **Arm** (15 Metals) and **belt piece** (2 Metals each) | Built by the Core and the Constructor. The arm takes e-waste out of the depot onto a belt. |
| 5 | **Lithium recycler** (machine, 150 Metals, energy 2) | 5 e-waste in, 1 **lithium cell** out, in 6 s. Output store 20 cells. The model is `lithium_extractor`. |
| 6 | **Arm** into the **Assembler** (or into a second Scrap depot that buffers cells) | The Assembler stores up to 30 cells. |
| 7 | **Assembler recipes** | Sentient tank: 230 Metals + 3 cells. Attack drone: 2 cells. Hacker: 4 cells. Humanoid robot and Robot dog need no cells. |

A short chain is depot, arm, 6 to 10 belt pieces, arm, recycler, arm, Assembler. A player can also put the recycler next to
the Assembler and run one long belt from a far depot. Each part has its own health, so a raid can cut the chain at any point.

**Start.** The Machine start set places a working minimum: Core, Assembler, Scrap depot on a heap, and depot → arm → recycler →
arm → Assembler with no belt (the parts touch). The first tank needs no layout work. A longer chain to a second heap is the
player's choice. The computer uses this start chain; the stock bot does not build belts or arms (no stock controller does).

**Humans.** No chain. The Humans keep the classic economy (trucks, farms, one fuel refinery): the asymmetry is the point. Their
answer is the raid: EMP sappers turn off arms and recyclers (`DisableWeapon` does not apply; this needs an "EMP stops a
machine" rule, see the engine list), and any unit can destroy a belt piece.

**Changes to other rules.** The battery drain script (Stage B) and the Research node's Lithium cost used a Lithium balance. With
cells as items: the battery drain is cut; the Research node takes cells from its own store through an arm if the engine lets a
technology cost come from a producer inventory, else research costs Metals and Compute only.

**Engine questions** (to REQUESTS.md):
1. A gatherer that drops at a `Store` drop-off fills the same `inventory` that an arm reads (NOT TRACED).
2. The HUD shows the items in a selected building's store and in a recipe cost from the producer inventory.
3. A machine that an EMP hits stops for the stun time (today `Stun` acts on units that move or fire).
4. A technology cost from a producer inventory (`CostSource::ProducerInventory` for research).
5. Bot support later: a controller that rebuilds a destroyed piece of a map-placed line.

**Art** (this session): E-waste heap (node), Scrap depot, Arm, and a lithium cell and an e-waste item that ride on the belt.
The belt piece and the recycler (`lithium_extractor`) models exist.
