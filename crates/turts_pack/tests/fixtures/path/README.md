# Fixture package `path` (test data, not a game)

Owned by `crates/turts_pack/tests/static_path.rs`. It freezes the layout and the numbers that the static-body path tests use, so
the tests do not move when `mods/hvm` changes its layout or balance: a flat 256 by 192 map, the start base of `mods/hvm` of
2026-11-30 (headquarters radius 6.0 at (32, 96), a turret of radius 1.8 at (60, 96), trucks of radius 2.0 and speed 6.3 at
(52, 96), (46, 105) and (46, 87)), a trooper of radius 0.95 and speed 3.45, a barracks of radius 4.5, a workshop of radius 5.0, one
ore node of radius 2.5 at (52, 72). The test makes the relief form of the same map by text edits (the terrain block of `mods/hvm`,
a movement class and a material).
