//! Local feedback derived from the coherent owner replica and authored interface rules.

use crate::{
    core_adapter::{CoreAdapterSet, CoreRuntime},
    debug_feed::{AlertPingsFeed, AlertsFeed, AudioFeed, NoticesFeed, SelectionFeed, StartedSound},
    ingest::{CommandResult, CommandResults, ReplicaState},
    join::{AcquiredPackages, Phase},
    replica::Replica,
    volume_settings::VolumeSettings,
};
use bevy::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use turts_mod_api::AlertTrigger;
use turts_net_protocol::{
    CommandRejectReason, ExtractorStatus, GatherStage, InserterStage, JobStage, WeaponStatus,
};

#[derive(Resource, Debug, Default, Clone, PartialEq, Serialize)]
pub struct FrameFeedback {
    pub audio_started: Vec<StartedSound>,
    pub notices: Vec<serde_json::Value>,
    pub alerts: Vec<serde_json::Value>,
}

// One file for each task that writes alert triggers (plan 5.3, L0-CORE).
mod alert_connection;
mod alert_state;

/// The alert and notice state of the last match is dropped (`solo_menu::reset_to_menu`): the previous
/// replica, the result cursor and the cooldowns belong to one match.
pub(crate) fn reset_match_state(world: &mut World) {
    world.insert_resource(FeedbackRuntime::default());
}

#[derive(Resource, Default)]
struct FeedbackRuntime {
    previous: Option<Replica>,
    no_orders_notice_sent: bool,
    result_cursor: usize,
    cooldowns: BTreeMap<String, f64>,
    wait_started: BTreeMap<(String, u32), u32>,
    /// The tick at which each own gatherer began to have no order, for each rule (`GathererIdle`).
    idle_started: BTreeMap<(String, u32), u32>,
    /// The own units that could not pay in this frame (`InsufficientFunds`): an order that the
    /// server refused for lack of funds (it names no recipe), or a key or a click on a tile of the
    /// build menu that is dim for lack of resources (it names the recipe of the tile). A refusal
    /// names no resource, so the rule decides.
    funds_refused: Vec<(u32, Option<String>)>,
    /// The units for which each `State` alert rule held in the last replica (API 0.2.4, row H6).
    state_active: BTreeMap<String, BTreeSet<u32>>,
    /// What the `State` rules found in this frame, for the rows of the alert list.
    state_updates: Vec<StateUpdate>,
    next_ping_id: u64,
    previous_selection: Vec<u32>,
    joined_match: Option<u64>,
    /// The random choice among the voice lines of a response (no immediate repeat).
    picker: crate::audio_policy::ResponsePicker,
}

/// One unit of a `State` alert rule in one frame: its trigger still holds (`held`), or it ended.
#[derive(Debug, Clone, PartialEq)]
struct StateUpdate {
    rule_id: String,
    unit: u32,
    held: bool,
    /// The seconds that the row stays after the trigger ended (`clear_after`, 0 when absent).
    clear_after: f64,
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FeedbackSet;

pub struct FeedbackPlugin;
impl Plugin for FeedbackPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FrameFeedback>()
            .init_resource::<FeedbackRuntime>()
            .init_resource::<NoticesFeed>()
            .init_resource::<AlertsFeed>()
            .init_resource::<AlertPingsFeed>()
            .add_systems(
                Update,
                update_feedback.after(CoreAdapterSet).in_set(FeedbackSet),
            );
    }
}

pub fn reason_text(reason: CommandRejectReason, overrides: &BTreeMap<String, String>) -> String {
    if let Some(text) = overrides
        .get(reason.as_str())
        .filter(|text| !text.trim().is_empty())
    {
        // The wire refusal names no building, so a text with `{name}` gets the plain word.
        return text.replace(NAME_PLACEHOLDER, UNNAMED_BUILDING);
    }
    match reason {
        CommandRejectReason::EmptyCommand => "No order was selected".into(),
        CommandRejectReason::TooManyUnits => "Too many units".into(),
        CommandRejectReason::DuplicateUnit => "A unit was listed more than once".into(),
        CommandRejectReason::UnknownUnit => "Unit no longer exists".into(),
        CommandRejectReason::NotOwner => "Not your unit".into(),
        CommandRejectReason::NotMobile => "This unit cannot move".into(),
        CommandRejectReason::TargetNotFinite => "Target position is invalid".into(),
        CommandRejectReason::TargetOutsideMap => "Target is outside the map".into(),
        CommandRejectReason::MissingCapability => "This unit cannot do that".into(),
        CommandRejectReason::UnknownNode => "Resource node no longer exists".into(),
        CommandRejectReason::IncompatibleItem => "This item is not accepted here".into(),
        CommandRejectReason::NodeDepleted => "Resource node is depleted".into(),
        CommandRejectReason::UnknownRecipe => "Recipe is unavailable".into(),
        CommandRejectReason::RecipeNotEnabled => "Recipe is not enabled".into(),
        CommandRejectReason::QueueFull => "The order queue is full".into(),
        CommandRejectReason::InsufficientBalance => "Not enough resources".into(),
        CommandRejectReason::InsufficientItems => "Not enough items".into(),
        CommandRejectReason::UnknownJob => "Job no longer exists".into(),
        CommandRejectReason::RefundDestinationFull => "There is no room for the refund".into(),
        CommandRejectReason::RefundDestinationOverflow => {
            "The refund exceeds available storage".into()
        }
        CommandRejectReason::ArithmeticOverflow => "The requested amount is too large".into(),
        CommandRejectReason::IdExhausted => "The game cannot assign another identifier".into(),
        CommandRejectReason::BadSequence => "Order sequence is invalid".into(),
        CommandRejectReason::NotRemovable => "This unit cannot be removed".into(),
        CommandRejectReason::NotToggleable => "This unit cannot be toggled".into(),
        CommandRejectReason::PrerequisitesMissing => {
            "A required building or research is missing".into()
        }
        CommandRejectReason::AlreadyResearched => "This technology is already researched".into(),
        CommandRejectReason::ResearchInProgress => "Research is already in progress".into(),
        CommandRejectReason::Internal => "The order could not be completed".into(),
        CommandRejectReason::UnknownOrder => "That order is unavailable".into(),
        CommandRejectReason::NotApplicable => "Cannot do that".into(),
        CommandRejectReason::TargetInvalid => "That is not a valid target".into(),
        CommandRejectReason::TargetGone => "That target is gone".into(),
        CommandRejectReason::OutOfRange => "Target out of range".into(),
        CommandRejectReason::RateLimited => "Too many orders".into(),
        CommandRejectReason::NotQueueable => "This order cannot be queued".into(),
        CommandRejectReason::Blocked => "The unit cannot reach that place".into(),
        // The engine fallback of the protocol 5 keys (design 6.1, 6.7.7). A mod `reasons` map
        // gives its own text; the `frontier` texts are mod content (`UI-PLACE` wires them).
        CommandRejectReason::SiteOutsideMap => "Outside the map".into(),
        CommandRejectReason::SiteOutOfArea => "Too far from your base".into(),
        CommandRejectReason::SiteBlocked => "Something is in the way".into(),
        CommandRejectReason::SiteNearBuilding => "Too close to a building".into(),
        CommandRejectReason::SiteNearResource => "Too close to a resource".into(),
        CommandRejectReason::ConstructionQueueFull => "The construction queue is full".into(),
        CommandRejectReason::MatchNotStarted => "The match has not started".into(),
        CommandRejectReason::SlotDefeated => "You have been defeated".into(),
        CommandRejectReason::MatchOver => "The match is over".into(),
        CommandRejectReason::UtilityNotObserved => "That ground is not in view".into(),
        CommandRejectReason::UtilityLimitReached => "No more lines can be placed".into(),
    }
}

/// The placeholder of a `reasons` text for the building that is in the way.
const NAME_PLACEHOLDER: &str = "{name}";
/// The word that takes the place of `{name}` when the client does not know the building.
const UNNAMED_BUILDING: &str = "building";

/// The text of a local refusal: the cause that the interaction core gives for a click or a key
/// (`Effect::Notice`, `Ghost::reason`). The `reasons` map of the package gives the words; a
/// text with `{name}` gets the name of the building that is in the way there, or the plain word
/// "building" when no name is known, so that no placeholder comes to the screen. A text of the
/// causes that name a building (`site_blocked`, `site_near_building`) with no `{name}` gets the
/// name at its end, in brackets, so that the player learns which building it is. With no text in
/// the package the engine words are used, and they name the building ("Too close to the Barracks").
pub(crate) fn local_reason_text(
    interface: Option<&turts_mod_api::InterfaceDef>,
    key: &str,
    name: Option<&str>,
) -> String {
    let text = interface.and_then(|interface| {
        interface.reasons.get(key).or_else(|| {
            (key == "no_applicable_order")
                .then(|| interface.reasons.get("not_applicable"))
                .flatten()
        })
    });
    if let Some(text) = text {
        return match name {
            Some(name) if text.contains(NAME_PLACEHOLDER) => text.replace(NAME_PLACEHOLDER, name),
            Some(name) if turts_mod_api::keys::REASON_KEYS_WITH_NAME.contains(&key) => {
                format!("{text} ({name})")
            }
            _ => text.replace(NAME_PLACEHOLDER, UNNAMED_BUILDING),
        };
    }
    match (key, name) {
        ("site_near_building", Some(name)) => format!("Too close to the {name}"),
        ("site_blocked", Some(name)) => format!("The {name} is in the way"),
        _ => notice_fallback(key).to_owned(),
    }
}

/// The words and the units of a local refusal of the interaction core, from its effect:
/// `notice` (`Effect::Notice`) and `recipe_refused` (`Effect::RecipeRefused`). The words have
/// the form of a server refusal, "<order> - <reason>" (`with_order`). `None` for another effect,
/// or when the effect names nothing that the client can show.
fn local_refusal(
    kind: &str,
    value: &serde_json::Value,
    acquired: &crate::acquire::Acquired,
    state: &ReplicaState,
) -> Option<(String, Vec<u32>)> {
    let word = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    let interface = acquired.presentation.interface.as_ref();
    match kind {
        "notice" => {
            let units = value.get("units")?.as_array()?;
            let blocker = word("blocker")
                .map(|content| notice_unit_name(acquired, content))
                .filter(|name| !name.is_empty());
            let reason = local_reason_text(
                interface,
                word("text_key").unwrap_or_default(),
                blocker.as_deref(),
            );
            Some((
                with_order(
                    word("order").and_then(|id| order_name(acquired, id)),
                    &reason,
                ),
                units
                    .iter()
                    .filter_map(serde_json::Value::as_u64)
                    .map(|id| id as u32)
                    .collect(),
            ))
        }
        "recipe_refused" => {
            let (unit, tile) = refused_tile(value, acquired, state)?;
            let reason = Some(tile.reason.as_str())
                .filter(|reason| !reason.trim().is_empty())
                .unwrap_or_else(|| notice_fallback(""));
            Some((with_order(Some(&tile.name), reason), vec![unit]))
        }
        _ => None,
    }
}

/// The unit and the tile of the build menu that a `recipe_refused` effect names (a key or a click
/// on a tile that is not available). The tile is read now, from the rows of the build menu.
fn refused_tile(
    value: &serde_json::Value,
    acquired: &crate::acquire::Acquired,
    state: &ReplicaState,
) -> Option<(u32, crate::widgets::sources::RecipeTile)> {
    let unit = u32::try_from(value.get("unit")?.as_u64()?).ok()?;
    let recipe = value.get("recipe")?.as_str()?;
    let tile = crate::widgets::sources::recipe_tiles(
        state.replica.as_ref()?,
        state.content.as_ref().unwrap_or(&acquired.content),
        acquired.presentation.interface.as_ref(),
        state.welcome?.slot,
        unit,
    )
    .into_iter()
    .find(|tile| tile.content == recipe)?;
    Some((unit, tile))
}

/// The name that the package gives to an order, by its content id.
fn order_name<'a>(acquired: &'a crate::acquire::Acquired, order: &str) -> Option<&'a str> {
    turts_mod_api::ContentId::parse(order)
        .ok()
        .and_then(|id| acquired.content.catalog.orders.get(&id))
        .map(|order| order.name.as_str())
}

/// The words of a notice when the mod `reasons` map has no text for its key. A refused building
/// spot names its cause in the engine words; a key that the engine does not know gets the plain line.
pub fn notice_fallback(key: &str) -> &'static str {
    match key {
        "no_applicable_order" => "Cannot do that",
        "target_invalid" => "That is not a valid target",
        "placement_unknown" => "You cannot see that spot well enough to build there",
        "placement_nonflat" => "The ground is not flat here.",
        "placement_terrain_refused" => "A building cannot stand on this ground",
        "site_outside_map" => "Outside the map",
        "site_out_of_area" => "Too far from your base",
        "site_blocked" => "Something is in the way",
        "site_near_building" => "Too close to a building",
        "site_near_resource" => "Too close to a resource",
        "construction_queue_full" => "The construction queue is full",
        _ => "Order unavailable",
    }
}

#[cfg(test)]
mod lifetime_tests {
    use super::{
        ALERT_ROW_SECS, NOTICE_SECS, alert_row_lifetime_secs, fresh_entries, notice_lifetime_secs,
    };

    fn interface() -> turts_mod_api::InterfaceDef {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../mods/holdfast/interface/hud.ron");
        ron::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// A package with no setting keeps 6 s and 20 s; a package that sets them changes what
    /// `fresh_entries` keeps. Red when the setting is ignored (the defaults hold for every package).
    #[test]
    fn the_package_settings_change_the_lifetimes_and_the_defaults_stay() {
        let mut interface = interface();
        assert_eq!(notice_lifetime_secs(&interface), NOTICE_SECS);
        assert_eq!(alert_row_lifetime_secs(&interface), ALERT_ROW_SECS);
        assert_eq!((NOTICE_SECS, ALERT_ROW_SECS), (6.0, 20.0));
        interface.notice_secs = Some(2.5);
        interface.alert_row_secs = Some(45.0);
        let feed = vec![serde_json::json!({"text": "a", "at": 10.0})];
        assert_eq!(
            fresh_entries(&feed, 12.0, notice_lifetime_secs(&interface)).len(),
            1
        );
        assert!(fresh_entries(&feed, 13.0, notice_lifetime_secs(&interface)).is_empty());
        assert_eq!(
            fresh_entries(&feed, 50.0, alert_row_lifetime_secs(&interface)).len(),
            1,
            "a 40 s old row is still in a 45 s list"
        );
        assert!(fresh_entries(&feed, 60.0, alert_row_lifetime_secs(&interface)).is_empty());
    }
}

#[cfg(test)]
mod notice_tests {
    use super::notice_fallback;

    /// Every key that the placement ghost can give (the causes of the shared rule and
    /// `turts_interaction::placement::GHOST_KEYS`) is a key that a package may write in `reasons`, and has
    /// engine words. Red when a ghost key is missing from `REASON_KEYS` (the packer refuses a text for it),
    /// or from `notice_fallback` (the pointer says "Order unavailable"), or when the terrain check gives a
    /// key that is not in `GHOST_KEYS`. The list is the one source: a new ghost key goes there.
    #[test]
    fn every_key_of_the_placement_ghost_is_a_reason_key_with_words() {
        let mut keys: Vec<&str> = turts_rules::placement::Reason::ALL
            .iter()
            .map(|reason| reason.key())
            .collect();
        keys.extend(turts_interaction::placement::GHOST_KEYS);
        for key in &keys {
            assert!(
                turts_mod_api::keys::REASON_KEYS.contains(key),
                "{key} is not in REASON_KEYS"
            );
            assert_ne!(notice_fallback(key), "Order unavailable", "{key}");
        }
        // The class of the build overlay for each key is not the generic one, except the map edge.
        for key in ["placement_unknown", "placement_nonflat", "site_blocked"] {
            assert_ne!(
                turts_interaction::placement::ground::class(key),
                turts_interaction::placement::ground::OTHER,
                "{key}"
            );
        }
    }

    /// Every cause of a refused building spot has its own words, so the player never reads
    /// "Order unavailable" for a spot. Red when a key falls to the plain line.
    #[test]
    fn each_site_reason_key_has_its_own_engine_words() {
        for key in turts_mod_api::keys::REASON_KEYS
            .iter()
            .filter(|key| key.starts_with("site_") || key.starts_with("placement_"))
        {
            assert_ne!(notice_fallback(key), "Order unavailable", "{key}");
        }
        assert_eq!(notice_fallback("not_a_key"), "Order unavailable");
        assert_eq!(
            notice_fallback("placement_nonflat"),
            "The ground is not flat here."
        );
    }
}

/// How long a notice line stays on the screen, in seconds, when the package sets none
/// (`InterfaceDef.notice_secs`). Shipped RTS games show an error line
/// for a few seconds (Age of Empires II about 4, StarCraft II about 5).
pub const NOTICE_SECS: f64 = turts_mod_api::DEFAULT_NOTICE_SECS as f64;

/// How long an alert row stays in the alert list, in seconds.
pub const ALERT_ROW_SECS: f64 = turts_mod_api::DEFAULT_ALERT_ROW_SECS as f64;

/// The notice lifetime of a package: its `notice_secs`, or `NOTICE_SECS`.
pub fn notice_lifetime_secs(interface: &turts_mod_api::InterfaceDef) -> f64 {
    interface.notice_secs.map_or(NOTICE_SECS, f64::from)
}

/// The alert row lifetime of a package: its `alert_row_secs`, or `ALERT_ROW_SECS`.
pub fn alert_row_lifetime_secs(interface: &turts_mod_api::InterfaceDef) -> f64 {
    interface.alert_row_secs.map_or(ALERT_ROW_SECS, f64::from)
}

/// The entries of a feed that are younger than `secs` at time `now`. An entry with no `at` (a
/// test feed) never expires.
pub fn fresh_entries(entries: &[serde_json::Value], now: f64, secs: f64) -> Vec<serde_json::Value> {
    entries
        .iter()
        .filter(|entry| {
            entry
                .get("at")
                .and_then(serde_json::Value::as_f64)
                .is_none_or(|at| now - at < secs)
        })
        .cloned()
        .collect()
}

/// The text of a refusal. For `PrerequisitesMissing` the text names the missing building or
/// research when it is known: "Needs: Armory", as the build menu row does.
pub fn reason_text_naming(
    reason: CommandRejectReason,
    overrides: &BTreeMap<String, String>,
    missing: Option<&str>,
) -> String {
    let text = reason_text(reason, overrides);
    match missing.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) if reason == CommandRejectReason::PrerequisitesMissing => {
            format!("{text}: {name}")
        }
        _ => text,
    }
}

/// What the client knows about the order that the server refused, by its sequence number: the
/// package name of the order, and the missing prerequisite of the recipe or technology that the
/// order named. The wire refusal carries neither (`UnitRefusal` has a unit and a reason).
fn refused_order_words<'a>(
    ledger: Option<&crate::commands::SentOrderLedger>,
    acquired: &'a crate::acquire::Acquired,
    state: &ReplicaState,
    seq: u32,
) -> (Option<&'a str>, Option<String>) {
    let Some(sent) = ledger.and_then(|ledger| ledger.find(seq)) else {
        return (None, None);
    };
    let catalog = &acquired.content.catalog;
    let name = order_name(acquired, &sent.order);
    let content = match &sent.target {
        turts_net_protocol::OrderTarget::Content(content)
        | turts_net_protocol::OrderTarget::ContentAtPoint { content, .. } => Some(content),
        _ => None,
    };
    let missing = content.and_then(|content| {
        let replica = state.replica.as_ref()?;
        let slot = state.welcome?.slot;
        crate::widgets::sources::missing_prerequisite_name(catalog, replica, slot, content)
    });
    (name, missing)
}

/// The words of a refusal with the order that the server refused: "Attack - That unit cannot do
/// this." The wire has one reason for each unit (`UnitRefusal`, D65) and the notice names it; the order
/// tells the player what the unit was asked to do. With no known order the reason stands alone.
pub fn with_order(order_name: Option<&str>, reason_text: &str) -> String {
    match order_name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("{name} - {reason_text}"),
        None => reason_text.to_owned(),
    }
}

/// The line of a notice about one or more units: "Battle tank (x2): <text>". A notice never starts
/// with ": ". With no unit name (a unit type that has no name, or a refusal that names no unit) the
/// line is the text alone, with the count after it: "<text> (x2)".
pub fn format_notice(unit_name: &str, reason_text: &str, count: usize) -> String {
    let unit_name = unit_name.trim();
    match (unit_name.is_empty(), count <= 1) {
        (true, true) => reason_text.to_owned(),
        (true, false) => format!("{reason_text} (x{count})"),
        (false, true) => format!("{unit_name}: {reason_text}"),
        (false, false) => format!("{unit_name} (x{count}): {reason_text}"),
    }
}

/// The name of a unit type for a notice: the name that the package gives, else the words of the
/// content id. It is empty when the package gives none and the id has no words; `format_notice` then
/// drops the name and its colon.
fn notice_unit_name(acquired: &crate::acquire::Acquired, content_id: &str) -> String {
    acquired
        .unit_names
        .get(content_id)
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| display_content_name(content_id).trim().to_owned())
}

// Keep each optional Bevy resource explicit: the feedback plugin also runs in
// partial client harnesses where some app resources are intentionally absent.
#[allow(clippy::too_many_arguments)]
fn update_feedback(
    time: Res<Time>,
    state: Option<Res<ReplicaState>>,
    phase: Option<Res<Phase>>,
    acquired: Option<Res<AcquiredPackages>>,
    results: Option<Res<CommandResults>>,
    mut runtime: ResMut<FeedbackRuntime>,
    mut frame: ResMut<FrameFeedback>,
    (mut notices, mut alert_feed): (ResMut<NoticesFeed>, ResMut<AlertsFeed>),
    mut pings: ResMut<AlertPingsFeed>,
    sent_orders: Option<Res<crate::commands::SentOrderLedger>>,
    mut audio_feed: ResMut<AudioFeed>,
    settings: Option<Res<VolumeSettings>>,
    selection: Option<Res<SelectionFeed>>,
    core: Option<Res<CoreRuntime>>,
    mut input: Option<ResMut<crate::core_adapter::CoreInputQueue>>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
) {
    frame.notices.clear();
    frame.alerts.clear();
    runtime.funds_refused.clear();
    runtime.state_updates.clear();
    frame.audio_started.clear();
    // One plain borrow, so that the picker and the other fields can be borrowed together.
    let runtime = &mut *runtime;
    let now = time.elapsed_secs_f64();
    if let (Some(state), Some(acquired)) = (state.as_deref(), acquired.as_deref()) {
        if let Some(welcome) = state.welcome
            && runtime.joined_match != Some(welcome.match_id)
        {
            runtime.joined_match = Some(welcome.match_id);
            runtime.previous = None;
            runtime.no_orders_notice_sent = false;
            runtime.cooldowns.clear();
            runtime.wait_started.clear();
            runtime.idle_started.clear();
            runtime.state_active.clear();
            runtime.funds_refused.clear();
            runtime.previous_selection.clear();
            runtime.result_cursor = results.as_deref().map_or(0, |results| results.0.len());
        }
        if phase
            .as_deref()
            .is_some_and(|phase| matches!(phase, Phase::Joined { .. }))
            && state.welcome.is_some()
            && acquired.0.content.catalog.orders.is_empty()
            && !runtime.no_orders_notice_sent
        {
            push_notice("This game defines no orders".into(), &mut frame);
            runtime.no_orders_notice_sent = true;
        }
        // The alert rules run before the notices of the core effects, so the refused tiles of
        // this frame are read here.
        if let Some(core) = core.as_deref() {
            runtime.funds_refused.extend(
                core.effects()
                    .iter()
                    .filter(|effect| effect.kind == "recipe_refused")
                    .filter_map(|effect| refused_tile(&effect.value, &acquired.0, state))
                    .filter(|(_, tile)| tile.short_of_funds)
                    .map(|(unit, tile)| (unit, Some(tile.content))),
            );
        }
        let empty_overrides = BTreeMap::new();
        let overrides = acquired
            .0
            .presentation
            .interface
            .as_ref()
            .map(|interface| &interface.reasons)
            .unwrap_or(&empty_overrides);
        if let Some(results) = results.as_deref() {
            for result in results.0.iter().skip(runtime.result_cursor) {
                if let CommandResult::Order {
                    seq,
                    refused,
                    envelope,
                    ..
                } = result
                {
                    // The order that the server refused, by the sequence number of the command.
                    let (order_name, missing) =
                        refused_order_words(sent_orders.as_deref(), &acquired.0, state, *seq);
                    if let Some(interface) = acquired.0.presentation.interface.as_ref()
                        && (!refused.is_empty() || envelope.is_some())
                        && let Some(sound) = refused
                            .first()
                            .and_then(|refusal| {
                                state
                                    .replica
                                    .as_ref()
                                    .and_then(|replica| replica.units.get(&refusal.unit.0))
                                    .and_then(|unit| interface.units.get(&unit.content_id))
                                    .and_then(|unit| unit.responses.get("error"))
                                    .and_then(|sounds| runtime.picker.pick(sounds))
                            })
                            .or_else(|| {
                                interface.units.values().find_map(|unit| {
                                    unit.responses
                                        .get("error")
                                        .and_then(|sounds| runtime.picker.pick(sounds))
                                })
                            })
                    {
                        frame.audio_started.push(StartedSound {
                            id: qualify_sound(&acquired.0.presentation.interface_package, sound),
                            category: "effects".into(),
                            priority: 0,
                        });
                    }
                    let mut grouped = Vec::<(String, CommandRejectReason, String, usize)>::new();
                    for refusal in refused {
                        if refusal.reason == CommandRejectReason::InsufficientBalance {
                            runtime.funds_refused.push((refusal.unit.0, None));
                        }
                        let key = state
                            .replica
                            .as_ref()
                            .and_then(|replica| replica.units.get(&refusal.unit.0))
                            .map(|unit| unit.content_id.clone())
                            .unwrap_or_else(|| "Unit".into());
                        let name = notice_unit_name(&acquired.0, &key);
                        if let Some(entry) =
                            grouped.iter_mut().find(|(content_id, reason, _, _)| {
                                content_id == &key && *reason == refusal.reason
                            })
                        {
                            entry.3 += 1;
                        } else {
                            grouped.push((key, refusal.reason, name, 1));
                        }
                    }
                    for (_, reason, name, count) in grouped {
                        let text = with_order(
                            order_name,
                            &reason_text_naming(reason, overrides, missing.as_deref()),
                        );
                        push_notice(format_notice(&name, &text, count), &mut frame);
                    }
                    if let Some(reason) = envelope {
                        push_notice(
                            with_order(
                                order_name,
                                &reason_text_naming(*reason, overrides, missing.as_deref()),
                            ),
                            &mut frame,
                        );
                    }
                } else if matches!(result, CommandResult::Rejected { .. }) {
                    if let CommandResult::Rejected { seq, reason, .. } = result {
                        let (order_name, missing) =
                            refused_order_words(sent_orders.as_deref(), &acquired.0, state, *seq);
                        push_notice(
                            with_order(
                                order_name,
                                &reason_text_naming(*reason, overrides, missing.as_deref()),
                            ),
                            &mut frame,
                        );
                    }
                    if let Some(sound) =
                        acquired
                            .0
                            .presentation
                            .interface
                            .as_ref()
                            .and_then(|interface| {
                                interface.units.values().find_map(|unit| {
                                    unit.responses
                                        .get("error")
                                        .and_then(|sounds| runtime.picker.pick(sounds))
                                })
                            })
                    {
                        frame.audio_started.push(StartedSound {
                            id: qualify_sound(&acquired.0.presentation.interface_package, sound),
                            category: "effects".into(),
                            priority: 0,
                        });
                    }
                }
            }
            runtime.result_cursor = results.0.len();
        }
        if let (Some(replica), Some(previous), Some(interface)) = (
            state.replica.as_ref(),
            runtime.previous.as_ref(),
            acquired.0.presentation.interface.as_ref(),
        ) {
            let mut failures = Vec::<(String, CommandRejectReason, usize)>::new();
            let mut failure_sound_started = false;
            for (&unit_id, order) in &replica.unit_orders {
                let Some(failure) = order.last_failure.as_ref() else {
                    continue;
                };
                let unchanged = previous
                    .unit_orders
                    .get(&unit_id)
                    .and_then(|old| old.last_failure.as_ref())
                    == Some(failure);
                if unchanged {
                    continue;
                }
                let Some(unit) = replica.units.get(&unit_id) else {
                    continue;
                };
                if let Some(entry) = failures.iter_mut().find(|(content_id, reason, _)| {
                    content_id == &unit.content_id && *reason == failure.reason
                }) {
                    entry.2 += 1;
                } else {
                    failures.push((unit.content_id.clone(), failure.reason, 1));
                }
                if !failure_sound_started
                    && let Some(sound) = interface
                        .units
                        .get(&unit.content_id)
                        .and_then(|presentation| presentation.responses.get("error"))
                        .and_then(|sounds| runtime.picker.pick(sounds))
                {
                    frame.audio_started.push(StartedSound {
                        id: qualify_sound(&acquired.0.presentation.interface_package, sound),
                        category: "effects".into(),
                        priority: 0,
                    });
                    failure_sound_started = true;
                }
            }
            for (content_id, reason, count) in failures {
                let name = notice_unit_name(&acquired.0, &content_id);
                push_notice(
                    format_notice(&name, &reason_text(reason, overrides), count),
                    &mut frame,
                );
            }
        }
        if let (Some(selection), Some(replica), Some(interface)) = (
            selection.as_deref(),
            state.replica.as_ref(),
            acquired.0.presentation.interface.as_ref(),
        ) && selection.0 != runtime.previous_selection
        {
            for id in selection
                .0
                .iter()
                .filter(|id| !runtime.previous_selection.contains(id))
            {
                let Some(unit) = replica.units.get(id) else {
                    continue;
                };
                if unit.owner_slot != state.welcome.map(|welcome| welcome.slot).unwrap_or(0) {
                    continue;
                }
                if let Some(sound) = interface
                    .units
                    .get(&unit.content_id)
                    .and_then(|presentation| presentation.responses.get("select"))
                    .and_then(|sounds| runtime.picker.pick(sounds))
                {
                    frame.audio_started.push(StartedSound {
                        id: qualify_sound(&acquired.0.presentation.interface_package, sound),
                        category: "voice".into(),
                        priority: 0,
                    });
                    break;
                }
            }
            runtime.previous_selection.clone_from(&selection.0);
        }
        if let Some(interface) = acquired.0.presentation.interface.as_ref()
            && let Some(replica) = state.replica.as_ref()
        {
            let previous = runtime.previous.take();
            let visible =
                cameras
                    .iter()
                    .find(|(camera, _)| camera.is_active)
                    .map(|(camera, transform)| {
                        replica
                            .units
                            .iter()
                            .filter_map(|(&id, unit)| {
                                let pos = unit.samples.back()?.1;
                                {
                                    let height = acquired
                                        .0
                                        .presentation
                                        .model_visuals
                                        .get(&unit.content_id)
                                        .and_then(|model| {
                                            acquired
                                                .0
                                                .presentation
                                                .model_bounds
                                                .get(&model.asset)
                                                .map(|(min, max)| (max[1] - min[1]) * model.scale)
                                        })
                                        .unwrap_or(1.6);
                                    camera
                                        .world_to_viewport(
                                            transform,
                                            crate::render::world_to_scene(pos)
                                                + Vec3::Y * height * 0.5,
                                        )
                                        .ok()
                                        .filter(|p| {
                                            camera
                                                .logical_viewport_rect()
                                                .is_some_and(|r| r.contains(*p))
                                        })
                                        .map(|_| id)
                                }
                            })
                            .collect::<BTreeSet<u32>>()
                    });
            let events = collect_alert_events(
                replica,
                previous
                    .as_ref()
                    .filter(|old| old.snapshot_tick == replica.snapshot_tick),
                state.welcome.map(|welcome| welcome.slot).unwrap_or(0),
                &acquired.0.content,
                interface.alerts.as_slice(),
                now,
                &mut *runtime,
                visible.as_ref(),
            );
            for event in events {
                if let Some(position) = event.position
                    && let Some(input) = input.as_deref_mut()
                {
                    input.0.push(turts_interaction::InputEvent::AlertAnnounced(
                        turts_interaction::alerts::Input {
                            x: position.x,
                            y: position.y,
                            unit: None,
                        },
                    ));
                }
                frame.alerts.push(serde_json::json!({"id":event.rule_id,"text":event.text,"unit":event.unit,"position":event.position}));
                alert_feed.0.push(serde_json::json!({"id":event.rule_id,"text":event.text,"message":event.text,"unit":event.unit,"position":event.position,"select":event.select,"at":now}));
                if let Some(position) = event.position
                    && event.minimap_ping
                {
                    runtime.next_ping_id = runtime.next_ping_id.saturating_add(1);
                    pings.0.push(serde_json::json!({
                        "id":runtime.next_ping_id,
                        "at":now,
                        "alert_id":&event.rule_id,
                        "tick":replica.last_applied_tick,
                        "unit":event.unit,
                        "x":position.x,
                        "y":position.y,
                        "text":&event.text,
                    }));
                }
                if let Some(sound) = event.sound {
                    frame.audio_started.push(StartedSound {
                        id: qualify_sound(&acquired.0.presentation.interface_package, &sound),
                        category: "alerts".into(),
                        priority: event.priority,
                    });
                }
            }
            // The rows of the `State` rules: kept while the trigger holds, gone `clear_after`
            // seconds after it ended.
            apply_state_updates(
                &mut alert_feed.0,
                &std::mem::take(&mut runtime.state_updates),
                now,
                alert_row_lifetime_secs(interface),
            );
            while alert_feed.0.len() > 5 {
                alert_feed.0.remove(0);
            }
            while pings.0.len() > 64 {
                pings.0.remove(0);
            }
            runtime.previous = Some(replica.clone());
        }
        if let Some(core) = core.as_deref() {
            for effect in core.effects() {
                if effect.kind == "order_intent" {
                    let Some(interface) = acquired.0.presentation.interface.as_ref() else {
                        continue;
                    };
                    let Some(units) = effect
                        .value
                        .get("units")
                        .and_then(serde_json::Value::as_array)
                    else {
                        continue;
                    };
                    for id in units
                        .iter()
                        .filter_map(serde_json::Value::as_u64)
                        .map(|id| id as u32)
                    {
                        let Some(unit) = state
                            .replica
                            .as_ref()
                            .and_then(|replica| replica.units.get(&id))
                        else {
                            continue;
                        };
                        if let Some(sound) = interface
                            .units
                            .get(&unit.content_id)
                            .and_then(|presentation| presentation.responses.get("order"))
                            .and_then(|sounds| runtime.picker.pick(sounds))
                        {
                            frame.audio_started.push(StartedSound {
                                id: qualify_sound(
                                    &acquired.0.presentation.interface_package,
                                    sound,
                                ),
                                category: "voice".into(),
                                priority: 0,
                            });
                            break;
                        }
                    }
                } else if effect.kind == "sound" {
                    let Some(id) = effect.value.get("id").and_then(serde_json::Value::as_str)
                    else {
                        continue;
                    };
                    let category = effect
                        .value
                        .get("category")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("effects");
                    let category = match category {
                        "select" | "selection" | "order" | "orders" => "voice",
                        "alert" => "alerts",
                        _ => "effects",
                    };
                    let sound_id = qualify_sound(&acquired.0.presentation.interface_package, id);
                    if !frame
                        .audio_started
                        .iter()
                        .any(|sound| sound.id == sound_id && sound.category == category)
                    {
                        frame.audio_started.push(StartedSound {
                            id: sound_id,
                            category: category.into(),
                            priority: 0,
                        });
                    }
                } else if let Some((text, unit_ids)) =
                    local_refusal(&effect.kind, &effect.value, &acquired.0, state)
                {
                    let mut names = BTreeMap::<String, usize>::new();
                    for &id in &unit_ids {
                        let content_id = state
                            .replica
                            .as_ref()
                            .and_then(|replica| replica.units.get(&id))
                            .map(|unit| unit.content_id.as_str())
                            .unwrap_or("Unit");
                        let name = notice_unit_name(&acquired.0, content_id);
                        *names.entry(name).or_default() += 1;
                    }
                    for (name, count) in names {
                        push_notice(format_notice(&name, &text, count), &mut frame);
                    }
                    if let Some(interface) = acquired.0.presentation.interface.as_ref() {
                        let sound = unit_ids
                            .first()
                            .and_then(|id| {
                                state
                                    .replica
                                    .as_ref()
                                    .and_then(|replica| replica.units.get(id))
                            })
                            .and_then(|unit| interface.units.get(&unit.content_id))
                            .and_then(|unit| unit.responses.get("error"))
                            .and_then(|sounds| runtime.picker.pick(sounds))
                            .or_else(|| {
                                interface.units.values().find_map(|unit| {
                                    unit.responses
                                        .get("error")
                                        .and_then(|sounds| runtime.picker.pick(sounds))
                                })
                            });
                        if let Some(sound) = sound {
                            frame.audio_started.push(StartedSound {
                                id: qualify_sound(
                                    &acquired.0.presentation.interface_package,
                                    sound,
                                ),
                                category: "effects".into(),
                                priority: 0,
                            });
                        }
                    }
                }
            }
        }
    }
    // Each line carries the time it came at: the widgets drop a notice after `NOTICE_SECS` and an
    // alert row after `ALERT_ROW_SECS` (the debug feeds keep the whole list).
    notices
        .0
        .extend(frame.notices.iter().cloned().map(|mut notice| {
            notice["at"] = serde_json::json!(now);
            notice
        }));
    while notices.0.len() > 32 {
        notices.0.remove(0);
    }
    if let Some(settings) = settings {
        audio_feed
            .categories
            .insert("master".into(), settings.master);
        audio_feed.categories.insert("voice".into(), settings.voice);
        audio_feed
            .categories
            .insert("alerts".into(), settings.alerts);
        audio_feed
            .categories
            .insert("effects".into(), settings.effects);
        audio_feed.categories.insert("music".into(), settings.music);
    }
}

fn push_notice(text: String, frame: &mut FrameFeedback) {
    let value = serde_json::json!({"text":text,"message":text});
    frame.notices.push(value);
}

fn display_content_name(id: &str) -> String {
    id.rsplit(':')
        .next()
        .unwrap_or(id)
        .split('_')
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn qualify_sound(package: &Option<String>, sound: &str) -> String {
    if sound.contains(':') {
        sound.to_string()
    } else {
        format!("{}:{sound}", package.as_deref().unwrap_or(""))
    }
}

#[derive(Clone)]
struct AlertEvent {
    rule_id: String,
    text: String,
    sound: Option<String>,
    minimap_ping: bool,
    unit: u32,
    position: Option<turts_net_protocol::Pos>,
    priority: i16,
    /// `select_on_click` (API 0.2.4, row H17): a click on the alert row selects `unit`.
    select: bool,
}

#[allow(clippy::too_many_arguments)]
fn collect_alert_events(
    current: &Replica,
    previous: Option<&Replica>,
    slot: u8,
    content: &crate::content::ClientContent,
    rules: &[turts_mod_api::AlertDef],
    now: f64,
    runtime: &mut FeedbackRuntime,
    visible: Option<&BTreeSet<u32>>,
) -> Vec<AlertEvent> {
    let mut events = Vec::new();
    for rule in rules {
        let mut units = Vec::new();
        match &rule.trigger {
            AlertTrigger::OwnUnitDamaged => {
                if let Some(previous) = previous {
                    for (&id, unit) in &previous.units {
                        if unit.owner_slot == slot
                            && !current.units.contains_key(&id)
                            && current
                                .health_trace
                                .get(&id)
                                .and_then(|trace| trace.last())
                                .is_some_and(|h| h.current == 0)
                        {
                            units.push(id);
                        }
                    }
                    for health in &current.healths {
                        let owned = current
                            .units
                            .get(&health.unit.0)
                            .is_some_and(|unit| unit.owner_slot == slot);
                        let before = previous
                            .healths
                            .iter()
                            .find(|record| record.unit == health.unit)
                            .map(|record| record.current);
                        if owned && before.is_some_and(|before| health.current < before) {
                            units.push(health.unit.0);
                        }
                    }
                }
            }
            AlertTrigger::OwnUnitDestroyed => {
                if let Some(previous) = previous {
                    for (&id, unit) in &previous.units {
                        let destroyed = unit.owner_slot == slot
                            && !current.units.contains_key(&id)
                            && current
                                .health_trace
                                .get(&id)
                                .and_then(|trace| trace.last())
                                .is_some_and(|health| health.current == 0);
                        if destroyed {
                            units.push(id);
                        }
                    }
                }
            }
            AlertTrigger::ResearchComplete => {
                for research in &current.research {
                    if research.slot.0 == slot {
                        for completed in &research.completed {
                            let was_completed = previous
                                .and_then(|old| {
                                    old.research
                                        .iter()
                                        .find(|record| record.slot == research.slot)
                                })
                                .is_some_and(|old| old.completed.contains(completed));
                            if !was_completed
                                && let Some(previous) = previous
                                && let Some(id) = research_completion_producer(
                                    current, previous, slot, completed, content,
                                )
                            {
                                units.push(id);
                            }
                        }
                    }
                }
            }
            AlertTrigger::ExtractorFull => {
                for record in &current.extractors {
                    if record.status == ExtractorStatus::Full
                        && previous.is_some_and(|old| {
                            old.extractors
                                .iter()
                                .find(|r| r.unit == record.unit)
                                .is_some_and(|r| r.status != ExtractorStatus::Full)
                        })
                    {
                        units.push(record.unit.0);
                    }
                }
            }
            AlertTrigger::ExtractorDepleted => {
                for record in &current.extractors {
                    if record.status == ExtractorStatus::Depleted
                        && previous.is_some_and(|old| {
                            old.extractors
                                .iter()
                                .find(|r| r.unit == record.unit)
                                .is_some_and(|r| r.status != ExtractorStatus::Depleted)
                        })
                    {
                        units.push(record.unit.0);
                    }
                }
            }
            AlertTrigger::OutputBlocked => {
                for queue in &current.economy.queues {
                    if queue
                        .jobs
                        .iter()
                        .any(|job| job.stage == JobStage::OutputBlocked)
                        && previous.is_some_and(|old| {
                            old.economy
                                .queues
                                .iter()
                                .find(|q| q.producer == queue.producer)
                                .is_some_and(|q| {
                                    !q.jobs
                                        .iter()
                                        .any(|job| job.stage == JobStage::OutputBlocked)
                                })
                        })
                    {
                        units.push(queue.producer.0);
                    }
                }
            }
            AlertTrigger::OutOfAmmo => {
                for record in &current.weapons {
                    if record.status == WeaponStatus::OutOfAmmo
                        && previous.is_some_and(|old| {
                            old.weapons
                                .iter()
                                .find(|r| r.unit == record.unit)
                                .is_some_and(|r| r.status != WeaponStatus::OutOfAmmo)
                        })
                    {
                        units.push(record.unit.0);
                    }
                }
            }
            AlertTrigger::InserterWaiting(seconds) => {
                let mut waiting_units = BTreeSet::new();
                let tick = current.last_applied_tick.unwrap_or_default();
                for record in &current.inserters {
                    let waiting = matches!(
                        record.stage,
                        InserterStage::AtSource(Some(_)) | InserterStage::AtDestination(_)
                    );
                    let key = (rule.id.clone(), record.unit.0);
                    if waiting
                        && current
                            .units
                            .get(&record.unit.0)
                            .is_some_and(|unit| unit.owner_slot == slot)
                    {
                        waiting_units.insert(record.unit.0);
                        let started = *runtime.wait_started.entry(key).or_insert(tick);
                        let waited_ticks = tick.saturating_sub(started);
                        if waited_ticks as f64 / current.tick_hz.max(1) as f64 > *seconds as f64 {
                            units.push(record.unit.0);
                        }
                    } else {
                        runtime.wait_started.remove(&key);
                    }
                }
                runtime.wait_started.retain(|(rule_id, unit), _| {
                    rule_id != &rule.id || waiting_units.contains(unit)
                });
            }
            AlertTrigger::ResearchReady => {
                for (&id, unit) in &current.units {
                    if unit.owner_slot == slot
                        && research_can_start(current, id, slot, content)
                        && previous.is_none_or(|old| !research_can_start(old, id, slot, content))
                    {
                        units.push(id);
                    }
                }
            }
            AlertTrigger::ProductionComplete => {
                if let Some(previous) = previous {
                    for old_queue in &previous.economy.queues {
                        for job in old_queue.jobs.iter().filter(|job| {
                            matches!(job.stage, JobStage::Running | JobStage::OutputBlocked)
                        }) {
                            let still_running = current
                                .economy
                                .queues
                                .iter()
                                .find(|queue| queue.producer == old_queue.producer)
                                .is_some_and(|queue| queue.jobs.iter().any(|now| now.id == job.id));
                            let output_produced = output_evidence(
                                previous,
                                current,
                                old_queue.producer,
                                &job.recipe,
                                content,
                            );
                            if !still_running
                                && output_produced
                                && current
                                    .units
                                    .get(&old_queue.producer.0)
                                    .is_some_and(|unit| unit.owner_slot == slot)
                            {
                                units.push(old_queue.producer.0);
                            }
                        }
                    }
                }
            }
            AlertTrigger::GathererWaiting(seconds) => {
                let tick = current.last_applied_tick.unwrap_or_default();
                let mut waiting_units = BTreeSet::new();
                for order in &current.economy.orders {
                    let owned = current
                        .units
                        .get(&order.unit.0)
                        .is_some_and(|unit| unit.owner_slot == slot);
                    let key = (rule.id.clone(), order.unit.0);
                    if owned && matches!(order.stage, GatherStage::Waiting { .. }) {
                        waiting_units.insert(order.unit.0);
                        let started = *runtime.wait_started.entry(key).or_insert(tick);
                        let waited_ticks = tick.saturating_sub(started);
                        if waited_ticks as f64 / current.tick_hz.max(1) as f64 > *seconds as f64 {
                            units.push(order.unit.0);
                        }
                    } else {
                        runtime.wait_started.remove(&key);
                    }
                }
                runtime.wait_started.retain(|(rule_id, unit), _| {
                    rule_id != &rule.id || waiting_units.contains(unit)
                });
            }
            // API 0.2.4 (row H4): the state triggers.
            AlertTrigger::ConstructionComplete => units.extend(alert_state::construction_complete(
                current, previous, slot, rule, runtime,
            )),
            AlertTrigger::SupplyShort(_) => units.extend(alert_state::supply_short(
                current, previous, slot, rule, runtime,
            )),
            AlertTrigger::SupplyRestored(_) => units.extend(alert_state::supply_restored(
                current, previous, slot, rule, runtime,
            )),
            AlertTrigger::InsufficientFunds(_) => units.extend(alert_state::insufficient_funds(
                current, previous, slot, content, rule, runtime,
            )),
            AlertTrigger::GathererIdle(_) => units.extend(alert_state::gatherer_idle(
                current, slot, content, rule, runtime,
            )),
            AlertTrigger::SlotDisconnected => units.extend(alert_connection::slot_disconnected(
                current, previous, slot, rule, runtime,
            )),
            AlertTrigger::SlotReconnected => units.extend(alert_connection::slot_reconnected(
                current, previous, slot, rule, runtime,
            )),
        }
        // An alert of the whole slot has no unit (the unit of the event is 0).
        let slot_supply = matches!(
            &rule.trigger,
            AlertTrigger::SupplyShort(_)
                | AlertTrigger::SupplyRestored(_)
                | AlertTrigger::SlotDisconnected
                | AlertTrigger::SlotReconnected
        );
        if !matches!(
            &rule.trigger,
            AlertTrigger::OwnUnitDestroyed | AlertTrigger::OwnUnitDamaged
        ) {
            units.retain(|unit| {
                (slot_supply && *unit == 0)
                    || current
                        .units
                        .get(unit)
                        .is_some_and(|record| record.owner_slot == slot)
            });
        }
        units.retain(|id| {
            // Slot supply has no unit type or offscreen position to filter.
            if slot_supply && *id == 0 {
                return rule.units.is_empty();
            }
            let unit = current
                .units
                .get(id)
                .or_else(|| previous.and_then(|old| old.units.get(id)));
            let matches_type = rule.units.is_empty()
                || unit.is_some_and(|unit| rule.units.contains(&unit.content_id));
            matches_type
                && (!rule.offscreen_only || visible.is_some_and(|visible| !visible.contains(id)))
        });
        // `kind: State` (API 0.2.4, row H6): only a start raises an event. A unit for which the
        // trigger still holds keeps its row (`state_updates`), and the row leaves `clear_after`
        // seconds after the trigger ended.
        if rule.kind == turts_mod_api::AlertKind::State {
            let held: BTreeSet<u32> = units.iter().copied().collect();
            let active = runtime.state_active.entry(rule.id.clone()).or_default();
            let clear_after = f64::from(rule.clear_after.unwrap_or(0.0));
            for unit in active.iter() {
                runtime.state_updates.push(StateUpdate {
                    rule_id: rule.id.clone(),
                    unit: *unit,
                    held: held.contains(unit),
                    clear_after,
                });
            }
            units.retain(|unit| !active.contains(unit));
            *active = held;
        }
        if units.is_empty() {
            continue;
        }
        let last = runtime.cooldowns.get(&rule.id).copied();
        let cooldown = if slot_supply {
            rule.cooldown.max(0.0)
        } else {
            rule.cooldown.max(1.0)
        };
        if last.is_some_and(|last| now - last < f64::from(cooldown)) {
            continue;
        }
        runtime.cooldowns.insert(rule.id.clone(), now);
        let mut seen = BTreeSet::new();
        for unit in units {
            if unit != 0 && !seen.insert(unit) {
                continue;
            }
            let own_position = if slot_supply && unit == 0 {
                None
            } else {
                current
                    .units
                    .get(&unit)
                    .or_else(|| previous.and_then(|old| old.units.get(&unit)))
                    .and_then(|record| record.samples.back().map(|(_, pos)| *pos))
            };
            // `focus` (API 0.2.4, row H22): the camera goes to an own unit of the listed types.
            let position = rule
                .focus
                .as_deref()
                .and_then(|focus| focus_position(current, slot, focus, own_position))
                .or(own_position);
            if position.is_some_and(|position| {
                events.iter().any(|event: &AlertEvent| {
                    event.rule_id == rule.id
                        && event.position.is_some_and(|prior| {
                            distance_squared(prior, position)
                                <= rule.coalesce_radius.max(0.0).powi(2)
                        })
                })
            }) {
                continue;
            }
            // `sound_when: QueueEmpty` (API 0.2.4, row H21): the line always shows; the sound plays
            // only when the producer of the event has no job left after this completion.
            let queue_busy = rule.sound_when == turts_mod_api::SoundWhen::QueueEmpty
                && current
                    .economy
                    .queues
                    .iter()
                    .any(|queue| queue.producer.0 == unit && !queue.jobs.is_empty());
            events.push(AlertEvent {
                rule_id: rule.id.clone(),
                text: alert_text(&rule.text, unit, current, previous, content),
                sound: if queue_busy { None } else { rule.sound.clone() },
                minimap_ping: rule.minimap_ping,
                unit,
                position,
                priority: rule.priority,
                select: rule.select_on_click && unit != 0,
            });
        }
    }
    events.sort_by(|left, right| {
        right
            .priority
            .cmp(&left.priority)
            .then_with(|| left.rule_id.cmp(&right.rule_id))
    });
    events
}

/// Keep the rows of the `State` rules: a row stays while its trigger holds (its time `at` is the
/// present time), and it leaves `clear_after` seconds after the trigger ended (`at` is set so that
/// `fresh_entries` drops it then, and `ended` marks it).
fn apply_state_updates(
    rows: &mut [serde_json::Value],
    updates: &[StateUpdate],
    now: f64,
    row_secs: f64,
) {
    for update in updates {
        for row in rows.iter_mut().filter(|row| {
            row.get("id").and_then(serde_json::Value::as_str) == Some(&update.rule_id)
                && row.get("unit").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(update.unit))
                && row.get("ended").is_none()
        }) {
            if update.held {
                row["at"] = serde_json::json!(now);
            } else {
                row["at"] = serde_json::json!(now - row_secs + update.clear_after);
                row["ended"] = serde_json::json!(true);
            }
        }
    }
}

/// The text of an alert. `{unit}` (API 0.2.4, row H17) is the name of the unit of the event; an event
/// of the whole slot (unit 0) has no unit, and `{unit}` gives the empty text.
fn alert_text(
    text: &str,
    unit: u32,
    current: &Replica,
    previous: Option<&Replica>,
    content: &crate::content::ClientContent,
) -> String {
    if !text.contains("{unit}") {
        return text.to_string();
    }
    let name = current
        .units
        .get(&unit)
        .or_else(|| previous.and_then(|old| old.units.get(&unit)))
        .and_then(|record| turts_mod_api::ContentId::parse(&record.content_id).ok())
        .and_then(|id| content.catalog.units.get(&id))
        .map_or("", |definition| definition.name.as_str());
    text.replace("{unit}", name)
}

/// The place that `focus` names: the first listed unit type of which the slot has a finished unit,
/// and of those the unit nearest to `near` (the unit id breaks a tie only).
fn focus_position(
    current: &Replica,
    slot: u8,
    focus: &[String],
    near: Option<turts_net_protocol::Pos>,
) -> Option<turts_net_protocol::Pos> {
    for kind in focus {
        let mut best: Option<(f32, u32, turts_net_protocol::Pos)> = None;
        for (&id, unit) in &current.units {
            if unit.owner_slot != slot || unit.content_id != *kind || current.is_site(id) {
                continue;
            }
            let Some(&(_, pos)) = unit.samples.back() else {
                continue;
            };
            let distance = near.map_or(0.0, |near| distance_squared(near, pos));
            if best.is_none_or(|(d, other, _)| distance < d || (distance == d && id < other)) {
                best = Some((distance, id, pos));
            }
        }
        if let Some((_, _, pos)) = best {
            return Some(pos);
        }
    }
    None
}

fn research_can_start(
    replica: &Replica,
    station_id: u32,
    slot: u8,
    content: &crate::content::ClientContent,
) -> bool {
    let Some(unit) = replica
        .units
        .get(&station_id)
        .filter(|unit| unit.owner_slot == slot)
    else {
        return false;
    };
    let Ok(unit_id) = turts_mod_api::ContentId::parse(&unit.content_id) else {
        return false;
    };
    let Some(station) = content
        .catalog
        .units
        .get(&unit_id)
        .and_then(|unit| unit.research.as_ref())
    else {
        return false;
    };
    let completed = replica
        .research
        .iter()
        .find(|record| record.slot.0 == slot)
        .map(|record| &record.completed);
    let queue = replica
        .economy
        .queues
        .iter()
        .find(|queue| queue.producer.0 == station_id);
    let queue_enabled = queue.is_none_or(|queue| queue.enabled);
    let queue_len = queue.map_or(0, |queue| queue.jobs.len());
    let queue_has_room = queue_len < usize::from(station.queue_capacity);
    station.technologies.iter().any(|technology_id| {
        let done = completed.is_some_and(|items| items.contains(&technology_id.to_string()));
        let Some(technology) = content.catalog.technologies.get(technology_id) else {
            return false;
        };
        let prerequisites_met = technology.prerequisites.iter().all(|prerequisite| {
            completed.is_some_and(|items| items.contains(&prerequisite.to_string()))
        });
        let in_progress = replica.economy.queues.iter().any(|queue| {
            replica
                .units
                .get(&queue.producer.0)
                .is_some_and(|producer| producer.owner_slot == slot)
                && queue
                    .jobs
                    .iter()
                    .any(|job| job.recipe == technology.id.to_string())
        });
        let costs_met = research_costs_affordable(replica, station_id, &technology.costs);
        !done && !in_progress && prerequisites_met && queue_enabled && queue_has_room && costs_met
    })
}

fn research_completion_producer(
    current: &Replica,
    previous: &Replica,
    slot: u8,
    technology: &str,
    content: &crate::content::ClientContent,
) -> Option<u32> {
    // A completed technology is often removed from the queue in the same
    // snapshot that adds it to ResearchRecord, so inspect both sides of the
    // transition. The queue's producer identifies the station whose location
    // should receive the completion ping.
    for replica in [previous, current] {
        for queue in &replica.economy.queues {
            if !queue.jobs.iter().any(|job| job.recipe == technology) {
                continue;
            }
            let producer = queue.producer.0;
            let owner = current
                .units
                .get(&producer)
                .or_else(|| previous.units.get(&producer));
            if owner.is_some_and(|unit| unit.owner_slot == slot)
                && current
                    .units
                    .get(&producer)
                    .or_else(|| previous.units.get(&producer))
                    .is_some_and(|unit| {
                        turts_mod_api::ContentId::parse(&unit.content_id)
                            .ok()
                            .and_then(|id| content.catalog.units.get(&id))
                            .is_some_and(|definition| definition.research.is_some())
                    })
            {
                return Some(producer);
            }
        }
    }

    // Some servers may publish the completion record without retaining its
    // originating job. Fall back only to an actually owned research station.
    current.units.iter().find_map(|(&id, unit)| {
        if unit.owner_slot != slot {
            return None;
        }
        let content_id = turts_mod_api::ContentId::parse(&unit.content_id).ok()?;
        content
            .catalog
            .units
            .get(&content_id)
            .filter(|definition| definition.research.is_some())
            .map(|_| id)
    })
}

fn research_costs_affordable(
    replica: &Replica,
    station_id: u32,
    costs: &[turts_mod_api::ResolvedCost],
) -> bool {
    use turts_mod_api::CostSource;
    let mut required = BTreeMap::<(CostSource, turts_mod_api::ContentId), u128>::new();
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
            CostSource::SlotBalance => replica
                .economy
                .balances
                .iter()
                .find(|balance| balance.resource == resource)
                .and_then(|balance| balance.on_hand.checked_sub(balance.reserved)),
            CostSource::ProducerInventory => replica
                .economy
                .inventories
                .iter()
                .find(|inventory| {
                    inventory.unit.0 == station_id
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

fn inventory_amount(
    replica: &Replica,
    unit: turts_net_protocol::UnitId,
    item: &str,
    output_only: bool,
) -> u64 {
    replica
        .economy
        .inventories
        .iter()
        .filter(|inventory| {
            inventory.unit == unit
                && (!output_only || inventory.port == turts_net_protocol::InventoryPort::Output)
        })
        .flat_map(|inventory| inventory.items.iter())
        .filter(|balance| balance.resource == item)
        .map(|balance| balance.on_hand)
        .sum()
}

fn output_evidence(
    previous: &Replica,
    current: &Replica,
    producer: turts_net_protocol::UnitId,
    recipe: &str,
    content: &crate::content::ClientContent,
) -> bool {
    let Ok(recipe_id) = turts_mod_api::ContentId::parse(recipe) else {
        return false;
    };
    if let Some(production) = content.catalog.production.get(&recipe_id) {
        let output_id = production.output_unit.to_string();
        let Some(owner_slot) = previous.units.get(&producer.0).map(|unit| unit.owner_slot) else {
            return false;
        };
        let before = previous
            .units
            .values()
            .filter(|unit| unit.owner_slot == owner_slot && unit.content_id == output_id)
            .count();
        let after = current
            .units
            .values()
            .filter(|unit| unit.owner_slot == owner_slot && unit.content_id == output_id)
            .count();
        if after > before {
            return true;
        }
    }
    content
        .catalog
        .recipes
        .get(&recipe_id)
        .is_some_and(|recipe| {
            !recipe.outputs.is_empty()
                && recipe.outputs.iter().all(|output| {
                    let before =
                        inventory_amount(previous, producer, &output.item.to_string(), true);
                    let after = inventory_amount(current, producer, &output.item.to_string(), true);
                    after.saturating_sub(before) >= output.amount
                })
        })
}

fn distance_squared(a: turts_net_protocol::Pos, b: turts_net_protocol::Pos) -> f32 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}

/// `kind: State`, `clear_after`, `{unit}` and `focus` of an alert rule (API 0.2.4, rows H6, H17, H22).
#[cfg(test)]
mod alert_kind_tests {
    use super::*;
    use std::collections::VecDeque;
    use turts_mod_api::{AlertDef, AlertKind, SoundWhen};

    fn rule(trigger: AlertTrigger, kind: AlertKind) -> AlertDef {
        AlertDef {
            offscreen_only: false,
            id: "rule".into(),
            trigger,
            sound: None,
            text: "text".into(),
            minimap_ping: false,
            cooldown: 0.0,
            priority: 0,
            coalesce_radius: 0.0,
            units: Vec::new(),
            kind,
            clear_after: None,
            select_on_click: false,
            focus: None,
            sound_when: SoundWhen::Always,
        }
    }

    fn unit(content: &str, slot: u8, x: f32, y: f32) -> crate::replica::UnitReplica {
        crate::replica::UnitReplica {
            content_id: content.into(),
            owner_slot: slot,
            facing: None,
            samples: VecDeque::from([(1, turts_net_protocol::Pos { x, y })]),
        }
    }

    fn catalog_with_names() -> crate::content::ClientContent {
        let mut content = crate::content::ClientContent::default();
        let mut worker = turts_mod_api::ResolvedUnit {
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
            id: turts_mod_api::ContentId::parse("test:worker").unwrap(),
            name: "Villager".into(),
            footprint: turts_mod_api::Footprint::Circle { radius: 1.0 },
            movement: None,
            inventory: None,
            gatherer: Some(turts_mod_api::ResolvedGatherer {
                items: vec![turts_mod_api::ContentId::parse("test:wood").unwrap()],
                gather_per_second: 1,
                gather_per_second_milli: None,
                pass_own_gatherers: false,
                unload_per_second: 1,
                interaction_range: 1.0,
            }),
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
        };
        worker.id = turts_mod_api::ContentId::parse("test:worker").unwrap();
        content.catalog.units.insert(worker.id.clone(), worker);
        content
    }

    /// An own gatherer with no order: `GathererIdle(0.0)` holds from the first frame.
    fn idle_replica(with_worker: bool) -> Replica {
        let mut replica = Replica::new(20);
        if with_worker {
            replica.units.insert(1, unit("test:worker", 0, 3.0, 4.0));
        }
        replica
    }

    fn run(
        replica: &Replica,
        rule: &AlertDef,
        runtime: &mut FeedbackRuntime,
        now: f64,
    ) -> Vec<AlertEvent> {
        let content = catalog_with_names();
        collect_alert_events(
            replica,
            None,
            0,
            &content,
            std::slice::from_ref(rule),
            now,
            runtime,
            None,
        )
    }

    /// Red when a `State` rule raises a new event each time its cooldown ends while the trigger
    /// still holds (the `Event` behaviour), or never reports the unit as held and then ended.
    #[test]
    fn a_state_alert_comes_once_while_its_trigger_holds_and_reports_the_end() {
        let state = rule(AlertTrigger::GathererIdle(0.0), AlertKind::State);
        let mut runtime = FeedbackRuntime::default();
        let idle = idle_replica(true);
        assert_eq!(run(&idle, &state, &mut runtime, 10.0).len(), 1, "the start");
        assert!(runtime.state_updates.is_empty());
        assert!(
            run(&idle, &state, &mut runtime, 30.0).is_empty(),
            "the trigger still holds after the cooldown: no second event"
        );
        assert_eq!(
            runtime.state_updates,
            vec![StateUpdate {
                rule_id: "rule".into(),
                unit: 1,
                held: true,
                clear_after: 0.0
            }]
        );
        runtime.state_updates.clear();
        let mut with_clear = state.clone();
        with_clear.clear_after = Some(2.5);
        assert!(run(&idle_replica(false), &with_clear, &mut runtime, 31.0).is_empty());
        assert_eq!(
            runtime.state_updates,
            vec![StateUpdate {
                rule_id: "rule".into(),
                unit: 1,
                held: false,
                clear_after: 2.5
            }],
            "the end, with the clear_after of the rule"
        );
        // The same unit idle again later is a new start.
        runtime.state_updates.clear();
        assert_eq!(run(&idle, &state, &mut runtime, 60.0).len(), 1);
    }

    /// Red when a row of a held state leaves after `alert_row_secs` anyway, when an ended row leaves
    /// at once or never (the time of `clear_after`), or when an ended row comes back to life.
    #[test]
    fn the_row_of_a_state_alert_stays_while_it_holds_and_leaves_clear_after_the_end() {
        let update = |held, clear_after| StateUpdate {
            rule_id: "rule".into(),
            unit: 1,
            held,
            clear_after,
        };
        let mut rows = vec![
            serde_json::json!({"id": "rule", "unit": 1, "at": 10.0}),
            serde_json::json!({"id": "rule", "unit": 2, "at": 10.0}),
            serde_json::json!({"id": "other", "unit": 1, "at": 10.0}),
        ];
        // 50 s later, the trigger still holds for the unit 1: its row is fresh again.
        apply_state_updates(&mut rows, &[update(true, 3.0)], 60.0, 20.0);
        assert_eq!(fresh_entries(&rows, 61.0, 20.0).len(), 1);
        assert_eq!(rows[0]["at"], serde_json::json!(60.0));
        // The trigger ends at 70 s with clear_after 3 s: the row leaves at 73 s.
        apply_state_updates(&mut rows, &[update(false, 3.0)], 70.0, 20.0);
        assert_eq!(fresh_entries(&rows, 72.9, 20.0).len(), 1);
        assert!(fresh_entries(&rows, 73.1, 20.0).is_empty());
        // A later update does not bring an ended row back.
        apply_state_updates(&mut rows, &[update(true, 3.0)], 80.0, 20.0);
        assert!(fresh_entries(&rows, 81.0, 20.0).is_empty());
        // The rows of other units and rules are not touched.
        assert_eq!(rows[1]["at"], serde_json::json!(10.0));
        assert_eq!(rows[2]["at"], serde_json::json!(10.0));
    }

    /// The same sequence with `kind: Event`: the rule raises an event each time the cooldown ends.
    #[test]
    fn an_event_alert_repeats_after_its_cooldown() {
        let event = rule(AlertTrigger::GathererIdle(0.0), AlertKind::Event);
        let mut runtime = FeedbackRuntime::default();
        let idle = idle_replica(true);
        assert_eq!(run(&idle, &event, &mut runtime, 10.0).len(), 1);
        assert_eq!(run(&idle, &event, &mut runtime, 30.0).len(), 1);
        assert!(runtime.state_updates.is_empty());
    }

    /// Red when `{unit}` stays in the text or shows the content id instead of the name.
    #[test]
    fn the_unit_placeholder_is_the_name_of_the_unit() {
        let mut event = rule(AlertTrigger::GathererIdle(0.0), AlertKind::Event);
        event.text = "{unit} is idle".into();
        let events = run(
            &idle_replica(true),
            &event,
            &mut FeedbackRuntime::default(),
            10.0,
        );
        assert_eq!(events[0].text, "Villager is idle");
        event.text = "no placeholder".into();
        let events = run(
            &idle_replica(true),
            &event,
            &mut FeedbackRuntime::default(),
            10.0,
        );
        assert_eq!(events[0].text, "no placeholder");
    }

    /// Red when `focus` is ignored, when the camera goes to a unit of another slot or to a site,
    /// or when the nearest unit of the first listed type is not the one that wins.
    #[test]
    fn focus_names_the_own_unit_that_the_camera_goes_to() {
        let mut replica = idle_replica(true);
        replica.units.insert(5, unit("test:hq", 0, 50.0, 50.0));
        replica.units.insert(6, unit("test:hq", 0, 10.0, 10.0));
        replica.units.insert(7, unit("test:hq", 1, 3.0, 4.0));
        let mut focused = rule(AlertTrigger::GathererIdle(0.0), AlertKind::Event);
        focused.focus = Some(vec!["test:hq".into()]);
        let events = run(&replica, &focused, &mut FeedbackRuntime::default(), 10.0);
        assert_eq!(
            events[0].position,
            Some(turts_net_protocol::Pos { x: 10.0, y: 10.0 }),
            "the own hq nearest to the event, not the hq of slot 1 at the event"
        );
        assert_eq!(events[0].unit, 1, "the event unit stays");
        let mut missing = focused.clone();
        missing.focus = Some(vec!["test:nothing".into(), "test:hq".into()]);
        let events = run(&replica, &missing, &mut FeedbackRuntime::default(), 10.0);
        assert_eq!(
            events[0].position,
            Some(turts_net_protocol::Pos { x: 10.0, y: 10.0 }),
            "a listed type with no unit is skipped"
        );
        let mut none = focused;
        none.focus = Some(vec!["test:nothing".into()]);
        let events = run(&replica, &none, &mut FeedbackRuntime::default(), 10.0);
        assert_eq!(
            events[0].position,
            Some(turts_net_protocol::Pos { x: 3.0, y: 4.0 }),
            "no unit of any listed type: the place of the event"
        );
    }
}

/// The connection triggers (API 0.2.4, row H4), with the fixtures of the alert tests.
#[cfg(test)]
mod stub_tests {
    use super::*;
    use std::collections::VecDeque;
    use turts_mod_api::{AlertDef, AlertKind, SoundWhen};

    fn rule(trigger: AlertTrigger) -> AlertDef {
        AlertDef {
            offscreen_only: false,
            id: "stub".into(),
            trigger,
            sound: None,
            text: "text".into(),
            minimap_ping: false,
            cooldown: 0.0,
            priority: 0,
            coalesce_radius: 0.0,
            units: Vec::new(),
            kind: AlertKind::Event,
            clear_after: None,
            select_on_click: false,
            focus: None,
            sound_when: SoundWhen::Always,
        }
    }

    /// A replica of slot 0 that holds `connections` in its match state at `tick`.
    fn replica_with(connections: Vec<turts_net_protocol::SlotConnection>, tick: u32) -> Replica {
        use crate::replica::ReplicaContext;
        let mut replica = Replica::new(20);
        replica.set_context(ReplicaContext::new(
            crate::content::ClientContent::default(),
            0,
        ));
        replica.apply_snapshot(
            &turts_net_protocol::Snapshot {
                tick,
                records: turts_net_protocol::SnapshotRecords {
                    match_state: Some(turts_net_protocol::MatchState {
                        connections,
                        outcomes: vec![],
                    }),
                    ..Default::default()
                },
                ..Default::default()
            },
            bevy::platform::time::Instant::now(),
        );
        replica
    }

    fn row(slot: u8, connected: bool, forfeit: Option<u32>) -> turts_net_protocol::SlotConnection {
        turts_net_protocol::SlotConnection {
            slot: turts_net_protocol::SlotId(slot),
            connected,
            since_tick: 10,
            forfeit_tick: forfeit,
        }
    }

    fn alerts(
        trigger: AlertTrigger,
        kind: AlertKind,
        current: &Replica,
        previous: Option<&Replica>,
    ) -> usize {
        let mut rule = rule(trigger);
        rule.kind = kind;
        collect_alert_events(
            current,
            previous,
            0,
            &crate::content::ClientContent::default(),
            &[rule],
            10.0,
            &mut FeedbackRuntime::default(),
            None,
        )
        .len()
    }

    /// A match against the computer has no connection rows: neither trigger raises an alert, and
    /// nothing is away. Red when a trigger raises an alert without a row.
    #[test]
    fn connection_triggers_raise_nothing_in_a_match_with_no_connection_rows() {
        let before = replica_with(vec![], 5);
        let after = replica_with(vec![], 6);
        assert!(after.away_slots().is_empty());
        for trigger in [
            AlertTrigger::SlotDisconnected,
            AlertTrigger::SlotReconnected,
        ] {
            assert_eq!(alerts(trigger, AlertKind::Event, &after, Some(&before)), 0);
        }
    }

    /// The other human goes away: one `SlotDisconnected` alert. It does not repeat while the slot
    /// stays away, and it does not fire for the own slot. The slot comes back: one
    /// `SlotReconnected` alert. Red when either trigger is the stub (returns no unit).
    #[test]
    fn the_other_human_leaving_and_returning_raises_one_alert_each() {
        let together = replica_with(vec![row(0, true, None), row(1, true, None)], 20);
        let away = replica_with(vec![row(0, true, None), row(1, false, Some(1220))], 30);
        let still_away = replica_with(vec![row(0, true, None), row(1, false, Some(1220))], 31);
        let back = replica_with(vec![row(0, true, None), row(1, true, None)], 40);
        let own_away = replica_with(vec![row(0, false, Some(1220)), row(1, true, None)], 30);
        assert_eq!(away.away_slots(), vec![(1, Some(1220))]);
        assert_eq!(
            alerts(
                AlertTrigger::SlotDisconnected,
                AlertKind::Event,
                &away,
                Some(&together)
            ),
            1
        );
        assert_eq!(
            alerts(
                AlertTrigger::SlotDisconnected,
                AlertKind::Event,
                &still_away,
                Some(&away)
            ),
            0,
            "the start raises the event, the wait does not"
        );
        assert_eq!(
            alerts(
                AlertTrigger::SlotDisconnected,
                AlertKind::Event,
                &own_away,
                Some(&together)
            ),
            0,
            "an alert tells about the other human, not about the own slot"
        );
        assert_eq!(
            alerts(
                AlertTrigger::SlotReconnected,
                AlertKind::Event,
                &back,
                Some(&still_away)
            ),
            1
        );
        assert_eq!(
            alerts(
                AlertTrigger::SlotReconnected,
                AlertKind::Event,
                &still_away,
                Some(&away)
            ),
            0
        );
    }

    /// A forfeited slot stays away: it has no forfeit tick, no time is left, and it never
    /// `SlotReconnected`. The seconds left count down from the forfeit tick (20 ticks a second).
    #[test]
    fn the_time_left_counts_down_to_the_forfeit_tick() {
        let away = replica_with(vec![row(0, true, None), row(1, false, Some(1220))], 20);
        assert_eq!(
            away.away_seconds_left(),
            Some(60),
            "1200 ticks at 20 a second"
        );
        let later = replica_with(vec![row(0, true, None), row(1, false, Some(1220))], 1201);
        assert_eq!(later.away_seconds_left(), Some(1), "19 ticks left reads 1");
        let forfeited = replica_with(vec![row(0, true, None), row(1, false, None)], 1300);
        assert_eq!(forfeited.away_seconds_left(), None);
        assert_eq!(forfeited.away_slots(), vec![(1, None)]);
    }

    #[test]
    fn fx9_visible_damage_does_not_consume_the_offscreen_warning_cooldown() {
        let mut previous = Replica::new(20);
        previous.units.insert(
            1,
            crate::replica::UnitReplica {
                content_id: "test:building".into(),
                owner_slot: 0,
                facing: None,
                samples: VecDeque::from([(1, turts_net_protocol::Pos { x: 0., y: 0. })]),
            },
        );
        previous.healths.push(turts_net_protocol::HealthRecord {
            unit: turts_net_protocol::UnitId(1),
            current: 100,
            max: 100,
        });
        let mut current = previous.clone();
        current.healths[0].current = 90;
        let mut rule = rule(AlertTrigger::OwnUnitDamaged);
        rule.offscreen_only = true;
        rule.cooldown = 10.;
        rule.units = vec!["test:building".into()];
        let mut runtime = FeedbackRuntime::default();
        let content = crate::content::ClientContent::default();
        let visible = BTreeSet::from([1]);
        let outside = BTreeSet::new();
        assert!(
            collect_alert_events(
                &current,
                Some(&previous),
                0,
                &content,
                std::slice::from_ref(&rule),
                0.,
                &mut runtime,
                Some(&visible)
            )
            .is_empty()
        );
        assert!(runtime.cooldowns.is_empty());
        assert_eq!(
            collect_alert_events(
                &current,
                Some(&previous),
                0,
                &content,
                std::slice::from_ref(&rule),
                1.,
                &mut runtime,
                Some(&outside)
            )
            .len(),
            1
        );
        assert!(
            collect_alert_events(
                &current,
                Some(&previous),
                0,
                &content,
                std::slice::from_ref(&rule),
                2.,
                &mut runtime,
                Some(&outside)
            )
            .is_empty()
        );
        assert_eq!(
            collect_alert_events(
                &current,
                Some(&previous),
                0,
                &content,
                &[rule],
                12.,
                &mut runtime,
                Some(&outside)
            )
            .len(),
            1
        );
    }
}

#[cfg(test)]
mod refusal_words_tests {
    use super::*;
    use crate::{
        acquire::Acquired,
        commands::SentOrderLedger,
        ingest::{CommandResults, ReplicaState, WelcomeInfo},
        join::AcquiredPackages,
        replica::UnitReplica,
    };
    use std::collections::{HashMap, VecDeque};
    use turts_mod_api::{
        Behaviour, CancelRefunds, ContentId, OrderDef, PaymentPolicy, RefundRatio,
        ResolvedProduction, ResolvedTechnology, TargetKind,
    };
    use turts_net_protocol::{OrderEnvelope, OrderTarget, Pos, QueueMode, UnitId, UnitRefusal};

    fn refunds() -> CancelRefunds {
        let all = RefundRatio {
            numerator: 1,
            denominator: 1,
        };
        CancelRefunds {
            queued: all,
            running: all,
            output_blocked: all,
            destroyed: RefundRatio::ZERO,
        }
    }

    fn envelope(target: OrderTarget) -> OrderEnvelope {
        OrderEnvelope {
            order: "muster:order_train".into(),
            units: vec![UnitId(6)],
            target,
            queue: QueueMode::Replace,
            group: 0,
        }
    }

    /// A package with one order "Train", one recipe that needs the technology "Forging", and a
    /// producer unit in the replica. The own slot is 0.
    fn app_with(ledger: SentOrderLedger) -> App {
        let mut acquired = Acquired {
            lockfile_hash: String::new(),
            visuals: HashMap::new(),
            map_size: (64.0, 64.0),
            unit_names: HashMap::from([("muster:producer".to_owned(), "Producer".to_owned())]),
            content: Default::default(),
            presentation: Default::default(),
            verified_root_mod: None,
        };
        let catalog = &mut acquired.content.catalog;
        let order_id = ContentId::parse("muster:order_train").unwrap();
        catalog.orders.insert(
            order_id.clone(),
            OrderDef {
                id: order_id.local.clone(),
                name: "Train".into(),
                behaviour: Behaviour::Produce,
                target: TargetKind::Content,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: vec![],
                description: String::new(),
            },
        );
        let forging = ContentId::parse("muster:forging").unwrap();
        catalog.technologies.insert(
            forging.clone(),
            ResolvedTechnology {
                id: forging.clone(),
                name: "Forging".into(),
                prerequisites: vec![],
                duration_ms: 1_000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
                effects: vec![],
            },
        );
        let recipe = ContentId::parse("muster:scout_recipe").unwrap();
        catalog.production.insert(
            recipe.clone(),
            ResolvedProduction {
                id: recipe,
                name: "Scout".into(),
                output_unit: ContentId::parse("muster:scout").unwrap(),
                duration_ms: 4_000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: refunds(),
                requires: vec![forging],
            },
        );
        let mut replica = crate::replica::Replica::new(20);
        replica.units.insert(
            6,
            UnitReplica {
                content_id: "muster:producer".into(),
                owner_slot: 0,
                facing: None,
                samples: VecDeque::from([(1, Pos { x: 0.0, y: 0.0 })]),
            },
        );
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<AudioFeed>()
            .init_resource::<CommandResults>()
            .insert_resource(AcquiredPackages(acquired))
            .insert_resource(ReplicaState {
                replica: Some(replica),
                welcome: Some(WelcomeInfo {
                    slot: 0,
                    tick: 1,
                    tick_hz: 20,
                    match_id: 1,
                }),
                ..Default::default()
            })
            .insert_resource(ledger)
            .add_plugins(FeedbackPlugin);
        // The first frame joins the match: the results that exist now are not news.
        app.update();
        app
    }

    fn notices_after(app: &mut App, result: CommandResult) -> Vec<String> {
        app.world_mut()
            .resource_mut::<CommandResults>()
            .0
            .push(result);
        app.update();
        app.world()
            .resource::<FrameFeedback>()
            .notices
            .iter()
            .filter_map(|notice| notice["text"].as_str().map(str::to_owned))
            .collect()
    }

    fn refused(seq: u32) -> CommandResult {
        CommandResult::Order {
            seq,
            tick: 2,
            accepted: vec![],
            refused: vec![UnitRefusal {
                unit: UnitId(6),
                reason: CommandRejectReason::PrerequisitesMissing,
            }],
            envelope: None,
            job_id: None,
        }
    }

    /// The notice of a refused produce order names the order and the missing prerequisite. Red when
    /// the notice path does not read the ledger of the sent orders: the line is then only the
    /// package text of the key, with no order and no name.
    #[test]
    fn a_refused_produce_order_names_the_order_and_the_missing_technology() {
        let mut ledger = SentOrderLedger::default();
        ledger.record(
            7,
            envelope(OrderTarget::Content("muster:scout_recipe".into())),
        );
        let mut app = app_with(ledger);
        assert_eq!(
            notices_after(&mut app, refused(7)),
            vec!["Producer: Train - A required building or research is missing: Forging"]
        );
    }

    /// An envelope refusal and a `Rejected` result take the same words. Red when the `Rejected` arm
    /// still pushes the bare text of the reason.
    #[test]
    fn a_rejected_result_names_the_order_and_the_missing_technology() {
        let mut ledger = SentOrderLedger::default();
        ledger.record(
            8,
            envelope(OrderTarget::ContentAtPoint {
                content: "muster:scout_recipe".into(),
                point: Pos { x: 1.0, y: 1.0 },
                facing: None,
            }),
        );
        let mut app = app_with(ledger);
        let rejected = CommandResult::Rejected {
            seq: 8,
            tick: 2,
            reason: CommandRejectReason::PrerequisitesMissing,
        };
        assert_eq!(
            notices_after(&mut app, rejected),
            vec!["Train - A required building or research is missing: Forging"]
        );
    }

    /// A refusal of an order that the ledger does not hold keeps the old words (no name is guessed),
    /// and a reason other than `PrerequisitesMissing` never gets a name.
    #[test]
    fn a_refusal_with_no_sent_order_keeps_the_plain_text() {
        let mut app = app_with(SentOrderLedger::default());
        assert_eq!(
            notices_after(&mut app, refused(99)),
            vec!["Producer: A required building or research is missing"]
        );
        assert_eq!(
            reason_text_naming(
                CommandRejectReason::QueueFull,
                &BTreeMap::new(),
                Some("Forging")
            ),
            "The order queue is full"
        );
    }

    /// The ledger keeps the newest order of a sequence number and is bounded.
    #[test]
    fn the_ledger_finds_the_newest_order_and_stays_bounded() {
        let mut ledger = SentOrderLedger::default();
        ledger.record(1, envelope(OrderTarget::None));
        ledger.record(1, envelope(OrderTarget::Point(Pos { x: 2.0, y: 3.0 })));
        assert_eq!(
            ledger.find(1).map(|order| order.target.clone()),
            Some(OrderTarget::Point(Pos { x: 2.0, y: 3.0 }))
        );
        for seq in 2..2000 {
            ledger.record(seq, envelope(OrderTarget::None));
        }
        assert!(ledger.find(1).is_none());
        assert!(ledger.find(1999).is_some());
    }
}

#[cfg(test)]
mod order_notice_tests {
    use super::{format_notice, with_order};

    /// Red when a refusal does not name the order that the server refused.
    #[test]
    fn a_refusal_names_the_order_and_keeps_the_reason_of_the_server() {
        let text = with_order(Some("Attack"), "That unit cannot do this.");
        assert_eq!(text, "Attack - That unit cannot do this.");
        assert_eq!(
            format_notice("Battle tank", &text, 2),
            "Battle tank (x2): Attack - That unit cannot do this."
        );
        assert_eq!(
            with_order(None, "That target is gone."),
            "That target is gone."
        );
        assert_eq!(with_order(Some("  "), "Blocked"), "Blocked");
    }

    /// Red when a notice starts with ": " because the unit has no name (HUD4, defect 1).
    #[test]
    fn a_notice_with_no_unit_name_is_the_order_and_the_reason_with_no_colon_prefix() {
        let text = with_order(Some("Cancel building site"), "That unit cannot do this.");
        for name in ["", "   "] {
            assert_eq!(
                format_notice(name, &text, 1),
                "Cancel building site - That unit cannot do this."
            );
            assert_eq!(
                format_notice(name, &text, 3),
                "Cancel building site - That unit cannot do this. (x3)"
            );
        }
        // With no order name either, the reason stands alone.
        assert_eq!(
            format_notice("", &with_order(None, "Blocked"), 1),
            "Blocked"
        );
    }

    /// Red when the name of a unit type can be empty and reach `format_notice` as an empty prefix.
    #[test]
    fn the_name_of_a_unit_for_a_notice_is_the_package_name_else_the_words_of_the_id() {
        use crate::acquire::Acquired;
        use std::collections::HashMap;
        let acquired = Acquired {
            lockfile_hash: "test".into(),
            verified_root_mod: None,
            visuals: HashMap::new(),
            map_size: (1.0, 1.0),
            unit_names: HashMap::from([
                ("p:named".into(), "Gun turret".into()),
                ("p:blank".into(), "  ".into()),
                ("p:empty_name".into(), String::new()),
            ]),
            content: Default::default(),
            presentation: Default::default(),
        };
        assert_eq!(super::notice_unit_name(&acquired, "p:named"), "Gun turret");
        // A package name of only spaces or nothing falls back to the words of the id.
        assert_eq!(super::notice_unit_name(&acquired, "p:blank"), "blank");
        assert_eq!(
            super::notice_unit_name(&acquired, "p:empty_name"),
            "empty name"
        );
        assert_eq!(
            super::notice_unit_name(&acquired, "p:other_unit"),
            "other unit"
        );
        // No name and no words: empty, so `format_notice` drops the name and the colon.
        assert_eq!(super::notice_unit_name(&acquired, "p:"), "");
        assert_eq!(super::notice_unit_name(&acquired, ""), "");
    }
}

/// T-79, rules 1, 3 and 5: the words of a local refusal of the interaction core.
#[cfg(test)]
mod local_refusal_tests {
    use super::*;
    use crate::{
        acquire::Acquired,
        ingest::{ReplicaState, WelcomeInfo},
        replica::{Replica, UnitReplica},
    };
    use std::collections::{HashMap, VecDeque};
    use turts_mod_api::{
        Behaviour, CancelRefunds, ContentId, OrderDef, PaymentPolicy, RefundRatio,
        ResolvedConstructor, ResolvedProduction, TargetKind,
    };
    use turts_net_protocol::Pos;

    fn order(catalog: &mut turts_mod_api::ContentCatalog, id: &str, name: &str) {
        let id = ContentId::parse(id).unwrap();
        catalog.orders.insert(
            id.clone(),
            OrderDef {
                id: id.local.clone(),
                name: name.into(),
                behaviour: Behaviour::Construct,
                target: TargetKind::ContentAtPoint,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: vec![],
                description: String::new(),
            },
        );
    }

    /// A package with the orders "Build" and "Cancel building site", a headquarters that builds
    /// the "Gun turret" recipe (it needs a Barracks), and the reason texts of the argument. The
    /// own slot is 0; unit 4 is the headquarters.
    fn fixture(reasons: &[(&str, &str)]) -> (Acquired, ReplicaState) {
        let mut acquired = Acquired {
            lockfile_hash: String::new(),
            visuals: HashMap::new(),
            map_size: (64.0, 64.0),
            unit_names: HashMap::from([
                ("muster:hq".to_owned(), "Field headquarters".to_owned()),
                ("muster:turret".to_owned(), "Gun turret".to_owned()),
            ]),
            content: Default::default(),
            presentation: Default::default(),
            verified_root_mod: None,
        };
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../mods/holdfast/interface/hud.ron");
        let mut interface: turts_mod_api::InterfaceDef =
            ron::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        interface.reasons = reasons
            .iter()
            .map(|(key, text)| ((*key).to_owned(), (*text).to_owned()))
            .collect();
        acquired.presentation.interface = Some(interface);
        let catalog = &mut acquired.content.catalog;
        order(catalog, "muster:order_build", "Build");
        order(catalog, "muster:order_cancel_site", "Cancel building site");
        let (hq, barracks, recipe) = (
            ContentId::parse("muster:hq").unwrap(),
            ContentId::parse("muster:barracks").unwrap(),
            ContentId::parse("muster:turret_recipe").unwrap(),
        );
        let mut unit = crate::widgets::sources::tests::resolved_unit("muster:hq", None);
        unit.constructor = Some(ResolvedConstructor {
            buildings: vec![recipe.clone()],
            concurrent_sites: 1,
            queue_capacity: 2,
            progress: Default::default(),
            when_short: vec![],
        });
        catalog.units.insert(hq, unit);
        let mut needed = crate::widgets::sources::tests::resolved_unit("muster:barracks", None);
        needed.name = "Barracks".into();
        catalog.units.insert(barracks.clone(), needed);
        let all = RefundRatio {
            numerator: 1,
            denominator: 1,
        };
        catalog.production.insert(
            recipe.clone(),
            ResolvedProduction {
                id: recipe,
                name: "Gun turret".into(),
                output_unit: ContentId::parse("muster:turret").unwrap(),
                duration_ms: 4_000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: CancelRefunds {
                    queued: all,
                    running: all,
                    output_blocked: all,
                    destroyed: RefundRatio::ZERO,
                },
                requires: vec![barracks],
            },
        );
        let mut replica = Replica::new(20);
        replica.units.insert(
            4,
            UnitReplica {
                content_id: "muster:hq".into(),
                owner_slot: 0,
                facing: None,
                samples: VecDeque::from([(1, Pos { x: 0.0, y: 0.0 })]),
            },
        );
        let state = ReplicaState {
            replica: Some(replica),
            welcome: Some(WelcomeInfo {
                slot: 0,
                tick: 1,
                tick_hz: 20,
                match_id: 1,
            }),
            ..Default::default()
        };
        (acquired, state)
    }

    const TEXTS: &[(&str, &str)] = &[
        ("site_near_building", "Too close to the {name}."),
        ("not_applicable", "That unit cannot do this."),
    ];

    /// Rule 1 and rule 3 for a refused building spot: the notice names the order and the building
    /// that is in the way. Red when the local notice shows the package text as it is ("Too close
    /// to the {name}."), or with no order name.
    #[test]
    fn a_refused_spot_names_the_order_and_the_building_in_the_way() {
        let (acquired, state) = fixture(TEXTS);
        let effect = serde_json::json!({
            "text_key": "site_near_building",
            "units": [4],
            "order": "muster:order_build",
            "blocker": "muster:hq",
        });
        let (text, units) = local_refusal("notice", &effect, &acquired, &state).unwrap();
        assert_eq!(text, "Build - Too close to the Field headquarters.");
        assert_eq!(units, vec![4]);
        assert_eq!(
            format_notice("Field headquarters", &text, 1),
            "Field headquarters: Build - Too close to the Field headquarters."
        );
    }

    /// Rule 3: an order that the selected unit cannot give is refused in the client, and the notice
    /// names the order as the notice of a server refusal does. Red when the order name is absent:
    /// "Gun turret: That unit cannot do this."
    #[test]
    fn an_order_that_the_unit_cannot_give_is_named_in_the_notice() {
        let (acquired, state) = fixture(TEXTS);
        let effect = serde_json::json!({
            "text_key": "no_applicable_order",
            "units": [9],
            "order": "muster:order_cancel_site",
            "blocker": null,
        });
        let (text, units) = local_refusal("notice", &effect, &acquired, &state).unwrap();
        assert_eq!(units, vec![9]);
        assert_eq!(
            format_notice("Gun turret", &text, 1),
            "Gun turret: Cancel building site - That unit cannot do this."
        );
    }

    /// Rule 1: no placeholder comes to the screen. For each reason key, a package text with
    /// `{name}` and a refusal that names no building give words with no brace: the local path
    /// and the path of a server refusal. Red when one path shows the text as the package wrote it.
    #[test]
    fn no_refusal_text_shows_a_placeholder_that_the_client_cannot_fill() {
        let texts: Vec<(&str, &str)> = turts_mod_api::keys::REASON_KEYS
            .iter()
            .map(|key| (*key, "Not here: the {name} is in the way."))
            .collect();
        let (acquired, state) = fixture(&texts);
        let overrides = &acquired.presentation.interface.as_ref().unwrap().reasons;
        for key in turts_mod_api::keys::REASON_KEYS {
            let effect = serde_json::json!({"text_key": key, "units": [4]});
            let (text, _) = local_refusal("notice", &effect, &acquired, &state).unwrap();
            assert_eq!(text, "Not here: the building is in the way.", "{key}");
        }
        for reason in CommandRejectReason::ALL {
            let text = reason_text_naming(*reason, overrides, None);
            assert!(!text.contains(['{', '}']), "{reason:?}: {text}");
        }
        assert_eq!(
            reason_text(CommandRejectReason::SiteNearBuilding, overrides),
            "Not here: the building is in the way."
        );
    }

    /// T-79 follow-up: a key or a click on a tile that is dim for lack of resources gives the notice
    /// AND counts for the alert rule `InsufficientFunds` (the rule `no_credits` of the fixture
    /// interface), through the real feedback system. The Gun turret costs 200 credits and the slot
    /// has 115. With an own Barracks the tile is dim for the credits: the notice names them and the
    /// alert comes. With no Barracks the tile is dim for the Barracks: the notice names it and no
    /// alert comes, although the credits are short too. Red when the refused tile does not reach
    /// the alert rule, or when each refused tile counts as a lack of resources.
    #[test]
    fn a_tile_that_is_dim_for_lack_of_resources_gives_the_notice_and_the_funds_alert() {
        use crate::{core_adapter::CoreRuntime, ingest::CommandResults, join::AcquiredPackages};
        let texts = [TEXTS, &[("insufficient_balance", "Not enough metals.")]].concat();
        for (barracks, alert, notice) in [
            (
                true,
                true,
                "Field headquarters: Gun turret - Not enough metals.",
            ),
            (
                false,
                false,
                "Field headquarters: Gun turret - Needs: Barracks",
            ),
        ] {
            let (mut acquired, mut state) = fixture(&texts);
            let credits = ContentId::parse("holdfast:credits").unwrap();
            acquired
                .content
                .catalog
                .production
                .get_mut(&ContentId::parse("muster:turret_recipe").unwrap())
                .unwrap()
                .costs = vec![turts_mod_api::ResolvedCost {
                resource: credits.clone(),
                amount: 200,
                source: turts_mod_api::CostSource::SlotBalance,
            }];
            let replica = state.replica.as_mut().unwrap();
            replica
                .economy
                .balances
                .push(turts_net_protocol::BalanceState {
                    resource: credits.to_string(),
                    on_hand: 115,
                    reserved: 0,
                });
            if barracks {
                replica.units.insert(
                    5,
                    UnitReplica {
                        content_id: "muster:barracks".into(),
                        owner_slot: 0,
                        facing: None,
                        samples: VecDeque::from([(1, Pos { x: 9.0, y: 0.0 })]),
                    },
                );
            }
            let mut app = App::new();
            app.init_resource::<Time>()
                .init_resource::<AudioFeed>()
                .init_resource::<CommandResults>()
                .insert_resource(AcquiredPackages(acquired))
                .insert_resource(state)
                .add_plugins(FeedbackPlugin);
            // The first frame joins the match. The second frame has the effect of the core.
            app.update();
            let frame = app.world().resource::<FrameFeedback>();
            assert!(frame.notices.is_empty() && frame.alerts.is_empty());
            app.insert_resource(CoreRuntime::with_effect(
                "recipe_refused",
                serde_json::json!({"unit": 4, "recipe": "muster:turret_recipe"}),
            ));
            app.update();
            let frame = app.world().resource::<FrameFeedback>();
            let texts_of = |rows: &[serde_json::Value], key: &str| {
                rows.iter()
                    .filter_map(|row| row[key].as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            };
            assert_eq!(texts_of(&frame.notices, "text"), vec![notice.to_owned()]);
            assert_eq!(
                texts_of(&frame.alerts, "id").contains(&"no_credits".to_owned()),
                alert,
                "own Barracks: {barracks}, alerts {:?}",
                frame.alerts
            );
        }
    }

    /// Rule 5: the key of a tile that is dim gives the reason of the tile as a notice, with the
    /// name of the tile in the place of the order. Red when the effect gives no words, or words
    /// that are not the reason of the tile.
    #[test]
    fn the_key_of_a_dim_tile_gives_the_reason_of_the_tile() {
        let (acquired, mut state) = fixture(TEXTS);
        let effect = serde_json::json!({"unit": 4, "recipe": "muster:turret_recipe"});
        let (text, units) = local_refusal("recipe_refused", &effect, &acquired, &state).unwrap();
        assert_eq!(units, vec![4]);
        assert_eq!(
            format_notice("Field headquarters", &text, 1),
            "Field headquarters: Gun turret - Needs: Barracks"
        );
        // With an own Barracks the tile is enabled: the core does not send the effect then, and
        // a late effect gets the plain engine words, not an empty reason.
        state.replica.as_mut().unwrap().units.insert(
            5,
            UnitReplica {
                content_id: "muster:barracks".into(),
                owner_slot: 0,
                facing: None,
                samples: VecDeque::from([(1, Pos { x: 9.0, y: 0.0 })]),
            },
        );
        let (text, _) = local_refusal("recipe_refused", &effect, &acquired, &state).unwrap();
        assert_eq!(text, "Gun turret - Order unavailable");
        assert_eq!(local_refusal("marker", &effect, &acquired, &state), None);
    }
}
