//! A cheap question about a world: was anything written since a mark?
//!
//! The audit builds a state of the whole world (about 55 microseconds, 30 KB of rows) at the start and at the end of
//! each operation. In a late match about 95 of 100 operations start in the state that the operation before ended
//! in, and 30 of 100 change nothing (measured 2026-11-30 on the hvm match). A state that is built again for
//! nothing is the main cost of `--audit` on the host thread. The question "was the world written since the last
//! build?" is answered by the change ticks that every write leaves on a component (a resource is a component of one
//! entity in this Bevy, asked one by one), by the number of entities of each table (a spawn, a despawn, an insert or a remove of a
//! component moves entities between tables), and it needs no list of the things that the state reads: it asks about
//! every column of the world, so a new component or resource is covered. A write that the question cannot see
//! (a write behind a cell, `Mut::bypass_change_detection`) would be a defect of the engine; the search found none in
//! `turts_sim` (`crates/turts_checks/tests/change_ticks.rs` keeps it so), and `TURTS_AUDIT_VERIFY_REUSE` builds the state
//! again at each reuse and stops on a difference. WITHOUT VERIFY MODE A WRITE WITH NO CHANGE TICK IS NOT SEEN.
//!
//! The question over-reports: a write of an equal value, or of a component that the state does not read, says
//! "written". That costs a build, never a wrong state.

use bevy_ecs::{
    change_detection::{MAX_CHANGE_AGE, Tick},
    component::{Component, ComponentId},
    world::World,
};

/// The point after which a write counts. Writes before the mark are older than it; a write at or after the
/// mark is newer (the build of a state moves the change tick of the world on first, so a later write has a
/// tick that is at least the tick of the build).
#[derive(Debug)]
pub(crate) struct WorldMark {
    since: Tick,
    /// The entity count of each table at the mark.
    tables: Vec<u32>,
    /// How many resources the world has (a resource that came or went is a write).
    resources: usize,
    /// The resources that are not asked about: the trail of the audit (the capture writes it itself) and the
    /// resources of the engine and of the host (`ignored_resources`).
    ignored: Vec<ComponentId>,
}

/// The resources that no state of the audit reads: `R` (the trail, which the capture writes) and every resource
/// whose type path starts with one of `prefixes` (`bevy_`: the clocks and the registries of Bevy, written in
/// every tick; `turts_server::`: the plumbing of the host). A state of the audit reads `turts_sim` types only.
pub(crate) fn ignored_resources<R: Component>(
    world: &World,
    prefixes: &[&str],
) -> Vec<ComponentId> {
    let mut ignored: Vec<ComponentId> = world.component_id::<R>().into_iter().collect();
    for (id, info, _) in world.iter_resources() {
        let name = info.name();
        if prefixes.iter().any(|prefix| name.starts_with(prefix)) {
            ignored.push(id);
        }
    }
    ignored
}

/// A mark that is more than `MAX_CHANGE_AGE` world ticks old: Bevy clamps the age of the mark and the age of a write to the
/// same number, so a write after the mark is not told from the mark. (A mark older than 2^32 ticks wraps and is not
/// seen here; a mark is built again at the start of every tick of the simulation, about 150 world ticks apart.)
fn mark_is_too_old(this_run: Tick, since: Tick) -> bool {
    this_run.get().wrapping_sub(since.get()) > MAX_CHANGE_AGE
}

impl WorldMark {
    /// The mark of the world now, right after a build. `ignored`: `ignored_resources`.
    pub(crate) fn of(world: &World, ignored: Vec<ComponentId>) -> Self {
        Self {
            since: Tick::new(world.read_change_tick().get().wrapping_sub(1)),
            tables: world
                .storages()
                .tables
                .iter()
                .map(|table| table.entity_count())
                .collect(),
            resources: world.iter_resources().count(),
            ignored,
        }
    }

    /// Nothing in the world was written, spawned, despawned or moved between tables since the mark.
    ///
    /// A mark that is older than the range of the change ticks of Bevy (`MAX_CHANGE_AGE`) cannot tell an old write
    /// from a new one (the ticks wrap and Bevy clamps them): it says "written", which forces a build.
    ///
    /// LIMIT: only a write that leaves a change tick is seen (see the header of this file). A write with no change tick
    /// (`bypass_change_detection`, a sparse set, a non-send resource, a cell) is not: the scan of
    /// `crates/turts_checks/tests/change_ticks.rs` keeps these out of `turts_sim`, and `TURTS_AUDIT_VERIFY_REUSE`
    /// finds the rest at run time.
    pub(crate) fn unchanged(&self, world: &World) -> bool {
        let this_run = world.read_change_tick();
        if mark_is_too_old(this_run, self.since) {
            return false;
        }
        // The resources are not in the tables: ask each one.
        let mut resources = 0;
        for (id, _, _) in world.iter_resources() {
            resources += 1;
            if !self.ignored.contains(&id)
                && world
                    .get_resource_change_ticks_by_id(id)
                    .is_some_and(|ticks| ticks.is_changed(self.since, this_run))
            {
                return false;
            }
        }
        if resources != self.resources {
            return false;
        }
        let tables = &world.storages().tables;
        if tables.len() != self.tables.len() {
            return false;
        }
        for (table, count) in tables.iter().zip(&self.tables) {
            if table.entity_count() != *count {
                return false;
            }
        }
        // The columns of each table, by component. Every archetype names the components of its table.
        for archetype in world.archetypes().iter() {
            let Some(table) = tables.get(archetype.table_id()) else {
                continue;
            };
            if table.entity_count() == 0 {
                continue;
            }
            for id in archetype.table_components() {
                if self.ignored.contains(&id) {
                    continue;
                }
                let Some(ticks) = table.get_changed_ticks_slice_for(id) else {
                    continue;
                };
                // SAFETY: `get_changed_ticks_slice_for` gives as many ticks as the table has entities (the
                // contract of `Column::get_changed_ticks_slice`, bevy_ecs 0.20 `storage/table/column.rs`: `len` is
                // the number of elements; the table passes its own `entity_count()`). A tick is a plain `Copy`
                // number in an `UnsafeCell`: a read is sound when no write runs at the same time. The only
                // caller (`transaction::current_state`) holds `&mut World` and lends it as `&World` for this
                // call, so no system and no other thread writes a tick during the read.
                #[allow(unsafe_code)]
                let newer = ticks
                    .iter()
                    .any(|tick| unsafe { *tick.get() }.is_newer_than(self.since, this_run));
                if newer {
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{WorldMark, ignored_resources};
    use bevy_ecs::{component::Component, prelude::Resource, world::World};

    #[derive(Component)]
    struct Mark(u32);
    #[derive(Component)]
    struct Extra;
    #[derive(Resource, Default)]
    struct Counter(u32);
    #[derive(Resource, Default)]
    struct Ignored(u32);

    fn world() -> World {
        let mut world = World::new();
        world.insert_resource(Counter(0));
        world.insert_resource(Ignored(0));
        world.spawn(Mark(1));
        world.spawn((Mark(2), Extra));
        world
    }

    /// The mark is taken after a tick of the world moved on, as the build of a state does.
    fn marked(world: &mut World) -> WorldMark {
        world.increment_change_tick();
        WorldMark::of(world, ignored_resources::<Ignored>(world, &[]))
    }

    /// Red when the question misses a kind of write: nothing written is "unchanged"; a write of a resource, a
    /// write of a component, a spawn, a despawn, an insert and a remove of a component each make it
    /// "changed", with or without a system tick between; a write of the ignored resource does not.
    #[test]
    fn a_write_of_any_kind_is_seen_and_the_ignored_resource_is_not() {
        let mut world = world();
        let mark = marked(&mut world);
        assert!(mark.unchanged(&world), "nothing was written");
        world.resource_mut::<Ignored>().0 = 9;
        assert!(
            mark.unchanged(&world),
            "the ignored resource is not asked about"
        );
        world.resource_mut::<Counter>().0 += 1;
        assert!(!mark.unchanged(&world), "a resource write");

        let mut world = self::world();
        let mark = marked(&mut world);
        let entity = world
            .query::<(bevy_ecs::entity::Entity, &Mark)>()
            .iter(&world)
            .next()
            .unwrap()
            .0;
        world.get_mut::<Mark>(entity).unwrap().0 = 7;
        assert!(!mark.unchanged(&world), "a component write");

        let mut world = self::world();
        let mark = marked(&mut world);
        world.spawn(Mark(3));
        assert!(!mark.unchanged(&world), "a spawn");

        let mut world = self::world();
        let mark = marked(&mut world);
        let entity = world
            .query::<(bevy_ecs::entity::Entity, &Mark)>()
            .iter(&world)
            .next()
            .unwrap()
            .0;
        world.despawn(entity);
        assert!(!mark.unchanged(&world), "a despawn");

        let mut world = self::world();
        let mark = marked(&mut world);
        let entity = world
            .query::<(bevy_ecs::entity::Entity, &Mark)>()
            .iter(&world)
            .next()
            .unwrap()
            .0;
        world.entity_mut(entity).insert(Extra);
        assert!(!mark.unchanged(&world), "an insert of a component");

        let mut world = self::world();
        let mark = marked(&mut world);
        let entity = world
            .query::<(bevy_ecs::entity::Entity, &Extra)>()
            .iter(&world)
            .next()
            .unwrap()
            .0;
        world.entity_mut(entity).remove::<Extra>();
        assert!(!mark.unchanged(&world), "a remove of a component");
    }

    /// A mark older than the range of the change ticks (`MAX_CHANGE_AGE`) cannot tell a write after it from the mark:
    /// Bevy clamps both ages to the same number, so a write that is newer than the mark counts as not newer. Such a
    /// mark must say "written". Red when the age is not checked or the limit is off by one. (The question over a
    /// whole world cannot show it: the entities of any world have recent ticks that say "written" for their own
    /// reason, so the limit is tested in the function that decides it; `unchanged` calls it first.)
    #[test]
    fn a_mark_older_than_the_range_of_the_change_ticks_is_too_old() {
        use bevy_ecs::change_detection::{MAX_CHANGE_AGE, Tick};
        let now = Tick::new(5_000);
        let at = |age: u32| Tick::new(5_000u32.wrapping_sub(age));
        assert!(!super::mark_is_too_old(now, at(0)));
        assert!(!super::mark_is_too_old(now, at(1)));
        assert!(!super::mark_is_too_old(now, at(MAX_CHANGE_AGE)));
        assert!(super::mark_is_too_old(now, at(MAX_CHANGE_AGE + 1)));
        assert!(super::mark_is_too_old(now, at(u32::MAX)));
    }

    /// A write that came before the mark does not count, with ticks of systems between.
    #[test]
    fn a_write_before_the_mark_is_not_a_write_after_it() {
        let mut world = world();
        world.resource_mut::<Counter>().0 = 5;
        let mark = marked(&mut world);
        assert!(mark.unchanged(&world));
        world.increment_change_tick();
        world.increment_change_tick();
        assert!(
            mark.unchanged(&world),
            "ticks of systems that wrote nothing"
        );
    }
}
