//! The benchmark map in this project's data: made from its description,
//! and loaded for a match as the game would.
//!
//! The load needs AA in the folder `AA_INSTALL` names; without it, that test
//! passes having checked nothing.

use std::path::{Path, PathBuf};

use tgdata::GameData;
use tgmap::described::Description;
use tgmap::{Map, Recruits};

/// The map's archive path, as the game finds it among this project's data.
const MAP: &str = "Maps/Bench/bench.rmp";

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn made() -> Vec<u8> {
    let path = data().join("aa/Maps/Bench/bench.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let map = Description::parse(&text).unwrap().make().unwrap();
    map.to_bytes().unwrap()
}

#[test]
fn the_bench_map_is_made_from_its_description() {
    let saved = std::fs::read(data().join("aa").join(MAP)).unwrap();
    assert!(
        made() == saved,
        "{MAP} isn't what its description makes: run makemap on it again"
    );
}

#[test]
fn the_bench_map_loads_for_a_match() {
    let Some(install) = std::env::var_os("AA_INSTALL").map(PathBuf::from) else {
        eprintln!("skipped: set AA_INSTALL");
        return;
    };
    let mut game = GameData::open(&install).unwrap();
    for depot in ["aa", "common"] {
        game.add_depot(&data().join(depot)).unwrap();
    }
    assert_eq!(game.find_map("bench").as_deref(), Some(MAP));
    let recruits = Recruits::new(&game);
    let map = Map::load(&game, &recruits, MAP).unwrap();
    assert_eq!(map.warnings, Vec::<String>::new());
    assert_eq!(map.players.len(), 2);
    let triggers = map.triggers.as_ref().expect("its triggers");
    assert_eq!(
        triggers.triggers.len(),
        2,
        "one to start the battle, one to end it"
    );
}
