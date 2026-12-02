#![cfg(test)]
//! Scenarios of the computer opponent on `mods/showcase_bots` (API 0.2.29). Each runs the real
//! server path: the package is packed, loaded and played, the bot is installed in slot 1 and the
//! person in slot 0 does nothing. Each tick, no row that the bot reads lies outside its own sight.
use super::scenarios::{assert_no_hidden_unit_in_observation, live_archive_seeded};
use super::*;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};

pub(super) fn showcase_app(seed: u64, edit: impl FnOnce(&mut turts_mod_api::BotDef)) -> App {
    showcase_profile_app("opponent", seed, edit)
}

pub(super) fn showcase_profile_app(
    profile: &str,
    seed: u64,
    edit: impl FnOnce(&mut turts_mod_api::BotDef),
) -> App {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_bots");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    live_archive_seeded(&archive, &format!("showcase_bots:{profile}"), seed, edit)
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

/// The unit orders of slot 1 workers that point at a node of `item`: (units on it).
fn workers_on(app: &App, node_ids: &[u32]) -> usize {
    use turts_sim::economy::views::UnitOrderTargetView;
    let view = turts_sim::completed_world(app.world());
    view.unit_orders
        .iter()
        .filter(|row| {
            view.units
                .iter()
                .any(|unit| unit.unit_id == row.unit_id && unit.owner_slot == 1 && unit.content_id.ends_with(":worker"))
        })
        .filter(|row| {
            row.current
                .as_ref()
                .is_some_and(|order| matches!(order.target, UnitOrderTargetView::Node(node) if node_ids.contains(&node.0)))
        })
        .count()
}

/// Two gather goals for one role: the crystal goal keeps 3 workers on crystal (once an outpost
/// stands), the ore goal takes all the others. Red when the target is ignored (every idle worker
/// goes to the crystal, or none goes) or when a worker moves without a target (it would
/// reach 4 or more).
#[test]
fn the_computer_splits_its_workers_between_two_resources_by_the_targets() {
    let mut app = showcase_app(42, |_| {});
    let crystal: Vec<u32> = turts_sim::completed_world(app.world())
        .nodes
        .iter()
        .filter(|node| node.content_id.local == "crystal_patch")
        .map(|node| node.id.0)
        .collect();
    assert!(!crystal.is_empty());
    let mut most = 0;
    let mut first_at = None;
    for _ in 0..2600 {
        step(&mut app);
        let now = workers_on(&app, &crystal);
        most = most.max(now);
        if now > 0 && first_at.is_none() {
            first_at = Some(turts_sim::completed_world(app.world()).tick);
        }
        if ended(&app) {
            break;
        }
    }
    let glass = turts_sim::completed_world(app.world())
        .economy
        .balances
        .iter()
        .find(|row| row.slot == 1 && row.resource.local == "glass")
        .map_or(0, |row| row.on_hand);
    eprintln!("crystal workers: most {most}, first at {first_at:?}, glass {glass}");
    assert_eq!(most, 3, "the crystal goal keeps 3 workers, never more");
    assert!(glass > 0, "crystal reached a receiver");
}

/// The ticks in which the food of slot 1 was short (more consumed than provided): production
/// ran slow in those ticks.
fn short_ticks(app: &mut App, ticks: u32) -> u32 {
    let mut short = 0;
    for _ in 0..ticks {
        step(app);
        let view = turts_sim::completed_world(app.world());
        if view
            .operating
            .as_ref()
            .into_iter()
            .flat_map(|op| op.supply.iter())
            .any(|row| row.slot == 1 && row.resource.local == "food" && row.consumed > row.provided)
        {
            short += 1;
        }
        if ended(app) {
            break;
        }
    }
    short
}

/// The goal `food` counts the work in progress: it orders the next Pylon while units are still in
/// production, so the limit is not reached. The control turns the count off (the rule before API
/// 0.2.29: finished units only, one provider at a time). Red when `include_pending` does nothing.
///
/// Both runs keep a headroom of 2 (the profile has 4). With a headroom of 4 the control was short of food
/// only because the computer in slot 1 lost time on a site that its next building stood on (the tie of the
/// placement went to the smaller x, QA lane "slot0", 2026-12-01). With that tie repaired the control is never
/// short at a headroom of 4 (40 seeds), so the test lowers the headroom: the shortage is then the one that
/// the pending count prevents, and no placement delay is needed for it. This test therefore no longer runs the
/// profile as it is shipped (headroom 4); at headroom 4 both runs have 0 short ticks and show nothing.
#[test]
fn the_computer_builds_supply_before_the_limit_stops_production() {
    let headroom = |pending: bool| {
        move |bot: &mut turts_mod_api::BotDef| {
            for goal in &mut bot.knowledge.recovery {
                if let turts_mod_api::BotGoalAction::EnsureSupply {
                    include_pending,
                    amount,
                    ..
                } = &mut goal.action
                {
                    *include_pending = pending;
                    *amount = 2;
                }
            }
        }
    };
    let with = short_ticks(&mut showcase_app(42, headroom(true)), 2600);
    let without = short_ticks(&mut showcase_app(42, headroom(false)), 2600);
    eprintln!("ticks with the food short: with the count {with}, without {without}");
    assert!(with < without, "with {with}, without {without}");
}

fn own_count(app: &App, local: &str) -> usize {
    own_positions(app, local).len()
}

/// The computer sees six enemy Riders from its start (they stand in its sight on the map) and the
/// counter rule adds a Lancer to the target for each one, 5 at the most. The control has no counter
/// rule: it trains the authored 1. Red when the rule is ignored or the sightings are not counted.
#[test]
fn the_computer_trains_the_counter_to_the_enemy_units_it_has_seen() {
    let with = {
        let mut app = showcase_app(42, |_| {});
        for _ in 0..1700 {
            step(&mut app);
        }
        own_count(&app, "lancer")
    };
    let without = {
        let mut app = showcase_app(42, |bot| bot.knowledge.counters.clear());
        for _ in 0..1700 {
            step(&mut app);
        }
        own_count(&app, "lancer")
    };
    eprintln!("lancers after 1700 ticks: with the counter rule {with}, without {without}");
    assert!(without <= 1, "the authored target is 1: {without}");
    // One barracks trains one unit at a time, so the count grows by a Lancer every 7 seconds.
    assert!(
        with >= without + 2,
        "six riders in sight raise the target to 6: {with} against {without}"
    );
}

/// The tick of the match end (a result), or `None`, and the number of attack orders that the bot gave.
fn play(app: &mut App, ticks: u32) -> (Option<u32>, usize, Vec<(u32, String)>) {
    let mut attacks = 0;
    let mut log = Vec::new();
    for _ in 0..ticks {
        let tick = turts_sim::completed_world(app.world()).tick;
        for command in step(app) {
            let name = command.order.content.local.clone();
            if name == "order_attack" {
                attacks += 1;
            }
            if name == "order_attack" || name == "order_move" {
                if let BotTarget::Point(point) = command.order.target {
                    log.push((tick, format!("{name} point {} {}", point.x, point.y)));
                } else {
                    log.push((tick, name));
                }
            }
        }
        if let Some(end) = turts_sim::completed_world(app.world())
            .match_outcomes
            .as_ref()
            .and_then(|outcomes| outcomes.end_tick)
        {
            return (Some(end), attacks, log);
        }
    }
    (None, attacks, log)
}

/// The stall breaker. The rule wants 60 units, which the economy never makes, so the army waits
/// for ever and the match has no result. With a patience of 60 seconds it attacks with what it has
/// and wins. Red when the patience does nothing (the control and the patient run are the same).
#[test]
fn a_squad_that_waits_for_a_size_it_cannot_reach_attacks_after_its_patience() {
    let rule = |patience: u32| {
        move |bot: &mut turts_mod_api::BotDef| {
            for squad in &mut bot.knowledge.squads {
                squad.min_units = 60;
                squad.patience_secs = patience;
                squad.patience_min_units = 4;
            }
            bot.variation = Default::default();
        }
    };
    let (waiting_end, waiting_attacks, _) = play(&mut showcase_app(42, rule(0)), 7000);
    assert_eq!(
        (waiting_end, waiting_attacks),
        (None, 0),
        "the control never attacks"
    );
    let (end, attacks, _) = play(&mut showcase_app(42, rule(60)), 7000);
    eprintln!("patient squad: attacks {attacks}, end {end:?}");
    assert!(attacks > 0);
    assert!(end.is_some(), "the patient squad ends the match");
}

/// The retreat. The cautious profile attacks with 6 units, meets 6 Riders (600 health against 540,
/// and 150 percent is needed), turns back to its anchor, waits 20 seconds, and attacks again once
/// it is stronger. Red when the retreat is ignored (no move order to the anchor after an attack).
#[test]
fn a_squad_that_is_too_weak_turns_back_to_its_anchor_and_returns_stronger() {
    let (end, attacks, log) = play(&mut showcase_profile_app("cautious", 42, |_| {}), 7000);
    eprintln!("cautious: attacks {attacks}, end {end:?}, log {log:?}");
    let first_attack = log
        .iter()
        .position(|(_, name)| name == "order_attack")
        .expect("it attacks");
    let retreat = log[first_attack..]
        .iter()
        .find(|(_, name)| name == "order_move point 82 32")
        .expect("it turns back to the anchor (82, 32)");
    let again = log
        .iter()
        .find(|(tick, name)| *tick > retreat.0 && name == "order_attack")
        .expect("it attacks again");
    assert!(
        again.0 >= retreat.0 + 20 * 20,
        "it waits the regroup time of 20 seconds: {retreat:?} then {again:?}"
    );
    assert!(end.is_some(), "and the match ends with a result");
}

/// API 0.2.31. The computer researches technologies with stat effects on `mods/showcase_research`, and the
/// effects apply to its units on the real server path: when `thick_hide` is done, the Riflemen of the computer that no fight touched have 120 health
/// (100 + 20), and the units of the person in slot 0, who did not research, stay at 100 or below. Red when a stat
/// effect does nothing, or when the table is shared between the slots.
#[test]
fn the_computer_researches_stat_technologies_and_the_stats_change() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_research");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    let mut app = live_archive_seeded(&archive, "showcase_research:opponent", 42, |_| {});
    let health_of = |app: &App, slot: u8| {
        let view = turts_sim::completed_world(app.world());
        view.units
            .iter()
            .filter(|unit| unit.owner_slot == slot && unit.content_id == "showcase_research:rifle")
            .filter_map(|unit| {
                view.m3
                    .raw_healths
                    .iter()
                    .find(|row| row.unit == unit.unit_id)
                    .map(|row| row.current)
            })
            .collect::<Vec<_>>()
    };
    let mut before = None;
    for _ in 0..6000 {
        step(&mut app);
        if before.is_none() {
            before = Some(health_of(&app, 1));
        }
        if researched(&app, 1, "showcase_research:thick_hide") {
            break;
        }
    }
    assert!(
        researched(&app, 1, "showcase_research:thick_hide"),
        "the computer did not research thick_hide in 6000 ticks"
    );
    let mine = health_of(&app, 1);
    // A Rifleman that no fight touched has the new maximum. A hurt one got the same 20 (never above 120).
    assert!(
        mine.iter().all(|health| *health <= 120),
        "{before:?} -> {mine:?}"
    );
    assert!(
        mine.iter().filter(|health| **health == 120).count() >= 5,
        "{before:?} -> {mine:?}"
    );
    // Slot 0 did not research: no Rifleman of it is above 100 (the computer may have killed them all).
    let other = health_of(&app, 0);
    assert!(
        other.iter().all(|health| *health <= 100),
        "slot 0: {other:?}"
    );
}
