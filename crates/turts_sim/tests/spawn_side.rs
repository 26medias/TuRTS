//! Where a new unit appears (QA lane "slot0", 2026-12-01).
//!
//! The package lists the spawn offsets of a producer in one order, the same for every slot ((+x, 0) first). The
//! first free offset won. On a map that mirrors about its middle line, a base in the west saw its new units appear
//! toward the middle, and a base in the east saw them appear behind it (and in the way of the building site that
//! the computer keeps behind the base). Measured on the map "front" of `mods/hvm`: the east computer lost first
//! sites to a hauler that had just come out of its core (docs/measurements/slot0.md).
//!
//! The rule now: the offset that faces the rally point (the middle of the map by default) is tried first. The rest
//! keep the order of the list.
use turts_mod_api::{ContentId, MapSize, Placement, SourceDef, WorldPos};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::economy::production::queue_production;
use turts_sim::{SlotId, Vec2, headless_app, install_package, snapshot, stage_package};

/// Two barracks on a 256 x 192 map: slot 0 in the west, slot 1 at the mirror point in the east. Both are mirror
/// images. The first soldier of each slot is the one under test.
fn first_soldiers() -> [Vec2; 2] {
    let mut app = headless_app(20);
    let bytes =
        pack_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish"))
            .unwrap();
    let archive = PackageArchive::parse(&bytes).unwrap();
    let catalog = archive.content().unwrap();
    let (file, mut map) = archive.maps().unwrap().remove(0);
    map.size = MapSize { x: 256.0, y: 192.0 };
    map.placements.clear();
    map.nodes.clear();
    map.belts.clear();
    for (slot, x) in [(0u8, 32.0f32), (1u8, 224.0f32)] {
        map.placements.push(Placement {
            unit: "skirmish:barracks".into(),
            owner_slot: slot,
            pos: WorldPos { x, y: 96.0 },
            contents: vec![],
            facing: None,
            start_order: None,
        });
    }
    for slot in &mut map.slot_economy {
        for balance in &mut slot.balances {
            balance.amount = 100_000;
        }
    }
    let staged = stage_package(app.world(), catalog, SourceDef { file, value: map }, 20).unwrap();
    install_package(app.world_mut(), staged);
    for (slot, producer) in [(0u8, 1u32), (1u8, 2u32)] {
        queue_production(
            app.world_mut(),
            SlotId(slot),
            producer,
            ContentId::parse("skirmish:train_soldier").unwrap(),
        )
        .unwrap();
    }
    let mut seen: [Option<Vec2>; 2] = [None, None];
    for _ in 0..400 {
        app.update();
        for unit in snapshot(app.world_mut()) {
            if unit.content_id == "skirmish:soldier" && usize::from(unit.owner_slot) < 2 {
                seen[usize::from(unit.owner_slot)].get_or_insert(unit.pos);
            }
        }
        if seen.iter().all(Option::is_some) {
            break;
        }
    }
    [
        seen[0].expect("slot 0 soldier"),
        seen[1].expect("slot 1 soldier"),
    ]
}

/// Red when the first free offset of the list wins whatever the side of the base: the soldier of the east base
/// comes out at x 224 + offset (behind the base), not at the mirror point of the soldier of the west base.
#[test]
fn a_new_unit_appears_at_the_mirror_point_in_two_mirror_bases() {
    let [west, east] = first_soldiers();
    assert_eq!(
        (east.x, east.y),
        (256.0 - west.x, west.y),
        "west soldier {west:?}, east soldier {east:?}"
    );
    // The new unit comes out on the side of the middle of the map, as the soldier of the west base does.
    assert!(west.x > 32.0, "the soldier faces the rally point: {west:?}");
}
