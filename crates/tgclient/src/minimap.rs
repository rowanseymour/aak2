//! The minimap: the map drawn as a diamond, for either interface to place
//! a [view](Minimap::view) of, turned the way the game camera sees it,
//! with units and buildings coloured by how their owner stands toward the
//! player, buildings drawn by their footprints or, such as HQs, by their
//! own icons, overlapping marks ranked, and the ground
//! the camera sees outlined in white. Each layer over the ground is
//! redrawn on its own clock, set by the game's settings.
//! Clicking or dragging on it moves the camera there, unless an order is
//! being aimed, which a click on it gives there instead.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::RelativeCursorPosition;
use tgdata::{GameData, Id, Shape};
use tgmap::{Map, Tile};
use tgrender::camera::RtsCamera;
use tgrender::space::{map_point, world};

use crate::{Loaded, Sim, TINTS};
use tgsim::{Relation, State};

/// Pixels across the minimap's image, enough for a sharp diamond on a
/// high-density screen.
const PIXELS: usize = 512;

/// The picture's pixels across and down where the interface doesn't say.
const PICTURE: [u32; 2] = [172, 172];

#[derive(Resource)]
pub struct Minimap {
    image: Handle<Image>,
    /// The ground alone.
    base: Vec<u8>,
    /// The ground under the fog of war, which each frame's markers are
    /// drawn over.
    fogged: Vec<u8>,
    /// Where each pixel on the map takes its fog from.
    samples: Vec<Sample>,
    /// The fog `fogged` was drawn under.
    fog: Vec<tgsim::Seen>,
    /// The map's width, in world units.
    size: f32,
    /// The icons buildings are marked with, by template id.
    icons: HashMap<Id, Icon>,
    /// What marks where a selected unit is headed, and a selected
    /// building's rally point.
    waypoint: Option<Icon>,
    rallypoint: Option<Icon>,
    /// The templates whose things can be marked at all
    /// (`minimap#radar-flag`).
    radar: HashSet<Id>,
    /// What each template's marks start their rank from, where it says.
    radar_factors: HashMap<Id, u32>,
    /// Each template's soft shape, which its footprint is.
    soft: HashMap<Id, Shape>,
    colours: Colours,
    sizes: Sizes,
    ranks: Ranks,
    /// Where each pixel of the image on the map takes its mark from in
    /// the picture.
    spots: Vec<(usize, usize)>,
    /// When each layer over the ground was last redrawn, and what it drew:
    /// the fog, whether it was lifted, the supply border's lines and the
    /// things' marks.
    fog_clock: Clock,
    revealed: bool,
    supply_clock: Clock,
    supply: Vec<(Vec2, Vec2)>,
    marks_clock: Clock,
    marks: Picture,
    /// The blips each template's things blink as they're made.
    created: HashMap<Id, Vec<Look>>,
    /// How many of the world's props have been looked at for blips, and
    /// which the player has seen, to keep marking where they were.
    props: usize,
    seen_props: Vec<bool>,
    /// The blips blinking or about to, oldest first.
    blips: Vec<Blinking>,
    /// The blink phase and the camera's view the image was last drawn
    /// with, to draw it again only once either or a layer changes.
    drawn: Option<(bool, Option<[Vec2; 4]>)>,
}

/// How a blip looks: its picture and the colours it blinks between.
#[derive(Clone)]
struct Look {
    icon: Icon,
    centred: bool,
    from: [u8; 3],
    to: [u8; 3],
    blinks: u32,
}

/// A blip on the minimap, from the redraw of the marks after it starts.
struct Blinking {
    look: Look,
    at: [f32; 2],
    /// The redraws of the marks it's still shown for.
    left: u32,
    waiting: bool,
}

impl Blinking {
    fn new(look: &Look, at: [f32; 2]) -> Self {
        Blinking {
            look: look.clone(),
            at,
            left: look.blinks,
            waiting: true,
        }
    }
}

/// Counts a redraw of the marks against each blip, dropping those it ends.
fn blink(blips: &mut Vec<Blinking>) {
    for blip in blips.iter_mut() {
        match blip.waiting {
            true => blip.waiting = false,
            false => blip.left = blip.left.saturating_sub(1),
        }
    }
    blips.retain(|b| b.left > 0);
}

/// A layer's redraws, every `period` seconds of the wall clock from the
/// first.
struct Clock {
    period: f32,
    last: Option<f32>,
}

impl Clock {
    /// The shortest period kept, so that a setting of nothing or less
    /// still leaves a blink a first half to show in.
    const SHORTEST: f32 = 1.0 / 60.0;

    fn new(period: f32) -> Self {
        Clock {
            period: period.max(Self::SHORTEST),
            last: None,
        }
    }

    /// Whether the layer is to be redrawn now, counting it as redrawn. The
    /// redraws keep to whole periods from the first, however late a frame
    /// comes, unless one is missed altogether.
    fn due(&mut self, now: f32) -> bool {
        let next = match self.last {
            Some(last) if now - last < self.period => return false,
            Some(last) if now - last < 2.0 * self.period => last + self.period,
            _ => now,
        };
        self.last = Some(next);
        true
    }

    /// Whether it's the first half of the time since the last redraw.
    fn first_half(&self, now: f32) -> bool {
        self.last.is_none_or(|last| now - last < self.period / 2.0)
    }
}

/// A thing's mark: its colour, and the colour it blinks to for the first
/// half of each redraw while the player's own thing is in trouble.
#[derive(Clone, Copy)]
struct Ink {
    rgb: [u8; 3],
    warning: Option<[u8; 3]>,
}

/// The things' marks as last drawn, in the map's own axes, a pixel to
/// each `minimap_size` pixel: each pixel's colour and the rank of the mark
/// holding it (`minimap#mark-rank`), and the pixels blinking, in their
/// colour and their warning's.
#[derive(Default)]
struct Picture {
    width: usize,
    height: usize,
    rgb: Vec<Option<[u8; 3]>>,
    rank: Vec<u8>,
    blinking: Vec<(usize, [u8; 3], [u8; 3])>,
}

impl Picture {
    fn new([width, height]: [usize; 2]) -> Self {
        Picture {
            width,
            height,
            rgb: vec![None; width * height],
            rank: vec![0; width * height],
            blinking: Vec::new(),
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let on = |v: i32, n: usize| (0..n as i32).contains(&v);
        (on(x, self.width) && on(y, self.height)).then(|| y as usize * self.width + x as usize)
    }

    /// Gives the pixel to a mark of `rank` unless one as high holds it,
    /// returning it if so.
    fn take(&mut self, x: i32, y: i32, rgb: [u8; 3], rank: u8) -> Option<usize> {
        let i = self.index(x, y)?;
        if self.rgb[i].is_some() && rank <= self.rank[i] {
            return None;
        }
        self.rgb[i] = Some(rgb);
        self.rank[i] = rank;
        Some(i)
    }

    /// Edges a mark of `rank` and colour `rgb` at a pixel, unless a mark
    /// within `gap` of its rank, or of its own colour, holds it. Any mark
    /// can take an edge.
    fn edge(&mut self, x: i32, y: i32, border: [u8; 3], rgb: [u8; 3], rank: u8, gap: u8) {
        let Some(i) = self.index(x, y) else {
            return;
        };
        if let Some(held) = self.rgb[i]
            && (held == rgb || self.rank[i] as i32 > rank as i32 - gap as i32)
        {
            return;
        }
        self.rgb[i] = Some(border);
        self.rank[i] = 0;
    }
}

/// How big marks are, from the minimap's settings.
struct Sizes {
    /// The picture's pixels across and down.
    picture: [usize; 2],
    /// An ordinary unit's square's side, in pixels.
    point: i32,
    /// The smallest soft shape's bounding radius a unit is drawn by its
    /// footprint for.
    min_icon_radius: f32,
}

/// What a mark's rank is multiplied by, from the minimap's settings
/// (`minimap#rank-values`).
struct Ranks {
    icon: u32,
    enemy: u32,
    owned: u32,
    selected: u32,
    friendly: u32,
    fixed: u32,
}

impl Ranks {
    fn load(m: Option<&tgdata::defs::Minimap>) -> Self {
        let or = |f: fn(&tgdata::defs::Minimap) -> Option<u32>, default| {
            m.and_then(f).unwrap_or(default)
        };
        Ranks {
            icon: or(|m| m.priority_multiplier_icon, 2),
            enemy: or(|m| m.priority_multiplier_enemy, 4),
            owned: or(|m| m.priority_multiplier_owned, 3),
            selected: or(|m| m.priority_multiplier_selected, 10),
            friendly: or(|m| m.priority_multiplier_friendly, 2),
            fixed: or(|m| m.priority_multiplier_static, 2),
        }
    }

    /// A mark's rank from what it starts at, how its side stands toward
    /// the viewer, whether it's selected and whether it never moves. Kept
    /// in a byte, it wraps past 255.
    fn of(&self, start: u32, stands: Option<Relation>, selected: bool, fixed: bool) -> u8 {
        let by = match stands {
            Some(Relation::Enemy) => self.enemy,
            Some(Relation::Itself) if selected => self.owned.wrapping_mul(self.selected),
            Some(Relation::Itself) => self.owned,
            Some(Relation::Ally) => self.friendly,
            Some(Relation::Neutral) | None => 1,
        };
        let fixed = if fixed { self.fixed } else { 1 };
        start.wrapping_mul(by).wrapping_mul(fixed) as u8
    }
}

/// An icon's pixels, RGBA, rows running along the map's y axis.
#[derive(Clone)]
struct Icon {
    width: usize,
    height: usize,
    rgba: Arc<[u8]>,
}

impl Icon {
    /// Its texels, a pixel each, centred on the pixel a point of the
    /// picture falls in (`minimap#icon-marks`).
    fn texels(&self, centre: Vec2) -> impl Iterator<Item = (i32, i32, [u8; 4])> + '_ {
        let x0 = centre.x.floor() as i32 - (self.width / 2) as i32;
        let y0 = centre.y.floor() as i32 - (self.height / 2) as i32;
        (0..self.height).flat_map(move |v| {
            (0..self.width).map(move |u| {
                let at = (v * self.width + u) * 4;
                let texel = [0, 1, 2, 3].map(|i| self.rgba[at + i]);
                (x0 + u as i32, y0 + v as i32, texel)
            })
        })
    }
}

const UNDER_SIEGE: [f32; 3] = [1.0, 0.0, 0.0];
const REQUIRES_SUPPLY: [f32; 3] = [0.0, 1.0, 0.0];
const OWNED_SELECTED: [f32; 3] = [1.0; 3];

/// What things are marked in, buildings and units, by [`Colours::of`].
struct Colours {
    buildings: [[u8; 3]; 4],
    units: [[u8; 3]; 4],
    /// What the player's own things blink in while they're being fought,
    /// and while they're out of the supply they need.
    under_siege: [u8; 3],
    requires_supply: [u8; 3],
    /// What the player's own selected things are marked in.
    selected: [u8; 3],
    /// What the supply border is drawn in.
    border: [u8; 3],
    /// What marks are edged in.
    outline: [u8; 3],
}

impl Colours {
    fn load(game: &GameData, minimap: Option<&tgdata::defs::Minimap>) -> Self {
        let border = rgb(game.supply_border().colour);
        match minimap {
            Some(m) => Colours {
                buildings: [
                    m.color_owned_static,
                    m.color_allied_static,
                    m.color_enemy_static,
                    m.color_neutral_static,
                ]
                .map(rgb),
                units: [
                    m.color_owned_mobile,
                    m.color_allied_mobile,
                    m.color_enemy_mobile,
                    m.color_neutral_mobile,
                ]
                .map(rgb),
                under_siege: rgb(m.color_under_siege.unwrap_or(UNDER_SIEGE)),
                requires_supply: rgb(m.color_requires_supply.unwrap_or(REQUIRES_SUPPLY)),
                selected: rgb(m.color_owned_selected.unwrap_or(OWNED_SELECTED)),
                border,
                outline: rgb(m.color_object_border),
            },
            None => {
                warn!("no minimap colours; using the marks' tints");
                let tints = [TINTS[0], TINTS[1], TINTS[2], Color::WHITE].map(|c| {
                    let [r, g, b, _] = c.to_srgba().to_f32_array();
                    rgb([r, g, b])
                });
                Colours {
                    buildings: tints,
                    units: tints,
                    under_siege: rgb(UNDER_SIEGE),
                    requires_supply: rgb(REQUIRES_SUPPLY),
                    selected: rgb(OWNED_SELECTED),
                    border,
                    outline: [0; 3],
                }
            }
        }
    }

    /// Which of the colours suits how `relation` stands.
    fn of(relation: Relation) -> usize {
        match relation {
            Relation::Itself => 0,
            Relation::Ally => 1,
            Relation::Enemy => 2,
            Relation::Neutral => 3,
        }
    }
}

/// The node showing the minimap's image.
#[derive(Component)]
pub struct MinimapView;

/// The game camera sees the map corner-on, with its north-west corner
/// furthest away, so that corner is the diamond's top and north-east its
/// right. Takes a world position to where it falls across the image, 0 to
/// 1 each way, `v` down.
fn to_image(size: f32, [x, y]: [f32; 2]) -> Vec2 {
    let (a, b) = (x / size, y / size);
    Vec2::new(0.5 + (a + b - 1.0) / 2.0, 0.5 + (a - b) / 2.0)
}

/// Where a world position falls on the image, in pixels.
fn to_px(size: f32, p: [f32; 2]) -> Vec2 {
    to_image(size, p) * PIXELS as f32
}

/// An sRGB colour as the image's bytes.
fn rgb([r, g, b]: [f32; 3]) -> [u8; 3] {
    let [r, g, b, _] = Color::srgb(r, g, b).to_srgba().to_u8_array();
    [r, g, b]
}

/// The world position at a point across the image, which lies off the map
/// outside the diamond.
fn from_image(size: f32, p: Vec2) -> [f32; 2] {
    [(p.x + p.y - 0.5) * size, (p.x - p.y + 0.5) * size]
}

/// Draws the map's ground and loads its icons, for either interface to
/// place a [`Minimap::view`] of.
pub fn setup(
    mut commands: Commands,
    loaded: Res<Loaded>,
    sim: Res<Sim>,
    mut images: ResMut<Assets<Image>>,
    formats: Res<CompressedImageFormatSupport>,
) {
    let Loaded { game, map } = &*loaded;
    let settings = game.minimap();
    let palette = Colours::load(game, settings.as_ref());
    let picture = game.minimap_picture_size().unwrap_or_else(|| {
        warn!("no minimap picture size; using {PICTURE:?}");
        PICTURE
    });
    let sizes = Sizes {
        picture: picture.map(|n| n as usize),
        point: (settings.as_ref())
            .and_then(|m| m.object_point_size)
            .unwrap_or(2) as i32,
        min_icon_radius: (settings.as_ref())
            .and_then(|m| m.min_icon_radius)
            .unwrap_or(2.0),
    };
    let mut by_path: HashMap<String, Option<Icon>> = HashMap::new();
    let mut icons = HashMap::new();
    let mut decode = |path: &str| {
        let icon = by_path
            .entry(path.to_string())
            .or_insert_with(|| decode_icon(game, path, formats.0));
        icon.clone()
    };
    for (template, path) in game.minimap_icons() {
        if let Some(icon) = decode(&path) {
            icons.insert(template, icon);
        }
    }
    let mut destination = |path: Option<&String>| {
        let icon = decode(path?);
        if icon.is_none() {
            warn!("no minimap destination picture at {path:?}");
        }
        icon
    };
    let waypoint = destination(settings.as_ref().and_then(|m| m.waypoint_icon.as_ref()));
    let rallypoint = destination(settings.as_ref().and_then(|m| m.rallypoint_icon.as_ref()));
    let mut created = HashMap::new();
    for (template, blips) in game.created_blips() {
        let looks: Vec<Look> = blips
            .into_iter()
            .filter_map(|b| {
                Some(Look {
                    icon: decode(&b.icon)?,
                    centred: b.centred,
                    from: rgb(b.from),
                    to: rgb(b.to),
                    blinks: b.blinks,
                })
            })
            .collect();
        created.insert(template, looks);
    }
    let variations = game.terrain_variations();
    let colours: Vec<[f32; 3]> = map
        .terrain
        .names
        .iter()
        .map(|n| {
            variations
                .get(&Id::from(n.as_str()))
                .map_or([0.5; 3], |v| v.color)
        })
        .collect();
    let base = draw_ground(map, &colours);
    let mut image = Image::new_fill(
        Extent3d {
            width: PIXELS as u32,
            height: PIXELS as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0; 4],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.data = Some(base.clone());
    let periods = game.minimap_periods();
    let minimap = Minimap {
        image: images.add(image),
        fogged: base.clone(),
        samples: samples(map.ground.size()),
        fog: Vec::new(),
        base,
        size: map.ground.size(),
        icons,
        waypoint,
        rallypoint,
        radar: game.on_radar(),
        radar_factors: game.radar_factors(),
        soft: (game.bodies().into_iter())
            .map(|(id, body)| (id, body.soft))
            .collect(),
        colours: palette,
        spots: spots(map.ground.size(), sizes.picture),
        marks: Picture::new(sizes.picture),
        sizes,
        ranks: Ranks::load(settings.as_ref()),
        fog_clock: Clock::new(periods.fog),
        revealed: false,
        supply_clock: Clock::new(periods.supply),
        supply: Vec::new(),
        marks_clock: Clock::new(periods.objects),
        created,
        // Those on the map from the start were made before the match.
        props: sim.0.props.len(),
        seen_props: Vec::new(),
        blips: Vec::new(),
        drawn: None,
    };
    commands.insert_resource(minimap);
}

fn decode_icon(
    game: &GameData,
    path: &str,
    formats: bevy::image::CompressedImageFormats,
) -> Option<Icon> {
    let image = crate::ui::rgba8(&crate::ui::read_image(game, path, formats)?)?;
    Some(Icon {
        width: image.width() as usize,
        height: image.height() as usize,
        rgba: image.data?.into(),
    })
}

/// The ground as the image's pixels: each tile flat in its terrain's
/// colour, water included, and clear outside the diamond.
fn draw_ground(map: &Map, colours: &[[f32; 3]]) -> Vec<u8> {
    let terrain = &map.terrain;
    let size = map.ground.size();
    let tile = size / terrain.side as f32;
    let mut pixels = vec![0; PIXELS * PIXELS * 4];
    for (at, x, y) in pixels_on_map(size) {
        let (tx, ty) = ((x / tile) as usize, (y / tile) as usize);
        let kind = terrain.at(tx, ty).terrain as usize;
        let [r, g, b] = rgb(colours.get(kind).copied().unwrap_or([0.5; 3]));
        pixels[at..at + 4].copy_from_slice(&[r, g, b, 255]);
    }
    pixels
}

/// Each of the image's pixels that lies on the map: where its bytes start,
/// and the point on the map at its centre.
fn pixels_on_map(size: f32) -> impl Iterator<Item = (usize, f32, f32)> {
    (0..PIXELS * PIXELS).filter_map(move |i| {
        let (row, col) = (i / PIXELS, i % PIXELS);
        let centre = (Vec2::new(col as f32, row as f32) + 0.5) / PIXELS as f32;
        let [x, y] = from_image(size, centre);
        ((0.0..size).contains(&x) && (0.0..size).contains(&y)).then_some((i * 4, x, y))
    })
}

/// A pixel on the map and the tiles its fog blends between: those whose
/// centres are to its south-west and beyond, and how far it lies across
/// and up from the first's centre to the others'.
struct Sample {
    pixel: usize,
    tile: Tile,
    across: f32,
    up: f32,
}

fn samples(size: f32) -> Vec<Sample> {
    let tile = tgck::map::CELL_SIZE;
    pixels_on_map(size)
        .map(|(pixel, x, y)| {
            let (fx, fy) = (x / tile - 0.5, y / tile - 0.5);
            let (x0, y0) = (fx.floor(), fy.floor());
            Sample {
                pixel,
                tile: Tile::new(x0 as i32, y0 as i32),
                across: fx - x0,
                up: fy - y0,
            }
        })
        .collect()
}

/// Each pixel of the image on the map and the picture's pixel under it
/// (`minimap#picture-size`).
fn spots(size: f32, [width, height]: [usize; 2]) -> Vec<(usize, usize)> {
    pixels_on_map(size)
        .map(|(pixel, x, y)| {
            let px = ((x * width as f32 / size) as usize).min(width - 1);
            let py = ((y * height as f32 / size) as usize).min(height - 1);
            (pixel, py * width + px)
        })
        .collect()
}

/// How bright the minimap's ground is under the fog, of its full
/// brightness, with a shade of its own for explored ground.
fn brightness(seen: tgsim::Seen) -> f32 {
    const EXPLORED: f32 = 0.7;
    match seen {
        tgsim::Seen::Explored => EXPLORED,
        seen => crate::fog::brightness(seen),
    }
}

/// Darkens the ground into `fogged` as the fog of war darkens it, blended
/// between tiles, once the fog has changed.
fn fog_ground(minimap: &mut Minimap, fog: &crate::fog::Fog) {
    let (tiles, side) = fog.tiles();
    if minimap.fog == tiles {
        return;
    }
    minimap.fog = tiles.to_vec();
    minimap.fogged.copy_from_slice(&minimap.base);
    if tiles.is_empty() {
        return;
    }
    let light: Vec<f32> = tiles.iter().map(|&s| brightness(s)).collect();
    let off_map = brightness(tgsim::Seen::Unexplored);
    let at = |t: Tile| t.index(side).map_or(off_map, |i| light[i]);
    for s in &minimap.samples {
        let t = s.tile;
        let south = at(t) * (1.0 - s.across) + at(t.offset(1, 0)) * s.across;
        let north = at(t.offset(0, 1)) * (1.0 - s.across) + at(t.offset(1, 1)) * s.across;
        let l = south * (1.0 - s.up) + north * s.up;
        if l < 1.0 {
            for c in &mut minimap.fogged[s.pixel..s.pixel + 3] {
                *c = (*c as f32 * l) as u8;
            }
        }
    }
}

/// Redraws the minimap: each layer over the ground on its own clock, and
/// the camera's view as it moves. While the player's side has its
/// minimap's fog lifted, as by Radar Scan, the ground has no fog and
/// everything is marked as it is.
#[allow(clippy::too_many_arguments)]
pub fn update(
    mut minimap: ResMut<Minimap>,
    fog: Res<crate::fog::Fog>,
    sim: Res<Sim>,
    local: Res<crate::Local>,
    selection: Res<crate::Selection>,
    outline: Res<crate::supply::Outline>,
    time: Res<Time<Real>>,
    cameras: Query<(&Camera, &RtsCamera)>,
    mut images: ResMut<Assets<Image>>,
) {
    let now = time.elapsed_secs();
    let minimap = &mut *minimap;
    let mut redrawn = false;
    if minimap.fog_clock.due(now) {
        minimap.revealed = local.0.is_some_and(|p| sim.0.revealed(p));
        fog_ground(minimap, &fog);
        redrawn = true;
    }
    if minimap.supply_clock.due(now) {
        minimap.supply = supply_lines(minimap.size, &outline.0);
        redrawn = true;
    }
    for prop in &sim.0.props[minimap.props.min(sim.0.props.len())..] {
        let centre = [minimap.size / 2.0; 2];
        for look in minimap.created.get(&prop.template).into_iter().flatten() {
            let at = if look.centred { centre } else { prop.position };
            minimap.blips.push(Blinking::new(look, at));
        }
    }
    minimap.props = sim.0.props.len();
    minimap.see_props(&sim.0, &fog);
    if minimap.marks_clock.due(now) {
        blink(&mut minimap.blips);
        minimap.marks = take_marks(minimap, &sim.0, &fog, local.0, &selection);
        redrawn = true;
    }
    let warn = minimap.marks_clock.first_half(now);
    // From where the camera is this frame rather than where it was last
    // drawn.
    let view = cameras.single().ok().and_then(|(camera, rts)| {
        let transform = GlobalTransform::from(rts.transform());
        let corners = view_corners(camera, &transform, rts.focus.y)?;
        Some(corners.map(|p| to_px(minimap.size, p)))
    });
    // Writing the image sends it to the GPU again, so it's only written
    // when what it shows has changed.
    if !redrawn && minimap.drawn == Some((warn, view)) {
        return;
    }
    let Some(mut image) = images.get_mut(&minimap.image) else {
        return;
    };
    let Some(pixels) = image.data.as_mut() else {
        return;
    };
    minimap.drawn = Some((warn, view));
    match minimap.revealed {
        true => pixels.copy_from_slice(&minimap.base),
        false => pixels.copy_from_slice(&minimap.fogged),
    }
    let mut canvas = Canvas(pixels);
    let border = minimap.colours.border;
    for &(from, to) in &minimap.supply {
        canvas.line(from, to, border);
    }
    let marks = blinking(minimap, warn);
    for &(pixel, at) in &minimap.spots {
        if let Some(rgb) = marks[at] {
            canvas.0[pixel..pixel + 3].copy_from_slice(&rgb);
        }
    }
    if let Some(corners) = view {
        for i in 0..4 {
            canvas.line(corners[i], corners[(i + 1) % 4], [255; 3]);
        }
    }
}

/// The supply border's pieces across the image, but for where a zone just
/// runs off the map.
fn supply_lines(size: f32, paths: &[Vec<[f32; 2]>]) -> Vec<(Vec2, Vec2)> {
    let inside = tgck::map::CELL_SIZE / 2.0..=size - tgck::map::CELL_SIZE / 2.0;
    let on_map = |[x, y]: [f32; 2]| inside.contains(&x) && inside.contains(&y);
    let mut lines = Vec::new();
    for path in paths {
        for (i, &from) in path.iter().enumerate() {
            let to = path[(i + 1) % path.len()];
            if on_map(from) && on_map(to) {
                lines.push((to_px(size, from), to_px(size, to)));
            }
        }
    }
    lines
}

/// How a thing is marked: by its icon, its footprint or a unit's square.
enum Form {
    Icon(Id),
    Footprint(Shape, [f32; 2]),
    Square,
}

/// A shape's bounding radius.
fn radius(shape: Shape) -> f32 {
    match shape {
        Shape::Point => 0.0,
        Shape::Circle { radius } => radius,
        Shape::Rect { width, height } => Vec2::new(width, height).length() / 2.0,
    }
}

/// Draws the marks of each thing the player can see, in the order of
/// things, each taking the pixels it outranks.
fn take_marks(
    minimap: &Minimap,
    sim: &tgsim::World,
    fog: &crate::fog::Fog,
    local: Option<u32>,
    selection: &crate::Selection,
) -> Picture {
    let revealed = minimap.revealed;
    let colours = &minimap.colours;
    // With nobody to play, there's no one to stand toward, so each side
    // keeps its own colour.
    let colour = |palette: &[[u8; 3]; 4], owner: u32| match local {
        Some(p) => palette[Colours::of(sim.sides.relation(owner, p))],
        None => rgb(sim.sides.rgb(owner)),
    };
    // Only the player's own things in trouble blink.
    let mine = |owner: u32| local == Some(owner);
    let neutral = colours.buildings[Colours::of(Relation::Neutral)];
    let mut picture = Picture::new(minimap.sizes.picture);
    // The selected thing drawn last, whose destination is shown.
    let mut last_picked = None;
    let painter = Painter {
        icons: &minimap.icons,
        border: colours.outline,
        point: minimap.sizes.point,
        scale: Vec2::new(
            minimap.sizes.picture[0] as f32,
            minimap.sizes.picture[1] as f32,
        ) / minimap.size,
    };
    // Where it has no icon, a thing's footprint if it's fixed or big
    // enough, else a unit's square.
    let look = |template: &Id, facing: [f32; 2], fixed: bool| {
        if minimap.icons.contains_key(template) {
            return Form::Icon(template.clone());
        }
        let soft = minimap.soft.get(template).copied().unwrap_or_default();
        match fixed || radius(soft) >= minimap.sizes.min_icon_radius {
            true => Form::Footprint(soft, facing),
            false => Form::Square,
        }
    };
    let start = |template: &Id| match minimap.icons.contains_key(template) {
        true => minimap.ranks.icon,
        false => minimap.radar_factors.get(template).copied().unwrap_or(1),
    };
    let rank = |template: &Id, stands, picked, fixed| {
        minimap.ranks.of(start(template), stands, picked, fixed)
    };
    for (b, building) in sim.buildings.iter().enumerate() {
        if !minimap.radar.contains(&building.template) {
            continue;
        }
        // Marked as last seen, gone or not.
        let shown = match fog.building(b) {
            _ if revealed => !building.gone(),
            crate::fog::Look::Shown => !building.gone(),
            crate::fog::Look::Remembered => true,
            crate::fog::Look::Hidden => false,
        };
        if !shown {
            continue;
        }
        // Out of sight, in the colour of whoever held it when last seen.
        let owner = match revealed {
            true => building.owner,
            false => fog.owner(sim, b).unwrap_or(building.owner),
        };
        let side = sim.sides.player(owner).map(|p| p.independent);
        let stands = local.map(|p| sim.sides.relation(owner, p));
        let icon = minimap.icons.contains_key(&building.template);
        let Some(grey) = mark(side, stands, icon) else {
            continue;
        };
        let independent = side.is_none_or(|i| i);
        let own = mine(owner);
        let picked = own && selection.building() == Some(b);
        let rgb = match building.state {
            _ if grey => neutral,
            _ if picked => colours.selected,
            State::Disabled => [100; 3],
            _ => colour(&colours.buildings, owner),
        };
        // What's drawn as selected never blinks.
        let warning = match () {
            _ if !own || independent || picked => None,
            _ if building.besieged.is_some() => Some(colours.under_siege),
            _ if sim.out_of_supply(b) => Some(colours.requires_supply),
            _ => None,
        };
        if picked {
            last_picked = Some(tgsim::Piece::Building(b));
        }
        let look = look(&building.template, building.facing, true);
        let rank = rank(&building.template, stands, picked, true);
        painter.mark(
            &mut picture,
            building.position,
            &look,
            Ink { rgb, warning },
            rank,
        );
    }
    // Props with icons, such as objective markers, are marked whoever's
    // they are, as last seen.
    for (p, prop) in sim.props.iter().enumerate() {
        if minimap.seen_props.get(p) == Some(&true) && minimap.marks_prop(prop) {
            let ink = Ink {
                rgb: neutral,
                warning: None,
            };
            let look = Form::Icon(prop.template.clone());
            let rank = rank(&prop.template, None, false, true);
            painter.mark(&mut picture, prop.position, &look, ink, rank);
        }
    }
    // A flare's marked as what it stands on: a footprint on a place or a
    // building, a unit's square on what moves.
    for flare in &sim.flares {
        if !revealed && local.is_some_and(|p| !sim.sees_flare(p, flare)) {
            continue;
        }
        if !minimap.radar.contains(&flare.template) {
            continue;
        }
        let fixed = !matches!(sim.flare_anchor(flare), Some(tgsim::Piece::Organization(_)));
        let palette = match fixed {
            true => &colours.buildings,
            false => &colours.units,
        };
        let picked = mine(flare.owner) && selection.flare() == Some(flare.id);
        let ink = Ink {
            rgb: match picked {
                true => colours.selected,
                false => colour(palette, flare.owner),
            },
            warning: None,
        };
        let stands = local.map(|p| sim.sides.relation(flare.owner, p));
        let look = match fixed {
            true => look(&flare.template, [0.0, 1.0], true),
            false => Form::Square,
        };
        let rank = rank(&flare.template, stands, picked, fixed);
        painter.mark(&mut picture, sim.flare_position(flare), &look, ink, rank);
    }
    let shown = |(u, unit): &(usize, &tgsim::Unit)| {
        let marked = minimap.radar.contains(&unit.template);
        marked && unit.alive() && (revealed || fog.shows_unit(*u))
    };
    for (u, unit) in sim.units.iter().enumerate().filter(shown) {
        let organization = &sim.organizations[unit.organization];
        let owner = organization.owner;
        let side = sim.sides.player(owner).map(|p| p.independent);
        let stands = local.map(|p| sim.sides.relation(owner, p));
        let icon = minimap.icons.contains_key(&unit.template);
        let Some(grey) = mark(side, stands, icon) else {
            continue;
        };
        let own = mine(owner);
        let picked = own && selection.organizations().contains(&unit.organization);
        let rgb = match picked {
            _ if grey => colours.units[Colours::of(Relation::Neutral)],
            true => colours.selected,
            false => colour(&colours.units, owner),
        };
        let warning = (own && !picked && fighting(sim, u)).then_some(colours.under_siege);
        if picked {
            last_picked = Some(tgsim::Piece::Organization(unit.organization));
        }
        let look = look(&unit.template, unit.facing, false);
        let rank = rank(&unit.template, stands, picked, false);
        painter.mark(
            &mut picture,
            unit.position,
            &look,
            Ink { rgb, warning },
            rank,
        );
    }
    // Over the rest, just short of the icon's own colours.
    let shown = last_picked.and_then(|piece| destination(sim, piece));
    let icon = |rally| match rally {
        true => minimap.rallypoint.as_ref(),
        false => minimap.waypoint.as_ref(),
    };
    if let Some((icon, at)) = shown.and_then(|(rally, at)| Some((icon(rally)?, at))) {
        let ink = Ink {
            rgb: DESTINATION,
            warning: None,
        };
        painter.icon(&mut picture, icon, at, ink, u8::MAX);
    }
    picture
}

/// What a destination's icon is tinted by (`minimap#destination-colours`).
const DESTINATION: [u8; 3] = [254, 255, 255];

/// Where a selected thing is headed, if anywhere: a building's rally
/// point (`true`), or the place or thing its regiment's current order is
/// aimed at (`false`), followed wherever it is until it's gone.
fn destination(sim: &tgsim::World, piece: tgsim::Piece) -> Option<(bool, [f32; 2])> {
    let r = match piece {
        tgsim::Piece::Building(b) => return sim.buildings[b].rally.map(|at| (true, at)),
        tgsim::Piece::Organization(r) => r,
    };
    let at = match sim.heading(r)? {
        tgsim::Aimed::Place(at) => at,
        tgsim::Aimed::Thing(tgsim::Piece::Organization(o)) => {
            if sim.destroyed(o) {
                return None;
            }
            sim.centre(o)
        }
        tgsim::Aimed::Thing(tgsim::Piece::Building(b)) => {
            let building = &sim.buildings[b];
            if building.gone() {
                return None;
            }
            building.position
        }
    };
    Some((false, at))
}

/// Draws marks into a picture of the map.
struct Painter<'a> {
    icons: &'a HashMap<Id, Icon>,
    /// What footprints and squares are edged in.
    border: [u8; 3],
    /// A unit's square's side, in pixels.
    point: i32,
    /// The picture's pixels per world unit, across and down.
    scale: Vec2,
}

impl Painter<'_> {
    /// An icon centred on a world position, tinted by its colour, or a
    /// silhouette in pure white.
    fn icon(&self, picture: &mut Picture, icon: &Icon, at: [f32; 2], ink: Ink, rank: u8) {
        let flat = ink.rgb == [255; 3];
        for (x, y, [r, g, b, a]) in icon.texels(Vec2::from(at) * self.scale) {
            if a == 0 {
                continue;
            }
            let paint = |rgb| match flat {
                true => rgb,
                false => tint([r, g, b], rgb),
            };
            let i = picture.take(x, y, paint(ink.rgb), rank);
            if let (Some(i), Some(warning)) = (i, ink.warning) {
                picture.blinking.push((i, paint(ink.rgb), paint(warning)));
            }
        }
    }

    /// A thing's mark at a world position, in its look, colour and rank.
    fn mark(&self, picture: &mut Picture, at: [f32; 2], form: &Form, ink: Ink, rank: u8) {
        let centre = Vec2::from(at) * self.scale;
        let border = self.border;
        let won = |picture: &mut Picture, x, y, rgb, warning: Option<[u8; 3]>| {
            let i = picture.take(x, y, rgb, rank);
            if let (Some(i), Some(warning)) = (i, warning) {
                picture.blinking.push((i, rgb, warning));
            }
        };
        match form {
            Form::Icon(template) => {
                if let Some(icon) = self.icons.get(template) {
                    self.icon(picture, icon, at, ink, rank);
                }
            }
            Form::Footprint(shape, facing) => {
                let rows = footprint(centre, self.scale, *shape, *facing);
                for &(y, first, last) in &rows {
                    for x in first..=last {
                        won(picture, x, y, ink.rgb, ink.warning);
                    }
                }
                let mut edge = |x, y| picture.edge(x, y, border, ink.rgb, rank, 2);
                for &(y, first, last) in &rows {
                    for x in first..=last {
                        edge(x, y - 1);
                        edge(x, y + 1);
                    }
                    for dy in -1..=1 {
                        edge(first - 1, y + dy);
                        edge(last + 1, y + dy);
                    }
                }
            }
            Form::Square => {
                // From one pixel up and left of the thing's.
                let n = self.point;
                let [x0, y0] = [centre.x.floor() as i32 - 1, centre.y.floor() as i32 - 1];
                for y in y0..y0 + n {
                    for x in x0..x0 + n {
                        won(picture, x, y, ink.rgb, ink.warning);
                    }
                }
                for y in y0 - 1..=y0 + n {
                    for x in x0 - 1..=x0 + n {
                        let inside = (x0..x0 + n).contains(&x) && (y0..y0 + n).contains(&y);
                        if !inside {
                            picture.edge(x, y, border, ink.rgb, rank, 1);
                        }
                    }
                }
            }
        }
    }
}

/// The pixels a footprint fills, as each row's y and its first and last
/// x, for a shape centred on a point of the picture and turned to a facing
/// (`minimap#footprint-fill`).
fn footprint(centre: Vec2, scale: Vec2, shape: Shape, facing: [f32; 2]) -> Vec<(i32, i32, i32)> {
    let along = Vec2::from(facing).normalize_or(Vec2::Y);
    let across = Vec2::new(along.y, -along.x);
    let (half, round) = match shape {
        Shape::Rect { width, height } => (Vec2::new(width, height) / 2.0, None),
        Shape::Circle { radius } => (Vec2::splat(radius), Some(radius)),
        Shape::Point => (Vec2::ZERO, Some(0.0)),
    };
    let half = half * scale;
    let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
        .map(|[a, b]| centre + across * half.x * a + along * half.y * b);
    let ys = corners.map(|c| c.y);
    let (mut lo, mut hi) = (
        ys.into_iter().fold(f32::MAX, f32::min),
        ys.into_iter().fold(f32::MIN, f32::max),
    );
    // A round shape's square is taken only within the circle's own box,
    // and a pixel beyond its sides.
    let mut reach = None;
    if let Some(radius) = round {
        let r = radius * scale;
        (lo, hi) = (centre.y - r.y, centre.y + r.y);
        reach = Some(centre.x - r.x - 1.0..=centre.x + r.x + 1.0);
    }
    let mut ys = Vec::new();
    match hi - lo < 1.0 {
        true => ys.push((lo + hi) / 2.0),
        false => {
            let mut y = lo;
            while y < hi {
                ys.push(y);
                y += 1.0;
            }
        }
    }
    let mut rows = Vec::new();
    for y in ys {
        let mut xs = Vec::new();
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            if a.y == b.y || y < a.y.min(b.y) || y > a.y.max(b.y) {
                continue;
            }
            let x = a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y);
            if reach.as_ref().is_none_or(|r| r.contains(&x)) {
                xs.push(x);
            }
        }
        if xs.len() < 2 {
            continue;
        }
        let left = xs.iter().copied().fold(f32::MAX, f32::min);
        let right = xs.iter().copied().fold(f32::MIN, f32::max);
        let (mut x, mut last) = (left, None);
        while x < right {
            last = Some(x.floor() as i32);
            x += 1.0;
        }
        if let Some(last) = last {
            rows.push((y.floor() as i32, left.floor() as i32, last));
        }
    }
    rows
}

/// The marks as they show now: blips over them, then what's blinking for
/// trouble over those (`minimap#blinking-unranked`).
fn blinking(minimap: &Minimap, warn: bool) -> Vec<Option<[u8; 3]>> {
    blinking_over(&minimap.marks, &minimap.blips, minimap.size, warn)
}

fn blinking_over(
    marks: &Picture,
    blips: &[Blinking],
    size: f32,
    warn: bool,
) -> Vec<Option<[u8; 3]>> {
    let mut rgb = marks.rgb.clone();
    let scale = Vec2::new(marks.width as f32, marks.height as f32) / size;
    // The newest on top.
    for blip in blips.iter().filter(|b| !b.waiting) {
        let look = &blip.look;
        let colour = if warn { look.from } else { look.to };
        for (x, y, [r, g, b, a]) in look.icon.texels(Vec2::from(blip.at) * scale) {
            if let (true, Some(i)) = (a > 127, marks.index(x, y)) {
                rgb[i] = Some(tint([r, g, b], colour));
            }
        }
    }
    for &(i, calm, warning) in &marks.blinking {
        rgb[i] = Some(if warn { warning } else { calm });
    }
    rgb
}

/// Whether a thing is marked, given whether its side is independent
/// (`None` for nobody's), how that side stands toward the viewer (`None`
/// with no viewer) and whether it has an icon; if so, whether in the
/// neutral grey rather than by how its side stands. An independent side's
/// things are left out where it stands neutral, and grey unless it's an
/// ally; nobody's show only by an icon.
fn mark(side: Option<bool>, stands: Option<Relation>, icon: bool) -> Option<bool> {
    match side {
        None => icon.then_some(true),
        Some(true) if !icon && stands == Some(Relation::Neutral) => None,
        Some(independent) => Some(independent && stands != Some(Relation::Ally)),
    }
}

/// Whether the unit at `u` is in a fight, which its mark blinks for: its
/// regiment's engagement or its own target, or a siege.
fn fighting(sim: &tgsim::World, u: usize) -> bool {
    let unit = &sim.units[u];
    let organization = &sim.organizations[unit.organization];
    !organization.engaged.is_empty() || sim.unit_engaged(u) || unit.besieged.is_some()
}

/// A texel's colour times a mark's, channel by channel, out of 256.
fn tint(texel: [u8; 3], rgb: [u8; 3]) -> [u8; 3] {
    [0, 1, 2].map(|i| (texel[i] as u32 * rgb[i] as u32 / 256) as u8)
}

/// Where the corners of the camera's view meet the ground, taken as flat
/// at the height it looks at, clockwise from the top left. Corners looking
/// above the horizon are cut off a long way out.
fn view_corners(
    camera: &Camera,
    transform: &GlobalTransform,
    height: f32,
) -> Option<[[f32; 2]; 4]> {
    const FAR: f32 = 2000.0;
    let Rect { min, max } = camera.logical_viewport_rect()?;
    let screen = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
    let mut out = [[0.0; 2]; 4];
    for (corner, out) in screen.into_iter().zip(&mut out) {
        let ray = camera.viewport_to_world(transform, corner).ok()?;
        let t = match ray.direction.y < -1e-4 {
            true => ((height - ray.origin.y) / ray.direction.y).min(FAR),
            false => FAR,
        };
        let p = ray.get_point(t);
        *out = map_point(p);
    }
    Some(out)
}

/// The image's pixels, to draw on.
struct Canvas<'a>(&'a mut [u8]);

impl Canvas<'_> {
    fn set(&mut self, x: i32, y: i32, [r, g, b]: [u8; 3]) {
        let n = PIXELS as i32;
        if (0..n).contains(&x) && (0..n).contains(&y) {
            let at = (y * n + x) as usize * 4;
            self.0[at..at + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }

    /// A line two pixels thick, clipped to the image.
    fn line(&mut self, a: Vec2, b: Vec2, rgb: [u8; 3]) {
        let Some((a, b)) = clip(a, b, PIXELS as f32) else {
            return;
        };
        let steps = (b - a).abs().max_element().ceil().max(1.0) as i32;
        for i in 0..=steps {
            let p = a.lerp(b, i as f32 / steps as f32);
            let (x, y) = (p.x.floor() as i32, p.y.floor() as i32);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                self.set(x + dx, y + dy, rgb);
            }
        }
    }
}

/// The part of a line inside a square from 0 to `n` each way, if any.
fn clip(a: Vec2, b: Vec2, n: f32) -> Option<(Vec2, Vec2)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-d.x, a.x), (d.x, n - a.x), (-d.y, a.y), (d.y, n - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let r = q / p;
        if p < 0.0 {
            t0 = t0.max(r);
        } else {
            t1 = t1.min(r);
        }
    }
    (t0 <= t1).then(|| (a + d * t0, a + d * t1))
}

/// Whether the pointer is off the minimap's disc, so clicks go to the map.
pub fn pointer_away(views: Query<&RelativeCursorPosition, With<MinimapView>>) -> bool {
    on_disc(over(&views)).is_none()
}

/// Where the pointer is across the minimap's node, -0.5 to 0.5 from its
/// centre each way.
fn over(views: &Query<&RelativeCursorPosition, With<MinimapView>>) -> Option<Vec2> {
    views
        .iter()
        .find_map(|v| v.cursor_over.then_some(v.normalized?))
}

/// The point across the node, if it's on the disc rather than in the
/// node's corners.
fn on_disc(over: Option<Vec2>) -> Option<Vec2> {
    over.filter(|p| p.length() <= 0.5)
}

/// The world position at a point across the minimap's node, if it's on the
/// diamond.
fn on_map(size: f32, p: Vec2) -> Option<[f32; 2]> {
    let [x, y] = from_image(size, p + 0.5);
    let on = |v: f32| (0.0..=size).contains(&v);
    (on(x) && on(y)).then_some([x, y])
}

/// Where the pointer is on the minimap.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spot {
    /// Off the disc, so on whatever's behind it.
    Off,
    /// On the disc, but off the diamond the map is drawn in.
    OffMap,
    /// On the map, at this world position.
    At([f32; 2]),
}

fn spot(size: f32, over: Option<Vec2>) -> Spot {
    match on_disc(over) {
        None => Spot::Off,
        Some(p) => on_map(size, p).map_or(Spot::OffMap, Spot::At),
    }
}

impl Minimap {
    /// The props it marks, such as objective markers, by index into the
    /// sim's: each it has an icon for and has seen, as it last drew them.
    pub(crate) fn marked_props<'a>(
        &'a self,
        sim: &'a tgsim::World,
    ) -> impl Iterator<Item = usize> + 'a {
        (self.seen_props.iter().enumerate())
            .filter(|&(p, &seen)| seen && sim.props.get(p).is_some_and(|o| self.marks_prop(o)))
            .map(|(p, _)| p)
    }

    /// Whether it marks `prop`, once seen: one with an icon that's on
    /// the radar, still on the map.
    fn marks_prop(&self, prop: &tgsim::Prop) -> bool {
        !prop.gone && self.icons.contains_key(&prop.template) && self.radar.contains(&prop.template)
    }

    /// Notes each prop it marks that's in sight now, every frame rather
    /// than as the marks are redrawn, so one only glimpsed is kept.
    fn see_props(&mut self, sim: &tgsim::World, fog: &crate::fog::Fog) {
        self.seen_props.resize(sim.props.len(), false);
        for (p, prop) in sim.props.iter().enumerate() {
            let seen = self.revealed || fog.at(prop.position) == tgsim::Seen::Visible;
            if seen && self.marks_prop(prop) {
                self.seen_props[p] = true;
            }
        }
    }

    /// The map drawn as it's shown, for a node to show it in.
    pub fn view(&self) -> impl Bundle {
        (
            MinimapView,
            crate::ui::OfMap,
            RelativeCursorPosition::default(),
            ImageNode::new(self.image.clone()),
        )
    }

    pub fn spot(&self, views: &Query<&RelativeCursorPosition, With<MinimapView>>) -> Spot {
        spot(self.size, over(views))
    }

    /// Where `at` on the map falls across the minimap's node, -0.5 to 0.5
    /// from its centre each way.
    pub(crate) fn across(&self, at: [f32; 2]) -> Vec2 {
        to_image(self.size, at) - 0.5
    }

    /// How far from a click on the minimap a unit may be and still be
    /// clicked, in world units: a little past the edge of its mark.
    pub fn reach(&self) -> f32 {
        const PIXELS_AWAY: f32 = 6.0;
        // The diamond's diagonals span the image, so its sides are the
        // image's width over root two.
        PIXELS_AWAY * self.size * std::f32::consts::SQRT_2 / PIXELS as f32
    }
}

/// Clicking or dragging on the diamond centres the camera there, while no
/// order or special operation is aimed for the click to give.
pub fn steer(
    buttons: Res<ButtonInput<MouseButton>>,
    mut dragging: Local<bool>,
    minimap: Res<Minimap>,
    loaded: Res<Loaded>,
    (page, armed): (Res<crate::actions::Page>, Res<crate::special_ops::Armed>),
    views: Query<&RelativeCursorPosition, With<MinimapView>>,
    mut cameras: Query<&mut RtsCamera>,
) {
    let over = over(&views);
    // Only a press that starts on the minimap drags across it.
    if buttons.just_pressed(MouseButton::Left) {
        *dragging = on_disc(over).is_some() && !crate::actions::aiming(page) && armed.0.is_none();
    }
    if !buttons.pressed(MouseButton::Left) {
        *dragging = false;
    }
    let (true, Some(p)) = (*dragging, over) else {
        return;
    };
    let Some([x, y]) = on_map(minimap.size, p) else {
        return;
    };
    for mut cam in &mut cameras {
        cam.send_to(world(x, y, loaded.map.ground.height_at([x, y])));
    }
}

/// How big a [saved picture](save_picture)'s map is, in pixels each way, and the margin its
/// labels take above and left of it.
const PICTURE_MAP: usize = 512;
const PICTURE_MARGIN: usize = 36;

/// The minimap as last drawn, turned so the map's x runs right and its y
/// up, which turns the player's minimap without mirroring it, under a grid every `step` metres labelled along the top and left,
/// for one that reads a picture to tell where things are in the
/// coordinates orders take. Its pixels are RGBA, `side` each way.
struct Turned {
    side: usize,
    pixels: Vec<u8>,
    step: f32,
}

/// Saves the minimap [as a picture](Turned) to a PNG file, answering with
/// its grid's step.
pub(crate) fn save_picture(world: &World, file: &std::path::Path) -> Result<f32, String> {
    let minimap = (world.get_resource::<Minimap>()).ok_or("the match has no minimap")?;
    let image = world.resource::<Assets<Image>>().get(&minimap.image);
    let drawn = (image.and_then(|i| i.data.as_ref())).ok_or("the minimap isn't drawn")?;
    let turned = turned(drawn, minimap.size);
    let side = turned.side as u32;
    let image = Image::new(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        turned.pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    tgrender::shot::save(&image, file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(turned.step)
}

/// `drawn`, the minimap's pixels, as a [`Turned`] picture of a map `size` metres
/// across.
fn turned(drawn: &[u8], size: f32) -> Turned {
    let side = PICTURE_MARGIN + PICTURE_MAP;
    let mut pixels = vec![0; side * side * 4];
    for px in pixels.chunks_mut(4) {
        px[3] = 255;
    }
    let metres = |i: usize| (i as f32 + 0.5) / PICTURE_MAP as f32 * size;
    for j in 0..PICTURE_MAP {
        for i in 0..PICTURE_MAP {
            let from = to_px(size, [metres(i), size - metres(j)]);
            let (x, y) = (from.x as usize, from.y as usize);
            if x >= PIXELS || y >= PIXELS {
                continue;
            }
            let from = (y * PIXELS + x) * 4;
            let to = ((PICTURE_MARGIN + j) * side + PICTURE_MARGIN + i) * 4;
            pixels[to..to + 3].copy_from_slice(&drawn[from..from + 3]);
        }
    }
    let step = grid_step(size);
    let mut at = 0.0;
    while at < size {
        let p = PICTURE_MARGIN + (at / size * PICTURE_MAP as f32) as usize;
        let q = (side - 1).saturating_sub(p - PICTURE_MARGIN);
        for k in PICTURE_MARGIN..side {
            for (x, y) in [(p, k), (k, q)] {
                let i = (y * side + x) * 4;
                // Lightened, so the map shows through.
                for c in &mut pixels[i..i + 3] {
                    *c = (*c as u16 + 255).div_ceil(2) as u8;
                }
            }
        }
        let label = format!("{at:.0}");
        write(&mut pixels, side, p + 2, 4, &label);
        write(&mut pixels, side, 1, q.saturating_sub(12), &label);
        at += step;
    }
    Turned { side, pixels, step }
}

/// A round number of metres between grid lines, giving the map about eight.
fn grid_step(size: f32) -> f32 {
    let rough = size / 8.0;
    let ten = 10f32.powf(rough.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * ten);
    step.min_by(|a, b| (a - rough).abs().total_cmp(&(b - rough).abs()))
        .unwrap_or(rough)
}

/// Writes digits in white, two pixels to each of a 3x5 font's dots, from
/// `x`, `y` at their top left.
fn write(pixels: &mut [u8], side: usize, x: usize, y: usize, digits: &str) {
    const FONT: [u16; 10] = [
        0o75557, 0o22222, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111, 0o75757, 0o75717,
    ];
    for (n, d) in digits.bytes().filter(u8::is_ascii_digit).enumerate() {
        let dots = FONT[(d - b'0') as usize];
        for row in 0..5 {
            for col in 0..3 {
                if dots >> ((4 - row) * 3 + (2 - col)) & 1 == 0 {
                    continue;
                }
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (px, py) = (x + n * 8 + col * 2 + dx, y + row * 2 + dy);
                    if px < side && py < side {
                        let i = (py * side + px) * 4;
                        pixels[i..i + 4].copy_from_slice(&[255; 4]);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_picture_turns_the_map_upright_under_a_labelled_grid() {
        assert_eq!(super::grid_step(1024.0), 100.0);
        assert_eq!(super::grid_step(300.0), 50.0);
        // The drawn diamond, red where the world's x is small.
        let size = 400.0;
        let mut drawn = vec![0u8; super::PIXELS * super::PIXELS * 4];
        for y in 0..super::PIXELS {
            for x in 0..super::PIXELS {
                let [wx, _] = super::from_image(
                    size,
                    Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / super::PIXELS as f32,
                );
                if wx < 100.0 {
                    drawn[(y * super::PIXELS + x) * 4] = 200;
                }
            }
        }
        let turned = super::turned(&drawn, size);
        let at = |i: usize, j: usize| {
            let side = turned.side;
            let p = ((super::PICTURE_MARGIN + j) * side + super::PICTURE_MARGIN + i) * 4;
            turned.pixels[p]
        };
        // Left of x 100 is red, top to bottom, and right of it isn't.
        assert_eq!((at(60, 30), at(60, 480)), (200, 200));
        assert_eq!((at(200, 30), at(200, 480)), (0, 0));
        assert_eq!(turned.step, 50.0);
        // The grid line at y 50, counting up from the bottom, lightens
        // what's under it.
        assert_eq!(at(200, 511 - 64), 128);
        // Not mirrored: the minimap's left corner, world (0, 0), is the
        // picture's bottom left, and its top corner, (0, size), its top left.
        assert_eq!(super::to_px(size, [0.0, 0.0]).x, 0.0);
        assert!(super::to_px(size, [0.0, size]).y < 1.0);
    }

    use super::*;

    #[test]
    fn corners() {
        let at = |p| to_image(10.0, p);
        assert_eq!(at([0.0, 10.0]), Vec2::new(0.5, 0.0));
        assert_eq!(at([10.0, 10.0]), Vec2::new(1.0, 0.5));
        assert_eq!(at([10.0, 0.0]), Vec2::new(0.5, 1.0));
        assert_eq!(at([0.0, 0.0]), Vec2::new(0.0, 0.5));
        assert_eq!(from_image(10.0, Vec2::new(0.75, 0.25)), [5.0, 10.0]);
    }

    #[test]
    fn spots() {
        let at = |x, y| spot(10.0, Some(Vec2::new(x, y)));
        assert_eq!(at(0.0, 0.0), Spot::At([5.0, 5.0]));
        assert_eq!(at(0.25, -0.25), Spot::At([5.0, 10.0]));
        // The disc's edge between two of the diamond's corners.
        assert_eq!(at(0.35, 0.35), Spot::OffMap);
        // The node's corner, outside the disc.
        assert_eq!(at(0.45, 0.45), Spot::Off);
        assert_eq!(spot(10.0, None), Spot::Off);
        // A place on the map is found where it falls across the node.
        let back = |p: [f32; 2]| spot(10.0, Some(to_image(10.0, p) - 0.5));
        assert_eq!(back([3.0, 7.0]), Spot::At([3.0, 7.0]));
        assert_eq!(back([10.0, 0.0]), Spot::At([10.0, 0.0]));
    }

    #[test]
    fn blips_blink_from_the_next_redraw_for_their_count() {
        let look = |blinks| Look {
            icon: Icon {
                width: 1,
                height: 1,
                rgba: Arc::from([255; 4].as_slice()),
            },
            centred: false,
            from: [255, 255, 0],
            to: [255; 3],
            blinks,
        };
        let mut blips = vec![Blinking::new(&look(3), [0.0; 2])];
        blips.push(Blinking::new(&look(0), [0.0; 2]));
        assert!(blips.iter().all(|b| b.waiting));
        let mut shown = 0;
        while !blips.is_empty() {
            blink(&mut blips);
            shown += blips.len();
        }
        assert_eq!(shown, 3);
    }

    #[test]
    fn layers_redraw_on_their_own_clocks() {
        let mut clock = Clock::new(1.0);
        assert!(clock.due(0.25));
        assert!(!clock.due(0.5));
        assert!(clock.first_half(0.5));
        assert!(!clock.first_half(1.0));
        assert!(!clock.due(1.2));
        assert!(clock.due(1.3));
        assert!(clock.first_half(1.7));
        assert!(!clock.first_half(1.8));
        assert!(clock.due(5.0));
        assert!(!clock.due(5.9));
    }

    #[test]
    fn a_period_of_nothing_still_blinks() {
        let mut clock = Clock::new(0.0);
        assert!(clock.due(1.0));
        assert!(clock.first_half(1.0));
    }

    #[test]
    fn units_blink_in_their_regiments_fight_or_their_own() {
        let mut sim = crate::orders::testing::fresh();
        assert!(!fighting(&sim, 0));
        // A target of its own, outside any engagement of its regiment's.
        sim.units[0].target = Some(tgsim::Target::Unit(1));
        assert!(sim.organizations[0].engaged.is_empty());
        assert!(fighting(&sim, 0));
        sim.units[0].target = None;
        sim.organizations[0]
            .engaged
            .push(tgsim::Piece::Organization(1));
        assert!(fighting(&sim, 0));
    }

    #[test]
    fn independents_are_marked_grey_unless_neutral() {
        use Relation::*;
        // A Civilian side at war with the viewer: its HQs and its sheds.
        assert_eq!(mark(Some(true), Some(Enemy), true), Some(true));
        assert_eq!(mark(Some(true), Some(Enemy), false), Some(true));
        // A neutral one: only what has an icon.
        assert_eq!(mark(Some(true), Some(Neutral), false), None);
        assert_eq!(mark(Some(true), Some(Neutral), true), Some(true));
        // Sides that aren't independent, neutral ones included.
        assert_eq!(mark(Some(false), Some(Neutral), false), Some(false));
        assert_eq!(mark(Some(false), Some(Enemy), false), Some(false));
        // An independent ally keeps the ally's colour.
        assert_eq!(mark(Some(true), Some(Ally), false), Some(false));
        // Nobody's, only by an icon.
        assert_eq!(mark(None, Some(Neutral), false), None);
        assert_eq!(mark(None, Some(Neutral), true), Some(true));
    }

    /// A painter at a pixel to a world unit, with these icons.
    fn painter(icons: &HashMap<Id, Icon>) -> Painter<'_> {
        Painter {
            icons,
            border: [0; 3],
            point: 2,
            scale: Vec2::ONE,
        }
    }

    const RED: [u8; 3] = [200, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 200];

    fn ink(rgb: [u8; 3]) -> Ink {
        Ink { rgb, warning: None }
    }

    /// The picture's rows, `.` for nothing, `#` for the border, `r` and
    /// `b` for red and blue.
    fn rows(picture: &Picture) -> Vec<String> {
        (0..picture.height)
            .map(|y| {
                (0..picture.width)
                    .map(|x| match picture.rgb[y * picture.width + x] {
                        None => '.',
                        Some([0, 0, 0]) => '#',
                        Some(RED) => 'r',
                        Some(BLUE) => 'b',
                        Some(_) => '?',
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn stock_ranks() {
        use Relation::*;
        let ranks = Ranks::load(None);
        let unit = |stands, picked| ranks.of(1, stands, picked, false);
        assert_eq!(
            [Neutral, Ally, Itself, Enemy].map(|r| unit(Some(r), false)),
            [1, 2, 3, 4]
        );
        assert_eq!(unit(Some(Itself), true), 30);
        assert_eq!(ranks.of(1, Some(Enemy), false, true), 8);
        // A Corps HQ's icon, own, selected and an enemy's.
        assert_eq!(ranks.of(ranks.icon, Some(Itself), false, true), 12);
        assert_eq!(ranks.of(ranks.icon, Some(Itself), true, true), 120);
        assert_eq!(ranks.of(ranks.icon, Some(Enemy), false, true), 16);
        // Kept in a byte.
        assert_eq!(ranks.of(100, Some(Enemy), false, false), 144);
    }

    #[test]
    fn units_are_edged_squares_up_and_left_of_their_pixel() {
        let icons = HashMap::new();
        let mut picture = Picture::new([6, 6]);
        painter(&icons).mark(&mut picture, [3.5, 3.5], &Form::Square, ink(RED), 1);
        assert_eq!(
            rows(&picture),
            ["......", ".####.", ".#rr#.", ".#rr#.", ".####.", "......"]
        );
    }

    #[test]
    fn small_footprints_fill_a_pixel_in_a_ring() {
        let icons = HashMap::new();
        let mut picture = Picture::new([5, 5]);
        let form = Form::Footprint(Shape::Circle { radius: 0.3 }, [0.0, 1.0]);
        painter(&icons).mark(&mut picture, [2.5, 2.5], &form, ink(RED), 2);
        assert_eq!(
            rows(&picture),
            [".....", ".###.", ".#r#.", ".###.", "....."]
        );
    }

    #[test]
    fn footprints_fill_their_turned_rectangle() {
        // Square to the map, a 3 by 2 rectangle fills its first row whole.
        let rows = footprint(
            Vec2::new(5.0, 5.0),
            Vec2::ONE,
            Shape::Rect {
                width: 3.0,
                height: 2.0,
            },
            [0.0, 1.0],
        );
        assert_eq!(rows, [(4, 3, 5), (5, 3, 5)]);
        // Turned a quarter, it lies the other way.
        let turned = footprint(
            Vec2::new(5.0, 5.0),
            Vec2::ONE,
            Shape::Rect {
                width: 3.0,
                height: 2.0,
            },
            [1.0, 0.0],
        );
        assert_eq!(turned, [(3, 4, 5), (4, 4, 5), (5, 4, 5)]);
        // Turned an eighth, the first row meets only the lowest corner.
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        let diamond = footprint(
            Vec2::new(5.0, 5.0),
            Vec2::ONE,
            Shape::Rect {
                width: 2.0,
                height: 2.0,
            },
            [diagonal, diagonal],
        );
        assert!(diamond.iter().all(|&(y, ..)| y > 3));
        assert_eq!(diamond.len(), 2);
    }

    #[test]
    fn higher_ranks_win_and_equals_keep_the_first() {
        let icons = HashMap::new();
        let painter = painter(&icons);
        let mut picture = Picture::new([6, 6]);
        painter.mark(&mut picture, [2.5, 2.5], &Form::Square, ink(RED), 3);
        painter.mark(&mut picture, [3.5, 3.5], &Form::Square, ink(BLUE), 3);
        assert_eq!(
            rows(&picture),
            ["####..", "#rr##.", "#rrb#.", "##bb#.", ".####.", "......"]
        );
        // A higher one's edge covers a lower mark.
        let mut picture = Picture::new([6, 6]);
        painter.mark(&mut picture, [2.5, 2.5], &Form::Square, ink(RED), 3);
        painter.mark(&mut picture, [3.5, 3.5], &Form::Square, ink(BLUE), 4);
        assert_eq!(
            rows(&picture),
            ["####..", "#####.", "##bb#.", "##bb#.", ".####.", "......"]
        );
        // A lower one's edge doesn't cover a higher mark, nor one of its
        // own colour.
        let mut picture = Picture::new([6, 6]);
        painter.mark(&mut picture, [2.5, 2.5], &Form::Square, ink(RED), 3);
        painter.mark(&mut picture, [3.5, 3.5], &Form::Square, ink(RED), 1);
        assert_eq!(
            rows(&picture),
            ["####..", "#rr##.", "#rrr#.", "##rr#.", ".####.", "......"]
        );
    }

    #[test]
    fn icons_are_tinted_and_white_ones_flat() {
        // A white texel, a black one and a clear one, along the map's x.
        let icon = Icon {
            width: 3,
            height: 1,
            rgba: Arc::from([255, 255, 255, 255, 0, 0, 0, 255, 9, 9, 9, 0].as_slice()),
        };
        let icons = HashMap::from([(Id::from("hq"), icon)]);
        let form = Form::Icon(Id::from("hq"));
        let mut picture = Picture::new([4, 1]);
        painter(&icons).mark(&mut picture, [1.5, 0.5], &form, ink([0, 255, 0]), 2);
        assert_eq!(picture.rgb, [Some([0, 254, 0]), Some([0; 3]), None, None]);
        let mut picture = Picture::new([4, 1]);
        painter(&icons).mark(&mut picture, [1.5, 0.5], &form, ink([255; 3]), 2);
        assert_eq!(picture.rgb[..2], [Some([255; 3]); 2]);
    }

    #[test]
    fn a_regiments_destination_is_where_its_order_is_taking_it() {
        let mut sim = crate::orders::testing::fresh();
        let regiment = tgsim::Piece::Organization(0);
        assert_eq!(destination(&sim, regiment), None);
        let order = tgsim::Command::Move {
            organization: 0,
            to: [30.0, 40.0],
            facing: None,
        };
        sim.apply(sim.organizations[0].owner, order).unwrap();
        assert_eq!(destination(&sim, regiment), Some((false, [30.0, 40.0])));
    }

    #[test]
    fn destinations_cover_every_mark_just_short_of_their_own_colours() {
        let icons = HashMap::new();
        let painter = painter(&icons);
        let mut picture = Picture::new([4, 4]);
        painter.mark(&mut picture, [1.5, 1.5], &Form::Square, ink(RED), 120);
        let icon = Icon {
            width: 1,
            height: 1,
            rgba: Arc::from([255, 128, 0, 255].as_slice()),
        };
        let ink = Ink {
            rgb: DESTINATION,
            warning: None,
        };
        painter.icon(&mut picture, &icon, [1.5, 1.5], ink, u8::MAX);
        assert_eq!(
            picture.rgb[picture.index(1, 1).unwrap()],
            Some([253, 127, 0])
        );
    }

    #[test]
    fn blinking_goes_over_later_marks_and_blips() {
        let icons = HashMap::new();
        let painter = painter(&icons);
        let mut picture = Picture::new([6, 6]);
        let fought = Ink {
            rgb: RED,
            warning: Some([255, 0, 0]),
        };
        painter.mark(&mut picture, [2.5, 2.5], &Form::Square, fought, 3);
        painter.mark(&mut picture, [2.5, 2.5], &Form::Square, ink(BLUE), 30);
        let at = picture.index(1, 1).unwrap();
        assert_eq!(picture.rgb[at], Some(BLUE));
        let blip = Blinking {
            look: Look {
                icon: Icon {
                    width: 2,
                    height: 1,
                    rgba: Arc::from([255, 255, 255, 255, 255, 255, 255, 100].as_slice()),
                },
                centred: false,
                from: [0, 0, 255],
                to: [255; 3],
                blinks: 1,
            },
            at: [4.0, 3.5],
            left: 1,
            waiting: false,
        };
        let shown = blinking_over(&picture, std::slice::from_ref(&blip), 6.0, true);
        assert_eq!(shown[at], Some([255, 0, 0]));
        // The blip's opaque texel; its faint one leaves the mark.
        assert_eq!(shown[picture.index(3, 3).unwrap()], Some([0, 0, 254]));
        assert_eq!(shown[picture.index(4, 3).unwrap()], None);
        let shown = blinking_over(&picture, std::slice::from_ref(&blip), 6.0, false);
        assert_eq!(shown[at], Some(RED));
    }

    #[test]
    fn clipping() {
        let (a, b) = clip(Vec2::new(-10.0, 5.0), Vec2::new(20.0, 5.0), 10.0).unwrap();
        assert_eq!((a, b), (Vec2::new(0.0, 5.0), Vec2::new(10.0, 5.0)));
        assert!(clip(Vec2::new(-10.0, -1.0), Vec2::new(20.0, -1.0), 10.0).is_none());
    }
}
