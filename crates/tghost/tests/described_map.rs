//! A map made from a description, played: everything described is raised, as
//! what there's no room for is left out without a word, and regiments that
//! stand stay where they are.
//!
//! Needs AA in the folder `AA_INSTALL` names; without it, it passes having
//! checked nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tgdata::GameData;
use tghost::Setup;
use tgmap::described::Description;

/// An HQ with tanks standing by it, and infantry sent at each other away
/// from them.
const DESCRIBED: &str = r#"
title = "Described"
description = "An HQ, tanks standing by it, and a fight."
tiles = 64
biome = "temperate_grassland"
ground = "temperate_grass01"
height = 4.0
ends_after = 60.0

[view]
at = [64.0, 64.0]
zoom = 1.0

[sun]
direction = [0.45, 0.35, -0.82]
diffuse = [0.95, 0.92, 0.85]
ambient = [0.45, 0.45, 0.5]
specular = [0.3, 0.3, 0.3]

[[sides]]
name = "kingdom_1"
nation = "nation_usa"
color = "blue"
playable = true

[[sides.buildings]]
template = "usa_corps"
at = [[30.0, 30.0]]

[[sides.rows]]
template = "regiment_usa_tank_medium"
from = [20.0, 50.0]
step = [12.0, 0.0]
count = 2
stands = true

[[sides.rows]]
template = "regiment_usa_infantry"
from = [100.0, 80.0]
step = [0.0, 0.0]
count = 1

[[sides]]
name = "kingdom_2"
nation = "nation_ger"
color = "red"

[[sides.rows]]
template = "regiment_ger_infantry"
from = [80.0, 100.0]
step = [0.0, 0.0]
count = 1
"#;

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
    let map = "Maps/described.rmp";
    let described = Description::parse(DESCRIBED).unwrap();
    let depot = std::env::temp_dir().join(format!("described-{}", std::process::id()));
    std::fs::create_dir_all(depot.join("Maps")).unwrap();
    described.make().unwrap().save(depot.join(map)).unwrap();
    game.add_depot(&depot).unwrap();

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
    assert_eq!(raised, expected);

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
    assert_eq!(still, standing, "regiments that never moved");
    std::fs::remove_dir_all(&depot).unwrap();
}
