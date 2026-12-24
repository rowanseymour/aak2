//! What arrives with the things put in place of random things at match
//! start: what creating each draws, the scenery it clears and the ground
//! it paints, and the town a city centre builds round itself.

use std::collections::{HashMap, HashSet};

use tgck::map::{HeightMap, Terrain, Thing};
use tgdata::{BaseTerrain, Body, GameData, Id, Placing, Town, TownObject, Variation};

use crate::generator::{Numbers, pick_aspect};
use crate::levelling::{Easing, Grid};
use crate::{Bodies, Domain, Ground, Obstacle, Pathing, Tile, buildings, pathing};

/// How deep layouts may nest, against data whose layouts create
/// themselves.
const DEEPEST: usize = 4;

/// What the data says of arriving things.
pub(crate) struct Towns {
    towns: HashMap<Id, Town>,
    name_lists: HashMap<Id, Vec<String>>,
    structures: HashSet<Id>,
    base: HashMap<Id, BaseTerrain>,
    placings: HashMap<Id, Placing>,
    padding: f32,
}

impl Towns {
    /// For a map of `biome`.
    pub(crate) fn new(game: &GameData, biome: &str) -> Towns {
        Towns {
            towns: game.towns(),
            name_lists: game.name_lists(),
            structures: game.structures(),
            base: game.base_terrains(biome),
            placings: game.placings().into_iter().collect(),
            padding: game.building_padding().unwrap_or(2.0),
        }
    }
}

/// The map things arrive on, as it stands.
pub(crate) struct Arrivals<'a> {
    pub towns: &'a Towns,
    pub bodies: &'a Bodies,
    pub variations: &'a HashMap<Id, Variation>,
    /// Kept to the height map as buildings level it.
    pub ground: &'a mut Ground,
    pub heights: &'a mut HeightMap,
    pub easing: Easing,
    /// Kept to the ground's kinds as it's painted, for what arrives later.
    pub pathing: &'a mut Pathing,
    pub terrain: &'a mut Terrain,
    pub things: &'a mut Vec<Thing>,
    /// The id the next thing created takes.
    pub next: &'a mut u32,
    /// Every blocking thing standing, moving or not.
    pub blockers: Vec<Obstacle>,
    /// Scenery a map's triggers name, which nothing clears.
    pub kept: HashSet<u32>,
    /// The names taken from each name list.
    pub taken: HashMap<Id, HashSet<usize>>,
    /// The name each city centre drew, by centre.
    pub names: HashMap<u32, String>,
    /// The buildings each centre's town gave its city, by centre.
    pub members: HashMap<u32, Vec<u32>>,
    /// Whether any ground was painted or levelled.
    pub changed: bool,
    /// The height the town arriving levels its buildings to: its centre's.
    pub level: f32,
}

impl Arrivals<'_> {
    /// The blocking things among `things`.
    pub(crate) fn blockers(things: &[Thing], bodies: &Bodies) -> Vec<Obstacle> {
        (buildings::standing(things))
            .filter_map(|(t, _)| {
                let shape = crate::body_of(bodies, t)?.blocking?;
                Some(Obstacle::new(
                    crate::units::ground_position(t),
                    crate::units::facing(t),
                    shape,
                ))
            })
            .collect()
    }

    /// Makes the draws creating the thing `id` takes, and builds what it
    /// brings with it where it's standing.
    pub(crate) fn arrive(&mut self, id: u32, standing: bool, numbers: &mut Numbers) {
        let Some(thing) = find(self.things, id) else {
            return;
        };
        let template = crate::template_id(thing);
        let placing = self.towns.placings.get(&template);
        let (_, aspect, scale) = draws(placing, false, numbers);
        if let Some(a) = aspect {
            thing.placement.variation = a as i32;
        }
        thing.placement.scale = scale;
        if !standing {
            return;
        }
        let at = crate::units::ground_position(thing);
        let facing = crate::units::facing(thing);
        let Some((_, owner)) = buildings::standing(self.things).find(|(t, _)| t.head.id == id)
        else {
            return;
        };
        let owner = owner.unwrap_or(0);
        self.level = self.ground.height_at(at);
        if let Some(body) = self.bodies.get(&template) {
            self.settle(&template, body, at, facing);
        }
        self.build(Some(id), &template, at, facing, owner, numbers, 0);
    }

    /// Builds one of `template`'s layouts round it at `at` facing
    /// `facing`, its buildings joining `city`'s where it holds one.
    #[allow(clippy::too_many_arguments)]
    fn build(
        &mut self,
        city: Option<u32>,
        template: &Id,
        at: [f32; 2],
        facing: [f32; 2],
        owner: u32,
        numbers: &mut Numbers,
        depth: usize,
    ) {
        let towns = self.towns;
        let Some(town) = towns.towns.get(template) else {
            return;
        };
        let city = city.filter(|_| town.city);
        if let Some(centre) = city
            && let Some(list) = &town.name_list
        {
            self.name(centre, list, numbers);
        }
        let layout = match town.layouts.len() {
            0 => return,
            1 => 0,
            n => numbers.pick(n),
        };
        if depth >= DEEPEST {
            return;
        }
        for object in &town.layouts[layout] {
            self.create(city, object, at, facing, owner, numbers, depth);
        }
    }

    /// Draws a centre's name from `list`, keeping to those not yet taken.
    fn name(&mut self, centre: u32, list: &Id, numbers: &mut Numbers) {
        let names = self
            .towns
            .name_lists
            .get(list)
            .map_or(&[][..], Vec::as_slice);
        let drawn = numbers.pick(names.len());
        let taken = self.taken.entry(list.clone()).or_default();
        let name = untaken(drawn, names.len(), taken);
        taken.insert(name);
        if let Some(name) = names.get(name).filter(|n| !n.is_empty()) {
            self.names.insert(centre, name.clone());
        }
    }

    /// Creates a layout's `object` relative to what builds it, at `at`
    /// facing `facing`, where it fits.
    #[allow(clippy::too_many_arguments)]
    fn create(
        &mut self,
        city: Option<u32>,
        object: &TownObject,
        at: [f32; 2],
        facing: [f32; 2],
        owner: u32,
        numbers: &mut Numbers,
        depth: usize,
    ) {
        let towns = self.towns;
        let (position, laid) = laid_out(at, facing, object);
        let placing = towns.placings.get(&object.template);
        let (turned, aspect, scale) = draws(placing, true, numbers);
        let facing = turned.unwrap_or(laid);
        let Some(body) = self.bodies.get(&object.template) else {
            return;
        };
        let position = match body.tile_locked {
            true => crate::snap_to_half_tiles(position),
            false => position,
        };
        if !self.fits(body, position, facing) {
            return;
        }
        let id = *self.next;
        *self.next += 1;
        let ownable = placing.is_some_and(|p| p.actor);
        let mut thing = crate::random::created(
            id,
            object.template.as_str(),
            placing,
            if ownable { owner } else { 0 },
            position,
            facing,
            &*self.ground,
            body.water_based,
        );
        thing.placement.variation = aspect.map_or(-1, |a| a as i32);
        thing.placement.scale = scale;
        self.things.push(thing);
        if let Some(shape) = body.blocking {
            self.blockers.push(Obstacle::new(position, facing, shape));
            self.settle(&object.template, body, position, facing);
        }
        if let Some(city) = city
            && towns.structures.contains(&object.template)
        {
            self.members.entry(city).or_default().push(id);
        }
        self.build(
            None,
            &object.template,
            position,
            facing,
            owner,
            numbers,
            depth + 1,
        );
    }

    /// Whether something of `body` fits at `at` facing `facing`, as a
    /// building placed in play does.
    fn fits(&self, body: &Body, at: [f32; 2], facing: [f32; 2]) -> bool {
        let Some(shape) = body.blocking else {
            return self.pathing.on_map(&Obstacle::new(at, facing, body.shape));
        };
        let padded = Obstacle::new(at, facing, shape.padded(self.towns.padding));
        let domain = match body.water_based {
            true => Domain::Naval,
            false => Domain::Land,
        };
        self.pathing.room_for(&padded, domain, &self.blockers)
    }

    /// What a static blocking thing does as it arrives before play: levels
    /// the ground under it, clears the scenery there and paints its base
    /// terrain.
    fn settle(&mut self, template: &Id, body: &Body, at: [f32; 2], facing: [f32; 2]) {
        let Some(shape) = body.blocking.filter(|_| body.fixed) else {
            return;
        };
        let footprint = Obstacle::new(at, facing, shape);
        if body.flatten {
            self.flatten(&footprint);
        }
        let bodies = self.bodies;
        let kept = &self.kept;
        let scenery = [tgck::map::SCENERY, tgck::map::REACTIVE_SCENERY];
        self.things.retain(|t| {
            if kept.contains(&t.head.id) {
                return true;
            }
            let Some(b) = crate::body_of(bodies, t) else {
                return true;
            };
            if !scenery.contains(&t.head.class) || b.blocking.is_some() {
                return true;
            }
            let own = Obstacle::new(
                crate::units::ground_position(t),
                crate::units::facing(t),
                b.shape,
            );
            !footprint.overlaps(&own)
        });
        if let Some(base) = self.towns.base.get(template) {
            let area = Obstacle::new(at, facing, shape.padded(base.padding / 2.0));
            self.paint(&area, &base.variation);
        }
    }

    /// Levels the ground under `footprint` to the arriving town's level.
    fn flatten(&mut self, footprint: &Obstacle) {
        let slopes: Vec<f32> = crate::tile_terrains::tile_variations(self.terrain, self.variations)
            .map(|(_, v)| v.map_or(0.0, |v| v.max_slope))
            .collect();
        let grid = Grid {
            heights: &self.heights.heights,
            water: &self.heights.layer,
            side: self.heights.side,
        };
        let moved = grid.levelled(footprint, self.level, self.easing, |t| slopes[t]);
        for &(v, h) in &moved {
            self.heights.heights[v] = h;
            self.ground.set_base(v, h);
        }
        self.changed |= !moved.is_empty();
    }

    /// Paints `variation` on the tiles whose centres lie within `area`.
    fn paint(&mut self, area: &Obstacle, variation: &Id) {
        let Some(v) = self.variations.get(variation) else {
            return;
        };
        let names = &mut self.terrain.names;
        let index = match names.iter().position(|n| *variation == n.as_str()) {
            Some(i) => i,
            None => {
                names.push(variation.to_string());
                names.len() - 1
            }
        };
        let Ok(index) = u16::try_from(index) else {
            return;
        };
        let domain = match v.land {
            true => Domain::Land,
            false => Domain::Naval,
        };
        let side = self.terrain.side;
        let (lo, hi) = area.bounds(area.shape);
        let [x0, y0] = lo.map(|c| (c / pathing::CELL_SIZE).floor() as i32);
        let [x1, y1] = hi.map(|c| (c / pathing::CELL_SIZE).floor() as i32);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let tile = Tile::new(x, y);
                let Some(i) = tile.index(side) else {
                    continue;
                };
                if area.distance(tile.centre()) > 0.0 {
                    continue;
                }
                self.terrain.tiles[i].terrain = index;
                self.pathing.set(tile, domain);
                self.changed = true;
            }
        }
    }
}

/// Name `drawn` of a list of `n`, unless it's `taken`: then the first not
/// taken, or `drawn` again when all are.
fn untaken(drawn: usize, n: usize, taken: &HashSet<usize>) -> usize {
    match taken.contains(&drawn) {
        true => (0..n).find(|i| !taken.contains(i)).unwrap_or(drawn),
        false => drawn,
    }
}

/// The thing `id` among `things`, organizations' members among them.
fn find(things: &mut [Thing], id: u32) -> Option<&mut Thing> {
    for thing in things {
        if thing.head.id == id {
            return Some(thing);
        }
        if let Some(m) = (thing.members_mut().into_iter().flatten()).find(|m| m.head.id == id) {
            return Some(m);
        }
    }
    None
}

/// What creating a thing of `placing` draws, in order: a direction, where
/// it's turned at random and `turn` lets it be; its aspect, where it's
/// shown as one at random; and its scale.
fn draws(
    placing: Option<&Placing>,
    turn: bool,
    numbers: &mut Numbers,
) -> (Option<[f32; 2]>, Option<usize>, f32) {
    let turned = placing
        .filter(|p| turn && p.random_orientation && !p.axis_locked)
        .map(|_| numbers.direction());
    let aspect = placing
        .filter(|p| !p.aspects.is_empty())
        .map(|p| pick_aspect(&p.aspects, numbers));
    let scale = numbers.within(placing.map_or([1.0; 2], |p| p.scale));
    (turned, aspect, scale)
}

/// Where a layout's `object` goes and the way it faces, for what builds
/// it at `at` facing `facing`.
fn laid_out(at: [f32; 2], facing: [f32; 2], object: &TownObject) -> ([f32; 2], [f32; 2]) {
    let u = facing;
    let v = [u[1], -u[0]];
    let [right, ahead] = object.offset;
    let [turn, forward] = object.orientation;
    let position = [
        at[0] + ahead * u[0] + right * v[0],
        at[1] + ahead * u[1] + right * v[1],
    ];
    let faces = [
        -(turn * v[0] + forward * u[0]),
        -(turn * v[1] + forward * u[1]),
    ];
    (position, faces)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(offset: [f32; 2], orientation: [f32; 2]) -> TownObject {
        TownObject {
            template: Id::from("block"),
            offset,
            orientation,
        }
    }

    #[test]
    fn a_centre_facing_the_default_way_negates_offsets_and_keeps_orientations() {
        let laid = laid_out(
            [100.0, 100.0],
            [0.0, -1.0],
            &object([16.0, -8.0], [1.0, 0.0]),
        );
        assert_eq!(laid, ([84.0, 108.0], [1.0, 0.0]));
    }

    /// What arriving `template` at 20,20 on ground sloping up along x does
    /// to the height map, and the ground's height there before.
    fn arriving(template: &str) -> (Vec<f32>, f32) {
        use tgdata::{Shape, TerrainKind};
        let tiles = 20;
        let side = tiles + 1;
        let height_map = |heights: Vec<f32>| HeightMap {
            version: 1,
            min: -10.0,
            max: 14.0,
            default: 0.0,
            resolution_bits: tgck::map::RESOLUTION_BITS,
            side,
            heights,
            layer: vec![0; side * side],
        };
        let sloped = (0..side * side).map(|v| (v % side) as f32 * 0.25).collect();
        let mut heights = height_map(sloped);
        let mountain = height_map(vec![0.0; side * side]);
        let mut terrain = Terrain {
            version: 7,
            resolution_bits: tgck::map::RESOLUTION_BITS,
            biome: String::new(),
            names: vec!["grass".into()],
            side: tiles,
            tiles: vec![crate::fixtures::tile(0, 0); tiles * tiles],
            ai_map: None,
            shore_mesh: None,
        };
        let variations = HashMap::from([(
            Id::from("grass"),
            crate::fixtures::variation(TerrainKind::Land),
        )]);
        let mut ground = Ground::new(&heights, &mountain, &terrain, &variations).unwrap();
        let before = ground.height_at([20.0, 20.0]);
        let mut pathing = Pathing::new(&terrain, &variations, Default::default());
        let square = Shape::Rect {
            width: 4.0,
            height: 4.0,
        };
        let body = |flatten| Body {
            blocking: Some(square),
            shape: square,
            soft: square,
            fixed: true,
            flatten,
            ..Body::default()
        };
        let bodies = HashMap::from([
            (Id::from("hut"), body(true)),
            (Id::from("tent"), body(false)),
        ]);
        let mut thing = crate::fixtures::placed(1, template, 0, None, None);
        thing.head.position = [20.0, 20.0, 0.0];
        let mut things = vec![thing];
        let towns = Towns {
            towns: HashMap::new(),
            name_lists: HashMap::new(),
            structures: HashSet::new(),
            base: HashMap::new(),
            placings: HashMap::new(),
            padding: 2.0,
        };
        let mut next = 2;
        let mut arrivals = Arrivals {
            towns: &towns,
            bodies: &bodies,
            variations: &variations,
            ground: &mut ground,
            heights: &mut heights,
            easing: Easing {
                slope: 0.5,
                elevations: [-10.0, 14.0],
            },
            pathing: &mut pathing,
            terrain: &mut terrain,
            things: &mut things,
            next: &mut next,
            blockers: Vec::new(),
            kept: HashSet::new(),
            taken: HashMap::new(),
            names: HashMap::new(),
            members: HashMap::new(),
            changed: false,
            level: 0.0,
        };
        arrivals.arrive(1, true, &mut Numbers::seeded(1));
        assert_eq!(arrivals.changed, template == "hut");
        // What it reads of the ground keeps up with the height map.
        assert_eq!(
            arrivals.ground.height_at([20.0, 20.0]),
            heights.heights[10 * side + 10]
        );
        (heights.heights, before)
    }

    #[test]
    fn an_arriving_building_levels_the_ground_under_it_to_where_it_stands() {
        let (heights, before) = arriving("hut");
        let side = 21;
        // Under it, from 18 to 22 m: the high-x edge isn't lowered.
        for j in 9..=11 {
            assert_eq!(heights[j * side + 10], before);
            assert_eq!(heights[j * side + 11], before);
        }
        // Far off, as it was.
        assert_eq!(heights[10 * side], 0.0);
    }

    #[test]
    fn a_building_that_doesnt_flatten_leaves_the_ground_alone() {
        let (heights, _) = arriving("tent");
        assert_eq!(heights[10 * 21 + 11], 11.0 * 0.25);
    }

    #[test]
    fn a_taken_name_gives_way_to_the_first_free_one() {
        let taken = HashSet::from([0, 2]);
        assert_eq!(untaken(1, 3, &taken), 1);
        assert_eq!(untaken(2, 3, &taken), 1);
        let all = HashSet::from([0, 1, 2]);
        assert_eq!(untaken(2, 3, &all), 2);
    }

    #[test]
    fn a_turned_centre_turns_its_town_with_it() {
        // Facing +x, an object ahead of it lies further along x.
        let (at, faces) = laid_out([0.0, 0.0], [1.0, 0.0], &object([0.0, 4.0], [0.0, -1.0]));
        assert_eq!(at, [4.0, 0.0]);
        assert_eq!(faces, [1.0, 0.0]);
    }
}
