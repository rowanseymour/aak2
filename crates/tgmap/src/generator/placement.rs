//! Placing a random map's start locations and its groups' objects on the
//! finished ground.

use std::collections::HashMap;

use crate::START_LOCATION as START;
use tgck::map::Terrain;
use tgdata::{Around, Body, Id, ObjectGroup, RandomMapSetup, Shape, TerrainKind};

use super::Inputs;
use super::balance::{self, HAIR, Pushes, Spread};
use super::land::{AROUND, Land, TILE, len};
use super::numbers::Numbers;
use super::scenery;
use crate::{Domain, Obstacle, Pathing, Regions, Tile, TileTerrains};

/// The way things face unless turned.
pub const FACING: [f32; 2] = [0.0, -1.0];
/// Spots looked at for each object.
const CANDIDATES: usize = 90;
/// How far round a spot the nearby search looks.
const NEARBY: f32 = 12.0;
/// Tries for a lone side's start location.
const LONE_START_TRIES: usize = 50;
/// Tries for each balanced group marker's first spot.
const MARKER_TRIES: usize = 10;
/// Rounds of shrinking a required object's footprint.
const SHRINKS: usize = 4;
/// Times the ground under a required object is repainted.
const REPAINTS: usize = 3;
/// How far beyond an object's shape repainting reaches.
const REPAINT_REACH: f32 = 2.0;

/// A side in the match, in the setup's order.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    pub id: Id,
    pub team: Option<Id>,
}

/// Something placed on a random map.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub template: Id,
    pub position: [f32; 2],
    pub facing: [f32; 2],
    /// Which of its aspects it's shown as, for one shown as one at random.
    pub aspect: Option<usize>,
    pub scale: f32,
    pub side: Option<Id>,
    pub properties: Vec<Id>,
    /// The group that placed it; none for scenery.
    pub group: Option<Id>,
}

/// What placement puts on a map.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placement {
    /// Each side's start location, those of sides that have one.
    pub starts: Vec<(Id, [f32; 2])>,
    pub objects: Vec<Object>,
}

/// Why placement failed: a try, which may be tried again on the same
/// ground, or the whole attempt.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    Try(String),
    Attempt(String),
}

/// What placement is given.
pub struct Settings<'a> {
    pub setup: &'a RandomMapSetup,
    /// The match's sides, independents included.
    pub sides: &'a [Side],
    /// Each group's value, by the group as the setup writes it.
    pub values: &'a HashMap<Id, f32>,
    /// The match's difficulty level.
    pub difficulty: Option<&'a Id>,
    /// What each of the setup's sides has set of the choices drawn for
    /// those left open, in the setup's order.
    pub choices: &'a [super::Choices],
}

/// Places start locations and the setup's groups' objects on `land`,
/// trying again from the same ground as often as the rules allow.
pub fn place(
    land: &mut Land,
    settings: &Settings,
    numbers: &mut Numbers,
    inputs: &Inputs,
) -> Result<Placement, Failure> {
    let mut world = World::new(land, inputs)?;
    let mut failed = Failure::Try("no placement tries".into());
    for _ in 0..inputs.rules.placement_tries.max(1) {
        let mut placing = Placing::new(&mut world, settings, inputs);
        match placing.place(numbers) {
            Ok(()) => {
                let ground = super::ground(placing.world.land, inputs).map_err(Failure::Attempt)?;
                for effect in super::shore::effects(placing.world.land, &ground, inputs) {
                    let made = placing.objects.len();
                    if placing.create(None, &effect.template, effect.at, numbers)
                        && let Some(o) = placing.objects.get_mut(made)
                    {
                        o.facing = effect.facing;
                    }
                }
                placing.scatter(numbers);
                scenery::clear(&mut placing.objects, inputs);
                return Ok(placing.placement());
            }
            Err(Failure::Try(why)) => failed = Failure::Try(why),
            Err(attempt) => return Err(attempt),
        }
    }
    match failed {
        Failure::Try(why) => Err(Failure::Attempt(why)),
        attempt => Err(attempt),
    }
}

/// The ground objects are placed on.
struct World<'a> {
    land: &'a mut Land,
    pathing: Pathing,
    /// Whether each tile is on the largest land island.
    main: Vec<bool>,
    size: [f32; 2],
}

impl<'a> World<'a> {
    fn new(land: &'a mut Land, inputs: &Inputs) -> Result<World<'a>, Failure> {
        if land.cols != land.rows {
            return Err(Failure::Attempt(format!(
                "a {}x{} tile map isn't square",
                land.cols, land.rows
            )));
        }
        let terrain = terrain(land);
        let variations = &inputs.variations;
        let pathing = Pathing::new(&terrain, variations, Default::default());
        let regions = Regions::new(&terrain, &pathing, &TileTerrains::new(&terrain, variations));
        let mut main = vec![false; land.tiles.len()];
        for tile in regions.tiles_in(regions.main_island()) {
            if let Some(i) = tile.index(land.cols) {
                main[i] = true;
            }
        }
        let size = land.size();
        Ok(World {
            land,
            pathing,
            main,
            size,
        })
    }

    fn on_main_island(&self, at: [f32; 2]) -> bool {
        self.land.tile_at(at).is_some_and(|t| self.main[t])
    }
}

/// `land`'s tiles as a map stores them.
pub fn terrain(land: &Land) -> Terrain {
    let tiles = (land.tiles.iter().zip(&land.water))
        .map(|(&swatch, &water)| tgck::map::Tile {
            terrain: swatch,
            water_body: water,
            flags: 0,
            seen_by: 0,
            padding: 0,
            unused: 0,
        })
        .collect();
    Terrain {
        version: 7,
        resolution_bits: tgck::map::RESOLUTION_BITS,
        biome: String::new(),
        names: (land.swatches.iter())
            .map(|s| s.variation.to_string())
            .collect(),
        side: land.cols,
        tiles,
        ai_map: None,
        shore_mesh: None,
    }
}

/// One placement try.
struct Placing<'w, 'a, 's> {
    world: &'w mut World<'a>,
    settings: &'s Settings<'s>,
    inputs: &'s Inputs,
    groups: Vec<&'s ObjectGroup>,
    starts: HashMap<Id, [f32; 2]>,
    objects: Vec<Object>,
    /// The blocking shapes of what's placed, each with whether it's
    /// static.
    obstacles: Vec<(Obstacle, bool)>,
    /// What each group has placed, by index into `objects`.
    by_group: HashMap<Id, Vec<usize>>,
}

/// An object about to be placed.
struct Candidate<'b> {
    template: &'b Id,
    body: &'b Body,
}

impl<'w, 'a, 's> Placing<'w, 'a, 's> {
    fn new(world: &'w mut World<'a>, settings: &'s Settings<'s>, inputs: &'s Inputs) -> Self {
        let groups = listed(settings, inputs);
        Placing {
            world,
            settings,
            inputs,
            groups,
            starts: HashMap::new(),
            objects: Vec::new(),
            obstacles: Vec::new(),
            by_group: HashMap::new(),
        }
    }

    fn placement(self) -> Placement {
        let sides = self.settings.sides.iter();
        let starts = sides.filter_map(|s| Some((s.id.clone(), *self.starts.get(&s.id)?)));
        Placement {
            starts: starts.collect(),
            objects: self.objects,
        }
    }

    fn place(&mut self, numbers: &mut Numbers) -> Result<(), Failure> {
        self.start_locations(numbers)?;
        for g in 0..self.groups.len() {
            let group = self.groups[g];
            for required in &group.required {
                self.require(group, &required.template, required.position, numbers)?;
            }
        }
        for g in 0..self.groups.len() {
            let group = self.groups[g];
            match group.balanced {
                true => self.spread_group(group, numbers)?,
                false => self.fill_group(group, numbers)?,
            }
        }
        Ok(())
    }

    fn body(&self, template: &Id) -> Result<&'s Body, Failure> {
        (self.inputs.bodies.get(template))
            .ok_or_else(|| Failure::Attempt(format!("{template}: no such template")))
    }

    fn majors(&self) -> Vec<&'s Side> {
        let independent = |id: &Id| {
            let kingdoms = self.settings.setup.kingdoms.iter();
            kingdoms.filter(|k| k.id == *id).any(|k| k.independent)
        };
        (self.settings.sides.iter())
            .filter(|s| !independent(&s.id))
            .collect()
    }

    // Start locations.

    fn start_locations(&mut self, numbers: &mut Numbers) -> Result<(), Failure> {
        let sides = self.majors();
        let setup = self.settings.setup;
        let [w, h] = self.world.size;
        let start = self.body(&Id::from(START))?;
        let margin = TILE + radius(start.shape) + HAIR;
        if !setup.balanced {
            for side in &sides {
                let kingdom = setup.kingdoms.iter().find(|k| k.id == side.id);
                let [x, y] = kingdom.map_or([0.0; 2], |k| k.starting_pos);
                let at = [x / setup.reference_size * w, y / setup.reference_size * h];
                self.starts.insert(side.id.clone(), at);
            }
            return Ok(());
        }
        match sides.as_slice() {
            [] => Ok(()),
            [side] => {
                for _ in 0..LONE_START_TRIES {
                    let x = margin + numbers.fraction() * (w - 2.0 * margin);
                    let y = margin + numbers.fraction() * (h - 2.0 * margin);
                    let room = self.room(start, [x, y], FACING, self.footprint(start));
                    if self.world.on_main_island([x, y]) && room {
                        self.starts.insert(side.id.clone(), [x, y]);
                        return Ok(());
                    }
                }
                Err(Failure::Try("no room for the start location".into()))
            }
            _ => {
                let spread = self.balanced_starts(&sides, margin, numbers);
                for (side, at) in sides.iter().zip(spread) {
                    self.starts.insert(side.id.clone(), at);
                }
                Ok(())
            }
        }
    }

    fn balanced_starts(
        &self,
        sides: &[&Side],
        margin: f32,
        numbers: &mut Numbers,
    ) -> Vec<[f32; 2]> {
        let [w, h] = self.world.size;
        let setup = self.settings.setup;
        let rules = &self.inputs.rules.balance;
        let apart = |n: usize| w / ((n as f32).sqrt().floor() + 1.0);
        let spreading = |at: Vec<[f32; 2]>| Spread {
            at,
            step: [2.0, 2.0],
            margin,
            size: [w, h],
            iterations: rules.iterations,
            worse: rules.worse,
        };
        // Round one: a marker per team with sides, then per side with none.
        let teams = (setup.teams.iter().map(|(id, _)| id))
            .filter(|t| sides.iter().any(|s| s.team.as_ref() == Some(*t)));
        let mut firsts: Vec<Option<&Id>> = teams.map(Some).collect();
        let loners = sides.iter().filter(|s| s.team.is_none()).count();
        firsts.extend(std::iter::repeat_n(None, loners));
        let round = balance::spread(
            spreading(vec![[w / 2.0, h / 2.0]; firsts.len()]),
            &mut Apart(apart(firsts.len())),
            numbers,
        );
        // Round two: a marker per side, from its team's.
        let mut loner = (0..firsts.len()).filter(|&i| firsts[i].is_none());
        let from: Vec<[f32; 2]> = (sides.iter())
            .map(|s| {
                let i = match &s.team {
                    Some(t) => firsts.iter().position(|f| *f == Some(t)),
                    None => loner.next(),
                };
                round[i.unwrap_or(0)]
            })
            .collect();
        let d = apart(sides.len());
        let mut teams = Teamed {
            teams: sides.iter().map(|s| s.team.clone()).collect(),
            team: setup.team_distance.min(d),
            other: d,
        };
        balance::spread(spreading(from), &mut teams, numbers)
    }

    /// Moves every side's start location onto its thing that most draws it.
    fn follow_starts(&mut self) {
        for side in self.majors() {
            let drawn = (self.objects.iter())
                .filter(|o| o.side.as_ref() == Some(&side.id))
                .filter_map(|o| Some((self.priority(&o.template)?, o.position)))
                .fold(None, |best: Option<(i32, [f32; 2])>, (p, at)| match best {
                    Some((b, _)) if b >= p => best,
                    _ => Some((p, at)),
                });
            if let Some((_, at)) = drawn {
                self.starts.insert(side.id.clone(), at);
            }
        }
    }

    fn priority(&self, template: &Id) -> Option<i32> {
        let p = self.inputs.placing(template)?.start_priority;
        (p > 0).then_some(p)
    }

    // Spots.

    /// `body`'s footprint: its blocking shape, padded if it's a building.
    fn footprint(&self, body: &Body) -> Shape {
        match body.blocking.is_some() && body.fixed {
            true => grown(body.shape, self.inputs.padding),
            false => body.shape,
        }
    }

    /// Whether `body` has room to stand at `at` facing `facing`, taking up
    /// `shape`, among the blocking things placed.
    fn room(&self, body: &Body, at: [f32; 2], facing: [f32; 2], shape: Shape) -> bool {
        let o = Obstacle {
            position: at,
            facing,
            shape,
            soft: body.soft,
        };
        if body.ethereal {
            return self.world.pathing.on_map(&o);
        }
        let others = self.obstacles.iter().map(|(o, _)| o);
        (self.world.pathing).room_for(&o, domain(body), others)
    }

    /// The nearest spot to `at` where `body`, facing `facing`, has room to
    /// stand.
    fn nearby(&self, body: &Body, at: [f32; 2], facing: [f32; 2]) -> Option<[f32; 2]> {
        let b = radius(body.shape);
        let spacing = match b {
            b if b < TILE / 4.0 => TILE / 4.0,
            b if b <= TILE => b,
            b => b / 2.0,
        };
        let rings = ((NEARBY / spacing).floor() as usize).clamp(1, 20);
        let footprint = self.footprint(body);
        let fits = |p: [f32; 2]| self.room(body, p, facing, footprint);
        if fits(at) {
            return Some(at);
        }
        let turns = (0..8).map(|k| -(k as f32) * std::f32::consts::FRAC_PI_4);
        let ring_spots = (1..=rings).flat_map(|k| {
            let r = k as f32 * NEARBY / rings as f32;
            turns.clone().map(move |a| {
                let (s, c) = (libm::sinf(a), libm::cosf(a));
                let dir = [facing[0] * c - facing[1] * s, facing[0] * s + facing[1] * c];
                [at[0] + dir[0] * r, at[1] + dir[1] * r]
            })
        });
        ring_spots.into_iter().find(|&p| fits(p))
    }

    /// Where `what` of `group`, facing `facing`, can stand searched from
    /// `at`, if it can: moved by the nearby search if `nudge`, its
    /// footprint shrunk `shrink` times for the last check.
    fn valid(
        &self,
        group: &ObjectGroup,
        what: &Candidate,
        at: [f32; 2],
        facing: [f32; 2],
        (nudge, shrink): (bool, usize),
    ) -> Option<[f32; 2]> {
        let body = what.body;
        let footprint = self.footprint(body);
        let at = match nudge {
            true => self.nearby(body, at, facing)?,
            false => Some(at).filter(|&p| self.room(body, p, facing, footprint))?,
        };
        if !self.spaced(group, at) {
            return None;
        }
        if !body.water_based && !self.world.on_main_island(at) {
            return None;
        }
        self.room(body, at, facing, shrunk(footprint, shrink))
            .then_some(at)
    }

    /// Whether `at` keeps the distances `group` asks of what's placed.
    fn spaced(&self, group: &ObjectGroup, at: [f32; 2]) -> bool {
        let clear =
            |of: &Id, least: f32| (self.placed(of)).all(|o| distance(o.position, at) >= least);
        clear(&group.id, group.spacing[0])
            && (group.restrictions.iter()).all(|r| r.groups.iter().all(|g| clear(g, r.least)))
    }

    fn placed<'p>(&'p self, group: &Id) -> impl Iterator<Item = &'p Object> + 'p {
        let found = self.by_group.get(group).map_or(&[][..], Vec::as_slice);
        found.iter().map(|&i| &self.objects[i])
    }

    /// How well `at` suits `group`'s next object, lower being better.
    fn score(&self, group: &ObjectGroup, at: [f32; 2]) -> f32 {
        let mut score = 0.0;
        let start = group.side.as_ref().and_then(|s| self.starts.get(s));
        if let Some(&start) = start.filter(|_| group.start_weight != 0.0) {
            score += group.start_weight * distance(start, at);
        }
        let off = |of: &Id, wanted: f32| -> f32 {
            (self.placed(of))
                .map(|o| (wanted - distance(o.position, at)).abs())
                .sum()
        };
        if group.spacing[1] != 0.0 {
            score += off(&group.id, group.spacing[1]);
        }
        for r in group.restrictions.iter().filter(|r| r.wanted != 0.0) {
            score += r.groups.iter().map(|g| off(g, r.wanted)).sum::<f32>();
        }
        score
    }

    /// The centre and radius of the circle `group` looks in, if it has one.
    fn circle(&self, group: &ObjectGroup) -> Option<([f32; 2], f32)> {
        let search = group.search.as_ref()?;
        let centre = match &search.around {
            Around::Side(side) => *self.starts.get(side)?,
            Around::Group(of) => {
                let mut placed = self.placed(of).map(|o| o.position).peekable();
                placed.peek()?;
                let (lo, hi) = placed.fold(
                    ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]),
                    |(lo, hi), [x, y]| ([lo[0].min(x), lo[1].min(y)], [hi[0].max(x), hi[1].max(y)]),
                );
                [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0]
            }
        };
        Some((centre, search.radius))
    }

    /// The best of 90 candidate spots for `what`, over up to `rounds`
    /// rounds of a shrinking footprint.
    fn search(
        &self,
        group: &ObjectGroup,
        what: &Candidate,
        rounds: usize,
        numbers: &mut Numbers,
    ) -> Option<[f32; 2]> {
        let [w, h] = self.world.size;
        let m = radius(self.footprint(what.body)) + TILE;
        let circle = self.circle(group);
        for shrink in 0..rounds {
            let mut best: Option<(f32, [f32; 2])> = None;
            for _ in 0..CANDIDATES {
                let mut at = match circle {
                    Some(([cx, cy], r)) => {
                        let x = cx + (2.0 * numbers.fraction() - 1.0) * r;
                        let y = cy + (2.0 * numbers.fraction() - 1.0) * r;
                        [x.clamp(m, w - m), y.clamp(m, h - m)]
                    }
                    None => {
                        let x = m + numbers.fraction() * (w - 2.0 * m);
                        let y = m + numbers.fraction() * (h - 2.0 * m);
                        [x, y]
                    }
                };
                if what.body.tile_locked {
                    at = crate::snap_to_half_tiles(at);
                }
                let Some(spot) = self.valid(group, what, at, FACING, (true, shrink)) else {
                    continue;
                };
                let score = self.score(group, spot);
                if best.is_none_or(|(b, _)| score < b) {
                    best = Some((score, spot));
                }
            }
            if let Some((_, spot)) = best {
                return Some(spot);
            }
        }
        None
    }

    /// The facing `template` is searched for with: drawn for one turned at
    /// random, else the default.
    fn search_facing(&self, template: &Id, numbers: &mut Numbers) -> [f32; 2] {
        let turned = self
            .inputs
            .placing(template)
            .is_some_and(|p| p.random_orientation);
        if !turned {
            return FACING;
        }
        let a = numbers.fraction();
        let b = numbers.fraction();
        let [x, y] = [2.0 * a - 1.0, 2.0 * b - 1.0];
        let length = len(x, y);
        match length > 0.0 {
            true => [x / length, y / length],
            false => FACING,
        }
    }

    /// Creates `template` at `at`, for `group` if any, if it can stand
    /// there as a thing loaded with a map must; whether it was.
    fn create(
        &mut self,
        group: Option<&ObjectGroup>,
        template: &Id,
        at: [f32; 2],
        numbers: &mut Numbers,
    ) -> bool {
        let placing = self.inputs.placing(template);
        let facing = match placing {
            Some(p) if p.axis_locked => FACING,
            Some(p) if p.random_orientation => numbers.direction(),
            _ => FACING,
        };
        let aspect = placing
            .filter(|p| !p.aspects.is_empty())
            .map(|p| pick_aspect(&p.aspects, numbers));
        let scale = numbers.within(placing.map_or([1.0; 2], |p| p.scale));
        let Some(body) = self.inputs.bodies.get(template) else {
            return false;
        };
        let at = match body.tile_locked {
            true => crate::snap_to_half_tiles(at),
            false => at,
        };
        let o = Obstacle {
            position: at,
            facing,
            shape: body.shape,
            soft: body.soft,
        };
        let stands = match body.blocking {
            None => self.world.pathing.on_map(&o),
            Some(_) => {
                let fixed = self.obstacles.iter().filter(|(_, f)| *f).map(|(o, _)| o);
                self.world.pathing.room_for(&o, domain(body), fixed)
            }
        };
        if !stands {
            return false;
        }
        if let Some(shape) = body.blocking {
            let blocking = Obstacle { shape, ..o };
            self.obstacles.push((blocking, body.fixed));
        }
        if let Some(group) = group {
            let placed = self.by_group.entry(group.id.clone()).or_default();
            placed.push(self.objects.len());
        }
        self.objects.push(Object {
            template: template.clone(),
            position: at,
            facing,
            aspect,
            scale,
            side: group.and_then(|g| g.side.clone()),
            properties: group.map(|g| g.properties.clone()).unwrap_or_default(),
            group: group.map(|g| g.id.clone()),
        });
        if self.priority(template).is_some() {
            self.follow_starts();
        }
        true
    }

    // Required objects.

    fn require(
        &mut self,
        group: &ObjectGroup,
        template: &Id,
        position: Option<[f32; 2]>,
        numbers: &mut Numbers,
    ) -> Result<(), Failure> {
        let body = self.body(template)?;
        let what = Candidate { template, body };
        self.search_facing(template, numbers);
        let spot = match position {
            Some(at) => {
                let snapped = body.tile_locked.then(|| crate::snap_to_half_tiles(at));
                let within = group.required.iter().find(|r| r.template == *template);
                let reach = within.map_or(0.0, |r| r.distance_max);
                let at = snapped.filter(|&s| distance(s, at) <= reach).unwrap_or(at);
                self.valid(group, &what, at, FACING, (false, 0))
            }
            None => self.search(group, &what, SHRINKS, numbers),
        };
        let Some(at) = spot else {
            return Err(Failure::Try(format!(
                "no room for {template} of {}",
                group.id
            )));
        };
        let full = Obstacle {
            position: at,
            facing: FACING,
            shape: self.footprint(body),
            soft: body.soft,
        };
        for _ in 0..REPAINTS {
            if self.world.pathing.ground_for(&full, domain(body)) {
                break;
            }
            self.repaint(&full, body);
        }
        let stands = self.world.pathing.ground_for(&full, domain(body));
        if !stands || !self.create(Some(group), what.template, at, numbers) {
            return Err(Failure::Try(format!(
                "{template} of {} can't stand",
                group.id
            )));
        }
        Ok(())
    }

    /// Repaints the ground round `o` to what `body` stands on.
    fn repaint(&mut self, o: &Obstacle, body: &Body) {
        let land = &mut *self.world.land;
        let Some(first) = land.tile_at(o.position) else {
            return;
        };
        let grown = Obstacle {
            shape: grown(o.shape, REPAINT_REACH),
            ..o.clone()
        };
        let wanted = |kind: TerrainKind| match body.water_based {
            true => matches!(kind, TerrainKind::Water),
            false => matches!(kind, TerrainKind::Land),
        };
        let mut seen = vec![false; land.tiles.len()];
        seen[first] = true;
        let mut reached = vec![first];
        while let Some(from) = reached.pop() {
            let (i, j) = ((from % land.cols) as i64, (from / land.cols) as i64);
            for (di, dj) in AROUND {
                let Some(next) = land.tile(i + di, j + dj).filter(|&t| !seen[t]) else {
                    continue;
                };
                let tile = Tile::new((i + di) as i32, (j + dj) as i32);
                if !grown.meets(&tile_square(tile)) {
                    continue;
                }
                seen[next] = true;
                if !wanted(land.kind(next)) {
                    land.tiles[next] = land.tiles[from];
                    land.water[next] = land.water[from];
                    let variation = &land.swatches[land.tiles[next] as usize].variation;
                    match self.inputs.variations.get(variation) {
                        Some(v) if v.land => self.world.pathing.set(tile, Domain::Land),
                        Some(_) => self.world.pathing.set(tile, Domain::Naval),
                        None => {}
                    }
                }
                reached.push(next);
            }
        }
    }

    // Groups.

    /// How many objects `group` aims to place, and the fewest it may.
    fn count(&self, group: &ObjectGroup) -> (usize, usize) {
        let setup = self.settings.setup;
        let scale = crate::group_scale(setup, group.area_factor, self.world.size[0]);
        let [lo, hi] = group.range;
        let middle = lo + (hi - lo) / 2.0 + HAIR;
        let values = self.settings.values;
        let value = values.get(&group.setting).copied().unwrap_or(middle);
        let whole = |v: f32| (scale * v).max(0.0) as usize;
        (whole(value), whole(group.least))
    }

    fn fill_group(&mut self, group: &'s ObjectGroup, numbers: &mut Numbers) -> Result<(), Failure> {
        let (count, least) = self.count(group);
        let mut placed = 0;
        for i in 0..count {
            let Some(template) = pick(&group.objects, numbers) else {
                continue;
            };
            let body = self.body(template)?;
            self.search_facing(template, numbers);
            let what = Candidate { template, body };
            match self.search(group, &what, 1, numbers) {
                Some(at) => {
                    if self.create(Some(group), template, at, numbers) {
                        placed += 1;
                    }
                }
                None if placed + (count - i - 1) < least => break,
                None => {}
            }
        }
        match placed < least {
            true => Err(Failure::Attempt(format!(
                "{} placed {placed} of {least}",
                group.id
            ))),
            false => Ok(()),
        }
    }

    fn spread_group(
        &mut self,
        group: &'s ObjectGroup,
        numbers: &mut Numbers,
    ) -> Result<(), Failure> {
        let (count, least) = self.count(group);
        let [w, h] = self.world.size;
        let rules = &self.inputs.rules.balance;
        let small = count <= rules.small_group as usize;
        let reach = rules.search_share * w;
        let mut markers: Vec<Marker> = Vec::new();
        for _ in 0..count {
            let Some(template) = pick(&group.objects, numbers) else {
                continue;
            };
            let body = self.body(template)?;
            let facing = self.search_facing(template, numbers);
            for _ in 0..MARKER_TRIES {
                let at = match small {
                    true => [
                        (w / 2.0 - reach + 2.0 * numbers.fraction() * reach).clamp(TILE, w - TILE),
                        (h / 2.0 - reach + 2.0 * numbers.fraction() * reach).clamp(TILE, h - TILE),
                    ],
                    false => [
                        numbers.fraction() * (w - 2.0 * TILE),
                        numbers.fraction() * (h - 2.0 * TILE),
                    ],
                };
                let spot = self.nearby(body, at, facing);
                let island = |p: [f32; 2]| body.water_based || self.world.on_main_island(p);
                if let Some(at) = spot.filter(|&p| island(p)) {
                    markers.push(Marker {
                        template,
                        body,
                        facing,
                        at,
                    });
                    break;
                }
            }
        }
        if markers.len() < least {
            return Err(Failure::Attempt(format!("no room for {}", group.id)));
        }
        let d = w / ((markers.len() as f32).sqrt().floor() + 1.0);
        let mut fixed: Vec<([f32; 2], f32)> = Vec::new();
        for r in &group.restrictions {
            let wanted = d.max(r.least).max(r.wanted);
            for g in &r.groups {
                fixed.extend(self.placed(g).map(|o| (o.position, wanted)));
            }
        }
        let margin = (markers.iter())
            .map(|m| radius(self.footprint(m.body)) + TILE)
            .fold(0.0, f32::max);
        let spread = balance::spread(
            Spread {
                at: markers.iter().map(|m| m.at).collect(),
                step: [rules.step, rules.step_change],
                margin,
                size: [w, h],
                iterations: rules.iterations,
                worse: rules.worse,
            },
            &mut Markers {
                placing: self,
                markers: &markers,
                apart: d,
                fixed,
            },
            numbers,
        );
        let mut placed = 0;
        for (marker, at) in markers.iter().zip(spread) {
            let what = Candidate {
                template: marker.template,
                body: marker.body,
            };
            if let Some(at) = self.valid(group, &what, at, marker.facing, (true, 0))
                && self.create(Some(group), marker.template, at, numbers)
            {
                placed += 1;
            }
        }
        if placed < count {
            placed += self.scan_for(group, count - placed, numbers)?;
        }
        match placed < least {
            true => Err(Failure::Attempt(format!(
                "{} placed {placed} of {least}",
                group.id
            ))),
            false => Ok(()),
        }
    }

    /// Places up to `short` more of `group`'s objects at the first tile
    /// centres, row by row, where they can stand; how many it placed.
    fn scan_for(
        &mut self,
        group: &'s ObjectGroup,
        short: usize,
        numbers: &mut Numbers,
    ) -> Result<usize, Failure> {
        let side = self.world.land.cols;
        let mut placed = 0;
        let next = |me: &Self, numbers: &mut Numbers| -> Result<_, Failure> {
            let Some(template) = pick(&group.objects, numbers) else {
                return Ok(None);
            };
            let body = me.body(template)?;
            let facing = me.search_facing(template, numbers);
            Ok(Some((Candidate { template, body }, facing)))
        };
        let Some(mut what) = next(self, numbers)? else {
            return Ok(0);
        };
        for tile in 0..side * side {
            if placed == short {
                break;
            }
            let at = Tile::of_index(tile, side).centre();
            let Some(at) = self.valid(group, &what.0, at, what.1, (false, 0)) else {
                continue;
            };
            if self.create(Some(group), what.0.template, at, numbers) {
                placed += 1;
                if placed < short {
                    let Some(drawn) = next(self, numbers)? else {
                        break;
                    };
                    what = drawn;
                }
            }
        }
        Ok(placed)
    }

    /// The placement check a balanced group's marker moves by: room to
    /// stand as it faces and, unless it floats, on the main island.
    fn stands(&self, marker: &Marker, at: [f32; 2]) -> bool {
        let body = marker.body;
        (body.water_based || self.world.on_main_island(at))
            && self.room(body, at, marker.facing, self.footprint(body))
    }

    // Scenery.

    /// Scatters each tile's scenery, row by row, creating each as it's
    /// drawn.
    fn scatter(&mut self, numbers: &mut Numbers) {
        let lists = scenery::lists(self.world.land, self.inputs);
        for tile in 0..self.world.land.tiles.len() {
            let land = &*self.world.land;
            let terrain = &land.swatches[land.tiles[tile] as usize].terrain;
            let (Some(painted), Some(list)) =
                (self.inputs.terrains.get(terrain), lists.get(terrain))
            else {
                continue;
            };
            let (f, p) = (painted.scenery, painted.primary_scenery);
            let u = numbers.fraction();
            if u >= f {
                continue;
            }
            let (i, j) = ((tile % land.cols) as f32, (tile / land.cols) as f32);
            let x = i * TILE + numbers.fraction() * (TILE - HAIR);
            let y = j * TILE + numbers.fraction() * (TILE - HAIR);
            let primary = (u / f < p && !list.primary.is_empty())
                .then(|| pick(&list.primary, numbers))
                .flatten();
            let ordinary = || match list.ordinary.is_empty() {
                true => None,
                false => pick(&list.ordinary, numbers),
            };
            if let Some(template) = primary.or_else(ordinary).cloned() {
                self.create(None, &template, [x, y], numbers);
            }
        }
    }
}

/// The groups placement places, in order: the actor groups that take part
/// in the match, then every doodad group.
fn listed<'s>(settings: &Settings<'s>, inputs: &Inputs) -> Vec<&'s ObjectGroup> {
    let in_match = |id: &Id| settings.sides.iter().any(|s| s.id == *id);
    let level = |id: &Id| inputs.difficulty_levels.iter().position(|l| l == id);
    let applies = |group: &ObjectGroup| match (&group.difficulty, settings.difficulty) {
        (Some(most), Some(chosen)) => match (level(chosen), level(most)) {
            (Some(c), Some(m)) => c <= m,
            _ => true,
        },
        _ => true,
    };
    let takes_part = |g: &&ObjectGroup| {
        let searched = match g.search.as_ref().map(|s| &s.around) {
            Some(Around::Side(side)) => in_match(side),
            _ => true,
        };
        applies(g)
            && g.side.as_ref().is_none_or(in_match)
            && searched
            && !(g.required.is_empty() && g.objects.is_empty())
    };
    let groups = settings.setup.groups.iter();
    let actors = groups.clone().filter(|g| g.actor).filter(takes_part);
    actors.chain(groups.filter(|g| !g.actor)).collect()
}

/// Start markers wanting the same distance from each other.
struct Apart(f32);

impl Pushes for Apart {
    fn wanted(&self, _: usize, _: usize) -> f32 {
        self.0
    }
}

/// Start markers wanting less room between team mates.
struct Teamed {
    teams: Vec<Option<Id>>,
    team: f32,
    other: f32,
}

impl Pushes for Teamed {
    fn wanted(&self, a: usize, b: usize) -> f32 {
        match (&self.teams[a], &self.teams[b]) {
            (Some(x), Some(y)) if x == y => self.team,
            _ => self.other,
        }
    }
}

/// A balanced group's object as it's spread.
struct Marker<'s> {
    template: &'s Id,
    body: &'s Body,
    facing: [f32; 2],
    at: [f32; 2],
}

/// A balanced group's markers, kept where their objects can stand.
struct Markers<'p, 'w, 'a, 's> {
    placing: &'p Placing<'w, 'a, 's>,
    markers: &'p [Marker<'s>],
    apart: f32,
    fixed: Vec<([f32; 2], f32)>,
}

impl Pushes for Markers<'_, '_, '_, '_> {
    fn wanted(&self, _: usize, _: usize) -> f32 {
        self.apart
    }

    fn fixed(&self, _: usize) -> Vec<([f32; 2], f32)> {
        self.fixed.clone()
    }

    fn allows(&mut self, a: usize, to: [f32; 2]) -> bool {
        self.placing.stands(&self.markers[a], to)
    }
}

/// One of `list`, drawn by weight: walked from the last listed back. None
/// when rounding leaves the walk past the first.
pub(crate) fn pick<'l>(list: &'l [(Id, f32)], numbers: &mut Numbers) -> Option<&'l Id> {
    let total = list.iter().fold(0.0_f32, |sum, (_, w)| sum + w);
    let mut r = numbers.fraction() * total;
    for (id, weight) in list.iter().rev() {
        r -= weight;
        if r < 0.0 {
            return Some(id);
        }
    }
    None
}

/// Which of `weights` an aspect draw picks, walking them in order.
pub(crate) fn pick_aspect(weights: &[f32], numbers: &mut Numbers) -> usize {
    let total = weights.iter().fold(0.0_f32, |sum, w| sum + w);
    let mut r = numbers.fraction() * total - weights[0];
    let mut at = 0;
    while r >= 0.0 && at + 1 < weights.len() {
        at += 1;
        r -= weights[at];
    }
    at
}

/// What `body` stands on.
fn domain(body: &Body) -> Domain {
    match body.water_based {
        true => Domain::Naval,
        false => Domain::Land,
    }
}

/// How far a shape reaches from its middle.
fn radius(shape: Shape) -> f32 {
    match shape {
        Shape::Point => 0.0,
        Shape::Circle { radius } => radius,
        Shape::Rect { width, height } => len(width, height) / 2.0,
    }
}

/// `shape` shrunk `rounds` times: a circle's radius by a quarter of its
/// first radius each time, a rectangle's sides by half of it.
fn shrunk(shape: Shape, rounds: usize) -> Shape {
    let by = rounds as f32 * radius(shape) / 4.0;
    match shape {
        Shape::Circle { radius } if radius - by <= 0.0 => Shape::Point,
        Shape::Circle { radius } => Shape::Circle {
            radius: radius - by,
        },
        Shape::Rect { width, height } => Shape::Rect {
            width: (width - 2.0 * by).max(0.0),
            height: (height - 2.0 * by).max(0.0),
        },
        point => point,
    }
}

/// `shape` grown by `by` all round.
fn grown(shape: Shape, by: f32) -> Shape {
    match shape {
        Shape::Point => Shape::Circle { radius: by },
        Shape::Circle { radius } => Shape::Circle {
            radius: radius + by,
        },
        Shape::Rect { width, height } => Shape::Rect {
            width: width + 2.0 * by,
            height: height + 2.0 * by,
        },
    }
}

fn tile_square(tile: Tile) -> Obstacle {
    Obstacle::new(
        tile.centre(),
        FACING,
        Shape::Rect {
            width: TILE,
            height: TILE,
        },
    )
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    len(a[0] - b[0], a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::land::Swatch;
    use std::sync::Arc;
    use tgdata::{
        BalanceRules, RandomMapHeroes, RandomMapKingdom, RandomMapRules, RequiredObject, Search,
    };

    fn inputs() -> Inputs {
        let mut water = crate::fixtures::variation(TerrainKind::Water);
        (water.land, water.naval) = (false, true);
        let variations = HashMap::from([
            (
                Id::from("grass01"),
                crate::fixtures::variation(TerrainKind::Land),
            ),
            (Id::from("water01"), water),
        ]);
        let body = |radius| Body {
            blocking: Some(Shape::Circle { radius }),
            shape: Shape::Circle { radius },
            soft: Shape::Circle { radius },
            fixed: true,
            ..Body::default()
        };
        let bodies = HashMap::from([
            (
                Id::from(START),
                Body {
                    shape: Shape::Circle { radius: 0.2 },
                    ..Body::default()
                },
            ),
            (Id::from("hq"), body(4.0)),
            (Id::from("bunker"), body(1.0)),
        ]);
        let placing = |start_priority| tgdata::Placing {
            actor: true,
            reactive: false,
            random_orientation: false,
            axis_locked: false,
            start_priority,
            weight: -1.0,
            biomes: Vec::new(),
            aspects: Vec::new(),
            scale: [1.0; 2],
        };
        let placings = vec![
            (Id::from("hq"), placing(1000)),
            (Id::from("bunker"), placing(0)),
        ];
        Inputs {
            terrains: HashMap::new(),
            grounds: HashMap::new(),
            rules: RandomMapRules {
                elevation: [-10.0, 14.0],
                ground: 2.0,
                tile: TILE,
                tries: 3,
                placement_tries: 3,
                max_water: 0.15,
                max_mountain: 0.15,
                balance: BalanceRules {
                    iterations: 120,
                    worse: 8,
                    step: 2.0,
                    step_change: 2.0,
                    small_group: 10.0,
                    search_share: 0.2,
                },
            },
            variations: Arc::new(variations),
            bodies,
            placing_index: placings
                .iter()
                .enumerate()
                .map(|(i, (id, _))| (id.clone(), i))
                .collect(),
            placings,
            difficulty_levels: ["EASY", "MEDIUM", "HARD"].map(Id::from).to_vec(),
            biomes: Vec::new(),
            padding: 2.0,
            pool: super::super::Pool::default(),
        }
    }

    fn land() -> Land {
        let grass = Swatch {
            variation: Id::from("grass01"),
            terrain: Id::from("grass"),
            kind: TerrainKind::Land,
        };
        let mut land = Land::new([200.0, 200.0], grass, 2.0);
        land.swatch(&Id::from("water01"), &Id::from("water"), TerrainKind::Water);
        land
    }

    fn kingdom(id: &str) -> RandomMapKingdom {
        RandomMapKingdom {
            id: Id::from(id),
            name: id.into(),
            independent: false,
            playable: true,
            required: false,
            starting_pos: [0.0, 0.0],
            team: None,
            nation: None,
            faction: None,
            colour: None,
            relations: Vec::new(),
        }
    }

    fn group(id: &str, side: &str) -> ObjectGroup {
        ObjectGroup {
            id: Id::from(id),
            setting: Id::from(id),
            name: id.into(),
            actor: true,
            range: [1.0, 1.0],
            area_factor: 0.0,
            shown: true,
            locked: false,
            least: 0.0,
            required: Vec::new(),
            objects: Vec::new(),
            balanced: false,
            search: None,
            spacing: [0.0, 0.0],
            start_weight: 10_000.0,
            restrictions: Vec::new(),
            side: Some(Id::from(side)),
            difficulty: None,
            properties: Vec::new(),
        }
    }

    fn setup(kingdoms: Vec<RandomMapKingdom>, groups: Vec<ObjectGroup>) -> RandomMapSetup {
        RandomMapSetup {
            id: Id::from("test"),
            name: "test".into(),
            description: String::new(),
            listed: true,
            biome: None,
            reference_size: 200.0,
            sizes: Vec::new(),
            suns: Vec::new(),
            weathers: Vec::new(),
            max_water: None,
            max_mountain: None,
            balanced: true,
            team_distance: 96.0,
            noise: Vec::new(),
            rules: Vec::new(),
            brushes: Vec::new(),
            kingdoms,
            groups,
            teams: Vec::new(),
            heroes: RandomMapHeroes {
                min: 0,
                max: 0,
                shown: false,
            },
        }
    }

    fn sides(ids: &[&str]) -> Vec<Side> {
        (ids.iter())
            .map(|&id| Side {
                id: Id::from(id),
                team: None,
            })
            .collect()
    }

    fn required(template: &str, position: Option<[f32; 2]>) -> RequiredObject {
        RequiredObject {
            template: Id::from(template),
            position,
            distance_max: 0.0,
        }
    }

    fn run(setup: &RandomMapSetup, sides: &[Side], land: &mut Land) -> Result<Placement, Failure> {
        let settings = Settings {
            setup,
            sides,
            values: &HashMap::new(),
            difficulty: None,
            choices: &[],
        };
        place(land, &settings, &mut Numbers::seeded(1), &inputs())
    }

    #[test]
    fn unbalanced_starts_scale_from_the_reference_map() {
        let mut a = kingdom("a");
        a.starting_pos = [50.0, 100.0];
        let mut setup = setup(vec![a], Vec::new());
        setup.reference_size = 100.0;
        setup.balanced = false;
        let placed = run(&setup, &sides(&["a"]), &mut land()).unwrap();
        assert_eq!(placed.starts, [(Id::from("a"), [100.0, 200.0])]);
    }

    #[test]
    fn balanced_starts_spread_apart() {
        let setup = setup(vec![kingdom("a"), kingdom("b")], Vec::new());
        let placed = run(&setup, &sides(&["a", "b"]), &mut land()).unwrap();
        let [(_, a), (_, b)] = placed.starts.as_slice() else {
            panic!("{placed:?}");
        };
        // Two markers want a map width over two apart.
        assert!(distance(*a, *b) > 90.0, "{a:?} {b:?}");
    }

    #[test]
    fn a_start_follows_its_hq() {
        let mut hq = group("corps", "a");
        hq.required = vec![required("hq", None)];
        let setup = setup(vec![kingdom("a"), kingdom("b")], vec![hq]);
        let placed = run(&setup, &sides(&["a", "b"]), &mut land()).unwrap();
        let hq = &placed.objects[0];
        assert_eq!(placed.starts[0], (Id::from("a"), hq.position));
        assert_eq!(hq.side, Some(Id::from("a")));
    }

    #[test]
    fn objects_keep_near_their_start() {
        let mut hq = group("corps", "a");
        hq.required = vec![required("hq", None)];
        let mut bunkers = group("bunkers", "a");
        bunkers.required = vec![required("bunker", None)];
        bunkers.search = Some(Search {
            radius: 12.0,
            around: Around::Side(Id::from("a")),
        });
        bunkers.restrictions = vec![tgdata::Restriction {
            groups: vec![Id::from("corps")],
            least: 12.0,
            wanted: 12.0,
        }];
        let setup = setup(vec![kingdom("a")], vec![hq, bunkers]);
        let placed = run(&setup, &sides(&["a"]), &mut land()).unwrap();
        let [hq, bunker] = placed.objects.as_slice() else {
            panic!("{placed:?}");
        };
        let apart = distance(hq.position, bunker.position);
        assert!((12.0..20.0).contains(&apart), "{apart}");
    }

    #[test]
    fn a_required_object_given_a_spot_in_the_water_fails_every_try() {
        let mut land = land();
        let pond = land.tile_at([100.0, 100.0]).unwrap();
        land.tiles[pond] = 1;
        let mut hq = group("corps", "a");
        hq.required = vec![required("bunker", Some([101.0, 101.0]))];
        let setup = setup(vec![kingdom("a")], vec![hq]);
        // There's no room to stand there, and no search for elsewhere.
        assert!(matches!(
            run(&setup, &sides(&["a"]), &mut land),
            Err(Failure::Attempt(_))
        ));
    }

    #[test]
    fn groups_take_part_by_side_and_difficulty() {
        let mut hard = group("hard", "a");
        hard.objects = vec![(Id::from("bunker"), 1.0)];
        hard.difficulty = Some(Id::from("EASY"));
        let mut absent = group("absent", "b");
        absent.objects = hard.objects.clone();
        let empty = group("empty", "a");
        let mut fine = group("fine", "a");
        fine.objects = hard.objects.clone();
        let setup = setup(vec![kingdom("a")], vec![hard, absent, empty, fine]);
        let sides = sides(&["a"]);
        let medium = Id::from("MEDIUM");
        let settings = Settings {
            setup: &setup,
            sides: &sides,
            values: &HashMap::new(),
            difficulty: Some(&medium),
            choices: &[],
        };
        let ids: Vec<_> = listed(&settings, &inputs())
            .iter()
            .map(|g| g.id.clone())
            .collect();
        assert_eq!(ids, [Id::from("fine")]);
    }

    #[test]
    fn footprints_shrink_by_quarters() {
        assert_eq!(
            shrunk(Shape::Circle { radius: 4.0 }, 1),
            Shape::Circle { radius: 3.0 }
        );
        let rect = Shape::Rect {
            width: 6.0,
            height: 8.0,
        };
        // Its radius is 5, so each round takes 2.5 off each side.
        assert_eq!(
            shrunk(rect, 2),
            Shape::Rect {
                width: 1.0,
                height: 3.0
            }
        );
    }

    #[test]
    fn aspects_are_walked_from_the_first() {
        // Total 4: u × 4 − 1 picks the first below 1, the second below 3.
        let weights = [1.0, 2.0, 1.0];
        let picks: Vec<usize> = (0..200)
            .scan(Numbers::seeded(5), |n, _| Some(pick_aspect(&weights, n)))
            .collect();
        assert!((0..3).all(|k| picks.contains(&k)));
    }

    #[test]
    fn buildings_stand_on_padded_footprints() {
        let world_land = &mut land();
        let inputs = inputs();
        let mut world = World::new(world_land, &inputs).unwrap();
        let setup = setup(Vec::new(), Vec::new());
        let settings = Settings {
            setup: &setup,
            sides: &[],
            values: &HashMap::new(),
            difficulty: None,
            choices: &[],
        };
        let placing = Placing::new(&mut world, &settings, &inputs);
        let hq = &inputs.bodies[&Id::from("hq")];
        assert_eq!(placing.footprint(hq), Shape::Circle { radius: 6.0 });
        let start = &inputs.bodies[&Id::from(START)];
        assert_eq!(placing.footprint(start), start.shape);
    }
}
