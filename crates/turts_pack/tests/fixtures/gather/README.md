# Fixture package `gather` (test data, not a game)

Owned by `crates/turts_pack/tests/gather_approach.rs`. It freezes the numbers that the gather-approach bounds were
measured with, so the tests do not move when `mods/hvm` changes its balance: gatherer radius 2.0, drop-off radius 6.0,
node radius 2.5, `interaction_range` 2.5, truck speed 6.3 and capacity 10, hauler speed 5.7 and capacity 12, 2 items a
second gathered, 20 a second unloaded, a flat 256 by 192 map with the drop-off at (32, 96) and one node at (52, 72), no fog.
The test packs it in memory (the server path: no visuals) and edits a scratch copy to switch `pass_own_gatherers` on.
