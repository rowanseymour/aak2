//! AA's own saves, loaded and saved again before anything is played, keep
//! what they held: whatever the match drops or makes up on the way through
//! shows up as a field that differs.
//!
//! Runs on the saves in the folder `AA_SAVES` names, with the game in
//! `AA_INSTALL`; without both it passes having checked nothing. The saves
//! it was written against are tg-analysis's `resources/aa/saves`.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use tgck::diff::Diff;
use tgck::map::{MapFile, Thing};
use tgdata::GameData;
use tghost::Setup;
use tghost::save::Saving;

/// Why fields known to differ do.
enum Why {
    /// The issue that's to keep them.
    Issue(u32),
    /// They hold the same for the game, for this reason.
    Same(&'static str),
}

/// Differences known, each a part of the paths [`Diff`] groups them by,
/// with why they differ. The first that a path holds is the one it's put
/// down to, so those naming templates go first.
const KNOWN: &[(&str, Why)] = &[
    ("placement.remembered", Why::Issue(974)),
    ("placement.seen_by", Why::Issue(974)),
    (
        "updatable",
        Why::Same(
            "ids and queue slots are handed out again, each still unique (load-updatable-ids)",
        ),
    ),
    (
        "file.ids.generations",
        Why::Same("slots past the list count as generation 0 (load-thing-ids)"),
    ),
    (
        "file.terrain.tiles[].seen_by",
        Why::Same("bits past the last major side belong to no side (seen-masks)"),
    ),
    (
        "abilities[].last_used",
        Why::Same("never used, written as another time long past"),
    ),
    (
        "instance_numbers",
        Why::Same("each template's numbering, listed in another order"),
    ),
    (".speed", Why::Issue(972)),
    (".morale", Why::Issue(972)),
    (".leader", Why::Issue(972)),
    (".desired_formation", Why::Issue(972)),
    // A mind's record, three deep in the components.
    ("[][][].", Why::Issue(971)),
];

/// A save's time, in the 100 ns since 1601 it's kept in, at 1970.
const FILETIME_AT_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

fn folder(var: &str) -> Option<PathBuf> {
    let value = std::env::var(var).ok()?;
    let value = match value.strip_prefix("~/") {
        Some(rest) => Path::new(&std::env::var("HOME").ok()?).join(rest),
        None => PathBuf::from(value),
    };
    value.is_dir().then_some(value)
}

fn game(install: &Path) -> GameData {
    let mut game = GameData::open(install).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    for depot in ["aa", "common"] {
        game.add_depot(&data.join(depot)).unwrap();
    }
    game
}

/// The save at `path`, loaded on the side it was played from and saved
/// again at once, as the game menu would, under the same name and time.
fn round_trip(game: &GameData, path: &Path, original: &MapFile) -> Result<MapFile, String> {
    let header = &original.header;
    let brief = tgmap::Brief::load_saved(game, path)?;
    let person = brief.local;
    let setup = Setup {
        map: path.display().to_string(),
        saved: Some(path.to_path_buf()),
        computers: (brief.sides())
            .filter(|p| Some(p.id) != person)
            .map(|p| (p.id, None))
            .collect(),
        ..Setup::default()
    };
    let started = tghost::start(game, &setup, |_| {}, || {})?;
    let name = header.players.iter().find(|p| p.local == Some(true));
    let campaign = (!header.campaign.is_empty()).then(|| {
        (
            header.campaign.clone(),
            header.campaign_mission.unwrap_or(-1),
        )
    });
    let saving = Saving {
        game,
        setup: &setup,
        map: &started.map,
        raising: &started.raising,
        world: &started.world,
        computers: &started.computers,
        person: person.zip(name.map(|p| p.name.as_str())),
        campaign,
        at: std::time::UNIX_EPOCH
            + std::time::Duration::from_nanos(
                header.saved.saturating_sub(FILETIME_AT_UNIX_EPOCH) * 100,
            ),
        title: header.name_text.as_deref().unwrap_or(&header.name),
    };
    let bytes = saving.to_bytes()?;
    let mut map = tgck::Map::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    map.load().map_err(|e| e.to_string())
}

/// Gives each of `again`'s things the height `original` has it at, but for
/// planes. Loading sets heights afresh from the ground
/// ([objects#load-height]), so what's saved makes no difference; AA saves
/// a moving unit at the height of where it was a tick before.
///
/// [objects#load-height]: ../../../docs/spec/objects.toml
fn pass_over_heights(original: &MapFile, again: &mut MapFile) {
    fn put(thing: &mut Thing, heights: &HashMap<u32, f32>) {
        let flies = thing.actor().is_some_and(|a| a.aircraft().is_some());
        if let Some(&z) = heights.get(&thing.head.id).filter(|_| !flies) {
            thing.head.position[2] = z;
        }
    }
    let things = (original.things.iter()).flat_map(|t| std::iter::once(t).chain(t.members()));
    let heights = things.map(|t| (t.head.id, t.head.position[2])).collect();
    for thing in &mut again.things {
        put(thing, &heights);
        for member in thing.members_mut().into_iter().flatten() {
            put(member, &heights);
        }
    }
}

#[test]
fn aa_saves_keep_what_they_hold_through_loading_and_saving() {
    let (Some(install), Some(saves)) = (folder("AA_INSTALL"), folder("AA_SAVES")) else {
        eprintln!("skipped: set AA_INSTALL and AA_SAVES");
        return;
    };
    let game = game(&install);
    let mut files: Vec<_> = (std::fs::read_dir(&saves).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("rsg") || e.eq_ignore_ascii_case("rcg"))
        })
        .collect();
    files.sort();
    let mut failed = Vec::new();
    let mut used = BTreeSet::new();
    for path in files {
        let original = MapFile::open(&path).unwrap();
        let mut again = match round_trip(&game, &path, &original) {
            Ok(again) => again,
            Err(e) => {
                failed.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        pass_over_heights(&original, &mut again);
        let mut diff = Diff::of(&original, &again);
        diff.changed.retain(|general, _| {
            let known = KNOWN.iter().position(|(part, _)| general.contains(part));
            used.extend(known);
            known.is_none()
        });
        if !diff.is_empty() {
            let name = path.file_name().unwrap().to_string_lossy();
            failed.push(format!("{name}:\n{}", diff.report()));
        }
    }
    // Saves other than those it was written against may not show them all.
    for (i, (part, why)) in KNOWN.iter().enumerate() {
        if !used.contains(&i) {
            let why = match why {
                Why::Issue(n) => format!("#{n}"),
                Why::Same(reason) => reason.to_string(),
            };
            eprintln!("known difference not seen: {part} ({why})");
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
