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
use turts_sim::connections::{ConnectionRow, MatchConnections};
use turts_sim::outcome::{MatchOutcomes, OutcomeReason, forfeit};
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

/// The grace time in seconds. The host operator wins: the `disconnect_grace_secs` of `server.ron`
/// is used when it is written. When it is not, the clause `DisconnectedFor(secs: N)` of the package
/// match file (the world resource `DisconnectedForSecs`) is used. When neither is written, the
/// default is `DEFAULT_DISCONNECT_GRACE_SECS`. Industry: a host that runs a game sets its own rules
/// of conduct (a dedicated server of StarCraft II or Age of Empires takes the rule of the host, and
/// the map gives only a default), so the operator can lower a time that a mod wrote too long.
pub fn effective_grace_secs(host: Option<u32>, package: Option<u32>) -> u32 {
    host.or(package)
        .unwrap_or(crate::config::DEFAULT_DISCONNECT_GRACE_SECS)
}

/// `host_secs` is the `disconnect_grace_secs` of `server.ron`, `None` when it does not write the
/// field (see `effective_grace_secs`).
pub fn install(app: &mut App, host_secs: Option<u32>, tick_hz: u16) {
    let package = app
        .world()
        .get_resource::<turts_sim::outcome::DisconnectedForSecs>()
        .map(|package| package.0);
    let secs = effective_grace_secs(host_secs, package);
    app.init_resource::<MatchConnections>();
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
    let decided: Vec<u8> = world
        .get_resource::<MatchOutcomes>()
        .map(|outcomes| {
            outcomes
                .slots
                .iter()
                .enumerate()
                .filter(|(_, result)| result.is_some())
                .map(|(slot, _)| slot as u8)
                .collect()
        })
        .unwrap_or_default();
    let mut grace = world.resource_mut::<DisconnectGrace>();
    // One human alone (the rest are bots, or nobody has joined yet): there is no opponent to win.
    if humans.len() < 2 {
        grace.absent_since.clear();
        world
            .resource_mut::<MatchConnections>()
            .set(Vec::new(), tick);
        return;
    }
    grace
        .absent_since
        .retain(|slot, _| !connected.contains(slot));
    let limit = grace.ticks;
    let mut expired = Vec::new();
    let mut rows = Vec::new();
    // The rows keep `since_tick` of the last change: the tick the human went away, or came back.
    let previous: Vec<ConnectionRow> = world.resource::<MatchConnections>().rows.clone();
    let mut grace = world.resource_mut::<DisconnectGrace>();
    for slot in &humans {
        if connected.contains(slot) {
            let since = previous
                .iter()
                .find(|row| row.slot == *slot && row.connected)
                .map_or(tick, |row| row.since_tick);
            rows.push(ConnectionRow {
                slot: *slot,
                connected: true,
                since_tick: since,
                forfeit_tick: None,
            });
            continue;
        }
        let since = *grace.absent_since.entry(*slot).or_insert(tick);
        // A slot that has a result is not forfeited again, and its row keeps its `since_tick`.
        if !decided.contains(slot) && tick.saturating_sub(since) >= limit {
            expired.push(*slot);
        }
        rows.push(ConnectionRow {
            slot: *slot,
            connected: false,
            since_tick: since,
            forfeit_tick: (!decided.contains(slot)).then(|| since.saturating_add(limit)),
        });
    }
    world.resource_mut::<MatchConnections>().set(rows, tick);
    for slot in expired {
        if forfeit(world, slot, OutcomeReason::Disconnected) {
            // The row of the forfeited slot has no forfeit tick any more.
            let mut connections = world.resource_mut::<MatchConnections>();
            let rows: Vec<ConnectionRow> = connections
                .rows
                .iter()
                .map(|row| ConnectionRow {
                    forfeit_tick: if row.slot == slot {
                        None
                    } else {
                        row.forfeit_tick
                    },
                    ..*row
                })
                .collect();
            connections.set(rows, tick);
            // The match record keeps the forfeit: it is a write of the host that no command holds.
            crate::matchrecord::note_forfeit(world, slot, OutcomeReason::Disconnected);
            eprintln!(
                "turts_server: slot {slot} did not come back in time: Defeated (disconnected)"
            );
        } else {
            // No forfeit was possible (no victory rule): count the grace time again.
            world
                .resource_mut::<DisconnectGrace>()
                .absent_since
                .remove(&slot);
        }
    }
}
