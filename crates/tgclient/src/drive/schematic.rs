//! The overhead and minimap pictures drawn as a plan rather than
//! rendered: the ground in a tone for what the terrain lets cross it, under
//! the fog, the supply border and the camera's view as the minimap draws
//! them, and what `look` lists in the minimap's colours for how its side
//! stands, so that a model reading it can go by its key. It shows nothing
//! `look` doesn't.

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
    /// Each colour in the picture: the ground's, then the lines, then the
    /// marks of things by how their side stands.
    pub(super) key: Vec<Keyed>,
    /// How bright ground explored but out of sight is, of its colour.
    /// Ground never seen is black, as is what lies off the map.
    pub(super) fogged: f32,
    /// The ids of the things drawn, as `look` lists them.
    pub(super) drawn: Vec<u32>,
    /// The ids written beside what they're of, where they fit.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) labelled: Vec<u32>,
}

/// What the terrain lets cross a tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Ground {
    Land,
    Water,
    Closed,
}

impl Ground {
    /// By which movers the terrain lets on, land and naval: ground land
    /// units can cross counts as land even where ships can too.
    fn of([land, naval]: [bool; 2]) -> Ground {
        match (land, naval) {
            (true, _) => Ground::Land,
            (false, true) => Ground::Water,
            (false, false) => Ground::Closed,
        }
    }

    fn rgb(self) -> [u8; 3] {
        match self {
            Ground::Land => [176, 176, 168],
            Ground::Water => [140, 176, 216],
            Ground::Closed => [84, 84, 84],
        }
    }

    fn means(self) -> &'static str {
        match self {
            Ground::Land => "ground land units can cross",
            Ground::Water => "water only ships can cross",
            Ground::Closed => "ground nothing can cross",
        }
    }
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
    /// Whether it's a unit's, drawn over buildings and markers.
    unit: bool,
}

/// An id, and where on the picture's map it would be written, in pixels
/// from its top left.
type Labelled = (u32, Vec2);

/// A dot's least radius, in pixels.
const DOT: f32 = 1.5;
/// How much of a building's colour is kept when it's shown as last seen,
/// the rest going to white.
const REMEMBERED: f32 = 0.5;
/// What the camera's view is outlined in, as on the minimap.
const VIEW: [u8; 3] = [255; 3];

/// Saves the schematic of the square `across` metres wide from `origin`,
/// its bottom left, to a PNG file under a grid, with ids beside what they're
/// of if `labelled`, answering with the grid's step and what it shows.
pub(super) fn save(
    world: &mut World,
    origin: [f32; 2],
    across: f32,
    labelled: bool,
    file: &str,
) -> Result<(f32, Shown), String> {
    let (map, mut shown, ids) = draw(world, origin, across)?;
    let (mut pixels, step) = super::gridded::grid(&map, origin, across);
    if labelled {
        shown.labelled = label(&mut pixels, &ids);
    }
    super::gridded::save(&pixels, std::path::Path::new(file))?;
    Ok((step, shown))
}

/// The whole map's side, in metres.
pub(super) fn map_size(world: &World) -> f32 {
    world.resource::<Loaded>().map.ground.size()
}

/// Draws the schematic of the square `across` metres wide from `origin`,
/// its bottom left, as the picture's map: RGBA pixels [`SIDE`] each way,
/// with where on it each regiment and building drawn would carry its id.
pub(super) fn draw(
    world: &mut World,
    origin: [f32; 2],
    across: f32,
) -> Result<(Vec<u8>, Shown, Vec<Labelled>), String> {
    let view = crate::minimap::camera_view(world);
    let world = &*world;
    let minimap = world
        .get_resource::<Minimap>()
        .ok_or("the match has no minimap to take colours from")?;
    let Loaded { map, .. } = world.resource::<Loaded>();
    let sim = &world.resource::<Sim>().0;
    let fog = world.get_resource::<crate::fog::Fog>();
    let revealed = minimap.revealed() || fog.is_some_and(|f| f.lifted);
    let size = map.ground.size();
    let ground = |at: [f32; 2]| {
        let on_map = at.iter().all(|c| (0.0..size).contains(c));
        let open = sim
            .pathing
            .terrain_open(tgmap::Tile::at(at))
            .filter(|_| on_map)?;
        let light = match (revealed, fog) {
            (false, Some(fog)) => brightness(fog.at(at)),
            _ => 1.0,
        };
        Some((Ground::of(open), light))
    };
    let mut pixels = vec![0; SIDE * SIDE * 4];
    let mut grounds = Vec::new();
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
            if light > 0.0 && !grounds.contains(&kind) {
                grounds.push(kind);
            }
            let rgb = kind.rgb().map(|c| (c as f32 * light) as u8);
            pixels[p..p + 3].copy_from_slice(&rgb);
        }
    }
    grounds.sort();
    let mut key: Vec<Keyed> = (grounds.into_iter())
        .map(|g| Keyed {
            colour: hex(g.rgb()),
            means: g.means().into(),
        })
        .collect();
    let mut lined = |pieces: &[([f32; 2], [f32; 2])], rgb, means: &str| {
        if line(&mut pixels, pieces, origin, across, rgb) {
            key.push(Keyed {
                colour: hex(rgb),
                means: means.into(),
            });
        }
    };
    let outline = world.get_resource::<crate::supply::Outline>();
    let supply = crate::minimap::supply_pieces(size, outline.map_or(&[], |o| &o.0));
    lined(&supply, minimap.border(), "supply border");
    if let Some(corners) = view {
        let sides: Vec<_> = (0..4).map(|i| (corners[i], corners[(i + 1) % 4])).collect();
        lined(&sides, VIEW, "what the camera shows");
    }
    let marks = marks(world, minimap, sim, fog);
    let drawn = paint(&mut pixels, &marks, origin, across, minimap.outline());
    for mark in marks.iter().filter(|m| drawn.contains(&m.id)) {
        let keyed = Keyed {
            colour: hex(mark.rgb),
            means: mark.means.clone(),
        };
        if !key.contains(&keyed) {
            key.push(keyed);
        }
    }
    let hidden = fog.is_some_and(|f| !f.tiles().0.is_empty());
    let fogged = match !revealed && hidden {
        true => brightness(tgsim::Seen::Explored),
        false => 1.0,
    };
    let ids = ids(&marks, &drawn, origin, across);
    let shown = Shown {
        key,
        fogged,
        drawn,
        labelled: Vec::new(),
    };
    Ok((pixels, shown, ids))
}

/// Where each regiment and building drawn would carry its id, in pixels
/// from the map's top left: a regiment's at the middle of its units in
/// sight, a building's at its own. Regiments come first, being what's
/// ordered about.
fn ids(marks: &[Mark], drawn: &[u32], origin: [f32; 2], across: f32) -> Vec<Labelled> {
    let scale = SIDE as f32 / across;
    let mut ids: Vec<(u32, Vec2, bool)> = Vec::new();
    let mut counts: Vec<f32> = Vec::new();
    for mark in marks.iter().filter(|m| drawn.contains(&m.id)) {
        if mark.form == Form::Marker {
            continue;
        }
        let at = Vec2::from(mark.at);
        match ids.iter().position(|&(id, ..)| id == mark.id) {
            Some(i) => {
                ids[i].1 += at;
                counts[i] += 1.0;
            }
            None => {
                ids.push((mark.id, at, mark.unit));
                counts.push(1.0);
            }
        }
    }
    let mut ids: Vec<_> = (ids.into_iter().zip(counts))
        .map(|((id, sum, unit), n)| {
            let p = (sum / n - Vec2::from(origin)) * scale;
            (id, Vec2::new(p.x, SIDE as f32 - p.y), unit)
        })
        .collect();
    ids.sort_by_key(|&(.., unit)| !unit);
    ids.into_iter().map(|(id, at, _)| (id, at)).collect()
}

/// Writes each id in a dark box just above where it's of, leaving out any
/// that would cover one already written or fall off the picture, answering
/// with those written.
fn label(pixels: &mut [u8], ids: &[Labelled]) -> Vec<u32> {
    let mut boxes: Vec<[i32; 4]> = Vec::new();
    let mut labelled = Vec::new();
    for &(id, at) in ids {
        let text = id.to_string();
        let [w, h] = super::gridded::label_size(&text);
        let (x, y) = (at.x as i32 - w / 2, at.y as i32 - h - 4);
        let fits = x >= 0 && y >= 0 && x + w <= SIDE as i32 && y + h <= SIDE as i32;
        let clear = |b: &[i32; 4]| x >= b[2] || b[0] >= x + w || y >= b[3] || b[1] >= y + h;
        if !fits || !boxes.iter().all(clear) {
            continue;
        }
        super::gridded::label(pixels, x as usize, y as usize, &text);
        boxes.push([x, y, x + w, y + h]);
        labelled.push(id);
    }
    labelled
}

/// Draws lines two pixels thick between pairs of points over the
/// picture's map, answering whether any of them showed.
fn line(
    pixels: &mut [u8],
    pieces: &[([f32; 2], [f32; 2])],
    origin: [f32; 2],
    across: f32,
    rgb: [u8; 3],
) -> bool {
    let scale = SIDE as f32 / across;
    let px = |p: [f32; 2]| (Vec2::from(p) - Vec2::from(origin)) * scale;
    let mut shown = false;
    for &(from, to) in pieces {
        let Some((a, b)) = crate::minimap::clip(px(from), px(to), SIDE as f32) else {
            continue;
        };
        let steps = (b - a).abs().max_element().ceil().max(1.0) as i32;
        for i in 0..=steps {
            let p = a.lerp(b, i as f32 / steps as f32);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (x, y) = (p.x.floor() as i32 + dx, p.y.floor() as i32 + dy);
                if !(0..SIDE as i32).contains(&x) || !(0..SIDE as i32).contains(&y) {
                    continue;
                }
                let at = ((SIDE - 1 - y as usize) * SIDE + x as usize) * 4;
                pixels[at..at + 3].copy_from_slice(&rgb);
                shown = true;
            }
        }
    }
    shown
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
                    unit: false,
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
                        unit: true,
                    });
                }
            }
            _ => buildings.push(Mark {
                id: thing.id,
                at: thing.at,
                form: Form::Marker,
                rgb: minimap.colour(true, Relation::Neutral),
                means: "marker".into(),
                unit: false,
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

/// Paints `marks` over the picture's map, units over the rest, each edged
/// a pixel wide in `edge`, answering with the ids of those with any of their own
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
    let rows: Vec<_> = (marks.iter())
        .map(|mark| {
            rows(
                mark,
                (Vec2::from(mark.at) - Vec2::from(origin)) * scale,
                scale,
            )
        })
        .collect();
    // Within a layer, every edge before any fill, so that marks crowded
    // together share an outline rather than hiding each other's colours.
    for layer in [false, true] {
        let ours = || (0..marks.len()).filter(move |&m| marks[m].unit == layer);
        for m in ours() {
            for &(y, first, last) in &rows[m] {
                for dy in -1..=1 {
                    for x in first - 1..=last + 1 {
                        put(pixels, x, y + dy, edge, None);
                    }
                }
            }
        }
        for m in ours() {
            for &(y, first, last) in &rows[m] {
                for x in first..=last {
                    put(pixels, x, y, marks[m].rgb, Some(m));
                }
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

/// The rows of pixels a mark fills, centred on a point of the picture
/// `scale` pixels to the metre.
fn rows(mark: &Mark, centre: Vec2, scale: f32) -> Vec<(i32, i32, i32)> {
    match mark.form {
        Form::Footprint(shape, facing) => {
            // One too small to make out is drawn as a dot, as a soldier is.
            let rows = footprint(centre, Vec2::splat(scale), shape, facing);
            let wide = (rows.iter()).any(|&(_, first, last)| last - first + 1 >= 2 * DOT as i32);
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
    }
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
            unit: false,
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
    fn crowded_units_keep_their_colours() {
        let mut pixels = vec![0; SIDE * SIDE * 4];
        // Dots two pixels apart, whose edges would cover each other.
        let marks: Vec<_> = (0..5)
            .map(|k| Mark {
                unit: true,
                ..mark(k, [10.5 + 2.0 * k as f32, 10.5], Form::Dot(0.0), [5; 3])
            })
            .collect();
        let drawn = paint(&mut pixels, &marks, [0.0, 0.0], 512.0, [9; 3]);
        assert_eq!(drawn, [0, 1, 2, 3, 4]);
        for k in 0..5 {
            assert_eq!(pixel(&pixels, 10 + 2 * k, SIDE - 1 - 10), [5; 3]);
        }
    }

    #[test]
    fn lines_are_clipped_to_the_picture() {
        let mut pixels = vec![0; SIDE * SIDE * 4];
        let pieces = [
            ([-1000.0, 10.5], [1000.0, 10.5]),
            ([600.0, 0.0], [700.0, 0.0]),
        ];
        assert!(line(&mut pixels, &pieces, [0.0, 0.0], 512.0, [3; 3]));
        assert_eq!(pixel(&pixels, 0, SIDE - 1 - 10), [3; 3]);
        assert_eq!(pixel(&pixels, SIDE - 1, SIDE - 1 - 10), [3; 3]);
        assert!(!line(&mut pixels, &pieces[1..], [0.0, 0.0], 512.0, [4; 3]));
    }

    #[test]
    fn ground_is_land_wherever_land_units_can_cross() {
        assert_eq!(Ground::of([true, true]), Ground::Land);
        assert_eq!(Ground::of([false, true]), Ground::Water);
        assert_eq!(Ground::of([false, false]), Ground::Closed);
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

    #[test]
    fn a_regiment_s_id_sits_above_its_units_and_comes_first() {
        let unit = |at| Mark {
            unit: true,
            ..mark(7, at, Form::Dot(0.0), [1; 3])
        };
        let marks = [
            mark(
                3,
                [100.0, 400.0],
                Form::Footprint(Shape::Point, [0.0, 1.0]),
                [2; 3],
            ),
            mark(9, [10.0, 10.0], Form::Marker, [2; 3]),
            unit([200.0, 100.0]),
            unit([220.0, 120.0]),
        ];
        let ids = ids(&marks, &[3, 7, 9], [0.0, 0.0], 512.0);
        assert_eq!(
            ids,
            [(7, Vec2::new(210.0, 402.0)), (3, Vec2::new(100.0, 112.0))]
        );
    }

    #[test]
    fn an_id_that_would_cover_another_is_left_out() {
        let side = 36 + SIDE;
        let mut pixels = vec![255; side * side * 4];
        let ids = [
            (1, Vec2::new(100.0, 100.0)),
            (2, Vec2::new(104.0, 104.0)),
            (3, Vec2::new(300.0, 100.0)),
            (4, Vec2::new(2.0, 2.0)),
        ];
        assert_eq!(label(&mut pixels, &ids), [1, 3]);
        // A dark box just above the first, with the digit in white.
        assert_eq!(super::super::gridded::at(&pixels, 95, 82)[..3], [0; 3]);
        assert_eq!(super::super::gridded::at(&pixels, 100, 84)[..3], [255; 3]);
    }
}
