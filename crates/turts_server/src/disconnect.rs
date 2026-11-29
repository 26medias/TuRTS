//! Host policy for a player who does not come back (design 6.7.8, the "disconnected" reason).
//!
//! In a match of two or more human players, a human whose slot has no live session for longer
//! than the grace time is Defeated with the reason `Disconnected`. The victory rule of the tick
//! then decides the match as it does for any defeat, so the other human gets Victory in a match
//! of two. In a match with one human (the other slots are bots) nothing happens: the host stops
//! an idle match.
//!
//! The slot stays with its owner (D25): a forfeit gives the slot a result and nothing else. A
//! reload inside the grace time takes the slot back through `Hello` and clears the wait. The
//! grace time is counted in simulation ticks, so a test can run it with no wall clock.

use std::collections::BTreeMap;

use bevy::prelude::*;
use turts_sim::outcome::{OutcomeReason, forfeit};
use turts_sim::{SimSet, Slots, Tick as SimTick};

use crate::session::{ReservedParticipantIds, Session};

/// How long a human may be away, in ticks, and since which tick each absent human is away.
#[derive(Resource, Debug)]
pub struct DisconnectGrace {
    pub ticks: u32,
    absent_since: BTreeMap<u8, u32>,
}

impl DisconnectGrace {
    pub fn new(secs: u32, tick_hz: u16) -> Self {
        Self {
            ticks: secs.saturating_mul(u32::from(tick_hz)),
            absent_since: BTreeMap::new(),
        }
    }
}

/// `secs` is the `disconnect_grace_secs` of `server.ron`. A package that writes the clause
/// `DisconnectedFor(secs: N)` in its match file (the world resource `DisconnectedForSecs`) sets
/// the grace time itself: the rule of the mod comes before the default of the host.
pub fn install(app: &mut App, secs: u32, tick_hz: u16) {
    let secs = app
        .world()
        .get_resource::<turts_sim::outcome::DisconnectedForSecs>()
        .map_or(secs, |package| package.0);
    app.insert_resource(DisconnectGrace::new(secs, tick_hz));
    app.add_systems(
        FixedPreUpdate,
        // The forfeit is the first write of the tick after Construction: before the replay input,
        // the script step and the game operations (design 14.6). The script sees the result as
        // an `outcome_changed` event in the next tick, like every event.
        watch_connections
            .after(SimSet::Construction)
            .before(crate::script_hook::ScriptStep)
            .before(SimSet::GameOps)
            .before(SimSet::Commands),
    );
}

/// One pass for each tick: note who is away, forget who is back, forfeit who stayed away too long.
pub fn watch_connections(world: &mut World) {
    let tick = world.resource::<SimTick>().0;
    let owners = world.resource::<Slots>().owners();
    let reserved = world
        .get_resource::<ReservedParticipantIds>()
        .map(|reserved| reserved.0.clone())
        .unwrap_or_default();
    let humans: Vec<u8> = owners
        .iter()
        .enumerate()
        .filter(|(_, owner)| owner.is_some_and(|id| !reserved.contains(&id)))
        .map(|(slot, _)| slot as u8)
        .collect();
    let connected: Vec<u8> = world
        .query::<&Session>()
        .iter(world)
        .map(|session| session.slot.0)
        .collect();
    let mut grace = world.resource_mut::<DisconnectGrace>();
    // One human alone (the rest are bots, or nobody has joined yet): there is no opponent to win.
    if humans.len() < 2 {
        grace.absent_since.clear();
        return;
    }
    grace
        .absent_since
        .retain(|slot, _| !connected.contains(slot));
    let limit = grace.ticks;
    let mut expired = Vec::new();
    for slot in humans.iter().filter(|slot| !connected.contains(slot)) {
        let since = *grace.absent_since.entry(*slot).or_insert(tick);
        if tick.saturating_sub(since) >= limit {
            expired.push(*slot);
        }
    }
    for slot in expired {
        if forfeit(world, slot, OutcomeReason::Disconnected) {
            // The match record keeps the forfeit: it is a write of the host that no command holds.
            crate::matchrecord::note_forfeit(world, slot, OutcomeReason::Disconnected);
            eprintln!(
                "turts_server: slot {slot} did not come back in time: Defeated (disconnected)"
            );
        }
        world
            .resource_mut::<DisconnectGrace>()
            .absent_since
            .remove(&slot);
    }
}
