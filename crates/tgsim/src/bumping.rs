//! Driving into things: the test each step makes of where it would put a
//! unit, and what the unit does about what's in its way
//! ([movement#blocked-step]).
//!
//! [movement#blocked-step]: ../../../docs/spec/movement.toml

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::FRAC_1_SQRT_2;
use std::sync::{Arc, Mutex, PoisonError};

use tgdata::Shape;
use tgmap::pathing::{CELL_SIZE, tile_square};
use tgmap::{Domain, Obstacle, Pathing, Tile};

use crate::geometry::{bounding_radius, distance, dot, normalised};
use crate::{Target, Unit, World, displacement, heading};

/// How much slower than a unit one going its way ahead of it can be and
/// still only be waited for.
const SLOWER_WAITED: f32 = 0.25;

/// How long a unit stopped behind one going its way waits before it looks
/// again.
const WAIT_BEHIND: f32 = 0.3;

/// How near, edge to edge, one heading across a unit's way has to be for
/// the unit to work its way round it.
const CROSSING_NEAR: f32 = 1.0;

/// How long a unit drives through one standing in its way that it can't
/// get round.
const IGNORED_FOR: f32 = 2.0;

/// At most how far apart the spots a unit's shape is tested at are, as
/// it's swept along a line.
const SWEEP_SPACING: f32 = 0.25;

/// How far off a map axis a rectangle's facing can be for it still to
/// be square to the map ([movement#going-round]).
///
/// [movement#going-round]: ../../../docs/spec/movement.toml
const SQUARE_TO_MAP: f32 = 0.0001;

/// What's in a unit's way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blocker {
    /// A tile closed to it.
    Ground(Tile),
    Building(usize),
    /// By its index in [`World::scenery`].
    Scenery(usize),
    Unit(usize),
}

/// Which units a unit's shape is tested against.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Others {
    All,
    /// Those that aren't moving.
    Still,
    None,
}

/// The buildings and scenery that block, buildings first and each by
/// index, listed by the tiles their shapes' boxes span.
#[derive(Default)]
struct Statics {
    things: Vec<(Blocker, Obstacle)>,
    /// Places in `things`.
    by_tile: BTreeMap<Tile, Vec<usize>>,
}

/// The [`Statics`] last listed, kept as they seldom change from one tick
/// to the next.
#[derive(Clone, Default)]
pub(crate) struct StaticsKept(Arc<Mutex<Arc<Statics>>>);

impl StaticsKept {
    /// `world`'s statics, listed afresh if any has come, gone or changed.
    fn of(&self, world: &World) -> Arc<Statics> {
        let things = || {
            let buildings = (world.buildings.iter().enumerate())
                .filter(|(_, b)| !b.gone())
                .filter_map(|(i, b)| Some((Blocker::Building(i), b.obstacle.as_ref()?)));
            let scenery = world.scenery.iter().enumerate();
            buildings.chain(scenery.map(|(i, o)| (Blocker::Scenery(i), o)))
        };
        // What's in it is only ever replaced whole.
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !things().eq(kept.things.iter().map(|(b, o)| (*b, o))) {
            let things: Vec<_> = things().map(|(b, o)| (b, o.clone())).collect();
            let mut by_tile: BTreeMap<Tile, Vec<usize>> = BTreeMap::new();
            for (i, (_, o)) in things.iter().enumerate() {
                for tile in o.footprint() {
                    by_tile.entry(tile).or_default().push(i);
                }
            }
            *kept = Arc::new(Statics { things, by_tile });
        }
        kept.clone()
    }
}

/// The things standing on the map that can be in a driving unit's way,
/// listed by the tiles their shapes' boxes span, so a shape is only
/// tested against those sharing a tile with it.
pub(crate) struct Surroundings {
    statics: Arc<Statics>,
    /// The units that take up ground, by the tile each stood on as the
    /// step began: none moves a tile in a step.
    units: BTreeMap<Tile, Vec<usize>>,
    /// For each organization that's a regiment on the move, its owner. A
    /// recruit bound for a rally point is on the move as it walks out.
    passing: Vec<Option<u32>>,
    /// Pairs of owners on the same side or allied, the first the lower.
    friends: BTreeSet<(u32, u32)>,
}

impl Surroundings {
    pub(crate) fn new(world: &World) -> Surroundings {
        let mut units: BTreeMap<Tile, Vec<usize>> = BTreeMap::new();
        for (v, unit) in world.units.iter().enumerate() {
            if in_the_way(unit) {
                units.entry(Tile::at(unit.position)).or_default().push(v);
            }
        }
        let passing: Vec<Option<u32>> = (0..world.organizations.len())
            .map(|r| {
                let o = &world.organizations[r];
                let moving = o.travelling || o.task.rally.is_some();
                (moving && !world.lone(r)).then_some(o.owner)
            })
            .collect();
        let owners: BTreeSet<u32> = passing.iter().flatten().copied().collect();
        let friends = (owners.iter())
            .flat_map(|&a| owners.iter().map(move |&b| (a, b)))
            .filter(|&(a, b)| a <= b && world.sides.friendly(a, b))
            .collect();
        Surroundings {
            statics: world.statics.of(world),
            units,
            passing,
            friends,
        }
    }

    /// The building or scenery `b` is, if it's one.
    pub(crate) fn obstacle(&self, b: Blocker) -> Option<&Obstacle> {
        let things = &self.statics.things;
        things.iter().find(|(s, _)| *s == b).map(|(_, o)| o)
    }

    /// What, if anything, keeps the unit `unit` from standing at `to`
    /// facing `facing` ([movement#step-tested]): its shape there over a
    /// tile closed to it, or in a building, scenery or (as `others` has
    /// it) a unit, but for what it overlaps standing `here` and the units
    /// it's `ignoring`. Even the thing it's going to stands in its way
    /// ([movement#destination-made-standable]). `units` are
    /// the world's, the unit's own left out.
    ///
    /// [movement#step-tested]: ../../../docs/spec/movement.toml
    pub(crate) fn blocker<'a>(
        &self,
        pathing: &Pathing,
        units: impl Fn(usize) -> Option<&'a Unit>,
        unit: &Unit,
        place: ([f32; 2], [f32; 2]),
        here: Option<&Obstacle>,
        others: Others,
    ) -> Option<Blocker> {
        self.blocker_but(pathing, units, unit, place, here, others, None)
    }

    /// What's in the way of `unit` anywhere along the line from `from` to
    /// `to`, but for right at its ends for a round one, facing along it.
    pub(crate) fn swept<'a>(
        &self,
        pathing: &Pathing,
        units: impl Fn(usize) -> Option<&'a Unit>,
        unit: &Unit,
        (from, to): ([f32; 2], [f32; 2]),
        here: Option<&Obstacle>,
        others: Others,
    ) -> Option<Blocker> {
        let shape = unit.shape.filter(|_| !unit.ethereal && !unit.walking_out)?;
        let facing = heading(from, to).unwrap_or(unit.facing);
        let band = crate::movement::band(shape, distance(from, to));
        let there = Obstacle::new(crate::lerp(from, to, 0.5), facing, band);
        self.over(pathing, units, unit, there, here, others, None)
    }

    /// As [`blocker`](Self::blocker), with the building or scenery
    /// `except` no obstacle.
    #[allow(clippy::too_many_arguments)]
    fn blocker_but<'a>(
        &self,
        pathing: &Pathing,
        units: impl Fn(usize) -> Option<&'a Unit>,
        unit: &Unit,
        (to, facing): ([f32; 2], [f32; 2]),
        here: Option<&Obstacle>,
        others: Others,
        except: Option<Blocker>,
    ) -> Option<Blocker> {
        // On its walk out nothing is tested ([recruiting#walk-out]).
        //
        // [recruiting#walk-out]: ../../../docs/spec/recruiting.toml
        let shape = unit.shape.filter(|_| !unit.ethereal && !unit.walking_out)?;
        let there = Obstacle::new(to, facing, shape);
        self.over(pathing, units, unit, there, here, others, except)
    }

    /// As [`blocker_but`](Self::blocker_but), for the ground `there`
    /// covers: `unit`'s shape somewhere, or swept along a line.
    #[allow(clippy::too_many_arguments)]
    fn over<'a>(
        &self,
        pathing: &Pathing,
        units: impl Fn(usize) -> Option<&'a Unit>,
        unit: &Unit,
        there: Obstacle,
        here: Option<&Obstacle>,
        others: Others,
        except: Option<Blocker>,
    ) -> Option<Blocker> {
        if !pathing.on_map(&there) {
            return Some(Blocker::Ground(Tile::at(there.position)));
        }
        if let Some(tile) = pathing.closed_under(&there, unit.domain) {
            return Some(Blocker::Ground(tile));
        }
        let caught = |o: &Obstacle| o.blocks(&there) && !here.is_some_and(|h| o.blocks(h));
        let near = |index: &BTreeMap<Tile, Vec<usize>>, grow: f32| {
            let mut near: Vec<usize> = tiles_round(&there, grow)
                .filter_map(|tile| index.get(&tile))
                .flatten()
                .copied()
                .collect();
            near.sort_unstable();
            near.dedup();
            near
        };
        let building = near(&self.statics.by_tile, 0.0).into_iter().find_map(|i| {
            let (b, o) = &self.statics.things[i];
            (Some(*b) != except && caught(o)).then_some(*b)
        });
        if building.is_some() || others == Others::None {
            return building;
        }
        let ignored = |v: usize| unit.ignoring.iter().any(|&(i, _)| i == v);
        // None moves further than a tile in a step.
        near(&self.units, CELL_SIZE).into_iter().find_map(|v| {
            let other = units(v).filter(|o| in_the_way(o) && !ignored(v))?;
            let skipped = (others == Others::Still && other.moving()) || self.pass(unit, other);
            let o = Obstacle::new(other.position, other.facing, other.shape?);
            (!skipped && caught(&o)).then_some(Blocker::Unit(v))
        })
    }

    /// Whether two units go through each other, as friends in regiments
    /// on the move do ([movement#moving-allies-pass]).
    ///
    /// [movement#moving-allies-pass]: ../../../docs/spec/movement.toml
    fn pass(&self, a: &Unit, b: &Unit) -> bool {
        let owner = |u: &Unit| self.passing.get(u.organization).copied().flatten();
        let (Some(x), Some(y)) = (owner(a), owner(b)) else {
            return false;
        };
        self.friends.contains(&(x.min(y), x.max(y)))
    }
}

/// Whether a unit takes up ground another can drive into: none walking
/// out does.
fn in_the_way(unit: &Unit) -> bool {
    let untested = unit.ethereal || unit.walking_out;
    unit.alive() && !unit.in_air() && !untested && unit.shape.is_some()
}

/// The tiles under `o`'s box grown by `grow` all round.
fn tiles_round(o: &Obstacle, grow: f32) -> impl Iterator<Item = Tile> + use<> {
    let ([x0, y0], [x1, y1]) = o.bounds(o.shape);
    let low = Tile::at([x0 - grow, y0 - grow]);
    let high = Tile::at([x1 + grow, y1 + grow]);
    (low.x..=high.x).flat_map(move |x| (low.y..=high.y).map(move |y| Tile::new(x, y)))
}

/// How wide a strip a shape sweeps going straight.
fn width(shape: Option<Shape>) -> f32 {
    match shape {
        Some(Shape::Circle { radius }) => 2.0 * radius,
        Some(Shape::Rect { width, .. }) => width,
        Some(Shape::Point) | None => 0.0,
    }
}

impl World {
    /// The units standing where their own driving wouldn't have put them,
    /// each with what's in its way: off the map, over a tile closed to it,
    /// or in a building or scenery ([movement#driving-keeps-clear]). So
    /// only units put there show up: in a building unpacked over them, say,
    /// or a recruit whose walk out ended at its building's edge. Those
    /// still walking out are left out.
    ///
    /// [movement#driving-keeps-clear]: ../../../docs/spec/movement.toml
    pub fn stranded(&self) -> Vec<(usize, Blocker)> {
        let around = Surroundings::new(self);
        let units = |v: usize| Some(&self.units[v]);
        (self.units.iter().enumerate())
            .filter(|(_, unit)| in_the_way(unit))
            .filter_map(|(u, unit)| {
                let at = (unit.position, unit.facing);
                let b = around.blocker(&self.pathing, units, unit, at, None, Others::None)?;
                Some((u, b))
            })
            .collect()
    }

    /// The unit at `u`'s soft shape, or its blocking shape if it has no
    /// other.
    pub(crate) fn soft_shape(&self, u: usize) -> Option<Shape> {
        let unit = &self.units[u];
        unit.fighter.as_ref().map(|f| f.soft).or(unit.shape)
    }

    /// Whether the unit at `u` can drive straight from `from` to `to`
    /// without its shape being blocked, as `others` has it for units,
    /// what it overlaps at `from` no obstacle to it.
    pub(crate) fn drives_clear(
        &self,
        around: &Surroundings,
        u: usize,
        line: ([f32; 2], [f32; 2]),
        others: Others,
    ) -> bool {
        self.drives_clear_but(around, u, line, others, None)
    }

    /// As [`drives_clear`](Self::drives_clear), with the building or
    /// scenery `except` no obstacle.
    fn drives_clear_but(
        &self,
        around: &Surroundings,
        u: usize,
        (from, to): ([f32; 2], [f32; 2]),
        others: Others,
        except: Option<Blocker>,
    ) -> bool {
        let unit = &self.units[u];
        let Some(shape) = unit.shape.filter(|_| !unit.ethereal) else {
            return true;
        };
        let facing = heading(from, to).unwrap_or(unit.facing);
        let here = Obstacle::new(from, facing, shape);
        let units = |v: usize| (v != u).then(|| &self.units[v]);
        let apart = distance(from, to);
        let spacing = (bounding_radius(shape) / 2.0).clamp(0.05, SWEEP_SPACING);
        let steps = (apart / spacing).ceil().max(1.0) as u32;
        (1..=steps).all(|s| {
            let at = crate::lerp(from, to, s as f32 / steps as f32);
            (around.blocker_but(
                &self.pathing,
                units,
                unit,
                (at, facing),
                Some(&here),
                others,
                except,
            ))
            .is_none()
        })
    }

    /// Has the unit at `u`, whose step `b` was in the way of, do what it
    /// does about it.
    pub(crate) fn blocked(&mut self, around: &Surroundings, u: usize, b: Blocker) {
        // Close enough to what it was moved onto, it stays where it was
        // stopped ([movement#lone-unit-onto-thing]).
        //
        // [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
        if self.stays_close_enough(u) {
            return;
        }
        match b {
            Blocker::Unit(v) if self.units[v].moving() => self.unit_in_the_way(around, u, v),
            _ => self.bumped(around, u, b),
        }
    }

    /// Has the unit at `u` deal with the unit at `v`, which is moving, in
    /// its way ([movement#unit-in-the-way]).
    ///
    /// [movement#unit-in-the-way]: ../../../docs/spec/movement.toml
    fn unit_in_the_way(&mut self, around: &Surroundings, u: usize, v: usize) {
        let (a, b) = (&self.units[u], &self.units[v]);
        let cos = dot(a.facing, b.facing);
        if cos > 0.0 {
            let apart = distance(a.position, b.position);
            let strip = |unit: &Unit| {
                let mid = crate::geometry::ahead(unit.position, unit.facing, apart / 2.0);
                let band = Shape::Rect {
                    width: width(unit.shape),
                    height: apart,
                };
                Obstacle::new(mid, unit.facing, band)
            };
            // Clear of each other's way, or as fast its way, it waits a
            // step at a time behind it.
            if !strip(a).meets(&strip(b)) || b.speed * cos >= a.speed {
                return;
            }
            if a.speed - b.speed <= SLOWER_WAITED {
                let reach = bounding_radius(a.shape.unwrap_or(Shape::Point))
                    + bounding_radius(b.shape.unwrap_or(Shape::Point));
                let travel = a.speed * a.course.pace * self.step();
                if distance(a.position, b.position) - reach <= travel {
                    let unit = &mut self.units[u];
                    (unit.course.wait, unit.speed) = (WAIT_BEHIND, 0.0);
                }
                return;
            }
        }
        let soft = |w: usize| self.soft_shape(w).map_or(0.0, bounding_radius);
        let near = distance(self.units[u].position, self.units[v].position) - soft(u) - soft(v);
        if near <= CROSSING_NEAR {
            self.short_route(around, u);
        }
    }

    /// Has the unit at `u`, whose step `b` (a building, scenery, a tile or
    /// a unit standing still) was in the way of, go round it, unless it
    /// would have no room on its next point: then that point is moved to
    /// the first spot back that has room, or failing that given up
    /// ([movement#blocked-step], [movement#member-blocked-point]).
    ///
    /// [movement#blocked-step]: ../../../docs/spec/movement.toml
    /// [movement#member-blocked-point]: ../../../docs/spec/movement.toml
    fn bumped(&mut self, around: &Surroundings, u: usize, b: Blocker) {
        let unit = &self.units[u];
        let Some(&next) = unit.course.path.last() else {
            return;
        };
        let own = unit.course.detours > 0;
        let onto = self.onto_left_out(u);
        if matches!(b, Blocker::Unit(_)) || own || self.room_at(around, u, next, onto) {
            // Blocked on its way round, it works a way round out afresh.
            if own {
                self.drop_detours(u);
            }
            self.go_round(around, u, b);
            return;
        }
        let at = unit.position;
        // A member's point goes back towards its leader's a short step at
        // a time, anything else's towards it a tile at a time.
        let (towards, step) = match self.pulled_towards(u) {
            Some(source) => (source, crate::movement::PULL_BACK),
            None => (at, CELL_SIZE),
        };
        let found = crate::movement::pulled_back(next, towards, step)
            .skip(1)
            .find(|&p| self.room_at(around, u, p, onto))
            .filter(|&p| {
                (p[0] - at[0]).abs() + (p[1] - at[1]).abs() >= crate::movement::SAME_POINT
            });
        match found {
            Some(p) => {
                let unit = &mut self.units[u];
                let last = unit.course.path.len() - 1;
                unit.course.path[last] = p;
                (unit.from, unit.course.leg) = (at, None);
            }
            None => {
                self.give_up_next(u);
            }
        }
    }

    /// Where the member at `u`, keeping its place on a copy of its
    /// leader's route, pulls a point it has no room on back towards: the
    /// leader's point it was made from, unless it's a turn-in point of
    /// its own, beyond the regiment's route. None for any other unit.
    fn pulled_towards(&self, u: usize) -> Option<[f32; 2]> {
        let unit = &self.units[u];
        let source = *unit.course.sources.last()?;
        let route = &self.organizations[unit.organization].route;
        (unit.course.path.len() <= route.len()).then_some(source)
    }

    /// The building the unit at `u` is going onto, which its points' room
    /// is tested without ([movement#destination-made-standable]). None
    /// where it's going onto nothing that blocks tiles.
    ///
    /// [movement#destination-made-standable]: ../../../docs/spec/movement.toml
    fn onto_left_out(&self, u: usize) -> Option<usize> {
        match self.going_onto(u) {
            Some(Target::Building(b)) if self.buildings[b].obstacle.is_some() => Some(b),
            _ => None,
        }
    }

    /// Whether the unit at `u` would have room to stand at `at`, as a
    /// destination is made standable: on a tile open to it that nothing
    /// blocks, its shape there over no tile closed to it and in no
    /// building or scenery. Units don't count, nor does the building
    /// `onto`, the one it's [going onto](Self::onto_left_out).
    pub(crate) fn room_at(
        &self,
        around: &Surroundings,
        u: usize,
        at: [f32; 2],
        onto: Option<usize>,
    ) -> bool {
        let unit = &self.units[u];
        let tile = Tile::at(at);
        let open = match onto.and_then(|b| self.buildings[b].obstacle.as_ref()) {
            Some(o) => self.pathing.passable_without(tile, unit.domain, o),
            None => self.pathing.passable(tile, unit.domain),
        };
        if !open {
            return false;
        }
        let units = |_: usize| None;
        let place = (at, unit.facing);
        let except = onto.map(Blocker::Building);
        (around.blocker_but(
            &self.pathing,
            units,
            unit,
            place,
            None,
            Others::None,
            except,
        ))
        .is_none()
    }

    /// The way the unit at `u` measures going round something against:
    /// its own facing, or for a member keeping its place in a regiment on
    /// the move, its leader's heading.
    fn going_way(&self, u: usize) -> [f32; 2] {
        let unit = &self.units[u];
        let r = unit.organization;
        let keeping_place = self.organizations[r].travelling
            && !self.lone(r)
            && unit.astray.is_none()
            && unit.errand.is_none();
        let leader = self.pacer_unit(r).filter(|&l| keeping_place && l != u);
        let Some(l) = leader else {
            return unit.facing;
        };
        let leader = &self.units[l];
        let to = match leader.course.path.last() {
            Some(&next) => heading(leader.position, next),
            None => heading(unit.position, leader.position),
        };
        to.unwrap_or(unit.facing)
    }

    /// Has the unit at `u` go round `b` ([movement#going-round]): by a
    /// sidestep it can drive to straight, else on if the way ahead is
    /// clear, else through a unit standing that it can't fight, else by
    /// a short-range route.
    ///
    /// [movement#going-round]: ../../../docs/spec/movement.toml
    fn go_round(&mut self, around: &Surroundings, u: usize, b: Blocker) {
        let obstacle = match b {
            Blocker::Ground(tile) => Some(tile_square(tile)),
            Blocker::Unit(v) => {
                let other = &self.units[v];
                other
                    .shape
                    .map(|s| Obstacle::new(other.position, other.facing, s))
            }
            _ => around.obstacle(b).cloned(),
        };
        let Some(obstacle) = obstacle else {
            return;
        };
        let unit = &self.units[u];
        let (at, way) = (unit.position, self.going_way(u));
        let Some(&next) = unit.course.path.last() else {
            return;
        };
        let soft = self.soft_shape(u).map_or(0.0, bounding_radius);
        let step = unit.speed * unit.course.pace * self.step();
        // The thing it's going to is no bar to the lines it tests
        // ([movement#blocked-by-own-destination]).
        //
        // [movement#blocked-by-own-destination]: ../../../docs/spec/movement.toml
        let onto = self.onto_left_out(u).map(Blocker::Building);
        let clear =
            |line: ([f32; 2], [f32; 2])| self.drives_clear_but(around, u, line, Others::All, onto);
        let found = sidesteps(&obstacle, at, way, next, soft, step)
            .into_iter()
            .find_map(|side| sidestep_points(&obstacle, at, side, way, soft, step, clear));
        if let Some(points) = found {
            self.detour_by(u, &points);
            return;
        }
        // Clear along its leg's heading, not just the way to its point, it
        // carries on turning onto it: a unit already facing it, blocked,
        // would otherwise carry on into the same thing every step.
        let heading = match unit.course.leg {
            Some(leg) => Some(leg.heading),
            None => crate::geometry::heading(unit.from, next),
        };
        let ahead = heading.map(|d| crate::geometry::ahead(at, d, 2.0 * step));
        if ahead.is_some_and(|p| clear((at, p))) {
            return;
        }
        if let Blocker::Unit(v) = b
            && self.drives_through(u, v)
        {
            let until = self.time + IGNORED_FOR;
            self.units[u].ignoring.push((v, until));
            return;
        }
        self.short_route(around, u);
    }

    /// Whether the unit at `u` may drive through the unit at `v`, standing
    /// in its way, that it can't go round: neither fighting, nor `v` one
    /// it could fight, nor both on water.
    fn drives_through(&self, u: usize, v: usize) -> bool {
        let (a, b) = (&self.units[u], &self.units[v]);
        let naval = a.domain == Domain::Naval && b.domain == Domain::Naval;
        let fights = |w: usize| self.fighting(self.units[w].organization);
        let can = self.hostile(a.organization, self.piece(Target::Unit(v)))
            && self
                .wielded(u)
                .any(|w| self.bears_on(u, w, Target::Unit(v)));
        !b.moving() && !naval && !fights(u) && !fights(v) && !can
    }

    /// Puts `points`, first the nearest, ahead of the unit at `u`'s route
    /// as points it drives to before its own.
    pub(crate) fn detour_by(&mut self, u: usize, points: &[[f32; 2]]) {
        let unit = &mut self.units[u];
        let source = unit.course.sources.last().copied();
        // As many as it can count.
        let room = usize::from(u8::MAX - unit.course.detours);
        let points = &points[..points.len().min(room)];
        for &p in points.iter().rev() {
            unit.course.path.push(p);
            if let Some(source) = source {
                unit.course.sources.push(source);
            }
        }
        if unit.course.detours == 0 && !points.is_empty() {
            unit.course.rejoin = Some(unit.from);
        }
        unit.course.detours = unit.course.detours.saturating_add(points.len() as u8);
        (unit.from, unit.course.leg) = (unit.position, None);
    }

    /// Drops the points the unit at `u` was to drive to before its route's
    /// own.
    pub(crate) fn drop_detours(&mut self, u: usize) {
        let unit = &mut self.units[u];
        let keep = (unit.course.path.len()).saturating_sub(usize::from(unit.course.detours));
        unit.course.path.truncate(keep);
        unit.course.sources.truncate(keep);
        unit.course.detours = 0;
        let from = unit.course.rejoin.take().unwrap_or(unit.position);
        (unit.from, unit.course.leg) = (from, None);
    }
}

/// The ways a unit at `at`, going `way` with its next point `next`, can
/// sidestep `obstacle`, shortest first, each at least `step` long:
/// square to the line to a round one's centre, or along either of a
/// rectangle's axes, each the way it was going.
fn sidesteps(
    obstacle: &Obstacle,
    at: [f32; 2],
    way: [f32; 2],
    next: [f32; 2],
    soft: f32,
    step: f32,
) -> Vec<[f32; 2]> {
    let off = displacement(obstacle.position, at);
    // Each a direction and how far it goes each way along it.
    let axes: Vec<([f32; 2], f32, f32)> = match obstacle.shape {
        Shape::Point | Shape::Circle { .. } => {
            let Some(across) = normalised([-off[1], off[0]]) else {
                return Vec::new();
            };
            let reach = bounding_radius(obstacle.shape) + soft;
            vec![(across, reach, reach)]
        }
        Shape::Rect { width, height } => {
            let [fx, fy] = obstacle.facing;
            let along = [fx, fy];
            let across = [fy, -fx];
            // Turned off the map's axes, it's cleared by its bounding
            // circle.
            let square = fx.abs().min(fy.abs()) <= SQUARE_TO_MAP;
            let half = |size: f32| match square {
                true => size / 2.0,
                false => bounding_radius(obstacle.shape),
            };
            // Its soft circle wholly short of a side, it has only as far
            // to go towards it as brings the circle to touch its line.
            let clear = |axis: [f32; 2], half: f32| {
                let p = dot(off, axis);
                let reach = half + soft;
                let past = reach + CORNER_CLEAR;
                let forward = if p < -reach { -reach - p } else { past - p };
                let backward = if p > reach { p - reach } else { past + p };
                (axis, forward, backward)
            };
            vec![clear(across, half(width)), clear(along, half(height))]
        }
    };
    let behind =
        |side: [f32; 2]| dot([next[0] - at[0] - side[0], next[1] - at[1] - side[1]], way) < 0.0;
    let mut options: Vec<[f32; 2]> = axes
        .into_iter()
        .filter_map(|(axis, forward, backward)| {
            // Pointed the way it was going.
            let (dir, there, back) = match dot(axis, way) >= 0.0 {
                true => (axis, forward, backward),
                false => ([-axis[0], -axis[1]], backward, forward),
            };
            let side =
                |d: [f32; 2], length: f32| [d[0] * length.max(step), d[1] * length.max(step)];
            let first = side(dir, there);
            let off_way = dot(dir, way) < FRAC_1_SQRT_2;
            let chosen = match off_way && behind(first) {
                false => (first, there),
                true => {
                    let other = side([-dir[0], -dir[1]], back);
                    match behind(other) && there <= back {
                        true => (first, there),
                        false => (other, back),
                    }
                }
            };
            // Already clear along it, it's no way round.
            (chosen.1 > 0.0).then_some(chosen.0)
        })
        .collect();
    options.sort_by(|a, b| libm::hypotf(a[0], a[1]).total_cmp(&libm::hypotf(b[0], b[1])));
    options
}

/// How much further out than its soft radius a unit's sidestep point is
/// from a rectangle's corner.
const CORNER_CLEAR: f32 = 0.0001;

/// The points a unit at `at`, going `way`, drives to on the sidestep
/// `side` round `obstacle`, if that works: its lines `clear`
/// ([movement#going-round]). The first is the sidestep's end pushed out
/// from a round obstacle's centre by `soft`, the unit's soft radius. For a
/// rectangle it's off a corner: where the end is nearest a side, the
/// corner that side ends in the way the unit was going; where it's
/// nearest a corner, that corner, or the end itself if the point off the
/// corner is under a `step` away, behind the unit or out of reach. A
/// first point square to the unit's way, or behind it, is followed by a
/// second, on past the obstacle.
///
/// [movement#going-round]: ../../../docs/spec/movement.toml
fn sidestep_points(
    obstacle: &Obstacle,
    at: [f32; 2],
    side: [f32; 2],
    way: [f32; 2],
    soft: f32,
    step: f32,
    clear: impl Fn(([f32; 2], [f32; 2])) -> bool,
) -> Option<Vec<[f32; 2]>> {
    let dir = normalised(side)?;
    let end = [at[0] + side[0], at[1] + side[1]];
    let turned = |[x, y]: [f32; 2]| [-y, x];
    let (point, level_with) = match obstacle.shape {
        Shape::Rect { width, height } => {
            let half = [width / 2.0, height / 2.0];
            let frame = |v: [f32; 2]| tgmap::to_local([0.0, 0.0], obstacle.facing, v);
            let placed = |v: [f32; 2]| tgmap::from_local(obstacle.position, obstacle.facing, v);
            let local = tgmap::to_local(obstacle.position, obstacle.facing, end);
            let beyond = [local[0].abs() - half[0], local[1].abs() - half[1]];
            let off = |corner: [f32; 2]| {
                let reach = soft + CORNER_CLEAR;
                let out = normalised(corner).map_or([0.0, 0.0], |[x, y]| [x * reach, y * reach]);
                placed([corner[0] + out[0], corner[1] + out[1]])
            };
            if beyond[0] > 0.0 && beyond[1] > 0.0 {
                let corner = [half[0].copysign(local[0]), half[1].copysign(local[1])];
                let point = off(corner);
                let to = displacement(at, point);
                let taken = distance(at, point) >= step && dot(to, way) >= 0.0;
                match taken && clear((at, point)) {
                    true => (point, placed(corner)),
                    false => (end, placed(corner)),
                }
            } else {
                // The side it's nearest, and the end of it the unit was
                // going towards; going dead along the sidestep, the end
                // a quarter turn from that.
                let i = usize::from(beyond[1] >= beyond[0]);
                let j = 1 - i;
                let going = frame(way)[j];
                let lean = match going.abs() > 1e-6 {
                    true => going,
                    false => frame(turned(dir))[j],
                };
                let mut corner = [0.0; 2];
                corner[i] = half[i].copysign(local[i]);
                corner[j] = half[j].copysign(lean);
                (off(corner), placed(corner))
            }
        }
        _ => {
            let out = heading(obstacle.position, end);
            let point = out.map_or(end, |[ox, oy]| [end[0] + ox * soft, end[1] + oy * soft]);
            (point, obstacle.position)
        }
    };
    if !clear((at, point)) {
        return None;
    }
    let mut points = vec![point];
    let to = heading(at, point);
    if to.is_none_or(|to| dot(to, way) < FRAC_1_SQRT_2) {
        // Square to the sidestep, on the side the unit was going, far
        // enough to come level with the obstacle's centre or corner.
        let across = turned(dir);
        let across = match dot(across, way) >= 0.0 {
            true => across,
            false => [-across[0], -across[1]],
        };
        let level = dot(displacement(point, level_with), across);
        let past = crate::geometry::ahead(point, across, level.max(step));
        if !clear((point, past)) {
            return None;
        }
        points.push(past);
    }
    Some(points)
}

#[cfg(test)]
mod tests {
    use tgdata::Shape;
    use tgmap::{Domain, Obstacle, Pathing, Tile};

    use super::*;
    use crate::testing::*;
    use crate::within;

    const BODY: Shape = Shape::Circle { radius: 1.0 };

    /// Lone tanks of `owner`'s at each of `at`, facing +y.
    fn tanks(owner: u32, at: &[[f32; 2]]) -> World {
        let orgs: Vec<_> = (at.iter().enumerate())
            .map(|(i, &p)| {
                let mut m = member(10 + i as u32, p, 2.0);
                (m.template, m.shape) = ("tank".into(), Some(BODY));
                organization(1 + i as u32, "tank", owner, m)
            })
            .collect();
        World::from_organizations(
            crate::Sides::default(),
            Pathing::uniform(20, Domain::Land),
            &orgs,
        )
    }

    /// Runs `w` for `seconds`, failing if the unit at `u` ever overlaps
    /// any of `obstacles`.
    fn run_clear(w: &mut World, u: usize, seconds: f32, obstacles: &[Obstacle]) {
        for _ in 0..steps_in(seconds) {
            w.tick();
            let unit = &w.units[u];
            let body = Obstacle::new(unit.position, unit.facing, BODY);
            let hit = obstacles.iter().find(|o| o.overlaps(&body));
            assert!(hit.is_none(), "into {hit:?} at {:?}", unit.position);
        }
    }

    fn body_of(w: &World, u: usize) -> Obstacle {
        Obstacle::new(w.units[u].position, w.units[u].facing, BODY)
    }

    const MAN: Shape = Shape::Circle { radius: 0.5 };

    /// [`world`]'s two soldiers, given bodies, with a house at `house`.
    fn housed(house: [f32; 2]) -> World {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        for unit in &mut w.units {
            unit.shape = Some(MAN);
        }
        let house = building(5, 8, house);
        w.pathing.block(house.obstacle.as_ref().unwrap());
        w.add_buildings(&[house]);
        w
    }

    #[test]
    fn a_member_whose_copied_leg_clips_a_building_comes_round_it() {
        // The right-hand man's line north runs along the house's edge, over
        // tiles it blocks; the leader's is clear.
        let mut w = housed([14.0, 20.0]);
        move_to(&mut w, 7, 0, [9.0, 30.0]);
        let house = w.buildings[0].obstacle.clone().unwrap();
        for _ in 0..steps_in(15.0) {
            w.tick();
            let unit = &w.units[1];
            let body = Obstacle::new(unit.position, unit.facing, MAN);
            assert!(!house.blocks(&body), "into it at {:?}", unit.position);
        }
        let at = w.units[1].position;
        assert!(within(at, [10.0, 30.0], 0.5), "{at:?}");
    }

    #[test]
    fn a_member_with_no_room_on_its_point_pulls_it_back_towards_its_leaders() {
        // Its point, 11,30, is in the house; the leader's, 9,30, isn't.
        let mut w = housed([13.0, 30.0]);
        w.organizations[0].travelling = true;
        let route = vec![[9.0, 50.0], [9.0, 30.0]];
        w.organizations[0].route = route.clone();
        w.take_copy(0, 0, 1, &route, ([11.0, 50.0], false), false);
        w.units[1].position = [11.0, 26.0];
        assert_eq!(w.units[1].course.path[1], [10.0, 30.0]);
        let around = Surroundings::new(&w);
        w.blocked(&around, 1, Blocker::Building(0));
        let next = w.units[1].course.path[1];
        assert!(
            next[0] < 10.0 && next[0] >= 9.0 && next[1] == 30.0,
            "{next:?}"
        );
        assert!(w.room_at(&around, 1, next, None));
    }

    #[test]
    fn what_stands_in_the_way_is_listed_again_only_when_it_changes() {
        let mut w = housed([10.0, 30.0]);
        let statics = |w: &World| w.statics.of(w);
        let all = |w: &World| {
            statics(w)
                .things
                .iter()
                .map(|(b, _)| *b)
                .collect::<Vec<_>>()
        };
        let first = statics(&w);
        assert!(Arc::ptr_eq(&first, &statics(&w)));
        w.scenery.push(first.things[0].1.clone());
        assert_eq!(all(&w), [Blocker::Building(0), Blocker::Scenery(0)]);
        let moved = [20.0, 30.0];
        w.buildings[0].obstacle.as_mut().unwrap().position = moved;
        assert_eq!(statics(&w).things[0].1.position, moved);
        w.buildings[0].obstacle = None;
        assert_eq!(all(&w), [Blocker::Scenery(0)]);
    }

    #[test]
    fn a_unit_blocked_short_of_the_building_its_going_onto_goes_round() {
        // Its only point is in the house it's going onto, the hut in its
        // way.
        let mut w = housed([10.0, 30.0]);
        let hut = building(3, 3, [10.0, 20.0]);
        w.pathing.block(hut.obstacle.as_ref().unwrap());
        w.add_buildings(&[hut]);
        w.units[0].position = [10.0, 16.0];
        let sent = |w: &mut World, onto| {
            w.units[0].take(vec![[10.0, 30.0]], true);
            w.units[0].course.onto = onto;
            let around = Surroundings::new(w);
            w.blocked(&around, 0, Blocker::Building(1));
            w.units[0].course.path.clone()
        };
        // Going round, it keeps the point and takes one of its own first.
        let path = sent(&mut w, Some(Target::Building(0)));
        assert_eq!(path[0], [10.0, 30.0], "{path:?}");
        assert!(w.units[0].course.detours > 0, "{path:?}");
        // Not going onto it, it has no room there, and the point's moved.
        let path = sent(&mut w, None);
        assert_ne!(path[0], [10.0, 30.0], "{path:?}");
        // Another building on the point still leaves it no room.
        let path = sent(&mut w, Some(Target::Building(1)));
        assert_ne!(path[0], [10.0, 30.0], "{path:?}");
    }

    #[test]
    fn a_sidestep_round_a_square_is_to_a_point_off_one_of_its_corners() {
        // A house from 7 to 13 across and 17 to 23 up, a man of soft
        // radius 0.5 below its south side, going north.
        let house = Obstacle::new(
            [10.0, 20.0],
            [0.0, -1.0],
            Shape::Rect {
                width: 6.0,
                height: 6.0,
            },
        );
        let (at, north) = ([9.0, 16.0], [0.0, 1.0]);
        let out = (0.5 + CORNER_CLEAR) * FRAC_1_SQRT_2;
        let near = |a: [f32; 2], b: [f32; 2]| within(a, b, 1e-4);
        // Along the side to past its west end: off the south-west corner,
        // then north to come level with it.
        let points = sidestep_points(&house, at, [-2.5, 0.0], north, 0.5, 0.1, |_| true).unwrap();
        assert_eq!(points.len(), 2, "{points:?}");
        assert!(near(points[0], [7.0 - out, 17.0 - out]), "{points:?}");
        assert!(near(points[1], [7.0 - out, 17.0]), "{points:?}");
        // The line there blocked, the sidestep's own end serves, if the
        // way to it is clear.
        let end_only = |(_, to): ([f32; 2], [f32; 2])| to[1] <= 16.0;
        let points = sidestep_points(&house, at, [-2.5, 0.0], north, 0.5, 0.1, end_only);
        assert_eq!(points, None);
        let not_corner = |(_, to): ([f32; 2], [f32; 2])| !near(to, [7.0 - out, 17.0 - out]);
        let points = sidestep_points(&house, at, [-2.5, 0.0], north, 0.5, 0.1, not_corner).unwrap();
        assert!(near(points[0], [6.5, 16.0]), "{points:?}");
        // Straight at the side, the end nearest that side: off the corner
        // a quarter turn from the way it's going.
        let points = sidestep_points(&house, at, [0.0, 0.5], north, 0.5, 0.1, |_| true).unwrap();
        assert!(near(points[0], [7.0 - out, 17.0 - out]), "{points:?}");
        // Leaning east, it's the east corner.
        let east = normalised([1.0, 1.0]).unwrap();
        let points = sidestep_points(&house, at, [0.0, 0.5], east, 0.5, 0.1, |_| true).unwrap();
        assert!(near(points[0], [13.0 + out, 17.0 - out]), "{points:?}");
    }

    #[test]
    fn a_member_gives_its_point_up_when_its_leaders_has_no_room_either() {
        let mut w = housed([10.0, 30.0]);
        w.organizations[0].travelling = true;
        let route = vec![[9.0, 30.0]];
        w.organizations[0].route = route.clone();
        w.take_copy(0, 0, 1, &route, ([11.0, 30.0], false), false);
        w.units[1].position = [11.0, 20.0];
        let around = Surroundings::new(&w);
        w.blocked(&around, 1, Blocker::Building(0));
        // Its last, out of reach, ends its move where it stands.
        let unit = &w.units[1];
        assert!(unit.course.goal.is_none() && !unit.moving());
    }

    #[test]
    fn units_go_round_one_standing_in_their_way() {
        let mut w = tanks(7, &[[10.0, 10.0], [10.0, 16.0]]);
        move_to(&mut w, 7, 0, [10.0, 22.0]);
        let standing = body_of(&w, 1);
        run_clear(&mut w, 0, 15.0, &[standing]);
        assert!(
            within(w.units[0].position, [10.0, 22.0], 0.5),
            "at {:?}",
            w.units[0].position
        );
    }

    #[test]
    fn friendly_regiments_on_the_move_pass_through_each_other() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let mut other = tanks(7, &[[10.0, 12.0]]).organizations[0].clone();
        other.units = vec![2];
        w.units.push(tanks(7, &[[10.0, 12.0]]).units[0].clone());
        w.units[2].organization = 1;
        w.units[0].shape = Some(BODY);
        // A second regiment of two, sharing the first's map.
        w.organizations.push(other);
        w.units[2].template = "soldier".into();
        let mut extra = w.units[2].clone();
        extra.position = [30.0, 30.0];
        w.units.push(extra);
        w.organizations[1].units.push(3);
        let probe = |w: &World| {
            let around = Surroundings::new(w);
            let units = |v: usize| (v != 0).then(|| &w.units[v]);
            let to = ([10.0, 10.5], [0.0, 1.0]);
            around.blocker(&w.pathing, units, &w.units[0], to, None, Others::All)
        };
        assert_eq!(probe(&w), Some(Blocker::Unit(2)));
        w.organizations[0].travelling = true;
        assert_eq!(probe(&w), Some(Blocker::Unit(2)), "one still");
        w.organizations[1].travelling = true;
        assert_eq!(probe(&w), None);
        // Nor does one walking out of where it was recruited, unless it's
        // bound for a rally point.
        w.organizations[1].travelling = false;
        assert_eq!(probe(&w), Some(Blocker::Unit(2)));
        w.organizations[1].task.rally = Some([30.0, 30.0]);
        assert_eq!(probe(&w), None);
    }

    #[test]
    fn a_unit_waits_behind_one_going_its_way_a_little_slower() {
        let mut w = tanks(7, &[[10.0, 10.0], [10.0, 12.1]]);
        w.units[1].take(vec![[10.0, 30.0]], false);
        w.units[0].take(vec![[10.0, 30.0]], false);
        (w.units[0].speed, w.units[1].speed) = (2.0, 1.9);
        let around = Surroundings::new(&w);
        w.blocked(&around, 0, Blocker::Unit(1));
        assert_eq!(w.units[0].course.wait, WAIT_BEHIND);
        // One as fast it follows a step at a time.
        w.units[0].course.wait = 0.0;
        w.units[1].speed = 2.0;
        w.blocked(&around, 0, Blocker::Unit(1));
        assert_eq!(w.units[0].course.wait, 0.0);
        assert!(w.units[0].short_route_at.is_none());
    }

    #[test]
    fn a_unit_works_its_way_round_one_crossing_close_by() {
        let mut w = tanks(7, &[[10.0, 10.0], [10.0, 12.5]]);
        w.units[1].take(vec![[30.0, 12.5]], false);
        w.units[0].take(vec![[10.0, 30.0]], false);
        w.units[1].facing = [1.0, 0.0];
        let around = Surroundings::new(&w);
        w.blocked(&around, 0, Blocker::Unit(1));
        assert_eq!(w.units[0].short_route_at, Some(w.time));
    }

    /// A corridor of land 4 wide up x = 8 to 12, water either side.
    fn corridor() -> Pathing {
        let mut pathing = Pathing::uniform(20, Domain::Naval);
        for y in 0..20 {
            for x in 4..6 {
                pathing.set(Tile::new(x, y), Domain::Land);
            }
        }
        pathing
    }

    /// [movement#beside-destination-settles]: going round a soldier of
    /// another regiment standing beside its place leaves that place behind,
    /// so a member sent there settles within a few seconds rather than
    /// circling it ([movement#blocked-beside-destination]).
    ///
    /// [movement#beside-destination-settles]: ../../../docs/spec/movement.toml
    /// [movement#blocked-beside-destination]: ../../../docs/spec/movement.toml
    #[test]
    fn a_member_blocked_beside_its_place_by_one_standing_settles() {
        for side in [[0.45, 0.38], [-0.45, 0.38], [0.3, 0.51], [0.55, 0.22]] {
            let place = [11.0, 14.0];
            let mut squad = organization(1, "squad", 7, member(2, [9.0, 10.0], 3.0));
            squad.members.push(member(3, [11.0, 10.0], 2.0));
            squad.formations[0].offsets = vec![[-1.0, 0.0], [1.0, 0.0]];
            let standing = [place[0] + side[0], place[1] + side[1]];
            let other = organization(4, "squad", 7, member(5, standing, 3.0));
            let mut w = World::from_organizations(
                crate::Sides::default(),
                Pathing::uniform(20, Domain::Land),
                &[squad, other],
            );
            for unit in &mut w.units {
                unit.shape = Some(MAN);
            }
            w.take_place(1, place, [0.0, 1.0], false);
            run_until(&mut w, 6.0, |w| {
                w.units[1].course.detours > 0 || !w.units[1].moving()
            });
            assert!(w.units[1].course.detours > 0, "{side:?}: never went round");
            // Each time round leaves its place behind, and it plans again
            // from where it stands, until it has arrived or tried enough.
            run_until(&mut w, 6.0, |w| !w.units[1].moving());
            let unit = &w.units[1];
            // Planned no more than three times ([movement#plan-limit]).
            //
            // [movement#plan-limit]: ../../../docs/spec/movement.toml
            assert!(unit.ways <= 3, "{side:?}: {}", unit.ways);
            // Arrived, or given up where it stopped, clear of the other.
            let apart = distance(unit.position, w.units[2].position);
            assert!(apart >= 1.0 - 1e-3, "{side:?}: {apart}");
        }
    }

    #[test]
    fn a_unit_drives_through_a_friend_standing_where_it_cant_get_round() {
        let mut w = tanks(7, &[[10.0, 10.0], [10.0, 14.0]]);
        w.pathing = corridor();
        move_to(&mut w, 7, 0, [10.0, 22.0]);
        run_until(&mut w, 10.0, |w| !w.units[0].ignoring.is_empty());
        run(&mut w, 15.0);
        assert!(
            within(w.units[0].position, [10.0, 22.0], 0.5),
            "at {:?}",
            w.units[0].position
        );
    }

    #[test]
    fn a_vehicle_facing_a_friend_is_pointed_at_its_sidestep_point_and_goes() {
        // A friend standing right in front of it, its destination well
        // round to its right, and a turn too wide to make where it is.
        let mut w = tanks(7, &[[20.0, 20.0], [18.77, 18.36]]);
        w.units[0].facing = normalised([-0.6, -0.8]).unwrap();
        w.units[0].turn_radius = 3.0;
        move_to(&mut w, 7, 0, [4.0, 24.0]);
        run_until(&mut w, 2.0, |w| w.units[0].course.detours > 0);
        // No turn begun early before a point on its way round: it faces
        // the point from the next step, and drives right up to it.
        let point = *w.units[0].course.path.last().unwrap();
        w.tick();
        let unit = &w.units[0];
        let to = crate::heading(unit.from, point).unwrap();
        assert!(dot(unit.facing, to) > 0.999, "{:?} {to:?}", unit.facing);
        assert_eq!(unit.course.path.last(), Some(&point));
        run(&mut w, 20.0);
        let at = w.units[0].position;
        assert!(within(at, [4.0, 24.0], 0.5), "at {at:?}");
    }

    #[test]
    fn a_unit_drives_through_two_friends_standing_abreast() {
        // Each is let through for its own while, the second not taking
        // the first's place.
        let mut w = tanks(7, &[[10.0, 10.0], [9.0, 14.0], [11.0, 14.0]]);
        w.pathing = corridor();
        move_to(&mut w, 7, 0, [10.0, 22.0]);
        run_until(&mut w, 10.0, |w| w.units[0].ignoring.len() == 2);
        let mut through: Vec<_> = w.units[0].ignoring.iter().map(|&(v, _)| v).collect();
        through.sort();
        assert_eq!(through, [1, 2]);
        run(&mut w, 15.0);
        let at = w.units[0].position;
        assert!(within(at, [10.0, 22.0], 0.5), "at {at:?}");
        assert!(w.units[0].ignoring.is_empty());
    }

    #[test]
    fn a_unit_works_its_way_out_of_a_cup_it_cant_sidestep_out_of() {
        let mut w = tanks(7, &[[10.0, 10.0]]);
        let wall =
            |x, y, width, height| Obstacle::new([x, y], [0.0, 1.0], Shape::Rect { width, height });
        let cup = [
            wall(10.0, 16.0, 10.0, 1.0),
            wall(5.5, 12.0, 1.0, 8.0),
            wall(14.5, 12.0, 1.0, 8.0),
        ];
        w.scenery.extend(cup.iter().cloned());
        move_to(&mut w, 7, 0, [10.0, 24.0]);
        run_clear(&mut w, 0, 40.0, &cup);
        assert!(
            within(w.units[0].position, [10.0, 24.0], 0.5),
            "at {:?}",
            w.units[0].position
        );
    }

    /// [movement#blocked-until-free]: a truck sent to unpack, facing its
    /// leg's heading in a gap between two buildings with one of them across
    /// that heading and the gap too narrow to go round in, works a
    /// short-range route out rather than carry on into it, however clear
    /// the way to its spot, and unpacks there.
    ///
    /// [movement#blocked-until-free]: ../../../docs/spec/movement.toml
    #[test]
    fn a_truck_facing_a_building_across_its_way_in_a_gap_gets_out_to_unpack() {
        let mut t = truck();
        t.owner = 7;
        t.place([25.3, 23.3], [0.0, 1.0]);
        let m = &mut t.members[0];
        m.shape = Some(Shape::Circle { radius: 0.65 });
        m.fighter.as_mut().unwrap().soft = Shape::Circle { radius: 1.68 };
        let pathing = Pathing::uniform(30, Domain::Land);
        let mut w = World::from_organizations(crate::Sides::default(), pathing, &[t]);
        let hq = |x, y| {
            let shape = Shape::Rect {
                width: 10.0,
                height: 10.0,
            };
            Obstacle::new([x, y], [0.0, -1.0], shape)
        };
        // And a post further along the gap, across the way out along it.
        let post = Obstacle::new([21.5, 22.7], [0.0, 1.0], Shape::Circle { radius: 0.3 });
        let around = [hq(25.0, 17.0), hq(21.0, 29.0), post];
        for o in &around {
            w.pathing.block(o);
        }
        w.scenery.extend(around.iter().cloned());
        let to = [8.0, 26.0];
        let unpack = crate::Command::Unpack {
            organization: 0,
            at: to,
            facing: [0.0, 1.0],
        };
        w.apply(7, unpack).unwrap();
        w.tick();
        // Swung round onto a leg whose heading, made from back where the
        // leg began, runs into the building above it.
        let heading = normalised([-0.907, 0.421]).unwrap();
        let unit = &mut w.units[0];
        (unit.position, unit.facing) = ([25.3, 23.28], heading);
        unit.turn_radius = 3.0;
        unit.course.path = vec![to];
        unit.course.detours = 0;
        unit.course.leg = Some(crate::Leg {
            heading,
            aim: to,
            snapped: false,
        });
        run_until(&mut w, 30.0, |w| !w.buildings.is_empty());
        assert!(crate::distance(w.buildings[0].position, to) < 0.1);
    }
}
