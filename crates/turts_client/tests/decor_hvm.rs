//! API 0.2.34: the decoration of the real package `mods/hvm`, read through the client path: the anchors come
//! from the map, and the plan keeps clear of them.
use bevy::prelude::Vec2;
use turts_client::{acquire::build_acquired, decor::plan_all};

/// Red when the anchors of the map are not read (no start places: objects stand on the aprons), when a
/// keep-out distance of the entries is not used, or when the plan places far fewer objects than the map asks.
#[test]
fn the_plan_of_the_hvm_map_keeps_clear_of_its_start_places_and_ore_fields() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/hvm");
    let archive = turts_mod_runtime::archive::PackageArchive::parse(
        &turts_mod_runtime::pack::pack_dir(&root).unwrap(),
    )
    .unwrap();
    let acquired = build_acquired(&[archive], String::new()).unwrap();
    let presentation = &acquired.presentation;
    let anchors = &presentation.decor_anchors;
    assert_eq!(anchors.start_places.len(), 2);
    assert_eq!(anchors.nodes.len(), 14);
    assert!(anchors.placements.is_empty());
    let entries = &presentation.ground.as_ref().unwrap().decoration;
    let map = Vec2::new(acquired.map_size.0, acquired.map_size.1);
    let planned = plan_all(entries, map, anchors);
    println!("planned objects: {}", planned.len());
    let asked: u32 = entries.iter().map(|e| e.count).sum();
    assert!(
        planned.len() as u32 * 10 >= asked * 8,
        "{} of {asked} placed",
        planned.len()
    );
    assert!(
        planned.len() <= 2000,
        "the budget of the browser test is 2000 objects"
    );
    for object in &planned {
        for start in &anchors.start_places {
            assert!(object.pos.distance(*start) >= 25.0, "{:?}", object.pos);
        }
        for node in &anchors.nodes {
            assert!(object.pos.distance(*node) >= 7.0, "{:?}", object.pos);
        }
    }
    // The same plan twice: the places do not depend on the run.
    assert_eq!(planned, plan_all(entries, map, anchors));
}
