//! The membership rule of a field (API 0.2.26). The server (`turts_sim::economy::field`) and the
//! client (the selection panel) both read it, so they cannot disagree.
use crate::{ContentCatalog, ContentId, FieldDef, SlotRelation};

/// The armour class and tags of a unit type, qualified. These are the names that `affects`,
/// `against` and `weapon.bonus` match. Research never changes them.
pub fn armour_names(catalog: &ContentCatalog, content_id: &str) -> Vec<String> {
    ContentId::parse(content_id)
        .ok()
        .and_then(|id| catalog.units.get(&id))
        .and_then(|unit| unit.armour.as_ref())
        .map_or_else(Vec::new, |armour| {
            std::iter::once(armour.class.clone())
                .chain(armour.tags.iter().cloned())
                .collect()
        })
}

/// A unit with these armour `names` matches a name list. An empty list matches every unit.
pub fn matches_names(names: &[String], list: &[String]) -> bool {
    list.is_empty() || names.iter().any(|name| list.contains(name))
}

/// The field of a source at `source` reaches a unit at `target`: the centre distance is at most
/// the radius, the slot relation holds (`relation(slots, source_owner, target_owner)`), and the
/// armour names match `affects`. A field of a slot never reaches a neutral unit (API 0.2.27 with
/// 0.2.26, merge rule): the relations `Enemy`, `Other` and `Any` hold for the neutral owner, so the
/// rule says it here, once, for the server and the client. The field of a neutral unit (a shrine
/// that heals) follows its `slots` relation as it is.
pub fn reaches(
    field: &FieldDef,
    source: (f32, f32),
    source_owner: u8,
    target: (f32, f32),
    target_owner: u8,
    target_names: &[String],
    relation: &dyn Fn(SlotRelation, u8, u8) -> bool,
) -> bool {
    let (dx, dy) = (source.0 - target.0, source.1 - target.1);
    dx * dx + dy * dy <= field.radius * field.radius
        && (target_owner != crate::NEUTRAL_OWNER || source_owner == crate::NEUTRAL_OWNER)
        && relation(field.slots, source_owner, target_owner)
        && matches_names(target_names, &field.affects)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field() -> FieldDef {
        FieldDef {
            radius: 5.0,
            slots: SlotRelation::Same,
            affects: vec!["p:machine".into()],
            weapon_damage: 1,
            armour: vec![],
            repair: None,
        }
    }

    fn same(slots: SlotRelation, a: u8, b: u8) -> bool {
        match slots {
            SlotRelation::Same => a == b,
            _ => true,
        }
    }

    /// Red when a field of a slot reaches a neutral unit (the `Any` relation holds for owner 255), or
    /// when a neutral source stops reaching units.
    #[test]
    fn a_field_of_a_slot_never_reaches_a_neutral_unit() {
        let any = |_: SlotRelation, _: u8, _: u8| true;
        let mut field = field();
        field.slots = SlotRelation::Any;
        field.affects.clear();
        let none: Vec<String> = Vec::new();
        let n = crate::NEUTRAL_OWNER;
        assert!(reaches(&field, (0.0, 0.0), 0, (1.0, 0.0), 1, &none, &any));
        assert!(!reaches(&field, (0.0, 0.0), 0, (1.0, 0.0), n, &none, &any));
        assert!(reaches(&field, (0.0, 0.0), n, (1.0, 0.0), 0, &none, &any));
        assert!(reaches(&field, (0.0, 0.0), n, (1.0, 0.0), n, &none, &any));
    }

    #[test]
    fn the_radius_the_slots_and_the_names_all_must_hold() {
        let names = vec!["p:machine".to_string()];
        let other = vec!["p:body".to_string()];
        assert!(reaches(
            &field(),
            (0.0, 0.0),
            0,
            (3.0, 4.0),
            0,
            &names,
            &same
        ));
        assert!(
            !reaches(&field(), (0.0, 0.0), 0, (3.1, 4.0), 0, &names, &same),
            "outside"
        );
        assert!(
            !reaches(&field(), (0.0, 0.0), 0, (1.0, 1.0), 1, &names, &same),
            "other side"
        );
        assert!(
            !reaches(&field(), (0.0, 0.0), 0, (1.0, 1.0), 0, &other, &same),
            "other class"
        );
    }
}
