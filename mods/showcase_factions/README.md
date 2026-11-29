# Showcase: factions and neutrals

A small test game that shows the new engine features of API 0.2.27, in the simplest match. It is the example of a modder
for these features. It has plain shapes and no art. Copy a part of it, not the whole game.

| Feature | Where to look |
| --- | --- |
| **Lobby options** (a faction for each slot) | `match.ron`: `options`. The lobby (and the menu of `turts_client`, and the landing page of the match host) shows "Faction: Builders / Rushers". |
| **Start sets** (what a slot gets for its choice) | `match.ron`: `start_sets`. `maps/duel.ron` has only the Headquarters of each slot. Builders get 2 Workers, a Barracks and 250 credits. Rushers get 1 Worker, a Barracks, 3 Fighters and 100 credits. |
| **A computer for each choice** | `bots/opponent_builders.ron` and `bots/opponent_rushers.ron`: `for_option`. `--computer-slot 1` takes the profile that fits the choice of slot 1. |
| **A script reads the choices** | `scripts/main.rn`: `init` reads `game.slots()`, tells each player what the other side picked, and pays Rushers a bigger bounty. |
| **A neutral owner** (G10) | `match.ron`: `neutral` lists a Hostile `wolf` and a Passive `deer`. `maps/duel.ron` places two of each with `owner_slot: 255`. The wolves attack any unit that comes near the middle ore and walk back home; nobody picks a deer by itself; the units are grey and the statistics count their kills apart (`Creatures killed` on the result screen). |
| **A HUD for one side** | `interface/hud.ron`: `SlotOption(option: "faction", is: "builders")` shows a line and a button to Builders only. `OwnHas("showcase_factions:fighter")` hides the line "You have no Fighter yet" when the first Fighter exists. |

## Try it

    cargo run -p turts_pack -- mods/showcase_factions            # writes mods/showcase_factions.tar (delete it after)

    # Two computers against each other, Rushers against Builders, as fast as the machine goes. The two
    # profiles have `start_when: HumanPresent` (the computer waits for a person), so run this on a scratch copy
    # of the folder where `bots/*.ron` say `start_when: MatchRunning`:
    turts_server server.ron --max-speed --exit-at-match-end --stats stats.json \
        --slot-option 0,faction,rushers --slot-option 1,faction,builders \
        --bot 0,showcase_factions:opponent_rushers,1 --bot 1,showcase_factions:opponent_builders,2

    # You (Builders) against the computer (Rushers): the computer takes the profile for its choice.
    turts_client --solo mods/showcase_factions.tar --slot-option 0,faction,builders --slot-option 1,faction,rushers

In a lobby (two people), each player picks the faction before Ready. A mirror (both Rushers) is legal: `distinct` is `false`.
Set `distinct: true` in `match.ron` to forbid it.

Guide: [docs/modding/guide.md](../../docs/modding/guide.md), "Lobby options and start sets" in the section "match.ron".

## Art and licence

No art file is needed (see `mods/template`). The manifest licence is `LicenseRef-TBD`, as in the other packages of this repository.
