# Bot showcase

A test package with plain shapes and no art. It shows what a package can ask of the stock computer controllers
(`engine:opening`, `engine:economy`, `engine:production`, `engine:squads`). Copy `bots/opponent.ron` as a start.
See "The computer opponent" in `docs/modding/guide.md`.

The map `arena` is 96 by 64 with fog of war. Slot 0 is a person (or an idle side); slot 1 is the computer (`bots/opponent.ron`).
`bots/idle.ron` is a side that does nothing (`--bot 0,showcase_bots:idle,1`).

## Research (API 0.2.29)

Look at: `bots/opponent.ron`, recipe `sharper` (`kind: Research`) and the opening goal `upgrade`
(`Research(recipe: "sharper")`). The computer builds a Laboratory, then researches `technologies/sharper.ron` when it
can pay. It asks once: when the slot has the technology the goal stays quiet.
