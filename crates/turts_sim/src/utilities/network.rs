//! Connected networks and their exact totals (spec 11, "Operating model").
//!
//! Components are rebuilt only for the (slot, utility) pairs whose topology changed. The
//! totals are summed every tick, for every network, from the live completed port units.

use super::state::{End, NetworkRow, SlotTopology, UtilityState};
use std::collections::{BTreeMap, BTreeSet};
use turts_mod_api::ContentId;

/// One connected set of junctions and port units of one slot and utility type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Component {
    pub(crate) nodes: Vec<u32>,
    pub(crate) units: Vec<u32>,
}

/// A live completed port unit of one utility type and its amounts of the Network resource.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PortUnit {
    pub(crate) slot: u8,
    pub(crate) utility: ContentId,
    pub(crate) provided: u64,
    pub(crate) consumed: u64,
    /// G8: the world position of the port point (unit position plus the authored offset).
    pub(crate) at: (f32, f32),
}

/// Unit id to (provided, consumed) of the Network resource.
type Amounts = BTreeMap<u32, (u64, u64)>;

/// Live completed port units by unit id.
pub(crate) type LivePorts = BTreeMap<u32, Vec<PortUnit>>;

pub(crate) fn is_live(live: &LivePorts, unit: u32, slot: u8, utility: &ContentId) -> bool {
    live.get(&unit).is_some_and(|ports| {
        ports
            .iter()
            .any(|p| p.slot == slot && p.utility == *utility)
    })
}

struct Union {
    parent: Vec<usize>,
}

impl Union {
    fn find(&mut self, mut index: usize) -> usize {
        while self.parent[index] != index {
            self.parent[index] = self.parent[self.parent[index]];
            index = self.parent[index];
        }
        index
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            // The smaller index is the root, so the result does not depend on edge order.
            self.parent[a.max(b)] = a.min(b);
        }
    }
}

/// Union-find over the conducting segments of one utility type.
pub(crate) fn rebuild(topology: &SlotTopology, utility: &ContentId) -> Vec<Component> {
    let mut vertices: BTreeMap<End, usize> = BTreeMap::new();
    let mut edges = Vec::new();
    for segment in topology.segments.values() {
        if segment.utility != *utility || !segment.state.conducts() {
            continue;
        }
        edges.push((segment.a, segment.b));
        for end in [segment.a, segment.b] {
            let next = vertices.len();
            vertices.entry(end).or_insert(next);
        }
    }
    let mut union = Union {
        parent: (0..vertices.len()).collect(),
    };
    for (a, b) in &edges {
        union.join(vertices[a], vertices[b]);
    }
    let mut groups: BTreeMap<usize, Component> = BTreeMap::new();
    for (end, index) in &vertices {
        let root = union.find(*index);
        let group = groups.entry(root).or_default();
        match end {
            End::Node(id) => group.nodes.push(*id),
            End::Port(unit) => group.units.push(*unit),
        }
    }
    let mut components: Vec<Component> = groups.into_values().collect();
    // `vertices` iterates ascending by (variant, id), so each list is ascending already.
    components.sort_by_key(|component| {
        (
            component.units.first().copied().unwrap_or(u32::MAX),
            component.nodes.first().copied().unwrap_or(u32::MAX),
        )
    });
    components
}

fn saturate(value: u128) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// Rebuild the dirty components, then write `next` from the live completed port units.
/// `resource_of` names the Network resource that a utility type carries.
pub(crate) fn run_networks(
    state: &mut UtilityState,
    live: &LivePorts,
    resource_of: &dyn Fn(&ContentId) -> Option<ContentId>,
    join_of: &dyn Fn(&ContentId) -> Option<f32>,
) {
    for (slot, utility) in std::mem::take(&mut state.dirty) {
        let components = state
            .topology(slot)
            .map(|topology| rebuild(topology, &utility))
            .unwrap_or_default();
        let by_utility = state.components.entry(slot).or_default();
        if components.is_empty() {
            by_utility.remove(&utility);
        } else {
            by_utility.insert(utility, components);
        }
    }
    // The live units of each (slot, utility), with their amounts.
    let mut by_pair: BTreeMap<(u8, &ContentId), Amounts> = BTreeMap::new();
    for (unit, ports) in live {
        for port in ports {
            by_pair
                .entry((port.slot, &port.utility))
                .or_default()
                .insert(*unit, (port.provided, port.consumed));
        }
    }
    let mut next: BTreeMap<u8, Vec<NetworkRow>> = BTreeMap::new();
    let row = |utility: &ContentId,
               units: Vec<u32>,
               nodes: Vec<u32>,
               amounts: &BTreeMap<u32, (u64, u64)>| {
        let resource = resource_of(utility)?;
        let (mut provided, mut consumed) = (0_u128, 0_u128);
        for unit in &units {
            let (p, c) = amounts.get(unit).copied().unwrap_or((0, 0));
            // u128 cannot overflow from u64 amounts; the saturation is a guard, not a policy.
            provided = provided.saturating_add(u128::from(p));
            consumed = consumed.saturating_add(u128::from(c));
        }
        Some(NetworkRow {
            utility: utility.clone(),
            resource,
            units,
            nodes,
            provided: saturate(provided),
            consumed: saturate(consumed),
            short: turts_rules::utilities::network_short(provided, consumed),
        })
    };
    let empty = BTreeMap::new();
    let mut assigned: BTreeSet<(u8, &ContentId, u32)> = BTreeSet::new();
    for (slot, by_utility) in &state.components {
        for (utility, components) in by_utility {
            let amounts = by_pair.get(&(*slot, utility)).unwrap_or(&empty);
            for component in components {
                // A port end whose unit is not live was converted before this step.
                let units: Vec<u32> = component
                    .units
                    .iter()
                    .copied()
                    .filter(|unit| amounts.contains_key(unit))
                    .collect();
                for unit in &units {
                    assigned.insert((*slot, utility, *unit));
                }
                if let Some(row) = row(utility, units, component.nodes.clone(), amounts) {
                    next.entry(*slot).or_default().push(row);
                }
            }
        }
    }
    // Every live port unit with no conducting segment is a network of its own.
    for ((slot, utility), amounts) in &by_pair {
        for unit in amounts.keys() {
            if assigned.contains(&(*slot, *utility, *unit)) {
                continue;
            }
            if let Some(row) = row(utility, vec![*unit], Vec::new(), amounts) {
                next.entry(*slot).or_default().push(row);
            }
        }
    }
    join_in_range(&mut next, live, join_of);
    for rows in next.values_mut() {
        rows.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    }
    state.next = next;
}

/// G8 (API 0.2.25): the rows of one slot and utility type whose port points are at most the join
/// radius apart are one network, with no route. Transitive: a chain of ports each within the radius
/// of the next is one network. A sweep over the port points sorted by x finds the pairs; the union
/// keeps the smallest row index as the root, so the result does not depend on the unit ids or the
/// order of the rows. A utility type with no `auto_join` is not touched.
fn join_in_range(
    next: &mut BTreeMap<u8, Vec<NetworkRow>>,
    live: &LivePorts,
    join_of: &dyn Fn(&ContentId) -> Option<f32>,
) {
    for (slot, rows) in next.iter_mut() {
        let utilities: BTreeSet<ContentId> = rows
            .iter()
            .filter(|row| join_of(&row.utility).is_some())
            .map(|row| row.utility.clone())
            .collect();
        for utility in utilities {
            let radius = join_of(&utility).unwrap_or(0.0);
            let members: Vec<usize> = rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.utility == utility)
                .map(|(index, _)| index)
                .collect();
            if members.len() < 2 {
                continue;
            }
            // (local row, x, y) of every live port point of these rows.
            let mut points: Vec<(usize, f32, f32)> = Vec::new();
            for (local, index) in members.iter().enumerate() {
                for unit in &rows[*index].units {
                    if let Some(port) = live.get(unit).and_then(|ports| {
                        ports
                            .iter()
                            .find(|port| port.slot == *slot && port.utility == utility)
                    }) {
                        points.push((local, port.at.0, port.at.1));
                    }
                }
            }
            points.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
            let mut union = Union {
                parent: (0..members.len()).collect(),
            };
            for first in 0..points.len() {
                for second in first + 1..points.len() {
                    let (dx, dy) = (
                        points[second].1 - points[first].1,
                        points[second].2 - points[first].2,
                    );
                    if dx > radius {
                        break;
                    }
                    if dx * dx + dy * dy <= radius * radius {
                        union.join(points[first].0, points[second].0);
                    }
                }
            }
            let mut merged: BTreeMap<usize, NetworkRow> = BTreeMap::new();
            let mut drop: BTreeSet<usize> = BTreeSet::new();
            for (local, index) in members.iter().enumerate() {
                let root = union.find(local);
                if root == local {
                    continue;
                }
                // The root row absorbs this row.
                let absorbed = rows[*index].clone();
                let entry = merged
                    .entry(root)
                    .or_insert_with(|| rows[members[root]].clone());
                entry.units.extend(absorbed.units);
                entry.nodes.extend(absorbed.nodes);
                let (provided, consumed) = (
                    u128::from(entry.provided) + u128::from(absorbed.provided),
                    u128::from(entry.consumed) + u128::from(absorbed.consumed),
                );
                entry.provided = saturate(provided);
                entry.consumed = saturate(consumed);
                entry.short = turts_rules::utilities::network_short(provided, consumed);
                drop.insert(*index);
            }
            for (root, mut row) in merged {
                row.units.sort_unstable();
                row.units.dedup();
                row.nodes.sort_unstable();
                row.nodes.dedup();
                rows[members[root]] = row;
            }
            let mut index = 0;
            rows.retain(|_| {
                let keep = !drop.contains(&index);
                index += 1;
                keep
            });
        }
    }
}

/// The per-unit short flags of a row set, for `network_short` lookups.
pub(crate) fn unit_flags(
    networks: &BTreeMap<u8, Vec<NetworkRow>>,
) -> BTreeMap<u32, Vec<(ContentId, bool)>> {
    let mut flags: BTreeMap<u32, Vec<(ContentId, bool)>> = BTreeMap::new();
    for rows in networks.values() {
        for row in rows {
            for unit in &row.units {
                flags
                    .entry(*unit)
                    .or_default()
                    .push((row.resource.clone(), row.short));
            }
        }
    }
    flags
}
