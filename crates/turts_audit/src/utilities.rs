//! Independent derivation of the utility networks (spec M6 "Operating model"; API 0.2.25 `auto_join`).
//!
//! The utility pass of tick T runs after the movement and the outcome, and its rows become the
//! effective rows at the start of tick T + 1 (`begin_tick`). The audit derives those rows again from
//! the audited state at the end of tick T: the live completed port units with their amounts of the
//! carried resource, the conducting segments of each slot, and the join radius. It does not call the
//! simulation.
//!
//! A port unit never moves, so the state at the end of the tick holds the position that the pass of the
//! engine used. The packer refuses a port unit type that has `movement` (`turts_mod_runtime/src/utilities.rs`,
//! "a port needs a unit type that cannot move"), and the audit bounds the move of a unit type with no speed
//! to zero (`validate_movement_transition`). The tests `a_port_unit_type_that_can_move_is_refused_by_the_packer`
//! and `a_port_unit_that_moves_in_the_log_is_refused` (`turts_server/tests/engine_audit.rs`) keep both facts.
//! (Before 2026-11-29 this header said that a mobile port could be seen at its old place. No such port exists.)

use crate::ContentText;
use std::collections::{BTreeMap, BTreeSet};

use turts_mod_api::ContentId;
use turts_sim::{
    AuditState,
    utilities::{End, NetworkRow, SegmentState, SharedSnapshot, UtilitySnapshot},
};

struct Port {
    unit: u32,
    slot: u8,
    utility: ContentId,
    provided: u64,
    consumed: u64,
    at: (f32, f32),
}

/// Replace the effective rows of `state` by the rows that the pass of the tick before would write.
/// `state.economy.tick` is the new tick. Nothing changes when the catalog has no utility type.
pub(crate) fn advance(state: &mut AuditState) {
    // No pass ran before the first tick: the rows of tick 1 are the empty rows of the start.
    if state.economy.tick <= 1 {
        return;
    }
    let Some(catalog) = &state.catalog else {
        return;
    };
    if catalog.utilities.is_empty() {
        return;
    }
    let Some(shared) = &state.economy.utilities else {
        return;
    };
    let mut ports = Vec::new();
    for unit in &state.raw_units {
        if state.economy.construction.sites.contains_key(&unit.unit_id)
            || state
                .raw_healths
                .iter()
                .any(|health| health.unit == unit.unit_id && health.current == 0)
        {
            continue;
        }
        let Some(content) = state
            .unit_types
            .iter()
            .find(|kind| kind.type_id == unit.unit_type)
            .map(|kind| kind.content_id.as_str())
        else {
            continue;
        };
        for utility in &catalog.utilities {
            let Some((_, dx, dy)) = utility
                .ports
                .iter()
                .find(|(kind, _, _)| kind.is_text(content))
            else {
                continue;
            };
            let amount = |rows: &[turts_mod_api::SupplyAmount]| {
                rows.iter()
                    .filter(|row| row.resource == utility.carries.to_string())
                    .map(|row| row.amount)
                    .fold(0_u64, u64::saturating_add)
            };
            let (provided, consumed) = catalog
                .units
                .iter()
                .find(|definition| definition.id.is_text(content))
                .map_or((0, 0), |definition| {
                    (amount(&definition.provides), amount(&definition.consumes))
                });
            ports.push(Port {
                unit: unit.unit_id,
                slot: unit.owner_slot,
                utility: utility.id.clone(),
                provided,
                consumed,
                at: (unit.pos.x + dx, unit.pos.y + dy),
            });
        }
    }
    let mut next: BTreeMap<u8, Vec<NetworkRow>> = BTreeMap::new();
    let pairs: BTreeSet<(u8, ContentId)> = ports
        .iter()
        .map(|port| (port.slot, port.utility.clone()))
        .collect();
    for (slot, utility) in pairs {
        let definition = catalog
            .utilities
            .iter()
            .find(|row| row.id == utility)
            .expect("a port names a catalog utility");
        let live: Vec<&Port> = ports
            .iter()
            .filter(|port| port.slot == slot && port.utility == utility)
            .collect();
        // Vertices: live port units and junctions. Edges: the conducting segments of the slot.
        let mut parent: BTreeMap<End, End> = BTreeMap::new();
        fn find(parent: &mut BTreeMap<End, End>, end: End) -> End {
            let mut root = end;
            while let Some(up) = parent.get(&root).copied() {
                if up == root {
                    break;
                }
                root = up;
            }
            root
        }
        for port in &live {
            parent.insert(End::Port(port.unit), End::Port(port.unit));
        }
        let topology = shared.0.slots.get(&slot);
        if let Some(topology) = topology {
            for segment in topology.segments.values() {
                if segment.utility != utility || segment.state == SegmentState::Disconnected {
                    continue;
                }
                for end in [segment.a, segment.b] {
                    parent.entry(end).or_insert(end);
                }
                let (a, b) = (find(&mut parent, segment.a), find(&mut parent, segment.b));
                if a != b {
                    parent.insert(a.max(b), a.min(b));
                }
            }
        }
        // The automatic join: port points within the radius of each other, by plain pair tests.
        if let Some(radius) = definition.auto_join {
            for (index, first) in live.iter().enumerate() {
                for second in &live[index + 1..] {
                    let (dx, dy) = (first.at.0 - second.at.0, first.at.1 - second.at.1);
                    if dx * dx + dy * dy <= radius * radius {
                        let (a, b) = (
                            find(&mut parent, End::Port(first.unit)),
                            find(&mut parent, End::Port(second.unit)),
                        );
                        if a != b {
                            parent.insert(a.max(b), a.min(b));
                        }
                    }
                }
            }
        }
        let mut groups: BTreeMap<End, (Vec<u32>, Vec<u32>)> = BTreeMap::new();
        let ends: Vec<End> = parent.keys().copied().collect();
        for end in ends {
            let root = find(&mut parent, end);
            let group = groups.entry(root).or_default();
            match end {
                End::Port(unit) => group.0.push(unit),
                End::Node(id) => group.1.push(id),
            }
        }
        for (_, (mut units, mut nodes)) in groups {
            units.sort_unstable();
            nodes.sort_unstable();
            let (mut provided, mut consumed) = (0_u128, 0_u128);
            for unit in &units {
                if let Some(port) = live.iter().find(|port| port.unit == *unit) {
                    provided += u128::from(port.provided);
                    consumed += u128::from(port.consumed);
                }
            }
            let cap = |value: u128| u64::try_from(value).unwrap_or(u64::MAX);
            next.entry(slot).or_default().push(NetworkRow {
                utility: utility.clone(),
                resource: definition.carries.clone(),
                units,
                nodes,
                provided: cap(provided),
                consumed: cap(consumed),
                short: consumed > provided,
            });
        }
    }
    for rows in next.values_mut() {
        rows.sort_by(|a, b| {
            let key = |row: &NetworkRow| {
                (
                    row.utility.clone(),
                    row.units.first().copied().unwrap_or(u32::MAX),
                    row.nodes.first().copied().unwrap_or(u32::MAX),
                )
            };
            key(a).cmp(&key(b))
        });
    }
    let mut snapshot: UtilitySnapshot = (*shared.0).clone();
    if snapshot.networks != next {
        let slots: BTreeSet<u8> = snapshot
            .networks
            .keys()
            .chain(next.keys())
            .copied()
            .collect();
        for slot in slots {
            if snapshot.networks.get(&slot) != next.get(&slot) {
                snapshot.changed.insert(slot, state.economy.tick);
            }
        }
        let mut flags: BTreeMap<u32, Vec<(ContentId, bool)>> = BTreeMap::new();
        for rows in next.values() {
            for row in rows {
                for unit in &row.units {
                    flags
                        .entry(*unit)
                        .or_default()
                        .push((row.resource.clone(), row.short));
                }
            }
        }
        snapshot.networks = next;
        snapshot.unit_short = flags;
    }
    state.economy.utilities = Some(SharedSnapshot(std::sync::Arc::new(snapshot)));
}
