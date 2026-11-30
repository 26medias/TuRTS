# Humans against Machines, version 2: the factory is the army

Date: 2026-11-30. Author: the game design session. Status: **Proposed** (operator direction of 2026-11-30: "Factorio meet
StarCraft, without copying either"). It replaces Stage B, section 7 (research tree) and section 8 (lithium chain) of
`2026-11-29-humans-against-machines-design.md`. Stage A stays playable until the first stage of this design plays.
Every number is a first value for play. A code fact has a path; a fact that I did not trace says NOT TRACED.

## 1. The game in one page

You win with an army. The army comes off a production line that you build on the map, and the enemy can cut that line.

- **No gatherer units.** A **miner** stands on an ore patch and digs by itself. **Belts** and **arms** carry the ore to
  machines, and the products to the factories that make units. The player builds the layout; nothing in it is automatic.
- **Units are made of items.** A tank is not a price in a bank: it is 6 plates and 4 parts that must arrive at the Vehicle
  workshop. A fast line makes tanks fast. A cut belt stops them.
- **Research takes power and time, not items.** A Lab draws electricity (Humans) or compute (Machines) while it works.
  Research unlocks units, buildings, logistics parts, upgrades, and more research. (Operator, 2026-11-30: no science packs;
  that is too close to Factorio.)
- **It is still an RTS.** Two asymmetric factions, supply, fog, scouting, raids, a match of 20 to 30 minutes, and a
  command centre that you must protect.

| Taken from | What | What we do not take |
| --- | --- | --- |
| Factorio | Miners on patches; belts, underground belts, splitters; arms that take behind and drop in front; one machine does one recipe at a time; a tree where research unlocks research | Science packs, hand crafting, a player character, pollution and biters, trains, fluids, circuit networks, 1,000-hour scale |
| StarCraft | Short matches; two factions that play differently; supply; production buildings with queues and rally points; tech buildings; scouting under fog; harassment of the economy; army control groups | Workers on a mineral line, gas geysers, larva and creep, the unit roster |

The new thing is the join: in Factorio nobody attacks the belts with an army that a person controls; in StarCraft the
economy is 20 workers that you replace in 30 seconds. Here the economy is a **place** with a shape, built over minutes,
and the raid on it is the main strategic move.

## 2. The rules that a player sees

1. **Plates in the command centre are your money.** Buildings, miners, belts and arms cost plates from the store of the
   command centre (HQ or Core). The top bar shows that store. Plates come in by arm. (Factorio: items are the currency.
   StarCraft: one number at the top that you watch.)
2. **Units cost items at their factory.** Each factory has an input store. Arms fill it. The train button shows what is
   missing. The queue waits; it does not fail.
3. **A machine does one recipe.** The building is the recipe: a Smelter smelts, a Parts press presses. No recipe menu.
   (Factorio lets you pick the recipe in an assembler; an RTS player must read a base at a glance, so the shape of the
   building says what it makes. StarCraft does the same: a Barracks is infantry.)
4. **Everything on the line has health and can die.** A belt piece is cheap and weak. A raid of 4 dogs on a far belt is a
   real loss.
5. **Supply stays.** Humans need Food (Farms). Machines need Compute (Core, Pylons).
6. **Buildings go where the faction rule allows.** Humans: anywhere they see. Machines: inside the grid of Pylons.

## 3. Items and chains

Two raw resources on the map, as **patches** (a group of nodes; a miner binds to the nearest node in reach,
`ExtractorDef`, `crates/turts_mod_api/src/schema.rs:312`):

- **Metal ore** patches: 3 near each start, more in the field.
- **E-waste** heaps (broken electronics): 1 near each start, the rich ones in the contested centre.

| Item | Made in | Recipe | Time |
| --- | --- | --- | --- |
| Plate | Smelter | 2 ore → 1 plate | 2 s |
| Part | Parts press | 2 plates → 1 part | 3 s |
| Circuit | Recycler | 3 e-waste → 1 circuit | 4 s |
| Cell (lithium) | Cell plant | 2 e-waste + 1 plate → 1 cell | 6 s |

The asymmetry in items: **Human units eat plates and parts** (ore), **Machine units eat circuits and cells** (e-waste).
So the two sides want different ground, and each can starve the other in a different place.

## 4. Logistics parts (how Factorio solved each, and our form)

| Part | Factorio | Our form | Engine today |
| --- | --- | --- | --- |
| **Miner** | Electric mining drill: stands on ore, 0.5 ore/s, drops the ore on the tile in front (a belt, a chest or a machine) | 1 ore/s. Drops in front. 40 plates | `extractor` fills its own store; an arm must empty it. **Gap E3** |
| **Belt** | 15 items/s, 2 lanes, items visible, belt drag, R rotates | 1 lane, 4 items/s (tier 1), 8 (tier 2, research). Drag to lay, R turns. 1 plate each | Built (`ConveyorDef`, `schema.rs:319`; guide "Logistics that a player builds") |
| **Underground belt** | An entry and an exit piece; up to 4 tiles between them; items pass under buildings and other belts | Same: entry + exit, up to 4 cells between. Units walk over it. 10 plates a pair. Research: Logistics 1 | **Gap E1** |
| **Splitter** | 2 belts in, 2 out, items alternate 1:1 | Same, 1:1. 8 plates. Research: Logistics 1 | **Gap E2** |
| **Arm (inserter)** | Takes from the tile behind, drops on the tile in front; 0.83 swings/s; long-handed reaches 2 tiles | Arm: 1 swing/s, 5 plates. Long arm: reach 2, research. Fast arm: 2 swings/s, research | Built (`InserterDef`, `schema.rs:327`; ends: belt or `inventory`, `inserter.rs:240-259`) |
| **Depot (chest)** | Wooden/iron chest: a buffer between arms | Depot: 200 items, any type. 15 plates | A unit with `inventory`: built |
| **Machine** | Assembler with a chosen recipe, input and output slots | One building per recipe | Built (`MachineDef`, `schema.rs:353`) |

Not taken: two-lane belts, filters, stack sizes, belt tiers beyond 2, fluids. One lane keeps the picture readable from an
RTS camera and the rule teachable in one sentence.

## 5. Factions

Same logistics rules, own models and names, different pressure.

**Humans** (wasteland army). Food from Farms. Build anywhere in sight. Cheap infantry, strong tanks, EMP against the line.

| Unit or building | Made at | Cost | Unlock |
| --- | --- | --- | --- |
| Rifle infantry | Barracks | 2 plates | start |
| EMP sapper (stops machines and arms for 4 s, stuns frames) | Barracks | 2 plates, 1 circuit | Pulse weapons (A) |
| MASER trooper | Barracks | 3 plates, 1 cell | Directed energy (B) |
| Engineer truck (repairs the line and vehicles) | Vehicle workshop | 4 plates, 2 parts | start with the workshop |
| Battle tank | Vehicle workshop | 6 plates, 4 parts | Vehicle engineering (A) |
| Laser air defence | Vehicle workshop | 4 plates, 2 parts, 2 cells | Directed energy (B) |
| Gun turret | placed | 30 plates | start |

**Machines** (the grid). Compute from the Core and Pylons. Build only inside the pylon grid; the field repairs and
strengthens units in it. Their units cost more refined items, so their line is longer and worth more to cut.

| Unit or building | Made at | Cost | Unlock |
| --- | --- | --- | --- |
| Robot dog | Assembler | 1 circuit | start |
| Humanoid robot | Assembler | 1 plate, 1 circuit | start |
| Hacker (takes control of a machine or a vehicle) | Assembler | 2 circuits, 2 cells | Intrusion (B) |
| Scan drone (flies, sees far) | Drone bay | 1 circuit, 1 cell | Flight (A) |
| Attack drone (flies) | Drone bay | 2 circuits, 2 cells | Swarm logic (B) |
| Sentient tank | Assembler | 4 plates, 3 circuits, 2 cells | Heavy frames (A) |
| Beam turret | placed, needs energy | 30 plates | start |

Both: Miner, Belt, Arm, Depot, Smelter, Parts press, Recycler at the start; the rest by research.

## 6. Research tree

A Lab (Humans: Salvage lab; Machines: Research node) researches one technology at a time. **A technology costs time and
nothing else.** The Lab needs no item and no arm. While it stands, a Lab holds supply: a Human lab draws 4 **Power**
(from Generators), a Machine node holds 4 **Compute** (army that the player cannot build). With too little power or
compute the Lab works at 1/4 speed. More Labs research in parallel, and each one costs its supply. So the price of
research is base space, power, and time that the enemy can see and attack. (StarCraft: research costs a building and
time. Here the cost in minerals is replaced by supply that the Lab holds.)

A technology has prerequisites (`TechnologyDef.prerequisites`, `crates/turts_mod_api/src/schema.rs:682`). A recipe names
the technology that it needs (`requires`, guide line 853, built). Three tiers; a tier opens when 3 technologies of the
tier before are done.

```
Tier A (30 s each)                  Tier B (60 s each)                   Tier C (90 s each)
Logistics 1 ── underground, splitter ─► Logistics 2 ── belt tier 2, long arm ─► Logistics 3 ── fast arm, miner x2
Electronics ── Recycler upgrades ─────► Lithium ── Cell plant ───────────────► Overclock ── machines +50 %
Fortification ── walls, turret +hp ───► Sensors ── turret range, radar ───────► (faction capstone)
H: Vehicle engineering ── tank ───────► H: Directed energy ── MASER, laser AD ► H: Reactor ── power x2, MASER +
H: Pulse weapons ── EMP sapper ───────► H: Hardened rounds / Plating ─────────► H: Orbital uplink (reveal + one strike)
M: Heavy frames ── Sentient tank ─────► M: Intrusion ── Hacker ───────────────► M: Self-repair everywhere
M: Flight ── Drone bay, Scan drone ───► M: Swarm logic ── Attack drone ───────► M: Mass fabrication (units -30 % time)
```

21 technologies for each faction. One Lab does about half of the tree in a 25 minute match: a player must choose, or pay
for a second Lab. The research effects use `StatModifier` (`schema.rs:624`); belt speed, arm speed, miner rate and
machine speed are not in `StatKind` today (**Gap E6**). A technology with no cost and a station that slows down when a
supply is short: the station `when_short` rule is NOT TRACED for research stations (question in E0).

## 7. A match

| Time | What the player does |
| --- | --- |
| 0:00 | Start: command centre with 150 plates, one Miner → Smelter → command centre already running (the start set), one Barracks or Assembler, 4 basic units. |
| 0 to 4 min | Second and third miner. First belt. Parts press. Generator and Lab. Scout. |
| 4 to 10 min | First research. A second ore patch or the first e-waste heap outside the base: a long belt, or a forward Smelter. First raids on far belts. Turrets on the line. |
| 10 to 20 min | Tier B. Tanks or drones. The centre heaps are contested. Underground belts under the defence line. |
| 20 to 30 min | Tier C or the kill. The side with the wider, safer line out-produces the other. |

The win rule stays: destroy the enemy command centre.

## 8. The computer opponent

No stock controller lays belts or arms (guide line 401). First form: the bot follows **authored layouts**: a list of
(building, offset from the command centre, facing) for each expansion step, placed when the plates allow, and rebuilt when
a piece dies (**Gap E7**). Shipped RTS games script the base plan of the computer the same way (StarCraft AI build scripts).

## 9. Engine gaps, in the order that I need them

| # | Gap | Why | Until it exists |
| --- | --- | --- | --- |
| E0 | Questions, not work: (a) does a build recipe take its cost from the store of the constructor (`CostSource::ProducerInventory` on a construction)? (b) can the HUD top bar show an item count of the command centre store? (c) do items on a belt show in the client? (d) can a research station slow down when a supply is short (`when_short` with `Rate`, as a producer does)? (NOT TRACED by me) | Rule 1 of section 2 | If (a) is no: an "item to balance" sink at the command centre |
| E3 | A miner drops its item on the belt or the unit in front of it | Factorio drill; saves one arm at each miner | An arm at each miner |
| E1 | Underground belt: entry and exit, up to 4 cells between, units and belts pass over | Crossing lines, belts under walls | No crossings |
| E2 | Splitter 1:1 | One patch feeds two machines | An arm between two belts |
| E6 | `StatKind` for belt speed, arm swing time, miner rate, machine recipe time | Logistics research | Tier 2 parts as new unit types |
| E7 | Bot: authored layouts with facings, rebuild of dead pieces | A computer opponent | The computer plays with a fixed start line only |
| E8 | HUD: the store of a selected building; what a factory waits for; an icon of the product over each machine (Factorio Alt view) | A base that a person can read | Text in the selection panel |
| E9 | An EMP hit stops a machine or an arm for the stun time | The Human raid tool | Sappers shoot the line |

Stage 1 ("first factory skirmish") needs E0 and nothing else: miner + arm, belts, Smelter, Parts press, Recycler, item
costs for units, a tree with plate costs and `requires` unlocks, 8 fighting units. Stages 2 and 3 add the gaps in order.

## 10. Art (this session makes them; Tripo, same style as the roster)

New models, for each faction: Miner, Smelter, Parts press, Recycler, Cell plant, Depot, Arm, Long arm, Belt piece, Underground belt end, Splitter. Machines also: Drone bay. Reused: Salvage lab
and Research node (labs), `belt_segment` (Machine belt), `lithium_extractor` (Machine Cell plant). Neutral: e-waste
heap, ore patch variants. Items on the belt (tiny, under 300 triangles): ore, e-waste, plate, part, circuit, cell. About 26 models. Not used any more: Supply truck and Hauler as gatherers (the Hauler can become a unit that
carries a Depot load across a gap, later).

## 12. Consistency rules of the world (operator, 2026-11-30)

The world must agree with itself. A weapon does what that thing would do.

- **A robot dog does not bite.** It is a machine with a tool on its head: a **shock prod** (a contact arc). Damage type
  `shock`: strong against people and light vehicles, weak against armour and structures. Sound and effect: an arc, not teeth.
- **An EMP acts on electronics only.** It does nothing to a person with a rifle. It stops Machine units (all of them are
  electronics), it stops Human **vehicles**, and it turns off Human **energy weapons** (MASER, laser air defence) and the
  electronics of turrets. It also stops miners, arms and machines of both sides (gap E9). So an EMP is not only an
  anti-Machine tool: a Machine pulse weapon (a later technology) hurts a Human tank army and a Human factory, and a Human
  player keeps rifle infantry because nothing electronic can stop it.
- **Each weapon names its physics:** bullet, shell (explosive), beam (Machine laser), maser (microwave: hurts people and
  fries electronics, weak on thick armour), shock (contact arc), emp (no wound, only electronics).
- **Each unit eats what it would eat.** People need food. Machines need compute and cells. Vehicles need parts.
- Check every new unit, technology and text against these rules before it goes in the package.

## 11. Open questions for the operator

1. One recipe for each building (my choice, for a base that reads at a glance), or a Factorio assembler with a recipe menu?
2. One-lane belts (my choice), or two lanes?
3. Is "plates in the command centre are the money" right, or do you want a bank number that a sink fills?
