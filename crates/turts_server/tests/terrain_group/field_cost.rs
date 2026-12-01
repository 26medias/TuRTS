//! Field cost (lane terrain 2): a goal that drifts keeps one field, and the fields of one
//! body class share one class grid. Both cut the cost of the flock on a map with relief; a
//! computer match on the `front` map with relief spent most of each tick on fields.
use super::fixture::{Fixture, VARIANTS};
use turts_net_protocol::{OrderTarget, Pos, QueueMode};
use turts_sim::Vec2;

fn move_to(f: &mut Fixture, labels: &[String], point: Vec2, group: u32) {
    let target = OrderTarget::Point(Pos {
        x: point.x,
        y: point.y,
    });
    let order = f.envelope("order_move", labels, target, QueueMode::Replace, group);
    f.send(0, order);
}
fn unit_audit(f: &Fixture, label: &str) -> turts_sim::terrain::FlockMemberAudit {
    let unit = f.actor(label).unit;
    turts_sim::terrain::privileged_flock_audit(f.app.world())
        .members
        .into_iter()
        .find(|member| member.unit == unit)
        .unwrap_or_else(|| panic!("{label} is not in the flock"))
}

/// A target that walks sends its chaser a new goal in each tick. The chaser keeps one field
/// while the goal stays within a terrain cell of the field goal, and it takes a new field when
/// the goal is farther. 3.5 m of drift on 1 m cells: four fields, not seventy.
/// Red when the field goal is the goal of each tick (seventy different goals in the audit).
#[test]
fn a_goal_that_drifts_keeps_one_field_for_each_terrain_cell() {
    let mut f = Fixture::new("quarry", "GM2-narrow", VARIANTS[0]);
    f.commands.clear();
    let cell = f.surface.grid.cell_width as f32 / f.surface.grid.length_scale as f32;
    let label = "small.0.0".to_owned();
    let mut goals = std::collections::BTreeSet::new();
    for step in 0..70u32 {
        let goal = Vec2::new(20.0, 17.0 + 0.05 * step as f32);
        move_to(&mut f, std::slice::from_ref(&label), goal, 1);
        f.step();
        goals.insert(unit_audit(&f, &label).field_goal);
    }
    assert!(
        (3..=5).contains(&goals.len()),
        "{} field goals for 3.5 m of drift on cells of {cell} m",
        goals.len()
    );
    // A new goal far from the kept one is a new field at once.
    let far = Vec2::new(20.0, 24.0);
    move_to(&mut f, std::slice::from_ref(&label), far, 2);
    f.step();
    goals.insert(unit_audit(&f, &label).field_goal);
    assert!(goals.len() >= 5, "a far goal must take its own field");
}

/// Two groups of one owner and one body class go to two goals: two fields, one class grid.
/// Red when each field reads the terrain and scans the clearance for itself.
#[test]
fn fields_of_one_body_class_share_one_class_grid() {
    let mut f = Fixture::new("quarry", "GM2-narrow", VARIANTS[0]);
    f.commands.clear();
    let first = f.labels(|a| a.label.starts_with("small.0."));
    let second = f.labels(|a| a.label.starts_with("small.3."));
    move_to(&mut f, &first, Vec2::new(20.0, 17.0), 1);
    move_to(&mut f, &second, Vec2::new(22.0, 23.0), 2);
    for _ in 0..10 {
        f.step();
    }
    let (fields, grids) = turts_sim::terrain::privileged_flock_sizes(f.app.world());
    assert_eq!((fields, grids), (2, 1));
}
