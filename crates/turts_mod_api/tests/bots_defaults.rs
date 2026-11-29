//! API 0.2.29 adds fields to the bot profile. A profile that does not use them must encode exactly
//! as before (the replay artifact hashes the encoding of the profile), so no default is written.
use turts_mod_api::BotDef;

#[test]
fn a_profile_without_the_new_fields_does_not_encode_them() {
    for text in [
        include_str!("../../../mods/holdfast/bots/opponent.ron"),
        include_str!("../../../mods/stockyard/bots/opponent.ron"),
    ] {
        let profile: BotDef = ron::from_str(text).expect("the shipped profile parses");
        let json = serde_json::to_string(&profile).unwrap();
        // A field name followed by a colon is a written field; a role may be called "workers".
        for name in [
            "\"patience_secs\":",
            "\"patience_min_units\":",
            "\"retreat\":",
            "\"when\":",
            "\"placement\":",
            "\"counters\":",
            "\"workers\":",
            "\"include_pending\":",
        ] {
            assert!(
                !json.contains(name),
                "{name} is written for an old profile: {json}"
            );
        }
    }
}

/// The fields round-trip when they are used.
#[test]
fn the_new_fields_round_trip() {
    let text = include_str!("../../../mods/showcase_bots/bots/cautious.ron");
    let profile: BotDef = ron::from_str(text).expect("the showcase profile parses");
    let json = serde_json::to_string(&profile).unwrap();
    assert!(
        json.contains("patience_secs") && json.contains("retreat") && json.contains("placement")
    );
    let back: BotDef = serde_json::from_str(&json).unwrap();
    assert_eq!(back, profile);
}
