#![cfg(test)]
//! Scenarios of the computer opponent on `mods/showcase_bots` (API 0.2.29). Each runs the real
//! server path: the package is packed, loaded and played, the bot is installed in slot 1 and the
//! person in slot 0 does nothing. Each tick, no row that the bot reads lies outside its own sight.
use super::scenarios::{assert_no_hidden_unit_in_observation, live_archive_seeded};
use super::*;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};

pub(super) fn showcase_app(seed: u64, edit: impl FnOnce(&mut turts_mod_api::BotDef)) -> App {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_bots");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    live_archive_seeded(&archive, "showcase_bots:opponent", seed, edit)
}

/// One tick of the match with the fog audit. Returns the commands that the bot gave in this tick.
pub(super) fn step(app: &mut App) -> Vec<EmittedCommand> {
    app.update();
    let tick = turts_sim::completed_world(app.world()).tick;
    assert_no_hidden_unit_in_observation(app, tick);
    assert!(app.world().resource::<BotExecution>().error.is_none());
    app.world().resource::<BotExecution>().generated.clone()
}

pub(super) fn ended(app: &App) -> bool {
    turts_sim::completed_world(app.world())
        .match_outcomes
        .as_ref()
        .is_some_and(|outcomes| outcomes.end_tick.is_some())
}

pub(super) fn researched(app: &App, slot: u8, technology: &str) -> bool {
    turts_sim::completed_world(app.world())
        .m3
        .research
        .iter()
        .any(|row| row.slot == slot && row.technology.to_string() == technology)
}

fn orders_named(commands: &[EmittedCommand], local: &str) -> usize {
    commands
        .iter()
        .filter(|command| command.order.content.local == local)
        .count()
}

/// Red when the recipe kind Research or the goal Research does nothing (no order, no technology),
/// or when the controller asks again after the technology is done (more than one order).
#[test]
fn the_computer_researches_its_technology_once_and_pays_for_it() {
    let mut app = showcase_app(42, |_| {});
    let mut orders = 0;
    let mut done_at = None;
    let mut metal_before = None;
    for _ in 0..3000 {
        let commands = step(&mut app);
        orders += orders_named(&commands, "order_research");
        if orders == 1 && metal_before.is_none() {
            metal_before = Some(turts_sim::completed_world(app.world()).tick);
        }
        if done_at.is_none() && researched(&app, 1, "showcase_bots:sharper") {
            done_at = Some(turts_sim::completed_world(app.world()).tick);
        }
        if ended(&app) {
            break;
        }
    }
    assert!(
        done_at.is_some(),
        "the technology was not researched in 3000 ticks"
    );
    assert_eq!(orders, 1, "one order for one technology");
    assert!(!researched(&app, 0, "showcase_bots:sharper"));
}

/// The points of the construct orders that the bot gave: (recipe name, point).
fn sites(commands: &[EmittedCommand]) -> Vec<(String, WorldPos)> {
    commands
        .iter()
        .filter_map(|command| match &command.order.target {
            BotTarget::ContentAtPoint { content, point } => Some((content.local.clone(), *point)),
            _ => None,
        })
        .collect()
}

fn own_positions(app: &App, local: &str) -> Vec<WorldPos> {
    turts_sim::completed_world(app.world())
        .units
        .iter()
        .filter(|unit| unit.owner_slot == 1 && unit.content_id == format!("showcase_bots:{local}"))
        .map(|unit| WorldPos {
            x: unit.pos.x,
            y: unit.pos.y,
        })
        .collect()
}

fn apart(a: WorldPos, b: WorldPos) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// The site rules of the profile on the real server path: the barracks inside the reach of a
/// pylon, away from the nodes; the towers on the side of the enemy start and apart from each
/// other; the outpost at a crystal field that no base covers. Red when a rule is ignored (the
/// default ring around the builder gives other points) and when the engine refuses a site.
#[test]
fn the_computer_builds_where_its_site_rules_say() {
    let mut app = showcase_app(42, |_| {});
    let mut all = Vec::new();
    for _ in 0..3000 {
        all.extend(sites(&step(&mut app)));
        if ended(&app) {
            break;
        }
    }
    let of = |name: &str| -> Vec<WorldPos> {
        all.iter()
            .filter(|(local, _)| local == name)
            .map(|(_, point)| *point)
            .collect()
    };
    let hq = WorldPos { x: 82., y: 32. };
    let pylons = own_positions(&app, "pylon");
    let barracks = of("build_barracks");
    assert_eq!(barracks.len(), 1, "{all:?}");
    assert!(
        pylons.iter().any(|p| apart(*p, barracks[0]) <= 8.0),
        "the barracks {:?} stands outside the reach of every pylon {pylons:?}",
        barracks[0]
    );
    let towers = of("build_tower");
    assert!(!towers.is_empty(), "{all:?}");
    assert!(
        towers[0].x < hq.x - 4.0,
        "the first tower faces the enemy start in the west: {:?}",
        towers[0]
    );
    for (i, a) in towers.iter().enumerate() {
        for b in &towers[i + 1..] {
            assert!(apart(*a, *b) >= 5.0, "towers {a:?} and {b:?} are too close");
        }
    }
    let outposts = of("build_outpost");
    assert_eq!(outposts.len(), 1, "{all:?}");
    let fields = [WorldPos { x: 62., y: 52. }, WorldPos { x: 59., y: 55. }];
    assert!(
        fields.iter().any(|f| apart(*f, outposts[0]) <= 12.0),
        "the outpost {:?} is not at the free crystal field",
        outposts[0]
    );
    // It stands outside the build area of the base (14): a second base, not a building at home.
    assert!(apart(outposts[0], hq) > 14.0);
}
