//! Privileged replay facts. Never include these records in WorldView or public snapshots.
use super::{TerrainState, work::TerrainWorkRuntime};
use bevy_ecs::world::World;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use turts_mod_api::{ContentId, TerrainCell};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainIntervalAudit {
    pub bottom: i32,
    pub top: i32,
    pub material: ContentId,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainColumnAudit {
    pub cell: TerrainCell,
    pub initial_surface: i32,
    pub natural_top: i32,
    pub surface: i32,
    pub revision: u64,
    pub natural: Vec<TerrainIntervalAudit>,
    /// Every placed row has the one supported NoYield provenance.
    pub placed: Vec<TerrainIntervalAudit>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainWorkAudit {
    pub owner: crate::SlotId,
    pub unit: u32,
    pub order: crate::Order,
    pub cell: Option<TerrainCell>,
    pub done: u64,
    pub carry: u64,
    pub banked: bool,
    pub required: Option<u64>,
    pub wait: super::TerrainWorkWait,
    pub source_revision: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainClaimAudit {
    pub cell: TerrainCell,
    pub unit: u32,
}
/// The columns of the terrain as the audit sees them. A state shares them with the states that have the
/// same terrain: one `Arc` for the table and one `Arc` for each column, so a clone of a state costs a
/// count and a step of work copies one column, not the map. The text of a log is a plain list of
/// columns (a log from before this type reads as before).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerrainColumns(Arc<Vec<Arc<TerrainColumnAudit>>>);

impl TerrainColumns {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The same table (not only equal values): a walk of the columns is not needed.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// One column for a write: a copy of the table of pointers and of this one column.
    pub fn column_mut(&mut self, index: usize) -> &mut TerrainColumnAudit {
        Arc::make_mut(&mut Arc::make_mut(&mut self.0)[index])
    }

    /// Put `column` at `index`. `false` when there is no such place.
    pub fn set(&mut self, index: usize, column: TerrainColumnAudit) -> bool {
        if index >= self.0.len() {
            return false;
        }
        Arc::make_mut(&mut self.0)[index] = Arc::new(column);
        true
    }
}

impl std::ops::Deref for TerrainColumns {
    type Target = [Arc<TerrainColumnAudit>];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<Vec<TerrainColumnAudit>> for TerrainColumns {
    fn from(columns: Vec<TerrainColumnAudit>) -> Self {
        Self(Arc::new(columns.into_iter().map(Arc::new).collect()))
    }
}

impl Serialize for TerrainColumns {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|column| &**column))
    }
}

impl<'de> Deserialize<'de> for TerrainColumns {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<TerrainColumnAudit>::deserialize(deserializer).map(Self::from)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainAudit {
    pub columns: u32,
    pub rows: u32,
    pub length_scale: u32,
    pub cell_width: u32,
    pub elevation_step: u32,
    pub floor: i32,
    pub ceiling: i32,
    /// Empty in a record of a log that leaves the columns out (see `column_changes`); a reader puts them back.
    #[serde(default, skip_serializing_if = "TerrainColumns::is_empty")]
    pub columns_state: TerrainColumns,
    /// Only in the text of a log. A record whose columns are not the columns of the state before it (in
    /// the order of the log) leaves `columns_state` out and lists here the columns that differ. A reader
    /// puts the columns back and this list is empty in every state that the audit reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub column_changes: Vec<TerrainColumnAudit>,
    pub work: Vec<TerrainWorkAudit>,
    pub claims: Vec<TerrainClaimAudit>,
    pub paused: Vec<super::pause::TerrainPauseAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cargo_carries: Vec<(u32, u64)>,
}
/// Explicit privileged inspection. Seed provenance belongs to the private host replay header.
pub fn privileged_audit(world: &World) -> Option<TerrainAudit> {
    privileged_audit_with(world, None)
}

/// The columns of the audit of the terrain of this world, built now (not from a cache).
pub(crate) fn columns_now(terrain: &TerrainState) -> TerrainColumns {
    let rows: Vec<TerrainColumnAudit> = terrain
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let index = index as u64;
            let cell = TerrainCell {
                x: (index % u64::from(terrain.grid.columns)) as u32,
                y: (index / u64::from(terrain.grid.columns)) as u32,
            };
            TerrainColumnAudit {
                cell,
                initial_surface: column.initial_surface(),
                natural_top: column.natural_top(),
                surface: column.surface(),
                revision: column.revision(),
                natural: column
                    .natural_intervals()
                    .iter()
                    .filter_map(|row| {
                        Some(TerrainIntervalAudit {
                            bottom: row.bottom,
                            top: row.top,
                            material: terrain.material(row.material)?.clone(),
                        })
                    })
                    .collect(),
                placed: column
                    .placed_runs()
                    .iter()
                    .filter_map(|row| {
                        Some(TerrainIntervalAudit {
                            bottom: row.bottom,
                            top: row.top,
                            material: terrain.material(row.material)?.clone(),
                        })
                    })
                    .collect(),
            }
        })
        .collect();
    TerrainColumns::from(rows)
}

/// Whether `columns` are the columns of `terrain`, field by field, with no allocation. The cache of the
/// audit asks it once in each tick (about a tenth of a millisecond for a map of 4,096 columns), so a
/// write that skipped the edit counter of the terrain shows in the next record of the tick.
pub(crate) fn columns_match(terrain: &TerrainState, columns: &TerrainColumns) -> bool {
    let width = u64::from(terrain.grid.columns);
    terrain.columns.len() == columns.len()
        && terrain
            .columns
            .iter()
            .zip(columns.iter())
            .enumerate()
            .all(|(index, (column, audit))| {
                let index = index as u64;
                let same_run = |live: (i32, i32, u32), row: &TerrainIntervalAudit| {
                    live.0 == row.bottom
                        && live.1 == row.top
                        && terrain.material(live.2) == Some(&row.material)
                };
                u64::from(audit.cell.x) == index % width
                    && u64::from(audit.cell.y) == index / width
                    && audit.initial_surface == column.initial_surface()
                    && audit.natural_top == column.natural_top()
                    && audit.surface == column.surface()
                    && audit.revision == column.revision()
                    && column.natural_intervals().len() == audit.natural.len()
                    && column
                        .natural_intervals()
                        .iter()
                        .zip(&audit.natural)
                        .all(|(live, row)| same_run((live.bottom, live.top, live.material), row))
                    && column.placed_runs().len() == audit.placed.len()
                    && column
                        .placed_runs()
                        .iter()
                        .zip(&audit.placed)
                        .all(|(live, row)| same_run((live.bottom, live.top, live.material), row))
            })
}

/// `privileged_audit` with the columns that the caller already holds for this terrain (`None`: build them).
pub(crate) fn privileged_audit_with(
    world: &World,
    cached: Option<TerrainColumns>,
) -> Option<TerrainAudit> {
    let terrain = world.get_resource::<TerrainState>()?;
    let columns_state = cached.unwrap_or_else(|| columns_now(terrain));
    let runtime = world.get_resource::<TerrainWorkRuntime>();
    let work = runtime
        .into_iter()
        .flat_map(|runtime| runtime.units.iter())
        .map(|(&unit, state)| TerrainWorkAudit {
            owner: state.owner,
            unit,
            order: state.order.clone(),
            cell: state.cell,
            done: state.done,
            carry: state.carry,
            banked: state.banked,
            required: state.required,
            wait: state.wait.clone(),
            source_revision: state.source_revision,
        })
        .collect();
    let claims = runtime
        .into_iter()
        .flat_map(|runtime| runtime.claims.iter())
        .map(|(cell, &unit)| TerrainClaimAudit {
            cell: super::step::api_cell(*cell),
            unit,
        })
        .collect();
    Some(TerrainAudit {
        columns: terrain.grid.columns,
        rows: terrain.grid.rows,
        length_scale: terrain.grid.length_scale,
        cell_width: terrain.grid.cell_width,
        elevation_step: terrain.grid.elevation_step,
        floor: terrain.grid.floor,
        ceiling: terrain.grid.ceiling,
        columns_state,
        column_changes: Vec::new(),
        work,
        claims,
        paused: super::pause::audit(world),
        cargo_carries: super::cargo::audit_carries(world),
    })
}
