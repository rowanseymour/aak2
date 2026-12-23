//! The maps in this project's data, played: everything a description says is
//! raised, as what there's no room for is left out without a word, and
//! regiments that stand stay where they are.
//!
//! Needs AA in the folder `AA_INSTALL` names; without it, it passes having
//! checked nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tgdata::GameData;
use tghost::Setup;
use tgmap::described::Description;

/// Seconds of game time regiments are given to leave where they stand.
const PLAYED: f32 = 10.0;

#[test]
fn everything_described_is_raised_and_what_stands_stays() {
    let Some(install) = std::env::var_os("AA_INSTALL").map(PathBuf::from) else {
        eprintln!("skipped: set AA_INSTALL");
        return;
    };
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut game = GameData::open(&install).unwrap();
    for depot in ["aa", "common"] {
        game.add_depot(&data.join(depot)).unwrap();
    }
    for map in ["Maps/Bench/bench.rmp", "Maps/Gallery/gallery.rmp"] {
        let path = data.join("aa").join(map).with_extension("toml");
        let described = Description::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut expected = BTreeMap::new();
        let mut standing = 0;
        for side in &described.sides {
            for building in &side.buildings {
                *expected.entry(building.template.clone()).or_insert(0) += building.at.len();
            }
            for row in &side.rows {
                *expected.entry(row.template.clone()).or_insert(0) += row.count;
                standing += if row.stands { row.count } else { 0 };
            }
        }

        let setup = Setup {
            map: map.into(),
            ..Setup::default()
        };
        let mut world = tghost::start(&game, &setup, |_| {}, || {}).unwrap().world;
        // Triggers fire within the first second.
        while world.time < 1.0 {
            world.tick();
        }
        let mut raised = BTreeMap::new();
        let templates = (world.buildings.iter().map(|b| &b.template))
            .chain(world.organizations.iter().map(|o| &o.template));
        for template in templates {
            *raised.entry(template.to_string()).or_insert(0) += 1;
        }
        assert_eq!(raised, expected, "{map}");

        let places = |world: &tgsim::World| -> Vec<Vec<[f32; 2]>> {
            (world.organizations.iter())
                .map(|o| o.units.iter().map(|&u| world.units[u].position).collect())
                .collect()
        };
        let before = places(&world);
        while world.time < 1.0 + PLAYED {
            world.tick();
        }
        let after = places(&world);
        let still = before.iter().zip(&after).filter(|(b, a)| b == a).count();
        assert_eq!(still, standing, "{map}: regiments that never moved");
    }
}
