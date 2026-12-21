//! The [overhead](super::overhead) picture drawn as a plan rather than
//! rendered: the ground flat in the minimap's terrain colours under the
//! fog, and what `look` lists in the minimap's colours for how its side
//! stands, so that a model reading it looks things up in its key instead of
//! telling them apart by eye. It shows nothing `look` doesn't.

use std::collections::BTreeMap;

use bevy::prelude::*;
use tgdata::Shape;
use tgsim::Relation;

use super::gridded::SIDE;
use super::look::Thing;
use crate::minimap::{Minimap, brightness, footprint};
use crate::{Loaded, Sim};

/// A colour of the picture and what it stands for.
#[derive(Debug, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(super) struct Keyed {
    /// As `#rrggbb`.
    pub(super) colour: String,
    pub(super) means: String,
}

/// What a schematic picture shows, besides where its grid falls.
#[derive(Debug, Default, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(super) struct Shown {
    /// Each colour in the picture: the ground's, by the terrain kind most
    /// of it is, the most ground first, then the marks of things by how
    /// their side stands.
    pub(super) key: Vec<Keyed>,
    /// How bright ground explored but out of sight is, of its colour.
    /// Ground never seen is black, as is what lies off the map.
    pub(super) fogged: f32,
    /// The ids of the things drawn, as `look` lists them.
    pub(super) drawn: Vec<u32>,
}

/// How a thing's drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    /// Its footprint, turned to its facing.
    Footprint(Shape, [f32; 2]),
    /// A disc at least a few pixels across, so a soldier still shows.
    Dot(f32),
    /// A hollow square, for a minimap marker with nothing on the ground.
    Marker,
}

/// One mark on the picture.
#[derive(Clone, Debug, PartialEq)]
struct Mark {
    id: u32,
    at: [f32; 2],
    form: Form,
    rgb: [u8; 3],
    means: String,
}

/// A dot's least radius, in pixels.
const DOT: f32 = 1.5;
/// How much of a building's colour is kept when it's shown as last seen,
/// the rest going to white.
const REMEMBERED: f32 = 0.5;

/// Draws the schematic of the square `across` metres wide from `origin`,
/// its bottom left, as the picture's map: RGBA pixels [`SIDE`] each way.
pub(super) fn draw(
    world: &World,
    origin: [f32; 2],
    across: f32,
) -> Result<(Vec<u8>, Shown), String> {
    let minimap = world
        .get_resource::<Minimap>()
        .ok_or("the match has no minimap to take colours from")?;
    let Loaded { map, .. } = world.resource::<Loaded>();
    let sim = &world.resource::<Sim>().0;
    let fog = world.get_resource::<crate::fog::Fog>();
    let revealed = minimap.revealed() || fog.is_some_and(|f| f.lifted);
    let size = map.ground.size();
    let terrain = &map.terrain;
    let tile = size / terrain.side as f32;
    let mut kinds = BTreeMap::new();
    let ground = |[x, y]: [f32; 2]| {
        if !(0.0..size).contains(&x) || !(0.0..size).contains(&y) {
            return None;
        }
        let kind = terrain.at((x / tile) as usize, (y / tile) as usize).terrain as usize;
        let light = match (revealed, fog) {
            (false, Some(fog)) => brightness(fog.at([x, y])),
            _ => 1.0,
        };
        Some((kind, light))
    };
    let mut pixels = vec![0; SIDE * SIDE * 4];
    let metres = across / SIDE as f32;
    for j in 0..SIDE {
        for i in 0..SIDE {
            let at = [
                origin[0] + (i as f32 + 0.5) * metres,
                origin[1] + across - (j as f32 + 0.5) * metres,
            ];
            let p = (j * SIDE + i) * 4;
            pixels[p + 3] = 255;
            let Some((kind, light)) = ground(at) else {
                continue;
            };
            if light > 0.0 {
                *kinds.entry(kind).or_insert(0usize) += 1;
            }
            let rgb = minimap.terrain(kind).map(|c| (c as f32 * light) as u8);
            pixels[p..p + 3].copy_from_slice(&rgb);
        }
    }
    let marks = marks(world, minimap, sim, fog);
    let drawn = paint(&mut pixels, &marks, origin, across, minimap.outline());
    // Many terrain kinds share a colour, so each colour is named by the
    // kind that covers most of the picture in it.
    let mut by_colour: BTreeMap<[u8; 3], (usize, usize)> = BTreeMap::new();
    for (&kind, &count) in &kinds {
        let most = by_colour.entry(minimap.terrain(kind)).or_insert((kind, 0));
        if count > most.1 {
            *most = (kind, count);
        }
    }
    let mut colours: Vec<_> = by_colour.into_iter().collect();
    colours.sort_by_key(|&(_, (_, count))| std::cmp::Reverse(count));
    let mut key: Vec<Keyed> = (colours.into_iter())
        .map(|(rgb, (kind, _))| Keyed {
            colour: hex(rgb),
            means: format!(
                "ground: {}",
                terrain.names.get(kind).map_or("unknown", String::as_str)
            ),
        })
        .collect();
    for mark in marks.iter().filter(|m| drawn.contains(&m.id)) {
        let keyed = Keyed {
            colour: hex(mark.rgb),
            means: mark.means.clone(),
        };
        if !key.contains(&keyed) {
            key.push(keyed);
        }
    }
    let fogged = match revealed || fog.is_none() {
        true => 1.0,
        false => brightness(tgsim::Seen::Explored),
    };
    Ok((pixels, Shown { key, fogged, drawn }))
}

/// The marks of what `look` lists: buildings by their footprints, paler as
/// last seen; each member of an organization in sight by its own; minimap
/// markers as squares. Buildings come first, so what moves is drawn over
/// them.
fn marks(
    world: &World,
    minimap: &Minimap,
    sim: &tgsim::World,
    fog: Option<&crate::fog::Fog>,
) -> Vec<Mark> {
    let player = world.resource::<crate::Local>().0;
    let (mut buildings, mut units) = (Vec::new(), Vec::new());
    for thing in super::look::things(world, false) {
        let stands = standing(&thing);
        let side = match stands {
            Some(r) => side_name(r).to_string(),
            None => format!("kingdom {}", thing.kingdom),
        };
        let colour = |building: bool| match stands {
            Some(r) => minimap.colour(building, r),
            None => crate::minimap::rgb(sim.sides.rgb(thing.kingdom)),
        };
        match thing.kind {
            "building" => {
                let Some(b) = sim.buildings.iter().position(|b| b.id == thing.id) else {
                    continue;
                };
                let building = &sim.buildings[b];
                let soft = minimap.soft(&building.template);
                let known = thing.section == "known";
                let rgb = match known {
                    true => pale(colour(true)),
                    false => colour(true),
                };
                let means = match known {
                    true => format!("{side} building, as last seen"),
                    false => format!("{side} building"),
                };
                buildings.push(Mark {
                    id: thing.id,
                    at: thing.at,
                    form: Form::Footprint(soft, building.facing),
                    rgb,
                    means,
                });
            }
            "organization" => {
                let Some(r) = sim.organizations.iter().position(|o| o.id == thing.id) else {
                    continue;
                };
                let mine = player == Some(thing.kingdom);
                for u in sim.survivors(r) {
                    if !mine && fog.is_some_and(|f| !f.shows_unit(u)) {
                        continue;
                    }
                    let unit = &sim.units[u];
                    let form = match minimap.soft(&unit.template) {
                        rect @ Shape::Rect { .. } => Form::Footprint(rect, unit.facing),
                        Shape::Circle { radius } => Form::Dot(radius),
                        Shape::Point => Form::Dot(0.0),
                    };
                    units.push(Mark {
                        id: thing.id,
                        at: unit.position,
                        form,
                        rgb: colour(false),
                        means: format!("{side} unit"),
                    });
                }
            }
            _ => buildings.push(Mark {
                id: thing.id,
                at: thing.at,
                form: Form::Marker,
                rgb: minimap.colour(true, Relation::Neutral),
                means: "marker".into(),
            }),
        }
    }
    [buildings, units].concat()
}

/// How a thing's side stands toward the player, as `look` says it; none
/// with nobody playing.
fn standing(thing: &Thing) -> Option<Relation> {
    match (thing.section, thing.relation) {
        ("mine", _) => Some(Relation::Itself),
        (_, Some("ally")) => Some(Relation::Ally),
        (_, Some("enemy")) => Some(Relation::Enemy),
        (_, Some("neutral")) => Some(Relation::Neutral),
        _ => None,
    }
}

fn side_name(relation: Relation) -> &'static str {
    match relation {
        Relation::Itself => "mine",
        Relation::Ally => "allied",
        Relation::Enemy => "enemy",
        Relation::Neutral => "neutral",
    }
}

fn pale(rgb: [u8; 3]) -> [u8; 3] {
    rgb.map(|c| (c as f32 * REMEMBERED + 255.0 * (1.0 - REMEMBERED)) as u8)
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Paints `marks` in order over the picture's map, each edged a pixel
/// wide in `edge`, answering with the ids of those with any of their own
/// colour left showing, in the order first drawn.
fn paint(
    pixels: &mut [u8],
    marks: &[Mark],
    origin: [f32; 2],
    across: f32,
    edge: [u8; 3],
) -> Vec<u32> {
    let scale = SIDE as f32 / across;
    // Which mark holds each pixel, from the bottom row up.
    let mut held: Vec<Option<usize>> = vec![None; SIDE * SIDE];
    let mut put = |pixels: &mut [u8], x: i32, y: i32, rgb: [u8; 3], mark: Option<usize>| {
        if !(0..SIDE as i32).contains(&x) || !(0..SIDE as i32).contains(&y) {
            return;
        }
        // The picture's rows run down from the north.
        let (x, row) = (x as usize, SIDE - 1 - y as usize);
        let p = (row * SIDE + x) * 4;
        pixels[p..p + 3].copy_from_slice(&rgb);
        held[row * SIDE + x] = mark;
    };
    for (m, mark) in marks.iter().enumerate() {
        let centre = (Vec2::from(mark.at) - Vec2::from(origin)) * scale;
        let rows = match mark.form {
            Form::Footprint(shape, facing) => {
                // One too small to make out is drawn as a dot, as a
                // soldier is.
                let rows = footprint(centre, Vec2::splat(scale), shape, facing);
                let wide =
                    (rows.iter()).any(|&(_, first, last)| last - first + 1 >= 2 * DOT as i32);
                match rows.len() as f32 >= 2.0 * DOT && wide {
                    true => rows,
                    false => disc(centre, DOT),
                }
            }
            Form::Dot(radius) => disc(centre, (radius * scale).max(DOT)),
            Form::Marker => {
                let (x, y) = (centre.x.floor() as i32, centre.y.floor() as i32);
                let mut rows = vec![(y - 3, x - 3, x + 3), (y + 3, x - 3, x + 3)];
                rows.extend((y - 2..=y + 2).flat_map(|y| [(y, x - 3, x - 3), (y, x + 3, x + 3)]));
                rows
            }
        };
        for &(y, first, last) in &rows {
            for dy in -1..=1 {
                for x in first - 1..=last + 1 {
                    put(pixels, x, y + dy, edge, None);
                }
            }
        }
        for &(y, first, last) in &rows {
            for x in first..=last {
                put(pixels, x, y, mark.rgb, Some(m));
            }
        }
    }
    let mut drawn = Vec::new();
    let mut showing: Vec<bool> = vec![false; marks.len()];
    for m in held.into_iter().flatten() {
        showing[m] = true;
    }
    for (mark, showing) in marks.iter().zip(showing) {
        if showing && !drawn.contains(&mark.id) {
            drawn.push(mark.id);
        }
    }
    drawn
}

/// The rows of pixels a disc fills, as [`footprint`] gives them.
fn disc(centre: Vec2, radius: f32) -> Vec<(i32, i32, i32)> {
    let (lo, hi) = (
        (centre.y - radius).floor() as i32,
        (centre.y + radius).ceil() as i32,
    );
    (lo..hi)
        .filter_map(|y| {
            let dy = (y as f32 + 0.5 - centre.y).abs();
            let half = (radius * radius - dy * dy).max(0.0).sqrt();
            let (first, last) = (
                (centre.x - half).round() as i32,
                (centre.x + half).round() as i32 - 1,
            );
            (first <= last).then_some((y, first, last))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(pixels: &[u8], i: usize, j: usize) -> [u8; 3] {
        let p = (j * SIDE + i) * 4;
        [pixels[p], pixels[p + 1], pixels[p + 2]]
    }

    fn mark(id: u32, at: [f32; 2], form: Form, rgb: [u8; 3]) -> Mark {
        Mark {
            id,
            at,
            form,
            rgb,
            means: String::new(),
        }
    }

    #[test]
    fn marks_fall_where_the_grid_says_north_up() {
        let mut pixels = vec![0; SIDE * SIDE * 4];
        // 512 metres across from (100, 200): a pixel a metre.
        let marks = [
            mark(1, [110.5, 210.5], Form::Dot(0.0), [0, 0, 255]),
            mark(2, [700.0, 800.0], Form::Dot(0.0), [255, 0, 0]),
        ];
        let drawn = paint(&mut pixels, &marks, [100.0, 200.0], 512.0, [9; 3]);
        assert_eq!(drawn, [1], "the one off the picture isn't drawn");
        // 10 m in from the left, 10 m up from the bottom.
        assert_eq!(pixel(&pixels, 10, SIDE - 1 - 10), [0, 0, 255]);
        assert_eq!(pixel(&pixels, 10, SIDE - 1 - 12), [9; 3], "edged");
        assert_eq!(pixel(&pixels, 10, 10), [0; 3]);
    }

    #[test]
    fn a_footprint_is_turned_to_its_facing() {
        let mut pixels = vec![0; SIDE * SIDE * 4];
        let long = Shape::Rect {
            width: 4.0,
            height: 40.0,
        };
        // Facing east, so long east to west.
        let marks = [mark(
            5,
            [256.0, 256.0],
            Form::Footprint(long, [1.0, 0.0]),
            [7; 3],
        )];
        paint(&mut pixels, &marks, [0.0, 0.0], 512.0, [0; 3]);
        let row = SIDE - 1 - 256;
        assert_eq!(pixel(&pixels, 256 + 15, row), [7; 3]);
        assert_eq!(pixel(&pixels, 256, row - 15), [0; 3]);
    }

    #[test]
    fn a_vehicle_too_small_to_make_out_is_a_dot() {
        let mut pixels = vec![0; SIDE * SIDE * 4];
        let tank = Shape::Rect {
            width: 3.0,
            height: 6.0,
        };
        // 2000 m across: a tank is under two pixels long.
        let marks = [mark(
            1,
            [1000.0, 1000.0],
            Form::Footprint(tank, [0.0, 1.0]),
            [7; 3],
        )];
        paint(&mut pixels, &marks, [0.0, 0.0], 2000.0, [0; 3]);
        let filled = pixels.chunks(4).filter(|p| p[..3] == [7; 3]).count();
        assert!(filled >= 4, "{filled} pixels");
    }

    #[test]
    fn what_s_covered_by_a_later_mark_isn_t_drawn() {
        let mut pixels = vec![0; SIDE * SIDE * 4];
        let marks = [
            mark(1, [256.0, 256.0], Form::Dot(0.0), [1; 3]),
            mark(2, [256.0, 256.0], Form::Dot(10.0), [2; 3]),
        ];
        let drawn = paint(&mut pixels, &marks, [0.0, 0.0], 512.0, [0; 3]);
        assert_eq!(drawn, [2]);
    }

    #[test]
    fn buildings_seen_long_ago_are_paler() {
        assert_eq!(pale([0, 0, 255]), [127, 127, 255]);
        assert_eq!(hex([255, 16, 0]), "#ff1000");
    }
}
