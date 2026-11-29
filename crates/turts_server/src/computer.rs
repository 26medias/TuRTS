//! Compatibility selection for the former computer-slot option. There is no private strategy.
use crate::config::{BotConfig, Cli, HostConfig};
use turts_mod_api::ContentCatalog;

pub(crate) fn configuration(
    config: &HostConfig,
    cli: &Cli,
    catalog: &ContentCatalog,
    root_game: &str,
    options: Option<&turts_sim::MatchOptions>,
) -> Result<Vec<BotConfig>, String> {
    if let Some(slot) = cli.computer_slot {
        if !config.bots.is_empty() || !cli.bots.is_empty() {
            return Err("--computer-slot cannot be combined with explicit bot profiles".into());
        }
        let exported = catalog
            .bots
            .iter()
            .filter(|(id, _)| id.package.0 == root_game)
            .collect::<Vec<_>>();
        // API 0.2.27 (G1): a profile with `for_option` plays only a slot that holds that choice; a
        // profile with none fits every choice. With no option in the package, the rule is the old one.
        let fitting = exported
            .iter()
            .filter(|(_, bot)| match (&bot.for_option, options) {
                (Some(test), Some(options)) => {
                    options.choice_key(slot, &test.option) == Some(test.is.as_str())
                }
                (Some(_), None) => false,
                (None, _) => true,
            })
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        if fitting.len() != 1 {
            return Err(if exported.len() == fitting.len() || exported.is_empty() {
                "--computer-slot needs exactly one exported public bot profile; use --bot SLOT,PROFILE,SEED".into()
            } else if fitting.is_empty() {
                format!(
                    "--computer-slot {slot}: no exported bot profile fits the lobby choices of slot {slot} (see `for_option` in bots/*.ron)"
                )
            } else {
                format!(
                    "--computer-slot {slot}: {} bot profiles fit the lobby choices of slot {slot}; use --bot SLOT,PROFILE,SEED",
                    fitting.len()
                )
            });
        }
        let Some(profile) = fitting.first() else {
            return Err("--computer-slot has no exported public bot profile".into());
        };
        // A profile with a `variation` plays a different match for each seed, so the seed of the
        // computer comes from the match seed of server.ron, or from the operating system. A profile
        // with no variation ignores the seed.
        let seed = match config.match_seed {
            Some(seed) => seed,
            None => getrandom::u64().map_err(|e| format!("cannot obtain a computer seed: {e}"))?,
        };
        return Ok(vec![BotConfig {
            slot,
            profile: profile.to_string(),
            seed,
        }]);
    }
    let mut selected = config.bots.clone();
    selected.extend(cli.bots.iter().cloned());
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatibility_alias_selects_only_the_root_export_not_imported_profiles() {
        use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/stockyard");
        let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
        let mut catalog = archive.content().unwrap();
        let mut imported = catalog.bots.values().next().unwrap().clone();
        imported.id = "custom".into();
        catalog.bots.insert(
            turts_mod_api::ContentId::parse("library:custom").unwrap(),
            imported,
        );
        let cfg=HostConfig::from_ron(r#"(game_package:"game.tar",http_listen:"127.0.0.1:1",ws_listen:"127.0.0.1:2",public_url:"http://127.0.0.1:1",tick_hz:20)"#).unwrap();
        let cli =
            crate::config::parse_cli(&["server.ron", "--computer-slot", "1"].map(str::to_owned))
                .unwrap();
        let selected = configuration(&cfg, &cli, &catalog, "stockyard", None).unwrap();
        assert_eq!(selected[0].profile, "stockyard:opponent");
        assert!(configuration(&cfg, &cli, &catalog, "other_game", None).is_err());
    }

    fn showcase() -> (turts_mod_runtime::archive::PackageArchive, ContentCatalog) {
        use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_factions");
        let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
        let catalog = archive.content().unwrap();
        (archive, catalog)
    }

    fn pick(
        archive: &turts_mod_runtime::archive::PackageArchive,
        requests: &[(u8, &str, &str)],
    ) -> turts_sim::MatchOptions {
        let requests: Vec<_> = requests
            .iter()
            .map(|(slot, option, choice)| crate::config::SlotOptionRequest {
                slot: *slot,
                option: (*option).into(),
                choice: (*choice).into(),
            })
            .collect();
        let slots = crate::boot::resolve_slot_options(archive, &requests)
            .unwrap()
            .unwrap();
        turts_sim::MatchOptions::new(&archive.match_defs().unwrap()[0].1, slots)
    }

    /// Red when `--computer-slot` ignores `for_option`: the package has two profiles, so it would be refused
    /// ("exactly one"), or the computer of slot 1 would play the wrong faction.
    #[test]
    fn the_computer_takes_the_profile_that_fits_the_choice_of_its_slot() {
        let (archive, catalog) = showcase();
        let cfg = HostConfig::from_ron(r#"(game_package:"game.tar",http_listen:"127.0.0.1:1",ws_listen:"127.0.0.1:2",public_url:"http://127.0.0.1:1",tick_hz:20)"#).unwrap();
        let cli =
            crate::config::parse_cli(&["server.ron", "--computer-slot", "1"].map(str::to_owned))
                .unwrap();
        let rushers = pick(&archive, &[(1, "faction", "rushers")]);
        let selected =
            configuration(&cfg, &cli, &catalog, "showcase_factions", Some(&rushers)).unwrap();
        assert_eq!(selected[0].profile, "showcase_factions:opponent_rushers");
        let builders = pick(&archive, &[(1, "faction", "builders")]);
        let selected =
            configuration(&cfg, &cli, &catalog, "showcase_factions", Some(&builders)).unwrap();
        assert_eq!(selected[0].profile, "showcase_factions:opponent_builders");
        // With no choice table the profiles with a `for_option` do not fit: the old rule refuses.
        assert!(configuration(&cfg, &cli, &catalog, "showcase_factions", None).is_err());
    }

    /// Red when a bad request reaches the world: an unknown choice, an unknown slot, or a pick for a
    /// package with no option must stop the server with a message that lists what is allowed.
    #[test]
    fn a_bad_slot_option_is_refused_with_the_allowed_names() {
        let (archive, _) = showcase();
        let request = |slot: u8, option: &str, choice: &str| {
            vec![crate::config::SlotOptionRequest {
                slot,
                option: option.into(),
                choice: choice.into(),
            }]
        };
        let error = crate::boot::resolve_slot_options(&archive, &request(0, "faction", "pirates"))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("pirates") && error.contains("builders, rushers"),
            "{error}"
        );
        assert!(
            crate::boot::resolve_slot_options(&archive, &request(5, "faction", "rushers")).is_err()
        );
        assert!(
            crate::boot::resolve_slot_options(&archive, &request(0, "side", "rushers")).is_err()
        );
        let args = [
            "server.ron",
            "--slot-option",
            "0,faction,rushers",
            "--slot-option",
            "1,faction,builders",
        ]
        .map(str::to_owned);
        let cli = crate::config::parse_cli(&args).unwrap();
        assert_eq!(cli.slot_options.len(), 2);
        assert!(
            crate::config::parse_cli(
                &["server.ron", "--slot-option", "0,faction"].map(str::to_owned)
            )
            .is_err()
        );
        // A package with no option refuses a pick.
        use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
        let skirmish = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish");
        let plain = PackageArchive::parse(&pack_dir(&skirmish).unwrap()).unwrap();
        assert!(crate::boot::resolve_slot_options(&plain, &request(0, "faction", "x")).is_err());
        assert!(
            crate::boot::resolve_slot_options(&plain, &[])
                .unwrap()
                .is_none()
        );
    }
}
