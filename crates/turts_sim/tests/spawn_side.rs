//! Where a new unit appears (QA lane "slot0", 2026-12-01, round 2 the same day).
//!
//! The package lists the spawn offsets of a producer in one order, the same for every slot ((+x, 0) first). The
//! first free offset won. On a map that mirrors about its middle line, a base in the west saw its new units appear
//! toward the middle, and a base in the east saw them appear behind it (and in the way of the building site that
//! the computer keeps behind the base). Measured on the map "front" of `mods/hvm`: the east computer lost first
//! sites to a hauler that had just come out of its core (docs/measurements/slot0.md).
//!
//! The rule now: the offset that faces the rally point is tried first (the middle of the map when the rally
//! point is the producer itself); offsets that face it alike are ranked by how much they face the middle of the
//! map; only then the order of the list decides. The mirror matrix below runs two mirror producers for several
//! lists, rally points and blockers, and wants exact mirror images.
use turts_mod_api::{ContentId, MapSize, Placement, SourceDef, WorldPos};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::economy::production::queue_production;
use turts_sim::{
    SlotId, UnitOrders, Vec2, headless_app, install_package, snapshot, stage_package, unit_entity,
};

const WIDTH: f32 = 256.0;
const HEIGHT: f32 = 192.0;

/// The line that the second producer mirrors the first about.
#[derive(Clone, Copy, Debug)]
enum Mirror {
    /// About x = 128 (a west base and an east base).
    X,
    /// About y = 96 (a north base and a south base).
    Y,
}
impl Mirror {
    fn point(self, p: Vec2) -> Vec2 {
        match self {
            Mirror::X => Vec2::new(WIDTH - p.x, p.y),
            Mirror::Y => Vec2::new(p.x, HEIGHT - p.y),
        }
    }
    fn offset(self, o: Vec2) -> Vec2 {
        match self {
            Mirror::X => Vec2::new(-o.x, o.y),
            Mirror::Y => Vec2::new(o.x, -o.y),
        }
    }
}

/// The rally point of the first producer; `None` is the default (the middle of the map).
#[derive(Clone, Copy, Debug)]
enum Rally {
    Default,
    /// The producer itself.
    Here,
    /// This far from the producer, as an offset.
    By(f32, f32),
}

/// Two barracks that mirror each other about `mirror` on a 256 x 192 map, the first at `first` (slot 0), the
/// second at the mirror point (slot 1). `list` is the `spawn_offsets` of the barracks. A soldier stands at each of
/// the first `blocked` offsets of the list, at both barracks (mirrored). Returns the place where the first new
/// soldier of each barracks appears.
fn spawn_pair(
    list: &[(f32, f32)],
    rally: Rally,
    blocked: usize,
    mirror: Mirror,
    first: Vec2,
) -> [Vec2; 2] {
    let mut app = headless_app(20);
    let bytes =
        pack_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish"))
            .unwrap();
    let archive = PackageArchive::parse(&bytes).unwrap();
    let mut catalog = archive.content().unwrap();
    catalog
        .units
        .get_mut(&ContentId::parse("skirmish:barracks").unwrap())
        .unwrap()
        .producer
        .as_mut()
        .unwrap()
        .spawn_offsets = list
        .iter()
        .map(|(x, y)| WorldPos { x: *x, y: *y })
        .collect();
    let (file, mut map) = archive.maps().unwrap().remove(0);
    map.size = MapSize {
        x: WIDTH,
        y: HEIGHT,
    };
    map.placements.clear();
    map.nodes.clear();
    map.belts.clear();
    let second = mirror.point(first);
    let place = |unit: &str, slot: u8, p: Vec2| Placement {
        unit: unit.into(),
        owner_slot: slot,
        pos: WorldPos { x: p.x, y: p.y },
        contents: vec![],
        facing: None,
        start_order: None,
    };
    map.placements.push(place("skirmish:barracks", 0, first));
    map.placements.push(place("skirmish:barracks", 1, second));
    for (x, y) in list.iter().take(blocked) {
        let offset = Vec2::new(*x, *y);
        map.placements
            .push(place("skirmish:soldier", 0, first + offset));
        map.placements
            .push(place("skirmish:soldier", 1, second + mirror.offset(offset)));
    }
    for slot in &mut map.slot_economy {
        for balance in &mut slot.balances {
            balance.amount = 100_000;
        }
    }
    let staged = stage_package(app.world(), catalog, SourceDef { file, value: map }, 20).unwrap();
    install_package(app.world_mut(), staged);
    let blockers: Vec<u32> = snapshot(app.world_mut())
        .iter()
        .filter(|unit| unit.content_id == "skirmish:soldier")
        .map(|unit| unit.unit_id)
        .collect();
    if let Rally::By(dx, dy) = rally {
        for (producer, home, point) in [
            (1u32, first, first + Vec2::new(dx, dy)),
            (2u32, second, mirror.point(first + Vec2::new(dx, dy))),
        ] {
            let _ = home;
            let entity = unit_entity(app.world(), producer).unwrap();
            let mut orders = app
                .world()
                .get::<UnitOrders>(entity)
                .cloned()
                .unwrap_or_default();
            orders.rally = Some(point);
            app.world_mut().entity_mut(entity).insert(orders);
        }
    }
    if let Rally::Here = rally {
        for (producer, home) in [(1u32, first), (2u32, second)] {
            let entity = unit_entity(app.world(), producer).unwrap();
            let mut orders = app
                .world()
                .get::<UnitOrders>(entity)
                .cloned()
                .unwrap_or_default();
            orders.rally = Some(home);
            app.world_mut().entity_mut(entity).insert(orders);
        }
    }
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
            if unit.content_id == "skirmish:soldier"
                && usize::from(unit.owner_slot) < 2
                && !blockers.contains(&unit.unit_id)
            {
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

const DEFAULT_LIST: [(f32, f32); 4] = [(3.5, 0.0), (0.0, 3.5), (0.0, -3.5), (-3.5, 0.0)];

/// Red when the first free offset of the list wins whatever the side of the base: the soldier of the east base
/// comes out at x 224 + offset (behind the base), not at the mirror point of the soldier of the west base.
#[test]
fn a_new_unit_appears_at_the_mirror_point_in_two_mirror_bases() {
    let [west, east] = spawn_pair(
        &DEFAULT_LIST,
        Rally::Default,
        0,
        Mirror::X,
        Vec2::new(32.0, 96.0),
    );
    assert_eq!(
        (east.x, east.y),
        (256.0 - west.x, west.y),
        "west soldier {west:?}, east soldier {east:?}"
    );
    // The new unit comes out on the side of the middle of the map, as the soldier of the west base does.
    assert!(west.x > 32.0, "the soldier faces the rally point: {west:?}");
}

/// The mirror matrix. Lists of four offsets in several orders (the list of the HQ of `mods/hvm` starts with
/// north; a list can start with (0, -y), which gave a negative zero in the dot product), with diagonals; the
/// rally point at the producer, straight north, south, west, east, aslant, and the default; none, one and two
/// offsets blocked. Two bases that mirror each other about x = 128 or about y = 96 must see the new unit at mirror
/// points. Red when a tie between two offsets that face the rally point alike goes to the order of the list
/// (the +x offset wins on both sides), or when a negative zero orders (0, -y) before (0, +y).
#[test]
fn the_mirror_matrix_of_spawn_places_is_exact() {
    let lists: [&[(f32, f32)]; 5] = [
        &[(0.0, 3.5), (3.5, 0.0), (0.0, -3.5), (-3.5, 0.0)],
        &DEFAULT_LIST,
        &[(0.0, -3.5), (3.5, 0.0), (0.0, 3.5), (-3.5, 0.0)],
        &[(3.5, 0.0), (-3.5, 0.0), (0.0, 3.5), (0.0, -3.5)],
        &[
            (2.5, 2.5),
            (2.5, -2.5),
            (-2.5, 2.5),
            (-2.5, -2.5),
            (3.5, 0.0),
            (-3.5, 0.0),
            (0.0, 3.5),
            (0.0, -3.5),
        ],
    ];
    let rallies = [
        Rally::Default,
        Rally::Here,
        Rally::By(0.0, -20.0),
        Rally::By(0.0, 20.0),
        Rally::By(-20.0, 0.0),
        Rally::By(20.0, 0.0),
        Rally::By(20.0, 7.0),
    ];
    let mut failures = Vec::new();
    let mut cases = 0;
    for (mirror, first) in [
        (Mirror::X, Vec2::new(32.0, 96.0)),
        (Mirror::X, Vec2::new(40.0, 60.0)),
        (Mirror::Y, Vec2::new(40.0, 48.0)),
    ] {
        for (index, list) in lists.iter().enumerate() {
            for rally in rallies {
                for blocked in 0..3 {
                    cases += 1;
                    let [a, b] = spawn_pair(list, rally, blocked, mirror, first);
                    let want = mirror.point(a);
                    if (b - want).length() > 1e-3 {
                        failures.push(format!(
                            "{mirror:?} at {first:?}, list {index}, {rally:?}, {blocked} blocked: {a:?} and {b:?}, mirror wanted {want:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {cases} cases are not mirror images, for example:\n{}",
        failures.len(),
        failures
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
