//! The ground overlay of the placement mode, and the text at the pointer (API 0.2.33 lane place3).
//!
//! While the player places a building, the ground that cannot hold it is painted: dark and hatched
//! where the player does not see well enough (`placement_unknown`), dark blue outside the build area,
//! red under buildings, orange in the gap round a building and by a resource field. The legal ground
//! stays clear. The classes come from `turts_interaction::placement::ground_map`, which runs the
//! same rule as the ghost (and the server), cell by cell: the picture cannot disagree with the
//! ghost colour. It is one quad and one small texture, with no entity for a cell; the texture is
//! written again only when the buildings, the build areas, the fields or the observed cells change,
//! and at most four times a second. How shipped games do it: StarCraft II and Age of Empires II
//! paint the ground that refuses the building red while the player places it; Command & Conquer
//! shows the build area as a lit zone.

use super::*;
use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    mesh::PlaneMeshBuilder,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use turts_interaction::placement::{GroundMap, ground};

/// The most cells in the map of the legal ground. A map of 256 x 192 metres has cells of one metre.
const MAX_CELLS: u32 = 65_536;
/// The least time between two maps, in seconds.
const MIN_SECS_BETWEEN: f64 = 0.25;
/// The height of the overlay over the ground, in metres: over the ground, under the models.
const LIFT: f32 = 0.05;

#[derive(Resource, Default)]
pub(super) struct PlacementOverlay {
    entity: Option<Entity>,
    image: Option<Handle<Image>>,
    material: Option<Handle<StandardMaterial>>,
    /// The content id and the signature of the facts of the last map.
    shown: Option<(String, u64)>,
    computed_at: f64,
    /// The map size (metres) of the quad.
    quad: Vec2,
    /// API 0.2.37, a map with terrain: the verdict of the terrain under a footprint, for each point of
    /// the map that was asked, for footprints on ground that the player sees now. It depends on the terrain
    /// and the recipe only, so it is kept until the terrain or the recipe changes. The key is the content id
    /// and the sum of the revisions of the terrain.
    verdicts: std::collections::HashMap<(i32, i32), Result<f32, &'static str>>,
    verdict_key: Option<(String, u64)>,
    /// For the log and the measure: how many maps were made, and how long the last one took (ms).
    pub(super) maps_made: u32,
    pub(super) last_map_ms: f32,
}

#[derive(Component)]
pub(super) struct PlacementOverlayQuad;

/// The colour of a class of the map, as sRGB bytes with alpha.
pub(super) fn class_colour(class: u8) -> [u8; 4] {
    match class {
        ground::FREE => [0, 0, 0, 0],
        ground::UNSEEN => [8, 10, 20, 150],
        ground::OUT_OF_AREA => [25, 40, 90, 120],
        ground::BLOCKED => [230, 40, 40, 125],
        ground::NEAR_BUILDING => [255, 140, 30, 95],
        ground::NEAR_RESOURCE => [235, 205, 50, 95],
        ground::NONFLAT => [150, 90, 210, 125],
        _ => [120, 120, 120, 100],
    }
}

/// The pixels of the map: one RGBA texel for each cell. The unseen ground is hatched: a stripe of
/// two cells in each four, along the diagonal, so that it differs from a plain dark class.
pub(super) fn paint(map: &GroundMap) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(map.classes.len() * 4);
    for (index, class) in map.classes.iter().enumerate() {
        let (column, row) = (index as u32 % map.columns, index as u32 / map.columns);
        let mut colour = class_colour(*class);
        if *class == ground::UNSEEN && (column + row) % 4 >= 2 {
            colour[3] = 70;
        }
        bytes.extend_from_slice(&colour);
    }
    bytes
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sync_overlay(
    mut commands: Commands,
    runtime: Res<CoreRuntime>,
    state: Res<ReplicaState>,
    acquired: Option<Res<crate::join::AcquiredPackages>>,
    time: Res<Time>,
    mut overlay: ResMut<PlacementOverlay>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut quads: Query<&mut Visibility, With<PlacementOverlayQuad>>,
    mut ground_materials: ResMut<Assets<crate::ground::GroundMaterial>>,
    tiles: Query<
        &MeshMaterial3d<crate::ground::GroundMaterial>,
        With<crate::terrain::render::TerrainTile>,
    >,
    cliff: Option<Res<crate::terrain::render::CliffLook>>,
) {
    // The material of the cell tops and, on a map with its own cliff material, the material of the walls: the skirt of
    // a wall leans out over the lower ground, so the wall must show the map too (see `ground.wesl`).
    let handles = overlay_materials(&tiles, cliff.as_deref());
    let armed = runtime
        .core()
        .and_then(|core| core.placement_state().armed_content())
        .map(str::to_owned);
    let (Some(content), Some(replica), Some(welcome), Some(acquired)) =
        (armed, state.replica.as_ref(), state.welcome, acquired)
    else {
        hide(&mut overlay, &mut quads);
        set_terrain_overlay(&mut ground_materials, handles, &overlay, false);
        return;
    };
    // A map with terrain has uneven ground: a flat quad would cut through it, so the ground shader
    // paints the map over the cell tops (API 0.2.37). Before the terrain has come, there is no map.
    let terrain = replica.terrain.as_ref();
    if acquired.0.content.terrain.is_some() && terrain.is_none() {
        hide(&mut overlay, &mut quads);
        set_terrain_overlay(&mut ground_materials, handles, &overlay, false);
        return;
    }
    let map = Vec2::new(acquired.0.map_size.0, acquired.0.map_size.1);
    let facts = runtime.placement_facts_now();
    let signature = turts_interaction::placement::ground_signature(facts, &content, welcome.slot)
        .wrapping_add(
            terrain
                .map_or(0, |terrain| terrain.revision_total())
                .wrapping_mul(0x9E37_79B9_7F4A_7C15),
        );
    let now = time.elapsed_secs_f64();
    let current = overlay
        .shown
        .as_ref()
        .is_some_and(|(shown, last)| *shown == content && *last == signature);
    let due = overlay
        .shown
        .as_ref()
        .is_none_or(|(shown, _)| *shown != content)
        || now - overlay.computed_at >= MIN_SECS_BETWEEN;
    if !current && due {
        let started = Instant::now();
        // The terrain check is the one of the ghost (`crate::terrain::foundation`). Two things keep it cheap:
        // the fog test of each terrain cell is made once here, and the verdict of a footprint on cells that
        // the player sees all now (the verdict does not depend on the fog then) is kept between maps.
        let layout = terrain.map(|terrain| terrain.layout.clone());
        let (columns, rows) = layout
            .as_ref()
            .map_or((0, 0), |layout| (layout.grid.columns, layout.grid.rows));
        let current: Vec<bool> = terrain.map_or_else(Vec::new, |terrain| {
            let mut budget = turts_rules::terrain::geometry::Budget::new(usize::MAX);
            (0..rows)
                .flat_map(|y| (0..columns).map(move |x| (x, y)))
                .map(|(x, y)| {
                    crate::terrain::cell_current(
                        &terrain.geometry,
                        replica.knowledge.as_deref(),
                        turts_mod_api::TerrainCell { x, y },
                        &mut budget,
                    )
                })
                .collect()
        });
        // Prefix sums of the cells that are not observed, to count them in a box in one step.
        let stride = columns as usize + 1;
        let mut unseen = vec![0u32; stride * (rows as usize + 1)];
        for y in 0..rows as usize {
            for x in 0..columns as usize {
                let own = u32::from(!current[y * columns as usize + x]);
                unseen[(y + 1) * stride + x + 1] =
                    own + unseen[y * stride + x + 1] + unseen[(y + 1) * stride + x]
                        - unseen[y * stride + x];
            }
        }
        let key = (
            content.clone(),
            terrain.map_or(0, |terrain| terrain.revision_total()),
        );
        if overlay.verdict_key.as_ref() != Some(&key) {
            overlay.verdicts.clear();
            overlay.verdict_key = Some(key);
        }
        let verdicts = std::cell::RefCell::new(std::mem::take(&mut overlay.verdicts));
        let check = |point: Vec2, radius: f32| {
            let terrain = terrain.ok_or("placement_unknown")?;
            let width = terrain.layout.cell_width();
            let (low_x, high_x) = ((point.x - radius) / width, (point.x + radius) / width);
            let (low_y, high_y) = ((point.y - radius) / width, (point.y + radius) / width);
            let inside =
                low_x >= 0.0 && low_y >= 0.0 && high_x < columns as f32 && high_y < rows as f32;
            let seen = inside && {
                let (x0, x1) = (low_x.floor() as usize, high_x.floor() as usize + 1);
                let (y0, y1) = (low_y.floor() as usize, high_y.floor() as usize + 1);
                unseen[y1 * stride + x1] + unseen[y0 * stride + x0]
                    == unseen[y0 * stride + x1] + unseen[y1 * stride + x0]
            };
            if !seen {
                return crate::terrain::foundation(
                    &terrain.geometry,
                    &|cell| {
                        current
                            .get(cell.y as usize * columns as usize + cell.x as usize)
                            .copied()
                            .unwrap_or(false)
                    },
                    point,
                    radius,
                );
            }
            let at = ((point.x * 4.0) as i32, (point.y * 4.0) as i32);
            if let Some(verdict) = verdicts.borrow().get(&at) {
                return *verdict;
            }
            let verdict = crate::terrain::foundation(&terrain.geometry, &|_| true, point, radius);
            verdicts.borrow_mut().insert(at, verdict);
            verdict
        };
        let Some(ground) = turts_interaction::placement::ground_map_on(
            facts,
            &content,
            welcome.slot,
            map,
            MAX_CELLS,
            terrain.is_some().then_some(&check),
        ) else {
            hide(&mut overlay, &mut quads);
            set_terrain_overlay(&mut ground_materials, handles, &overlay, false);
            return;
        };
        overlay.verdicts = verdicts.into_inner();
        let pixels = paint(&ground);
        let size = Extent3d {
            width: ground.columns,
            height: ground.rows,
            depth_or_array_layers: 1,
        };
        let same_size = overlay
            .image
            .as_ref()
            .and_then(|handle| images.get(handle))
            .is_some_and(|image| image.texture_descriptor.size == size);
        match overlay.image.as_ref().filter(|_| same_size) {
            Some(handle) => {
                if let Some(mut image) = images.get_mut(handle) {
                    image.data = Some(pixels);
                }
            }
            None => {
                let mut image = Image::new(
                    size,
                    TextureDimension::D2,
                    pixels,
                    TextureFormat::Rgba8UnormSrgb,
                    RenderAssetUsages::default(),
                );
                // Crisp cells: the edge of a class is where the rule changes.
                image.sampler = ImageSampler::nearest();
                let handle = images.add(image);
                overlay.image = Some(handle.clone());
                // A map with terrain has no quad: the ground shader paints the map (API 0.2.37).
                if terrain.is_none() {
                    let material = materials.add(StandardMaterial {
                        base_color_texture: Some(handle),
                        unlit: true,
                        alpha_mode: AlphaMode::Blend,
                        cull_mode: None,
                        ..default()
                    });
                    overlay.material = Some(material.clone());
                    if let Some(entity) = overlay.entity.take() {
                        commands.entity(entity).despawn();
                    }
                    let mesh = meshes.add(PlaneMeshBuilder::from_size(map).build());
                    let entity = commands
                        .spawn((
                            PlacementOverlayQuad,
                            Mesh3d(mesh),
                            MeshMaterial3d(material),
                            Transform::from_xyz(map.x * 0.5, LIFT, map.y * 0.5),
                            Visibility::Visible,
                            bevy::light::NotShadowCaster,
                            bevy::picking::Pickable::IGNORE,
                        ))
                        .id();
                    overlay.entity = Some(entity);
                }
                overlay.quad = map;
            }
        }
        overlay.shown = Some((content, signature));
        overlay.computed_at = now;
        overlay.maps_made += 1;
        overlay.last_map_ms = started.elapsed().as_secs_f32() * 1000.0;
        // One line in sixteen: the measure of the cost of a map (the browser console shows it).
        if overlay.maps_made % 16 == 1 {
            bevy::log::info!(
                "placement overlay: map {} made in {:.2} ms ({} x {} cells)",
                overlay.maps_made,
                overlay.last_map_ms,
                size.width,
                size.height
            );
        }
    }
    if terrain.is_some() {
        set_terrain_overlay(&mut ground_materials, handles, &overlay, true);
    }
    for mut visibility in &mut quads {
        if *visibility != Visibility::Visible {
            *visibility = Visibility::Visible;
        }
    }
}

/// The materials that show the map of the legal ground: the cell tops, and the cliff walls when they have their own
/// material.
fn overlay_materials<'a>(
    tiles: &'a Query<
        &MeshMaterial3d<crate::ground::GroundMaterial>,
        With<crate::terrain::render::TerrainTile>,
    >,
    cliff: Option<&'a crate::terrain::render::CliffLook>,
) -> [Option<&'a Handle<crate::ground::GroundMaterial>>; 2] {
    [
        tiles.iter().next().map(|material| &material.0),
        cliff.map(|look| &look.material),
    ]
}

/// Switch the map of the legal ground on or off in the ground materials of a map with terrain. A material is
/// written only when its settings differ, so a still frame marks none changed.
fn set_terrain_overlay(
    materials: &mut Assets<crate::ground::GroundMaterial>,
    handles: [Option<&Handle<crate::ground::GroundMaterial>>; 2],
    overlay: &PlacementOverlay,
    on: bool,
) {
    let want = if on {
        Vec4::new(overlay.quad.x, overlay.quad.y, 1.0, 0.0)
    } else {
        Vec4::ZERO
    };
    let image = if on { overlay.image.clone() } else { None };
    for handle in handles.into_iter().flatten() {
        let stale = materials
            .get(handle)
            .is_some_and(|m| m.extension.placement != want || m.extension.placement_map != image);
        if stale && let Some(mut material) = materials.get_mut(handle) {
            material.extension.placement = want;
            material.extension.placement_map = image.clone();
        }
    }
}

fn hide(
    overlay: &mut PlacementOverlay,
    quads: &mut Query<&mut Visibility, With<PlacementOverlayQuad>>,
) {
    overlay.shown = None;
    for mut visibility in quads.iter_mut() {
        if *visibility != Visibility::Hidden {
            *visibility = Visibility::Hidden;
        }
    }
}

/// The text of a refusal at the pointer. The `reasons` map of the package gives the words; a text
/// with `{name}` gets the name of the building that is in the way there. A text of the causes that
/// name a building (`site_blocked`, `site_near_building`) with no `{name}` gets the name at its end, in
/// brackets, so that the player learns which building it is. With no text in the package the engine words
/// are used, and they name the building ("Too close to the Barracks").
pub(crate) fn reason_text(
    interface: Option<&turts_mod_api::InterfaceDef>,
    key: &str,
    name: Option<&str>,
) -> String {
    if let Some(text) = interface.and_then(|interface| interface.reasons.get(key)) {
        return match name {
            Some(name) if text.contains("{name}") => text.replace("{name}", name),
            Some(name) if matches!(key, "site_blocked" | "site_near_building") => {
                format!("{text} ({name})")
            }
            _ => text.replace("{name}", "building"),
        };
    }
    match (key, name) {
        ("site_near_building", Some(name)) => format!("Too close to the {name}"),
        ("site_blocked", Some(name)) => format!("The {name} is in the way"),
        _ => crate::feedback::notice_fallback(key).to_owned(),
    }
}

#[derive(Component)]
pub(super) struct PlacementHint;

/// The refusal at the pointer: a line of text by the cursor while the ghost is refused. It comes from
/// `Ghost::reason`, the cause that the shared rule gave for the colour of the ghost.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync_hint(
    mut commands: Commands,
    runtime: Res<CoreRuntime>,
    windows: Query<&Window, With<PrimaryWindow>>,
    acquired: Option<Res<crate::join::AcquiredPackages>>,
    assets: Res<VisualAssets>,
    widget_assets: Option<Res<crate::widgets::assets::WidgetAssets>>,
    mut hints: Query<(Entity, &mut Node, &mut Text), With<PlacementHint>>,
) {
    let shown = runtime
        .placement_ghost
        .as_ref()
        .filter(|ghost| !ghost.valid)
        .zip(windows.iter().next().and_then(Window::cursor_position))
        .and_then(|(ghost, cursor)| {
            let acquired = acquired.as_ref()?;
            let key = ghost.reason.as_deref()?;
            let name = ghost.blocker.as_deref().and_then(|content| {
                acquired
                    .0
                    .content
                    .catalog
                    .units
                    .get(&ContentId::parse(content).ok()?)
                    .map(|unit| unit.name.as_str())
            });
            Some((
                reason_text(acquired.0.presentation.interface.as_ref(), key, name),
                cursor,
            ))
        });
    let Some((text, cursor)) = shown else {
        for (entity, _, _) in &hints {
            commands.entity(entity).despawn();
        }
        return;
    };
    let width = windows.iter().next().map_or(f32::MAX, Window::width);
    let mut found = false;
    for (_, mut node, mut label) in &mut hints {
        found = true;
        if label.0 != text {
            *label = Text::new(text.clone());
        }
        hint_corner(&mut node, cursor, width);
    }
    if !found {
        let font = assets
            .tooltip_font
            .as_deref()
            .and_then(|id| widget_assets.as_ref().and_then(|assets| assets.font(id)))
            .unwrap_or_default();
        commands.spawn((
            PlacementHint,
            Text::new(text),
            TextFont {
                font_size: FontSize::Px(f32::from(assets.tooltip_size)),
                font: FontSource::Handle(font),
                ..default()
            },
            TextColor(assets.placement_style.invalid()),
            BackgroundColor(assets.tooltip_background.with_alpha(0.92)),
            {
                let mut node = Node {
                    position_type: PositionType::Absolute,
                    padding: UiRect::axes(px(6), px(3)),
                    ..default()
                };
                hint_corner(&mut node, cursor, width);
                node
            },
            bevy::picking::Pickable::IGNORE,
        ));
    }
}

/// Put the text by the pointer: below and to the right of it, and, in the right part of the window,
/// to the left of it, so that the text never runs off the edge (the width of the text is not known).
fn hint_corner(node: &mut Node, cursor: Vec2, window_width: f32) {
    node.top = px(cursor.y + 22.0);
    if cursor.x > window_width * 0.55 {
        node.left = Val::Auto;
        node.right = px(window_width - cursor.x + 6.0);
    } else {
        node.left = px(cursor.x + 18.0);
        node.right = Val::Auto;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The interface of `holdfast` with only the given reason texts.
    fn interface(reasons: &[(&str, &str)]) -> turts_mod_api::InterfaceDef {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../mods/holdfast/interface/hud.ron");
        let mut interface: turts_mod_api::InterfaceDef =
            ron::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        interface.reasons = reasons
            .iter()
            .map(|(key, text)| ((*key).to_owned(), (*text).to_owned()))
            .collect();
        interface
    }

    /// Red when the text ignores the package, or when `{name}` is not replaced, or when the engine
    /// words do not name the building.
    #[test]
    fn the_text_at_the_pointer_uses_the_package_words_and_names_the_building() {
        let package = interface(&[("site_near_building", "Keep away from the {name}.")]);
        assert_eq!(
            reason_text(Some(&package), "site_near_building", Some("Barracks")),
            "Keep away from the Barracks."
        );
        assert_eq!(
            reason_text(Some(&package), "site_near_building", None),
            "Keep away from the building."
        );
        // No text in the package: the engine words, and they name the building.
        assert_eq!(
            reason_text(None, "site_near_building", Some("Barracks")),
            "Too close to the Barracks"
        );
        assert_eq!(
            reason_text(None, "site_blocked", Some("Pylon")),
            "The Pylon is in the way"
        );
        assert_eq!(
            reason_text(None, "placement_unknown", None),
            "You cannot see that spot well enough to build there"
        );
        assert_eq!(
            reason_text(None, "site_out_of_area", None),
            "Too far from your base"
        );
        // A text with no `{name}` gets the name at its end for the two causes that name a building,
        // and stays as the package wrote it for any other cause.
        let plain = interface(&[
            ("site_blocked", "Something is in the way."),
            ("site_out_of_area", "Too far from your base."),
        ]);
        assert_eq!(
            reason_text(Some(&plain), "site_blocked", Some("Pylon")),
            "Something is in the way. (Pylon)"
        );
        assert_eq!(
            reason_text(Some(&plain), "site_blocked", None),
            "Something is in the way."
        );
        assert_eq!(
            reason_text(Some(&plain), "site_out_of_area", Some("Pylon")),
            "Too far from your base."
        );
    }

    /// Red when the text can run off the right edge: in the right part of the window it hangs left of the pointer.
    #[test]
    fn the_text_at_the_pointer_stays_inside_the_window() {
        let mut node = Node::default();
        hint_corner(&mut node, Vec2::new(200.0, 100.0), 1280.0);
        assert_eq!((node.left, node.right), (px(218.0), Val::Auto));
        hint_corner(&mut node, Vec2::new(1200.0, 100.0), 1280.0);
        assert_eq!((node.left, node.right), (Val::Auto, px(86.0)));
        assert_eq!(node.top, px(122.0));
    }

    /// The map of the legal ground goes on the cell tops and on the cliff walls, and goes off in both. The skirt of a
    /// wall leans out over the lower ground and covers its first metres, so a wall that does not show the map leaves a
    /// gap in it. Red when only the first material (the cell tops) is set, or when the wall keeps the map after
    /// the placement ends.
    #[test]
    fn the_map_of_the_legal_ground_is_set_on_the_cell_tops_and_on_the_walls() {
        use crate::ground::{GroundExtension, GroundMaterial};
        let mut materials = Assets::<GroundMaterial>::default();
        let tops = materials.add(GroundMaterial {
            base: StandardMaterial::default(),
            extension: GroundExtension::default(),
        });
        let walls = materials.add(GroundMaterial {
            base: StandardMaterial::default(),
            extension: GroundExtension::wall(),
        });
        let mut images = Assets::<Image>::default();
        let overlay = PlacementOverlay {
            image: Some(images.add(Image::default())),
            quad: Vec2::new(256.0, 192.0),
            ..default()
        };
        set_terrain_overlay(&mut materials, [Some(&tops), Some(&walls)], &overlay, true);
        for handle in [&tops, &walls] {
            let material = materials.get(handle).unwrap();
            assert_eq!(
                material.extension.placement,
                Vec4::new(256.0, 192.0, 1.0, 0.0)
            );
            assert_eq!(material.extension.placement_map, overlay.image);
        }
        set_terrain_overlay(&mut materials, [Some(&tops), Some(&walls)], &overlay, false);
        for handle in [&tops, &walls] {
            let material = materials.get(handle).unwrap();
            assert_eq!(material.extension.placement, Vec4::ZERO);
            assert!(material.extension.placement_map.is_none());
        }
        // A map with no own wall material has one handle only.
        set_terrain_overlay(&mut materials, [Some(&tops), None], &overlay, true);
        assert_eq!(materials.get(&tops).unwrap().extension.placement.z, 1.0);
        assert_eq!(materials.get(&walls).unwrap().extension.placement.z, 0.0);
    }

    /// The ground shader paints the map on a wall of the own cliff material (`layer.settings.w` is 2), not only
    /// on a face that looks up. Red when the shader keeps the old condition (an upward normal only). The picture
    /// of the browser run shows the result; the shader does not run in a unit test.
    #[test]
    fn the_ground_shader_paints_the_map_on_the_cliff_wall_material() {
        let shader = include_str!("../ground.wesl");
        let line = shader
            .lines()
            .find(|line| line.contains("placement.z > 0.5"))
            .expect("the placement test of the shader");
        assert!(
            line.contains("layer.settings.w > 1.5"),
            "the wall material must paint the map: {line}"
        );
    }

    /// Red when the classes get one colour, or when the unseen ground is not hatched.
    #[test]
    fn each_class_has_its_own_colour_and_the_unseen_ground_is_hatched() {
        let colours: std::collections::BTreeSet<[u8; 4]> =
            (0..=ground::NONFLAT).map(class_colour).collect();
        assert_eq!(colours.len(), usize::from(ground::NONFLAT) + 1);
        assert_eq!(class_colour(ground::FREE)[3], 0, "legal ground is clear");
        let map = GroundMap {
            cell: 1.0,
            columns: 4,
            rows: 1,
            classes: vec![ground::UNSEEN; 4],
        };
        let alphas: Vec<u8> = paint(&map).chunks(4).map(|texel| texel[3]).collect();
        assert_eq!(
            alphas,
            [150, 150, 70, 70],
            "a stripe of two cells in each four"
        );
    }
}
