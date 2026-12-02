//! `turts-pack <dir>`: check a package directory and pack it into a reproducible archive.
//!
//! Writes `<dir name>.tar` next to `<dir>` and prints `<file> <hash>`. Exits 2 on an error and
//! then writes no archive. `turts-pack --help` prints the usage.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use turts_mod_api::ModError;
use turts_mod_runtime::{
    archive::PackageArchive, content_mc_validation::layout_warnings, hash::sha256_hex,
};
use turts_pack::pack_checked;

const USAGE: &str = "\
usage: turts-pack <dir>
       turts-pack --help

Pack the package directory <dir> into the archive <dir>.tar, next to <dir>.
Print the archive path and its sha256 hash on one line. The archive is reproducible:
the same files give the same bytes.

Before it writes the archive, turts-pack checks the package the way a server and a
client check it:
  - The manifest and the exported files parse. An unknown field is an error.
  - The manifest requests only known capabilities, with no duplicates.
  - Libraries export no maps. Games export exactly one map. Only libraries can be dependencies.
  - The units and the map follow the server rules: speed and radius in range, owner
    slot is a real slot, positions inside the map, exactly one map. An error message
    gives the limit that the value broke.
  - Every unit has exactly one visual. Every visual names a unit, a node, or (engine API
    0.2.39) an item of the package: a resource of `kind: Item`, which has at most one visual.
    The `belt` block of a visual (engine API 0.2.40) is only for a unit with `conveyor`:
    `carry_height` is from 0 to 50, `surface.width` is above 0 and at most the pitch of the belt
    (two times the footprint radius), and `surface.colour` and `surface.mark` are `#RRGGBB`.
  - The version rule: the manifest `engine_api` must exclude every engine API that lacks a
    feature the package writes; a field written empty (`orders: []`) counts; leave it out
    for an older API.
  - The unbuilt rule: a feature of the newest engine API that no engine build supports yet is
    refused with `<package>/<file>: <field path>: `<feature>` is not built in this engine
    build; leave it out until an engine build supports it`.
  - The edition rule: the edition of a package is the lowest engine API that its `engine_api`
    requirement admits. A package of the edition 0.2.4 gets the checks of 0.2.4 (an unknown key
    of `reasons`, `cursors` or `states`, a weapon `damage` of 0, and an unknown placeholder in
    a text are refused). An older edition keeps the behaviour of its API.

  - The sound switch rule (API 0.2.4, row H25): the engine action `toggle_sound` switches the
    sound, and the game is silent until the player turns it on. The engine draws its own switch on
    the play screen in each frame in which no `Button` with `Input(\"toggle_sound\")` is visible.
    A package that places a visible one owns the play-screen control: it may show it or hide it
    with `visible`, so a package may leave the play-screen switch out. A button that is hidden, or
    whose `visible` list can never hold, does not count, so the player never loses the switch.
    The settings menu always holds a switch. F10 is reserved for the settings menu: the engine
    reads a plain F10 for `menu` before any binding of the package or the player. turts-pack
    refuses a package of the edition 0.2.4 that binds F10 to another action, that takes F10 away
    from `menu` in `engine_overrides`, or that has an action named `menu`. A package of an
    older edition is not checked; the engine still reads F10 first at run time. Escape opens the
    menu through `cancel`, as before.

  - The HUD colour rule: every colour of a HUD widget and of `tooltip_style` is # and 3, 4, 6 or
    8 hex digits (#RGB, #RGBA, #RRGGBB, #RRGGBBAA). These are the forms that the client reads. The
    client shows any other text as white or black and says nothing. Write #RRGGBB, or #RRGGBBAA with alpha.
  - The Format rule: a `Format` text of the HUD counts its values from 0. A placeholder such as
    {1} with no value 1 is refused, and so is a value that no placeholder shows.
  - The script rule (API 0.2.19): the files of `exports.scripts` (`.rn`, at most 16 files and 256 KiB)
    need the capability `scripts.server`, and the capability needs the files. turts-pack compiles them
    with the engine compiler and refuses a syntax error or a call to a function that does not exist
    (error with the file and the line), and a script with no `pub fn init(game)` or no
    `pub fn on_events(state, game, events)`. It runs nothing. The server runs the scripts from the next
    engine step.
  - The bot rule: the `factory` of each controller of a bot profile must be a controller that the
    host has. The error lists the known names. The host would refuse the profile only when it starts.

On the first problem, turts-pack prints the package, the file, and the field to stderr,
writes no archive, and exits with 2. On success it exits with 0.

A warning does not stop the pack: turts-pack prints it on stderr, writes the archive, and exits with
0. The warnings:
  - `<package>: <file> is not listed in exports and is not part of the game`: a `.ron` file in the
    package folder that no `exports` list names. The game ignores it. `manifest.ron` and files that
    are not `.ron` files (README, images, sounds, fonts, models) get no warning.
  - A unit can receive an order that no HUD widget shows: there is no `Button` with
    `Order(\"id\")`, no `List` or `Grid` with the `CommandCard` source, and no `TerrainTools` or
    `UtilityRoutes` list that names the order. The rule gives no warning for an order that a smart
    or rally rule names (a mouse click gives it), and none for the `Produce`, `Construct`,
    `CancelProduction`, `CancelConstruction`, `UtilityRoute` and `Surrender` orders (other lists serve them).
  - A unit has production recipes, buildings or technologies and no `List` or `Grid` with the
    `BuildMenu` source shows them.
  The two HUD warnings read the first interface file of a game with no dependencies. A widget that
  is placed counts as shown, even when its `visible` list never holds.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        [option] if option.starts_with('-') => {
            eprintln!("turts-pack: unknown option `{option}`\n\n{USAGE}");
            ExitCode::from(2)
        }
        [dir] => match run(Path::new(dir)) {
            Ok((line, warnings)) => {
                for warning in warnings {
                    eprintln!("{warning}");
                }
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(2)
            }
        },
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run(dir: &Path) -> Result<(String, Vec<String>), ModError> {
    let bytes = pack_checked(dir)?;
    let archive = PackageArchive::parse(&bytes)?;
    let mut warnings = layout_warnings(&archive)?;
    warnings.extend(turts_mod_runtime::models::validate_models(&archive)?);
    warnings.extend(turts_mod_runtime::authoring::authoring_warnings(&archive)?);
    let file = archive_path(dir)?;
    fs::write(&file, &bytes).map_err(|error| {
        ModError::new(
            "",
            "pack",
            format!("cannot write `{}`: {error}", file.display()),
        )
    })?;
    Ok((
        format!("{} {}", file.display(), sha256_hex(&bytes)),
        warnings,
    ))
}

/// `<dir name>.tar` next to `dir`.
fn archive_path(dir: &Path) -> Result<PathBuf, ModError> {
    let error = |message: String| ModError::new("", "pack", message);
    // A path such as `.` has no name of its own; use the real path.
    let dir = if dir.file_name().is_some() {
        dir.to_path_buf()
    } else {
        dir.canonicalize()
            .map_err(|e| error(format!("cannot read `{}`: {e}", dir.display())))?
    };
    let name = dir
        .file_name()
        .ok_or_else(|| error(format!("cannot name an archive for `{}`", dir.display())))?;
    let mut file_name = name.to_os_string();
    file_name.push(".tar");
    Ok(dir.with_file_name(file_name))
}
