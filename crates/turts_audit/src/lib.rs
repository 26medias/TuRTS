mod combat_rules;
mod format;
mod outcome;
mod paid;
mod repair_rules;
mod replay;
mod script;
mod sight;
mod stats;
mod terrain;
mod utilities;

pub use format::{
    ActorBotInstallation, ActorInstallation, ActorLogIdentity, ActorLogRecord, ActorOperatorLimits,
    ActorPhase, ActorTask, EconomyLogRecord, actor_profile_hash,
};
pub use replay::{
    Catalog, LogElider, LogRestorer, StateRing, StreamValidator, TerrainElider, elide_catalog,
    read_jsonl, read_jsonl_file, restore_catalogs, validate_records, validate_records_with_sight,
    validate_records_with_trusted_sight,
};

/// A comparison of a content id with its text that makes no `String` (`id.to_string() == text` made one
/// for each unit and each state: the audit looked up the definition of every unit this way).
pub(crate) trait ContentText {
    fn is_text(&self, text: &str) -> bool;
}

impl ContentText for turts_mod_api::ContentId {
    fn is_text(&self, text: &str) -> bool {
        let package = self.package.0.as_str();
        text.len() == package.len() + 1 + self.local.len()
            && text.starts_with(package)
            && text[package.len()..].starts_with(':')
            && text.ends_with(self.local.as_str())
    }
}

#[cfg(test)]
mod content_text_tests {
    use super::ContentText;

    /// Red when the comparison accepts a shifted colon or a different length, or refuses the text of
    /// the id. `a:bc` and `ab:c` have the same length and the same letters.
    #[test]
    fn a_content_id_equals_exactly_its_text() {
        let id = turts_mod_api::ContentId::parse("pack:unit").unwrap();
        assert!(id.is_text("pack:unit"));
        assert!(!id.is_text("pack:unit2"));
        assert!(!id.is_text("pack:uni"));
        assert!(!id.is_text("pac:kunit"));
        assert!(!id.is_text("packXunit"));
        assert!(!id.is_text(""));
        let id = turts_mod_api::ContentId::parse("a:bc").unwrap();
        assert!(id.is_text("a:bc"));
        assert!(!id.is_text("ab:c"));
        assert_eq!(id.to_string(), "a:bc");
    }
}
