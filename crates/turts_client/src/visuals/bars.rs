//! Bars in the world: the progress bar of a site and of a running job, and the load bar of a
//! gatherer (API 0.2.4, row H11: `world.progress_bar`, `world.cargo_bar`). The replica gives the
//! fractions (`collect`); the system `draw_world_bars` keeps one background mesh and one fill mesh
//! for each bar, with the shared unit mesh and two shared materials for each kind. The bars show
//! only the state of the own slot (a site, a job and an inventory are owner records), so the
//! player never sees the progress of the enemy. Industry: Age of Empires II shows the progress bar
//! of a building under construction over the building; StarCraft II and Warcraft III show the
//! progress of the selected producer; Age of Empires II shows what a villager carries.

use super::materials::{
    RingOverlayMaterial, create_marker_overlay_material, world_units_for_pixels,
};
use super::*;
use crate::replica::Replica;
use turts_mod_api::ContentCatalog;
use turts_net_protocol::{InventoryPort, JobStage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum BarKind {
    /// A site that is built, or the job that runs in a selected producer.
    Progress,
    /// The load of a gatherer.
    Cargo,
}

/// The look of one kind of bar: the size in pixels and the two colours.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct BarLook {
    pub(super) size: Vec2,
    pub(super) background: Color,
    pub(super) fill: Color,
}

impl BarLook {
    fn from_style(style: &turts_mod_api::BarStyle) -> Self {
        Self {
            size: Vec2::new(f32::from(style.width), f32::from(style.height)),
            background: parse_hex(&style.background),
            fill: parse_hex(&style.fill),
        }
    }
}

/// The bars that the interface asks for. A bar with no style is not drawn: `None` is the default
/// of `world.progress_bar` and `world.cargo_bar`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct BarStyles {
    pub(super) progress: Option<BarLook>,
    pub(super) cargo: Option<BarLook>,
}

impl BarStyles {
    pub(super) fn from_world(world: Option<&turts_mod_api::WorldStyle>) -> Self {
        Self {
            progress: world
                .and_then(|world| world.progress_bar.as_ref())
                .map(BarLook::from_style),
            cargo: world
                .and_then(|world| world.cargo_bar.as_ref())
                .map(BarLook::from_style),
        }
    }

    pub(super) fn look(&self, kind: BarKind) -> Option<&BarLook> {
        match kind {
            BarKind::Progress => self.progress.as_ref(),
            BarKind::Cargo => self.cargo.as_ref(),
        }
    }
}

/// The shared materials of the bars: the background and the fill of each kind. They are overlay
/// materials (no depth test), so a bar is never hidden inside the model of a tall building, as
/// the rings of the selection are not.
#[derive(Default)]
pub(super) struct BarMaterials {
    materials: HashMap<BarKind, (Handle<RingOverlayMaterial>, Handle<RingOverlayMaterial>)>,
}

impl BarMaterials {
    pub(super) fn create(styles: &BarStyles, materials: &mut Assets<RingOverlayMaterial>) -> Self {
        let mut shared = HashMap::new();
        for kind in [BarKind::Progress, BarKind::Cargo] {
            if let Some(look) = styles.look(kind) {
                shared.insert(
                    kind,
                    (
                        create_marker_overlay_material(look.background, materials),
                        create_marker_overlay_material(look.fill, materials),
                    ),
                );
            }
        }
        Self { materials: shared }
    }
}

/// One bar for one frame: the kind, the unit and the filled part from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DesiredBar {
    pub(super) kind: BarKind,
    pub(super) unit: u32,
    pub(super) fraction: f32,
}

/// The bars of this frame, in the order of kind and unit.
///
/// - Progress: each own site, with `site_value / total`; and each selected own producer that has a
///   running job, with the elapsed ticks of the job over its duration.
/// - Cargo: each own unit that has a `gatherer` and an inventory, with the load over `capacity`,
///   while the load is above 0.
///
/// A kind with no look in `styles` gives no bar.
pub(super) fn collect(
    replica: &Replica,
    catalog: &ContentCatalog,
    selected: &HashSet<u32>,
    slot: u8,
    styles: &BarStyles,
) -> Vec<DesiredBar> {
    let mut bars = Vec::new();
    let own = |id: &u32| {
        replica
            .units
            .get(id)
            .is_some_and(|unit| unit.owner_slot == slot)
    };
    if styles.progress.is_some() {
        for site in replica.sites().filter(own) {
            let Some(record) = replica.site_progress(site) else {
                continue;
            };
            let done = replica.site_value(site).unwrap_or(0).min(record.total);
            bars.push(DesiredBar {
                kind: BarKind::Progress,
                unit: site,
                fraction: done as f32 / record.total.max(1) as f32,
            });
        }
        for queue in &replica.economy.queues {
            let producer = queue.producer.0;
            if !selected.contains(&producer) || !own(&producer) {
                continue;
            }
            let Some(job) = queue
                .jobs
                .iter()
                .find(|job| job.stage == JobStage::Running && job.duration_ticks > 0)
            else {
                continue;
            };
            let elapsed = replica.job_elapsed_ticks(producer, job.id.0);
            bars.push(DesiredBar {
                kind: BarKind::Progress,
                unit: producer,
                fraction: (elapsed as f32 / job.duration_ticks as f32).clamp(0.0, 1.0),
            });
        }
    }
    if styles.cargo.is_some() {
        for inventory in &replica.economy.inventories {
            let unit = inventory.unit.0;
            if inventory.port != InventoryPort::Main || !own(&unit) {
                continue;
            }
            let Some(definition) = replica.units.get(&unit).and_then(|unit| {
                turts_mod_api::ContentId::parse(&unit.content_id)
                    .ok()
                    .and_then(|id| catalog.units.get(&id))
            }) else {
                continue;
            };
            let Some(capacity) = definition
                .inventory
                .as_ref()
                .map(|inventory| inventory.capacity)
                .filter(|capacity| *capacity > 0 && definition.gatherer.is_some())
            else {
                continue;
            };
            let load: u64 = inventory.items.iter().map(|item| item.on_hand).sum();
            if load > 0 {
                bars.push(DesiredBar {
                    kind: BarKind::Cargo,
                    unit,
                    fraction: (load as f32 / capacity as f32).min(1.0),
                });
            }
        }
    }
    bars.sort_by_key(|bar| (bar.kind, bar.unit));
    bars.dedup_by(|a, b| (a.kind, a.unit) == (b.kind, b.unit));
    bars
}

/// The place of a fill inside its background: the background is one unit wide and the fill grows
/// from the left edge.
pub(super) fn fill_transform(fraction: f32) -> Transform {
    Transform {
        translation: Vec3::new(-(1.0 - fraction) * 0.5, 0.0, 0.08),
        scale: Vec3::new(fraction.max(0.001), 1.0, 1.0),
        ..default()
    }
}

#[derive(Component)]
pub(super) struct WorldBar {
    kind: BarKind,
    unit: u32,
}

#[derive(Component)]
pub(super) struct WorldBarFill {
    kind: BarKind,
    unit: u32,
}

/// Height above the unit in world units. The health bar stands at 2.2; the progress bar and the
/// load bar stand one step above it. A unit is either a building with a job (or a site) or a
/// gatherer, so the two never share a place.
const BAR_HEIGHT: f32 = 2.2;
/// The vertical step between two bars, in pixels.
const BAR_STEP_PX: f32 = 8.0;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_world_bars(
    mut commands: Commands,
    state: Res<crate::ingest::ReplicaState>,
    selected: Res<crate::debug_feed::SelectionFeed>,
    presented: Res<crate::present::Presented>,
    assets: Res<VisualAssets>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut backgrounds: Query<(Entity, &WorldBar, &mut Transform), Without<WorldBarFill>>,
    mut fills: Query<(&WorldBarFill, &mut Transform), Without<WorldBar>>,
) {
    let (Some(replica), Some(content), Some(welcome), Some((camera, camera_transform))) = (
        state.replica.as_ref(),
        state.content.as_ref(),
        state.welcome,
        cameras.iter().next(),
    ) else {
        for (entity, _, _) in &backgrounds {
            commands.entity(entity).despawn();
        }
        return;
    };
    if assets.bar_styles == BarStyles::default() && backgrounds.is_empty() {
        return;
    }
    let selected: HashSet<u32> = selected.0.iter().copied().collect();
    let bars = collect(
        replica,
        &content.catalog,
        &selected,
        welcome.slot,
        &assets.bar_styles,
    );
    let presented_by_id: HashMap<u32, &crate::present::PresentedUnit> = presented
        .units
        .iter()
        .map(|unit| (unit.unit_id, unit))
        .collect();
    let mut existing: HashMap<(BarKind, u32), (Entity, Mut<Transform>)> = backgrounds
        .iter_mut()
        .map(|(entity, id, transform)| ((id.kind, id.unit), (entity, transform)))
        .collect();
    let mut shown = HashSet::new();
    for bar in &bars {
        let (Some(unit), Some(look), Some((background, fill))) = (
            presented_by_id.get(&bar.unit),
            assets.bar_styles.look(bar.kind),
            assets.bar_materials.materials.get(&bar.kind),
        ) else {
            continue;
        };
        let height = crate::terrain::render::live_height_at(
            replica.terrain.as_ref(),
            unit.unit_id,
            unit.pos.x,
            unit.pos.y,
        )
        .unwrap_or(0.0)
            + crate::render::flight_height(&content.catalog, &unit.content_id);
        let base = world_to_scene(unit.pos) + Vec3::Y * (BAR_HEIGHT + height);
        let step =
            world_units_for_pixels(camera, camera_transform, base, Vec2::new(0.0, BAR_STEP_PX)).y;
        let position = base + Vec3::Y * step;
        let size = world_units_for_pixels(camera, camera_transform, position, look.size);
        let transform = Transform {
            translation: position,
            scale: Vec3::new(size.x, size.y, 0.1),
            ..default()
        };
        shown.insert((bar.kind, bar.unit));
        if let Some((_, current)) = existing.get_mut(&(bar.kind, bar.unit)) {
            if **current != transform {
                **current = transform;
            }
            continue;
        }
        let parent = commands
            .spawn((
                WorldBar {
                    kind: bar.kind,
                    unit: bar.unit,
                },
                Mesh3d(assets.bar.clone().unwrap_or_default()),
                MeshMaterial3d(background.clone()),
                transform,
            ))
            .id();
        commands.spawn((
            WorldBarFill {
                kind: bar.kind,
                unit: bar.unit,
            },
            Mesh3d(assets.bar.clone().unwrap_or_default()),
            MeshMaterial3d(fill.clone()),
            fill_transform(bar.fraction),
            ChildOf(parent),
        ));
    }
    for ((kind, unit), (entity, _)) in &existing {
        if !shown.contains(&(*kind, *unit)) {
            commands.entity(*entity).despawn();
        }
    }
    for (id, mut transform) in &mut fills {
        if let Some(bar) = bars
            .iter()
            .find(|bar| bar.kind == id.kind && bar.unit == id.unit)
        {
            let target = fill_transform(bar.fraction);
            if *transform != target {
                *transform = target;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::ClientContent,
        replica::{ReplicaContext, SnapshotOutcome},
    };
    use std::path::PathBuf;
    use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
    use turts_net_protocol::{
        BalanceState, InventoryState, JobId, JobProgress, JobState, Pos, QueueState, RateRecord,
        RecordState, SiteProgress, SlotId, Snapshot, UnitId, UnitSnapshot,
    };

    const BARRACKS: u32 = 1;
    const HARVESTER: u32 = 4;
    const SITE: u32 = 20;
    const ENEMY_SITE: u32 = 21;

    /// The real `mods/base` package, with the building recipe and the site placement that a
    /// site needs (the same set-up as `tests/mp1_store.rs`).
    fn content() -> ClientContent {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/base");
        let archive = PackageArchive::parse(&pack_dir(&base).expect("pack the base package"))
            .expect("parse the base package");
        let mut content = ClientContent::from_archives(&[archive]).expect("resolve the catalog");
        let recipe_id = ContentId::parse("base:build_command_center").unwrap();
        let output = ContentId::parse("base:command_center").unwrap();
        content.catalog.units.get_mut(&output).unwrap().placement =
            Some(turts_mod_api::SitePlacementDef {
                gap: 0.0,
                node_clearance: 0.0,
                in_build_area: false,
                site_health: turts_mod_api::Ratio::ONE,
            });
        let mut recipe = content.catalog.production.values().next().unwrap().clone();
        recipe.id = recipe_id.clone();
        recipe.output_unit = output;
        content.catalog.production.insert(recipe_id, recipe);
        content
    }

    fn rate(done: u64, total: u64) -> RateRecord {
        RateRecord {
            done,
            total,
            per_tick: 1,
            at_tick: 10,
            state: RecordState::Running,
            charged: vec![],
            held: false,
            held_since_tick: 0,
        }
    }

    fn unit(id: u32, content: &str, slot: u8, site: bool) -> UnitSnapshot {
        UnitSnapshot {
            unit_id: UnitId(id),
            content_id: format!("base:{content}"),
            owner_slot: SlotId(slot),
            facing: None,
            pos: Pos {
                x: id as f32,
                y: 8.0,
            },
            site,
        }
    }

    fn job(stage: JobStage) -> JobState {
        JobState {
            id: JobId(7),
            recipe: "base:train_rifleman".into(),
            stage,
            duration_ticks: 100,
            charged: vec![],
            reserved: vec![],
        }
    }

    fn inventory(unit: u32, ore: u64) -> InventoryState {
        InventoryState {
            unit: UnitId(unit),
            port: InventoryPort::Main,
            items: vec![BalanceState {
                resource: "base:ore".into(),
                on_hand: ore,
                reserved: 0,
            }],
        }
    }

    /// A replica of slot 0 at tick 10: an own site (25 of 100), an enemy site (no record: the wire carries site records of the owner only), an own
    /// producer with a job in `stage` (50 of 100 ticks), and an own harvester that carries 40 of
    /// 100.
    fn own_replica(stage: JobStage) -> (Replica, ClientContent) {
        let content = content();
        let mut replica = Replica::new(20);
        replica.set_context(ReplicaContext::new(content.clone(), 0));
        let mut snapshot = Snapshot {
            tick: 10,
            units: vec![
                unit(BARRACKS, "command_center", 0, false),
                unit(HARVESTER, "harvester", 0, false),
                unit(SITE, "command_center", 0, true),
                unit(ENEMY_SITE, "command_center", 1, true),
            ],
            economy: turts_net_protocol::EconomyState {
                balances: vec![BalanceState {
                    resource: "base:credits".into(),
                    on_hand: 500,
                    reserved: 0,
                }],
                inventories: vec![inventory(HARVESTER, 40)],
                queues: vec![QueueState {
                    producer: UnitId(BARRACKS),
                    jobs: vec![job(stage)],
                    enabled: true,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        snapshot.records.sites = vec![SiteProgress {
            production: "base:build_command_center".into(),
            unit: UnitId(SITE),
            progress: rate(25, 100),
        }];
        snapshot.records.jobs = vec![JobProgress {
            producer: UnitId(BARRACKS),
            job: JobId(7),
            progress: rate(50, 100),
        }];
        assert_eq!(
            replica.apply_snapshot(&snapshot, bevy::platform::time::Instant::now()),
            SnapshotOutcome::Applied { replayed: 0 }
        );
        (replica, content)
    }

    fn look() -> BarLook {
        BarLook {
            size: Vec2::new(40.0, 5.0),
            background: Color::BLACK,
            fill: Color::WHITE,
        }
    }

    fn both() -> BarStyles {
        BarStyles {
            progress: Some(look()),
            cargo: Some(look()),
        }
    }

    fn fractions(bars: &[DesiredBar], kind: BarKind) -> Vec<(u32, f32)> {
        bars.iter()
            .filter(|bar| bar.kind == kind)
            .map(|bar| (bar.unit, bar.fraction))
            .collect()
    }

    /// Red when the progress bar shows the enemy site (it has no record), or when the fraction is not `done / total` of the site record.
    #[test]
    fn a_site_of_the_own_slot_gets_a_progress_bar() {
        let (replica, content) = own_replica(JobStage::Running);
        let bars = collect(&replica, &content.catalog, &HashSet::new(), 0, &both());
        assert_eq!(fractions(&bars, BarKind::Progress), vec![(SITE, 0.25)]);
    }

    /// Red when a producer shows its job bar without being selected, shows a job that waits, or
    /// reads the elapsed ticks wrong.
    #[test]
    fn a_selected_producer_with_a_running_job_gets_a_progress_bar() {
        let (replica, content) = own_replica(JobStage::Running);
        let selected = HashSet::from([BARRACKS]);
        let bars = collect(&replica, &content.catalog, &selected, 0, &both());
        assert_eq!(
            fractions(&bars, BarKind::Progress),
            vec![(BARRACKS, 0.5), (SITE, 0.25)]
        );
        let (waiting, content) = own_replica(JobStage::Queued);
        let bars = collect(&waiting, &content.catalog, &selected, 0, &both());
        assert_eq!(fractions(&bars, BarKind::Progress), vec![(SITE, 0.25)]);
    }

    /// Red when the bar shows an empty load, or a load over the capacity.
    #[test]
    fn a_gatherer_that_carries_something_gets_a_cargo_bar() {
        let (mut replica, content) = own_replica(JobStage::Running);
        let bars = collect(&replica, &content.catalog, &HashSet::new(), 0, &both());
        assert_eq!(fractions(&bars, BarKind::Cargo), vec![(HARVESTER, 0.4)]);
        replica.economy.inventories[0] = inventory(HARVESTER, 0);
        assert!(
            fractions(
                &collect(&replica, &content.catalog, &HashSet::new(), 0, &both()),
                BarKind::Cargo
            )
            .is_empty(),
            "an empty load shows no bar"
        );
        replica.economy.inventories[0] = inventory(HARVESTER, 999);
        assert_eq!(
            fractions(
                &collect(&replica, &content.catalog, &HashSet::new(), 0, &both()),
                BarKind::Cargo
            ),
            vec![(HARVESTER, 1.0)]
        );
    }

    /// Red when a bar shows although the mod wrote no style: `None` is no bar.
    #[test]
    fn no_style_gives_no_bar() {
        let (replica, content) = own_replica(JobStage::Running);
        let selected = HashSet::from([BARRACKS]);
        let none = collect(
            &replica,
            &content.catalog,
            &selected,
            0,
            &BarStyles::default(),
        );
        assert!(none.is_empty());
        let cargo_only = BarStyles {
            progress: None,
            cargo: Some(look()),
        };
        let bars = collect(&replica, &content.catalog, &selected, 0, &cargo_only);
        assert!(fractions(&bars, BarKind::Progress).is_empty());
        assert_eq!(fractions(&bars, BarKind::Cargo).len(), 1);
        // Another slot owns nothing here.
        assert!(collect(&replica, &content.catalog, &selected, 3, &both()).is_empty());
    }

    #[test]
    fn the_style_follows_the_world_block_and_the_fill_grows_from_the_left() {
        let world: turts_mod_api::WorldStyle = ron::from_str(
            r##"(ground: "#000000", grid: "#000000", selection: "#ffffff", health: "#00ff00", range: "#ffffff", show_range: false,
                tooltip: (background: "#000000", colour: "#ffffff", font: None, size: 14),
                health_bar: (width: 40, height: 5, background: "#000000", health: "#00ff00"),
                progress_bar: Some((width: 50, height: 6, background: "#101010", fill: "#00ffff")))"##,
        )
        .unwrap();
        let styles = BarStyles::from_world(Some(&world));
        let progress = styles.progress.expect("progress style");
        assert_eq!(progress.size, Vec2::new(50.0, 6.0));
        assert_eq!(progress.fill, Color::srgb(0.0, 1.0, 1.0));
        assert!(styles.cargo.is_none());
        assert_eq!(BarStyles::from_world(None), BarStyles::default());
        for fraction in [0.25_f32, 0.5, 1.0] {
            let fill = fill_transform(fraction);
            assert!(
                (fill.translation.x - fill.scale.x / 2.0 + 0.5).abs() < 1e-6,
                "the left edge of the fill is the left edge of the bar at {fraction}"
            );
        }
    }
}
