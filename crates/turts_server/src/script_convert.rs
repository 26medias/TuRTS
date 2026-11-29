//! The two conversions between the plain types of `turts_script` and the simulation types of
//! `turts_sim::gameops` (design 4, 5, 7, 14.3, 14.5). The simulation knows no script language and
//! the script crate knows no simulation, so this file is the only place that knows both.

use turts_mod_api::{ContentCatalog, ContentId, ReasonKey};
use turts_net_protocol::{OrderEnvelope, OrderTarget as WireTarget, Pos, QueueMode, UnitId};
use turts_script::{
    AreaRef, AreaShape, Event, ObjectiveState, Operation, OrderTarget, Outcome, UnitFilter,
};
use turts_sim::{
    SlotId, WorldView,
    gameops::{
        self, GameOp,
        events::{DestroyCause, GameEvent},
        triggers::GameAreas,
    },
    orders::OrderCommand,
    outcome::{self, OutcomeReason},
};

use crate::orders;

/// The text that a script sees for the reason of an outcome (the `reason` field of
/// `outcome_changed`). A script reason key is passed on as it is.
pub(crate) fn reason_text(reason: OutcomeReason) -> String {
    match reason {
        OutcomeReason::KeyUnitsLost => "key_units_lost".into(),
        OutcomeReason::OpponentsDefeated => "opponents_defeated".into(),
        OutcomeReason::Surrendered => "surrendered".into(),
        OutcomeReason::Disconnected => "disconnected".into(),
        OutcomeReason::Scripted(key) => key.as_str().to_owned(),
        OutcomeReason::ScriptFault => "script_fault".into(),
    }
}

fn id(value: u32) -> i64 {
    i64::from(value)
}

fn optional(value: Option<u32>) -> i64 {
    value.map_or(-1, i64::from)
}

fn optional_slot(value: Option<u8>) -> i64 {
    value.map_or(-1, i64::from)
}

/// One simulation event as a script event. `map_refused` turns the index of an
/// `operation_refused` event (the place in the simulation batch) into the index that the script
/// counted.
pub(crate) fn event(event: &GameEvent, map_refused: impl Fn(u32, u32) -> i64) -> Event {
    match event {
        GameEvent::MatchStarted { tick } => Event::MatchStarted { tick: id(*tick) },
        GameEvent::UnitSpawned {
            unit,
            unit_type,
            owner,
        } => Event::UnitSpawned {
            unit: id(*unit),
            r#type: unit_type.clone(),
            owner: i64::from(*owner),
        },
        GameEvent::UnitDestroyed {
            unit,
            unit_type,
            owner,
            cause,
            killer_unit,
            killer_slot,
        } => Event::UnitDestroyed {
            unit: id(*unit),
            r#type: unit_type.clone(),
            owner: i64::from(*owner),
            cause: match cause {
                DestroyCause::Removed => "removed",
                DestroyCause::Killed => "killed",
                DestroyCause::CancelledConstruction => "cancelled_construction",
            }
            .into(),
            killer_unit: optional(*killer_unit),
            killer_slot: optional_slot(*killer_slot),
        },
        GameEvent::ProductionCompleted {
            producer,
            recipe,
            output_unit,
            owner,
        } => Event::ProductionCompleted {
            producer: id(*producer),
            recipe: recipe.clone(),
            output_unit: id(*output_unit),
            owner: i64::from(*owner),
        },
        GameEvent::ConstructionCompleted {
            unit,
            unit_type,
            owner,
        } => Event::ConstructionCompleted {
            unit: id(*unit),
            r#type: unit_type.clone(),
            owner: i64::from(*owner),
        },
        GameEvent::ResearchCompleted { research, owner } => Event::ResearchCompleted {
            research: research.clone(),
            owner: i64::from(*owner),
        },
        GameEvent::NodeDepleted { node, node_type } => Event::NodeDepleted {
            node: id(*node),
            r#type: node_type.clone(),
        },
        GameEvent::OutcomeChanged {
            slot,
            outcome,
            reason,
        } => Event::OutcomeChanged {
            slot: i64::from(*slot),
            outcome: match outcome {
                outcome::Outcome::Victory => Outcome::Victory,
                outcome::Outcome::Defeat => Outcome::Defeat,
                outcome::Outcome::Draw => Outcome::Draw,
            },
            reason: reason_text(*reason),
        },
        GameEvent::Timer { id } => Event::Timer { id: id.clone() },
        GameEvent::AreaEntered {
            area,
            unit,
            unit_type,
            owner,
        } => Event::AreaEntered {
            area: area.clone(),
            unit: i64::from(*unit),
            r#type: unit_type.clone(),
            owner: i64::from(*owner),
        },
        GameEvent::AreaLeft {
            area,
            unit,
            unit_type,
            owner,
        } => Event::AreaLeft {
            area: area.clone(),
            unit: i64::from(*unit),
            r#type: unit_type.clone(),
            owner: i64::from(*owner),
        },
        GameEvent::OperationRefused {
            index,
            tick,
            reason,
        } => Event::OperationRefused {
            index: map_refused(*tick, *index),
            tick: i64::from(*tick),
            reason: reason.clone(),
        },
    }
}

/// What the conversion of one script operation needs to read.
pub(crate) struct Convert<'a> {
    pub view: &'a WorldView,
    pub catalog: &'a ContentCatalog,
    pub areas: &'a GameAreas,
}

/// The shape in simulation numbers.
pub(crate) fn shape(shape: AreaShape) -> gameops::AreaShape {
    match shape {
        AreaShape::Circle { x, y, radius } => gameops::AreaShape::Circle {
            x: x as f32,
            y: y as f32,
            radius: radius as f32,
        },
        AreaShape::Rect {
            min_x,
            min_y,
            max_x,
            max_y,
        } => gameops::AreaShape::Rect {
            min_x: min_x as f32,
            min_y: min_y as f32,
            max_x: max_x as f32,
            max_y: max_y as f32,
        },
    }
}

impl Convert<'_> {
    /// An area as a shape: a registered id is looked up, a shape is converted.
    pub(crate) fn area(&self, area: &AreaRef) -> Result<gameops::AreaShape, &'static str> {
        match area {
            AreaRef::Id(name) => self.areas.shape(name).ok_or("unknown_area"),
            AreaRef::Shape(value) => Ok(shape(*value)),
        }
    }

    fn filter(&self, filter: &UnitFilter) -> Result<gameops::UnitFilter, &'static str> {
        let owner = match filter.owner {
            -1 => None,
            slot => Some(u8::try_from(slot).map_err(|_| "bad_slot")?),
        };
        let unit_type = if filter.r#type.is_empty() {
            None
        } else {
            Some(ContentId::parse(&filter.r#type).map_err(|_| "unknown_type")?)
        };
        let area = filter
            .area
            .as_ref()
            .map(|area| self.area(area))
            .transpose()?;
        Ok(gameops::UnitFilter {
            owner,
            unit_type,
            area,
        })
    }

    fn owner_of(&self, unit: u32) -> Option<u8> {
        self.view
            .units
            .binary_search_by_key(&unit, |row| row.unit_id)
            .ok()
            .map(|at| self.view.units[at].owner_slot)
    }

    /// The order of the script as a simulation order. The units can stay empty (`order_units`).
    fn order(
        &self,
        units: &[u32],
        name: &str,
        target: OrderTarget,
        slot: u8,
    ) -> Result<Box<OrderCommand>, String> {
        let command = turts_net_protocol::PlayerCommand {
            seq: 0,
            order: OrderEnvelope {
                order: name.to_owned(),
                units: units.iter().map(|unit| UnitId(*unit)).collect(),
                target: match target {
                    OrderTarget::None => WireTarget::None,
                    OrderTarget::Point([x, y]) => WireTarget::Point(Pos {
                        x: x as f32,
                        y: y as f32,
                    }),
                    OrderTarget::Unit(unit) => WireTarget::Unit(UnitId(
                        u32::try_from(unit).map_err(|_| "unknown_unit".to_owned())?,
                    )),
                },
                queue: QueueMode::Replace,
                group: 0,
            },
        };
        let mut commands =
            orders::to_sim(SlotId(slot), &command, self.catalog).map_err(|result| {
                result.envelope.map_or_else(
                    || "bad_order".to_owned(),
                    |reason| snake(&format!("{reason:?}")),
                )
            })?;
        match commands.pop().map(|command| command.kind) {
            Some(turts_sim::CommandKind::Order(order)) => Ok(order),
            _ => Err("bad_order".to_owned()),
        }
    }

    /// One script operation as simulation operations (an order for units of two owners is two
    /// operations), or the reason that the host refuses it.
    pub(crate) fn operation(&self, operation: &Operation) -> Result<Vec<GameOp>, String> {
        let slot = |value: i64| u8::try_from(value).map_err(|_| "bad_slot".to_owned());
        let unit = |value: i64| u32::try_from(value).map_err(|_| "unknown_unit".to_owned());
        let positive = |value: i64| {
            u32::try_from(value)
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| "amount_out_of_range".to_owned())
        };
        let amount =
            |value: i64| u64::try_from(value).map_err(|_| "amount_out_of_range".to_owned());
        let slots = |values: &[i64]| -> Result<Vec<u8>, String> {
            values.iter().map(|value| slot(*value)).collect()
        };
        let one = |op: GameOp| Ok(vec![op]);
        match operation {
            Operation::SpawnUnit { r#type, owner, pos } => one(GameOp::SpawnUnit {
                unit_type: ContentId::parse(r#type).map_err(|_| "unknown_type".to_owned())?,
                owner: slot(*owner)?,
                pos: [pos[0] as f32, pos[1] as f32],
            }),
            Operation::RemoveUnit { unit: id } => one(GameOp::RemoveUnit { unit: unit(*id)? }),
            Operation::Damage {
                unit: id,
                amount: a,
            } => one(GameOp::Damage {
                unit: unit(*id)?,
                amount: amount(*a)?,
            }),
            Operation::Heal {
                unit: id,
                amount: a,
            } => one(GameOp::Heal {
                unit: unit(*id)?,
                amount: amount(*a)?,
            }),
            Operation::AddBalance {
                slot: owner,
                resource,
                amount,
            } => one(GameOp::AddBalance {
                slot: slot(*owner)?,
                resource: ContentId::parse(resource).map_err(|_| "unknown_resource".to_owned())?,
                amount: *amount,
            }),
            Operation::SetOutcome {
                slot: owner,
                outcome: result,
                reason,
            } => one(GameOp::SetOutcome {
                slot: slot(*owner)?,
                outcome: match result {
                    Outcome::Victory => outcome::Outcome::Victory,
                    Outcome::Defeat => outcome::Outcome::Defeat,
                    Outcome::Draw => outcome::Outcome::Draw,
                    Outcome::Undecided => return Err("bad_outcome".to_owned()),
                },
                reason: ReasonKey::new(reason)
                    .ok_or_else(|| "bad_reason_key".to_owned())?
                    .as_str()
                    .to_owned(),
            }),
            Operation::Order {
                units,
                order,
                target,
            } => {
                // One command for each owner slot: a command has one owner (design 14.5).
                let mut by_owner: std::collections::BTreeMap<u8, Vec<u32>> = Default::default();
                for id in units {
                    if let Ok(id) = u32::try_from(*id)
                        && let Some(owner) = self.owner_of(id)
                    {
                        by_owner.entry(owner).or_default().push(id);
                    }
                }
                if by_owner.is_empty() {
                    return Err("unknown_unit".to_owned());
                }
                by_owner
                    .into_iter()
                    .map(|(owner, ids)| {
                        Ok(GameOp::Order {
                            slot: owner,
                            order: self.order(&ids, order, *target, owner)?,
                        })
                    })
                    .collect()
            }
            Operation::Message {
                slots: list,
                text,
                seconds,
            } => one(GameOp::Message {
                slots: slots(list)?,
                text: text.clone(),
                seconds: positive(*seconds)?,
            }),
            Operation::SetObjective {
                slots: list,
                id,
                text,
                state,
            } => one(GameOp::SetObjective {
                slots: slots(list)?,
                id: id.clone(),
                text: text.clone(),
                state: match state {
                    ObjectiveState::Active => gameops::ObjectiveState::Active,
                    ObjectiveState::Done => gameops::ObjectiveState::Done,
                    ObjectiveState::Failed => gameops::ObjectiveState::Failed,
                },
            }),
            Operation::SetTimer { id, ticks, repeat } => one(GameOp::SetTimer {
                id: id.clone(),
                ticks: positive(*ticks)?,
                repeat: *repeat,
            }),
            Operation::CancelTimer { id } => one(GameOp::CancelTimer { id: id.clone() }),
            Operation::RegisterArea { id, shape: value } => one(GameOp::RegisterArea {
                id: id.clone(),
                shape: shape(*value),
            }),
            Operation::RemoveArea { id } => one(GameOp::RemoveArea { id: id.clone() }),
            Operation::ChangeOwner { units, slot: owner } => one(GameOp::ChangeOwner {
                units: units.iter().map(|id| unit(*id)).collect::<Result<_, _>>()?,
                slot: slot(*owner)?,
            }),
            Operation::DamageArea { area, amount: a } => one(GameOp::DamageArea {
                filter: gameops::UnitFilter {
                    owner: None,
                    unit_type: None,
                    area: Some(self.area(area).map_err(str::to_owned)?),
                },
                amount: amount(*a)?,
            }),
            Operation::RemoveUnits { filter } => one(GameOp::RemoveUnits {
                filter: self.filter(filter).map_err(str::to_owned)?,
            }),
            Operation::OrderUnits {
                filter,
                order,
                target,
            } => {
                // The simulation takes the units from the filter. The order is resolved with one
                // placeholder unit, because the resolver refuses an order with no unit.
                let mut command = self.order(&[0], order, *target, 0)?;
                command.units.clear();
                one(GameOp::OrderUnits {
                    filter: self.filter(filter).map_err(str::to_owned)?,
                    order: command,
                })
            }
            Operation::EndMatch {
                winning_team,
                reason,
            } => one(GameOp::EndMatch {
                team: u8::try_from(*winning_team).map_err(|_| "unknown_team".to_owned())?,
                reason: (!reason.is_empty()).then(|| reason.clone()),
            }),
            Operation::EndMatchDraw => one(GameOp::EndMatchDraw),
        }
    }
}

/// `UnknownOrder` as `unknown_order`.
fn snake(text: &str) -> String {
    let mut out = String::new();
    for (index, ch) in text.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if index > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every event kind converts with its fields. node_depleted has no source in a small test
    /// scene (the extractors of the packages run in the sim tests), so it is checked here.
    /// Red when: a field is dropped or crossed (for example owner and killer_slot).
    #[test]
    fn every_event_converts_with_its_fields() {
        let same = |index: u32, _tick: u32| i64::from(index);
        assert_eq!(
            event(
                &GameEvent::NodeDepleted {
                    node: 9,
                    node_type: "p:ore".into()
                },
                same
            ),
            Event::NodeDepleted {
                node: 9,
                r#type: "p:ore".into()
            }
        );
        assert_eq!(
            event(
                &GameEvent::UnitDestroyed {
                    unit: 5,
                    unit_type: "p:a".into(),
                    owner: 0,
                    cause: DestroyCause::Killed,
                    killer_unit: Some(8),
                    killer_slot: Some(1)
                },
                same
            ),
            Event::UnitDestroyed {
                unit: 5,
                r#type: "p:a".into(),
                owner: 0,
                cause: "killed".into(),
                killer_unit: 8,
                killer_slot: 1
            }
        );
        // No killer: -1, never a unit value.
        let Event::UnitDestroyed {
            killer_unit,
            killer_slot,
            cause,
            ..
        } = event(
            &GameEvent::UnitDestroyed {
                unit: 5,
                unit_type: "p:a".into(),
                owner: 0,
                cause: DestroyCause::Removed,
                killer_unit: None,
                killer_slot: None,
            },
            same,
        )
        else {
            unreachable!()
        };
        assert_eq!(
            (killer_unit, killer_slot, cause.as_str()),
            (-1, -1, "removed")
        );
        assert_eq!(
            event(
                &GameEvent::OutcomeChanged {
                    slot: 1,
                    outcome: outcome::Outcome::Victory,
                    reason: OutcomeReason::Scripted(ReasonKey::new("hill_held").unwrap())
                },
                same
            ),
            Event::OutcomeChanged {
                slot: 1,
                outcome: Outcome::Victory,
                reason: "hill_held".into()
            }
        );
        assert_eq!(reason_text(OutcomeReason::ScriptFault), "script_fault");
        assert_eq!(reason_text(OutcomeReason::KeyUnitsLost), "key_units_lost");
        // The index of a refusal is the one that the map gives.
        let Event::OperationRefused { index, .. } = event(
            &GameEvent::OperationRefused {
                index: 2,
                tick: 4,
                reason: "bad_slot".into(),
            },
            |_, index| i64::from(index) + 10,
        ) else {
            unreachable!()
        };
        assert_eq!(index, 12);
    }
}
