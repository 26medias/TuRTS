//! The first screen of the native client when it starts with no options: a menu of the games in
//! the folder `games/` next to the executable. This is the "start one program and play alone
//! against the computer" form (spec D41, solo play).
//!
//! How shipped games do it: the main menu lists the games and "Play" starts a local server for the
//! session (see `crate::solo`). The window, the UI and the game screens are the ones the client
//! already has: the menu is one more screen of `client_screens.rs` (the `Menu` kind, shown while
//! `Phase::Menu`). A press on "Play against the computer" starts the server on a thread, so the
//! window stays alive. When the server answers, the menu sets the server addresses of
//! `ClientOpts` and the phase becomes `FetchAdvertisement`: from there the join is the normal one.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button as UiButton};
use turts_mod_api::PackageKind;
use turts_mod_runtime::archive::PackageArchive;

use crate::client_screens::{BACK_TO_MENU_ACTION, BackToMenuAvailable, BackToMenuRequested};
use crate::ingest::ReplicaState;

use crate::ClientOpts;
use crate::join::Phase;
use crate::options::SoloOptions;
use crate::solo::SoloServer;
use crate::ui_shared::UiPresentationSet;
use crate::widgets::primitives::AuthoredWidgetId;

/// One game of the folder: the archive and the name from its manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameEntry {
    pub path: PathBuf,
    pub id: String,
    pub version: String,
    /// The `title` of the manifest (API 0.2.22).
    pub title: Option<String>,
    /// The lobby options of the package (API 0.2.27, G1): the menu lets the player pick them for
    /// the own slot (slot 0) and for the computer (slot 1) before the match starts.
    pub options: Vec<turts_mod_api::LobbyOptionDef>,
}

impl GameEntry {
    /// The name that the menu shows: the manifest title, or the package id and version.
    pub fn display_name(&self) -> String {
        self.title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map_or_else(|| format!("{} {}", self.id, self.version), str::to_owned)
    }
}

/// The `.tar` files of `dir` that are game packages, by package id. A file that is not a valid
/// package, or that is a library (it cannot be the root of a match), is not listed; its name and
/// the reason are the second value, for the log.
pub fn scan_games(dir: &Path) -> (Vec<GameEntry>, Vec<String>) {
    let mut games = Vec::new();
    let mut skipped = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (games, skipped);
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "tar"))
        .collect();
    paths.sort();
    for path in paths {
        let parsed = std::fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| PackageArchive::parse(&bytes).map_err(|error| error.to_string()));
        match parsed {
            Ok(archive) if archive.manifest.kind == PackageKind::Game => games.push(GameEntry {
                path,
                id: archive.manifest.id.clone(),
                version: archive.manifest.version.clone(),
                title: Some(archive.manifest.title.clone()).filter(|title| !title.is_empty()),
                options: archive
                    .match_defs()
                    .ok()
                    .and_then(|files| files.into_iter().next())
                    .map(|(_, definition)| definition.options)
                    .unwrap_or_default(),
            }),
            Ok(_) => skipped.push(format!(
                "{}: a library cannot be the root of a match",
                path.display()
            )),
            Err(error) => skipped.push(format!("{}: {error}", path.display())),
        }
    }
    games.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.version.cmp(&b.version)));
    (games, skipped)
}

/// The `games/` folder next to the running executable.
pub fn games_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("games")))
        .unwrap_or_else(|| PathBuf::from("games"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuState {
    Choose,
    /// The server of the named game starts.
    Starting(String),
    Error(String),
}

/// The menu data. Everything the screen shows comes from here.
#[derive(Resource)]
pub struct SoloMenu {
    pub games_dir: PathBuf,
    pub games: Vec<GameEntry>,
    pub state: MenuState,
    /// For each game, for each slot (0 is the player, 1 is the computer), the index of the picked
    /// choice of each lobby option. It starts with the defaults of the package.
    pub picks: Vec<Vec<Vec<u8>>>,
    /// For each game, for each lobby option: true when a person has set the choice of the computer.
    /// Until then, an option with two choices makes the computer follow the player (`apply_pick`).
    touched: Vec<Vec<bool>>,
    starting: Option<Mutex<Receiver<Result<SoloServer, String>>>>,
}

impl SoloMenu {
    pub fn new(games_dir: PathBuf) -> Self {
        let (games, skipped) = scan_games(&games_dir);
        for line in skipped {
            eprintln!("turts_client: skipped {line}");
        }
        let picks = games
            .iter()
            .map(|game| start_picks(&game.options))
            .collect();
        let touched = games
            .iter()
            .map(|game| vec![false; game.options.len()])
            .collect();
        Self {
            games_dir,
            games,
            state: MenuState::Choose,
            picks,
            touched,
            starting: None,
        }
    }
}

/// The picks of a new menu: for each slot (0 is the player, 1 is the computer), the choice of each
/// option. The package defaults give a mirror match. An option with exactly two choices puts the
/// computer on the other choice than the player, so the first match is not a mirror (the default
/// of a shipped RTS skirmish is a side other than yours). With more choices the defaults stay.
fn start_picks(options: &[turts_mod_api::LobbyOptionDef]) -> Vec<Vec<u8>> {
    let definition = turts_mod_api::MatchDef {
        options: options.to_vec(),
        ..Default::default()
    };
    let mut rows = turts_mod_api::SlotOptions::defaults(&definition, 2)
        .rows()
        .to_vec();
    for (index, option) in options.iter().enumerate() {
        if option.choices.len() == 2
            && let Some(player) = rows[0].get(index).copied()
        {
            rows[1][index] = 1 - player.min(1);
        }
    }
    rows
}

/// One press on a choice button: `slot` takes the choice `choice` of the option `option`.
/// A `distinct` option has no mirror: the other side takes the choice that this side left. With two
/// choices, a change of the player moves the computer to the other choice until a person has pressed a
/// choice of the computer (`touched`); after that the computer keeps its choice.
fn apply_pick(
    picks: &mut [Vec<u8>],
    touched: &mut [bool],
    options: &[turts_mod_api::LobbyOptionDef],
    slot: u8,
    option: usize,
    choice: u8,
) {
    let Some(entry) = options.get(option) else {
        return;
    };
    let (Some(old), Some(was_touched)) = (
        picks
            .get(usize::from(slot))
            .and_then(|row| row.get(option))
            .copied(),
        touched.get_mut(option),
    ) else {
        return;
    };
    if slot == 1 {
        *was_touched = true;
    }
    if old == choice {
        return;
    }
    if entry.distinct
        && let Some(other) = picks.get_mut(usize::from(1 - slot.min(1)))
        && other.get(option) == Some(&choice)
    {
        other[option] = old;
    }
    picks[usize::from(slot)][option] = choice;
    if slot == 0 && entry.choices.len() == 2 && !*was_touched {
        picks[1][option] = 1 - choice.min(1);
    }
}

/// The running solo server. The resource drops with the app, and the drop stops the process.
#[derive(Resource)]
pub struct SoloGuard(#[allow(dead_code)] SoloServer);

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum MenuAction {
    Play(usize),
    /// API 0.2.27 (G1): pick the choice `choice` of the lobby option `option` of `game` for `slot`.
    Pick {
        game: usize,
        slot: u8,
        option: u8,
        choice: u8,
    },
    Quit,
    /// The button of the result screen: stop the local server and show this menu again.
    Back,
}

/// The column of the menu panel that `rebuild_list` fills.
#[derive(Component)]
pub(crate) struct MenuList;

pub struct SoloMenuPlugin;

impl Plugin for SoloMenuPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(SoloMenu::new(games_dir()))
            .insert_resource(BackToMenuAvailable(true))
            .add_observer(on_menu_button)
            .add_systems(
                Update,
                (poll_start, rebuild_list).chain().before(UiPresentationSet),
            )
            .add_systems(
                Update,
                (sync_result_button, back_to_menu_on_request)
                    .chain()
                    .before(UiPresentationSet),
            );
    }
}

/// The menu panel under the product screen camera: a heading and an empty list.
pub(crate) fn spawn_menu_shell(commands: &mut Commands, camera: Entity) -> Entity {
    commands
        .spawn((
            crate::ui_shared::UiCaptureRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            ZIndex(i32::MAX - 2),
            bevy::ui::FocusPolicy::Block,
            BackgroundColor(Color::srgb(0.04, 0.05, 0.07)),
            AuthoredWidgetId("shell.menu.root".to_owned()),
            UiTargetCamera(camera),
        ))
        .with_children(|screen| {
            screen
                .spawn((
                    Node {
                        width: Val::Px(560.0),
                        max_width: Val::Percent(90.0),
                        padding: UiRect::all(Val::Px(28.0)),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: Val::Px(14.0),
                        border_radius: BorderRadius::all(Val::Px(10.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.075, 0.09, 0.12)),
                    BorderColor::all(Color::srgb(0.28, 0.38, 0.48)),
                ))
                .with_children(|panel| {
                    panel.spawn((
                        Text::new("TuRTS"),
                        TextFont {
                            font_size: FontSize::Px(40.0),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                        AuthoredWidgetId("shell.menu.heading".to_owned()),
                    ));
                    panel.spawn((
                        MenuList,
                        Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Center,
                            row_gap: Val::Px(12.0),
                            ..default()
                        },
                    ));
                });
        })
        .id()
}

fn label(text: impl Into<String>, size: f32, colour: Color) -> impl Bundle {
    (
        Text::new(text),
        TextFont {
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(colour),
    )
}

fn button(action: MenuAction, id: String, text: &str, enabled: bool) -> impl Bundle {
    (
        UiButton,
        action,
        Node {
            min_width: Val::Px(260.0),
            min_height: Val::Px(42.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            padding: UiRect::axes(Val::Px(20.0), Val::Px(8.0)),
            ..default()
        },
        BackgroundColor(if enabled {
            Color::srgb(0.16, 0.42, 0.58)
        } else {
            Color::srgb(0.2, 0.23, 0.27)
        }),
        AuthoredWidgetId(id),
        children![label(text, 16.0, Color::WHITE)],
    )
}

/// A small button for one choice of a lobby option. The picked choice has a light background.
fn choice_button(
    action: MenuAction,
    id: String,
    text: &str,
    enabled: bool,
    picked: bool,
) -> impl Bundle {
    (
        UiButton,
        action,
        Node {
            min_height: Val::Px(30.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            padding: UiRect::axes(Val::Px(14.0), Val::Px(4.0)),
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BorderColor::all(if picked {
            Color::WHITE
        } else {
            Color::srgb(0.2, 0.23, 0.27)
        }),
        BackgroundColor(if !enabled {
            Color::srgb(0.2, 0.23, 0.27)
        } else if picked {
            Color::srgb(0.16, 0.42, 0.58)
        } else {
            Color::srgb(0.11, 0.2, 0.28)
        }),
        AuthoredWidgetId(id),
        children![label(text, 15.0, Color::WHITE)],
    )
}

/// Fill the list again when the menu data changes, and once for a new list entity.
fn rebuild_list(
    menu: Res<SoloMenu>,
    lists: Query<(Entity, Option<&Children>, Ref<MenuList>)>,
    mut commands: Commands,
) {
    for (list, children, marker) in &lists {
        if !menu.is_changed() && !marker.is_added() {
            continue;
        }
        for child in children.into_iter().flatten() {
            commands.entity(*child).despawn();
        }
        let enabled = !matches!(menu.state, MenuState::Starting(_));
        commands.entity(list).with_children(|list| {
            if menu.games.is_empty() {
                list.spawn(label(
                    format!("No game found in {}", menu.games_dir.display()),
                    17.0,
                    Color::srgb(1.0, 0.72, 0.56),
                ));
                list.spawn(label(
                    "Put a game package (a .tar file from turts-pack) in that folder.",
                    14.0,
                    Color::srgb(0.7, 0.75, 0.82),
                ));
            }
            for (index, game) in menu.games.iter().enumerate() {
                list.spawn(label(
                    game.display_name(),
                    20.0,
                    Color::srgb(0.82, 0.86, 0.91),
                ));
                for (option_index, option) in game.options.iter().enumerate() {
                    for (slot, who) in [(0u8, "You"), (1u8, "Computer")] {
                        let picked = menu
                            .picks
                            .get(index)
                            .and_then(|slots| slots.get(usize::from(slot)))
                            .and_then(|row| row.get(option_index))
                            .copied();
                        list.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: Val::Px(8.0),
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|row| {
                            row.spawn(label(
                                format!("{who}: {}", option.label),
                                15.0,
                                Color::srgb(0.7, 0.75, 0.82),
                            ));
                            for (choice_index, choice) in option.choices.iter().enumerate() {
                                row.spawn(choice_button(
                                    MenuAction::Pick {
                                        game: index,
                                        slot,
                                        option: option_index as u8,
                                        choice: choice_index as u8,
                                    },
                                    format!(
                                        "shell.menu.pick.{}.{slot}.{}.{}",
                                        game.id, option.key, choice.key
                                    ),
                                    &choice.label,
                                    enabled,
                                    picked == Some(choice_index as u8),
                                ));
                            }
                        });
                    }
                }
                list.spawn(button(
                    MenuAction::Play(index),
                    format!("shell.menu.play.{}", game.id),
                    "Play against the computer",
                    enabled,
                ));
            }
            match &menu.state {
                MenuState::Choose => {}
                MenuState::Starting(name) => {
                    list.spawn((
                        label(
                            format!("Starting {name}..."),
                            16.0,
                            Color::srgb(0.7, 0.85, 1.0),
                        ),
                        AuthoredWidgetId("shell.menu.status".to_owned()),
                    ));
                }
                MenuState::Error(message) => {
                    list.spawn((
                        label(message.clone(), 14.0, Color::srgb(1.0, 0.72, 0.56)),
                        AuthoredWidgetId("shell.menu.status".to_owned()),
                    ));
                }
            }
            list.spawn(button(
                MenuAction::Quit,
                "shell.menu.quit".to_owned(),
                "Quit",
                true,
            ));
        });
    }
}

fn on_menu_button(
    trigger: On<Activate>,
    buttons: Query<&MenuAction>,
    mut menu: ResMut<SoloMenu>,
    opts: Res<ClientOpts>,
    mut exit: MessageWriter<AppExit>,
    mut back: MessageWriter<BackToMenuRequested>,
) {
    let Ok(action) = buttons.get(trigger.entity) else {
        return;
    };
    match *action {
        MenuAction::Back => {
            back.write(BackToMenuRequested);
        }
        MenuAction::Quit => {
            exit.write(AppExit::Success);
        }
        MenuAction::Pick {
            game,
            slot,
            option,
            choice,
        } => {
            if matches!(menu.state, MenuState::Starting(_)) {
                return;
            }
            let menu = &mut *menu;
            let (Some(entry), Some(slots), Some(touched)) = (
                menu.games.get(game),
                menu.picks.get_mut(game),
                menu.touched.get_mut(game),
            ) else {
                return;
            };
            apply_pick(
                slots,
                touched,
                &entry.options,
                slot,
                usize::from(option),
                choice,
            );
        }
        MenuAction::Play(index) => {
            if matches!(menu.state, MenuState::Starting(_)) {
                return;
            }
            let Some(game) = menu.games.get(index).cloned() else {
                return;
            };
            let name = game.display_name();
            let picks = menu.picks.get(index).cloned().unwrap_or_default();
            let slot_options = picks
                .iter()
                .enumerate()
                .flat_map(|(slot, row)| {
                    game.options
                        .iter()
                        .zip(row)
                        .filter_map(move |(option, choice)| {
                            option
                                .choices
                                .get(usize::from(*choice))
                                .map(|choice| (slot as u8, option.key.clone(), choice.key.clone()))
                        })
                })
                .collect();
            let solo = SoloOptions {
                package: game.path,
                computer_slot: 1,
                slot_options,
            };
            let server_bin = opts.0.server_bin.clone();
            let (sender, receiver) = channel();
            std::thread::spawn(move || {
                // A send to a menu that is gone drops the server, and the drop stops it.
                let _ = sender.send(SoloServer::start(&solo, server_bin.as_deref()));
            });
            menu.starting = Some(Mutex::new(receiver));
            menu.state = MenuState::Starting(name);
        }
    }
}

/// When the server thread has an answer: join the server, or show the error.
fn poll_start(
    mut menu: ResMut<SoloMenu>,
    mut opts: ResMut<ClientOpts>,
    mut phase: ResMut<Phase>,
    mut commands: Commands,
) {
    let Some(receiver) = menu.starting.as_ref() else {
        return;
    };
    let answer = match receiver.lock().expect("the receiver lock").try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("the server start stopped without an answer".into()),
    };
    menu.starting = None;
    match answer {
        Ok(server) => {
            eprintln!(
                "turts_client: solo server pid {} at {} {}",
                server.pid(),
                server.http_url,
                server.ws_url
            );
            opts.0.server_url = server.http_url.clone();
            opts.0.ws_url = server.ws_url.clone();
            commands.insert_resource(SoloGuard(server));
            menu.state = MenuState::Choose;
            *phase = Phase::FetchAdvertisement;
        }
        Err(error) => menu.state = MenuState::Error(error),
    }
}

/// The "Back to menu" button of the result screen. How shipped RTS games do it: the result
/// screen ends with a way on (StarCraft II "Leave Game", Age of Empires II "Continue"). The
/// result box is the package's (D67), so the engine adds only this one button, below the middle
/// of the screen, while the result of the own slot is known.
#[derive(Component)]
struct ResultMenuButton;

fn sync_result_button(
    phase: Res<Phase>,
    state: Option<Res<ReplicaState>>,
    buttons: Query<Entity, With<ResultMenuButton>>,
    mut commands: Commands,
) {
    let wanted =
        matches!(*phase, Phase::Joined { .. }) && crate::join::own_result_known(state.as_deref());
    match (wanted, buttons.iter().next()) {
        (true, None) => {
            commands.spawn((
                ResultMenuButton,
                crate::ui_shared::UiCaptureRoot,
                AuthoredWidgetId("shell.result.back_to_menu".to_owned()),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    top: Val::Percent(64.0),
                    margin: UiRect::left(Val::Px(-110.0)),
                    ..default()
                },
                ZIndex(i32::MAX - 3),
                children![button(
                    MenuAction::Back,
                    "shell.result.back_to_menu.button".to_owned(),
                    BACK_TO_MENU_ACTION,
                    true,
                )],
            ));
        }
        (false, Some(button)) => commands.entity(button).despawn(),
        _ => {}
    }
}

/// "Back to menu": stop the local server, drop the connection and everything of the last join and
/// match, and show the menu. The same process goes on, so the window stays. A new "Play" then
/// starts a new server and a new join by the normal path.
fn back_to_menu_on_request(world: &mut World) {
    let requested = world
        .resource_mut::<Messages<BackToMenuRequested>>()
        .drain()
        .count()
        > 0;
    if !requested {
        return;
    }
    eprintln!("turts_client: back to the menu");
    reset_to_menu(world);
}

/// The reset of `back_to_menu_on_request`. `pub(crate)` for the tests.
pub(crate) fn reset_to_menu(world: &mut World) {
    // The server stops on its own thread: it may need some time to exit.
    if let Some(guard) = world.remove_resource::<SoloGuard>() {
        std::thread::spawn(move || drop(guard));
    }
    let clients: Vec<Entity> = world
        .query_filtered::<Entity, With<lightyear::prelude::Client>>()
        .iter(world)
        .collect();
    for client in clients {
        let _ = world.despawn(client);
    }
    world.remove_resource::<crate::join::AcquiredPackages>();
    world.insert_resource(crate::join::Acquisition::default());
    world.insert_resource(crate::join::JoinState::default());
    world.insert_resource(crate::rejoin::RejoinController::default());
    world.insert_resource(ReplicaState::default());
    world.insert_resource(crate::ingest::IngestHooks::default());
    world.insert_resource(crate::ingest::IngestCounters::default());
    world.insert_resource(crate::ingest::CommandResults::default());
    world.insert_resource(crate::ingest::ReceiptWitnesses::default());
    world.insert_resource(crate::visibility_ingest::StateTransactions::default());
    world.insert_resource(crate::commands::PendingCommands::default());
    world.insert_resource(crate::commands::CommandSequence::default());
    world.insert_resource(crate::commands::SentOrderLedger::default());
    world.insert_resource(crate::commands::CommandSendStatus::default());
    world.insert_resource(crate::lobby::ClientLobby::default());
    world.insert_resource(crate::present::Presented::default());
    world.insert_resource(crate::ui_shared::Selection::default());
    world.insert_resource(crate::ui_shared::SelectionRequests::default());
    // What the last match left in the core and in the presentation: the core (selection, camera,
    // placement), the camera pose that was latched from the last snapshot, the feeds, the alerts.
    world.insert_resource(crate::core_adapter::CoreRuntime::default());
    if let Some(mut camera) = world.get_resource_mut::<crate::camera::CameraConfiguration>() {
        camera.initial_pose = None;
        camera.options.authored = None;
    }
    {
        use crate::debug_feed::{
            AlertPingsFeed, AlertsFeed, GroupsFeed, MarkersShown, NoticesFeed, ResultsFeed,
            RingsShown, SelectionFeed,
        };
        world.insert_resource(SelectionFeed::default());
        world.insert_resource(GroupsFeed::default());
        world.insert_resource(ResultsFeed::default());
        world.insert_resource(NoticesFeed::default());
        world.insert_resource(AlertsFeed::default());
        world.insert_resource(AlertPingsFeed::default());
        world.insert_resource(MarkersShown::default());
        world.insert_resource(RingsShown::default());
    }
    world.insert_resource(crate::feedback::FrameFeedback::default());
    world.insert_resource(crate::commands::OrderMarkerFeed::default());
    world.insert_resource(crate::animation::VisualEvents::default());
    world.insert_resource(crate::fx::CombatPresentation::default());
    crate::feedback::reset_match_state(world);
    world.insert_resource(crate::client_screens::ReloadStatus::default());
    if let Some(mut menu) = world.get_resource_mut::<SoloMenu>() {
        menu.state = MenuState::Choose;
        menu.starting = None;
    }
    world.insert_resource(Phase::Menu);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandSendStatus;
    use crate::join::Acquisition;
    use turts_mod_runtime::pack::pack_dir;

    fn mods(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../mods")
            .join(name)
    }

    fn games_folder(tag: &str, packages: &[&str]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("turts_solo_menu_{}_{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in packages {
            std::fs::write(
                dir.join(format!("{name}.tar")),
                pack_dir(&mods(name)).unwrap(),
            )
            .unwrap();
        }
        dir
    }

    fn menu_app(dir: PathBuf, server_bin: &str) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(crate::client_shell::ClientShellPlugin)
            .insert_resource(Phase::Menu)
            .insert_resource(ClientOpts(crate::options::ClientOptions {
                menu: true,
                server_bin: Some(PathBuf::from(server_bin)),
                ..Default::default()
            }))
            .init_resource::<Acquisition>()
            .init_resource::<CommandSendStatus>()
            .init_resource::<crate::debug_feed::UiSnapshotFeed>()
            .init_resource::<crate::core_adapter::CoreEffects>()
            .init_resource::<crate::core_adapter::CorePreferences>()
            .insert_resource(crate::volume_settings::VolumeSettings::default())
            .insert_resource(SoloMenu::new(dir))
            .insert_resource(BackToMenuAvailable(true))
            .add_observer(on_menu_button)
            .add_systems(
                Update,
                (poll_start, rebuild_list).chain().before(UiPresentationSet),
            )
            .add_systems(
                Update,
                (sync_result_button, back_to_menu_on_request)
                    .chain()
                    .before(UiPresentationSet),
            );
        app
    }

    /// A stand-in for the solo server: a process that runs until it is stopped.
    fn fake_server() -> SoloServer {
        let child = std::process::Command::new("sleep")
            .arg("60")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("start sleep");
        SoloServer::from_child(child)
    }

    fn process_is_gone(pid: u32) -> bool {
        !Path::new(&format!("/proc/{pid}")).exists()
    }

    fn state_with_result() -> ReplicaState {
        use crate::{
            content::ClientContent,
            replica::{Replica, ReplicaContext},
        };
        let mut replica = Replica::new(20);
        replica.set_context(ReplicaContext::new(ClientContent::default(), 0));
        replica.apply_snapshot(
            &turts_net_protocol::Snapshot {
                tick: 5,
                records: turts_net_protocol::SnapshotRecords {
                    match_state: Some(turts_net_protocol::MatchState {
                        outcomes: vec![Some(turts_net_protocol::SlotOutcome {
                            outcome: turts_net_protocol::Outcome::Defeat,
                            reason: turts_net_protocol::OutcomeReason::Surrendered,
                            tick: 5,
                        })],
                        ..default()
                    }),
                    ..default()
                },
                ..default()
            },
            bevy::platform::time::Instant::now(),
        );
        ReplicaState {
            replica: Some(replica),
            ..default()
        }
    }

    /// A join that fails shows "Back to menu" (not "Reload"). The press stops the local server
    /// and shows the menu in the same app. Red when the screen still says "Reload" (the program
    /// would start again), when the server process is left running, or when the phase stays.
    #[test]
    #[cfg(target_os = "linux")]
    fn the_failure_screen_goes_back_to_the_menu_and_stops_the_local_server() {
        let dir = games_folder("back_failed", &["holdfast"]);
        let mut app = menu_app(dir, "/nonexistent/turts_server");
        let server = fake_server();
        let pid = server.pid();
        app.insert_resource(SoloGuard(server));
        *app.world_mut().resource_mut::<Phase>() = Phase::Failed("no open slot".into());
        for _ in 0..4 {
            app.update();
        }
        let content = texts(&mut app);
        assert!(content.contains(&"Back to menu".to_owned()), "{content:?}");
        assert!(!content.contains(&"Reload".to_owned()), "{content:?}");
        let button = button_entity(&mut app, "shell.rejection.reload");
        app.world_mut().trigger(Activate { entity: button });
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(*app.world().resource::<Phase>(), Phase::Menu);
        assert!(app.world().get_resource::<SoloGuard>().is_none());
        let content = texts(&mut app);
        assert!(content.contains(&"TuRTS".to_owned()), "{content:?}");
        assert!(!content.contains(&"Back to menu".to_owned()), "{content:?}");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !process_is_gone(pid) {
            assert!(std::time::Instant::now() < end, "the server runs 8 s later");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// The result screen has a "Back to menu" button only after the result of the own slot is
    /// known. The press clears the match (the replica) and shows the menu. Red when the button is
    /// missing, shows during the match, or leaves the replica of the last match.
    #[test]
    fn the_result_screen_has_a_back_to_menu_button_that_clears_the_match() {
        let dir = games_folder("back_result", &["holdfast"]);
        let mut app = menu_app(dir, "/nonexistent/turts_server");
        *app.world_mut().resource_mut::<Phase>() = Phase::Joined { slot: 0 };
        app.insert_resource(ReplicaState::default());
        for _ in 0..3 {
            app.update();
        }
        let has_button = |app: &mut App| {
            let world = app.world_mut();
            let mut query = world.query::<&AuthoredWidgetId>();
            query
                .iter(world)
                .any(|id| id.0 == "shell.result.back_to_menu.button")
        };
        assert!(!has_button(&mut app), "no button before the result");
        app.insert_resource(state_with_result());
        for _ in 0..3 {
            app.update();
        }
        assert!(has_button(&mut app), "the result is known");
        let button = button_entity(&mut app, "shell.result.back_to_menu.button");
        app.world_mut().trigger(Activate { entity: button });
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(*app.world().resource::<Phase>(), Phase::Menu);
        assert!(app.world().resource::<ReplicaState>().replica.is_none());
        assert!(!has_button(&mut app), "the button leaves with the match");
    }

    fn texts(app: &mut App) -> Vec<String> {
        let world = app.world_mut();
        let mut query = world.query::<&Text>();
        query.iter(world).map(|text| text.0.clone()).collect()
    }

    fn button_entity(app: &mut App, id: &str) -> Entity {
        let world = app.world_mut();
        let mut query = world.query::<(Entity, &AuthoredWidgetId)>();
        query
            .iter(world)
            .find(|(_, widget)| widget.0 == id)
            .unwrap_or_else(|| panic!("no widget {id}"))
            .0
    }

    #[test]
    fn the_folder_scan_lists_games_by_manifest_name_and_skips_files_that_are_not_games() {
        let dir = games_folder("scan", &["holdfast", "outpost"]);
        std::fs::write(dir.join("broken.tar"), b"not a tar").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        let (games, skipped) = scan_games(&dir);
        let ids: Vec<&str> = games.iter().map(|game| game.id.as_str()).collect();
        assert_eq!(ids, ["holdfast", "outpost"]);
        assert_eq!(games[0].version, "0.1.0");
        assert_eq!(games[0].title.as_deref(), Some("Holdfast"));
        assert_eq!(skipped.len(), 1, "{skipped:?}");
        assert!(skipped[0].contains("broken.tar"), "{skipped:?}");
        let (none, _) = scan_games(&dir.join("absent"));
        assert!(none.is_empty());
    }

    #[test]
    fn the_menu_screen_lists_each_game_with_play_and_quit() {
        let dir = games_folder("screen", &["holdfast", "skirmish"]);
        let mut app = menu_app(dir, "/nonexistent/turts_server");
        for _ in 0..4 {
            app.update();
        }
        let content = texts(&mut app);
        assert!(content.contains(&"TuRTS".to_owned()), "{content:?}");
        // A package with a manifest `title` shows it; a package with none shows its id and version.
        // Red when the menu shows "holdfast 0.1.0" for the package that has a title.
        assert!(content.contains(&"Holdfast".to_owned()), "{content:?}");
        assert!(
            !content.contains(&"holdfast 0.1.0".to_owned()),
            "{content:?}"
        );
        assert!(
            content.contains(&"skirmish 0.2.0".to_owned()),
            "{content:?}"
        );
        assert_eq!(
            content
                .iter()
                .filter(|text| *text == "Play against the computer")
                .count(),
            2
        );
        assert!(content.contains(&"Quit".to_owned()));
        button_entity(&mut app, "shell.menu.play.holdfast");
    }

    #[test]
    fn an_empty_folder_says_where_games_go() {
        let dir = games_folder("empty", &[]);
        let mut app = menu_app(dir.clone(), "/nonexistent/turts_server");
        for _ in 0..4 {
            app.update();
        }
        let content = texts(&mut app);
        assert!(
            content
                .iter()
                .any(|text| text.starts_with("No game found in ") && text.contains("_empty")),
            "{content:?}"
        );
        assert!(content.contains(&"Quit".to_owned()));
    }

    /// Play with no server executable: the menu shows the reason and stays on the menu.
    #[test]
    fn a_play_press_with_no_server_executable_shows_the_error_and_keeps_the_menu() {
        let dir = games_folder("noserver", &["holdfast"]);
        let mut app = menu_app(dir, "/nonexistent/turts_server");
        for _ in 0..4 {
            app.update();
        }
        let play = button_entity(&mut app, "shell.menu.play.holdfast");
        app.world_mut().trigger(Activate { entity: play });
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !matches!(
            app.world().resource::<SoloMenu>().state,
            MenuState::Error(_)
        ) {
            assert!(std::time::Instant::now() < end, "no error in 5 s");
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.update();
        app.update();
        let content = texts(&mut app);
        assert!(
            content
                .iter()
                .any(|text| text.contains("/nonexistent/turts_server")),
            "{content:?}"
        );
        assert_eq!(*app.world().resource::<Phase>(), Phase::Menu);
        assert!(app.world().resource::<ClientOpts>().0.server_url.is_empty());
    }

    #[test]
    fn the_quit_button_ends_the_app() {
        let dir = games_folder("quit", &["holdfast"]);
        let mut app = menu_app(dir, "/nonexistent/turts_server");
        for _ in 0..4 {
            app.update();
        }
        let quit = button_entity(&mut app, "shell.menu.quit");
        app.world_mut().trigger(Activate { entity: quit });
        app.update();
        assert_eq!(app.should_exit(), Some(AppExit::Success));
    }

    fn option(choices: &[&str], distinct: bool) -> turts_mod_api::LobbyOptionDef {
        turts_mod_api::LobbyOptionDef {
            key: "faction".into(),
            label: "Faction".into(),
            choices: choices
                .iter()
                .map(|key| turts_mod_api::OptionChoiceDef {
                    key: (*key).into(),
                    label: (*key).into(),
                })
                .collect(),
            default: choices[0].into(),
            distinct,
        }
    }

    /// Red when the default match of a package with two factions is a mirror.
    #[test]
    fn two_choices_start_the_computer_on_the_other_choice() {
        assert_eq!(
            start_picks(&[option(&["a", "b"], false)]),
            vec![vec![0], vec![1]]
        );
        // More than two choices: today's start (a mirror when the option is not distinct).
        assert_eq!(
            start_picks(&[option(&["a", "b", "c"], false)]),
            vec![vec![0], vec![0]]
        );
        assert_eq!(
            start_picks(&[option(&["a", "b", "c"], true)]),
            vec![vec![0], vec![1]]
        );
    }

    /// Red when the computer stays on its choice after the player changes, or follows after a person set it.
    #[test]
    fn the_computer_follows_the_player_until_a_person_sets_it() {
        let options = [option(&["a", "b"], false)];
        let mut picks = start_picks(&options);
        let mut touched = [false];
        apply_pick(&mut picks, &mut touched, &options, 0, 0, 1);
        assert_eq!(picks, vec![vec![1], vec![0]], "the computer follows");
        apply_pick(&mut picks, &mut touched, &options, 1, 0, 1);
        assert_eq!(picks, vec![vec![1], vec![1]], "a person sets the computer");
        apply_pick(&mut picks, &mut touched, &options, 0, 0, 0);
        assert_eq!(
            picks,
            vec![vec![0], vec![1]],
            "after a touch the computer stays"
        );
    }

    /// Red when a package with three choices makes the computer follow.
    #[test]
    fn with_three_choices_the_computer_does_not_follow() {
        let options = [option(&["a", "b", "c"], false)];
        let mut picks = start_picks(&options);
        let mut touched = [false];
        apply_pick(&mut picks, &mut touched, &options, 0, 0, 2);
        assert_eq!(picks, vec![vec![2], vec![0]]);
    }

    /// Red when a distinct option allows a mirror after a press.
    #[test]
    fn a_distinct_option_swaps_on_a_clash() {
        let options = [option(&["a", "b", "c"], true)];
        let mut picks = start_picks(&options);
        let mut touched = [false];
        apply_pick(&mut picks, &mut touched, &options, 0, 0, 1);
        assert_eq!(picks, vec![vec![1], vec![0]]);
    }

    /// The menu of a real package with two factions: the start picks reach the server request.
    #[test]
    fn the_menu_of_a_two_faction_package_starts_with_no_mirror() {
        let dir = games_folder("factions", &["showcase_factions"]);
        let menu = SoloMenu::new(dir.clone());
        assert_eq!(menu.picks, vec![vec![vec![0], vec![1]]]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
