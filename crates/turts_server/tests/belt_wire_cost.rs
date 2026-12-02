//! A measurement, not a check (T-71; belt decision 7 of 2026-12-02): the size of the belt records in the
//! state that the server sends each tick, with and without the records of the belts of another slot.
//!
//! The real simulation runs the package `forge` with a generated map: each of the two slots has `ROWS`
//! lines of `PIECES` belt pieces, and each line has a drill and an arm at its start and an arm and a press
//! at its end. The export is the export of the server (`src/export.rs`), and the size is the size that the
//! server counts (`outbound::payload_bytes`: postcard).
//!
//! Run: `cargo test -p turts_server --release --locked --test belt_wire_cost -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::Path;

#[allow(dead_code)] // This probe uses only part of the shared server projection.
#[path = "../src/export.rs"]
mod export;
#[allow(dead_code)] // This probe uses only part of the shared server projection.
#[path = "../src/permissions.rs"]
mod permissions;

use permissions::{ObservationArea, ObservationPermissions};
use turts_mod_runtime::archive::PackageArchive;
use turts_mod_runtime::pack::pack_files;
use turts_net_protocol::messages as wire;
use turts_sim::economy::events::{committed_tick, completed_world};
use turts_sim::{SlotId, headless_app, initialize_completed_world};

const ROWS: u32 = 10;
const PIECES: u32 = 30;
const TICK_HZ: u32 = 20;
const SECONDS: u32 = 120;
const WINDOW_SECONDS: u32 = 10;

/// A policy with fog rules that sees each unit: the export takes the path of a match with fog, which
/// sends a record only for a piece that changed.
struct SeesAll;
impl ObservationPermissions for SeesAll {
    fn unit_visible(&self, _: u8, _: u32, _: u8) -> bool {
        true
    }
    fn node_visible(&self, _: u8, _: u32) -> bool {
        true
    }
    fn area_observed(&self, _: u8, _: ObservationArea) -> bool {
        true
    }
}

fn read_files(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            read_files(root, &path, out);
        } else {
            let key = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            out.insert(key, std::fs::read(&path).unwrap());
        }
    }
}

/// The map of `forge` with `ROWS` copies of its belt line for each of the two slots.
fn map() -> String {
    let mut placements = String::new();
    let mut nodes = String::new();
    let mut belts = String::new();
    let end = 9 + PIECES;
    for slot in 0..2 {
        for row in 0..ROWS {
            let y = 4 + 4 * (slot * ROWS + row);
            placements += &format!(
                r#"(unit: "forge:drill", owner_slot: {slot}, pos: (x: 6.0, y: {y}.0), contents: []),
                (unit: "forge:arm_loader", owner_slot: {slot}, pos: (x: 8.0, y: {y}.0), contents: [], facing: Some(PosX)),
                (unit: "forge:arm_loader", owner_slot: {slot}, pos: (x: {end}.0, y: {y}.0), contents: [], facing: Some(PosX)),
                (unit: "forge:press", owner_slot: {slot}, pos: (x: {}.0, y: {y}.0), contents: []),"#,
                end + 2
            );
            nodes += &format!(
                r#"(node: "forge:ore_vein", pos: (x: 3.5, y: {y}.0), remaining: 100000),"#
            );
            belts += &format!(
                r#"(conveyor: "forge:belt", owner_slot: {slot}, start: (x: 9.0, y: {y}.0), facing: PosX, pieces: {PIECES}),"#
            );
        }
    }
    format!(
        r#"(id: "proving_ground", size: (x: {}.0, y: {}.0), placements: [{placements}], nodes: [{nodes}], slot_economy: [], belts: [{belts}])"#,
        end + 8,
        8 + 8 * ROWS
    )
}

fn size<T: serde::Serialize>(message: &T) -> usize {
    postcard::experimental::serialized_size(message).unwrap()
}

/// The size of `delta` as sent, with the belt records of the own slot only, and with no belt record.
fn sizes(delta: &wire::WorldDelta, own: &dyn Fn(u32) -> bool) -> [usize; 3] {
    let mut own_only = delta.clone();
    own_only.belts.retain(|record| own(record.piece.0));
    let mut none = delta.clone();
    none.belts.clear();
    [size(delta), size(&own_only), size(&none)]
}

#[derive(Default, Clone, Copy)]
struct Window {
    ticks: u32,
    /// As sent, own belts only, no belts: the sum and the largest tick.
    sum: [usize; 3],
    max: [usize; 3],
    records: usize,
    foreign_records: usize,
}

impl Window {
    fn add(&mut self, delta: &wire::WorldDelta, own: &dyn Fn(u32) -> bool) {
        let sizes = sizes(delta, own);
        self.ticks += 1;
        for (index, size) in sizes.into_iter().enumerate() {
            self.sum[index] += size;
            self.max[index] = self.max[index].max(size);
        }
        self.records += delta.belts.len();
        self.foreign_records += delta.belts.iter().filter(|r| !own(r.piece.0)).count();
    }
    fn line(&self, path: &str, until: u32, items: usize) -> String {
        let per_second = |index: usize| self.sum[index] * TICK_HZ as usize / self.ticks as usize;
        format!(
            "{path}\t{until}\t{items}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.records / self.ticks as usize,
            self.foreign_records / self.ticks as usize,
            per_second(0),
            per_second(1),
            per_second(2),
            self.max[0],
            self.max[1],
            self.max[2],
        )
    }
}

#[test]
#[ignore = "a measurement"]
fn belt_records_bytes_for_each_second() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/forge");
    let mut files = BTreeMap::new();
    read_files(&root, &root, &mut files);
    files.insert("maps/proving_ground.ron".into(), map().into_bytes());
    let archive = PackageArchive::parse(&pack_files(&files).unwrap()).unwrap();
    let mut app = headless_app(TICK_HZ as u16);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    initialize_completed_world(app.world_mut());

    let slot = SlotId(0);
    let view = completed_world(app.world());
    let owners: BTreeMap<u32, u8> = view
        .units
        .iter()
        .map(|unit| (unit.unit_id, unit.owner_slot))
        .collect();
    let own = |unit: u32| owners.get(&unit) == Some(&slot.0);
    let pieces = view
        .m3
        .raw_belts
        .iter()
        .map(|line| line.pieces.len())
        .sum::<usize>();
    let snapshot = export::snapshot_for(view, slot);
    println!(
        "map: {} belt lines, {pieces} belt pieces ({} of slot 0), {} units; snapshot {} bytes, {} with the own belts only",
        view.m3.raw_belts.len(),
        snapshot.belts.iter().filter(|r| own(r.piece.0)).count(),
        view.units.len(),
        size(&snapshot),
        {
            let mut own_only = snapshot.clone();
            own_only.belts.retain(|record| own(record.piece.0));
            size(&own_only)
        },
    );
    let full = wire::BeltPieceRecord {
        piece: wire::UnitId(1000),
        slots: vec![Some("forge:ore".into()); 4],
    };
    let empty = wire::BeltPieceRecord {
        piece: wire::UnitId(1000),
        slots: vec![None; 4],
    };
    println!(
        "one record: {} bytes for a full piece of 4 slots of forge:ore, {} bytes for an empty piece",
        size(&full),
        size(&empty)
    );
    println!(
        "path\tuntil_s\titems_on_belts\trecords_per_tick\tforeign_records_per_tick\tbytes_per_s\tbytes_per_s_own_belts_only\tbytes_per_s_no_belts\tmax_tick_bytes\tmax_tick_own_only\tmax_tick_no_belts"
    );
    let (_, mut history) = export::snapshot_for_with_permissions(view, slot, &SeesAll);
    let mut public = Window::default();
    let mut fog = Window::default();
    for tick in 1..=SECONDS * TICK_HZ {
        app.update();
        let batch = committed_tick(app.world());
        let view = completed_world(app.world());
        public.add(&export::delta_for(batch, view, slot), &own);
        match export::delta_for_with_permissions(batch, view, slot, &SeesAll, &history) {
            Ok((delta, next)) => {
                fog.add(&delta, &own);
                history = next;
            }
            Err(_) => panic!("tick {tick}: the set of units changed; the probe has no such case"),
        }
        if tick % (WINDOW_SECONDS * TICK_HZ) == 0 {
            let items = view
                .m3
                .raw_belts
                .iter()
                .flat_map(|line| &line.pieces)
                .flat_map(|piece| &piece.slots)
                .filter(|slot| slot.item.is_some())
                .count();
            println!("{}", public.line("no_fog", tick / TICK_HZ, items));
            println!("{}", fog.line("fog", tick / TICK_HZ, items));
            public = Window::default();
            fog = Window::default();
        }
    }
}
