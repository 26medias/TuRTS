//! A surrender through the real holdfast package and the public simulation commands: the slot is
//! Defeated for the reason Surrendered, the victory rule (LastTeamStanding) decides the match as it
//! does for any defeat, and the match freezes at that tick.
use bevy_app::{App, FixedPostUpdate, FixedPreUpdate, FixedUpdate};
use std::path::Path;
use turts_mod_api::{Behaviour, ContentId, TargetKind};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::outcome::{MatchOutcomes, Outcome, OutcomeReason};
use turts_sim::{
    Command, CommandKind, OrderCommand, OrderTargetSim, QueueMode, SlotId, Tick, apply_command,
    headless_app,
};

fn game() -> App {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    assert!(
        archive
            .content()
            .unwrap()
            .orders
            .values()
            .any(|order| order.behaviour == Behaviour::Surrender),
        "holdfast has a Surrender order"
    );
    let mut app = headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    app
}

fn tick(app: &mut App) {
    app.world_mut().run_schedule(FixedPreUpdate);
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(FixedPostUpdate);
}

fn surrender(slot: u8, units: Vec<u32>) -> Command {
    let order = ContentId::parse("holdfast:order_surrender").unwrap();
    Command {
        slot: SlotId(slot),
        seq: 1,
        kind: CommandKind::Order(Box::new(OrderCommand {
            order,
            behaviour: Behaviour::Surrender,
            target_kind: TargetKind::None,
            policy: None,
            units,
            target: OrderTargetSim::None,
            queue: QueueMode::Replace,
            group: 0,
            allowed_units: Vec::new(),
            queue_depth: turts_mod_api::DEFAULT_QUEUE_DEPTH,
        })),
    }
}

/// Red when the sim refuses the order (`Surrender` has no apply rule), or when the victory rule
/// does not count a forfeited slot as out.
#[test]
fn a_surrender_ends_the_match_for_either_slot() {
    for given_up in [0u8, 1] {
        let mut app = game();
        tick(&mut app);
        let result = apply_command(app.world_mut(), &surrender(given_up, Vec::new()));
        assert!(result.outcome.is_ok(), "{result:?}");
        tick(&mut app);
        let state = app.world().resource::<MatchOutcomes>().clone();
        let own = state.slots[usize::from(given_up)].unwrap();
        assert_eq!(
            (own.outcome, own.reason),
            (Outcome::Defeat, OutcomeReason::Surrendered)
        );
        let other = state.slots[usize::from(1 - given_up)].unwrap();
        assert_eq!(
            (other.outcome, other.reason),
            (Outcome::Victory, OutcomeReason::OpponentsDefeated)
        );
        let end = state.end_tick.expect("the match ends");
        for _ in 0..5 {
            tick(&mut app);
        }
        assert_eq!(
            app.world().resource::<Tick>().0,
            end,
            "the match clock stops"
        );
    }
}

/// Red when a surrender that lists a unit is accepted.
#[test]
fn a_surrender_with_a_unit_is_refused_and_the_match_runs_on() {
    let mut app = game();
    tick(&mut app);
    let result = apply_command(app.world_mut(), &surrender(0, vec![1]));
    assert!(result.outcome.is_err(), "{result:?}");
    tick(&mut app);
    let state = app.world().resource::<MatchOutcomes>();
    assert!(state.slots.iter().all(Option::is_none) && state.end_tick.is_none());
}

/// Red when `forfeit` ignores a slot that has a result already, or a match that is over.
#[test]
fn a_slot_forfeits_once_and_never_after_the_match_ended() {
    let mut app = game();
    tick(&mut app);
    let world = app.world_mut();
    assert!(turts_sim::outcome::forfeit(
        world,
        0,
        OutcomeReason::Surrendered
    ));
    assert!(
        !turts_sim::outcome::forfeit(world, 0, OutcomeReason::Disconnected),
        "twice"
    );
    assert!(
        !turts_sim::outcome::forfeit(world, 200, OutcomeReason::Surrendered),
        "not a slot"
    );
    tick(&mut app);
    assert!(
        !turts_sim::outcome::forfeit(app.world_mut(), 1, OutcomeReason::Disconnected),
        "after the end"
    );
    let state = app.world().resource::<MatchOutcomes>();
    assert_eq!(state.slots[0].unwrap().reason, OutcomeReason::Surrendered);
    assert_eq!(state.slots[1].unwrap().outcome, Outcome::Victory);
}
