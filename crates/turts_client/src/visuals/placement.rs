//! The placement ghost, the build-area ring and the gap ring (API 0.2.4, row H11; design 7.2). The
//! core makes the `Ghost` (its point, its verdict and the rings); this file only draws it, with
//! the colours of `world.placement`, `world.build_area_ring` and `world.gap_ring` of the interface.
//! The mesh of the ghost never decides anything: the verdict is the rule of `turts_rules`.

use super::*;
use turts_interaction::placement::Ghost;

/// The drawing style of the placement mode. The default is the colours of a game that writes no
/// `world.placement`: a green ring when the spot is valid, a red ring when it is not, and no other
/// ring.
#[derive(Clone, Debug)]
pub(super) struct Style {
    valid: Color,
    invalid: Color,
    stripes: bool,
    area: Option<(Color, f32)>,
    gap: Option<(Color, f32)>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            valid: Color::srgb(0.2, 1.0, 0.4),
            invalid: Color::srgb(1.0, 0.2, 0.2),
            stripes: false,
            area: None,
            gap: None,
        }
    }
}

impl Style {
    #[cfg(test)]
    pub(super) fn valid(&self) -> Color {
        self.valid
    }

    pub(super) fn invalid(&self) -> Color {
        self.invalid
    }

    pub(super) fn from_world(world: Option<&turts_mod_api::WorldStyle>) -> Self {
        let mut style = Self::default();
        let Some(world) = world else {
            return style;
        };
        if let Some(placement) = &world.placement {
            style.valid = parse_hex(&placement.valid);
            style.invalid = parse_hex(&placement.invalid);
            style.stripes = placement.stripes;
        }
        style.area = world
            .build_area_ring
            .as_ref()
            .map(|line| (parse_hex(&line.colour), line.width));
        style.gap = world
            .gap_ring
            .as_ref()
            .map(|line| (parse_hex(&line.colour), line.width));
        style
    }
}

/// The key of the ghost model in `PropModelWants` (the keys of sites are unit ids, the keys of wrecks
/// have the bit 40).
const GHOST_MODEL_KEY: u64 = u64::MAX - 7;
/// The alpha of the ghost model: the ground and the buildings show through.
const GHOST_ALPHA: f32 = 0.55;

/// The model of the finished building of a recipe: its asset and its placement, or `None` when
/// the package gives the building no model.
pub(super) fn ghost_model<'a>(
    ghost: &Ghost,
    catalog: &turts_mod_api::ContentCatalog,
    models: &'a std::collections::BTreeMap<String, turts_mod_api::ModelDef>,
) -> Option<&'a turts_mod_api::ModelDef> {
    recipe_model(&ghost.content, catalog, models)
}

/// The model of the building that the recipe `recipe` makes (a queued order shows it too).
pub(super) fn recipe_model<'a>(
    recipe: &str,
    catalog: &turts_mod_api::ContentCatalog,
    models: &'a std::collections::BTreeMap<String, turts_mod_api::ModelDef>,
) -> Option<&'a turts_mod_api::ModelDef> {
    let recipe = turts_mod_api::ContentId::parse(recipe).ok()?;
    let unit = catalog.production.get(&recipe)?.output_unit.to_string();
    models.get(&unit)
}

/// The model of the building at the ghost point, translucent, green when the place is legal and red
/// when it is not. Every shipped RTS shows the building itself at the pointer (StarCraft II, Age of
/// Empires II, Warcraft III). The ring stays; the model never decides anything: the verdict is the rule of
/// `turts_rules`. A package that gives the building no model keeps the ring alone.
pub(super) fn sync_ghost_model(
    runtime: Option<Res<crate::core_adapter::CoreRuntime>>,
    acquired: Option<Res<crate::join::AcquiredPackages>>,
    model_state: Option<Res<crate::models::ModelState>>,
    assets: Res<VisualAssets>,
    wants: Option<ResMut<crate::models::PropModelWants>>,
) {
    let (Some(mut wants), Some(acquired), Some(model_state)) = (wants, acquired, model_state)
    else {
        return;
    };
    let Some(ghost) = runtime
        .as_ref()
        .and_then(|runtime| runtime.placement_ghost.as_ref())
    else {
        return;
    };
    let Some(model) = ghost_model(
        ghost,
        &acquired.0.content.catalog,
        &acquired.0.presentation.model_visuals,
    )
    .filter(|model| model_state.has_template(&model.asset)) else {
        return;
    };
    let style = &assets.placement_style;
    let verdict = if ghost.valid {
        style.valid
    } else {
        style.invalid
    };
    wants.0.push(crate::models::PropModelWant {
        key: GHOST_MODEL_KEY,
        asset: model.asset.clone(),
        at: Vec3::new(ghost.point.x, ghost.height, ghost.point.y),
        yaw_deg: model.yaw_deg,
        scale: model.scale,
        lift: model.lift,
        sink: 0.0,
        tint: Some(verdict.with_alpha(GHOST_ALPHA)),
    });
}

/// A flat ring on the ground. A gizmo line has one width for the whole group, so a wider line is
/// drawn as up to four rings side by side (`width` in pixels, about one ring for each pixel).
fn ring(
    gizmos: &mut Gizmos<OrderMarkerGizmoConfigGroup>,
    centre: Vec2,
    height: f32,
    radius: f32,
    colour: Color,
    width: f32,
) {
    let rings = width.round().clamp(1.0, 4.0) as u32;
    for index in 0..rings {
        gizmos.circle(
            Isometry3d::new(
                Vec3::new(centre.x, height, centre.y),
                Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            ),
            radius + index as f32 * 0.05,
            colour,
        );
    }
}

/// An arrow on the ground: the side that an arm or a belt piece faces (API 0.2.28, G7).
fn arrow(
    gizmos: &mut Gizmos<OrderMarkerGizmoConfigGroup>,
    centre: Vec2,
    facing: turts_mod_api::Facing,
    length: f32,
    height: f32,
    colour: Color,
) {
    let along = match facing {
        turts_mod_api::Facing::PosX => Vec2::new(1.0, 0.0),
        turts_mod_api::Facing::NegX => Vec2::new(-1.0, 0.0),
        turts_mod_api::Facing::PosY => Vec2::new(0.0, 1.0),
        turts_mod_api::Facing::NegY => Vec2::new(0.0, -1.0),
    };
    let across = Vec2::new(-along.y, along.x);
    let tip = centre + along * length;
    let point = |at: Vec2| Vec3::new(at.x, height, at.y);
    gizmos.line(point(centre - along * length), point(tip), colour);
    let back = tip - along * (length * 0.5);
    gizmos.line(point(tip), point(back + across * (length * 0.4)), colour);
    gizmos.line(point(tip), point(back - across * (length * 0.4)), colour);
}

/// Draw the ghost for this frame: the build-area rings of the own units, the gap ring and the
/// ghost ring. A refused ghost can have diagonal stripes (`placement.stripes`) so that a player who
/// cannot tell red from green still sees the verdict.
pub(super) fn draw(gizmos: &mut Gizmos<OrderMarkerGizmoConfigGroup>, ghost: &Ghost, style: &Style) {
    let height = ghost.height + 0.08;
    let centre = ghost.point;
    if let Some((colour, width)) = style.area {
        for (area_centre, radius) in &ghost.areas {
            ring(gizmos, *area_centre, height, *radius, colour, width);
        }
    }
    if let Some((colour, width)) = style.gap
        && ghost.gap > 0.0
    {
        ring(
            gizmos,
            centre,
            height,
            ghost.radius + ghost.gap,
            colour,
            width,
        );
    }
    let colour = if ghost.valid {
        style.valid
    } else {
        style.invalid
    };
    ring(gizmos, centre, height, ghost.radius, colour, 2.0);
    if let Some(facing) = ghost.facing {
        arrow(gizmos, centre, facing, ghost.radius, height, colour);
    }
    // A belt drag: one small ring and arrow for each piece, in the verdict colour of the piece.
    for piece in &ghost.line {
        let colour = if piece.valid {
            style.valid
        } else {
            style.invalid
        };
        ring(gizmos, piece.point, height, ghost.radius, colour, 1.0);
        arrow(
            gizmos,
            piece.point,
            piece.facing,
            ghost.radius * 0.7,
            height,
            colour,
        );
    }
    if style.stripes && !ghost.valid {
        // Four chords at 45 degrees across the ring.
        let along = Vec2::splat(std::f32::consts::FRAC_1_SQRT_2);
        let across = Vec2::new(-along.y, along.x);
        for offset in [-0.66_f32, -0.22, 0.22, 0.66] {
            let middle = centre + across * (offset * ghost.radius);
            let half = ghost.radius * (1.0 - offset * offset).sqrt();
            let (from, to) = (middle - along * half, middle + along * half);
            gizmos.line(
                Vec3::new(from.x, height, from.y),
                Vec3::new(to.x, height, to.y),
                colour,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ghost(content: &str, valid: bool) -> Ghost {
        Ghost {
            blocker: None,
            facing: None,
            line: Vec::new(),
            content: content.into(),
            point: Vec2::new(10.0, 20.0),
            height: 0.0,
            radius: 3.0,
            valid,
            reason: None,
            gap: 0.0,
            areas: Vec::new(),
        }
    }

    /// Red when the ghost has no model of the building (a ring and nothing else, the QA picture), or when
    /// it takes the model of another unit.
    #[test]
    fn the_ghost_takes_the_model_of_the_building_that_the_recipe_makes() {
        use turts_mod_api::{ContentId, PaymentPolicy, ResolvedProduction};
        let mut content = crate::content::ClientContent::default();
        let recipe = ContentId::parse("t:build_barracks").unwrap();
        content.catalog.production.insert(
            recipe.clone(),
            ResolvedProduction {
                requires: vec![],
                id: recipe,
                name: "Barracks".into(),
                output_unit: ContentId::parse("t:barracks").unwrap(),
                duration_ms: 1000,
                costs: vec![],
                payment: PaymentPolicy::ChargeOnQueue,
                cancel_refunds: ron::from_str(
                    "(queued:(numerator:1,denominator:1),running:(numerator:1,denominator:2),output_blocked:(numerator:1,denominator:2))",
                )
                .unwrap(),
            },
        );
        let mut models = std::collections::BTreeMap::new();
        for (unit, asset) in [("t:barracks", "t:barracks_glb"), ("t:tank", "t:tank_glb")] {
            let model: turts_mod_api::ModelDef =
                ron::from_str(&format!(r#"(asset: "{asset}", scale: 6.0)"#)).unwrap();
            models.insert(unit.to_owned(), model);
        }
        let found = ghost_model(&ghost("t:build_barracks", true), &content.catalog, &models)
            .expect("the model of the barracks");
        assert_eq!(found.asset, "t:barracks_glb");
        assert!(ghost_model(&ghost("t:build_unknown", true), &content.catalog, &models).is_none());
    }

    /// The tint of a ghost differs for a legal and for a refused spot, and keeps the model readable
    /// (a blend, not a fill).
    #[test]
    fn the_ghost_tint_follows_the_verdict_and_is_translucent() {
        let style = Style::default();
        let good = style.valid.with_alpha(GHOST_ALPHA).to_srgba();
        let bad = style.invalid.with_alpha(GHOST_ALPHA).to_srgba();
        assert!(good.green > good.red && bad.red > bad.green);
        assert!(good.alpha < 1.0 && good.alpha > 0.2);
    }

    /// The style reads the colours of the interface; with no `world.placement` it keeps the green
    /// and the red of a game that writes none. Red when the style ignores the interface.
    #[test]
    fn the_style_follows_the_world_block_of_the_interface() {
        let default = Style::default();
        assert!(!default.stripes && default.area.is_none() && default.gap.is_none());
        let mut world: turts_mod_api::WorldStyle = ron::from_str(
            r##"(ground: "#000000", grid: "#000000", selection: "#ffffff", health: "#00ff00", range: "#ffffff", show_range: false,
                tooltip: (background: "#000000", colour: "#ffffff", font: None, size: 14),
                health_bar: (width: 40, height: 5, background: "#000000", health: "#00ff00"),
                placement: Some((valid: "#00ff00", invalid: "#ff0000", stripes: true)),
                build_area_ring: Some((colour: "#ffff00", width: 3.0)),
                gap_ring: Some((colour: "#0000ff", width: 1.0)))"##,
        )
        .expect("world style parses");
        let style = Style::from_world(Some(&world));
        assert!(style.stripes);
        assert_eq!(style.valid, Color::srgb(0.0, 1.0, 0.0));
        assert_eq!(style.invalid, Color::srgb(1.0, 0.0, 0.0));
        assert_eq!(style.area, Some((Color::srgb(1.0, 1.0, 0.0), 3.0)));
        assert_eq!(style.gap, Some((Color::srgb(0.0, 0.0, 1.0), 1.0)));
        world.placement = None;
        world.gap_ring = None;
        let style = Style::from_world(Some(&world));
        assert_eq!(style.valid, default.valid);
        assert!(style.gap.is_none() && style.area.is_some());
    }
}
