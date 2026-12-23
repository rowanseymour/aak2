//! The maps in this project's data: each made from its description, and
//! loaded for a match as the game would.
//!
//! The load needs AA in the folder `AA_INSTALL` names; without it, that test
//! passes having checked nothing.

use std::path::{Path, PathBuf};

use tgdata::GameData;
use tgmap::described::Description;
use tgmap::{Map, Recruits};

/// Each map's name, and its archive path, as the game finds it among this
/// project's data. Its description is beside it.
const MAPS: [(&str, &str); 2] = [
    ("bench", "Maps/Bench/bench.rmp"),
    ("gallery", "Maps/Gallery/gallery.rmp"),
];

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

#[test]
fn each_map_is_made_from_its_description() {
    for (_, map) in MAPS {
        let path = data().join("aa").join(map);
        let text = std::fs::read_to_string(path.with_extension("toml")).unwrap();
        let made = Description::parse(&text).unwrap().make().unwrap();
        assert!(
            made.to_bytes().unwrap() == std::fs::read(&path).unwrap(),
            "{map} isn't what its description makes: run makemap on it again"
        );
    }
}

#[test]
fn each_map_loads_for_a_match() {
    let Some(install) = std::env::var_os("AA_INSTALL").map(PathBuf::from) else {
        eprintln!("skipped: set AA_INSTALL");
        return;
    };
    let mut game = GameData::open(&install).unwrap();
    for depot in ["aa", "common"] {
        game.add_depot(&data().join(depot)).unwrap();
    }
    let recruits = Recruits::new(&game);
    for (name, path) in MAPS {
        assert_eq!(game.find_map(name).as_deref(), Some(path));
        let map = Map::load(&game, &recruits, path).unwrap();
        assert_eq!(map.warnings, Vec::<String>::new(), "{name}");
        assert_eq!(map.players.len(), 2, "{name}");
        let triggers = map.triggers.as_ref().expect("its triggers");
        assert_eq!(
            triggers.triggers.len(),
            2,
            "{name}: one to start the match, one to end it"
        );
    }
}
