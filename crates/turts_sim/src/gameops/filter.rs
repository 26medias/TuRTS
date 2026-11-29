//! Areas and unit filters of the game operations.

use bevy_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use turts_mod_api::ContentId;

use super::{GameOpRefusal, MAX_FILTER_ROWS};
use crate::world::{Owner, Position, UnitId, UnitType};

/// A shape on the ground, in world units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum AreaShape {
    Circle {
        x: f32,
        y: f32,
        radius: f32,
    },
    Rect {
        min_x: f32,
        min_y: f32,
        max_x: f32,
        max_y: f32,
    },
}

impl AreaShape {
    /// A shape with finite numbers and a positive size.
    pub fn is_valid(&self) -> bool {
        match *self {
            Self::Circle { x, y, radius } => {
                x.is_finite() && y.is_finite() && radius.is_finite() && radius > 0.0
            }
            Self::Rect {
                min_x,
                min_y,
                max_x,
                max_y,
            } => {
                [min_x, min_y, max_x, max_y].iter().all(|v| v.is_finite())
                    && max_x > min_x
                    && max_y > min_y
            }
        }
    }

    /// The edge belongs to the shape.
    pub fn contains(&self, point: bevy_math::Vec2) -> bool {
        match *self {
            Self::Circle { x, y, radius } => {
                let dx = f64::from(point.x) - f64::from(x);
                let dy = f64::from(point.y) - f64::from(y);
                dx * dx + dy * dy <= f64::from(radius) * f64::from(radius)
            }
            Self::Rect {
                min_x,
                min_y,
                max_x,
                max_y,
            } => point.x >= min_x && point.x <= max_x && point.y >= min_y && point.y <= max_y,
        }
    }
}

/// Which units a filter form touches. A field that is `None` matches every unit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UnitFilter {
    pub owner: Option<u8>,
    pub unit_type: Option<ContentId>,
    pub area: Option<AreaShape>,
}

/// The ids and owners of the units that match the filter, in ascending id order. A filter that
/// matches more than `MAX_FILTER_ROWS` units is refused: the operation then changes nothing.
pub(crate) fn matching_units(
    world: &mut World,
    filter: &UnitFilter,
) -> Result<Vec<(u32, u8)>, GameOpRefusal> {
    if filter.area.is_some_and(|area| !area.is_valid()) {
        return Err(GameOpRefusal::BadShape);
    }
    let type_id = match &filter.unit_type {
        Some(content) => Some(
            world
                .resource::<crate::registry::UnitTypes>()
                .find(&content.to_string())
                .ok_or(GameOpRefusal::UnknownType)?,
        ),
        None => None,
    };
    let mut query = world.query::<(&UnitId, &UnitType, &Owner, &Position)>();
    let mut ids: Vec<(u32, u8)> = query
        .iter(world)
        .filter(|(_, kind, owner, position)| {
            filter.owner.is_none_or(|slot| owner.0.0 == slot)
                && type_id.is_none_or(|wanted| kind.0 == wanted)
                && filter.area.is_none_or(|area| area.contains(position.0))
        })
        .map(|(id, _, owner, _)| (id.0, owner.0.0))
        .collect();
    if ids.len() > MAX_FILTER_ROWS {
        return Err(GameOpRefusal::TooManyUnits);
    }
    ids.sort_unstable_by_key(|row| row.0);
    Ok(ids)
}
