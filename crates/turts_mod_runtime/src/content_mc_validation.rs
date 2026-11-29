//! Header-only API 0.2.3 mod validation. This module validates data and never loads Bevy.

use std::collections::{BTreeMap, BTreeSet};

use turts_mod_api::{
    AssetsDef, Behaviour, ButtonAction, ButtonIcon, ContentId, InterfaceDef, MatchDef, ModError,
    OrderDef, OrderRulesDef, PackageId, Primitive, ProductionDef, ResourceDef, Source,
    TechnologyDef, UnitDef, Value,
};

use crate::{
    archive::PackageArchive,
    asset_headers::{font_header, ogg_duration_seconds, png_header},
    content::error,
};

const MAX_DECODED_IMAGE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 2048;
const MAX_CURSOR_DIMENSION: u32 = 128;
const MAX_FONT_BYTES: usize = 8 * 1024 * 1024;
const MAX_SOUND_BYTES: usize = 32 * 1024 * 1024;
const MAX_SOUND_SECONDS: f64 = 30.0;
const MAX_TOTAL_SOUND_SECONDS: f64 = 300.0;
// Music (API 0.2.19). A track is a long Ogg Vorbis file. At 128 kbit/s a minute is 0.96 MB, so
// 12 MiB for one file holds ten minutes (the longest track) at up to 160 kbit/s. The whole music
// of a package is at most 30 minutes and 40 MiB, because every client downloads the whole
// package before it can play (D35). The limits of effect sounds above do not change.
const MAX_MUSIC_BYTES: usize = 12 * 1024 * 1024;
const MAX_MUSIC_SECONDS: f64 = 600.0;
const MAX_TOTAL_MUSIC_BYTES: usize = 40 * 1024 * 1024;
const MAX_TOTAL_MUSIC_SECONDS: f64 = 1800.0;

#[derive(Debug, Default)]
pub(crate) struct ParsedMcContent {
    pub(crate) orders: Vec<(String, OrderDef)>,
    pub(crate) order_rules: Vec<(String, OrderRulesDef)>,
    pub(crate) interfaces: Vec<(String, InterfaceDef)>,
    pub(crate) input_maps: Vec<(String, turts_mod_api::InputMapDef)>,
    pub(crate) assets: Vec<(String, AssetsDef)>,
    // The parsed gameplay files of the package (API 0.2.4: the rows of the version table that read
    // a variant or a combination, `variants.rs`). `PackageArchive::content` sets them.
    pub(crate) units: Vec<(String, UnitDef)>,
    pub(crate) resources: Vec<(String, ResourceDef)>,
    pub(crate) production: Vec<(String, ProductionDef)>,
    pub(crate) technologies: Vec<(String, TechnologyDef)>,
    pub(crate) matches: Vec<(String, MatchDef)>,
    // Presence of a field is not read here: this is the parsed value, and an explicit empty
    // field looks like an absent one. The version table reads the source file (`raw_presence`).
    /// A unit has a weapon and movement. API 0.2.2 and older refuse it ("weapons must be
    /// static"). `PackageArchive::content` sets it from the resolved catalog.
    pub(crate) mobile_weapon_present: bool,
    /// The bot features of API 0.2.29 that need the parsed value (`archive.rs` sets them).
    pub(crate) bot_features: crate::bots::BotFeatures,
}

struct ImageInfo {
    width: u32,
    height: u32,
}

struct WidgetValidation<'a> {
    package: &'a PackageId,
    file: &'a str,
    images: &'a BTreeSet<&'a str>,
    image_info: &'a BTreeMap<String, ImageInfo>,
    fonts: &'a BTreeSet<&'a str>,
    orders: &'a BTreeMap<ContentId, (&'a str, &'a OrderDef)>,
    actions: &'a BTreeSet<&'a str>,
    balance_ids: &'a BTreeSet<ContentId>,
    dependencies: &'a BTreeSet<&'a str>,
    /// The package is of the edition 0.2.4: a hint offers the engine actions of 0.2.4 only then.
    edition_0_2_4: bool,
}

/// Parse and validate all API 0.2.3 content exported by one archive.
pub(crate) fn validate_mc(archive: &PackageArchive) -> Result<ParsedMcContent, ModError> {
    let orders = archive.orders()?;
    let order_rules = archive.order_rules()?;
    let interfaces = archive.interfaces()?;
    let input_maps = archive.input_maps()?;
    let assets = archive.assets()?;
    let parsed = ParsedMcContent {
        mobile_weapon_present: false,
        orders,
        order_rules,
        interfaces,
        input_maps,
        assets,
        ..ParsedMcContent::default()
    };
    // The variant name is lost by ron::Value. Check this new source's floor
    // from parsed documents before checking its order binding or other assets.
    let terrain_source_rows = crate::version_table::VERSION_TABLE
        .iter()
        .copied()
        .filter(|row| row.name == "Source::TerrainTools")
        .collect::<Vec<_>>();
    crate::version_table::check_version_table(
        &archive.manifest,
        Some(&parsed),
        &crate::raw_presence::RawDocuments::default(),
        &terrain_source_rows,
    )?;
    let package = PackageId(archive.manifest.id.clone());
    let dependency_ids: BTreeSet<&str> = archive
        .manifest
        .dependencies
        .0
        .keys()
        .map(String::as_str)
        .collect();
    let mut images = BTreeMap::<String, ImageInfo>::new();
    let mut cursors = BTreeMap::<String, String>::new();
    let mut fonts = BTreeSet::new();
    let mut sounds = BTreeSet::new();
    let mut music_ids = BTreeSet::new();
    let mut total_music_seconds = 0.0f64;
    let mut total_music_bytes = 0usize;
    let mut decoded_image_bytes = 0u64;
    let mut total_sound_seconds = 0.0f64;
    let mut total_font_bytes = 0usize;
    let mut total_sound_bytes = 0usize;

    // Collect every image before resolving cursors so cross-file forward references work.
    for (file, assets) in &parsed.assets {
        for (index, image) in assets.images.iter().enumerate() {
            if images.contains_key(&image.id) {
                return Err(error(
                    &package,
                    file,
                    &format!("images[{index}].id"),
                    format!("duplicate image id `{}`", image.id),
                ));
            }
            let bytes = asset_file(
                archive,
                &package,
                file,
                &format!("images[{index}].path"),
                &image.path,
            )?;
            let header = png_header(bytes).ok_or_else(|| {
                error(
                    &package,
                    file,
                    &format!("images[{index}].path"),
                    "file is not a PNG with an IHDR header",
                )
            })?;
            check_dimensions(
                &package,
                file,
                &format!("images[{index}].path"),
                header.width,
                header.height,
                header.bit_depth,
            )?;
            let decoded = decoded_bytes(header.width, header.height).ok_or_else(|| {
                error(
                    &package,
                    file,
                    &format!("images[{index}].path"),
                    "decoded image size overflows",
                )
            })?;
            decoded_image_bytes = decoded_image_bytes.checked_add(decoded).ok_or_else(|| {
                error(
                    &package,
                    file,
                    "images",
                    "decoded image byte total overflows",
                )
            })?;
            images.insert(
                image.id.clone(),
                ImageInfo {
                    width: header.width,
                    height: header.height,
                },
            );
        }
    }

    for (file, assets) in &parsed.assets {
        for (index, font) in assets.fonts.iter().enumerate() {
            if !fonts.insert(font.id.as_str()) {
                return Err(error(
                    &package,
                    file,
                    &format!("fonts[{index}].id"),
                    format!("duplicate font id `{}`", font.id),
                ));
            }
            let bytes = asset_file(
                archive,
                &package,
                file,
                &format!("fonts[{index}].path"),
                &font.path,
            )?;
            if bytes.len() > MAX_FONT_BYTES {
                return Err(error(
                    &package,
                    file,
                    &format!("fonts[{index}].path"),
                    format!(
                        "font file is {} bytes; maximum is {MAX_FONT_BYTES} bytes",
                        bytes.len()
                    ),
                ));
            }
            total_font_bytes = total_font_bytes.saturating_add(bytes.len());
            if !font_header(bytes) {
                return Err(error(
                    &package,
                    file,
                    &format!("fonts[{index}].path"),
                    "font header must be TTF or OTF",
                ));
            }
        }
        for (index, sound) in assets.sounds.iter().enumerate() {
            if music_ids.contains(sound.id.as_str()) || !sounds.insert(sound.id.as_str()) {
                return Err(error(
                    &package,
                    file,
                    &format!("sounds[{index}].id"),
                    format!("duplicate sound id `{}`", sound.id),
                ));
            }
            let bytes = asset_file(
                archive,
                &package,
                file,
                &format!("sounds[{index}].path"),
                &sound.path,
            )?;
            if bytes.len() > MAX_SOUND_BYTES {
                return Err(error(
                    &package,
                    file,
                    &format!("sounds[{index}].path"),
                    format!(
                        "sound file is {} bytes; maximum is {MAX_SOUND_BYTES} bytes",
                        bytes.len()
                    ),
                ));
            }
            total_sound_bytes = total_sound_bytes.saturating_add(bytes.len());
            let duration = ogg_duration_seconds(bytes).ok_or_else(|| error(&package, file, &format!("sounds[{index}].path"), "sound file must contain a valid OGG Vorbis identification header and final granule"))?;
            if duration > MAX_SOUND_SECONDS {
                return Err(error(
                    &package,
                    file,
                    &format!("sounds[{index}].path"),
                    format!(
                        "sound is {} seconds; maximum is 30 seconds",
                        whole_or_fraction(duration)
                    ),
                ));
            }
            total_sound_seconds += duration;
        }
        for (index, track) in assets.music.iter().enumerate() {
            // A music id and a sound id share one name space (the client keeps one catalog).
            if sounds.contains(track.id.as_str()) || !music_ids.insert(track.id.as_str()) {
                return Err(error(
                    &package,
                    file,
                    &format!("music[{index}].id"),
                    format!("duplicate sound id `{}`", track.id),
                ));
            }
            let bytes = asset_file(
                archive,
                &package,
                file,
                &format!("music[{index}].path"),
                &track.path,
            )?;
            if bytes.len() > MAX_MUSIC_BYTES {
                return Err(error(
                    &package,
                    file,
                    &format!("music[{index}].path"),
                    format!(
                        "music file is {} bytes; maximum is {MAX_MUSIC_BYTES} bytes",
                        bytes.len()
                    ),
                ));
            }
            total_music_bytes = total_music_bytes.saturating_add(bytes.len());
            let duration = ogg_duration_seconds(bytes).ok_or_else(|| error(&package, file, &format!("music[{index}].path"), "music file must contain a valid OGG Vorbis identification header and final granule"))?;
            if duration > MAX_MUSIC_SECONDS {
                return Err(error(
                    &package,
                    file,
                    &format!("music[{index}].path"),
                    format!(
                        "music track is {} seconds; maximum is 600 seconds",
                        whole_or_fraction(duration)
                    ),
                ));
            }
            total_music_seconds += duration;
        }
        for (index, cursor) in assets.cursors.iter().enumerate() {
            if cursors
                .insert(cursor.id.clone(), cursor.image.clone())
                .is_some()
            {
                return Err(error(
                    &package,
                    file,
                    &format!("cursors[{index}].id"),
                    format!("duplicate cursor id `{}`", cursor.id),
                ));
            }
            let image = images.get(&cursor.image).ok_or_else(|| {
                error(
                    &package,
                    file,
                    &format!("cursors[{index}].image"),
                    format!("unknown image asset `{}`", cursor.image),
                )
            })?;
            if image.width > MAX_CURSOR_DIMENSION || image.height > MAX_CURSOR_DIMENSION {
                return Err(error(
                    &package,
                    file,
                    &format!("cursors[{index}].image"),
                    format!(
                        "cursor image is {} x {} px; maximum is 128 x 128 px",
                        image.width, image.height
                    ),
                ));
            }
            validate_cursor_hotspot(
                &package,
                file,
                &format!("cursors[{index}].hotspot"),
                image,
                cursor.hotspot,
            )?;
        }
    }
    if decoded_image_bytes > MAX_DECODED_IMAGE_BYTES {
        let file = parsed
            .assets
            .first()
            .map_or("manifest.ron", |(file, _)| file);
        return Err(error(
            &package,
            file,
            "images",
            format!(
                "decoded image bytes {decoded_image_bytes} exceed the {MAX_DECODED_IMAGE_BYTES} byte package limit"
            ),
        ));
    }
    if total_sound_seconds > MAX_TOTAL_SOUND_SECONDS {
        let file = parsed
            .assets
            .first()
            .map_or("manifest.ron", |(file, _)| file);
        return Err(error(
            &package,
            file,
            "sounds",
            format!(
                "total duration {} seconds exceeds the 300 second package limit",
                whole_or_fraction(total_sound_seconds)
            ),
        ));
    }
    if total_music_seconds > MAX_TOTAL_MUSIC_SECONDS {
        let file = parsed
            .assets
            .first()
            .map_or("manifest.ron", |(file, _)| file);
        return Err(error(
            &package,
            file,
            "music",
            format!(
                "total duration {} seconds exceeds the 1800 second package limit",
                whole_or_fraction(total_music_seconds)
            ),
        ));
    }
    if total_music_bytes > MAX_TOTAL_MUSIC_BYTES {
        let file = parsed
            .assets
            .first()
            .map_or("manifest.ron", |(file, _)| file);
        return Err(error(
            &package,
            file,
            "music",
            format!(
                "total music bytes {total_music_bytes} exceed the {MAX_TOTAL_MUSIC_BYTES} byte package limit"
            ),
        ));
    }
    if total_font_bytes > MAX_FONT_BYTES {
        let file = parsed
            .assets
            .first()
            .map_or("manifest.ron", |(file, _)| file);
        return Err(error(
            &package,
            file,
            "fonts",
            format!(
                "total font bytes {total_font_bytes} exceed the {MAX_FONT_BYTES} byte package limit"
            ),
        ));
    }
    if total_sound_bytes > MAX_SOUND_BYTES {
        let file = parsed
            .assets
            .first()
            .map_or("manifest.ron", |(file, _)| file);
        return Err(error(
            &package,
            file,
            "sounds",
            format!(
                "total sound bytes {total_sound_bytes} exceed the {MAX_SOUND_BYTES} byte package limit"
            ),
        ));
    }

    let mut actions = BTreeSet::new();
    for (file, input) in &parsed.input_maps {
        for (index, action) in input.actions.iter().enumerate() {
            if !actions.insert(action.name.as_str()) {
                return Err(error(
                    &package,
                    file,
                    &format!("actions[{index}].name"),
                    format!("duplicate action `{}`", action.name),
                ));
            }
            for (binding_index, binding) in action.default.iter().enumerate() {
                validate_binding(
                    &package,
                    file,
                    &format!("actions[{index}].default[{binding_index}]"),
                    binding,
                )?;
            }
        }
        for (index, engine_override) in input.engine_overrides.iter().enumerate() {
            if !is_engine_action(&engine_override.name) {
                return Err(error(
                    &package,
                    file,
                    &format!("engine_overrides[{index}].name"),
                    format!("unknown engine action `{}`", engine_override.name),
                ));
            }
            for (binding_index, binding) in engine_override.bindings.iter().enumerate() {
                validate_binding(
                    &package,
                    file,
                    &format!("engine_overrides[{index}].bindings[{binding_index}]"),
                    binding,
                )?;
            }
        }
    }

    let unit_ids: BTreeSet<ContentId> = archive
        .units()?
        .into_iter()
        .map(|(_, unit)| ContentId::new(&package, &unit.id))
        .collect();
    let mut other_content_ids = unit_ids.clone();
    for (_, resource) in archive.resources()? {
        other_content_ids.insert(ContentId::new(&package, &resource.id));
    }
    for (_, node) in archive.nodes()? {
        other_content_ids.insert(ContentId::new(&package, &node.id));
    }
    for (_, production) in archive.production()? {
        other_content_ids.insert(ContentId::new(&package, &production.id));
    }
    for (_, recipe) in archive.recipes()? {
        other_content_ids.insert(ContentId::new(&package, &recipe.id));
    }
    for (_, technology) in archive.technologies()? {
        other_content_ids.insert(ContentId::new(&package, &technology.id));
    }
    let balance_ids: BTreeSet<ContentId> = archive
        .resources()?
        .into_iter()
        .filter(|(_, resource)| resource.kind == turts_mod_api::ResourceKind::Balance)
        .map(|(_, resource)| ContentId::new(&package, &resource.id))
        .collect();

    let mut order_ids = BTreeMap::new();
    for (file, order) in &parsed.orders {
        validate_local_id(&package, file, "id", &order.id)?;
        let id = ContentId::new(&package, &order.id);
        if other_content_ids.contains(&id) {
            return Err(error(
                &package,
                file,
                "id",
                format!("order id `{id}` conflicts with another content kind"),
            ));
        }
        if let Some((first_file, _)) = order_ids.insert(id.clone(), (file.as_str(), order)) {
            return Err(error(
                &package,
                file,
                "id",
                format!("order `{id}` is also defined in `{first_file}`"),
            ));
        }
        if !images.contains_key(&order.icon) {
            return Err(error(
                &package,
                file,
                "icon",
                format!("unknown image asset `{}`", order.icon),
            ));
        }
        if let Some(cursor) = &order.cursor
            && !cursors.contains_key(cursor)
        {
            return Err(error(
                &package,
                file,
                "cursor",
                format!("unknown cursor asset `{cursor}`"),
            ));
        }
        if !actions.contains(order.hotkey.as_str()) {
            return Err(error(
                &package,
                file,
                "hotkey",
                format!("unknown input action `{}`", order.hotkey),
            ));
        }
        validate_order_target(&package, file, order)?;
    }

    let mut card_cells = BTreeMap::new();
    for (file, order) in &parsed.orders {
        if let Some(cell) = order.card {
            for unit in &order.units {
                let unit_id = checked_unit_reference(
                    &package,
                    file,
                    "units",
                    unit,
                    &unit_ids,
                    &dependency_ids,
                )?;
                let key = (unit_id, cell.row, cell.column);
                if let Some((other_order, _)) =
                    card_cells.insert(key.clone(), (order.id.as_str(), file.as_str()))
                {
                    return Err(error(
                        &package,
                        file,
                        "card",
                        format!(
                            "card cell ({}, {}) collides for unit `{}` with order `{}`",
                            cell.row,
                            cell.column,
                            key.0,
                            ContentId::new(&package, other_order)
                        ),
                    ));
                }
            }
        }
        for unit in &order.units {
            checked_unit_reference(&package, file, "units", unit, &unit_ids, &dependency_ids)?;
        }
    }
    for (file, rules) in &parsed.order_rules {
        if rules.queue_depth == 0 {
            return Err(error(
                &package,
                file,
                "queue_depth",
                format!("must be between 1 and 255, got {}", rules.queue_depth),
            ));
        }
        for (index, smart) in rules.smart.iter().enumerate() {
            let reference = checked_reference(
                &package,
                file,
                &format!("smart[{index}].order"),
                &smart.order,
                &dependency_ids,
            )?;
            if reference.package == package && !order_ids.contains_key(&reference) {
                return Err(error(
                    &package,
                    file,
                    &format!("smart[{index}].order"),
                    format!("unknown order `{reference}`"),
                ));
            }
            if let Some((_, order)) = order_ids.get(&reference) {
                validate_smart_rule(&package, file, index, smart, order)?;
            }
        }
    }

    let image_ids: BTreeSet<&str> = images.keys().map(String::as_str).collect();
    let font_ids: BTreeSet<&str> = fonts;
    let sound_ids: BTreeSet<&str> = sounds;
    let mut interface_ids = BTreeSet::new();
    for (file, interface) in &parsed.interfaces {
        validate_local_id(&package, file, "id", &interface.id)?;
        if !interface_ids.insert(interface.id.as_str()) {
            return Err(error(
                &package,
                file,
                "id",
                format!("duplicate interface id `{}`", interface.id),
            ));
        }
        validate_music(&package, file, interface, &music_ids, &sound_ids)?;
        for (context, cursor) in &interface.cursors {
            if !cursors.contains_key(cursor) {
                return Err(error(
                    &package,
                    file,
                    &format!("cursors.{context}"),
                    format!("unknown cursor asset `{cursor}`"),
                ));
            }
        }
        if let Some(font) = &interface.tooltip_style.font
            && !font_ids.contains(font.as_str())
        {
            return Err(error(
                &package,
                file,
                "tooltip_style.font",
                format!("unknown font asset `{font}`"),
            ));
        }
        if let Some(font) = &interface.world.tooltip.font
            && !font_ids.contains(font.as_str())
        {
            return Err(error(
                &package,
                file,
                "world.tooltip.font",
                format!("unknown font asset `{font}`"),
            ));
        }
        if interface.world.health_bar.width == 0 || interface.world.health_bar.height == 0 {
            return Err(error(
                &package,
                file,
                "world.health_bar",
                "width and height must be greater than zero",
            ));
        }
        let mut widget_ids = BTreeSet::new();
        let widget_validation = WidgetValidation {
            package: &package,
            file,
            images: &image_ids,
            image_info: &images,
            fonts: &font_ids,
            orders: &order_ids,
            actions: &actions,
            balance_ids: &balance_ids,
            dependencies: &dependency_ids,
            edition_0_2_4: crate::edition::is_edition_0_2_4(&archive.manifest.engine_api),
        };
        for (index, widget) in interface.root.iter().enumerate() {
            validate_widget(
                &widget_validation,
                &format!("root[{index}]"),
                widget,
                &mut widget_ids,
            )?;
        }
        let mut alert_ids = BTreeSet::new();
        for (index, alert) in interface.alerts.iter().enumerate() {
            validate_local_id(&package, file, &format!("alerts[{index}].id"), &alert.id)?;
            if !alert_ids.insert(alert.id.as_str()) {
                return Err(error(
                    &package,
                    file,
                    &format!("alerts[{index}].id"),
                    format!("duplicate alert id `{}`", alert.id),
                ));
            }
            if !alert.cooldown.is_finite() || alert.cooldown < 1.0 {
                return Err(error(
                    &package,
                    file,
                    &format!("alerts[{index}].cooldown"),
                    "must be finite and at least 1 second",
                ));
            }
            if !alert.coalesce_radius.is_finite() || alert.coalesce_radius < 0.0 {
                return Err(error(
                    &package,
                    file,
                    &format!("alerts[{index}].coalesce_radius"),
                    "must be finite and at least 0",
                ));
            }
            if let Some(seconds) = alert.trigger.waiting_seconds()
                && (!seconds.is_finite() || seconds <= 0.0)
            {
                return Err(error(
                    &package,
                    file,
                    &format!("alerts[{index}].trigger"),
                    "waiting duration must be finite and greater than 0 seconds",
                ));
            }
            if let Some(sound) = &alert.sound
                && !sound_ids.contains(sound.as_str())
            {
                return Err(error(
                    &package,
                    file,
                    &format!("alerts[{index}].sound"),
                    format!("unknown sound asset `{sound}`"),
                ));
            }
        }
        let mut guide_ids = BTreeSet::new();
        for (page_index, page) in interface.guide.iter().enumerate() {
            validate_local_id(&package, file, &format!("guide[{page_index}].id"), &page.id)?;
            if !guide_ids.insert(page.id.as_str()) {
                return Err(error(
                    &package,
                    file,
                    &format!("guide[{page_index}].id"),
                    format!("duplicate guide page id `{}`", page.id),
                ));
            }
            let mut page_widget_ids = BTreeSet::new();
            for (widget_index, widget) in page.widgets.iter().enumerate() {
                validate_widget(
                    &widget_validation,
                    &format!("guide[{page_index}].widgets[{widget_index}]"),
                    widget,
                    &mut page_widget_ids,
                )?;
            }
        }
        for (id, presentation) in &interface.units {
            checked_unit_reference(&package, file, "units", id, &unit_ids, &dependency_ids)?;
            for (kind, asset) in [
                ("icon", &presentation.icon),
                ("portrait", &presentation.portrait),
            ] {
                if let Some(asset) = asset
                    && !image_ids.contains(asset.as_str())
                {
                    return Err(error(
                        &package,
                        file,
                        &format!("units.{id}.{kind}"),
                        format!("unknown image asset `{asset}`"),
                    ));
                }
            }
            for (kind, assets) in &presentation.responses {
                for asset in assets {
                    if !sound_ids.contains(asset.as_str()) {
                        return Err(error(
                            &package,
                            file,
                            &format!("units.{id}.responses.{kind}"),
                            format!("unknown sound asset `{asset}`"),
                        ));
                    }
                }
            }
        }
        for (index, unit) in interface.selection_priority.iter().enumerate() {
            checked_unit_reference(
                &package,
                file,
                &format!("selection_priority[{index}]"),
                unit,
                &unit_ids,
                &dependency_ids,
            )?;
        }
    }
    Ok(parsed)
}

/// API 0.2.19: the playlist, the fade, the stingers and the interface sounds of one interface file.
/// A playlist or stinger id is an id of `assets.music`; a button sound is an id of `assets.sounds`.
fn validate_music(
    package: &PackageId,
    file: &str,
    interface: &InterfaceDef,
    music_ids: &BTreeSet<&str>,
    sound_ids: &BTreeSet<&str>,
) -> Result<(), ModError> {
    if let Some(music) = &interface.music {
        if music.playlist.len() > turts_mod_api::MAX_PLAYLIST_TRACKS {
            return Err(error(
                package,
                file,
                "music.playlist",
                format!(
                    "{} tracks; the most is {}",
                    music.playlist.len(),
                    turts_mod_api::MAX_PLAYLIST_TRACKS
                ),
            ));
        }
        if !music.fade_secs.is_finite()
            || !(0.0..=turts_mod_api::MAX_MUSIC_FADE_SECS).contains(&music.fade_secs)
        {
            return Err(error(
                package,
                file,
                "music.fade_secs",
                format!(
                    "must be finite and between 0 and {}, found {}",
                    turts_mod_api::MAX_MUSIC_FADE_SECS,
                    music.fade_secs
                ),
            ));
        }
        let ids = music
            .playlist
            .iter()
            .enumerate()
            .map(|(index, id)| (format!("music.playlist[{index}]"), id))
            .chain(
                [
                    ("music.victory", &music.victory),
                    ("music.defeat", &music.defeat),
                ]
                .into_iter()
                .filter_map(|(path, id)| id.as_ref().map(|id| (path.to_string(), id))),
            );
        for (path, id) in ids {
            if !music_ids.contains(id.as_str()) {
                return Err(error(
                    package,
                    file,
                    &path,
                    format!("unknown music asset `{id}`"),
                ));
            }
        }
    }
    if let Some(sound) = interface
        .ui_sounds
        .as_ref()
        .and_then(|sounds| sounds.button_click.as_ref())
        && !sound_ids.contains(sound.as_str())
    {
        return Err(error(
            package,
            file,
            "ui_sounds.button_click",
            format!("unknown sound asset `{sound}`"),
        ));
    }
    Ok(())
}

/// Enforce aggregate decoded-image, font, and sound limits for the complete locked set.
pub fn check_locked_set_caps(archives: &[&PackageArchive]) -> Result<(), ModError> {
    let mut decoded_total = 0u64;
    let mut font_total = 0usize;
    let mut sound_bytes_total = 0usize;
    let mut sound_seconds_total = 0.0f64;
    let mut music_bytes_total = 0usize;
    let mut music_seconds_total = 0.0f64;
    let mut first = None;
    for archive in archives {
        let package = PackageId(archive.manifest.id.clone());
        let parsed = validate_mc(archive)?;
        for (file, assets) in parsed.assets {
            for (index, image) in assets.images.iter().enumerate() {
                let bytes = asset_file(
                    archive,
                    &package,
                    &file,
                    &format!("images[{index}].path"),
                    &image.path,
                )?;
                let header = png_header(bytes).ok_or_else(|| {
                    error(
                        &package,
                        &file,
                        &format!("images[{index}].path"),
                        "file is not a PNG with an IHDR header",
                    )
                })?;
                check_dimensions(
                    &package,
                    &file,
                    &format!("images[{index}].path"),
                    header.width,
                    header.height,
                    header.bit_depth,
                )?;
                let decoded = decoded_bytes(header.width, header.height).ok_or_else(|| {
                    error(
                        &package,
                        &file,
                        &format!("images[{index}].path"),
                        "decoded image size overflows",
                    )
                })?;
                decoded_total = decoded_total.checked_add(decoded).ok_or_else(|| {
                    error(
                        &package,
                        &file,
                        "images",
                        "locked-set decoded image byte total overflows",
                    )
                })?;
                first.get_or_insert((package.clone(), file.clone()));
            }
            for (index, font) in assets.fonts.iter().enumerate() {
                let bytes = asset_file(
                    archive,
                    &package,
                    &file,
                    &format!("fonts[{index}].path"),
                    &font.path,
                )?;
                font_total = font_total.saturating_add(bytes.len());
                first.get_or_insert((package.clone(), file.clone()));
            }
            for (index, sound) in assets.sounds.iter().enumerate() {
                let bytes = asset_file(
                    archive,
                    &package,
                    &file,
                    &format!("sounds[{index}].path"),
                    &sound.path,
                )?;
                sound_bytes_total = sound_bytes_total.saturating_add(bytes.len());
                sound_seconds_total += ogg_duration_seconds(bytes).unwrap_or(0.0);
                first.get_or_insert((package.clone(), file.clone()));
            }
            for (index, track) in assets.music.iter().enumerate() {
                let bytes = asset_file(
                    archive,
                    &package,
                    &file,
                    &format!("music[{index}].path"),
                    &track.path,
                )?;
                music_bytes_total = music_bytes_total.saturating_add(bytes.len());
                music_seconds_total += ogg_duration_seconds(bytes).unwrap_or(0.0);
                first.get_or_insert((package.clone(), file.clone()));
            }
        }
    }
    let (package, file) =
        first.unwrap_or_else(|| (PackageId(String::new()), "manifest.ron".into()));
    if decoded_total > MAX_DECODED_IMAGE_BYTES {
        return Err(error(
            &package,
            &file,
            "images",
            format!(
                "decoded image bytes {decoded_total} exceed the {MAX_DECODED_IMAGE_BYTES} byte locked-set limit"
            ),
        ));
    }
    if font_total > MAX_FONT_BYTES {
        return Err(error(
            &package,
            &file,
            "fonts",
            format!(
                "total font bytes {font_total} exceed the {MAX_FONT_BYTES} byte locked-set limit"
            ),
        ));
    }
    if sound_bytes_total > MAX_SOUND_BYTES {
        return Err(error(
            &package,
            &file,
            "sounds",
            format!(
                "total sound bytes {sound_bytes_total} exceed the {MAX_SOUND_BYTES} byte locked-set limit"
            ),
        ));
    }
    if sound_seconds_total > MAX_TOTAL_SOUND_SECONDS {
        return Err(error(
            &package,
            &file,
            "sounds",
            format!(
                "total duration {} seconds exceeds the 300 second locked-set limit",
                whole_or_fraction(sound_seconds_total)
            ),
        ));
    }
    if music_bytes_total > MAX_TOTAL_MUSIC_BYTES {
        return Err(error(
            &package,
            &file,
            "music",
            format!(
                "total music bytes {music_bytes_total} exceed the {MAX_TOTAL_MUSIC_BYTES} byte locked-set limit"
            ),
        ));
    }
    if music_seconds_total > MAX_TOTAL_MUSIC_SECONDS {
        return Err(error(
            &package,
            &file,
            "music",
            format!(
                "total duration {} seconds exceeds the 1800 second locked-set limit",
                whole_or_fraction(music_seconds_total)
            ),
        ));
    }
    Ok(())
}

/// Human-readable advisory warnings; warnings never make package validation fail.
pub fn layout_warnings(archive: &PackageArchive) -> Result<Vec<String>, ModError> {
    let package = PackageId(archive.manifest.id.clone());
    let mut warnings = Vec::new();
    for (file, interface) in archive.interfaces()? {
        for (index, widget) in interface.root.iter().enumerate() {
            collect_layout_warnings(
                &package,
                &file,
                &format!("root[{index}]"),
                widget,
                &mut warnings,
            );
        }
        for (page_index, page) in interface.guide.iter().enumerate() {
            for (widget_index, widget) in page.widgets.iter().enumerate() {
                collect_layout_warnings(
                    &package,
                    &file,
                    &format!("guide[{page_index}].widgets[{widget_index}]"),
                    widget,
                    &mut warnings,
                );
            }
        }
    }
    Ok(warnings)
}

fn collect_layout_warnings(
    package: &PackageId,
    file: &str,
    path: &str,
    widget: &turts_mod_api::Widget,
    warnings: &mut Vec<String>,
) {
    match &widget.widget {
        Primitive::Text { size, .. } if *size < 11 => warnings.push(
            error(
                package,
                file,
                &format!("{path}.widget.size"),
                format!("text is {size} px; recommended minimum is 11 px"),
            )
            .to_string(),
        ),
        Primitive::Button { .. } => {
            if let (Some(width), Some(height)) = (px(widget.size.w), px(widget.size.h))
                && (width < 24.0 || height < 24.0)
            {
                warnings.push(
                    error(
                        package,
                        file,
                        &format!("{path}.size"),
                        format!(
                            "button is {} x {} px; recommended minimum is 24 x 24 px",
                            whole_or_fraction(width.into()),
                            whole_or_fraction(height.into())
                        ),
                    )
                    .to_string(),
                );
            }
        }
        Primitive::Box { children, .. } => {
            for (index, child) in children.iter().enumerate() {
                collect_layout_warnings(
                    package,
                    file,
                    &format!("{path}.children[{index}]"),
                    child,
                    warnings,
                );
            }
        }
        Primitive::List { item, .. } | Primitive::Grid { item, .. } => {
            collect_layout_warnings(package, file, &format!("{path}.item"), item, warnings)
        }
        _ => {}
    }
}

fn validate_widget(
    context: &WidgetValidation<'_>,
    path: &str,
    widget: &turts_mod_api::Widget,
    ids: &mut BTreeSet<String>,
) -> Result<(), ModError> {
    let package = context.package;
    let file = context.file;
    let images = context.images;
    let fonts = context.fonts;
    let orders = context.orders;
    let actions = context.actions;
    let balance_ids = context.balance_ids;
    let dependencies = context.dependencies;
    if !ids.insert(widget.id.clone()) {
        return Err(error(
            package,
            file,
            &format!("{path}.id"),
            format!("duplicate widget id `{}`", widget.id),
        ));
    }
    if let Some(value) = widget.tooltip.as_ref() {
        validate_value(
            package,
            file,
            &format!("{path}.tooltip"),
            value,
            balance_ids,
            dependencies,
        )?;
    }
    match &widget.widget {
        Primitive::Box { fill, children, .. } => {
            if let Some(fill) = fill {
                validate_fill(package, file, &format!("{path}.widget.fill"), fill, images)?;
            }
            for (index, child) in children.iter().enumerate() {
                validate_widget(
                    context,
                    &format!("{path}.widget.children[{index}]"),
                    child,
                    ids,
                )?;
            }
        }
        Primitive::Image { image, .. } => validate_icon(
            package,
            file,
            &format!("{path}.widget.image"),
            image,
            images,
        )?,
        Primitive::Text { text, font, .. } => {
            if let Some(font) = font
                && !fonts.contains(font.as_str())
            {
                return Err(error(
                    package,
                    file,
                    &format!("{path}.widget.font"),
                    format!("unknown font asset `{font}`"),
                ));
            }
            validate_text_value(
                package,
                file,
                &format!("{path}.widget.text"),
                text,
                balance_ids,
                dependencies,
            )?;
        }
        Primitive::Bar {
            value,
            max,
            fill,
            background,
            ..
        } => {
            validate_value(
                package,
                file,
                &format!("{path}.widget.value"),
                value,
                balance_ids,
                dependencies,
            )?;
            validate_value(
                package,
                file,
                &format!("{path}.widget.max"),
                max,
                balance_ids,
                dependencies,
            )?;
            validate_fill(package, file, &format!("{path}.widget.fill"), fill, images)?;
            validate_fill(
                package,
                file,
                &format!("{path}.widget.background"),
                background,
                images,
            )?;
        }
        Primitive::Button {
            icon,
            label,
            action,
            ..
        } => {
            if let Some(icon) = icon {
                validate_icon(package, file, &format!("{path}.widget.icon"), icon, images)?;
            }
            if let Some(label) = label {
                validate_text_value(
                    package,
                    file,
                    &format!("{path}.widget.label"),
                    label,
                    balance_ids,
                    dependencies,
                )?;
            }
            match action {
                ButtonAction::Order(id) => {
                    let reference = checked_reference(
                        package,
                        file,
                        &format!("{path}.widget.action"),
                        id,
                        dependencies,
                    )?;
                    if reference.package == *package && !orders.contains_key(&reference) {
                        return Err(error(
                            package,
                            file,
                            &format!("{path}.widget.action"),
                            format!("unknown order `{reference}`"),
                        ));
                    }
                }
                ButtonAction::Input(name)
                    if !actions.contains(name.as_str()) && !is_engine_action(name) =>
                {
                    return Err(unknown_input_action(
                        package,
                        file,
                        &format!("{path}.widget.action"),
                        name,
                        actions.iter().map(|declared| declared.to_string()),
                        context.edition_0_2_4,
                    ));
                }
                _ => {}
            }
        }
        Primitive::List { source, item, .. } | Primitive::Grid { source, item, .. } => {
            validate_source(
                package,
                file,
                &format!("{path}.widget.source"),
                source,
                balance_ids,
                dependencies,
                orders,
            )?;
            validate_widget(context, &format!("{path}.item"), item, &mut BTreeSet::new())?;
        }
        Primitive::Tooltip { value } => validate_value(
            package,
            file,
            &format!("{path}.widget.value"),
            value,
            balance_ids,
            dependencies,
        )?,
        Primitive::Cursor { cursors } => {
            for (cursor_context, (image, hotspot)) in cursors {
                if !images.contains(image.as_str()) {
                    return Err(error(
                        package,
                        file,
                        &format!("{path}.widget.cursors.{cursor_context}"),
                        format!("unknown image asset `{image}`"),
                    ));
                }
                let image_info = context.image_info.get(image).expect("validated image id");
                validate_cursor_dimensions(
                    package,
                    file,
                    &format!("{path}.widget.cursors.{cursor_context}"),
                    image_info,
                )?;
                validate_cursor_hotspot(
                    package,
                    file,
                    &format!("{path}.widget.cursors.{cursor_context}"),
                    image_info,
                    *hotspot,
                )?;
            }
        }
        Primitive::MinimapView { background, .. } => {
            if let Some(background) = background {
                validate_fill(
                    package,
                    file,
                    &format!("{path}.widget.background"),
                    background,
                    images,
                )?;
            }
        }
    }
    Ok(())
}

fn validate_text_value(
    package: &PackageId,
    file: &str,
    field: &str,
    value: &turts_mod_api::TextValue,
    balance_ids: &BTreeSet<ContentId>,
    dependencies: &BTreeSet<&str>,
) -> Result<(), ModError> {
    match value {
        turts_mod_api::TextValue::Bind(value) => {
            validate_value(package, file, field, value, balance_ids, dependencies)
        }
        turts_mod_api::TextValue::Format(_, values) => {
            for value in values {
                validate_value(package, file, field, value, balance_ids, dependencies)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_value(
    package: &PackageId,
    file: &str,
    field: &str,
    value: &Value,
    balance_ids: &BTreeSet<ContentId>,
    dependencies: &BTreeSet<&str>,
) -> Result<(), ModError> {
    match value {
        Value::Balance(id) => {
            let reference = checked_reference(package, file, field, id, dependencies)?;
            if reference.package == *package && !balance_ids.contains(&reference) {
                return Err(error(
                    package,
                    file,
                    field,
                    format!("unknown Balance resource `{reference}`"),
                ));
            }
        }
        Value::Format(_, values) => {
            for value in values {
                validate_value(package, file, field, value, balance_ids, dependencies)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_source(
    package: &PackageId,
    file: &str,
    field: &str,
    source: &Source,
    balance_ids: &BTreeSet<ContentId>,
    dependencies: &BTreeSet<&str>,
    orders: &BTreeMap<ContentId, (&str, &OrderDef)>,
) -> Result<(), ModError> {
    if let Source::Balance(id) = source {
        let reference = checked_reference(package, file, field, id, dependencies)?;
        if reference.package == *package && !balance_ids.contains(&reference) {
            return Err(error(
                package,
                file,
                field,
                format!("unknown Balance resource `{reference}`"),
            ));
        }
    }
    if let Source::TerrainTools { order } = source {
        let field = format!("{field}.order");
        let reference = checked_reference(package, file, &field, order, dependencies)?;
        if reference.package == *package {
            let definition = orders
                .get(&reference)
                .map(|(_, order)| *order)
                .ok_or_else(|| {
                    error(
                        package,
                        file,
                        &field,
                        format!("unknown terrain work order `{reference}`"),
                    )
                })?;
            crate::terrain::validate_tool_source_order(package, file, &field, definition)?;
        }
    }
    Ok(())
}

fn validate_fill(
    package: &PackageId,
    file: &str,
    field: &str,
    fill: &turts_mod_api::Fill,
    images: &BTreeSet<&str>,
) -> Result<(), ModError> {
    if let turts_mod_api::Fill::Image { id, .. } = fill
        && !images.contains(id.as_str())
    {
        return Err(error(
            package,
            file,
            field,
            format!("unknown image asset `{id}`"),
        ));
    }
    Ok(())
}

fn validate_icon(
    package: &PackageId,
    file: &str,
    field: &str,
    icon: &ButtonIcon,
    images: &BTreeSet<&str>,
) -> Result<(), ModError> {
    match icon {
        ButtonIcon::Asset(id) if !images.contains(id.as_str()) => {
            return Err(error(
                package,
                file,
                field,
                format!("unknown image asset `{id}`"),
            ));
        }
        ButtonIcon::Item(turts_mod_api::IconField::Icon) => {}
        ButtonIcon::Bind(Value::SelectionPrimary(
            turts_mod_api::PrimaryField::Icon | turts_mod_api::PrimaryField::Portrait,
        )) => {}
        ButtonIcon::Bind(Value::Item(turts_mod_api::ItemField::Icon)) => {}
        ButtonIcon::Bind(_) => {
            return Err(error(
                package,
                file,
                field,
                "image binding must select an icon or portrait",
            ));
        }
        ButtonIcon::Asset(_) => {}
    }
    Ok(())
}

fn validate_cursor_dimensions(
    package: &PackageId,
    file: &str,
    field: &str,
    image: &ImageInfo,
) -> Result<(), ModError> {
    if image.width > MAX_CURSOR_DIMENSION || image.height > MAX_CURSOR_DIMENSION {
        return Err(error(
            package,
            file,
            field,
            format!(
                "cursor image is {} x {} px; maximum is 128 x 128 px",
                image.width, image.height
            ),
        ));
    }
    Ok(())
}

fn validate_cursor_hotspot(
    package: &PackageId,
    file: &str,
    field: &str,
    image: &ImageInfo,
    hotspot: (u16, u16),
) -> Result<(), ModError> {
    if u32::from(hotspot.0) >= image.width || u32::from(hotspot.1) >= image.height {
        return Err(error(
            package,
            file,
            field,
            format!(
                "hotspot ({}, {}) must be inside the {} x {} px image",
                hotspot.0, hotspot.1, image.width, image.height
            ),
        ));
    }
    Ok(())
}

fn validate_order_target(
    package: &PackageId,
    file: &str,
    order: &OrderDef,
) -> Result<(), ModError> {
    use Behaviour as B;
    use turts_mod_api::TargetKind as T;
    let allowed = match order.behaviour {
        B::Move => matches!(order.target, T::Point | T::Unit | T::PointOrUnit),
        B::Stop | B::Hold | B::Remove | B::SetEnabled(_) => order.target == T::None,
        B::Attack => matches!(order.target, T::Point | T::Unit | T::PointOrUnit),
        B::Gather => order.target == T::Node,
        B::Produce => order.target == T::Content,
        B::CancelProduction => order.target == T::Job,
        // API 0.2.4: the target of each new behaviour (design 6.10 rows O1 to O4 and O9). The
        // rest of their checks (listed units, capabilities) is the validation of L0-API2.
        B::Construct => order.target == T::ContentAtPoint,
        B::CancelConstruction | B::Surrender => order.target == T::None,
        B::SetRally => matches!(order.target, T::Point | T::Unit | T::PointOrUnit | T::Node),
        B::Repair | B::UnloadCargo => order.target == T::Unit,
        B::TerrainWork => order.target == T::TerrainDesignation,
        B::UtilityRoute => order.target == T::UtilityRoute,
    };
    if !allowed {
        let expected = match order.behaviour {
            B::CancelProduction => "Job",
            B::Produce => "Content",
            B::Gather => "Node",
            B::Stop | B::Hold | B::Remove | B::SetEnabled(_) => "None",
            B::Move | B::Attack => "Point, Unit or PointOrUnit",
            B::Construct => "ContentAtPoint",
            B::CancelConstruction | B::Surrender => "None",
            B::SetRally => "Point, Unit, PointOrUnit or Node",
            B::Repair | B::UnloadCargo => "Unit",
            B::TerrainWork => "TerrainDesignation",
            B::UtilityRoute => "UtilityRoute",
        };
        return Err(error(
            package,
            file,
            "target",
            format!(
                "{:?} requires {expected}, got {:?}",
                order.behaviour, order.target
            ),
        ));
    }
    if order.behaviour == B::Attack
        && order.engage == Some(turts_mod_api::EngagePolicy::StopAndFire)
        && !matches!(order.target, T::Point | T::PointOrUnit)
    {
        return Err(error(
            package,
            file,
            "engage",
            "StopAndFire is only valid for a point target",
        ));
    }
    if !matches!(order.behaviour, B::Move | B::Hold) && order.fire.is_some() {
        return Err(error(
            package,
            file,
            "fire",
            "fire policy is only valid for Move or Hold",
        ));
    }
    if order.behaviour != B::Attack && order.engage.is_some() {
        return Err(error(
            package,
            file,
            "engage",
            "engage policy is only valid for Attack",
        ));
    }
    Ok(())
}

fn validate_smart_rule(
    package: &PackageId,
    file: &str,
    index: usize,
    smart: &turts_mod_api::SmartOrder,
    order: &OrderDef,
) -> Result<(), ModError> {
    use Behaviour as B;
    use turts_mod_api::{Capability as C, SmartTarget as S, TargetKind as T};
    // API 0.2.4 (design 6.10 row O6): the combinations that the new variants add. The old
    // combinations below are unchanged. The texts and the rest of the checks are L0-API2.
    let new_combination = match (smart.target, smart.needs) {
        (S::OwnDamaged, C::Repairer) => order.behaviour == B::Repair && order.target == T::Unit,
        (S::Ground, C::Producer) => order.behaviour == B::SetRally,
        // A rally on a resource node (design 6.5): the order takes a node target.
        (S::Node, C::Producer) => order.behaviour == B::SetRally && order.target == T::Node,
        (S::Ground, C::Constructor) => {
            order.behaviour == B::Construct && order.target == T::ContentAtPoint
        }
        _ => false,
    };
    let valid = new_combination
        || match smart.target {
            S::Ground | S::OwnUnit | S::ForeignUnit | S::Node => {
                smart.needs == turts_mod_api::Capability::Movement
                    && order.behaviour == B::Move
                    && matches!(order.target, T::Point | T::Unit | T::PointOrUnit)
            }
            S::ForeignUnitWeaponTarget => {
                smart.needs == turts_mod_api::Capability::Weapon
                    && order.behaviour == B::Attack
                    && matches!(order.target, T::Unit | T::PointOrUnit)
            }
            S::ResourceNodeAccepted => {
                smart.needs == turts_mod_api::Capability::Gatherer
                    && order.behaviour == B::Gather
                    && order.target == T::Node
            }
            S::Content => {
                matches!(
                    smart.needs,
                    turts_mod_api::Capability::Producer | turts_mod_api::Capability::Research
                ) && order.behaviour == B::Produce
                    && order.target == T::Content
            }
            S::OwnDamaged => false,
        };
    if !valid {
        return Err(error(
            package,
            file,
            &format!("smart[{index}]"),
            format!(
                "target {:?} with capability {:?} is incompatible with order `{}` ({:?}, {:?})",
                smart.target, smart.needs, order.id, order.behaviour, order.target
            ),
        ));
    }
    Ok(())
}

fn validate_binding(
    package: &PackageId,
    file: &str,
    field: &str,
    binding: &turts_mod_api::Binding,
) -> Result<(), ModError> {
    let turts_mod_api::Binding::Key { code, mods } = binding else {
        return Ok(());
    };
    if !turts_mod_api::KNOWN_KEY_CODES.contains(&code.as_str()) {
        return Err(error(
            package,
            file,
            &format!("{field}.code"),
            format!("unknown physical key code `{code}`"),
        ));
    }
    for (index, modifier) in mods.iter().enumerate() {
        if mods[..index].contains(modifier) {
            return Err(error(
                package,
                file,
                &format!("{field}.mods"),
                format!("modifier {modifier:?} is repeated"),
            ));
        }
    }
    let reserved =
        turts_mod_api::RESERVED_BROWSER_KEYS
            .iter()
            .any(|(reserved_code, reserved_mods)| {
                *reserved_code == code
                    && reserved_mods.len() == mods.len()
                    && reserved_mods.iter().all(|modifier| mods.contains(modifier))
            });
    if reserved {
        let chord = [
            turts_mod_api::Mod::Ctrl,
            turts_mod_api::Mod::Shift,
            turts_mod_api::Mod::Alt,
        ]
        .iter()
        .filter(|modifier| mods.contains(modifier))
        .map(|modifier| format!("{modifier:?}"))
        .chain(std::iter::once(code.clone()))
        .collect::<Vec<_>>()
        .join("+");
        return Err(error(
            package,
            file,
            field,
            format!("{chord} is reserved by the browser"),
        ));
    }
    Ok(())
}

fn checked_reference(
    package: &PackageId,
    file: &str,
    field: &str,
    value: &str,
    dependencies: &BTreeSet<&str>,
) -> Result<ContentId, ModError> {
    let reference =
        ContentId::parse(value).map_err(|message| error(package, file, field, message))?;
    if reference.package != *package && !dependencies.contains(reference.package.0.as_str()) {
        return Err(error(
            package,
            file,
            field,
            format!("unknown dependency namespace `{}`", reference.package.0),
        ));
    }
    Ok(reference)
}

fn checked_unit_reference(
    package: &PackageId,
    file: &str,
    field: &str,
    value: &str,
    unit_ids: &BTreeSet<ContentId>,
    dependencies: &BTreeSet<&str>,
) -> Result<ContentId, ModError> {
    let reference = checked_reference(package, file, field, value, dependencies)?;
    if reference.package == *package && !unit_ids.contains(&reference) {
        return Err(error(
            package,
            file,
            field,
            format!("unknown unit `{reference}`"),
        ));
    }
    Ok(reference)
}

/// The engine actions with a fixed name. The group and camera actions have their own rule below.
/// The engine actions that API 0.2.4 added. A package of an older edition is refused when it
/// writes one (the version table), so its hint must not offer one.
const ENGINE_ACTIONS_SINCE_0_2_4: [&str; 2] = ["leave_match", "toggle_sound"];
/// The engine actions that API 0.2.18 (M6) added: the utility view and the route depth.
pub(crate) const UTILITY_ENGINE_ACTIONS: [&str; 3] =
    ["utility_view", "utility_deeper", "utility_shallower"];

const ENGINE_ACTION_NAMES: &[&str] = &[
    "select",
    "box_select",
    "command",
    "add_modifier",
    "queue_modifier",
    "type_modifier",
    "zoom_in",
    "zoom_out",
    "centre_selection",
    "jump_to_alert",
    "cancel",
    "menu",
    "toggle_guide",
    // API 0.2.4, row H23: sends `LeaveMatch`; enabled only when the match is over.
    "leave_match",
    // API 0.2.4, row H25: switches the sound on or off (a client preference).
    "toggle_sound",
    // API 0.2.18 (M6): the utility view and the route depth.
    "utility_view",
    "utility_deeper",
    "utility_shallower",
    // API 0.2.28 (G7): turns an arm or a belt piece before it is placed.
    "rotate",
];

fn is_engine_action(name: &str) -> bool {
    ENGINE_ACTION_NAMES.contains(&name)
        || name
            .strip_prefix("group_recall_")
            .or_else(|| name.strip_prefix("group_assign_"))
            .or_else(|| name.strip_prefix("group_add_"))
            .is_some_and(|suffix| {
                matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
        || matches!(
            name,
            "camera_pan_up" | "camera_pan_down" | "camera_pan_left" | "camera_pan_right"
        )
}

/// The error of an unknown input action of a button: the hint for the nearest name and the allowed
/// list (design 6.10, "Conventions for every row"), the declared actions and the engine actions.
fn unknown_input_action(
    package: &PackageId,
    file: &str,
    field: &str,
    name: &str,
    declared: impl IntoIterator<Item = String>,
    edition_0_2_4: bool,
) -> ModError {
    let mut allowed: Vec<String> = declared
        .into_iter()
        .chain(
            ENGINE_ACTION_NAMES
                .iter()
                .filter(|engine| edition_0_2_4 || !ENGINE_ACTIONS_SINCE_0_2_4.contains(engine))
                .map(|engine| (*engine).to_string()),
        )
        .collect();
    allowed.sort();
    allowed.dedup();
    let hint = crate::parse::nearest_name(name, allowed.iter().map(String::as_str))
        .map(|near| format!("; did you mean `{near}`?"))
        .unwrap_or_default();
    error(
        package,
        file,
        field,
        format!("unknown input action `{name}`{hint}"),
    )
    .with_allowed(allowed)
}

fn validate_local_id(
    package: &PackageId,
    file: &str,
    field: &str,
    id: &str,
) -> Result<(), ModError> {
    if id.is_empty() || id.contains(':') {
        return Err(error(
            package,
            file,
            field,
            "must be a nonempty local id without `:`",
        ));
    }
    Ok(())
}

fn asset_file<'a>(
    archive: &'a PackageArchive,
    package: &PackageId,
    file: &str,
    field: &str,
    path: &str,
) -> Result<&'a [u8], ModError> {
    archive.file(path).ok_or_else(|| {
        error(
            package,
            file,
            field,
            format!("asset file `{path}` is missing"),
        )
    })
}

fn check_dimensions(
    package: &PackageId,
    file: &str,
    field: &str,
    width: u32,
    height: u32,
    bit_depth: u8,
) -> Result<(), ModError> {
    if bit_depth > 8 {
        // wgpu has no 16 bit format on WebGPU: the browser client panics on such a file.
        return Err(error(
            package,
            file,
            field,
            format!(
                "PNG has {bit_depth} bits for each channel; save it with 8 bits (the browser cannot show a 16 bit image)"
            ),
        ));
    }
    if width > MAX_IMAGE_DIMENSION {
        return Err(error(
            package,
            file,
            field,
            format!("PNG width {width} exceeds the 2048 pixel limit"),
        ));
    }
    if height > MAX_IMAGE_DIMENSION {
        return Err(error(
            package,
            file,
            field,
            format!("PNG height {height} exceeds the 2048 pixel limit"),
        ));
    }
    Ok(())
}

fn decoded_bytes(width: u32, height: u32) -> Option<u64> {
    u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(4)
}

fn whole_or_fraction(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn px(dimension: turts_mod_api::Dimension) -> Option<f32> {
    if let turts_mod_api::Dimension::Px(value) = dimension {
        Some(value)
    } else {
        None
    }
}
