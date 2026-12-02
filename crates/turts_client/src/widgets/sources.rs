//! Data adapters for the public, authored UI source table (design 8.4).
//!
//! These helpers intentionally receive only the replica, the validated catalog, local
//! selection/preferences, and authored guide data. They do not accept a `World` or inspect
//! arbitrary Bevy resources.

use std::collections::BTreeMap;

use turts_mod_api::{
    Behaviour, Binding, ContentId, CostSource, GuidePage, InputMapDef, InterfaceDef, ItemField,
    PrimaryField, ResolvedTerrainOperation, ResolvedTerrainTool, Source, Value,
};
use turts_net_protocol::UnitId;

use super::primitives::WidgetAction;
use crate::{content::ClientContent, replica::Replica};

// The stub sources of the tasks that build the 0.2.4 variants (plan 5.3). Each file holds the
// functions of one owner task; the arms below call them (L0-CORE).
pub(super) mod connection;
pub(super) mod hint;
pub(super) mod hud;
pub(super) mod match_stats;
pub(super) mod place;
pub(super) mod result;
pub(super) mod script_notices;
pub(super) mod unit_hud;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct ItemData {
    pub fields: Vec<(ItemField, serde_json::Value)>,
    /// The slot that a row of `Source::MatchSlots` describes. `Value::MatchStats` inside the row
    /// reads the statistic of this slot. `None` in every other row.
    #[serde(skip)]
    pub slot: Option<u8>,
    /// A row of `Source::BuildMenu` whose button is dim for lack of resources, and for no other
    /// cause: its `Reason` is the reason of the missing resources. A key or a click on its tile
    /// counts for the alert rule `InsufficientFunds` (`feedback.rs`).
    #[serde(skip)]
    pub short_of_funds: bool,
}

impl ItemData {
    pub fn get(&self, field: ItemField) -> Option<&serde_json::Value> {
        self.fields
            .iter()
            .find(|(key, _)| *key == field)
            .map(|(_, value)| value)
    }

    fn set(&mut self, field: ItemField, value: impl serde::Serialize) {
        if let Ok(value) = serde_json::to_value(value) {
            self.fields.push((field, value));
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceData {
    pub scalar: Option<serde_json::Value>,
    pub items: Vec<ItemData>,
}

#[derive(Clone, Copy)]
pub struct SourceContext<'a> {
    pub binding_labels: Option<&'a crate::client_shell::BindingLabels>,
    pub replica: &'a Replica,
    pub content: &'a ClientContent,
    pub selection: &'a [u32],
    pub owner_slot: u8,
    pub interface: Option<&'a InterfaceDef>,
    pub interface_package: Option<&'a str>,
    pub control_groups: &'a BTreeMap<u8, Vec<u32>>,
    pub alerts: &'a [serde_json::Value],
    pub bindings: &'a BTreeMap<String, Vec<Binding>>,
    pub input_map: &'a InputMapDef,
    pub guide: &'a [GuidePage],
    pub guide_open: bool,
    /// True when the player can hear sound now (`client_shell::sound_shown_on`): the sound switch
    /// is on and the browser lets audio run. `Value::SoundState` and `Predicate::SoundOn` read it.
    pub sound_on: bool,
    pub last_notice: Option<&'a str>,
    /// The state of the interaction core that the sources read (one part for each owner task).
    pub core: &'a CoreFeed,
}

/// What the interaction core gives to the sources: one part for each owner task, each type in the
/// file of its owner (`place::Feed`, `hint::Feed`). Built from the core at the start of
/// `sync_widget_tree`. L0-CORE wired it once; an owner edits its own part and its own `feed`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoreFeed {
    pub placement: place::Feed,
    pub hint: hint::Feed,
    /// The texts of the notices that are still on the screen, the newest first (`Source::Notices`).
    pub notices: Vec<String>,
}

impl CoreFeed {
    /// The feed of a core (`None` before the core exists).
    pub fn from_core(core: Option<&turts_interaction::Core>) -> Self {
        Self {
            placement: place::feed(core),
            hint: hint::feed(core),
            notices: Vec::new(),
        }
    }

    /// The same feed with the hint line that shows now.
    pub fn with_hint(mut self, hint: hint::Feed) -> Self {
        self.hint = hint;
        self
    }

    /// The same feed with the notices that are on the screen. `notices` is the feed of
    /// `NoticesFeed`, already cut to the fresh entries.
    pub fn with_notices(mut self, notices: &[serde_json::Value]) -> Self {
        self.notices = notices
            .iter()
            .rev()
            .filter_map(|notice| notice.get("text").or_else(|| notice.get("message")))
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect();
        self
    }

    /// An empty feed, for a context that has no core.
    pub fn empty() -> &'static CoreFeed {
        static EMPTY: std::sync::LazyLock<CoreFeed> = std::sync::LazyLock::new(CoreFeed::default);
        &EMPTY
    }
}

/// Read one of the sources listed in design 8.4.
pub fn read_source(source: &Source, context: SourceContext<'_>) -> SourceData {
    match source {
        Source::Balance(id) => SourceData {
            scalar: context
                .replica
                .economy
                .balances
                .iter()
                .find(|balance| balance.resource == *id)
                .and_then(|balance| balance.on_hand.checked_sub(balance.reserved))
                .map(|value| serde_json::json!(value)),
            items: Vec::new(),
        },
        Source::Balances => SourceData {
            scalar: None,
            items: context
                .replica
                .economy
                .balances
                .iter()
                .map(|balance| {
                    let mut item = ItemData::default();
                    item.set(
                        ItemField::Name,
                        resource_name(&balance.resource, context.content),
                    );
                    if let Some(icon) = resource_icon(context, &balance.resource) {
                        item.set(ItemField::Icon, icon);
                    }
                    item.set(
                        ItemField::Count,
                        balance.on_hand.saturating_sub(balance.reserved),
                    );
                    item
                })
                .collect(),
        },
        Source::SelectionUnits => selection_units(context),
        Source::CommandCard => command_card(context),
        Source::TerrainTools { order } => terrain_tools(context, order),
        Source::UtilityRoutes { order } => utility_routes(context, order),
        Source::BuildMenu => build_menu(context),
        Source::ProductionQueue => production_queue(context),
        Source::ControlGroups => control_groups(context),
        Source::Alerts => alert_rows(context.alerts),
        Source::Bindings => binding_rows(context),
        Source::Guide => guide_rows(context),
        // API 0.2.4 (row H7): the list sources of `UI-HUD` (stubs: no rows until it builds them).
        Source::ConstructionQueue => hud::source_construction_queue(context),
        Source::Sites => hud::source_sites(context),
        Source::Notices => hud::source_notices(context),
        Source::SelectionTypes => hud::source_selection_types(context),
        Source::Messages => script_notices::source_messages(context),
        Source::Objectives => script_notices::source_objectives(context),
        Source::MatchSlots => match_stats::source_match_slots(context),
    }
}

pub fn read_value(value: &Value, context: SourceContext<'_>) -> serde_json::Value {
    read_value_for_item(value, context, None)
}

pub fn read_value_for_item(
    value: &Value,
    context: SourceContext<'_>,
    item: Option<&ItemData>,
) -> serde_json::Value {
    match value {
        Value::Balance(id) => read_source(&Source::Balance(id.clone()), context)
            .scalar
            .unwrap_or(serde_json::Value::Null),
        Value::Balances => serde_json::Value::Array(
            read_source(&Source::Balances, context)
                .items
                .iter()
                .map(item_value)
                .collect(),
        ),
        Value::SelectionPrimary(field) => primary_value(*field, context),
        Value::SelectionUnits => source_items_value(Source::SelectionUnits, context),
        Value::CommandCard => source_items_value(Source::CommandCard, context),
        Value::BuildMenu => source_items_value(Source::BuildMenu, context),
        Value::ProductionQueue => source_items_value(Source::ProductionQueue, context),
        Value::ControlGroups => source_items_value(Source::ControlGroups, context),
        Value::Alerts => source_items_value(Source::Alerts, context),
        Value::Bindings => source_items_value(Source::Bindings, context),
        Value::Guide => serde_json::Value::String(
            visible_guide_pages(&context)
                .flat_map(|page| [page.title.as_str(), page.body.as_str()])
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Value::GuideOpen => serde_json::Value::Bool(context.guide_open),
        // API 0.2.4 (row H25): the words of the sound switch.
        Value::SoundState => serde_json::Value::String(
            crate::volume_settings::sound_label(context.sound_on).to_owned(),
        ),
        Value::LastNotice => context
            .last_notice
            .map_or(serde_json::Value::Null, |text| serde_json::json!(text)),
        Value::Item(field) => item
            .and_then(|item| item.get(*field))
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        Value::Literal(value) => serde_json::Value::String(value.clone()),
        Value::Format(pattern, values) => {
            serde_json::Value::String(format_value(pattern, values, context, item))
        }
        // API 0.2.4 (row H7): the values of `UI-HUD`, `UI-RESULT`, `UI-HINT`, `UI2-CONN` and
        // `UI2-RESULT` (plan 5.3). Stubs: a widget that binds one shows nothing (null) until
        // its owner builds it.
        Value::Supply(resource, side) => hud::value_supply(resource, *side, context),
        Value::Connection => connection::value_connection(context),
        Value::Outcome => result::value_outcome(context),
        Value::OutcomeReason => result::value_outcome_reason(context),
        Value::MatchStats(field) => {
            match_stats::value_match_stats(field, context, item.and_then(|item| item.slot))
        }
        Value::MatchClock => result::value_match_clock(context),
        Value::Hint => hint::value_hint(context),
    }
}

pub fn read_primary(field: PrimaryField, context: SourceContext<'_>) -> serde_json::Value {
    primary_value(field, context)
}

fn primary_value(field: PrimaryField, context: SourceContext<'_>) -> serde_json::Value {
    let Some(id) = context.selection.first() else {
        return serde_json::Value::Null;
    };
    let Some(unit) = context.replica.units.get(id) else {
        return serde_json::Value::Null;
    };
    let parsed = ContentId::parse(&unit.content_id).ok();
    let definition = parsed
        .as_ref()
        .and_then(|id| context.content.catalog.units.get(id));
    let record = context
        .replica
        .healths
        .iter()
        .find(|record| record.unit == UnitId(*id));
    let health = record.map(|record| record.current);
    // Protocol 16: the maximum that the server sent with the health (own or foreign, research of the owner included).
    let sent_max = record.map(|record| record.max).filter(|max| *max > 0);
    match field {
        PrimaryField::RepairState
        | PrimaryField::RepairTargetName
        | PrimaryField::RepairResourceName => unit_hud::primary_repair(field, context),
        PrimaryField::WeaponDetails => unit_hud::primary_weapon_details(context),
        PrimaryField::Name => {
            serde_json::json!(definition.map_or(unit.content_id.as_str(), |def| def.name.as_str()))
        }
        PrimaryField::Icon | PrimaryField::Portrait => serde_json::json!(unit_asset(
            context,
            &unit.content_id,
            field == PrimaryField::Icon
        )),
        PrimaryField::Owner => serde_json::json!(unit.owner_slot),
        PrimaryField::Health => {
            health.map_or(serde_json::Value::Null, |value| serde_json::json!(value))
        }
        // Protocol 16: the maximum health that the server sent for this unit (research of its owner
        // included, also for a unit of another slot). With no record: API 0.2.31, the own research on the
        // base maximum (a unit of another slot shows the base maximum).
        PrimaryField::MaxHealth if sent_max.is_some() => serde_json::json!(sent_max),
        PrimaryField::MaxHealth => definition.and_then(|def| def.health.as_ref()).map_or(
            serde_json::Value::Null,
            |health| {
                serde_json::json!(unit_hud::effective_u64(
                    context,
                    unit,
                    turts_mod_api::StatKind::MaxHealth,
                    health.max
                ))
            },
        ),
        PrimaryField::Speed | PrimaryField::Sight | PrimaryField::BuildRadius
            if unit.owner_slot != context.owner_slot =>
        {
            serde_json::Value::Null
        }
        PrimaryField::Speed => definition.and_then(|def| def.movement.as_ref()).map_or(
            serde_json::Value::Null,
            |movement| {
                serde_json::json!(unit_hud::effective_f32(
                    context,
                    unit,
                    turts_mod_api::StatKind::MoveSpeed,
                    movement.speed
                ))
            },
        ),
        PrimaryField::Sight => definition.and_then(|def| def.vision.as_ref()).map_or(
            serde_json::Value::Null,
            |vision| {
                serde_json::json!(unit_hud::effective_f32(
                    context,
                    unit,
                    turts_mod_api::StatKind::SightRadius,
                    vision.radius
                ))
            },
        ),
        PrimaryField::BuildRadius => {
            definition
                .and_then(|def| def.build_area)
                .map_or(serde_json::Value::Null, |area| {
                    serde_json::json!(unit_hud::effective_f32(
                        context,
                        unit,
                        turts_mod_api::StatKind::BuildRadius,
                        area
                    ))
                })
        }
        PrimaryField::Inventory if unit.owner_slot == context.owner_slot => {
            inventory_value(context, *id, definition)
        }
        PrimaryField::Inventory => serde_json::Value::Null,
        PrimaryField::Damage if unit.owner_slot == context.owner_slot => context
            .replica
            .weapons
            .iter()
            .find(|weapon| weapon.unit.0 == *id)
            .and_then(|weapon| weapon.damage.as_ref().ok())
            .map_or(serde_json::Value::Null, |damage| serde_json::json!(damage)),
        PrimaryField::Damage => serde_json::Value::Null,
        PrimaryField::Range => definition.and_then(|def| def.weapon.as_ref()).map_or(
            serde_json::Value::Null,
            |weapon| {
                serde_json::json!(unit_hud::effective_f32(
                    context,
                    unit,
                    turts_mod_api::StatKind::WeaponRange,
                    weapon.range
                ))
            },
        ),
        PrimaryField::Ammo if unit.owner_slot == context.owner_slot => definition
            .and_then(|def| def.weapon.as_ref())
            .and_then(|weapon| weapon.ammo.as_ref())
            .and_then(|ammo| {
                let resource = ammo.item.to_string();
                context
                    .replica
                    .economy
                    .inventories
                    .iter()
                    .find(|inventory| {
                        inventory.unit.0 == *id
                            && inventory.port == turts_net_protocol::InventoryPort::Main
                    })
                    .map(|inventory| {
                        serde_json::json!(
                            inventory
                                .items
                                .iter()
                                .find(|item| item.resource == resource)
                                .map_or(0, |item| item.on_hand.saturating_sub(item.reserved))
                        )
                    })
            })
            .unwrap_or(serde_json::Value::Null),
        PrimaryField::Ammo => serde_json::Value::Null,
        PrimaryField::Cooldown if unit.owner_slot == context.owner_slot => context
            .replica
            .weapons
            .iter()
            .find(|weapon| weapon.unit.0 == *id)
            .map_or(serde_json::Value::Null, |weapon| {
                serde_json::json!(
                    // `ready_tick` is a tick: the ticks left are counted at the tick of the
                    // last applied delta, never later (design 6.8, no prediction).
                    turts_rules::progress::cooldown_left(
                        weapon.ready_tick,
                        context.replica.last_applied_tick.unwrap_or(0),
                    ) as f64
                        / context.replica.tick_hz.max(1) as f64
                )
            }),
        PrimaryField::Cooldown => serde_json::Value::Null,
        // API 0.2.4 (row H8): `UI2-HUD` reads these (stubs: null until it builds them).
        PrimaryField::Activity => unit_hud::primary_activity(context),
        PrimaryField::Cargo => unit_hud::primary_cargo(context),
        PrimaryField::Armour => unit_hud::primary_armour(context),
    }
}

fn selection_units(context: SourceContext<'_>) -> SourceData {
    SourceData {
        scalar: None,
        items: context
            .selection
            .iter()
            .filter_map(|id| {
                let unit = context.replica.units.get(id)?;
                let mut item = ItemData::default();
                item.set(
                    ItemField::Name,
                    unit_name(&unit.content_id, context.content),
                );
                item.set(ItemField::Icon, unit_asset(context, &unit.content_id, true));
                item.set(
                    ItemField::Count,
                    context
                        .selection
                        .iter()
                        .filter(|other| {
                            context
                                .replica
                                .units
                                .get(other)
                                .is_some_and(|selected| selected.content_id == unit.content_id)
                        })
                        .count(),
                );
                item.set(
                    ItemField::Health,
                    context
                        .replica
                        .healths
                        .iter()
                        .find(|health| health.unit.0 == *id)
                        .map(|health| health.current),
                );
                item.set(ItemField::Action, WidgetAction::Select { unit: *id });
                Some(item)
            })
            .collect(),
    }
}

fn command_card(context: SourceContext<'_>) -> SourceData {
    let selected = context
        .selection
        .iter()
        .filter_map(|id| context.replica.units.get(id).map(|unit| (*id, unit)))
        .collect::<Vec<_>>();
    if selected.is_empty()
        || !selected
            .iter()
            .any(|(_, unit)| unit.owner_slot == context.owner_slot)
    {
        return SourceData::default();
    }
    let mut orders = context.content.catalog.orders.iter().collect::<Vec<_>>();
    orders.sort_by_key(|(id, order)| {
        (
            order
                .card
                .map(|cell| (cell.row, cell.column))
                .unwrap_or((u8::MAX, u8::MAX)),
            (*id).clone(),
        )
    });
    SourceData {
        scalar: None,
        items: orders
            .into_iter()
            // A route needs a utility type: the `UtilityRoutes` list holds it, not the card (M6).
            .filter(|(_, order)| order.behaviour != Behaviour::UtilityRoute)
            // HUD4: an order that can never apply to any selected unit in its present state is not on
            // the card (`OrderFit::Never`). An order that has nothing to do now is on the card and
            // dim, with its reason.
            .filter_map(|(id, order)| {
                let fits = selected
                    .iter()
                    .filter(|(_, unit)| {
                        unit.owner_slot == context.owner_slot
                            && order_unit_matches(order, &unit.content_id)
                    })
                    .map(|(unit_id, unit)| order_fit(context, *unit_id, unit, order))
                    .collect::<Vec<_>>();
                if fits.iter().all(|fit| *fit == OrderFit::Never) {
                    return None;
                }
                let eligible = fits.contains(&OrderFit::Ready);
                let idle = fits.contains(&OrderFit::Idle);
                let mut item = ItemData::default();
                item.set(ItemField::Icon, qualify_asset(&id.package.0, &order.icon));
                item.set(ItemField::Name, order.name.clone());
                item.set(ItemField::Body, order.description.clone());
                item.set(
                    ItemField::Action,
                    WidgetAction::Order { id: id.to_string() },
                );
                item.set(ItemField::Enabled, eligible);
                item.set(
                    ItemField::Reason,
                    if eligible {
                        String::new()
                    } else if idle {
                        reason(
                            context.interface,
                            "unknown_job",
                            "There is nothing queued to cancel.",
                        )
                    } else {
                        reason(
                            context.interface,
                            "not_applicable",
                            "Requires a selected unit with this capability",
                        )
                    },
                );
                item.set(ItemField::Title, current_hotkey(context, &order.hotkey));
                item.set(ItemField::CardCell, order.card);
                Some(item)
            })
            .collect(),
    }
}

/// What an order can do for one selected unit in its present state (HUD4). The server stays the
/// authority: it refuses what this rule hides, with a reason for the unit (D65). The rule only keeps
/// a button from offering what the engine knows cannot work. Shipped RTS games do the same: a
/// finished building has no "cancel construction" button, and a cancel button of an empty queue is
/// grey (StarCraft II, Age of Empires II).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrderFit {
    /// The order can never apply to this unit in its present state: the cancel of a site on a
    /// finished building, and any order but a rally on a site (the server refuses it:
    /// `validate_member`, `turts_sim/src/orders/apply.rs`, "A site takes no order, except a rally").
    Never,
    /// The unit type lacks the capability. The button is dim (the rule before HUD4).
    Incapable,
    /// The order could apply, and there is nothing to do now: the queue of the producer is empty.
    Idle,
    Ready,
}

fn order_fit(
    context: SourceContext<'_>,
    unit_id: u32,
    unit: &crate::replica::UnitReplica,
    order: &turts_mod_api::OrderDef,
) -> OrderFit {
    let site = context.replica.is_site(unit_id);
    match (order.behaviour, site) {
        (Behaviour::CancelConstruction, false) => return OrderFit::Never,
        // A site takes a rally and its own cancel; the server refuses every other order on it.
        (Behaviour::CancelConstruction | Behaviour::SetRally, true) => {}
        (_, true) => return OrderFit::Never,
        _ => {}
    }
    let Some(definition) = ContentId::parse(&unit.content_id)
        .ok()
        .and_then(|content_id| context.content.catalog.units.get(&content_id))
    else {
        return OrderFit::Incapable;
    };
    if !capability_matches(order, definition) {
        return OrderFit::Incapable;
    }
    // A machine keeps its jobs in the same queue map, but the replica rows of a machine are not
    // traced (NOT TRACED): only a producer or a research station can be idle here.
    if order.behaviour == Behaviour::CancelProduction
        && definition.machine.is_none()
        && (definition.producer.is_some() || definition.research.is_some())
        && !context
            .replica
            .economy
            .queues
            .iter()
            .any(|queue| queue.producer.0 == unit_id && !queue.jobs.is_empty())
    {
        return OrderFit::Idle;
    }
    OrderFit::Ready
}

/// One tile of the build menu of a unit, as the key of its recipe reads it (T-79, rule 5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecipeTile {
    /// The recipe or the technology of the tile.
    pub content: String,
    pub name: String,
    pub enabled: bool,
    /// Why the tile is not enabled: the text of its tooltip. Empty for an enabled tile.
    pub reason: String,
    /// The tile is dim for lack of resources, and for no other cause.
    pub short_of_funds: bool,
}

/// The tiles of the build menu of `unit`, from the function that fills `Source::BuildMenu`. The
/// key of a recipe and its tile agree because they read the same rows.
pub(crate) fn recipe_tiles(
    replica: &Replica,
    content: &ClientContent,
    interface: Option<&InterfaceDef>,
    owner_slot: u8,
    unit: u32,
) -> Vec<RecipeTile> {
    let (groups, bindings) = (BTreeMap::new(), BTreeMap::new());
    let context = SourceContext {
        binding_labels: None,
        replica,
        content,
        selection: &[unit],
        owner_slot,
        interface,
        interface_package: None,
        control_groups: &groups,
        alerts: &[],
        bindings: &bindings,
        input_map: &content.input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: CoreFeed::empty(),
    };
    let text = |row: &ItemData, field| {
        row.get(field)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    build_menu(context)
        .items
        .iter()
        .filter_map(|row| {
            let action = serde_json::from_value(row.get(ItemField::Action)?.clone()).ok()?;
            let content = match action {
                WidgetAction::Place { content, .. } => content,
                WidgetAction::Produce { content_id, .. } => content_id,
                _ => return None,
            };
            Some(RecipeTile {
                content,
                name: text(row, ItemField::Name),
                enabled: row.get(ItemField::Enabled) != Some(&serde_json::Value::Bool(false)),
                reason: text(row, ItemField::Reason),
                short_of_funds: row.short_of_funds,
            })
        })
        .collect()
}

fn build_menu(context: SourceContext<'_>) -> SourceData {
    let Some(primary) = context
        .selection
        .first()
        .and_then(|id| context.replica.units.get(id))
    else {
        return SourceData::default();
    };
    if primary.owner_slot != context.owner_slot {
        return SourceData::default();
    }
    let Some(id) = ContentId::parse(&primary.content_id).ok() else {
        return SourceData::default();
    };
    let Some(unit) = context.content.catalog.units.get(&id) else {
        return SourceData::default();
    };
    let producer_id = context.selection[0];
    if context.replica.is_site(producer_id) {
        return SourceData::default();
    }
    // Design Player path step 5: the research entry names its key from the effective bindings.
    let produce_key = produce_order(context.content, &primary.content_id)
        .map(|(_, order)| current_hotkey(context, &order.hotkey))
        .unwrap_or_default();
    let mut rows = Vec::new();
    // API 0.2.31: research changes the cost and the time of a recipe of this producer.
    let own_stats = context.replica.own_stats(&context.content.catalog);
    if let Some(constructor) = &unit.constructor {
        for recipe_id in &constructor.buildings {
            if let Some(recipe) = context.content.catalog.production.get(recipe_id) {
                let (costs, duration_ms) =
                    effective_recipe(own_stats.as_ref(), &primary.content_id, recipe);
                let mut row = ItemData::default();
                row.set(ItemField::Name, recipe.name.clone());
                row.set(
                    ItemField::Icon,
                    unit_asset(context, &recipe.output_unit.to_string(), true),
                );
                row.set(
                    ItemField::Action,
                    WidgetAction::Place {
                        constructor: producer_id,
                        content: recipe.id.to_string(),
                    },
                );
                let full = context.replica.construction_queue(producer_id).len()
                    >= usize::from(constructor.queue_capacity);
                let affordable = recipe.payment == turts_mod_api::PaymentPolicy::ChargeOverTime
                    || costs_affordable(context, producer_id, &costs);
                let needs = missing_requirement(context, recipe);
                row.set(ItemField::Enabled, !full && affordable && needs.is_none());
                row.set(
                    ItemField::Reason,
                    if full {
                        reason(
                            context.interface,
                            "construction_queue_full",
                            "Construction queue is full",
                        )
                    } else if let Some(name) = &needs {
                        requires_reason(context, name)
                    } else if !affordable {
                        reason(
                            context.interface,
                            "insufficient_balance",
                            "Insufficient resources",
                        )
                    } else {
                        String::new()
                    },
                );
                // The branch of the reason above that names the resources.
                row.short_of_funds = !full && needs.is_none() && !affordable;
                row.set(ItemField::Cost, cost_label(&costs, context.content));
                row.set(ItemField::Time, duration_ms as f64 / 1000.0);
                row.set(
                    ItemField::Upgraded,
                    upgraded_text(recipe, &costs, duration_ms),
                );
                rows.push(row);
            }
        }
    }
    if let Some(producer) = &unit.producer {
        for recipe_id in &producer.recipes {
            if let Some(recipe) = context.content.catalog.production.get(recipe_id) {
                let (costs, duration_ms) =
                    effective_recipe(own_stats.as_ref(), &primary.content_id, recipe);
                let queue = context
                    .replica
                    .economy
                    .queues
                    .iter()
                    .find(|queue| queue.producer.0 == producer_id);
                let queue_len = queue.map_or(0, |queue| queue.jobs.len());
                let queue_enabled = queue.is_none_or(|queue| queue.enabled);
                let affordable = recipe.payment == turts_mod_api::PaymentPolicy::ChargeOverTime
                    || costs_affordable(context, context.selection[0], &costs);
                let can_queue = queue_enabled && queue_len < usize::from(producer.queue_capacity);
                let mut row = ItemData::default();
                row.set(ItemField::Name, recipe.name.clone());
                row.set(
                    ItemField::Icon,
                    unit_asset(context, &recipe.output_unit.to_string(), true),
                );
                row.set(
                    ItemField::Action,
                    WidgetAction::Produce {
                        producer: producer_id,
                        content_id: recipe.id.to_string(),
                    },
                );
                let needs = missing_requirement(context, recipe);
                row.set(
                    ItemField::Enabled,
                    can_queue && affordable && needs.is_none(),
                );
                row.set(
                    ItemField::Reason,
                    if !queue_enabled {
                        reason(
                            context.interface,
                            "queue_disabled",
                            "Production is disabled",
                        )
                    } else if !can_queue {
                        reason(context.interface, "queue_full", "Production queue is full")
                    } else if let Some(name) = &needs {
                        requires_reason(context, name)
                    } else if !affordable {
                        affordability_reason(context, producer_id, &costs)
                    } else {
                        String::new()
                    },
                );
                // The branch of the reason above that names the resources.
                row.short_of_funds = can_queue && needs.is_none() && !affordable;
                row.set(ItemField::Cost, cost_label(&costs, context.content));
                row.set(ItemField::Title, produce_key.clone());
                row.set(ItemField::Time, duration_ms as f64 / 1000.0);
                row.set(
                    ItemField::Upgraded,
                    upgraded_text(recipe, &costs, duration_ms),
                );
                rows.push(row);
            }
        }
    }
    if let Some(station) = &unit.research {
        for technology_id in &station.technologies {
            if let Some(technology) = context.content.catalog.technologies.get(technology_id) {
                let queue = context
                    .replica
                    .economy
                    .queues
                    .iter()
                    .find(|queue| queue.producer.0 == producer_id);
                let queue_len = queue.map_or(0, |queue| queue.jobs.len());
                let queue_enabled = queue.is_none_or(|queue| queue.enabled);
                let complete = context.replica.research.iter().any(|record| {
                    record.slot.0 == context.owner_slot
                        && record.completed.contains(&technology.id.to_string())
                });
                let prerequisite = technology.prerequisites.iter().find(|required| {
                    !context.replica.research.iter().any(|record| {
                        record.slot.0 == context.owner_slot
                            && record.completed.contains(&required.to_string())
                    })
                });
                let can_queue = queue_enabled && queue_len < usize::from(station.queue_capacity);
                let in_progress = queue.is_some_and(|queue| {
                    queue
                        .jobs
                        .iter()
                        .any(|job| job.recipe == technology.id.to_string())
                });
                let affordable = costs_affordable(context, producer_id, &technology.costs);
                let enabled =
                    !complete && !in_progress && prerequisite.is_none() && can_queue && affordable;
                let mut row = ItemData::default();
                row.set(ItemField::Name, technology.name.clone());
                row.set(
                    ItemField::Action,
                    WidgetAction::Produce {
                        producer: producer_id,
                        content_id: technology.id.to_string(),
                    },
                );
                row.set(ItemField::Enabled, enabled);
                let why = if complete {
                    reason(
                        context.interface,
                        "already_researched",
                        "Already researched",
                    )
                } else if in_progress {
                    reason(
                        context.interface,
                        "already_researching",
                        "Already in progress",
                    )
                } else if let Some(prerequisite) = prerequisite {
                    context
                        .content
                        .catalog
                        .technologies
                        .get(prerequisite)
                        .map_or_else(
                            || prerequisite.to_string(),
                            |required| required.name.clone(),
                        )
                } else if !queue_enabled {
                    reason(
                        context.interface,
                        "queue_disabled",
                        "Production is disabled",
                    )
                } else if !can_queue {
                    reason(context.interface, "queue_full", "Production queue is full")
                } else if !affordable {
                    affordability_reason(context, producer_id, &technology.costs)
                } else {
                    String::new()
                };
                row.set(ItemField::Reason, why);
                row.set(ItemField::Title, produce_key.clone());
                row.set(
                    ItemField::Cost,
                    cost_label(&technology.costs, context.content),
                );
                row.set(ItemField::Time, technology.duration_ms as f64 / 1000.0);
                rows.push(row);
            }
        }
    }
    SourceData {
        scalar: None,
        items: rows,
    }
}

fn production_queue(context: SourceContext<'_>) -> SourceData {
    let selected = context.selection.first().copied();
    let mut items = Vec::new();
    if let Some(selected) = selected.filter(|id| {
        context
            .replica
            .units
            .get(id)
            .is_some_and(|unit| unit.owner_slot == context.owner_slot)
    }) && let Some(queue) = context
        .replica
        .economy
        .queues
        .iter()
        .find(|queue| queue.producer.0 == selected)
    {
        for job in &queue.jobs {
            // The elapsed ticks come from the progress record of the job (design 6.8).
            let elapsed = context.replica.job_elapsed_ticks(selected, job.id.0);
            let mut item = ItemData::default();
            let name = if job.stage == turts_net_protocol::JobStage::OutputBlocked {
                "Exit blocked".to_string()
            } else {
                job_name(context, &job.recipe)
            };
            item.set(ItemField::Name, name);
            if let Some(record) = context.replica.job_progress(selected, job.id.0) {
                hud::set_work_state(&mut item, record, context);
            }
            let refunds = ContentId::parse(&job.recipe).ok().and_then(|id| {
                context
                    .content
                    .catalog
                    .production
                    .get(&id)
                    .map(|recipe| recipe.cancel_refunds)
                    .or_else(|| {
                        context
                            .content
                            .catalog
                            .technologies
                            .get(&id)
                            .map(|technology| technology.cancel_refunds)
                    })
            });
            let refund = refunds.map(|refund| match job.stage {
                turts_net_protocol::JobStage::Queued => refund.queued,
                turts_net_protocol::JobStage::Running => refund.running,
                turts_net_protocol::JobStage::OutputBlocked => refund.output_blocked,
            });
            let charged = context
                .replica
                .job_progress(selected, job.id.0)
                .map_or(job.charged.as_slice(), |record| record.charged.as_slice());
            hud::set_payment_fields(&mut item, charged, refund, context);
            item.set(
                ItemField::Progress,
                if job.duration_ticks == 0 {
                    1.0
                } else {
                    // `elapsed` is at most `duration_ticks` (the derivation caps it), so no clamp.
                    elapsed as f64 / job.duration_ticks as f64
                },
            );
            if let Some(icon) = job_icon(context, &job.recipe) {
                item.set(ItemField::Icon, icon);
            }
            let ticks_left = job.duration_ticks.saturating_sub(elapsed);
            item.set(
                ItemField::RemainingSeconds,
                ticks_left as f64 / context.replica.tick_hz.max(1) as f64,
            );
            item.set(
                ItemField::CancelAction,
                WidgetAction::CancelProduction {
                    producer: selected,
                    job: job.id.0,
                },
            );
            items.push(item);
        }
    }
    SourceData {
        scalar: None,
        items,
    }
}

fn terrain_tools(context: SourceContext<'_>, order: &str) -> SourceData {
    let mut result = SourceData::default();
    let Some(id) = context.selection.first() else {
        return result;
    };
    let Some(unit) = context
        .replica
        .units
        .get(id)
        .filter(|unit| unit.owner_slot == context.owner_slot)
    else {
        return result;
    };
    let Some(definition) = ContentId::parse(&unit.content_id)
        .ok()
        .and_then(|id| context.content.catalog.units.get(&id))
    else {
        return result;
    };
    let Some(binding) = ContentId::parse(order)
        .ok()
        .and_then(|id| context.content.catalog.orders.get(&id))
        .filter(|order| {
            order.behaviour == Behaviour::TerrainWork
                && order.target == turts_mod_api::TargetKind::TerrainDesignation
                && (order.units.is_empty() || order.units.contains(&unit.content_id))
        })
    else {
        return result;
    };
    let enabled = context.content.terrain.is_some() && context.replica.terrain.is_some();
    for id in &definition.terrain_tools {
        let Some(tool) = context.content.catalog.terrain_tools.get(id) else {
            continue;
        };
        let mut row = ItemData::default();
        row.set(ItemField::Name, &tool.name);
        row.set(ItemField::Enabled, enabled);
        row.set(ItemField::Body, &binding.description);
        row.set(
            ItemField::Reason,
            if enabled {
                terrain_tooltip(context, id, tool)
            } else {
                "Waiting for editable terrain".into()
            },
        );
        row.set(
            ItemField::Action,
            WidgetAction::TerrainWork {
                order: order.into(),
                tool: id.to_string(),
            },
        );
        result.items.push(row);
    }
    result
}

/// The tooltip of a terrain tool button: what the drag does, then one line for each selected own unit type with what
/// the button orders it to do.
fn terrain_tooltip(
    context: SourceContext<'_>,
    id: &ContentId,
    tool: &ResolvedTerrainTool,
) -> String {
    let materials = &context.content.catalog.terrain_materials;
    let (mut lines, digs) = match &tool.operation {
        ResolvedTerrainOperation::Excavate => (
            vec![format!(
                "{}: drag an area to lower it to the level where the drag starts.",
                tool.name
            )],
            true,
        ),
        ResolvedTerrainOperation::Fill { material } => {
            let material = materials
                .get(material)
                .map_or_else(|| material.to_string(), |m| m.name.to_lowercase());
            (
                vec![format!(
                    "{}: drag an area to raise it with {material}, up to the level where the drag starts.",
                    tool.name
                )],
                false,
            )
        }
    };
    let mut seen = Vec::new();
    for unit in context.selection {
        let Some(definition) = context
            .replica
            .units
            .get(unit)
            .filter(|unit| unit.owner_slot == context.owner_slot)
            .and_then(|unit| ContentId::parse(&unit.content_id).ok())
            .and_then(|id| context.content.catalog.units.get(&id))
        else {
            continue;
        };
        if seen.contains(&&definition.name) {
            continue;
        }
        seen.push(&definition.name);
        if !definition.terrain_tools.contains(id) {
            lines.push(format!(
                "{}: this button gives it no order.",
                definition.name
            ));
        } else if digs {
            let mut dug: Vec<_> = tool
                .allowed_materials
                .iter()
                .filter_map(|id| materials.get(id))
                .filter(|material| material.hardness <= tool.max_hardness)
                .collect();
            dug.sort_by_key(|material| material.hardness);
            let names: Vec<_> = dug.iter().map(|m| m.name.to_lowercase()).collect();
            let only = if names.len() == 1 && materials.len() > 1 {
                " only"
            } else {
                ""
            };
            lines.push(format!(
                "{}: {}{only}{}.",
                definition.name,
                names.join(" and "),
                dig_speed(context, tool.work_per_second)
            ));
        }
    }
    lines.join("\n")
}

/// The speed of a dig tool against the other dig tools of the match. No word when all are equal.
fn dig_speed(context: SourceContext<'_>, work_per_second: u64) -> &'static str {
    let speeds = || {
        context
            .content
            .catalog
            .terrain_tools
            .values()
            .filter(|tool| tool.operation == ResolvedTerrainOperation::Excavate)
            .map(|tool| tool.work_per_second)
    };
    match (speeds().min(), speeds().max()) {
        (Some(min), Some(max)) if min < max && work_per_second == max => ", fast",
        (Some(min), Some(max)) if min < max && work_per_second == min => ", slow",
        (Some(min), Some(max)) if min < max => ", medium speed",
        _ => "",
    }
}

/// One item for each catalog utility type, when the order lists a selected own unit type (M6).
/// The action enters route mode for that utility with that order.
fn utility_routes(context: SourceContext<'_>, order: &str) -> SourceData {
    let mut result = SourceData::default();
    let Some((order_id, binding)) = ContentId::parse(order).ok().and_then(|id| {
        let definition = context.content.catalog.orders.get(&id)?;
        (definition.behaviour == Behaviour::UtilityRoute
            && definition.target == turts_mod_api::TargetKind::UtilityRoute)
            .then_some((id, definition))
    }) else {
        return result;
    };
    let eligible = context.selection.iter().any(|id| {
        context.replica.units.get(id).is_some_and(|unit| {
            unit.owner_slot == context.owner_slot && order_unit_matches(binding, &unit.content_id)
        })
    });
    if !eligible {
        return result;
    }
    let enabled = context.replica.utilities.is_some();
    for (id, utility) in &context.content.catalog.utilities {
        let mut row = ItemData::default();
        row.set(ItemField::Name, &utility.name);
        row.set(
            ItemField::Icon,
            qualify_asset(&order_id.package.0, &binding.icon),
        );
        row.set(ItemField::Enabled, enabled);
        row.set(ItemField::Body, &binding.description);
        row.set(
            ItemField::Reason,
            if enabled {
                "Click two points to place a line. Right click or Escape ends."
            } else {
                "Waiting for the utility view"
            },
        );
        row.set(
            ItemField::Action,
            WidgetAction::UtilityRoute {
                order: order.into(),
                utility: id.to_string(),
            },
        );
        result.items.push(row);
    }
    result
}

fn capability_matches(order: &turts_mod_api::OrderDef, unit: &turts_mod_api::ResolvedUnit) -> bool {
    use turts_mod_api::TargetKind;
    match order.behaviour {
        Behaviour::Move => unit.movement.is_some(),
        Behaviour::Attack => match order.target {
            TargetKind::Point => unit.movement.is_some(),
            TargetKind::Unit => unit.weapon.is_some(),
            TargetKind::PointOrUnit => unit.movement.is_some() || unit.weapon.is_some(),
            _ => false,
        },
        Behaviour::Gather => unit.gatherer.is_some(),
        Behaviour::TerrainWork => !unit.terrain_tools.is_empty(),
        Behaviour::UnloadCargo => unit.terrain_cargo.is_some(),
        Behaviour::SetRally => unit.producer.is_some(),
        Behaviour::Produce => unit.producer.is_some() || unit.research.is_some(),
        Behaviour::CancelProduction => match order.target {
            TargetKind::Job => {
                unit.producer.is_some() || unit.research.is_some() || unit.machine.is_some()
            }
            _ => unit.producer.is_some() || unit.research.is_some(),
        },
        Behaviour::Remove => unit
            .removal
            .as_ref()
            .is_some_and(|policy| policy.by_command),
        Behaviour::SetEnabled(_) => {
            unit.extractor.is_some()
                || unit.inserter.is_some()
                || unit.machine.is_some()
                || unit.research.is_some()
                || unit.producer.is_some()
                || unit.constructor.is_some()
                || unit.repairer.is_some()
                || unit.weapon.is_some()
                || !unit.terrain_tools.is_empty()
                || unit.terrain_cargo.is_some()
        }
        Behaviour::Stop => {
            unit.movement.is_some()
                || unit.weapon.is_some()
                || unit.constructor.is_some()
                || unit.repairer.is_some()
                || !unit.terrain_tools.is_empty()
                || unit.terrain_cargo.is_some()
        }
        Behaviour::Hold => {
            unit.movement.is_some()
                || unit.weapon.is_some()
                || !unit.terrain_tools.is_empty()
                || unit.terrain_cargo.is_some()
        }
        Behaviour::Construct => unit.constructor.is_some(),
        Behaviour::CancelConstruction => unit.placement.is_some(),
        Behaviour::Repair => unit.repairer.is_some(),
        Behaviour::Surrender => false,
        // M6: the order's `units` list names the builders.
        Behaviour::UtilityRoute => true,
    }
}

/// API 0.2.31: the cost lines and the time (ms) of `recipe` for a producer of the own slot, with the
/// research of the own slot (the same rule as the server: `StatTable::recipe_costs`).
fn effective_recipe(
    own: Option<&(u8, turts_mod_api::stats::StatTable)>,
    producer: &str,
    recipe: &turts_mod_api::ResolvedProduction,
) -> (Vec<turts_mod_api::ResolvedCost>, u64) {
    own.map_or_else(
        || (recipe.costs.clone(), recipe.duration_ms),
        |(_, table)| {
            (
                table.recipe_costs(producer, recipe),
                table.recipe_ms(producer, recipe),
            )
        },
    )
}

/// The marker text of a menu row whose cost or time research changed (`ItemField::Upgraded`).
fn upgraded_text(
    recipe: &turts_mod_api::ResolvedProduction,
    costs: &[turts_mod_api::ResolvedCost],
    duration_ms: u64,
) -> &'static str {
    if costs != recipe.costs.as_slice() || duration_ms != recipe.duration_ms {
        "Upgraded"
    } else {
        ""
    }
}

fn costs_affordable(
    context: SourceContext<'_>,
    producer: u32,
    costs: &[turts_mod_api::ResolvedCost],
) -> bool {
    let mut required = BTreeMap::<(CostSource, ContentId), u128>::new();
    for cost in costs {
        let amount = required
            .entry((cost.source, cost.resource.clone()))
            .or_default();
        let Some(sum) = amount.checked_add(u128::from(cost.amount)) else {
            return false;
        };
        *amount = sum;
    }
    required.into_iter().all(|((source, resource), amount)| {
        let Ok(amount) = u64::try_from(amount) else {
            return false;
        };
        let resource = resource.to_string();
        let available = match source {
            CostSource::SlotBalance => context
                .replica
                .economy
                .balances
                .iter()
                .find(|balance| balance.resource == resource)
                .and_then(|balance| balance.on_hand.checked_sub(balance.reserved)),
            CostSource::ProducerInventory => context
                .replica
                .economy
                .inventories
                .iter()
                .find(|inventory| {
                    inventory.unit.0 == producer
                        && inventory.port == turts_net_protocol::InventoryPort::Main
                })
                .and_then(|inventory| {
                    inventory
                        .items
                        .iter()
                        .find(|item| item.resource == resource)
                })
                .and_then(|balance| balance.on_hand.checked_sub(balance.reserved)),
        };
        amount == 0 || available.is_some_and(|available| available >= amount)
    })
}

fn order_unit_matches(order: &turts_mod_api::OrderDef, unit_content_id: &str) -> bool {
    order.units.is_empty() || order.units.iter().any(|unit| unit == unit_content_id)
}

fn cost_label(costs: &[turts_mod_api::ResolvedCost], content: &ClientContent) -> String {
    let mut totals = BTreeMap::<(CostSource, String), u128>::new();
    for cost in costs {
        let total = totals
            .entry((cost.source, cost.resource.to_string()))
            .or_default();
        *total = total.saturating_add(u128::from(cost.amount));
    }
    totals
        .into_iter()
        .map(|((source, resource), amount)| {
            let suffix = match source {
                CostSource::SlotBalance => "",
                CostSource::ProducerInventory => " (Main)",
            };
            format!("{amount} {}{suffix}", resource_name(&resource, content))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn inventory_value(
    context: SourceContext<'_>,
    unit_id: u32,
    definition: Option<&turts_mod_api::ResolvedUnit>,
) -> serde_json::Value {
    use turts_net_protocol::InventoryPort;
    let mut rows = Vec::new();
    for (port, label, inventory_def) in [
        (
            InventoryPort::Main,
            "Main",
            definition.and_then(|unit| unit.inventory.as_ref()),
        ),
        (
            InventoryPort::Output,
            "Output",
            definition.and_then(|unit| unit.output_inventory.as_ref()),
        ),
    ] {
        let state = context
            .replica
            .economy
            .inventories
            .iter()
            .find(|inventory| inventory.unit.0 == unit_id && inventory.port == port);
        // API 0.2.31: research changes the carry capacity of the main inventory of an own unit.
        let capacity =
            inventory_def.map(
                |inventory| match (port, context.replica.units.get(&unit_id)) {
                    (InventoryPort::Main, Some(unit)) => unit_hud::effective_u64(
                        context,
                        unit,
                        turts_mod_api::StatKind::CarryAmount,
                        inventory.capacity,
                    ),
                    _ => inventory.capacity,
                },
            );
        if let Some(state) = state {
            for balance in &state.items {
                rows.push(serde_json::json!({
                    "port": label,
                    "name": resource_name(&balance.resource, context.content),
                    "count": balance.on_hand.saturating_sub(balance.reserved),
                    "on_hand": balance.on_hand,
                    "reserved": balance.reserved,
                    "capacity": capacity,
                }));
            }
        }
        if inventory_def.is_some() && state.is_none_or(|state| state.items.is_empty()) {
            rows.push(serde_json::json!({"port": label, "name": format!("{label} inventory"), "count": 0, "capacity": capacity}));
        }
    }
    serde_json::Value::Array(rows)
}

fn qualify_asset(package: &str, local: &str) -> String {
    if local.contains(':') {
        local.to_owned()
    } else {
        format!("{package}:{local}")
    }
}

fn resource_icon(_context: SourceContext<'_>, _resource_id: &str) -> Option<String> {
    // Resource definitions have no authored presentation field; do not guess an image id.
    None
}

fn job_icon(context: SourceContext<'_>, id: &str) -> Option<String> {
    ContentId::parse(id)
        .ok()
        .and_then(|id| context.content.catalog.production.get(&id))
        .and_then(|production| unit_asset(context, &production.output_unit.to_string(), true))
}

fn job_name(context: SourceContext<'_>, id: &str) -> String {
    let Ok(content_id) = ContentId::parse(id) else {
        return id.to_owned();
    };
    context
        .content
        .catalog
        .production
        .get(&content_id)
        .map(|entry| entry.name.clone())
        .or_else(|| {
            context
                .content
                .catalog
                .technologies
                .get(&content_id)
                .map(|entry| entry.name.clone())
        })
        .or_else(|| {
            context
                .content
                .catalog
                .recipes
                .get(&content_id)
                .map(|entry| entry.name.clone())
        })
        .unwrap_or_else(|| id.to_owned())
}

/// The package order that sends a `Produce` to a producer of this unit type. The widget click
/// (`widgets/activation.rs` `activate_widget`) and the build menu key label use this one choice.
pub fn produce_order<'a>(
    content: &'a ClientContent,
    unit_content_id: &str,
) -> Option<(&'a ContentId, &'a turts_mod_api::OrderDef)> {
    content.catalog.orders.iter().find(|(_, order)| {
        order.behaviour == Behaviour::Produce
            && order.target == turts_mod_api::TargetKind::Content
            && (order.units.is_empty()
                || order.units.iter().any(|allowed| allowed == unit_content_id))
    })
}

pub fn current_hotkey(context: SourceContext<'_>, action: &str) -> String {
    hotkey_text(context, action, crate::client_shell::binding_label)
}

/// The same bindings with the short key names (`Del`, not `Delete`): the label of a command button.
pub fn current_hotkey_short(context: SourceContext<'_>, action: &str) -> String {
    hotkey_text(context, action, crate::client_shell::binding_label_short)
}

fn hotkey_text(
    context: SourceContext<'_>,
    action: &str,
    label: fn(&Binding, Option<&crate::client_shell::BindingLabels>) -> String,
) -> String {
    turts_interaction::input_map::effective_actions_with_runtime(
        context.input_map,
        context.bindings,
    )
    .get(action)
    .into_iter()
    .flatten()
    .map(|binding| label(binding, context.binding_labels))
    .collect::<Vec<_>>()
    .join(", ")
}

fn format_value(
    pattern: &str,
    values: &[Value],
    context: SourceContext<'_>,
    item: Option<&ItemData>,
) -> String {
    let mut output = String::with_capacity(pattern.len());
    let chars = pattern.char_indices().collect::<Vec<_>>();
    let mut cursor = 0;
    let mut i = 0;
    // Whether the first and the last value of the pattern are empty (see `trim_empty_edges`).
    let mut first_empty = None;
    let mut last_empty = false;
    while i < chars.len() {
        let (start, ch) = chars[i];
        if ch == '{' {
            let mut j = i + 1;
            let mut index = 0usize;
            let mut has_digit = false;
            while j < chars.len() && chars[j].1.is_ascii_digit() {
                has_digit = true;
                index = index
                    .saturating_mul(10)
                    .saturating_add((chars[j].1 as u8 - b'0') as usize);
                j += 1;
            }
            if has_digit && j < chars.len() && chars[j].1 == '}' {
                output.push_str(&pattern[cursor..start]);
                if let Some(value) = values.get(index) {
                    let text = display_text_value(&read_value_for_item(value, context, item));
                    last_empty = text.trim().is_empty();
                    first_empty.get_or_insert(last_empty);
                    output.push_str(&text);
                } else {
                    output.push_str(&pattern[start..chars[j].0 + 1]);
                }
                cursor = chars[j].0 + 1;
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    output.push_str(&pattern[cursor..]);
    trim_empty_edges(output, first_empty.unwrap_or(false), last_empty)
}

/// The characters that a `Format` text may leave at an edge when the value next to them is empty.
const EDGE_SEPARATORS: &[char] = &[':', ';', ',', '-', '–', '—', '·', '|', '/'];

/// An empty value takes the separator next to it away. `Format("{0}: {1}", [Name, Reason])` with an
/// empty reason reads "Crossbowman", not "Crossbowman:". Only the end of the text is trimmed, and
/// only on the side of an empty first or last value: the spaces and the characters of
/// `EDGE_SEPARATORS` go. A text with no empty value at its edges is never changed.
fn trim_empty_edges(text: String, first_empty: bool, last_empty: bool) -> String {
    let separator = |c: char| c.is_whitespace() || EDGE_SEPARATORS.contains(&c);
    let mut text = text.as_str();
    if first_empty {
        text = text.trim_start_matches(separator);
    }
    if last_empty {
        text = text.trim_end_matches(separator);
    }
    text.to_owned()
}

fn affordability_reason(
    context: SourceContext<'_>,
    producer: u32,
    costs: &[turts_mod_api::ResolvedCost],
) -> String {
    let mut required = BTreeMap::<(CostSource, String), u128>::new();
    for cost in costs {
        let entry = required
            .entry((cost.source, cost.resource.to_string()))
            .or_default();
        *entry = entry.saturating_add(u128::from(cost.amount));
    }
    let shortages = required
        .into_iter()
        .filter_map(|((source, resource), amount)| {
            let available = match source {
                CostSource::SlotBalance => context
                    .replica
                    .economy
                    .balances
                    .iter()
                    .find(|balance| balance.resource == resource)
                    .map(|balance| balance.on_hand.saturating_sub(balance.reserved)),
                CostSource::ProducerInventory => context
                    .replica
                    .economy
                    .inventories
                    .iter()
                    .find(|inventory| {
                        inventory.unit.0 == producer
                            && inventory.port == turts_net_protocol::InventoryPort::Main
                    })
                    .and_then(|inventory| {
                        inventory
                            .items
                            .iter()
                            .find(|item| item.resource == resource)
                    })
                    .map(|balance| balance.on_hand.saturating_sub(balance.reserved)),
            }
            .unwrap_or(0);
            (u128::from(available) < amount).then(|| {
                format!(
                    "Needs {amount} {} ({available}/{amount})",
                    resource_name(&resource, context.content),
                )
            })
        })
        .collect::<Vec<_>>()
        .join("; ");
    if shortages.is_empty() {
        "Insufficient resources".to_owned()
    } else {
        shortages
    }
}

fn reason(interface: Option<&InterfaceDef>, key: &str, fallback: &str) -> String {
    interface
        .and_then(|interface| interface.reasons.get(key))
        .cloned()
        .unwrap_or_else(|| fallback.to_owned())
}

/// G11 (API 0.2.25): the name of the first unit or technology that the `requires` list of the
/// recipe names and that the owner lacks. The replica holds the own units and the own research.
fn missing_requirement(
    context: SourceContext<'_>,
    recipe: &turts_mod_api::ResolvedProduction,
) -> Option<String> {
    missing_in(
        &context.content.catalog,
        context.replica,
        context.owner_slot,
        recipe,
    )
}

fn missing_in(
    catalog: &turts_mod_api::ContentCatalog,
    replica: &Replica,
    owner_slot: u8,
    recipe: &turts_mod_api::ResolvedProduction,
) -> Option<String> {
    recipe
        .requires
        .iter()
        .find(|required| {
            let id = required.to_string();
            if catalog.technologies.contains_key(*required) {
                !replica
                    .research
                    .iter()
                    .any(|record| record.slot.0 == owner_slot && record.completed.contains(&id))
            } else {
                !replica.units.iter().any(|(unit_id, unit)| {
                    unit.owner_slot == owner_slot
                        && unit.content_id == id
                        && !replica.is_site(*unit_id)
                })
            }
        })
        .map(|required| display_name(catalog, required))
}

/// The package name of a unit or technology, else its content id.
fn display_name(catalog: &turts_mod_api::ContentCatalog, id: &ContentId) -> String {
    catalog
        .technologies
        .get(id)
        .map(|technology| technology.name.clone())
        .or_else(|| catalog.units.get(id).map(|unit| unit.name.clone()))
        .unwrap_or_else(|| id.to_string())
}

/// The name of the first building or research that the owner lacks for the recipe or technology
/// `content` (the content of a refused order). `None` when nothing is missing, or when `content`
/// is neither a recipe nor a technology. The refusal on the wire names no prerequisite, so the
/// client computes it from the order it sent and from the replica, as the menu rows do.
pub(crate) fn missing_prerequisite_name(
    catalog: &turts_mod_api::ContentCatalog,
    replica: &Replica,
    owner_slot: u8,
    content: &str,
) -> Option<String> {
    let id = ContentId::parse(content).ok()?;
    if let Some(recipe) = catalog.production.get(&id) {
        return missing_in(catalog, replica, owner_slot, recipe);
    }
    let technology = catalog.technologies.get(&id)?;
    technology
        .prerequisites
        .iter()
        .find(|required| {
            let done = required.to_string();
            !replica
                .research
                .iter()
                .any(|record| record.slot.0 == owner_slot && record.completed.contains(&done))
        })
        .map(|required| display_name(catalog, required))
}

fn requires_reason(context: SourceContext<'_>, name: &str) -> String {
    format!(
        "{}: {name}",
        reason(context.interface, "prerequisites_missing", "Needs")
    )
}

fn resource_name(id: &str, content: &ClientContent) -> String {
    ContentId::parse(id)
        .ok()
        .and_then(|id| content.catalog.resources.get(&id))
        .map_or_else(|| id.to_owned(), |resource| resource.name.clone())
}

fn control_groups(context: SourceContext<'_>) -> SourceData {
    SourceData {
        scalar: None,
        items: context
            .control_groups
            .iter()
            .map(|(group, units)| {
                let mut item = ItemData::default();
                item.set(ItemField::Name, format!("{group}"));
                item.set(ItemField::Count, units.len());
                if let Some(unit) = units.first().and_then(|id| context.replica.units.get(id)) {
                    item.set(ItemField::Icon, unit_asset(context, &unit.content_id, true));
                }
                item
            })
            .collect(),
    }
}

/// The alert rows, the newest first, at most 5. A list with fewer `max_items` drops the oldest rows,
/// so a new alert is never hidden by an old one.
fn alert_rows(alerts: &[serde_json::Value]) -> SourceData {
    SourceData {
        scalar: None,
        items: alerts
            .iter()
            .rev()
            .take(5)
            .map(|alert| {
                let mut item = ItemData::default();
                let text = ["text", "message"]
                    .iter()
                    .filter_map(|key| alert.get(*key).and_then(serde_json::Value::as_str))
                    .find(|text| !text.trim().is_empty())
                    .unwrap_or("");
                item.set(ItemField::Name, text);
                item.set(
                    ItemField::Title,
                    alert
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .filter(|title| !title.trim().is_empty())
                        .unwrap_or(text),
                );
                item.set(ItemField::Body, text);
                if let (Some(x), Some(y)) = (
                    alert
                        .get("position")
                        .and_then(|position| position.get("x"))
                        .and_then(serde_json::Value::as_f64),
                    alert
                        .get("position")
                        .and_then(|position| position.get("y"))
                        .and_then(serde_json::Value::as_f64),
                ) && x.is_finite()
                    && y.is_finite()
                    && x.abs() <= f32::MAX as f64
                    && y.abs() <= f32::MAX as f64
                {
                    // `select_on_click` (API 0.2.4, row H17): the click also selects the unit.
                    let select = alert
                        .get("select")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let unit = alert
                        .get("unit")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|unit| u32::try_from(unit).ok());
                    item.set(
                        ItemField::Action,
                        match unit {
                            Some(unit) if select => WidgetAction::FocusAlert {
                                x: x as f32,
                                y: y as f32,
                                unit: Some(unit),
                            },
                            _ => WidgetAction::CenterCamera {
                                x: x as f32,
                                y: y as f32,
                            },
                        },
                    );
                }
                item
            })
            .collect(),
    }
}

fn binding_rows(context: SourceContext<'_>) -> SourceData {
    let actions = turts_interaction::input_map::effective_actions_with_runtime(
        context.input_map,
        context.bindings,
    );
    SourceData {
        scalar: None,
        items: controls_order(context.input_map, actions.keys())
            .into_iter()
            .map(|name| {
                let bindings = &actions[name];
                let mut item = ItemData::default();
                item.set(ItemField::Name, action_label(context.content, name));
                let label = bindings
                    .iter()
                    .map(|binding| {
                        crate::client_shell::binding_label(binding, context.binding_labels)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                item.set(ItemField::Title, label);
                item
            })
            .collect(),
    }
}

/// The player label of an input action in the controls lists (guide `Bindings` rows and the
/// menu). When an order of the mod has the action as its `hotkey`, the label is the order name
/// (`key_stop` gives "Stop selected units"). Else it is `humanize_action`. When two orders share
/// a hotkey, the order with the first content id gives the name.
pub(crate) fn action_label(content: &crate::content::ClientContent, action: &str) -> String {
    content
        .catalog
        .orders
        .values()
        .find(|order| order.hotkey == action)
        .map(|order| order.name.clone())
        .or_else(|| recipe_action_label(content, action))
        .unwrap_or_else(|| humanize_action(action))
}

/// The label of the key of a production recipe (API 0.2.4, row O8). The package names the recipe
/// (`ProductionDef.name`, "Assembler"): the label keeps the verb of the action id and takes the
/// name of the package ("key_build_assembler" gives "Build Assembler", "key_train_emp_sapper" gives
/// "Train EMP sapper"). When the action id does not end with the name, the label is the name.
fn recipe_action_label(content: &crate::content::ClientContent, action: &str) -> Option<String> {
    let (recipe, _) = content
        .recipe_hotkeys
        .iter()
        .find(|(_, key)| key.as_str() == action)?;
    let production = turts_mod_api::ContentId::parse(recipe)
        .ok()
        .and_then(|id| content.catalog.production.get(&id))?;
    let name = production.name.trim();
    if name.is_empty() {
        return None;
    }
    let cleaned = humanize_action(action);
    let verb: String = if cleaned.to_lowercase().ends_with(&name.to_lowercase()) {
        cleaned
            .chars()
            .take(cleaned.chars().count().saturating_sub(name.chars().count()))
            .collect()
    } else {
        String::new()
    };
    Some(format!("{verb}{name}"))
}

/// The order of the controls lists: the mod actions first, then camera and selection, then the
/// control groups. Inside each part the input order stays (a stable sort).
pub(crate) fn controls_order<'a>(
    input_map: &turts_mod_api::InputMapDef,
    actions: impl IntoIterator<Item = &'a String>,
) -> Vec<&'a String> {
    let engine = turts_interaction::input_map::engine_defaults()
        .into_iter()
        .map(|action| action.name)
        .collect::<std::collections::BTreeSet<_>>();
    let part = |name: &str| {
        if name.starts_with("group_") {
            2
        } else if input_map.actions.iter().any(|action| action.name == name)
            && !engine.contains(name)
        {
            0
        } else {
            1
        }
    };
    let mut ordered = actions.into_iter().collect::<Vec<_>>();
    ordered.sort_by_key(|name| part(name));
    ordered
}

pub(crate) fn humanize_action(action: &str) -> String {
    // The `key_` of an action id is a naming habit of the packages, not a word for the player.
    let action = action.strip_prefix("key_").unwrap_or(action);
    let known = if let Some(group) = action.strip_prefix("group_assign_") {
        format!("Assign group {group}")
    } else if let Some(group) = action.strip_prefix("group_recall_") {
        format!("Select group {group}")
    } else if let Some(group) = action.strip_prefix("group_add_") {
        format!("Add to group {group}")
    } else if let Some(direction) = action.strip_prefix("camera_pan_") {
        format!("Pan camera {direction}")
    } else {
        match action {
            "toggle_guide" => "Toggle guide",
            "centre_selection" => "Centre selection",
            "camera_zoom" => "Zoom camera",
            "camera_rotate" => "Rotate camera",
            "selection_add" => "Add to selection",
            "selection_remove" => "Remove from selection",
            other => other,
        }
        .to_owned()
    };
    known
        .replace(['_', '-'], " ")
        .split_whitespace()
        .enumerate()
        .map(|(index, word)| {
            if index == 0 {
                let mut chars = word.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            } else {
                word.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// API 0.2.31: the guide pages whose `visible` predicates all hold (a page with none always shows).
fn visible_guide_pages<'a>(
    context: &'a SourceContext<'a>,
) -> impl Iterator<Item = &'a GuidePage> + 'a {
    context.guide.iter().filter(move |page| {
        page.visible
            .iter()
            .all(|predicate| super::values::predicate_matches(predicate, context))
    })
}

fn guide_rows(context: SourceContext<'_>) -> SourceData {
    SourceData {
        scalar: None,
        items: visible_guide_pages(&context)
            .map(|page| {
                let mut item = ItemData::default();
                item.set(ItemField::Name, page.title.clone());
                item.set(ItemField::Title, page.title.clone());
                item.set(ItemField::Body, page.body.clone());
                item
            })
            .collect(),
    }
}

fn unit_asset(context: SourceContext<'_>, content_id: &str, icon: bool) -> Option<String> {
    let presentation = context.interface?.units.get(content_id)?;
    let local = if icon {
        presentation.icon.as_deref()
    } else {
        presentation.portrait.as_deref()
    }?;
    Some(qualify_asset(context.interface_package?, local))
}

fn unit_name(id: &str, content: &ClientContent) -> String {
    ContentId::parse(id)
        .ok()
        .and_then(|id| content.catalog.units.get(&id))
        .map_or_else(|| id.to_string(), |unit| unit.name.clone())
}

/// Render values used by authored text widgets. Selection inventory remains a typed JSON
/// array for consumers that need its fields; only its text representation becomes readable.
pub fn display_text_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Array(rows)
            if !rows.is_empty() && rows.iter().all(is_inventory_text_row) =>
        {
            rows.iter()
                .map(inventory_text_row)
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => value.to_string(),
    }
}

fn is_inventory_text_row(value: &serde_json::Value) -> bool {
    let Some(row) = value.as_object() else {
        return false;
    };
    row.contains_key("port")
        && row.contains_key("name")
        && row.contains_key("count")
        && row.contains_key("capacity")
}

fn inventory_text_row(value: &serde_json::Value) -> String {
    let Some(row) = value.as_object() else {
        return value.to_string();
    };
    let port = display_text_value(row.get("port").unwrap_or(&serde_json::Value::Null));
    let name = display_text_value(row.get("name").unwrap_or(&serde_json::Value::Null));
    let count = display_text_value(row.get("count").unwrap_or(&serde_json::Value::Null));
    let mut line = format!("{port}: {name} {count} available");
    if let Some(on_hand) = row.get("on_hand") {
        line.push_str(&format!(" ({on_hand} on hand"));
        if let Some(reserved) = row.get("reserved")
            && reserved.as_u64().is_some_and(|amount| amount > 0)
        {
            line.push_str(&format!(", {reserved} reserved"));
        }
        line.push(')');
    }
    if let Some(capacity) = row.get("capacity").filter(|value| !value.is_null()) {
        line.push_str(&format!(" (capacity {capacity})"));
    }
    line
}

fn source_items_value(source: Source, context: SourceContext<'_>) -> serde_json::Value {
    serde_json::Value::Array(
        read_source(&source, context)
            .items
            .iter()
            .map(item_value)
            .collect(),
    )
}

fn item_value(item: &ItemData) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    for (field, value) in &item.fields {
        object.insert(item_field_key(*field).to_owned(), value.clone());
    }
    serde_json::Value::Object(object)
}

fn item_field_key(field: ItemField) -> &'static str {
    match field {
        ItemField::Icon => "icon",
        ItemField::Name => "name",
        ItemField::Action => "action",
        ItemField::Enabled => "enabled",
        ItemField::Reason => "reason",
        ItemField::CardCell => "card_cell",
        ItemField::Health => "health",
        ItemField::Count => "count",
        ItemField::Cost => "cost",
        ItemField::Time => "time",
        ItemField::Progress => "progress",
        ItemField::RemainingSeconds => "remaining_seconds",
        ItemField::CancelAction => "cancel_action",
        ItemField::Title => "title",
        ItemField::Body => "body",
        // API 0.2.4 (row H9): the keys of the new item fields; the sources fill them later.
        ItemField::Role => "role",
        ItemField::BuildTimeNow => "build_time_now",
        ItemField::SupplyChange => "supply_change",
        ItemField::CausesShortage => "causes_shortage",
        ItemField::State => "state",
        ItemField::Paid => "paid",
        ItemField::Refund => "refund",
        ItemField::Badge => "badge",
        ItemField::Upgraded => "upgraded",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::replica::UnitReplica;
    use std::collections::HashMap;
    use std::collections::VecDeque;
    use turts_mod_api::interface::{WorldHealthBarStyle, WorldTooltipStyle};
    use turts_mod_api::{
        Behaviour, CameraStart, CancelRefunds, CardCell, ContentId, Footprint, MovementDef,
        OrderDef, PaymentPolicy, RefundRatio, ResolvedProduction, ResolvedTechnology, TargetKind,
        UnitPresentation,
    };

    /// Clara's tooltip (2026-11-26) from the data of the Quarry Ridge package.
    #[test]
    fn a_terrain_tool_tooltip_says_what_each_selected_type_does_with_it() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/quarry_ridge");
        let archive = turts_mod_runtime::archive::PackageArchive::parse(
            &turts_mod_runtime::pack::pack_dir(&path).unwrap(),
        )
        .unwrap();
        let content = ClientContent::from_archives(&[archive]).unwrap();
        let mut replica = Replica::new(20);
        replica.units.insert(1, unit("quarry_ridge:walker", 1));
        replica.units.insert(2, unit("quarry_ridge:crawler", 1));
        let (groups, runtime, input) =
            (BTreeMap::new(), BTreeMap::new(), content.input_map.clone());
        let tooltip = |selection: &[u32], tool: &str| {
            let ctx = context(
                &replica,
                &content,
                selection,
                &groups,
                &[],
                &runtime,
                &input,
                &[],
            );
            let id = ContentId::parse(tool).unwrap();
            terrain_tooltip(ctx, &id, &content.catalog.terrain_tools[&id])
        };
        assert_eq!(
            tooltip(&[1, 2], "quarry_ridge:spade"),
            "Dig: drag an area to lower it to the level where the drag starts.\n\
             Walker: soil only, fast.\nCrawler: this button gives it no order."
        );
        assert_eq!(
            tooltip(&[2], "quarry_ridge:auger"),
            "Dig: drag an area to lower it to the level where the drag starts.\n\
             Crawler: soil and iron, slow."
        );
        assert_eq!(
            tooltip(&[1, 2], "quarry_ridge:backfill"),
            "Fill: drag an area to raise it with soil, up to the level where the drag starts."
        );
    }

    #[test]
    fn alert_rows_put_the_real_player_text_in_the_rendered_title_field() {
        let rows = alert_rows(&[
            serde_json::json!({"id":"damage","text":"Unit under attack","position":{"x":-4.0,"y":80.0}}),
        ]);
        assert_eq!(
            rows.items[0]
                .get(ItemField::Title)
                .and_then(serde_json::Value::as_str),
            Some("Unit under attack"),
            "Muster renders Item(Title), so the actual row must populate that field"
        );
        assert_eq!(
            rows.items[0]
                .get(ItemField::Action)
                .and_then(|action| serde_json::from_value::<WidgetAction>(action.clone()).ok()),
            Some(WidgetAction::CenterCamera { x: -4.0, y: 80.0 }),
            "the visible alert button carries its finite position through the typed camera action"
        );
    }

    /// An empty value at an edge takes its separator with it; a text with no empty value at an
    /// edge is not changed. Red when the engine leaves "Crossbowman:" for an empty reason.
    #[test]
    fn a_format_with_an_empty_edge_value_drops_the_dangling_separator() {
        let replica = Replica::new(20);
        let content = ClientContent::default();
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let ctx = context(
            &replica,
            &content,
            &[],
            &groups,
            &[],
            &bindings,
            &input,
            &guide,
        );
        let row = ItemData {
            fields: vec![
                (ItemField::Name, serde_json::json!("Crossbowman")),
                (ItemField::Reason, serde_json::json!("")),
                (ItemField::Cost, serde_json::json!("50")),
            ],
            ..Default::default()
        };
        let format = |pattern: &str, fields: [ItemField; 2]| {
            read_value_for_item(
                &Value::Format(
                    pattern.into(),
                    fields.into_iter().map(Value::Item).collect(),
                ),
                ctx,
                Some(&row),
            )
        };
        let name_reason = [ItemField::Name, ItemField::Reason];
        let reason_name = [ItemField::Reason, ItemField::Name];
        let name_cost = [ItemField::Name, ItemField::Cost];
        assert_eq!(
            format("{0}: {1}", name_reason),
            serde_json::json!("Crossbowman")
        );
        assert_eq!(
            format("{0} - {1}", name_reason),
            serde_json::json!("Crossbowman")
        );
        assert_eq!(
            format("{0}\n{1}", name_reason),
            serde_json::json!("Crossbowman")
        );
        assert_eq!(
            format("{0}: {1}", reason_name),
            serde_json::json!("Crossbowman")
        );
        assert_eq!(
            format("{0}: {1}", name_cost),
            serde_json::json!("Crossbowman: 50")
        );
        // A value in the middle is the modder's own text: nothing changes.
        assert_eq!(
            format("[{0}] {1}s", name_reason),
            serde_json::json!("[Crossbowman] s")
        );
    }

    /// Red when `alert_rows` lists the oldest row first: a list with `max_items` 3 then shows the
    /// three oldest rows and hides the new alert. Also keeps only the 5 newest rows.
    #[test]
    fn alert_rows_list_the_newest_first_and_keep_five() {
        let alerts: Vec<_> = (0..7)
            .map(|index| serde_json::json!({"id": "a", "text": format!("alert {index}")}))
            .collect();
        let rows = alert_rows(&alerts);
        let names: Vec<_> = rows
            .items
            .iter()
            .map(|row| {
                row.get(ItemField::Name)
                    .and_then(serde_json::Value::as_str)
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            names,
            ["alert 6", "alert 5", "alert 4", "alert 3", "alert 2"]
        );
    }

    use turts_net_protocol::{
        BalanceState, HealthRecord, JobId, JobStage, Pos, QueueState, UnitId,
    };

    #[allow(clippy::too_many_arguments)]
    fn context<'a>(
        replica: &'a Replica,
        content: &'a ClientContent,
        selection: &'a [u32],
        groups: &'a BTreeMap<u8, Vec<u32>>,
        alerts: &'a [serde_json::Value],
        bindings: &'a BTreeMap<String, Vec<Binding>>,
        input_map: &'a InputMapDef,
        guide: &'a [GuidePage],
    ) -> SourceContext<'a> {
        SourceContext {
            binding_labels: None,
            replica,
            content,
            selection,
            owner_slot: 1,
            interface: None,
            interface_package: Some("ui"),
            control_groups: groups,
            alerts,
            bindings,
            input_map,
            guide,
            guide_open: false,
            sound_on: false,
            last_notice: None,
            core: CoreFeed::empty(),
        }
    }

    fn unit(content_id: &str, owner_slot: u8) -> UnitReplica {
        UnitReplica {
            content_id: content_id.to_owned(),
            owner_slot,
            facing: None,
            samples: VecDeque::from([(1, Pos { x: 0.0, y: 0.0 })]),
        }
    }

    pub(crate) fn resolved_unit(
        id: &str,
        movement: Option<MovementDef>,
    ) -> turts_mod_api::ResolvedUnit {
        turts_mod_api::ResolvedUnit {
            upkeep: Vec::new(),
            powered_by: None,
            terrain_class: None,
            terrain_cargo: None,
            terrain_foundation: None,
            terrain_tools: vec![],
            vision: None,
            consumes: Vec::new(),
            income: None,
            provides: Vec::new(),

            acquire: None,
            armour: None,
            constructor: None,
            repairer: None,
            placement: None,
            build_area: None,
            id: ContentId::parse(id).unwrap(),
            name: "Scout".into(),
            footprint: Footprint::Circle { radius: 1.0 },
            movement,
            inventory: None,
            gatherer: None,
            drop_off: None,
            producer: None,
            output_inventory: None,
            extractor: None,
            conveyor: None,
            inserter: None,
            machine: None,
            research: None,
            health: None,
            weapon: None,
            removal: None,
            field: None,
        }
    }

    fn refunds() -> CancelRefunds {
        CancelRefunds {
            queued: RefundRatio {
                numerator: 1,
                denominator: 1,
            },
            running: RefundRatio {
                numerator: 1,
                denominator: 1,
            },
            output_blocked: RefundRatio {
                numerator: 1,
                denominator: 1,
            },
            destroyed: turts_mod_api::RefundRatio::ZERO,
        }
    }

    #[test]
    fn selection_units_preserve_each_unit_and_count_by_type() {
        let mut replica = Replica::new(20);
        replica.units = HashMap::from([
            (7, unit("muster:scout", 1)),
            (8, unit("muster:scout", 1)),
            (9, unit("muster:worker", 1)),
        ]);
        replica.healths = vec![
            HealthRecord {
                unit: UnitId(7),
                current: 17,
                max: 17,
            },
            HealthRecord {
                unit: UnitId(8),
                current: 13,
                max: 13,
            },
        ];
        let mut content = ClientContent::default();
        content.catalog.units.clear();
        let interface = InterfaceDef {
            id: "ui".into(),
            root: vec![],
            tooltip_style: turts_mod_api::TooltipStyle {
                background: "#000".into(),
                colour: "#fff".into(),
                font: None,
                size: 12,
            },
            cursors: BTreeMap::new(),
            camera: turts_mod_api::CameraDef {
                pitch: 1.0,
                yaw: 0.0,
                field_of_view: 1.0,
                minimum: 1.0,
                maximum: 2.0,
                start: CameraStart::MapCentre,
                height: 1.0,
                margin: 0.0,
                pan_speed: 1.0,
                edge_band: false,
            },
            light: None,
            slot_colours: vec![],
            world: turts_mod_api::WorldStyle {
                ground: "#000".into(),
                grid: "#000".into(),
                selection: "#000".into(),
                health: "#000".into(),
                range: "#000".into(),
                show_range: false,
                tooltip: WorldTooltipStyle {
                    background: "#000".into(),
                    colour: "#fff".into(),
                    font: None,
                    size: 12,
                },
                health_bar: WorldHealthBarStyle {
                    width: 1,
                    height: 1,
                    background: "#000".into(),
                    health: "#fff".into(),
                    scale_to_footprint: false,
                },
                placement: None,
                build_area_ring: None,
                gap_ring: None,
                progress_bar: None,
                cargo_bar: None,
                rally: None,
                float_text: None,
                unit_labels: None,
                owner_marker: None,
            },
            alerts: vec![],
            reasons: BTreeMap::new(),
            units: BTreeMap::from([
                (
                    "muster:scout".into(),
                    UnitPresentation {
                        icon: Some("scout.png".into()),
                        portrait: None,
                        responses: BTreeMap::new(),
                        role: None,
                    },
                ),
                (
                    "muster:worker".into(),
                    UnitPresentation {
                        icon: Some("worker.png".into()),
                        portrait: None,
                        responses: BTreeMap::new(),
                        role: None,
                    },
                ),
            ]),
            selection_priority: vec![],
            guide: vec![],
            hints: Vec::new(),
            hint_fallback: None,
            start_selection: None,
            states: Default::default(),
            effects_voices: None,
            audible_range: None,
            alert_sound_gap_secs: None,
            music: None,
            ui_sounds: None,
            notice_secs: None,
            alert_row_secs: None,
            guide_open_at_start: None,
        };
        let selection = [7, 8, 9];
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let ctx = SourceContext {
            binding_labels: None,
            interface: Some(&interface),
            ..context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            )
        };
        let rows = read_source(&Source::SelectionUnits, ctx).items;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].get(ItemField::Count), Some(&serde_json::json!(2)));
        assert_eq!(rows[1].get(ItemField::Health), Some(&serde_json::json!(13)));
        assert_eq!(rows[2].get(ItemField::Count), Some(&serde_json::json!(1)));
        assert_eq!(
            rows[0].get(ItemField::Icon),
            Some(&serde_json::json!("ui:scout.png"))
        );
        assert_eq!(
            rows[1].get(ItemField::Action),
            Some(&serde_json::json!({"kind":"select","unit":8}))
        );
    }

    #[test]
    fn balance_source_has_no_rows_when_replica_has_no_balances() {
        let replica = Replica::new(20);
        let content = ClientContent::default();
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let ctx = context(
            &replica,
            &content,
            &[],
            &groups,
            &alerts,
            &bindings,
            &input,
            &guide,
        );
        let balance_rows = read_source(&Source::Balances, ctx);
        assert!(balance_rows.scalar.is_none());
        assert!(balance_rows.items.is_empty());
    }

    #[test]
    fn duplicate_costs_use_the_correct_source_and_subtract_reserved_stock() {
        let mut replica = Replica::new(20);
        replica.economy.balances.push(BalanceState {
            resource: "muster:ore".into(),
            on_hand: 40,
            reserved: 6,
        });
        let content = ClientContent::default();
        let selection = [];
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let ctx = context(
            &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
        );
        let costs = [
            turts_mod_api::ResolvedCost {
                resource: ContentId::parse("muster:ore").unwrap(),
                amount: 20,
                source: CostSource::SlotBalance,
            },
            turts_mod_api::ResolvedCost {
                resource: ContentId::parse("muster:ore").unwrap(),
                amount: 15,
                source: CostSource::SlotBalance,
            },
        ];
        assert!(!costs_affordable(ctx, 7, &costs));
        assert_eq!(
            affordability_reason(ctx, 7, &costs),
            "Needs 35 muster:ore (34/35)"
        );
        let wrong_source = [turts_mod_api::ResolvedCost {
            resource: ContentId::parse("muster:ore").unwrap(),
            amount: 1,
            source: CostSource::ProducerInventory,
        }];
        assert!(!costs_affordable(ctx, 7, &wrong_source));
    }

    #[test]
    fn format_arguments_are_substituted_once_with_item_context() {
        let replica = Replica::new(20);
        let content = ClientContent::default();
        let selection = [];
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let ctx = context(
            &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
        );
        let row = ItemData {
            fields: vec![(ItemField::Name, serde_json::json!("Scout"))],
            ..Default::default()
        };
        let formatted = read_value_for_item(
            &Value::Format(
                "{0} {1}".into(),
                vec![Value::Item(ItemField::Name), Value::Literal("{0}".into())],
            ),
            ctx,
            Some(&row),
        );
        assert_eq!(formatted, serde_json::json!("Scout {0}"));
    }

    #[test]
    fn guide_value_is_authored_readable_text_while_guide_source_stays_structured() {
        let replica = Replica::new(20);
        let content = ClientContent::default();
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = vec![
            GuidePage {
                id: "controls".into(),
                title: "Controls".into(),
                body: "Press F1 to open this guide.".into(),
                widgets: vec![],
                visible: vec![],
            },
            GuidePage {
                id: "orders".into(),
                title: "Orders".into(),
                body: "Select a unit first.".into(),
                widgets: vec![],
                visible: vec![],
            },
        ];
        let ctx = context(
            &replica,
            &content,
            &[],
            &groups,
            &alerts,
            &bindings,
            &input,
            &guide,
        );
        assert_eq!(
            read_value(&Value::Guide, ctx),
            serde_json::json!(
                "Controls\nPress F1 to open this guide.\nOrders\nSelect a unit first."
            )
        );
        let rows = read_source(&Source::Guide, ctx).items;
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].get(ItemField::Name),
            Some(&serde_json::json!("Controls"))
        );
        assert_eq!(
            rows[0].get(ItemField::Body),
            Some(&serde_json::json!("Press F1 to open this guide."))
        );
    }

    /// API 0.2.31. Research of the own slot changes the values that the selection panel reads, marks
    /// them with `PrimaryUpgraded`, and leaves a unit of another slot at its base values. Red when a value is
    /// read from the definition, when the marker is missing, or when the research of the own slot shows on a
    /// foreign unit.
    #[test]
    fn research_changes_the_selection_panel_values_and_marks_them_upgraded() {
        use turts_mod_api::{HealthDef, ResolvedEffect, StatKind, StatOp, VisionDef};
        let mut replica = Replica::new(20);
        replica.units.insert(3, unit("rsch:rifle", 1));
        replica.units.insert(4, unit("rsch:rifle", 2));
        replica.research.push(turts_net_protocol::ResearchRecord {
            armour_order: vec![],
            slot: turts_net_protocol::SlotId(1),
            completed: vec!["rsch:boots".into()],
        });
        let mut content = ClientContent::default();
        let mut rifle = resolved_unit("rsch:rifle", Some(MovementDef::ground(4.0)));
        rifle.health = Some(HealthDef { max: 100 });
        rifle.vision = Some(VisionDef {
            radius: 12.0,
            survey: None,
        });
        rifle.build_area = Some(8.0);
        content.catalog.units.insert(rifle.id.clone(), rifle);
        let effect = |stat, op| ResolvedEffect::StatModifier {
            stat,
            unit: ContentId::parse("rsch:rifle").unwrap(),
            recipe: None,
            resource: None,
            op,
        };
        content.catalog.technologies.insert(
            ContentId::parse("rsch:boots").unwrap(),
            ResolvedTechnology {
                id: ContentId::parse("rsch:boots").unwrap(),
                name: "Boots".into(),
                prerequisites: vec![],
                duration_ms: 1000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
                effects: vec![
                    effect(StatKind::MoveSpeed, StatOp::Percent(25)),
                    effect(StatKind::MaxHealth, StatOp::Add(20)),
                    effect(StatKind::SightRadius, StatOp::Add(4000)),
                    effect(StatKind::BuildRadius, StatOp::Add(10_000)),
                ],
            },
        );
        let (groups, bindings, alerts, guide) = (BTreeMap::new(), BTreeMap::new(), [], []);
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let read = |selected: u32, field: PrimaryField| {
            let selection = [selected];
            let ctx = context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            );
            (
                read_primary(field, ctx),
                unit_hud::predicate_primary_upgraded(field, &ctx),
            )
        };
        assert_eq!(read(3, PrimaryField::Speed), (serde_json::json!(5.0), true));
        assert_eq!(
            read(3, PrimaryField::MaxHealth),
            (serde_json::json!(120), true)
        );
        assert_eq!(
            read(3, PrimaryField::Sight),
            (serde_json::json!(16.0), true)
        );
        assert_eq!(
            read(3, PrimaryField::BuildRadius),
            (serde_json::json!(18.0), true)
        );
        // The technology does not change the range: the value is the base and it has no marker.
        assert!(!read(3, PrimaryField::Range).1);
        // A unit of another slot with no health record: the base health, no marker, and no value for the new fields.
        assert_eq!(
            read(4, PrimaryField::MaxHealth),
            (serde_json::json!(100), false)
        );
        assert_eq!(
            read(4, PrimaryField::Speed),
            (serde_json::Value::Null, false)
        );
    }

    /// Protocol 16. The selection panel shows the maximum health that the server sent for a unit of another
    /// slot (its owner has researched +50 %), not the base maximum. Red when the panel reads the definition
    /// for a foreign unit.
    #[test]
    fn the_selection_panel_shows_the_sent_maximum_health_of_a_foreign_unit() {
        use turts_mod_api::HealthDef;
        let mut replica = Replica::new(20);
        replica.units.insert(4, unit("rsch:rifle", 2));
        replica.healths = vec![HealthRecord {
            unit: UnitId(4),
            current: 120,
            max: 150,
        }];
        let mut content = ClientContent::default();
        let mut rifle = resolved_unit("rsch:rifle", Some(MovementDef::ground(4.0)));
        rifle.health = Some(HealthDef { max: 100 });
        content.catalog.units.insert(rifle.id.clone(), rifle);
        let (groups, bindings, alerts, guide) = (BTreeMap::new(), BTreeMap::new(), [], []);
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let selection = [4];
        let ctx = context(
            &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
        );
        assert_eq!(
            read_primary(PrimaryField::MaxHealth, ctx),
            serde_json::json!(150)
        );
        assert_eq!(
            read_primary(PrimaryField::Health, ctx),
            serde_json::json!(120)
        );
    }

    /// API 0.2.31. The build menu shows the cost and the time that the server will use, and the word
    /// `Upgraded` on a row that research changed. Red when the row shows the recipe as it is written.
    #[test]
    fn build_menu_shows_the_researched_cost_and_time_with_a_marker() {
        use turts_mod_api::{ResolvedCost, ResolvedEffect, StatKind, StatOp};
        let mut replica = Replica::new(20);
        replica.units.insert(6, unit("rsch:barracks", 1));
        replica.economy.balances.push(BalanceState {
            resource: "rsch:metal".into(),
            on_hand: 500,
            reserved: 0,
        });
        replica.research.push(turts_net_protocol::ResearchRecord {
            armour_order: vec![],
            slot: turts_net_protocol::SlotId(1),
            completed: vec!["rsch:bulk".into()],
        });
        let recipe_id = ContentId::parse("rsch:train").unwrap();
        let barracks_id = ContentId::parse("rsch:barracks").unwrap();
        let mut content = ClientContent::default();
        let mut barracks = resolved_unit("rsch:barracks", None);
        barracks.producer = Some(turts_mod_api::ResolvedProducer {
            when_short: Vec::new(),
            recipes: vec![recipe_id.clone()],
            queue_capacity: 3,
            spawn_offsets: vec![],
        });
        content.catalog.units.insert(barracks_id.clone(), barracks);
        let metal = ContentId::parse("rsch:metal").unwrap();
        content.catalog.production.insert(
            recipe_id.clone(),
            ResolvedProduction {
                requires: vec![],
                id: recipe_id.clone(),
                name: "Train".into(),
                output_unit: ContentId::parse("rsch:rifle").unwrap(),
                duration_ms: 6_000,
                costs: vec![ResolvedCost {
                    resource: metal.clone(),
                    amount: 50,
                    source: CostSource::SlotBalance,
                }],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
            },
        );
        content.catalog.resources.insert(
            metal.clone(),
            turts_mod_api::ResourceDef {
                id: "metal".into(),
                name: "Metal".into(),
                unit_name: "metal".into(),
                kind: turts_mod_api::ResourceKind::Balance,
            },
        );
        let bulk = ContentId::parse("rsch:bulk").unwrap();
        content.catalog.technologies.insert(
            bulk.clone(),
            ResolvedTechnology {
                id: bulk,
                name: "Bulk".into(),
                prerequisites: vec![],
                duration_ms: 1000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
                effects: vec![
                    ResolvedEffect::StatModifier {
                        stat: StatKind::RecipeCost,
                        unit: barracks_id.clone(),
                        recipe: None,
                        resource: None,
                        op: StatOp::Percent(-20),
                    },
                    ResolvedEffect::StatModifier {
                        stat: StatKind::ProductionTime,
                        unit: barracks_id,
                        recipe: Some(recipe_id),
                        resource: None,
                        op: StatOp::Percent(-50),
                    },
                ],
            },
        );
        let selection = [6];
        let (groups, bindings, alerts, guide) = (BTreeMap::new(), BTreeMap::new(), [], []);
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let rows = read_source(
            &Source::BuildMenu,
            context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            ),
        )
        .items;
        assert_eq!(
            rows[0].get(ItemField::Cost),
            Some(&serde_json::json!("40 Metal"))
        );
        assert_eq!(rows[0].get(ItemField::Time), Some(&serde_json::json!(3.0)));
        assert_eq!(
            rows[0].get(ItemField::Upgraded),
            Some(&serde_json::json!("Upgraded"))
        );
        // With no research the row is as written and the marker is empty.
        replica.research.clear();
        let rows = read_source(
            &Source::BuildMenu,
            context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            ),
        )
        .items;
        assert_eq!(
            rows[0].get(ItemField::Cost),
            Some(&serde_json::json!("50 Metal"))
        );
        assert_eq!(rows[0].get(ItemField::Time), Some(&serde_json::json!(6.0)));
        assert_eq!(
            rows[0].get(ItemField::Upgraded),
            Some(&serde_json::json!(""))
        );
    }

    /// API 0.2.31. A guide page with a `visible` list shows only while the list holds, so each lobby
    /// choice gets its own first steps. Red when the list is ignored: both pages show.
    #[test]
    fn a_guide_page_with_a_visible_list_shows_only_for_its_lobby_choice() {
        let mut replica = Replica::new(20);
        replica.set_context(crate::replica::ReplicaContext::new(
            ClientContent {
                lobby_options: vec![turts_mod_api::LobbyOptionDef {
                    key: "style".into(),
                    label: "Style".into(),
                    choices: ["economy", "army"]
                        .map(|key| turts_mod_api::OptionChoiceDef {
                            key: key.into(),
                            label: key.into(),
                        })
                        .to_vec(),
                    default: "economy".into(),
                    distinct: false,
                }],
                ..Default::default()
            },
            1,
        ));
        replica.set_slot_options(vec![1]);
        let page = |id: &str, is: &str| GuidePage {
            id: id.into(),
            title: id.into(),
            body: format!("steps {id}"),
            widgets: vec![],
            visible: vec![turts_mod_api::Predicate::SlotOption {
                option: "style".into(),
                is: is.into(),
            }],
        };
        let guide = vec![
            GuidePage {
                id: "all".into(),
                title: "All".into(),
                body: "for everyone".into(),
                widgets: vec![],
                visible: vec![],
            },
            page("economy", "economy"),
            page("army", "army"),
        ];
        let content = ClientContent::default();
        let (groups, bindings, alerts) = (BTreeMap::new(), BTreeMap::new(), []);
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let ctx = context(
            &replica,
            &content,
            &[],
            &groups,
            &alerts,
            &bindings,
            &input,
            &guide,
        );
        let rows = read_source(&Source::Guide, ctx).items;
        let titles: Vec<_> = rows
            .iter()
            .filter_map(|row| row.get(ItemField::Title).and_then(|v| v.as_str()))
            .collect();
        assert_eq!(titles, ["All", "army"], "choice 1 is army");
        assert_eq!(
            read_value(&Value::Guide, ctx),
            serde_json::json!("All\nfor everyone\narmy\nsteps army")
        );
    }

    #[test]
    fn foreign_selection_exposes_public_identity_without_owner_data_or_controls() {
        let mut replica = Replica::new(20);
        replica.units.insert(3, unit("muster:scout", 2));
        replica
            .economy
            .inventories
            .push(turts_net_protocol::InventoryState {
                unit: UnitId(3),
                port: turts_net_protocol::InventoryPort::Main,
                items: vec![BalanceState {
                    resource: "muster:ore".into(),
                    on_hand: 99,
                    reserved: 0,
                }],
            });
        let mut content = ClientContent::default();
        let mut scout = resolved_unit("muster:scout", Some(MovementDef::ground(1.0)));
        scout.name = "Public Scout".into();
        content.catalog.units.insert(scout.id.clone(), scout);
        let selection = [3];
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let ctx = context(
            &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
        );
        assert_eq!(
            read_primary(PrimaryField::Name, ctx),
            serde_json::json!("Public Scout")
        );
        assert_eq!(read_primary(PrimaryField::Owner, ctx), serde_json::json!(2));
        assert_eq!(
            read_primary(PrimaryField::Inventory, ctx),
            serde_json::Value::Null
        );
        assert_eq!(
            read_primary(PrimaryField::Ammo, ctx),
            serde_json::Value::Null
        );
        assert!(
            read_source(&Source::CommandCard, ctx).items.is_empty(),
            "foreign inspection exposes no authored owner controls"
        );
    }

    #[test]
    fn selected_inventory_value_reports_both_ports_and_each_authored_capacity() {
        let mut replica = Replica::new(20);
        replica.units.insert(3, unit("muster:press", 1));
        replica.economy.inventories = vec![
            turts_net_protocol::InventoryState {
                unit: UnitId(3),
                port: turts_net_protocol::InventoryPort::Output,
                items: vec![BalanceState {
                    resource: "muster:shell".into(),
                    on_hand: 3,
                    reserved: 1,
                }],
            },
            turts_net_protocol::InventoryState {
                unit: UnitId(3),
                port: turts_net_protocol::InventoryPort::Main,
                items: vec![BalanceState {
                    resource: "muster:ore".into(),
                    on_hand: 5,
                    reserved: 2,
                }],
            },
        ];
        let mut content = ClientContent::default();
        let mut press = resolved_unit("muster:press", None);
        press.inventory = Some(turts_mod_api::ResolvedInventory {
            capacity: 12,
            accepts: vec![],
        });
        press.output_inventory = Some(turts_mod_api::ResolvedInventory {
            capacity: 7,
            accepts: vec![],
        });
        content.catalog.units.insert(press.id.clone(), press);
        let selection = [3];
        let groups = BTreeMap::new();
        let alerts = [];
        let bindings = BTreeMap::new();
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let ctx = context(
            &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
        );
        let rows = read_primary(PrimaryField::Inventory, ctx);
        assert_eq!(
            rows,
            serde_json::json!([
                {"port":"Main","name":"muster:ore","count":3,"on_hand":5,"reserved":2,"capacity":12},
                {"port":"Output","name":"muster:shell","count":2,"on_hand":3,"reserved":1,"capacity":7}
            ]),
            "inventory values are keyed by port, never by replica row order"
        );
        assert_eq!(
            display_text_value(&rows),
            "Main: muster:ore 3 available (5 on hand, 2 reserved) (capacity 12)\nOutput: muster:shell 2 available (3 on hand, 1 reserved) (capacity 7)"
        );
        assert_eq!(
            read_value(
                &Value::Format(
                    "{0}".into(),
                    vec![Value::SelectionPrimary(PrimaryField::Inventory)]
                ),
                ctx,
            ),
            serde_json::json!(
                "Main: muster:ore 3 available (5 on hand, 2 reserved) (capacity 12)\nOutput: muster:shell 2 available (3 on hand, 1 reserved) (capacity 7)"
            )
        );
        assert_eq!(display_text_value(&serde_json::json!([])), "[]");
        assert_eq!(
            display_text_value(&serde_json::json!([{"arbitrary": 1}])),
            "[{\"arbitrary\":1}]"
        );
    }

    #[test]
    fn selected_turret_ammo_distinguishes_known_empty_from_unknown_or_foreign() {
        let mut replica = Replica::new(20);
        replica.units.insert(7, unit("muster:turret", 1));
        replica
            .economy
            .inventories
            .push(turts_net_protocol::InventoryState {
                unit: UnitId(7),
                port: turts_net_protocol::InventoryPort::Main,
                items: vec![],
            });
        let mut content = ClientContent::default();
        let mut turret = resolved_unit("muster:turret", None);
        turret.weapon = Some(turts_mod_api::ResolvedWeapon {
            when_short: Vec::new(),

            bonus: Vec::new(),
            damage_type: None,
            range: 8.0,
            range_mode: turts_mod_api::WeaponRangeMode::Centre,
            cooldown_ms: 1000,
            damage: 10,
            ammo: Some(turts_mod_api::ResolvedAmmo {
                item: turts_mod_api::ContentId::parse("muster:shell").expect("content id"),
                per_shot: 1,
            }),
            targets: turts_mod_api::TargetFilter::new(turts_mod_api::SlotRelation::Other),
            convert: None,
            on_hit: Vec::new(),
        });
        content.catalog.units.insert(turret.id.clone(), turret);
        let selection = [7];
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let ctx = context(
            &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
        );
        assert_eq!(read_primary(PrimaryField::Ammo, ctx), serde_json::json!(0));

        replica.economy.inventories.clear();
        let unknown_inventory = context(
            &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
        );
        assert_eq!(
            read_primary(PrimaryField::Ammo, unknown_inventory),
            serde_json::Value::Null,
            "missing main inventory must remain unknown, not fabricated as zero"
        );

        replica
            .economy
            .inventories
            .push(turts_net_protocol::InventoryState {
                unit: UnitId(7),
                port: turts_net_protocol::InventoryPort::Main,
                items: vec![],
            });
        replica.units.get_mut(&7).unwrap().owner_slot = 2;
        let foreign = context(
            &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
        );
        assert_eq!(
            read_primary(PrimaryField::Ammo, foreign),
            serde_json::Value::Null,
            "foreign ammo remains private"
        );
    }

    #[test]
    fn producer_inventory_cost_uses_main_only_independent_of_row_order() {
        let mut replica = Replica::new(20);
        replica.economy.inventories = vec![
            turts_net_protocol::InventoryState {
                unit: UnitId(6),
                port: turts_net_protocol::InventoryPort::Output,
                items: vec![BalanceState {
                    resource: "muster:ore".into(),
                    on_hand: 10,
                    reserved: 0,
                }],
            },
            turts_net_protocol::InventoryState {
                unit: UnitId(6),
                port: turts_net_protocol::InventoryPort::Main,
                items: vec![BalanceState {
                    resource: "muster:ore".into(),
                    on_hand: 0,
                    reserved: 0,
                }],
            },
        ];
        let content = ClientContent::default();
        let groups = BTreeMap::new();
        let alerts = [];
        let bindings = BTreeMap::new();
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let costs = [turts_mod_api::ResolvedCost {
            resource: ContentId::parse("muster:ore").unwrap(),
            amount: 10,
            source: CostSource::ProducerInventory,
        }];
        let ctx = context(
            &replica,
            &content,
            &[],
            &groups,
            &alerts,
            &bindings,
            &input,
            &guide,
        );
        assert!(!costs_affordable(ctx, 6, &costs));
        replica.economy.inventories.reverse();
        let ctx = context(
            &replica,
            &content,
            &[],
            &groups,
            &alerts,
            &bindings,
            &input,
            &guide,
        );
        assert!(!costs_affordable(ctx, 6, &costs));
        for inventory in &mut replica.economy.inventories {
            inventory.items[0].on_hand =
                if inventory.port == turts_net_protocol::InventoryPort::Main {
                    10
                } else {
                    0
                };
        }
        for _ in 0..2 {
            let ctx = context(
                &replica,
                &content,
                &[],
                &groups,
                &alerts,
                &bindings,
                &input,
                &guide,
            );
            assert!(costs_affordable(ctx, 6, &costs));
            replica.economy.inventories.reverse();
        }
    }

    #[test]
    fn command_card_filters_foreign_only_and_checks_each_units_capability() {
        let mut replica = Replica::new(20);
        replica.units = HashMap::from([(3, unit("muster:scout", 1)), (4, unit("muster:scout", 2))]);
        let mut content = ClientContent::default();
        let scout = ContentId::parse("muster:scout").unwrap();
        content.catalog.units.insert(
            scout.clone(),
            resolved_unit("muster:scout", Some(MovementDef::ground(1.0))),
        );
        let machine_id = ContentId::parse("muster:machine").unwrap();
        let mut machine = resolved_unit("muster:machine", None);
        machine.machine = Some(turts_mod_api::ResolvedMachine {
            recipe: ContentId::parse("muster:recipe").unwrap(),
        });
        content.catalog.units.insert(machine_id, machine);
        let move_id = ContentId::parse("muster:move").unwrap();
        let attack_id = ContentId::parse("muster:attack").unwrap();
        for (id, behaviour) in [(&move_id, Behaviour::Move), (&attack_id, Behaviour::Attack)] {
            content.catalog.orders.insert(
                id.clone(),
                OrderDef {
                    id: id.local.clone(),
                    name: id.local.clone(),
                    behaviour,
                    target: TargetKind::None,
                    fire: None,
                    engage: None,
                    icon: format!("{}_icon", id.local),
                    hotkey: "command".into(),
                    cursor: None,
                    card: Some(CardCell {
                        row: 0,
                        column: if id == &move_id { 0 } else { 1 },
                    }),
                    units: vec!["muster:scout".into()],
                    description: String::new(),
                },
            );
        }
        let attack_point_id = ContentId::parse("muster:attack_point").unwrap();
        content.catalog.orders.insert(
            attack_point_id.clone(),
            OrderDef {
                id: attack_point_id.local.clone(),
                name: "Attack point".into(),
                behaviour: Behaviour::Attack,
                target: TargetKind::Point,
                fire: None,
                engage: None,
                icon: "attack_point".into(),
                hotkey: "attack_point".into(),
                cursor: None,
                card: Some(CardCell { row: 1, column: 0 }),
                units: vec!["muster:scout".into()],
                description: String::new(),
            },
        );
        let cancel_machine_id = ContentId::parse("muster:cancel_machine").unwrap();
        content.catalog.orders.insert(
            cancel_machine_id.clone(),
            OrderDef {
                id: cancel_machine_id.local.clone(),
                name: "Cancel machine".into(),
                behaviour: Behaviour::CancelProduction,
                target: TargetKind::Job,
                fire: None,
                engage: None,
                icon: "cancel_machine".into(),
                hotkey: "cancel_machine".into(),
                cursor: None,
                card: Some(CardCell { row: 1, column: 1 }),
                units: vec!["muster:machine".into()],
                description: String::new(),
            },
        );
        let own_selection = [3];
        let foreign_selection = [4];
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let own = read_source(
            &Source::CommandCard,
            context(
                &replica,
                &content,
                &own_selection,
                &groups,
                &alerts,
                &bindings,
                &input,
                &guide,
            ),
        )
        .items;
        assert_eq!(own.len(), 3);
        let move_row = own
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("move")))
            .unwrap();
        let attack_row = own
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("attack")))
            .unwrap();
        assert_eq!(
            move_row.get(ItemField::Enabled),
            Some(&serde_json::json!(true))
        );
        assert_eq!(
            move_row.get(ItemField::Action),
            Some(&serde_json::json!({"kind":"order","id":"muster:move"}))
        );
        assert_eq!(
            attack_row.get(ItemField::Enabled),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            attack_row.get(ItemField::CardCell),
            Some(&serde_json::json!({"row":0,"column":1}))
        );
        let point_attack = own
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Attack point")))
            .unwrap();
        assert_eq!(
            point_attack.get(ItemField::Enabled),
            Some(&serde_json::json!(true)),
            "a point-target attack follows its movement capability"
        );
        let point_or_unit = OrderDef {
            target: TargetKind::PointOrUnit,
            ..content.catalog.orders[&attack_point_id].clone()
        };
        let unit_attack = OrderDef {
            target: TargetKind::Unit,
            ..content.catalog.orders[&attack_point_id].clone()
        };
        let mobile = &content.catalog.units[&scout];
        assert!(capability_matches(&point_or_unit, mobile));
        assert!(!capability_matches(&unit_attack, mobile));
        let mut static_weapon = mobile.clone();
        static_weapon.movement = None;
        static_weapon.weapon = Some(turts_mod_api::ResolvedWeapon {
            when_short: Vec::new(),

            bonus: Vec::new(),
            damage_type: None,
            range: 5.0,
            range_mode: turts_mod_api::WeaponRangeMode::Centre,
            cooldown_ms: 1000,
            damage: 1,
            ammo: None,
            targets: turts_mod_api::TargetFilter::new(turts_mod_api::SlotRelation::Other),
            convert: None,
            on_hit: Vec::new(),
        });
        assert!(!capability_matches(
            &content.catalog.orders[&attack_point_id],
            &static_weapon
        ));
        assert!(!capability_matches(&unit_attack, mobile));
        assert!(capability_matches(&unit_attack, &static_weapon));
        assert!(capability_matches(&point_or_unit, &static_weapon));
        let machine_selection = [5];
        replica.units.insert(5, unit("muster:machine", 1));
        let machine_rows = read_source(
            &Source::CommandCard,
            context(
                &replica,
                &content,
                &machine_selection,
                &groups,
                &alerts,
                &bindings,
                &input,
                &guide,
            ),
        )
        .items;
        let cancel_machine = machine_rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Cancel machine")))
            .unwrap();
        assert_eq!(
            cancel_machine.get(ItemField::Enabled),
            Some(&serde_json::json!(true)),
            "a machine can cancel its own queued recipe job"
        );
        assert_eq!(
            read_source(
                &Source::CommandCard,
                context(
                    &replica,
                    &content,
                    &foreign_selection,
                    &groups,
                    &alerts,
                    &bindings,
                    &input,
                    &guide
                )
            )
            .items
            .len(),
            0
        );
    }

    /// HUD4, defect 3. The card of a finished building has no "cancel the site" button; the card of a
    /// site has it; a site takes no other order but a rally; the cancel of an empty queue is dim with
    /// its reason. Red when the cancel-site button shows on a finished building (the capability
    /// rule alone looks at the unit type: both a site and a finished building have a placement).
    #[test]
    fn the_card_hides_an_order_that_cannot_apply_to_a_unit_in_its_present_state() {
        use turts_net_protocol::{SlotId, Snapshot, UnitSnapshot};
        let order = |name: &str, behaviour, target, column: u8, units: &[&str]| OrderDef {
            id: name.into(),
            name: name.into(),
            behaviour,
            target,
            fire: None,
            engage: None,
            icon: format!("{name}_icon"),
            hotkey: name.into(),
            cursor: None,
            card: Some(CardCell { row: 0, column }),
            units: units.iter().map(|unit| (*unit).to_owned()).collect(),
            description: String::new(),
        };
        let mut content = ClientContent::default();
        let placement = turts_mod_api::SitePlacementDef {
            gap: 0.0,
            node_clearance: 0.0,
            in_build_area: false,
            site_health: turts_mod_api::RefundRatio::one(),
        };
        let mut turret = resolved_unit("muster:turret", None);
        turret.placement = Some(placement);
        let mut barracks = resolved_unit("muster:barracks", None);
        barracks.placement = Some(placement);
        barracks.producer = Some(turts_mod_api::ResolvedProducer {
            when_short: Vec::new(),
            recipes: Vec::new(),
            queue_capacity: 3,
            spawn_offsets: vec![],
        });
        for definition in [turret, barracks] {
            content
                .catalog
                .units
                .insert(definition.id.clone(), definition);
        }
        for definition in [
            order(
                "cancel_site",
                Behaviour::CancelConstruction,
                TargetKind::None,
                0,
                &["muster:turret", "muster:barracks"],
            ),
            order(
                "cancel",
                Behaviour::CancelProduction,
                TargetKind::Job,
                1,
                &["muster:barracks"],
            ),
            order(
                "rally",
                Behaviour::SetRally,
                TargetKind::Point,
                2,
                &["muster:barracks"],
            ),
        ] {
            content.catalog.orders.insert(
                ContentId::parse(&format!("muster:{}", definition.id)).unwrap(),
                definition,
            );
        }
        let mut replica = Replica::new(20);
        replica.set_context(crate::replica::ReplicaContext::new(content.clone(), 1));
        let unit_row = |id: u32, content_id: &str, site: bool| UnitSnapshot {
            unit_id: UnitId(id),
            content_id: content_id.into(),
            owner_slot: SlotId(1),
            facing: None,
            pos: Pos {
                x: id as f32,
                y: 0.0,
            },
            site,
        };
        let snapshot = Snapshot {
            tick: 2,
            units: vec![
                unit_row(10, "muster:turret", false),
                unit_row(11, "muster:turret", true),
                unit_row(12, "muster:barracks", false),
                unit_row(13, "muster:barracks", true),
            ],
            ..Default::default()
        };
        assert_eq!(
            replica.apply_snapshot(&snapshot, bevy::platform::time::Instant::now()),
            crate::replica::SnapshotOutcome::Applied { replayed: 0 }
        );
        assert!(replica.is_site(11) && replica.is_site(13) && !replica.is_site(10));
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        // The names of the rows, and whether each is enabled, for a selection.
        let card = |replica: &Replica, selection: &[u32]| -> Vec<(String, bool, String)> {
            read_source(
                &Source::CommandCard,
                context(
                    replica, &content, selection, &groups, &alerts, &bindings, &input, &guide,
                ),
            )
            .items
            .iter()
            .map(|row| {
                (
                    row.get(ItemField::Name)
                        .and_then(|name| name.as_str())
                        .unwrap()
                        .to_owned(),
                    row.get(ItemField::Enabled) == Some(&serde_json::json!(true)),
                    row.get(ItemField::Reason)
                        .and_then(|reason| reason.as_str())
                        .unwrap()
                        .to_owned(),
                )
            })
            .collect()
        };
        let names = |rows: &[(String, bool, String)]| {
            rows.iter().map(|row| row.0.clone()).collect::<Vec<_>>()
        };
        // A finished turret: nothing can apply (no cancel of a site), so the card is empty.
        assert!(
            card(&replica, &[10]).is_empty(),
            "no cancel-site on a finished turret"
        );
        // A turret site: the cancel, enabled.
        assert_eq!(
            card(&replica, &[11]),
            vec![("cancel_site".into(), true, String::new())]
        );
        // A finished barracks: its cancel of production is dim (empty queue) with the reason; the
        // rally is on; there is no cancel-site.
        let finished = card(&replica, &[12]);
        assert_eq!(names(&finished), ["cancel", "rally"]);
        assert_eq!(
            finished[0],
            (
                "cancel".into(),
                false,
                "There is nothing queued to cancel.".into()
            )
        );
        assert!(finished[1].1);
        // A site of a barracks: the cancel-site and the rally (the server takes a rally on a site);
        // the cancel of production can never apply to it, so it is not on the card.
        assert_eq!(
            card(&replica, &[13]),
            vec![
                ("cancel_site".into(), true, String::new()),
                ("rally".into(), true, String::new())
            ]
        );
        // A queued job turns the cancel of production on.
        replica.economy.queues.push(QueueState {
            producer: UnitId(12),
            enabled: true,
            jobs: vec![turts_net_protocol::JobState {
                id: JobId(1),
                recipe: "muster:unit".into(),
                stage: JobStage::Queued,
                duration_ticks: 10,
                charged: vec![],
                reserved: vec![],
            }],
        });
        assert_eq!(
            card(&replica, &[12])[0],
            ("cancel".into(), true, String::new())
        );
        // A mixed selection (a site and a finished barracks): each order that one unit can take.
        let mixed = card(&replica, &[12, 13]);
        assert_eq!(names(&mixed), ["cancel_site", "cancel", "rally"]);
        assert!(mixed.iter().all(|row| row.1));
    }

    #[test]
    fn bindings_show_effective_defaults_and_readable_runtime_keys() {
        let replica = Replica::new(20);
        let content = ClientContent::default();
        let selection = [];
        let groups = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let runtime = BTreeMap::from([(
            "group_assign_1".into(),
            vec![Binding::Key {
                code: "KeyM".into(),
                mods: vec![turts_mod_api::Mod::Ctrl],
            }],
        )]);
        let guide = [];
        let rows = read_source(
            &Source::Bindings,
            context(
                &replica, &content, &selection, &groups, &alerts, &runtime, &input, &guide,
            ),
        )
        .items;
        let assignment = rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Assign group 1")))
            .unwrap();
        assert_eq!(
            assignment.get(ItemField::Title),
            Some(&serde_json::json!("Ctrl+M"))
        );
        let select = rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Select")))
            .unwrap();
        assert_eq!(
            select.get(ItemField::Title),
            Some(&serde_json::json!("Left click"))
        );
    }

    #[test]
    fn binding_rows_use_layout_letters_for_display_and_keep_the_physical_code() {
        let replica = Replica::new(20);
        let content = ClientContent::default();
        let selection = [];
        let groups = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let runtime = BTreeMap::from([(
            "group_assign_1".into(),
            vec![
                Binding::Key {
                    code: "KeyA".into(),
                    mods: vec![turts_mod_api::Mod::Ctrl],
                },
                Binding::Key {
                    code: "ArrowLeft".into(),
                    mods: vec![],
                },
                Binding::Key {
                    code: "Space".into(),
                    mods: vec![],
                },
            ],
        )]);
        let guide = [];
        let labels = crate::client_shell::BindingLabels::from_layout_entries([
            ("KeyA".into(), "q".into()),
            ("Space".into(), " ".into()),
        ]);
        let localized_context = SourceContext {
            binding_labels: Some(&labels),
            ..context(
                &replica, &content, &selection, &groups, &alerts, &runtime, &input, &guide,
            )
        };
        let rows = read_source(&Source::Bindings, localized_context).items;
        let assignment = rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Assign group 1")))
            .unwrap();
        assert_eq!(
            assignment.get(ItemField::Title),
            Some(&serde_json::json!("Ctrl+Q, Left, Space"))
        );
        assert_eq!(
            runtime["group_assign_1"][0],
            Binding::Key {
                code: "KeyA".into(),
                mods: vec![turts_mod_api::Mod::Ctrl],
            },
            "layout labels affect presentation only; dispatch remains bound to KeyA"
        );
        let fallback = context(
            &replica, &content, &selection, &groups, &alerts, &runtime, &input, &guide,
        );
        let fallback_rows = read_source(&Source::Bindings, fallback).items;
        let fallback_assignment = fallback_rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Assign group 1")))
            .unwrap();
        assert_eq!(
            fallback_assignment.get(ItemField::Title),
            Some(&serde_json::json!("Ctrl+A, Left, Space"))
        );
        let empty_labels = crate::client_shell::BindingLabels::from_layout_entries([
            ("KeyA".into(), String::new()),
            ("Space".into(), "\t".into()),
        ]);
        let empty_context = SourceContext {
            binding_labels: Some(&empty_labels),
            ..context(
                &replica, &content, &selection, &groups, &alerts, &runtime, &input, &guide,
            )
        };
        let empty_rows = read_source(&Source::Bindings, empty_context).items;
        let empty_assignment = empty_rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Assign group 1")))
            .unwrap();
        assert_eq!(
            empty_assignment.get(ItemField::Title),
            Some(&serde_json::json!("Ctrl+A, Left, Space")),
            "empty or whitespace LayoutMap values fall back to renderable US labels"
        );
    }

    /// A refusal `prerequisites_missing` names the missing building or research, from the content of
    /// the refused order and the replica. Red when `missing_prerequisite_name` returns `None` for a
    /// recipe whose building is missing (the notice then says "Needs" with no name), or when it counts a
    /// building of another slot, or a site that is not finished.
    #[test]
    fn a_refusal_names_the_missing_building_or_research() {
        let recipe_id = ContentId::parse("muster:scout_recipe").unwrap();
        let armory_id = ContentId::parse("muster:armory").unwrap();
        let tier_one = ContentId::parse("muster:tier_one").unwrap();
        let tier_two = ContentId::parse("muster:tier_two").unwrap();
        let mut content = ClientContent::default();
        let mut armory = resolved_unit("muster:armory", None);
        armory.name = "Armory".into();
        content.catalog.units.insert(armory_id.clone(), armory);
        content.catalog.production.insert(
            recipe_id.clone(),
            ResolvedProduction {
                requires: vec![armory_id],
                id: recipe_id,
                name: "Scout".into(),
                output_unit: ContentId::parse("muster:scout").unwrap(),
                duration_ms: 4_000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
            },
        );
        for (id, name, prerequisites) in [
            (&tier_one, "Tier one", vec![]),
            (&tier_two, "Tier two", vec![tier_one.clone()]),
        ] {
            content.catalog.technologies.insert(
                id.clone(),
                turts_mod_api::ResolvedTechnology {
                    id: id.clone(),
                    name: name.into(),
                    prerequisites,
                    duration_ms: 1_000,
                    costs: vec![],
                    payment: PaymentPolicy::ChargeOnQueue,
                    cancel_refunds: refunds(),
                    effects: vec![],
                },
            );
        }
        let name = |replica: &Replica, content_id: &str| {
            missing_prerequisite_name(&content.catalog, replica, 1, content_id)
        };
        let mut replica = Replica::new(20);
        assert_eq!(
            name(&replica, "muster:scout_recipe").as_deref(),
            Some("Armory")
        );
        // A building of another slot does not count.
        replica.units.insert(9, unit("muster:armory", 2));
        assert_eq!(
            name(&replica, "muster:scout_recipe").as_deref(),
            Some("Armory")
        );
        replica.units.insert(10, unit("muster:armory", 1));
        assert_eq!(name(&replica, "muster:scout_recipe"), None);
        // A technology names its first missing prerequisite.
        assert_eq!(
            name(&replica, "muster:tier_two").as_deref(),
            Some("Tier one")
        );
        replica.research.push(turts_net_protocol::ResearchRecord {
            armour_order: vec![],
            slot: turts_net_protocol::SlotId(1),
            completed: vec!["muster:tier_one".into()],
        });
        assert_eq!(name(&replica, "muster:tier_two"), None);
        // A content that is neither a recipe nor a technology names nothing.
        assert_eq!(name(&replica, "muster:unknown"), None);
        assert_eq!(name(&replica, "not a content id"), None);
    }

    /// G3. A job that a `BlockStart` rule holds shows the state `supply_blocked`: the text of the mod
    /// (`states`) or `Not enough`, then the resource. Red when the state is not mapped: the row has no state.
    #[test]
    fn a_supply_blocked_job_shows_not_enough_and_the_resource() {
        let replica = Replica::new(20);
        let content = ClientContent::default();
        let (groups, bindings, alerts, guide, selection) =
            (BTreeMap::new(), BTreeMap::new(), [], [], [1]);
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let record = turts_net_protocol::RateRecord {
            done: 0,
            total: 80,
            per_tick: 0,
            at_tick: 1,
            state: turts_net_protocol::RecordState::SupplyBlocked("muster:food".into()),
            charged: vec![],
            held: false,
            held_since_tick: 0,
        };
        let mut row = ItemData::default();
        hud::set_work_state(
            &mut row,
            &record,
            context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            ),
        );
        assert_eq!(
            row.get(ItemField::State),
            Some(&serde_json::json!("Not enough: muster:food"))
        );
    }

    /// G11. A recipe that `requires` a building shows disabled with the reason `Needs: <name>` until
    /// the owner has a finished one; a building of another slot does not count. Red when
    /// `missing_requirement` is not read: the entry is enabled and the reason is empty.
    #[test]
    fn build_menu_disables_a_recipe_that_requires_a_building_the_owner_lacks() {
        let mut replica = Replica::new(20);
        replica.units.insert(6, unit("muster:producer", 1));
        replica.economy.balances.push(BalanceState {
            resource: "muster:ore".into(),
            on_hand: 100,
            reserved: 0,
        });
        let recipe_id = ContentId::parse("muster:scout_recipe").unwrap();
        let producer_id = ContentId::parse("muster:producer").unwrap();
        let armory_id = ContentId::parse("muster:armory").unwrap();
        let mut content = ClientContent::default();
        let mut producer = resolved_unit("muster:producer", None);
        producer.producer = Some(turts_mod_api::ResolvedProducer {
            when_short: Vec::new(),
            recipes: vec![recipe_id.clone()],
            queue_capacity: 3,
            spawn_offsets: vec![],
        });
        content.catalog.units.insert(producer_id, producer);
        let mut armory = resolved_unit("muster:armory", None);
        armory.name = "Armory".into();
        content.catalog.units.insert(armory_id.clone(), armory);
        content.catalog.production.insert(
            recipe_id.clone(),
            ResolvedProduction {
                requires: vec![armory_id],
                id: recipe_id,
                name: "Scout".into(),
                output_unit: ContentId::parse("muster:scout").unwrap(),
                duration_ms: 4_000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
            },
        );
        let selection = [6];
        let (groups, bindings, alerts, guide) = (BTreeMap::new(), BTreeMap::new(), [], []);
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let read = |replica: &Replica| {
            read_source(
                &Source::BuildMenu,
                context(
                    replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
                ),
            )
            .items
        };
        let rows = read(&replica);
        assert_eq!(
            rows[0].get(ItemField::Enabled),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            rows[0].get(ItemField::Reason),
            Some(&serde_json::json!("Needs: Armory"))
        );
        // An armory of the other slot does not count.
        replica.units.insert(7, unit("muster:armory", 2));
        assert_eq!(
            read(&replica)[0].get(ItemField::Enabled),
            Some(&serde_json::json!(false))
        );
        // T-79, rule 5: the key of the recipe reads the same row (`recipe_tiles`). Red when the
        // tiles do not come from the rows of the build menu: the key then starts a recipe that
        // its tile shows as dim.
        let tiles = |replica: &Replica| recipe_tiles(replica, &content, None, 1, 6);
        assert_eq!(
            tiles(&replica),
            vec![RecipeTile {
                content: "muster:scout_recipe".into(),
                name: "Scout".into(),
                enabled: false,
                reason: "Needs: Armory".into(),
                short_of_funds: false,
            }]
        );
        // An own, finished armory turns the entry on.
        replica.units.insert(8, unit("muster:armory", 1));
        let rows = read(&replica);
        assert_eq!(
            rows[0].get(ItemField::Enabled),
            Some(&serde_json::json!(true))
        );
        assert_eq!(rows[0].get(ItemField::Reason), Some(&serde_json::json!("")));
        assert!(tiles(&replica)[0].enabled && tiles(&replica)[0].reason.is_empty());
    }

    #[test]
    fn build_menu_reports_reserved_duplicate_costs_queue_capacity_and_missing_research() {
        let mut replica = Replica::new(20);
        replica.units.insert(6, unit("muster:producer", 1));
        replica.economy.balances.push(BalanceState {
            resource: "muster:ore".into(),
            on_hand: 40,
            reserved: 6,
        });
        let content_id = ContentId::parse("muster:scout").unwrap();
        let recipe_id = ContentId::parse("muster:scout_recipe").unwrap();
        let producer_id = ContentId::parse("muster:producer").unwrap();
        let tech_id = ContentId::parse("muster:advanced").unwrap();
        let prior_id = ContentId::parse("muster:prior").unwrap();
        let mut content = ClientContent::default();
        let mut producer = resolved_unit("muster:producer", None);
        producer.producer = Some(turts_mod_api::ResolvedProducer {
            when_short: Vec::new(),

            recipes: vec![recipe_id.clone()],
            queue_capacity: 1,
            spawn_offsets: vec![],
        });
        producer.research = Some(turts_mod_api::ResolvedResearchStation {
            technologies: vec![tech_id.clone()],
            queue_capacity: 1,
        });
        content.catalog.units.insert(producer_id.clone(), producer);
        content.catalog.production.insert(
            recipe_id.clone(),
            ResolvedProduction {
                requires: Vec::new(),
                id: recipe_id.clone(),
                name: "Scout".into(),
                output_unit: content_id,
                duration_ms: 4_000,
                costs: vec![
                    turts_mod_api::ResolvedCost {
                        resource: ContentId::parse("muster:ore").unwrap(),
                        amount: 20,
                        source: CostSource::SlotBalance,
                    },
                    turts_mod_api::ResolvedCost {
                        resource: ContentId::parse("muster:ore").unwrap(),
                        amount: 15,
                        source: CostSource::SlotBalance,
                    },
                ],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
            },
        );
        content.catalog.technologies.insert(
            tech_id.clone(),
            ResolvedTechnology {
                id: tech_id.clone(),
                name: "Advanced".into(),
                prerequisites: vec![prior_id.clone()],
                duration_ms: 8_000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
                effects: vec![],
            },
        );
        content.catalog.technologies.insert(
            prior_id.clone(),
            ResolvedTechnology {
                id: prior_id,
                name: "Prior Research".into(),
                prerequisites: vec![],
                duration_ms: 1_000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
                effects: vec![],
            },
        );
        let selection = [6];
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let alerts = [];
        let input = InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let guide = [];
        let rows = read_source(
            &Source::BuildMenu,
            context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            ),
        )
        .items;
        let recipe = rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Scout")))
            .unwrap();
        assert_eq!(
            recipe.get(ItemField::Enabled),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            recipe.get(ItemField::Reason),
            Some(&serde_json::json!("Needs 35 muster:ore (34/35)"))
        );
        assert_eq!(
            recipe.get(ItemField::Cost),
            Some(&serde_json::json!("35 muster:ore"))
        );
        assert_eq!(
            recipe.get(ItemField::Action),
            Some(
                &serde_json::json!({"kind":"produce","producer":6,"content_id":"muster:scout_recipe"})
            )
        );
        let research = rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Advanced")))
            .unwrap();
        assert_eq!(
            research.get(ItemField::Reason),
            Some(&serde_json::json!("Prior Research"))
        );

        replica.economy.queues.push(QueueState {
            producer: UnitId(6),
            enabled: true,
            jobs: vec![turts_net_protocol::JobState {
                id: JobId(55),
                recipe: recipe_id.to_string(),
                stage: JobStage::Queued,
                duration_ticks: 80,
                charged: vec![],
                reserved: vec![],
            }],
        });
        let rows = read_source(
            &Source::BuildMenu,
            context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            ),
        )
        .items;
        let recipe = rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Scout")))
            .unwrap();
        assert_eq!(
            recipe.get(ItemField::Reason),
            Some(&serde_json::json!("Production queue is full"))
        );
        assert_eq!(
            recipe.get(ItemField::Enabled),
            Some(&serde_json::json!(false))
        );
        replica.economy.queues[0].enabled = false;
        replica.economy.queues[0].jobs.clear();
        let disabled_rows = read_source(
            &Source::BuildMenu,
            context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            ),
        )
        .items;
        let disabled_recipe = disabled_rows
            .iter()
            .find(|row| row.get(ItemField::Name) == Some(&serde_json::json!("Scout")))
            .unwrap();
        assert_eq!(
            disabled_recipe.get(ItemField::Reason),
            Some(&serde_json::json!("Production is disabled"))
        );
        assert_eq!(
            disabled_recipe.get(ItemField::Enabled),
            Some(&serde_json::json!(false))
        );
        replica.economy.queues[0].enabled = true;
        replica.economy.queues[0]
            .jobs
            .push(turts_net_protocol::JobState {
                id: JobId(55),
                recipe: recipe_id.to_string(),
                stage: JobStage::Queued,
                duration_ticks: 80,
                charged: vec![],
                reserved: vec![],
            });
        // The job ran past its duration: its progress record says 120 of 80 (design 6.8).
        // The record reaches the store through a Snapshot, the one way in (no test seam writes the
        // store). The Snapshot holds the producer and its queue of this test.
        replica.set_context(crate::replica::ReplicaContext::new(content.clone(), 1));
        let mut snapshot = turts_net_protocol::Snapshot {
            tick: 2,
            units: vec![turts_net_protocol::UnitSnapshot {
                unit_id: UnitId(6),
                content_id: "muster:producer".into(),
                owner_slot: turts_net_protocol::SlotId(1),
                facing: None,
                pos: Pos { x: 0.0, y: 0.0 },
                site: false,
            }],
            economy: turts_net_protocol::EconomyState {
                queues: replica.economy.queues.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        snapshot.records.jobs = vec![turts_net_protocol::JobProgress {
            producer: UnitId(6),
            job: JobId(55),
            progress: turts_net_protocol::RateRecord {
                // The job ran past its duration: the derived ticks never pass the duration
                // (`value_at` caps at `total`, `base_ticks_done` scales by `duration / total`).
                done: 120,
                total: 80,
                per_tick: 0,
                at_tick: 0,
                state: turts_net_protocol::RecordState::Running,
                charged: vec![],
                held: false,
                held_since_tick: 0,
            },
        }];
        assert_eq!(
            replica.apply_snapshot(&snapshot, bevy::platform::time::Instant::now()),
            crate::replica::SnapshotOutcome::Applied { replayed: 0 }
        );
        let queued = read_source(
            &Source::ProductionQueue,
            context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            ),
        )
        .items;
        assert_eq!(
            queued[0].get(ItemField::Progress),
            Some(&serde_json::json!(1.0))
        );
        assert_eq!(
            queued[0].get(ItemField::RemainingSeconds),
            Some(&serde_json::json!(0.0))
        );
        assert_eq!(
            queued[0].get(ItemField::CancelAction),
            Some(&serde_json::json!({"kind":"cancel_production","producer":6,"job":55}))
        );
        replica.economy.queues[0].jobs[0].stage = JobStage::OutputBlocked;
        let blocked = read_source(
            &Source::ProductionQueue,
            context(
                &replica, &content, &selection, &groups, &alerts, &bindings, &input, &guide,
            ),
        )
        .items;
        assert_eq!(
            blocked[0].get(ItemField::Name),
            Some(&serde_json::json!("Exit blocked")),
            "HUD1: a blocked exit must be visible in the production row"
        );
    }
}

#[cfg(test)]
mod repair_toggle_tests {
    use super::*;

    #[test]
    fn a_repairer_without_other_work_capabilities_can_be_manually_toggled() {
        let catalog = crate::widgets::tests::repair_catalog::catalog();
        let mut unit = catalog.units[&ContentId::parse("skirmish:engineer").unwrap()].clone();
        unit.constructor = None;
        let mut order = catalog.orders.values().next().unwrap().clone();
        for enabled in [false, true] {
            order.behaviour = Behaviour::SetEnabled(enabled);
            assert!(capability_matches(&order, &unit));
        }
        unit.repairer = None;
        assert!(!capability_matches(&order, &unit));
    }
}

#[cfg(test)]
mod action_label_tests {
    use super::*;
    use turts_mod_api::{ContentId, PaymentPolicy, ResolvedProduction};

    fn content() -> crate::content::ClientContent {
        let mut content = crate::content::ClientContent::default();
        let refunds = ron::from_str(
            "(queued:(numerator:1,denominator:1),running:(numerator:1,denominator:2),output_blocked:(numerator:1,denominator:2))",
        )
        .unwrap();
        for (id, name, action) in [
            ("hvm:build_assembler", "Assembler", "key_build_assembler"),
            ("hvm:train_emp_sapper", "EMP sapper", "key_train_emp_sapper"),
            ("hvm:odd", "Power", "key_special"),
        ] {
            let id = ContentId::parse(id).unwrap();
            content.recipe_hotkeys.insert(id.to_string(), action.into());
            content.catalog.production.insert(
                id.clone(),
                ResolvedProduction {
                    requires: vec![],
                    id,
                    name: name.into(),
                    output_unit: ContentId::parse("hvm:assembler").unwrap(),
                    duration_ms: 1000,
                    costs: vec![],
                    payment: PaymentPolicy::ChargeOnQueue,
                    cancel_refunds: refunds,
                },
            );
        }
        content
    }

    /// Red when the key list of the menu shows raw ids ("Key build assembler", the QA picture).
    #[test]
    fn a_recipe_key_shows_the_name_that_the_package_gives() {
        let content = content();
        assert_eq!(
            action_label(&content, "key_build_assembler"),
            "Build Assembler"
        );
        assert_eq!(
            action_label(&content, "key_train_emp_sapper"),
            "Train EMP sapper"
        );
        assert_eq!(
            action_label(&content, "key_special"),
            "Power",
            "no verb in the id"
        );
    }

    #[test]
    fn an_action_without_a_name_gets_a_cleaned_form_with_no_key_prefix() {
        let content = crate::content::ClientContent::default();
        assert_eq!(action_label(&content, "key_jump_home"), "Jump home");
        assert_eq!(action_label(&content, "group_assign_3"), "Assign group 3");
        assert_eq!(action_label(&content, "camera_pan_left"), "Pan camera left");
        assert_eq!(action_label(&content, "jump_to_alert"), "Jump to alert");
    }
}
