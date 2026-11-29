# Outpost

A small game made from [mods/template](../template) by following [docs/modding/guide.md](../../docs/modding/guide.md).
It differs from the skirmish in three rules that a player sees:

- Two resources. Ore becomes credits. Crystal becomes gems. Archers and Riders cost gems.
  The crystal is in the middle of the map.
- Three fighting units in a triangle: Lancer beats Rider, Rider beats Archer, Archer beats Lancer.
- Two key buildings. You lose when you lose your Headquarters or your Signal beacon. A fast Rider can end a match early.

- A script (`scripts/main.rn`). Hold the hill in the middle of the map for 60 seconds, with no enemy unit in it, and you win. A line at the top shows the time, and a message line shows the waves. A bounty pays 10 credits for a fighting unit and 5 for a worker.

The computer waits until you join. Same art rule as the template: plain shapes, no art files, licence `LicenseRef-TBD`.
