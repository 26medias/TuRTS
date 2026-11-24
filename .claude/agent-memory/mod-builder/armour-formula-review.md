---
name: armour-formula-review
description: Armour ratio proposal review 2026-11-14; verified gaps in the combat public API of worktree TuRTS-models-stage1 (API 0.2.4)
metadata:
  type: project
---

Review of the proposal "add Armour/(Armour+K) as a third armour mechanism" (2026-11-14), worktree
`/home/julien/Projects/TuRTS-models-stage1`.

Verified by a read (re-check before use; the worktree was under build):
- `ArmourDef` has one `class` and one `flat` (`crates/turts_mod_api/src/schema.rs:446`).
- `EffectDef` has one variant, `WeaponModifier` with `WeaponStat::Damage` (`schema.rs:333-345`).
  No technology can change armour. Gap filed: armour upgrade (StarCraft +1) is impossible.
- `CombatDef` = `damage_types`, `armour_classes`, `cells`, `minimum` (`schema.rs:884`).
- No package under `mods/` has a combat file or an `armour:` field. Gap filed: no example.
- `PrimaryField::Armour` exists (`crates/turts_mod_api/src/interface.rs:298`); its value with a
  ratio mechanism is not defined.

**Why:** the CEO asked about armour formulas; the gaps above limit a modder more than the formula.
**How to apply:** on a later combat artefact, check if an armour modifier effect, flat armour for
each damage type, and an additive bonus for each class were added.
