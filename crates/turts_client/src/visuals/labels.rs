//! Name labels over units (API 0.2.4, row H24: `world.unit_labels`). The text is `UnitDef.name`. A
//! label is a UI text node that the system moves to the screen point of the unit each frame. It
//! stands at `GlobalZIndex(LABEL_LAYER)`, below every widget of the mod, so a label never covers
//! the HUD (an opaque panel hides the label of a unit that stands behind it). Industry: Age of
//! Empires II, Warcraft III and StarCraft II can show a name or a status line over units, for
//! all units or for the selected ones only. At most `MAX_LABELS` labels show, the ones nearest to
//! the centre of the view, so a mass of units never fills the screen with text.

use super::*;
use crate::{debug_feed::SelectionFeed, ingest::ReplicaState, present::Presented};
use turts_mod_api::LabelShow;

/// Most labels on the screen at one time.
pub(super) const MAX_LABELS: usize = 80;
/// The layer of a label: below the widgets of the mod (their layers are 0 and up, or -3 for a band).
const LABEL_LAYER: i32 = -50;
/// The width of the box that holds a label, in logical pixels. The text is centred in it.
const LABEL_WIDTH: f32 = 160.0;
/// The gap between the top of the health bar and the bottom of the label, in logical pixels.
const LABEL_LIFT: f32 = 18.0;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LabelLook {
    pub(super) show: LabelShow,
    pub(super) own_only: bool,
    pub(super) colour: Color,
    pub(super) size: u16,
    /// The qualified id of the font asset, or `None` for the engine font.
    pub(super) font: Option<String>,
}

impl LabelLook {
    pub(super) fn from_world(
        world: Option<&turts_mod_api::WorldStyle>,
        interface_package: &str,
    ) -> Option<Self> {
        let style = world?.unit_labels.as_ref()?;
        Some(Self {
            show: style.show,
            own_only: style.own_only,
            colour: parse_hex(&style.colour),
            size: style.size,
            font: style.font.as_ref().map(|font| {
                if font.contains(':') {
                    font.clone()
                } else {
                    format!("{interface_package}:{font}")
                }
            }),
        })
    }
}

/// A unit that could carry a label this frame.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Candidate {
    pub(super) unit: u32,
    pub(super) own: bool,
    pub(super) selected: bool,
    pub(super) name: String,
    /// The screen point above the unit, in logical pixels.
    pub(super) screen: Vec2,
}

/// The labels of this frame: the candidates that the look allows and that are inside the view,
/// the nearest to the centre first, at most `max`. Red when `own_only`, `show` or the cap is
/// ignored.
pub(super) fn choose(
    candidates: &[Candidate],
    look: &LabelLook,
    view: Vec2,
    max: usize,
) -> Vec<Candidate> {
    let centre = view / 2.0;
    let mut chosen: Vec<&Candidate> = candidates
        .iter()
        .filter(|candidate| !look.own_only || candidate.own)
        .filter(|candidate| look.show == LabelShow::Always || candidate.selected)
        .filter(|candidate| {
            candidate.screen.x >= 0.0
                && candidate.screen.y >= 0.0
                && candidate.screen.x <= view.x
                && candidate.screen.y <= view.y
        })
        .collect();
    chosen.sort_by(|a, b| {
        let da = a.screen.distance_squared(centre);
        let db = b.screen.distance_squared(centre);
        da.total_cmp(&db).then(a.unit.cmp(&b.unit))
    });
    chosen.into_iter().take(max).cloned().collect()
}

#[derive(Component)]
pub(super) struct WorldLabel(u32);

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_unit_labels(
    mut commands: Commands,
    state: Res<ReplicaState>,
    selected: Res<SelectionFeed>,
    presented: Res<Presented>,
    assets: Res<VisualAssets>,
    widget_assets: Option<Res<crate::widgets::assets::WidgetAssets>>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut existing: Query<(
        Entity,
        &WorldLabel,
        &mut Node,
        &mut Text,
        &mut TextFont,
        &mut TextColor,
    )>,
) {
    let (Some(replica), Some(content), Some(welcome), Some((camera, camera_transform)), Some(look)) = (
        state.replica.as_ref(),
        state.content.as_ref(),
        state.welcome,
        cameras.iter().next(),
        assets.label_look.as_ref(),
    ) else {
        for (entity, ..) in &existing {
            commands.entity(entity).despawn();
        }
        return;
    };
    let Some(view) = camera.logical_viewport_size() else {
        return;
    };
    let selected: HashSet<u32> = selected.0.iter().copied().collect();
    let candidates: Vec<Candidate> = presented
        .units
        .iter()
        .filter_map(|shown| {
            let unit = replica.units.get(&shown.unit_id)?;
            let name = ContentId::parse(&shown.content_id)
                .ok()
                .and_then(|id| content.catalog.units.get(&id))
                .map(|definition| definition.name.clone())?;
            let height =
                crate::terrain::render::live_height(replica.terrain.as_ref(), shown.unit_id)
                    .unwrap_or(0.0)
                    + crate::render::flight_height(&content.catalog, &shown.content_id);
            let screen = camera
                .world_to_viewport(
                    camera_transform,
                    world_to_scene(shown.pos) + Vec3::Y * (2.2 + height),
                )
                .ok()?;
            Some(Candidate {
                unit: shown.unit_id,
                own: unit.owner_slot == welcome.slot,
                selected: selected.contains(&shown.unit_id),
                name,
                screen,
            })
        })
        .collect();
    let chosen = choose(&candidates, look, view, MAX_LABELS);
    let font = look
        .font
        .as_deref()
        .and_then(|id| widget_assets.as_deref().and_then(|assets| assets.font(id)))
        .unwrap_or_default();
    let size = f32::from(look.size);
    let mut kept = HashSet::new();
    for (entity, label, mut node, mut text, mut text_font, mut colour) in &mut existing {
        let Some(candidate) = chosen.iter().find(|candidate| candidate.unit == label.0) else {
            commands.entity(entity).despawn();
            continue;
        };
        kept.insert(label.0);
        let left = px(candidate.screen.x - LABEL_WIDTH / 2.0);
        let top = px(candidate.screen.y - LABEL_LIFT - size);
        if node.left != left {
            node.left = left;
        }
        if node.top != top {
            node.top = top;
        }
        if text.0 != candidate.name {
            text.0 = candidate.name.clone();
        }
        if colour.0 != look.colour {
            colour.0 = look.colour;
        }
        if text_font.font != FontSource::Handle(font.clone()) {
            text_font.font = FontSource::Handle(font.clone());
        }
        if !matches!(text_font.font_size, FontSize::Px(current) if current == size) {
            text_font.font_size = FontSize::Px(size);
        }
    }
    for candidate in &chosen {
        if kept.contains(&candidate.unit) {
            continue;
        }
        commands.spawn((
            WorldLabel(candidate.unit),
            Text::new(candidate.name.clone()),
            TextFont {
                font_size: FontSize::Px(size),
                font: FontSource::Handle(font.clone()),
                ..default()
            },
            TextColor(look.colour),
            TextLayout::justify(Justify::Center),
            Node {
                position_type: PositionType::Absolute,
                left: px(candidate.screen.x - LABEL_WIDTH / 2.0),
                top: px(candidate.screen.y - LABEL_LIFT - size),
                width: px(LABEL_WIDTH),
                ..default()
            },
            GlobalZIndex(LABEL_LAYER),
            bevy::picking::Pickable::IGNORE,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(show: LabelShow, own_only: bool) -> LabelLook {
        LabelLook {
            show,
            own_only,
            colour: Color::WHITE,
            size: 12,
            font: None,
        }
    }

    fn candidate(unit: u32, own: bool, selected: bool, x: f32, y: f32) -> Candidate {
        Candidate {
            unit,
            own,
            selected,
            name: format!("Unit {unit}"),
            screen: Vec2::new(x, y),
        }
    }

    fn units(chosen: &[Candidate]) -> Vec<u32> {
        let mut units: Vec<u32> = chosen.iter().map(|candidate| candidate.unit).collect();
        units.sort_unstable();
        units
    }

    const VIEW: Vec2 = Vec2::new(1000.0, 600.0);

    /// Red when `own_only` or `show` is ignored, or when a unit outside the view gets a label.
    #[test]
    fn the_look_decides_which_units_get_a_label() {
        let all = [
            candidate(1, true, false, 500.0, 300.0),
            candidate(2, false, false, 510.0, 300.0),
            candidate(3, true, true, 520.0, 300.0),
            candidate(4, false, true, 530.0, 300.0),
            candidate(5, true, true, -5.0, 300.0),
            candidate(6, true, true, 500.0, 601.0),
        ];
        assert_eq!(
            units(&choose(&all, &look(LabelShow::Always, false), VIEW, 99)),
            [1, 2, 3, 4]
        );
        assert_eq!(
            units(&choose(&all, &look(LabelShow::Always, true), VIEW, 99)),
            [1, 3]
        );
        assert_eq!(
            units(&choose(&all, &look(LabelShow::Selected, false), VIEW, 99)),
            [3, 4]
        );
        assert_eq!(
            units(&choose(&all, &look(LabelShow::Selected, true), VIEW, 99)),
            [3]
        );
    }

    /// Red when the cap is ignored or when it keeps the far units and drops the near ones.
    #[test]
    fn at_most_max_labels_show_and_the_nearest_to_the_centre_win() {
        let all: Vec<Candidate> = (0..200)
            .map(|unit| candidate(unit, true, false, 5.0 * unit as f32, 300.0))
            .collect();
        let chosen = choose(&all, &look(LabelShow::Always, false), VIEW, MAX_LABELS);
        assert_eq!(chosen.len(), MAX_LABELS);
        // The units 60 to 140 stand at x = 300 to 700, the nearest to the centre x = 500.
        assert!(
            chosen
                .iter()
                .all(|candidate| (60..=140).contains(&candidate.unit))
        );
        assert_eq!(chosen[0].unit, 100);
    }

    /// Red when the look ignores `world.unit_labels`, or does not qualify the font with the package.
    #[test]
    fn the_look_follows_the_world_block() {
        let world: turts_mod_api::WorldStyle = ron::from_str(
            r##"(ground: "#000000", grid: "#000000", selection: "#ffffff", health: "#00ff00", range: "#ffffff", show_range: false,
                tooltip: (background: "#000000", colour: "#ffffff", font: None, size: 14),
                health_bar: (width: 40, height: 5, background: "#000000", health: "#00ff00"),
                unit_labels: Some((show: Selected, own_only: true, colour: "#ff0000", font: Some("name_font"), size: 15)))"##,
        )
        .unwrap();
        let look = LabelLook::from_world(Some(&world), "pkg").expect("labels on");
        assert_eq!(look.show, LabelShow::Selected);
        assert!(look.own_only);
        assert_eq!(look.colour, Color::srgb(1.0, 0.0, 0.0));
        assert_eq!(look.size, 15);
        assert_eq!(look.font.as_deref(), Some("pkg:name_font"));
        assert_eq!(LabelLook::from_world(None, "pkg"), None);
        let mut off = world;
        off.unit_labels = None;
        assert_eq!(
            LabelLook::from_world(Some(&off), "pkg"),
            None,
            "None: no labels"
        );
    }
}
