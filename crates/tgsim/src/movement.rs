//! Units moving: finding their way, driving each leg and keeping their
//! places in their organization's formation.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::f32::consts::FRAC_PI_4;

use tgdata::{Id, Shape};
use tgmap::pathing::CELL_SIZE;
use tgmap::{Obstacle, Pathing, Tile};

use crate::astray::Errand;
use crate::bumping::{Blocker, Others, Surroundings};
use crate::value::MULTIPLY_FLOOR;

use crate::{
    ARRIVAL_REACH, Banner, Course, EXACT_REACH, Leg, NotYours, Order, Trailer, Unit, World, ahead,
    cross, displacement, distance, dot, heading, next_chance, normalised, path, rotated,
    turn_between, within, within_strictly,
};

/// How near a unit's destination is for a move that has to end right there
/// to go straight at it.
const STRAIGHT_REACH: f32 = 3.0;

/// How far an organization is sent from where it was headed before the
/// move sets it off along a route.
pub(crate) const SETTING_OFF: f32 = 0.5;

/// How many times a unit finds a way to a destination before giving up on
/// stopping there.
const WAYS_TRIED: u8 = 3;

/// Game seconds from a regiment's look that sends its leader again along
/// the route it has, or sets off afresh in a new formation, to its next.
const RESENT_LOOK: f32 = 2.0;

/// How near the end of the leg it's driving a unit has to come for the leg
/// to end there and then.
const AT_AIM: f32 = 0.01;

/// How near two points have to be to be taken as the same one: a route's
/// corners, or a spot and where a unit stands.
pub(crate) const SAME_POINT: f32 = 0.0002;

/// The least speed a regiment hands its members that has them move.
const REGIMENT_SPEED_MIN: f32 = 0.1;

/// How far to the side of its leg a unit gets before making for it again.
const OFF_LINE: f32 = 1.0;

/// The fewest and most seconds between a driving unit's looks at its
/// move, and on a leg it's driving straight for a spot of its own.
const LOOKS: [f32; 2] = [1.0, 1.3];
/// How far from where it stands a herd's member may first wander as it
/// sets off ([movement#herding-formation-routes]).
const HERD_MILLING: f32 = 5.0;
/// How far ahead, in seconds at its speed, a unit looking at its move
/// sweeps its shape for enemies it would run into.
pub(crate) const SWEEP: f32 = 1.5;
const LOOKS_STRAIGHT: [f32; 2] = [0.3, 0.6];

/// The pace, in world units a second, at or below which a member ahead of
/// its place stands until it comes.
const WAITING_PACE: f32 = 0.2;

/// How near the corner at the end of its leg a member keeping its place
/// starts counting its place's sideways offset in.
const CORNER_REACH: f32 = 6.0;

/// How much further than its regiment a member on a detour has to go to
/// go flat out.
const DETOUR_CATCHING_UP: f32 = 4.0;

/// How far at a time a member pulls a point of its route it has no room
/// on back towards its leader's.
pub(crate) const PULL_BACK: f32 = 0.5;

/// Something a tick moves, drawn between where it was and where it is.
pub trait Moved {
    /// Where it was a tick ago, and where it is.
    fn moved(&self) -> ([f32; 2], [f32; 2]);

    /// Where to draw it a fraction `t` of the way through the tick that
    /// moved it.
    fn drawn_at(&self, t: f32) -> [f32; 2] {
        let (from, to) = self.moved();
        crate::lerp(from, to, t)
    }
}

impl Trailer {
    pub(crate) fn new(trailer: &tgmap::Trailer, position: [f32; 2], facing: [f32; 2]) -> Trailer {
        let (position, facing) = match trailer.placed {
            Some((_, at, way)) => (at, normalised(way).unwrap_or(facing)),
            None => {
                // Straight behind it.
                let hitch = tgmap::from_local(position, facing, trailer.hitch);
                (coupled(hitch, facing, trailer.coupling), facing)
            }
        };
        let towed =
            (trailer.trailer.as_deref()).map(|t| Box::new(Trailer::new(t, position, facing)));
        Trailer {
            template: trailer.template.clone(),
            position,
            previous: position,
            facing,
            hitch: trailer.hitch,
            coupling: trailer.coupling,
            trailer: towed,
        }
    }

    /// Stands it straight behind its unit, and what it tows behind it.
    pub(crate) fn behind(&mut self, position: [f32; 2], facing: [f32; 2]) {
        let hitch = tgmap::from_local(position, facing, self.hitch);
        self.position = coupled(hitch, facing, self.coupling);
        self.previous = self.position;
        self.facing = facing;
        if let Some(t) = &mut self.trailer {
            t.behind(self.position, facing);
        }
    }

    /// Turns to point at its unit's hitch, and moves so that its coupling
    /// meets it, what it tows following it in turn.
    fn follow(&mut self, position: [f32; 2], facing: [f32; 2]) {
        self.previous = self.position;
        let hitch = tgmap::from_local(position, facing, self.hitch);
        self.facing = heading(self.position, hitch).unwrap_or(self.facing);
        self.position = coupled(hitch, self.facing, self.coupling);
        if let Some(t) = &mut self.trailer {
            t.follow(self.position, self.facing);
        }
    }
}

impl Moved for Trailer {
    fn moved(&self) -> ([f32; 2], [f32; 2]) {
        (self.previous, self.position)
    }
}

/// Where a trailer facing `facing` stands with its `coupling` on `hitch`.
fn coupled(hitch: [f32; 2], facing: [f32; 2], [x, y]: [f32; 2]) -> [f32; 2] {
    tgmap::from_local(hitch, facing, [-x, -y])
}

/// `points`, each taken along its leg's heading in `headings`, moved by
/// `local` (x to the right and y ahead), each corner where the legs so
/// moved meet.
fn fitted(points: &[[f32; 2]], headings: &[[f32; 2]], local: [f32; 2]) -> Vec<[f32; 2]> {
    let mut moved: Vec<[f32; 2]> = (points.iter().zip(headings))
        .map(|(&p, &h)| tgmap::from_local(p, h, local))
        .collect();
    for i in 0..moved.len().saturating_sub(1) {
        let (a, h) = (moved[i], headings[i]);
        let (b, k) = (moved[i + 1], headings[i + 1]);
        let across = cross(h, k);
        if across.abs() > 1e-4 {
            let t = cross(displacement(a, b), k) / across;
            moved[i] = ahead(a, h, t);
        }
    }
    moved
}

/// How near its destination a unit has to come to have got there, for a
/// move that has to end right there if `exact`.
fn arrival_reach(exact: bool) -> f32 {
    if exact { EXACT_REACH } else { ARRIVAL_REACH }
}

/// How far `at` is from being level with `aim`, going along `heading`.
fn left_to(at: [f32; 2], aim: [f32; 2], heading: [f32; 2]) -> f32 {
    dot(displacement(at, aim), heading)
}

/// How far it is from `from` along `points`, next point last.
fn length_along(from: [f32; 2], points: &[[f32; 2]]) -> f32 {
    let mut at = from;
    let mut left = 0.0;
    for &p in points.iter().rev() {
        left += crate::distance(at, p);
        at = p;
    }
    left
}

impl Unit {
    /// Its blocking shape where this step's travel takes it, if it's
    /// driving and takes up ground.
    pub(crate) fn next_step(&self, step: f32) -> Option<Obstacle> {
        let shape = self.shape?;
        let travel = self.step_travel(step);
        // Only its own driving runs into anything.
        if self.course.path.is_empty() || travel <= 0.0 {
            return None;
        }
        let at = ahead(self.position, self.facing, travel);
        Some(Obstacle::new(at, self.facing, shape))
    }

    /// Its blocking shape swept ahead along its leg as far as it would go
    /// in [`SWEEP`] at its speed, at least a step's travel and no further
    /// than its next route point, as it looks at its move while driving
    /// straight along the leg: a band and the shape at each end.
    pub(crate) fn sweep(&self, step: f32) -> Vec<Obstacle> {
        let (Some(shape), Some(leg), Some(&next)) =
            (self.shape, self.course.leg, self.course.path.last())
        else {
            return Vec::new();
        };
        let travel = self.step_travel(step);
        if self.look > 0.0 || travel <= 0.0 || self.facing != leg.heading {
            return Vec::new();
        }
        let far = (self.speed * self.course.pace * SWEEP)
            .min(distance(self.position, next))
            .max(travel);
        let end = ahead(self.position, leg.heading, far);
        let mid = ahead(self.position, leg.heading, far / 2.0);
        vec![
            Obstacle::new(self.position, leg.heading, shape),
            Obstacle::new(mid, leg.heading, band(shape, far)),
            Obstacle::new(end, leg.heading, shape),
        ]
    }

    /// How far it travels in a step of `step` seconds at its speed.
    fn step_travel(&self, step: f32) -> f32 {
        self.speed * self.course.pace * step
    }

    pub fn moving(&self) -> bool {
        !self.course.path.is_empty()
    }

    /// World units a second it's travelling at: its speed as its place in
    /// its regiment paces it.
    pub fn travel_speed(&self) -> f32 {
        self.speed * self.course.pace
    }

    /// Whether it's walking: set off along its route and not stood still
    /// since, which it plays its move animation for
    /// ([stances](../../../docs/spec/stances.toml#move-ends-animation)).
    pub fn walking(&self) -> bool {
        self.set_off && self.moving()
    }

    /// Ends what it was playing as it sets off with its first step,
    /// taking up any stance that was waiting on that. A trigger's animation
    /// cut short leaves it locked
    /// ([triggers](../../../docs/spec/triggers.toml#actor-performs-animation)).
    fn take_first_step(&mut self) {
        if !self.set_off {
            self.set_off = true;
            (self.playing, self.idle_until, self.performing) = (0.0, None, None);
            self.take_due_stance(0.0);
        }
    }

    /// Whether it's still on the map and in one piece.
    pub fn alive(&self) -> bool {
        self.died.is_none() && self.left.is_none() && !self.awaited
    }

    /// Whether it's using an ability at `now`: turning to use it, or not yet
    /// done with it.
    pub(crate) fn in_use(&self, now: f32) -> bool {
        self.using.is_some() || now < self.used_till
    }

    /// Whether it's in the air: flying, falling under its parachute or
    /// falling shot down, alive or not.
    pub fn in_air(&self) -> bool {
        self.aloft || self.descent.is_some()
    }

    /// Has it let go of what it's fighting, closing in on or shelling.
    pub(crate) fn drop_work(&mut self) {
        (self.target, self.closing, self.shelling) = (None, None, None);
    }

    pub(crate) fn die(&mut self, time: f32) {
        self.health = 0.0;
        self.died = Some(time);
        self.cut_attack();
        self.besieged = None;
        self.halt();
        self.speed = 0.0;
        self.target = None;
    }

    /// How far it has left to go along its path.
    pub(crate) fn route_left(&self) -> f32 {
        length_along(self.position, &self.course.path)
    }

    /// How far it has left to go along its leader's route: to the leader's
    /// point its next waypoint was made from, and on along the leader's
    /// points from there; on a way of its own, along its path.
    fn left_along_leaders(&self) -> f32 {
        if self.course.sources.is_empty() {
            return self.route_left();
        }
        length_along(self.position, &self.course.sources)
    }

    /// Sets it off along `path`, next waypoint last, to stop at its end.
    pub(crate) fn take(&mut self, path: Vec<[f32; 2]>, exact: bool) {
        // Being sent somewhere is a new order, which bombarding gives way to.
        self.shelling = None;
        (self.walking_out, self.walked_out_of, self.rejoins) = (false, None, false);
        // Setting off cuts short what it's using, rather than waiting on it;
        // being sent right where it stands isn't setting off.
        if (path.iter()).any(|&p| !within(p, self.position, SAME_POINT)) {
            self.drop_use();
            self.told = false;
        }
        let goal = path.first().copied();
        self.course = Course {
            path,
            goal,
            ..Course::default()
        };
        self.from = self.position;
        self.exact = exact;
        self.ways = 1;
        self.look = 0.0;
        self.kept_up = None;
        self.stage_done = false;
        self.approaching = None;
        // A new route may be gone round something on at once.
        self.short_route_at = None;
    }

    /// Sets it off along `route` to stop at `goal`, which is where it's
    /// judged to have got to, wherever the route ends.
    pub(crate) fn take_route(&mut self, route: Route, goal: [f32; 2], exact: bool) {
        // Another way to the same place is the same move.
        let same = self.course.goal == Some(goal);
        let (walking_out, kept_up) = (self.walking_out && same, self.kept_up.filter(|_| same));
        let walked_out_of = self.walked_out_of.filter(|_| same);
        let rejoins = self.rejoins && same;
        self.take(route.points, exact);
        (self.walking_out, self.kept_up) = (walking_out, kept_up);
        (self.walked_out_of, self.rejoins) = (walked_out_of, rejoins);
        self.course.goal = Some(goal);
        (self.course.stage, self.course.straight) = (route.stage, route.straight);
        self.course.stage_area = route.area;
    }

    /// Passes its next waypoint.
    fn pass(&mut self) {
        if let Some(next) = self.course.path.pop() {
            self.from = next;
        }
        self.course.sources.truncate(self.course.path.len());
        self.course.detours = self.course.detours.saturating_sub(1);
        // Past its last point on the way round, it drives on along its
        // route's own heading, so going round can leave the next point
        // behind ([movement#blocked-beside-destination]).
        //
        // [movement#blocked-beside-destination]: ../../../docs/spec/movement.toml
        if self.course.detours == 0
            && let Some(from) = self.course.rejoin.take()
        {
            self.from = from;
        }
    }

    /// Drops the use it has under way: a shot not yet gone off never
    /// goes, nor a heal, leaving the ability charged and any turret where
    /// it's got to, and it no longer stands still or waits for the rest of it.
    pub(crate) fn drop_use(&mut self) {
        self.cut_attack();
        if self.busy == self.used_till {
            self.busy = 0.0;
        }
        self.used_till = 0.0;
    }

    /// Forgets the shot it has yet to fire or heal yet to give, and has its
    /// attack never reach its end.
    pub(crate) fn cut_attack(&mut self) {
        (self.using, self.mending) = (None, None);
        if let Some(attack) = &mut self.attack {
            attack.ends = f32::INFINITY;
        }
    }

    /// Stops it where it is, with nowhere left to go.
    pub(crate) fn halt(&mut self) {
        self.course = Course::default();
        self.set_off = false;
    }

    /// Stands it at `at` facing `facing` as if just made: still, with
    /// nowhere to go, nothing fired on and its weapons ready.
    pub(crate) fn stand_at(&mut self, at: [f32; 2], facing: [f32; 2]) {
        self.position = at;
        self.previous = at;
        self.stepped_from = None;
        self.facing = facing;
        self.end_facing = facing;
        self.halt();
        self.with = None;
        self.speed = 0.0;
        self.closing = None;
        self.busy = 0.0;
        self.decided = 0.0;
        self.met = None;
        self.using = None;
        self.used_till = 0.0;
        self.told = false;
        self.turrets.clear();
        self.target = None;
        (self.shot, self.shot_at, self.attack) = (None, None, None);
        self.mending = None;
        self.fired_ago.fill(f32::INFINITY);
        if let Some(t) = &mut self.trailer {
            t.behind(at, facing);
        }
    }

    /// The middle of the tightest circle it can turn to its left, for a
    /// positive `side`, or its right.
    fn turning_circle(&self, side: f32) -> [f32; 2] {
        let [x, y] = self.position;
        let [fx, fy] = self.facing;
        let r = self.turn_radius.copysign(side);
        [x - fy * r, y + fx * r]
    }

    /// Whether `at` is somewhere it can't turn onto: inside the tightest
    /// circle it can turn either way.
    fn too_tight(&self, at: [f32; 2]) -> bool {
        let r = self.turn_radius;
        r > 0.0
            && [1.0, -1.0]
                .iter()
                .any(|&side| within_strictly(self.turning_circle(side), at, r))
    }

    /// The way on from its next waypoint, along the leg after it: past a
    /// point lying on that waypoint, along the leg after that. None with
    /// no leg after it.
    fn onward(&self) -> Option<[f32; 2]> {
        let n = self.course.path.len();
        let next = *self.course.path.last()?;
        let after = self.course.path[n.checked_sub(2)?];
        let (from, to) = match within(next, after, SAME_POINT) {
            true => (after, self.course.path[n.checked_sub(3)?]),
            false => (next, after),
        };
        heading(from, to)
    }

    /// Whether it's driving straight for a spot of its own: a destination
    /// close by, the dash of a detour, or a point on its way round
    /// something ([movement#sidestep-legs]).
    ///
    /// [movement#sidestep-legs]: ../../../docs/spec/movement.toml
    fn going_straight(&self) -> bool {
        self.course.straight || self.course.detour || self.course.detours > 0
    }

    /// Takes up the leg to its next waypoint, passing over the waypoints
    /// it's already level with or past, or within `reach` of. The leg ends
    /// short of a corner by the room it takes to turn it.
    fn take_leg(&mut self, reach: f32) {
        while self.course.leg.is_none() {
            let Some(&next) = self.course.path.last() else {
                return;
            };
            let heading = heading(self.from, next).unwrap_or(self.facing);
            let lead = match self.onward() {
                Some(onward) if self.turn_radius > 0.0 && !self.going_straight() => {
                    let cos = dot(heading, onward);
                    let sin = cross(heading, onward).abs();
                    // The tangent of half the angle between the two legs.
                    self.turn_radius * sin / (1.0 + cos)
                }
                _ => 0.0,
            };
            // A way straight back has no half angle: as for one nearly
            // straight back, the turn begins before the waypoint, so it's
            // passed.
            if lead.is_nan() {
                self.pass();
                continue;
            }
            let aim = ahead(next, heading, -lead);
            // Level with or past the point itself, not its aim, it's
            // skipped.
            let left = left_to(self.position, next, heading);
            if left <= 0.0 || within(self.position, aim, reach) {
                self.pass();
                continue;
            }
            self.course.leg = Some(Leg {
                heading,
                aim,
                snapped: self.course.path.len() == 1 && self.too_tight(next),
            });
        }
    }

    /// Plays out a tick of heading along its path at up to `top` speed: it
    /// turns toward its leg's heading as fast as it can, speeds up toward
    /// `top` and goes the way it faces, until it's level with the leg's
    /// end, however far to the side that leaves it. It never slows to turn.
    /// It turns at a fixed rate whatever its speed, `own` top speed over its
    /// radius, so at that speed it keeps to its turning circle. Whether
    /// it's time it looked at how its move is going, or what `blocker`
    /// finds in the way of its step, which it doesn't take, looking again
    /// at once.
    pub(crate) fn drive(
        &mut self,
        (top, own): (f32, f32),
        reach: f32,
        step: f32,
        blocker: impl Fn(&Unit, [f32; 2], [f32; 2]) -> Option<Blocker>,
    ) -> Result<bool, Blocker> {
        self.take_leg(reach);
        let Some(leg) = self.course.leg.filter(|_| !self.course.path.is_empty()) else {
            self.speed = 0.0;
            return Ok(false);
        };
        // Stopped for a while, it looks again when the while is up.
        if self.course.wait > 0.0 {
            self.speed = 0.0;
            self.course.wait = (self.course.wait - step).max(0.0);
            return Ok(self.course.wait == 0.0);
        }
        // Waiting for its place, it still looks again when its time comes.
        if self.course.pace <= 0.0 {
            self.speed = 0.0;
            self.look = (self.look - step).max(0.0);
            return Ok(false);
        }
        // What it overlaps as the step begins, before it turns, is no
        // obstacle to it.
        let began = self.facing;
        // On its way round something it's pointed at its next point at
        // once, however it turns ([movement#sidestep-legs]).
        //
        // [movement#sidestep-legs]: ../../../docs/spec/movement.toml
        let round = self.course.detours > 0;
        match leg.snapped || round || self.turn_radius <= 0.0 {
            true => self.facing = leg.heading,
            false => {
                steer(&mut self.facing, leg.heading, own / self.turn_radius * step);
            }
        }
        self.speed = match self.speed < top && self.acceleration > 0.0 {
            true => (self.speed + self.acceleration * step).min(top),
            false => top,
        };
        let travel = self.step_travel(step);
        let left = left_to(self.position, leg.aim, leg.heading);
        let ends = left <= travel;
        // Only one going straight along the leg stops level with its end.
        let go = match ends && self.facing == leg.heading {
            true => left.max(0.0),
            false => travel,
        };
        let to = ahead(self.position, self.facing, go);
        if go > 0.0
            && let Some(b) = blocker(self, to, began)
        {
            self.look = 0.0;
            return Err(b);
        }
        // What a recruit was made over stays excused through its walk out.
        if !self.walking_out {
            self.stepped_from = Some((self.position, self.facing));
        }
        if go > 0.0 {
            self.take_first_step();
        }
        self.position = to;
        if ends || within(self.position, leg.aim, AT_AIM) {
            self.pass();
            // Past a point on its way round, the next such point within a
            // step of where it stands goes too.
            while round
                && self.course.detours > 0
                && (self.course.path.last()).is_some_and(|&p| within(self.position, p, travel))
            {
                self.pass();
            }
            self.course.leg = None;
            self.course.detour = false;
            if self.course.path.is_empty() {
                self.speed = 0.0;
            }
            return Ok(false);
        }
        self.look = (self.look - step).max(0.0);
        Ok(self.look == 0.0)
    }
}

/// What `shape` covers driven `far` the way it faces, but for a round
/// one's ends.
pub(crate) fn band(shape: Shape, far: f32) -> Shape {
    let (width, height) = match shape {
        Shape::Rect { width, height } => (width, height + far),
        Shape::Circle { radius } => (2.0 * radius, far),
        Shape::Point => (0.0, far),
    };
    Shape::Rect { width, height }
}

/// `point`, then spots back towards `towards` `step` at a time, ending
/// at `towards`: where a point a unit has no room on is pulled back to.
pub(crate) fn pulled_back(
    point: [f32; 2],
    towards: [f32; 2],
    step: f32,
) -> impl Iterator<Item = [f32; 2]> {
    let apart = crate::distance(point, towards);
    let steps = (apart / step).ceil() as u32;
    (0..=steps).map(move |s| match s < steps {
        true => crate::lerp(point, towards, s as f32 * step / apart),
        false => towards,
    })
}

impl Moved for Unit {
    fn moved(&self) -> ([f32; 2], [f32; 2]) {
        (self.previous, self.position)
    }
}

/// Turns `facing` toward `to`, both unit vectors, by up to `most` radians,
/// returning how far it turned.
pub(crate) fn steer(facing: &mut [f32; 2], to: [f32; 2], most: f32) -> f32 {
    let angle = turn_between(*facing, to);
    if angle.abs() <= most {
        *facing = to;
        return angle.abs();
    }
    *facing = rotated(*facing, most * angle.signum());
    most
}

/// A way planned for a unit, next waypoint last.
#[derive(Debug, Clone, Default)]
pub(crate) struct Route {
    pub(crate) points: Vec<[f32; 2]>,
    /// Whether it's only the first stage of a way too long to plan at once.
    stage: bool,
    /// Whether it's a single leg straight for a destination close by.
    straight: bool,
    /// On a stage of a move over areas, the area the stage heads for.
    area: Option<u32>,
}

impl World {
    /// The state the organization at `r` holds for its part in a fight, as
    /// the data names it: engaged, or targeted while another engages it
    /// and it doesn't engage back.
    pub fn fight_state(&self, r: usize) -> Option<&'static str> {
        let organization = &self.organizations[r];
        match organization.engaged.is_empty() {
            false => Some(tgdata::ENGAGED),
            true => organization.targeted.then_some(tgdata::TARGETED),
        }
    }

    /// Has each regiment check whether it's targeted, by another regiment
    /// engaging it while it engages nothing, once a second and whenever
    /// what it's doing changes.
    pub(crate) fn keep_targeted(&mut self) {
        for r in 0..self.organizations.len() {
            let doing = self.activity(r);
            let organization = &self.organizations[r];
            let beat = self.on_beat(r);
            if !beat && organization.checked_as == Some(doing) {
                continue;
            }
            let targeted = organization.engaged.is_empty()
                && !self.lone(r)
                && self.engagers(r).any(|e| !self.lone(e));
            let organization = &mut self.organizations[r];
            (organization.targeted, organization.checked_as) = (targeted, Some(doing));
        }
    }

    /// What the organization at `r` hands down to its members' speed: its
    /// formation's effect, and its state's in a fight.
    fn handed_effects(&self, r: usize) -> [Option<&tgdata::CombatEffect>; 2] {
        let state = (self.fight_state(r)).and_then(|p| self.rules.combat_effects.get(&Id::from(p)));
        [self.formation_effect(r), state]
    }

    /// What `effects`, its organization's [`World::handed_effects`], add to
    /// the top speed of the unit at `u` past its own properties: each if
    /// it's of the kind that needs.
    fn handed_down_speed(&self, effects: [Option<&tgdata::CombatEffect>; 2], u: usize) -> f32 {
        (effects.into_iter().flatten())
            .filter(|e| self.qualifies(&self.units[u].template, &e.requires))
            .map(|e| e.speed)
            .sum()
    }

    /// The unit at `u`'s top speed: its own, times what its properties and
    /// the `handed` down from its organization make of it.
    pub(crate) fn top_speed(&self, u: usize, handed: f32) -> f32 {
        let factor = 1.0 + self.boost(u).speed + handed;
        self.units[u].speed_max * factor.max(MULTIPLY_FLOOR)
    }

    /// How fast the organization at `r` moves: as fast as its slowest
    /// member present can.
    pub(crate) fn regiment_speed(&self, r: usize) -> f32 {
        let own = self.unhurried_speed(r);
        // Its group's and its order's, which only ever slow it.
        let r = &self.organizations[r];
        [r.group_speed, r.task.ordered_speed]
            .into_iter()
            .flatten()
            .fold(own, f32::min)
    }

    /// How fast the unit at `u` can go now: its top speed, with what its
    /// organization hands down.
    pub fn unit_speed(&self, u: usize) -> f32 {
        let effects = self.handed_effects(self.units[u].organization);
        self.top_speed(u, self.handed_down_speed(effects, u))
    }

    /// How fast the organization at `r` moves left to itself: as fast as
    /// its slowest member present can, whatever its group would have.
    pub fn unhurried_speed(&self, r: usize) -> f32 {
        let effects = self.handed_effects(r);
        let slowest = (self.survivors(r))
            .map(|u| self.top_speed(u, self.handed_down_speed(effects, u)))
            .fold(f32::INFINITY, f32::min);
        match slowest.is_finite() {
            true => slowest,
            false => self.organizations[r].speed,
        }
    }

    /// Sends the organization at `organization` to stand at `target`
    /// facing `facing`, which it turns to once there.
    pub(crate) fn send(&mut self, organization: usize, target: [f32; 2], facing: [f32; 2]) {
        self.set_off(organization, target, facing, true);
    }

    /// Has the organization at `r` drop its route and stand where it is, as
    /// it faces.
    pub(crate) fn stand_here(&mut self, r: usize) {
        // Where that is comes of the route.
        let (here, facing) = (self.standing_point(r), self.organizations[r].facing);
        self.drop_route(r);
        self.send_now(r, here, facing);
    }

    /// Sends the organization at `organization` to stand at `target`,
    /// facing the way it gets there.
    pub(crate) fn send_along(&mut self, organization: usize, target: [f32; 2]) {
        let r = &self.organizations[organization];
        let here = self.centre(organization);
        let facing = heading(here, target).unwrap_or(r.facing);
        self.set_off(organization, target, facing, false);
    }

    /// Any move unsettles an organization; one further than
    /// [`SETTING_OFF`] sets it off along a route, which ends its
    /// entrenchment. It faces `facing` until it has a route to face along,
    /// and turns to it once there if `ordered`.
    fn set_off(&mut self, organization: usize, target: [f32; 2], facing: [f32; 2], ordered: bool) {
        // What flies goes where its delivery takes it.
        if self.flown(organization) {
            return;
        }
        // Somewhere other than where it stands or is headed, a regiment
        // plans at the look the move brings on, and until then carries on
        // as it was: standing, entrenchment and all, or on its way.
        let elsewhere = !within(
            self.organizations[organization].position,
            target,
            SETTING_OFF,
        );
        if elsewhere && !self.lone(organization) {
            let to = target;
            self.organizations[organization].task.pending = Some(crate::Pending {
                to,
                facing,
                ordered,
                // Its time before it may give up runs from the order.
                since: Some(self.time),
            });
            return;
        }
        self.start_off(organization, target, facing, ordered);
    }

    /// Sends the organization at `organization` to stand at `target` facing
    /// `facing` as [`World::send`] does, but planning now rather than at
    /// its next look, as a fight stops it at once.
    pub(crate) fn send_now(&mut self, organization: usize, target: [f32; 2], facing: [f32; 2]) {
        if !self.flown(organization) {
            self.start_off(organization, target, facing, true);
        }
    }

    /// Where the organization at `r` was last sent, whether it's planned
    /// its way there yet or not.
    pub(crate) fn sent_to(&self, r: usize) -> [f32; 2] {
        let organization = &self.organizations[r];
        (organization.task.pending).map_or(organization.position, |p| p.to)
    }

    /// Plans the move `p` the organization at `r` was given.
    fn plan_given(&mut self, r: usize, p: crate::Pending) {
        self.start_off(r, p.to, p.facing, p.ordered);
        if let Some(since) = p.since {
            self.organizations[r].sent = since;
        }
    }

    /// Has the organization at `r`'s move, planned or yet to be, keep the
    /// time it has before it may give up from `since`, when the move it
    /// carries on from set off; with none, from when it's planned.
    pub(crate) fn keep_time(&mut self, r: usize, since: Option<f32>) {
        let organization = &mut self.organizations[r];
        match &mut organization.task.pending {
            Some(p) => p.since = since,
            None => organization.sent = since.unwrap_or(self.time),
        }
    }

    /// When the organization at `r`'s move set off, as its time before it
    /// may give up runs from; none for one yet to be planned that keeps no
    /// earlier move's time.
    pub(crate) fn set_off_at(&self, r: usize) -> Option<f32> {
        let organization = &self.organizations[r];
        match organization.task.pending {
            Some(p) => p.since,
            None => Some(organization.sent),
        }
    }

    /// As [`World::set_off`], planning now.
    fn start_off(
        &mut self,
        organization: usize,
        target: [f32; 2],
        facing: [f32; 2],
        ordered: bool,
    ) {
        self.organizations[organization].task.pending = None;
        let far = !within(self.regiment_position(organization), target, SETTING_OFF);
        let leader = self.pacer_unit(organization);
        if far && leader.is_some_and(|l| self.no_route(l, target)) {
            self.stay(organization, ordered.then_some(facing));
            return;
        }
        let r = &mut self.organizations[organization];
        r.settled = None;
        if far {
            r.travelling = true;
            r.entrenched = None;
        }
        r.position = target;
        r.facing = facing;
        r.turn_to = ordered.then_some(facing);
        (r.tries, r.sent, r.given_speed) = (0, self.time, f32::INFINITY);
        self.take_places(organization);
    }

    /// Leaves the organization at `r` no longer on its way along a route.
    pub(crate) fn drop_route(&mut self, r: usize) {
        let organization = &mut self.organizations[r];
        organization.route_end = None;
        organization.route.clear();
        organization.heading = None;
        organization.hand_out = false;
        organization.leader_there = false;
        organization.task.pending = None;
    }

    /// Has the organization at `organization`, whose move found no route
    /// or was given up, drop the move and rest where it stands, turned to
    /// the `facing` the move was given, if any. Its members make for their
    /// places round there, those already in them staying put.
    fn stay(&mut self, organization: usize, facing: Option<[f32; 2]>) {
        // On its way, it keeps its own position, trailing its leader.
        let on_its_way = self.organizations[organization].route_end.is_some();
        let here = match on_its_way && !self.lone(organization) {
            true => self.regiment_position(organization),
            false => self.standing_point(organization),
        };
        self.drop_route(organization);
        let r = &mut self.organizations[organization];
        r.position = here;
        r.travelling = false;
        r.turn_to = None;
        r.task.ordered_speed = None;
        // An attack on the way to its target is over.
        if r.order == Order::Attack {
            r.order = Order::Move;
        }
        if let Some(facing) = facing {
            r.facing = facing;
        }
        // Those in place stay put, turning only to a way the move was to
        // face, as they would on arriving.
        self.rest_places(organization, facing.is_some(), false);
    }

    pub(crate) fn set_formation(
        &mut self,
        player: u32,
        organization: usize,
        formation: usize,
    ) -> Result<(), NotYours> {
        self.may_command(player, organization)?;
        let r = &mut self.organizations[organization];
        if formation < r.formations.len() && formation != r.formation {
            r.formation = formation;
            // An engaged organization keeps to its combat formation for now,
            // and a routing one goes without until it has one again.
            if r.current_formation() == formation && !r.routing() {
                match r.route_end.is_some() {
                    true => r.hand_out = true,
                    false => self.take_places(organization),
                }
            }
        }
        Ok(())
    }

    /// Sends each of an organization's members to its place in the
    /// formation. One setting off along a route hands its leader the way
    /// to its place, facing along the route's last leg once there, and
    /// each other member a copy of it fitted to its place; on the way it
    /// faces along the leg its leader is on.
    pub(crate) fn take_places(&mut self, organization: usize) {
        self.loosen_formation(organization);
        let r = &mut self.organizations[organization];
        (r.hand_out, r.moving_in) = (false, r.current_formation());
        r.leader_there = false;
        // The regiment's own move replaces its members' moves; what else
        // they were ordered alone its next order ends.
        for &u in &self.organizations[organization].units {
            self.units[u].astray = None;
        }
        let errands: Vec<usize> = (self.organizations[organization].units.iter().copied())
            .filter(|&u| self.units[u].errand.is_some())
            .collect();
        let r = &self.organizations[organization];
        let exact = self.exact_move(organization);
        let leader = self.pacer_unit(organization).filter(|_| r.travelling);
        let lone = self.lone(organization);
        let mut places = self.destination_places(organization);
        let lead = leader.and_then(|l| places.iter().find(|(u, _)| *u == l).copied());
        let near =
            lead.is_some_and(|(l, place)| within(self.units[l].position, place, ARRIVAL_REACH));
        // One on its own sent where it nearly is already has to get right
        // there.
        let exact = exact || lone && near;
        // Only a unit on its own is going somewhere of its own: a
        // regiment's leader is handed the regiment's route.
        let route = lead
            .and_then(|(l, place)| self.plan_led(l, place, exact, lone))
            .unwrap_or_default();
        // Closed in where it stands, it goes nowhere until it gives up,
        // nor do the rest.
        let held = lead.is_some() && route.points.is_empty() && !near;
        // A route that turns ends facing along its last leg, its places
        // turned with it. The leader's own place is the regiment's
        // position, whichever way it faces.
        if let &[end, before, ..] = &route.points[..]
            && let Some(facing) = heading(before, end)
        {
            self.organizations[organization].facing = facing;
            places = self.destination_places(organization);
        }
        let first_leg = (lead.zip(route.points.last())).and_then(|((l, _), &next)| {
            let at = self.units[l].position;
            heading(at, next)
        });
        let r = &mut self.organizations[organization];
        let end = route.points.first().copied();
        r.route_end = end.or(lead.filter(|_| held).map(|(_, place)| place));
        r.route.clone_from(&route.points);
        r.heading = first_leg.or(end.map(|_| r.facing));
        (r.stage, r.stage_area) = (route.stage, route.area);
        r.resend_places = false;
        // Each plan's a try, one that's closed in too, but for one moved
        // onto something.
        if (!route.points.is_empty() || held) && r.task.follow.is_none() {
            r.tries = r.tries.saturating_add(1);
        }
        let facing = r.facing;
        if let Some((l, place)) = lead {
            // A regiment's leader stops where its route ends, and the
            // regiment sends it again from there; one on its own makes for
            // the spot itself.
            match end {
                Some(end) => {
                    let goal = if lone { place } else { end };
                    let unit = &mut self.units[l];
                    unit.take_route(route.clone(), goal, exact);
                    unit.closing = None;
                    unit.end_facing = facing;
                }
                None if held => {
                    for &u in &self.organizations[organization].units {
                        self.units[u].halt();
                    }
                    return;
                }
                None => self.take_place(l, place, facing, exact),
            }
        }
        for (u, place) in places {
            if !self.units[u].alive() || lead.is_some_and(|(l, _)| l == u) || errands.contains(&u) {
                continue;
            }
            match (lead, route.points.is_empty()) {
                (Some((l, _)), false) => {
                    self.take_copy(organization, l, u, &route.points, (place, exact), false);
                }
                _ => self.take_place(u, place, facing, exact),
            }
        }
        if !lone {
            self.look_at_handed(organization);
        }
    }

    /// Has each unit of the organization at `r`, just handed a route, that
    /// was blocked this step go round what's in its way afresh, if it
    /// already faces along the route's first leg
    /// ([movement#new-route-first-look]). Facing another way, it turns
    /// first, so a regiment planning again every step has a blocked leader
    /// work its way out from the second plan made on one spot
    /// ([movement#replanning-leader-at-corner]).
    ///
    /// [movement#new-route-first-look]: ../../../docs/spec/movement.toml
    /// [movement#replanning-leader-at-corner]: ../../../docs/spec/movement.toml
    fn look_at_handed(&mut self, r: usize) {
        let reach = self.rules.leg_reach;
        let blocked: Vec<_> = (self.organizations[r].units.iter())
            .filter_map(|&u| Some((u, self.units[u].blocked?)))
            .filter(|&(u, _)| {
                let unit = &self.units[u];
                // One on an errand of its own was handed nothing.
                unit.alive() && unit.moving() && unit.errand.is_none()
            })
            .collect();
        if blocked.is_empty() {
            return;
        }
        let around = Surroundings::new(self);
        for (u, b) in blocked {
            let unit = &mut self.units[u];
            unit.take_leg(reach);
            if unit.course.leg.is_some_and(|l| l.heading == unit.facing) {
                self.blocked(&around, u, b);
            }
        }
    }

    /// Once its leader has got to the end of its route, turns the
    /// organization at `r` to the way it was sent to face, if any, and
    /// sends each member to its place from where it stands.
    fn end_route(&mut self, r: usize) {
        self.drop_route(r);
        let organization = &mut self.organizations[r];
        organization.task.ordered_speed = None;
        organization.tries = 0;
        if let Some(facing) = organization.turn_to.take() {
            organization.facing = facing;
        }
        self.rest_places(r, true, true);
    }

    /// Turns the organization at `r` to `facing` where it stands, its
    /// places with it, sending no one anywhere: a member on its way to its
    /// place faces the new way once there, and one standing in it stays as
    /// it is.
    pub(crate) fn turn_in_place(&mut self, r: usize, facing: [f32; 2]) {
        self.organizations[r].facing = facing;
        for u in self.organizations[r].units.clone() {
            if self.units[u].moving() {
                self.units[u].end_facing = facing;
            }
        }
    }

    /// Sends each member of the organization at `r`, come to rest, to its
    /// place, but for those already in theirs, which stay put unless it's
    /// `arrived`, turning to face its way if `turn` and they're in a
    /// regiment; those that don't get there it sends once more.
    fn rest_places(&mut self, r: usize, turn: bool, arrived: bool) {
        // A boat come in to land stays as it stopped.
        if self.landing_boat(r) {
            return;
        }
        let organization = &mut self.organizations[r];
        organization.resend_places = true;
        let facing = organization.facing;
        let exact = self.exact_move(r);
        let turn = turn && !self.lone(r);
        for (u, place) in self.resting_places(r) {
            let unit = &self.units[u];
            if !unit.alive()
                || unit.closing.is_some()
                || unit.astray.is_some()
                || unit.errand.is_some()
            {
                continue;
            }
            match !arrived && within(unit.position, place, ARRIVAL_REACH) {
                true => {
                    let unit = &mut self.units[u];
                    unit.halt();
                    if turn {
                        unit.facing = facing;
                    }
                    unit.end_facing = facing;
                }
                false => self.take_place(u, place, facing, exact),
            }
        }
    }

    /// Has the organization at `r`, come to rest, send the members that
    /// didn't get to their places once more, once they've all stopped, and
    /// leave them where they are after that.
    fn resend_places(&mut self, r: usize) {
        let organization = &self.organizations[r];
        if !organization.resend_places || organization.task.resume.is_some() || self.landing_boat(r)
        {
            return;
        }
        let units = || organization.units.iter().map(|&u| &self.units[u]);
        if units().any(|u| u.alive() && (u.moving() || u.course.goal.is_some())) {
            return;
        }
        let facing = organization.facing;
        let exact = self.exact_move(r);
        self.organizations[r].resend_places = false;
        for (u, place) in self.resting_places(r) {
            let unit = &self.units[u];
            if unit.alive()
                && unit.closing.is_none()
                && unit.astray.is_none()
                && unit.errand.is_none()
                && !within(unit.position, place, ARRIVAL_REACH)
            {
                self.take_place(u, place, facing, exact);
            }
        }
    }

    /// Where each member of the organization at `r` stands when it's at
    /// rest: its [place](Self::formation_places), or where it would have no
    /// room there, the first spot back towards its leader that it would.
    /// Unlike in the original, where it makes for its place all the same
    /// and is pulled back towards itself
    /// ([movement#destination-made-standable]), which across a lake leaves
    /// it on the far side.
    ///
    /// [movement#destination-made-standable]: ../../../docs/spec/movement.toml
    fn resting_places(&self, r: usize) -> Vec<(usize, [f32; 2])> {
        let mut places = self.formation_places(r);
        let Some(l) = self.pacer_unit(r).filter(|_| !self.lone(r)) else {
            return places;
        };
        let around = Surroundings::new(self);
        let towards = self.units[l].position;
        for (u, place) in &mut places {
            // One within a tile of as near its leader as its place is
            // isn't left behind.
            let near = distance(*place, towards) + CELL_SIZE;
            if *u != l
                && !within(self.units[*u].position, towards, near)
                && let Some(spot) = pulled_back(*place, towards, PULL_BACK)
                    .find(|&p| self.room_at(&around, *u, p, None))
            {
                *place = spot;
            }
        }
        places
    }

    /// Has each organization on its way along a route follow its leader:
    /// as the leader passes a point of the route it drops it from its own
    /// copy and turns at once to face along the next leg.
    fn follow_leaders(&mut self) {
        for r in 0..self.organizations.len() {
            let organization = &self.organizations[r];
            if organization.route_end.is_none() || organization.leader_there {
                continue;
            }
            let Some(l) = self.pacer_unit(r) else {
                continue;
            };
            let leader = &self.units[l];
            // A leader stopped short of its next point leaves the route
            // there for the regiment to send it along again.
            let halted = leader.course.goal.is_none()
                && self.organizations[r].route.last() != Some(&leader.from);
            if halted {
                continue;
            }
            let left = leader.course.path.len();
            let organization = &mut self.organizations[r];
            while organization.route.len() > left {
                let passed = organization.route.pop();
                if let (Some(a), Some(&b)) = (passed, organization.route.last())
                    && let Some(heading) = heading(a, b)
                {
                    organization.heading = Some(heading);
                }
            }
        }
    }

    /// Has each organization on its way along a route look, when its last
    /// look set: one given an order on the way hands out its new route;
    /// once its own position is where it was sent it arrives; with its
    /// leader stopped short it sends the leader again, giving up the move
    /// once it's tried enough for long enough. Until then, a member that's
    /// joined it, or come back inside its control zone, is handed a copy
    /// of what's left of the route. A leader stopped short to fight leaves
    /// it no longer on its way.
    pub(crate) fn keep_routes(&mut self) {
        self.follow_leaders();
        for r in 0..self.organizations.len() {
            if !self.look_now(r) {
                continue;
            }
            if self.look_at_company(r) {
                continue;
            }
            if let Some(p) = self.organizations[r].task.pending {
                self.plan_given(r, p);
                self.planned(r);
                continue;
            }
            if self.organizations[r].route_end.is_none() {
                self.resend_places(r);
                continue;
            }
            // In another formation than it set off in, it sets off afresh.
            let organization = &self.organizations[r];
            let changed =
                !self.unorganized(r) && organization.current_formation() != organization.moving_in;
            if organization.hand_out || changed {
                // A new order plans; only a new formation sets off afresh
                // along the way it has.
                let afresh = !organization.hand_out;
                self.take_places(r);
                match afresh {
                    true => self.look_in(r, RESENT_LOOK),
                    false => self.planned(r),
                }
                continue;
            }
            let Some(l) = self.pacer_unit(r) else {
                continue;
            };
            // A long way's stage is done once the regiment's own position,
            // trailing its leader, is in or beside the stage's area, judged
            // only at its looks. The next is tried afresh, and every member
            // handed a route for it, the leader driving on as it was.
            if self.stage_reached(r, l) {
                self.units[l].course.stage_area = None;
                self.organizations[r].tries = 0;
                let rounds = self.ways_round(r, l);
                self.take_places(r);
                self.keep_ways_round(rounds);
                self.planned(r);
                continue;
            }
            if self.units[l].course.goal.is_none() {
                self.leader_stopped(r, l);
                continue;
            }
            let zone = self.control_zone(r);
            let exact = self.exact_move(r);
            let route = self.organizations[r].route.clone();
            for (u, place) in self.destination_places(r) {
                let unit = &self.units[u];
                // Only an order cuts short a member's walk out, not the
                // regiment going on its way.
                if u == l || !unit.alive() || unit.astray.is_some() || unit.walking_out {
                    continue;
                }
                let inside = zone.holds(unit.position);
                // One on an order of its own it takes back only once it's
                // come back inside after leaving.
                if unit.errand.is_some() {
                    let back = inside && unit.with == Some(false);
                    self.units[u].with = Some(inside);
                    if back && !route.is_empty() {
                        let unit = &mut self.units[u];
                        unit.errand = None;
                        unit.drop_work();
                        self.take_copy(r, l, u, &route, (place, exact), true);
                    }
                    continue;
                }
                if unit.closing.is_some() {
                    continue;
                }
                let due = match unit.with {
                    None => true,
                    Some(was) => inside && !was,
                };
                if due && !route.is_empty() {
                    self.take_copy(r, l, u, &route, (place, exact), true);
                }
                self.units[u].with = Some(inside);
            }
        }
    }

    /// Whether the organization at `r` looks at how its move is going this
    /// step, as its last look set. Its next look is a second away unless
    /// what it does at this one sets another.
    fn look_now(&mut self, r: usize) -> bool {
        if !self.look_due(r) {
            return false;
        }
        let now = self.time;
        self.organizations[r].looks = crate::Looks {
            next: Some(now + 1.0),
            last: Some(now),
        };
        true
    }

    /// Has the organization at `r` look next `seconds` after this look.
    fn look_in(&mut self, r: usize, seconds: f32) {
        self.organizations[r].looks.next = Some(self.time + seconds);
    }

    /// Has the organization at `r`, which has just planned at its look,
    /// look again on the next step if it found a route.
    fn planned(&mut self, r: usize) {
        if !self.organizations[r].route.is_empty() {
            self.look_in(r, self.step());
        }
    }

    /// Whether the organization at `r` is due to look this step, as one
    /// with a move to plan always is ([movement#order-first-look]).
    ///
    /// [movement#order-first-look]: ../../../docs/spec/movement.toml
    fn look_due(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        if organization.task.pending.is_some() {
            return true;
        }
        match organization.looks.next {
            Some(next) => self.time >= next,
            None => self.on_beat(r),
        }
    }

    /// Whether the organization at `r` has looked at how its move is going
    /// this step.
    pub(crate) fn looking(&self, r: usize) -> bool {
        self.organizations[r].looks.last == Some(self.time)
    }

    /// Has the organization at `r`, whose leader at `l` has stopped, arrive
    /// if it's where it was sent, or else send the leader again along what's
    /// left of its route or a new one, until it's tried enough times for
    /// long enough.
    fn leader_stopped(&mut self, r: usize, l: usize) {
        let organization = &self.organizations[r];
        let own = self
            .destination_places(r)
            .into_iter()
            .find(|&(u, _)| u == l);
        // Its own position follows its leader's, so it's where it was sent
        // once that is where the leader has its place there.
        let there = own.map_or(organization.position, |(_, place)| place);
        // One on its own is where it stands, and has given up already if it
        // isn't there.
        let alone = self.lone(r);
        let at = match alone {
            true => self.units[l].position,
            false => organization.banner.at,
        };
        // Stopped to fight, which takes the move up again after, or gone
        // after something of its own: its members stay on what they're
        // fighting rather than make for their places, wherever it stands.
        let elsewhere = self.units[l].closing.is_some();
        if organization.task.resume.is_some() || !organization.engaged.is_empty() || elsewhere {
            self.organizations[r].route_end = None;
            return;
        }
        if within(at, there, ARRIVAL_REACH) {
            self.end_route(r);
            return;
        }
        // Stopped at a stage's end, it waits for its own position to
        // reach the area.
        if organization.stage && self.units[l].stage_done && !alone {
            return;
        }
        let organization = &self.organizations[r];
        let given = self.time - organization.sent;
        let tried = organization.tries >= WAYS_TRIED && given >= self.rules.move_fail_seconds;
        let Some((_, place)) = own.filter(|_| !(tried || alone)) else {
            // Given up short of a building it was moved onto, it doesn't
            // try again ([movement#building-out-of-reach]).
            //
            // [movement#building-out-of-reach]: ../../../docs/spec/movement.toml
            if tried && self.moved_onto(r).is_some() {
                self.organizations[r].task.follow = None;
            }
            let turn_to = self.organizations[r].turn_to;
            self.stay(r, turn_to);
            return;
        };
        let exact = self.exact_move(r);
        // With route left it's sent along it again; with none, as when
        // it's passed the route's last point, it plans afresh.
        let left = organization.route.clone();
        let resent = !left.is_empty();
        let route = match resent {
            true => Some(Route {
                points: left,
                stage: organization.stage,
                area: organization.stage_area,
                ..Route::default()
            }),
            false => self.plan_led(l, place, exact, false),
        };
        let Some(route) = route else {
            let turn_to = self.organizations[r].turn_to;
            self.stay(r, turn_to);
            return;
        };
        let organization = &mut self.organizations[r];
        organization.tries = organization.tries.saturating_add(1);
        (organization.stage, organization.stage_area) = (route.stage, route.area);
        // Closed in, it stays where it is, trying, until it may give up.
        let Some(&end) = route.points.first() else {
            return;
        };
        let facing = organization.facing;
        organization.route_end = Some(end);
        organization.route.clone_from(&route.points);
        match resent {
            true => self.look_in(r, RESENT_LOOK),
            false => self.look_in(r, self.step()),
        }
        // A leader there already stays put, the route not used up.
        let last = route.points.len() == 1;
        let there = last && within(self.units[l].position, end, EXACT_REACH);
        self.organizations[r].leader_there = there;
        if there {
            return;
        }
        let unit = &mut self.units[l];
        unit.take_route(route, end, exact);
        unit.end_facing = facing;
    }

    /// Where the organization at `r` is: on its way, its own position,
    /// trailing its leader; else where it stands or was sent.
    pub fn regiment_position(&self, r: usize) -> [f32; 2] {
        let organization = &self.organizations[r];
        match organization.route_end {
            Some(_) => organization.banner.at,
            None => organization.position,
        }
    }

    /// The longest an organization's offset from the middle of several
    /// sent to a place together is cut to.
    pub fn group_zone_range_min(&self) -> f32 {
        self.rules.group_zone_range_min
    }

    /// The way the organization at `r` faces: on its way, along the leg
    /// its leader is on.
    pub fn regiment_facing(&self, r: usize) -> [f32; 2] {
        let organization = &self.organizations[r];
        organization.heading.unwrap_or(organization.facing)
    }

    /// Sets the member at `u` of the organization at `r` off along a copy
    /// of its leader at `l`'s `route` (next point last), fitted to its
    /// `place` at the end, which it has to stop exactly at if `exact`. In
    /// formation, each point is moved by where the
    /// member's place is from the leader's, laid along the point's own
    /// heading, and all but the last slid to meet the next leg's line, so
    /// its legs run alongside the leader's; without one, the route is
    /// moved bodily by where the member stands from the leader, or, for
    /// one `joining` on the way, by where it last stood from the leader,
    /// and one away from the regiment is sent on its own to the route's
    /// first point, moved by where it last stood from the leader. Nothing
    /// tests the points until a step is blocked
    /// ([movement#member-blocked-point]).
    ///
    /// [movement#member-blocked-point]: ../../../docs/spec/movement.toml
    pub(crate) fn take_copy(
        &mut self,
        r: usize,
        l: usize,
        u: usize,
        route: &[[f32; 2]],
        (place, exact): ([f32; 2], bool),
        joining: bool,
    ) {
        // Handed its route, it needn't be sent to its place as well.
        self.units[u].came_back = false;
        let organization = &self.organizations[r];
        let leader = &self.units[l];
        let points: Vec<[f32; 2]> = route.iter().rev().copied().collect();
        let mut headings = Vec::with_capacity(points.len());
        let mut from = leader.position;
        for &p in &points {
            let last = headings.last().copied().unwrap_or(leader.facing);
            headings.push(heading(from, p).unwrap_or(last));
            from = p;
        }
        let unit = &self.units[u];
        let unorganized = self.unorganized(r);
        let mut bodily = false;
        let mut moved: Vec<[f32; 2]> = match unorganized {
            true => {
                let stood = |m: usize| {
                    let p = organization.slot_of(m);
                    p.and_then(|p| organization.broken_places.get(p)).copied()
                };
                let reach = organization.control(&self.rules.guard_rules);
                let away = !self
                    .pathing
                    .zone(leader.position, reach)
                    .holds(unit.position);
                if let (true, Some(&first), Some(a), Some(b)) =
                    (away, points.first(), stood(u), stood(l))
                {
                    let to = [first[0] + a[0] - b[0], first[1] + a[1] - b[1]];
                    let (facing, exact) = (self.regiment_facing(r), exact && points.len() == 1);
                    self.take_place(u, to, facing, exact);
                    self.units[u].with = Some(false);
                    return;
                }
                match (joining, stood(u), stood(l)) {
                    // One joining is laid out leg by leg as in a formation,
                    // its offset on the map read by the regiment's facing.
                    (true, Some(a), Some(b)) => {
                        let off = [a[0] - b[0], a[1] - b[1]];
                        let facing = self.regiment_facing(r);
                        let local = tgmap::to_local([0.0, 0.0], facing, off);
                        fitted(&points, &headings, local)
                    }
                    _ => {
                        bodily = true;
                        let [dx, dy] = displacement(leader.position, unit.position);
                        points.iter().map(|p| [p[0] + dx, p[1] + dy]).collect()
                    }
                }
            }
            false => {
                let offset = |m: usize| {
                    let p = organization.slot_of(m);
                    p.map_or([0.0, 0.0], |p| organization.offset_of(p))
                };
                let ([mx, my], [lx, ly]) = (offset(u), offset(l));
                fitted(&points, &headings, [mx - lx, my - ly])
            }
        };
        // Without a formation, a member ends where the route moved bodily
        // ends.
        if let Some(end) = moved.last_mut().filter(|_| !unorganized) {
            *end = place;
        }
        // A herd's member mills about first, then takes up the route
        // moved by where it stood.
        let herding = (self.organizations[r].formation_now()).is_some_and(|f| f.herding);
        let mill = (bodily && herding && u != l)
            .then(|| self.milling_spot(r, u))
            .flatten();
        let first = (moved.first().copied()).zip(headings.first().copied());
        moved.reverse();
        moved.extend(mill);
        let facing = self.organizations[r].facing;
        let unit = &mut self.units[u];
        unit.take(moved, exact);
        // What it can't reach it finds as it drives.
        unit.course.sources = points.into_iter().rev().chain(mill).collect();
        unit.with = Some(true);
        // Its first leg holds the leader's heading, not the way to it.
        if let Some(([x, y], [hx, hy])) = first.filter(|_| mill.is_none()) {
            unit.from = [x - hx, y - hy];
        }
        unit.closing = None;
        unit.end_facing = facing;
    }

    /// Puts the organization at `r`, given back a move it's yet to plan
    /// or a rampage's leg, on the route it saved instead
    /// ([saved-games#load-route-kept]): its leader drives on along it from
    /// where it stands, as does each member that saved a copy of its own,
    /// by thing id in `saved`; the rest are handed copies. It goes on facing
    /// the way it was saved, along the leg its leader is on. Its tries are
    /// kept, but its time before it may give up runs from now.
    ///
    /// [saved-games#load-route-kept]: ../../../docs/spec/saved-games.toml
    pub(crate) fn resume_route(
        &mut self,
        r: usize,
        route: &tgmap::SavedRoute,
        saved: &dyn Fn(u32) -> Option<tgmap::SavedRoute>,
    ) {
        let organization = &self.organizations[r];
        let (to, facing, ordered) = match organization.task.pending {
            Some(p) => (p.to, p.facing, p.ordered),
            // One on its own plans at once.
            None if organization.route_end.is_some() => (
                organization.position,
                organization.facing,
                organization.turn_to.is_some(),
            ),
            // A rampage's leg is no order, so it was given no move.
            None if let Some(to) = organization.task.rampage.and_then(|s| s.leg) => {
                let facing = heading(self.centre(r), to).unwrap_or(organization.facing);
                (to, facing, false)
            }
            None => return,
        };
        let (Some(l), Some(&end), Some(&next)) = (
            self.pacer_unit(r),
            route.points.first(),
            route.points.last(),
        ) else {
            return;
        };
        // A save keeps no places for a formation that isn't organized, so
        // its members keep where they stand now.
        self.loosen_formation(r);
        let lone = self.lone(r);
        let leader_at = self.units[l].position;
        let organization = &mut self.organizations[r];
        // One on its own faces whichever way its unit does.
        let along = match lone {
            true => heading(leader_at, next).or(Some(facing)),
            false => Some(organization.facing),
        };
        organization.task.pending = None;
        organization.settled = None;
        organization.travelling = true;
        organization.entrenched = None;
        organization.position = to;
        organization.facing = facing;
        organization.turn_to = ordered.then_some(facing);
        organization.tries = u8::try_from(route.plans).unwrap_or(u8::MAX);
        organization.sent = self.time;
        organization.given_speed = f32::INFINITY;
        (organization.hand_out, organization.leader_there) = (false, false);
        organization.resend_places = false;
        // Saved setting off in another formation than it stands in, it
        // sets off afresh at its next look.
        organization.moving_in = (route.formation)
            .and_then(|f| usize::try_from(f).ok())
            .unwrap_or(organization.current_formation());
        organization.route.clone_from(&route.points);
        organization.route_end = Some(end);
        organization.heading = along;
        (organization.stage, organization.stage_area) = (false, None);
        let exact = self.exact_move(r);
        for &u in &self.organizations[r].units {
            self.units[u].astray = None;
        }
        let own = |w: &World, u: usize| saved(w.units[u].id).filter(|s| !s.points.is_empty());
        let leader_route = own(self, l).unwrap_or_else(|| route.clone());
        let unit = &mut self.units[l];
        let goal = if lone { to } else { end };
        let points = leader_route.points;
        unit.take_route(
            Route {
                points,
                ..Route::default()
            },
            goal,
            exact,
        );
        unit.closing = None;
        unit.end_facing = facing;
        for (u, place) in self.destination_places(r) {
            let unit = &self.units[u];
            if u == l || !unit.alive() || unit.errand.is_some() {
                continue;
            }
            match own(self, u) {
                Some(copy) => {
                    let unit = &mut self.units[u];
                    unit.take(copy.points, exact);
                    unit.course.sources = copy.sources;
                    unit.with = Some(true);
                    unit.closing = None;
                    unit.end_facing = facing;
                }
                None => self.take_copy(r, l, u, &route.points, (place, exact), false),
            }
        }
    }

    /// Has the unit at `u` give up its next waypoint: it counts as passed,
    /// unless it's the last and the unit isn't there, when its move fails
    /// and it stops, keeping its facing. Whether it passed it.
    pub(crate) fn give_up_next(&mut self, u: usize) -> bool {
        let unit = &mut self.units[u];
        let Some(&next) = unit.course.path.last() else {
            return false;
        };
        let at = unit.position;
        if unit.course.path.len() == 1 && !within(at, next, ARRIVAL_REACH) {
            self.fail_move(u);
            return false;
        }
        unit.pass();
        (unit.from, unit.course.leg) = (at, None);
        true
    }

    /// Whether the organization at `r` is without an organized formation,
    /// its members keeping where they stood from the leader as it broke,
    /// or as it last set off in a formation that isn't organized.
    pub(crate) fn unorganized(&self, r: usize) -> bool {
        let r = &self.organizations[r];
        let loose = || r.formation_now().is_some_and(|f| !f.organized);
        (r.broken() || loose()) && r.broken_places.len() == r.units.len()
    }

    /// Has each member of the organization at `r`, in a formation that
    /// isn't organized, keep where it stands from its leader as it sets
    /// off; one away from it keeps where it last stood while with it
    /// ([movement#unorganized-regiment-routes]).
    ///
    /// [movement#unorganized-regiment-routes]: ../../../docs/spec/movement.toml
    fn loosen_formation(&mut self, r: usize) {
        let o = &self.organizations[r];
        let organized = o.formation_now().is_none_or(|f| f.organized);
        if organized || o.broken() {
            return;
        }
        let before = std::mem::take(&mut self.organizations[r].broken_places);
        self.break_formation(r);
        let o = &mut self.organizations[r];
        if before.len() == o.units.len() {
            for (p, &u) in o.units.iter().enumerate() {
                if self.units[u].with == Some(false) {
                    o.broken_places[p] = before[p];
                }
            }
        }
    }

    /// Where the member at `u` of the organization at `r`, in a `herding`
    /// formation, first walks to as it sets off: a random spot of its own
    /// within [`HERD_MILLING`] of where it stands, moved to the nearest
    /// spot it can stand on ([movement#herding-formation-routes]).
    ///
    /// [movement#herding-formation-routes]: ../../../docs/spec/movement.toml
    fn milling_spot(&mut self, r: usize, u: usize) -> Option<[f32; 2]> {
        let angle = self.chance() * std::f32::consts::TAU;
        let by = self.chance() * HERD_MILLING;
        let spot = crate::at_angle(self.units[u].position, angle, by);
        let domain = self.units[u].domain;
        (self.standing_spot(r, spot, HERD_MILLING))
            .filter(|&s| self.pathing.passable(Tile::at(s), domain))
    }

    /// Where each of an organization's members has its place, by unit: set
    /// out from where it is and turned the way it faces, which on its way
    /// is where its position trailing its leader is.
    pub(crate) fn formation_places(&self, organization: usize) -> Vec<(usize, [f32; 2])> {
        let at = self.regiment_position(organization);
        self.places_at(organization, at, self.regiment_facing(organization))
    }

    /// Where the member `u` has its place, as [`World::formation_places`]
    /// has it, without working out every other member's.
    pub(crate) fn formation_place(&self, organization: usize, u: usize) -> Option<[f32; 2]> {
        let r = &self.organizations[organization];
        let slot = r.slot_of(u)?;
        let at = self.regiment_position(organization);
        match self.unorganized(organization) {
            true => (r.broken_places.get(slot)).map(|&[dx, dy]| [at[0] + dx, at[1] + dy]),
            false => (slot < r.offsets().len()).then(|| {
                tgmap::from_local(at, self.regiment_facing(organization), r.offset_of(slot))
            }),
        }
    }

    /// Where each of an organization's members has its place once it's
    /// where it's sent, facing the way it will there.
    pub(crate) fn destination_places(&self, organization: usize) -> Vec<(usize, [f32; 2])> {
        let r = &self.organizations[organization];
        self.places_at(organization, r.position, r.facing)
    }

    /// Where each of an organization's members has its place with the
    /// organization at `at` facing `facing`.
    fn places_at(
        &self,
        organization: usize,
        at: [f32; 2],
        facing: [f32; 2],
    ) -> Vec<(usize, [f32; 2])> {
        let r = &self.organizations[organization];
        let [x, y] = at;
        match self.unorganized(organization) {
            // Without a formation each keeps where it stood from the
            // leader, turning with nothing.
            true => (r.units.iter())
                .zip(&r.broken_places)
                .map(|(&u, &[dx, dy])| (u, [x + dx, y + dy]))
                .collect(),
            false => (r.units.iter().enumerate())
                .take(r.offsets().len())
                .map(|(p, &u)| (u, tgmap::from_local(at, facing, r.offset_of(p))))
                .collect(),
        }
    }

    /// Sends a unit to stand at `place` facing `facing`, stopping right
    /// there if `exact`, or if it's as near as a move's end counts as
    /// there already. One already right there has arrived.
    pub(crate) fn take_place(&mut self, u: usize, place: [f32; 2], facing: [f32; 2], exact: bool) {
        // Nothing in the air sets off on a move.
        if self.units[u].in_air() {
            return;
        }
        let exact = exact || within(self.units[u].position, place, ARRIVAL_REACH);
        let reach = arrival_reach(exact);
        if within(self.units[u].position, place, reach) {
            let alone = self.lone(self.units[u].organization);
            let unit = &mut self.units[u];
            unit.halt();
            (unit.closing, unit.end_facing) = (None, facing);
            if !alone {
                unit.facing = facing;
            }
            return;
        }
        let Some(route) = self.plan(u, place, exact, true) else {
            // One that finds no route stops where it is, as it faces.
            self.units[u].halt();
            return;
        };
        let unit = &mut self.units[u];
        unit.take_route(route, place, exact);
        unit.closing = None;
        unit.end_facing = facing;
    }

    /// Whether the moves of the organization at `r` have to end right
    /// where they're going: a regiment's never do, but those of a unit on
    /// its own sent to unpack, or onto a thing it doesn't attack, do.
    pub(crate) fn exact_move(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        let onto = organization.task.unpack_at.is_some() || organization.task.follow.is_some();
        onto && self.lone(r)
    }

    /// Whether the unit at `u` has got to `goal`: within `reach`, or for
    /// one going to a thing that blocks tiles, with its soft shape within
    /// [`EXACT_REACH`] of that thing's ([movement#arrival-by-outline]).
    ///
    /// [movement#arrival-by-outline]: ../../../docs/spec/movement.toml
    pub(crate) fn got_to(&self, u: usize, goal: [f32; 2], reach: f32) -> bool {
        let unit = &self.units[u];
        // Units don't block tiles, however much ground they cover, nor
        // does the regiment a building stands in, which is what a move
        // onto that building is onto ([movement#lone-unit-onto-thing]).
        //
        // [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
        let blocking = |t: crate::Target| match t {
            crate::Target::Building(b) => {
                self.buildings[b].obstacle.is_some() && !self.can_move(crate::Piece::Building(b))
            }
            crate::Target::Unit(_) => false,
        };
        within(unit.position, goal, reach)
            || (self.going_onto(u).filter(|&t| blocking(t)))
                .and_then(|t| self.soft_gap(crate::Target::Unit(u), t))
                .is_some_and(|gap| gap <= EXACT_REACH)
    }

    /// The thing the unit at `u` is going onto: its own errand's thing,
    /// else the building it was moved onto, on its own. A regiment's
    /// leader is going onto nothing of its own
    /// ([movement#onto-thing-driven-plainly]).
    ///
    /// [movement#onto-thing-driven-plainly]: ../../../docs/spec/movement.toml
    pub(crate) fn going_onto(&self, u: usize) -> Option<crate::Target> {
        let r = self.units[u].organization;
        let moved_onto = self.moved_onto(r).filter(|_| self.lone(r));
        self.units[u].course.onto.or(moved_onto)
    }

    /// The building the organization at `r` was moved onto.
    fn moved_onto(&self, r: usize) -> Option<crate::Target> {
        match self.organizations[r].task.follow {
            Some(crate::Piece::Building(b)) => Some(crate::Target::Building(b)),
            _ => None,
        }
    }

    /// The way a unit takes to stop at `to`, `exact` for a move that has
    /// to end right there. On a move that's planned none yet, `fresh`, it
    /// goes straight at what's near enough on such a move, and turns at
    /// once to what's ahead of it but nearer than it could turn onto;
    /// otherwise it finds a way to where it [aims](Self::aimed_at).
    /// None where it [finds no route](Self::no_route).
    pub(crate) fn plan(
        &mut self,
        u: usize,
        to: [f32; 2],
        exact: bool,
        fresh: bool,
    ) -> Option<Route> {
        let unit = &self.units[u];
        let off = displacement(unit.position, to);
        let straight = Route {
            points: vec![to],
            straight: true,
            ..Route::default()
        };
        if fresh && exact && within_strictly(unit.position, to, STRAIGHT_REACH) {
            return Some(straight);
        }
        let ahead = dot(unit.facing, off) >= 0.0;
        let side = cross(unit.facing, off);
        let r = unit.turn_radius;
        if fresh && r > 0.0 && ahead && within_strictly(unit.turning_circle(side), to, r) {
            if let Some(facing) = normalised(off) {
                self.units[u].facing = facing;
            }
            return Some(straight);
        }
        let (to, area) = self.headed_for(u, to)?;
        let way = self.way_found(u, to)?;
        Some(Route {
            points: way.points,
            stage: way.stage || area.is_some(),
            straight: false,
            area,
        })
    }

    /// As [`plan`](Self::plan), for the unit at `u` going exactly to the
    /// thing `t` at `to`.
    pub(crate) fn plan_onto(
        &mut self,
        u: usize,
        to: [f32; 2],
        t: crate::Target,
        fresh: bool,
    ) -> Option<Route> {
        self.plan_without(u, to, true, fresh, t)
    }

    /// As [`plan`](Self::plan), for the unit at `u` leading its regiment
    /// or on its own: moved onto a building, it plans with the building
    /// left out ([movement#destination-made-standable]).
    ///
    /// [movement#destination-made-standable]: ../../../docs/spec/movement.toml
    fn plan_led(&mut self, u: usize, to: [f32; 2], exact: bool, fresh: bool) -> Option<Route> {
        let r = self.units[u].organization;
        match self.moved_onto(r) {
            Some(t) => self.plan_without(u, to, exact, fresh, t),
            None => self.plan(u, to, exact, fresh),
        }
    }

    /// As [`plan`](Self::plan), for the unit at `u` on a move to the
    /// thing `t`: `t` is no obstacle to it, the tiles it alone blocks
    /// counting as open.
    fn plan_without(
        &mut self,
        u: usize,
        to: [f32; 2],
        exact: bool,
        fresh: bool,
        t: crate::Target,
    ) -> Option<Route> {
        let freed = match t {
            crate::Target::Building(b) => {
                (self.buildings[b].obstacle.as_ref()).map(|o| self.pathing.without([o]))
            }
            crate::Target::Unit(_) => None,
        };
        let Some(freed) = freed else {
            return self.plan(u, to, exact, fresh);
        };
        let kept = std::mem::replace(&mut self.pathing, freed);
        let route = self.plan(u, to, exact, fresh);
        self.pathing = kept;
        route
    }

    /// Where the unit at `u` sent to `to` heads now: where it
    /// [aims](Self::aimed_at) or, where that's over areas it can't see
    /// across, the next stage's area and the spot it aims at in it. None
    /// where there's no route.
    fn headed_for(&self, u: usize, to: [f32; 2]) -> Option<([f32; 2], Option<u32>)> {
        let to = self.aimed_at(u, to)?;
        match self.area_stage(u, to)? {
            Some((area, at)) => Some((at, Some(area))),
            None => Some((to, None)),
        }
    }

    /// The stage of the unit at `u`'s move to `to` over a chain of areas:
    /// the first area along it, after its own, whose centre a straight
    /// line can't reach over its kind of ground, passing over areas with a
    /// thing on their centre, and the spot it aims at there; none where
    /// it can head straight for `to`. None at all where there's no route:
    /// no chain of its own kind of area leads there, the chain is cut
    /// short in its own area, or there's no spot to aim at. One standing
    /// on ground closed to it has no area to judge by, and an ethereal one
    /// none to keep to.
    fn area_stage(&self, u: usize, to: [f32; 2]) -> Option<Option<(u32, [f32; 2])>> {
        let unit = &self.units[u];
        let (from, domain) = (unit.position, unit.domain);
        let over_areas = self.rules.terrain_rules.areas
            && !unit.ethereal
            && !unit.walking_out
            && self.pathing.crossable(Tile::at(from), domain);
        if !over_areas || path::open(&self.pathing, domain, from, to) {
            return Some(None);
        }
        let chain = self.pathing.chain(from, to)?;
        if chain.cut && chain.areas.len() < 2 {
            return None;
        }
        let areas = &self.pathing.path_areas().areas;
        let next = chain.areas[1..].iter().copied().find(|&a| {
            let centre = areas[a as usize].centre;
            let thing_on = !self.pathing.passable(Tile::at(centre), domain);
            !thing_on && !path::open(&self.pathing, domain, from, centre)
        });
        let Some(area) = next else {
            return Some(None);
        };
        let at = self.aimed_at(u, areas[area as usize].centre)?;
        Some(Some((area, at)))
    }

    /// A unit's way to `to`, last waypoint first, as [`World::way_found`]
    /// has it; none where that finds none.
    pub(crate) fn way(&self, u: usize, to: [f32; 2]) -> Vec<[f32; 2]> {
        self.way_found(u, to).map(|w| w.points).unwrap_or_default()
    }

    /// A unit's way to `to`, last waypoint first. It passes through the
    /// obstacles it's caught on ([`World::pathing_for`]), as one put out
    /// through its building, or beside one unpacked next to it, is. None
    /// where it's cut short where the unit stands.
    fn way_found(&self, u: usize, to: [f32; 2]) -> Option<path::Way> {
        let unit = &self.units[u];
        let pathing = self.pathing_for(u);
        let mut way = path::find(
            &pathing,
            unit.domain,
            unit.position,
            to,
            self.slowing_costs(u),
        )?;
        way.points.reverse();
        Some(way)
    }

    /// The ground as the unit at `u` finds its way over it: clear of the
    /// obstacles it's caught on, those its shape overlaps and those
    /// blocking its tile, which reach further than their shapes do.
    fn pathing_for(&self, u: usize) -> Cow<'_, Pathing> {
        let unit = &self.units[u];
        let tile = Tile::at(unit.position);
        let body = (unit.shape).map(|shape| Obstacle::new(unit.position, unit.facing, shape));
        let caught: Vec<&Obstacle> = self
            .obstacles()
            .filter(|o| o.covers(tile) || body.as_ref().is_some_and(|b| b.overlaps(o)))
            .collect();
        match caught.is_empty() {
            true => Cow::Borrowed(&self.pathing),
            false => Cow::Owned(self.pathing.without(caught)),
        }
    }

    /// Where the unit at `u` sent to `to` aims its route: the first spot on
    /// the line back from `to` towards it, a tile at a time, that it could
    /// stand on, or, where that spot falls on a thing, the spot a tile out
    /// from the thing along the thing's facing, on the unit's side. None
    /// where it would get back to where it stands first, or the spot is
    /// the very point it stands on.
    fn aimed_at(&self, u: usize, to: [f32; 2]) -> Option<[f32; 2]> {
        let unit = &self.units[u];
        let (from, domain) = (unit.position, unit.domain);
        // Where it was sent may be where it stands, or beside it; a spot
        // pulled back onto its own position is no spot.
        let stands = |at: [f32; 2], pulled: bool| {
            let own = (at[0] - from[0]).abs() + (at[1] - from[1]).abs() < SAME_POINT;
            self.pathing.passable(Tile::at(at), domain) && !(pulled && own)
        };
        let off = displacement(from, to);
        let length = distance(from, to);
        if stands(to, false) {
            return Some(to);
        }
        let mut back = 0.0;
        while back < length {
            let t = 1.0 - back / length;
            let spot = ahead(from, off, t);
            let pulled = back > 0.0;
            if pulled && stands(spot, true) {
                return Some(spot);
            }
            // Only a thing keeps it off ground of its own kind.
            let held_off = self.pathing.crossable(Tile::at(spot), domain);
            let beside = held_off.then(|| self.beside_blocker(spot, from)).flatten();
            if let Some(beside) = beside.filter(|&b| stands(b, true)) {
                return Some(beside);
            }
            back += CELL_SIZE;
        }
        None
    }

    /// The spot a tile out along its facing from the thing blocking the
    /// tile under `spot`, on `side`'s side of it, if a thing does: the
    /// middle of the row of tiles along its edge.
    fn beside_blocker(&self, spot: [f32; 2], side: [f32; 2]) -> Option<[f32; 2]> {
        let tile = Tile::at(spot);
        let o = self.obstacles().find(|o| o.covers(tile))?;
        let [across, _] = tgmap::to_local(o.position, o.facing, spot);
        let [_, ahead] = tgmap::to_local(o.position, o.facing, side);
        let half = match o.shape {
            Shape::Point => 0.0,
            Shape::Circle { radius } => radius,
            Shape::Rect { height, .. } => height / 2.0,
        };
        let along = (half + CELL_SIZE / 2.0).copysign(ahead);
        Some(tgmap::from_local(o.position, o.facing, [across, along]))
    }

    /// Whether the unit at `u` finds no route to `to`, so doesn't set off:
    /// it has nowhere to [head](Self::headed_for) for, or its way there is cut
    /// short where it stands.
    pub(crate) fn no_route(&self, u: usize, to: [f32; 2]) -> bool {
        (self.headed_for(u, to)).is_none_or(|(to, _)| self.way_found(u, to).is_none())
    }

    /// What the member at `u` of the organization at `r`, heading for its
    /// place along its copy of the route, stretches its steps by while its
    /// leader drives at the `regiment`'s speed: the pace that brings it
    /// back to its place, half the way it's out of place each second, or
    /// on a detour the faster the further behind it is; never more than
    /// [`Rules::catchup_speed`](crate::Rules) times its `own` top speed.
    /// Nothing for one that's well ahead of its place.
    fn place_pace(&self, r: usize, u: usize, regiment: f32, own: f32) -> f32 {
        let organization = &self.organizations[r];
        let Some(lp) = self.pacer(r) else {
            return 1.0;
        };
        let leader = &self.units[organization.units[lp]];
        let p = organization.slot_of(u);
        // Without a formation there's no place to keep: each drives its
        // route at the regiment's speed, as the leader does.
        let Some(p) = p.filter(|&p| p != lp && regiment > 0.0 && !self.unorganized(r)) else {
            return 1.0;
        };
        let unit = &self.units[u];
        let most = self.rules.catchup_speed * own;
        if unit.course.detour {
            let behind = unit.route_left() - leader.route_left();
            let share = (behind / DETOUR_CATCHING_UP).clamp(0.0, 1.0);
            return (regiment + (most - regiment).max(0.0) * share) / regiment;
        }
        let along = leader.course.leg.map_or(leader.facing, |l| l.heading);
        let local = {
            let [px, py] = organization.offset_of(p);
            let [lx, ly] = organization.offset_of(lp);
            [px - lx, py - ly]
        };
        let (left, leads) = (unit.course.path.len(), leader.course.path.len());
        let ahead = match left == leads {
            true => {
                // Set out from the regiment's own position, trailing the
                // leader, not from the leader itself.
                let place = tgmap::from_local(organization.banner.at, along, local);
                let way = unit.course.leg.map_or(along, |l| l.heading);
                let [hx, hy] = way;
                let mut d = dot(displacement(unit.position, place), way);
                // Round a corner, the outer file has further to go.
                if let (Some(&next), Some(&after)) = (
                    unit.course.path.last(),
                    unit.course.path.iter().rev().nth(1),
                ) {
                    let near = crate::distance(unit.position, next);
                    let onward = heading(next, after);
                    if let (true, Some([nx, ny])) = (near < CORNER_REACH, onward) {
                        let turn = (hx * ny - hy * nx).signum();
                        d += local[0] * turn * (1.0 - near / CORNER_REACH);
                    }
                }
                d
            }
            false => {
                // Both measured along the leader's route.
                let d = unit.left_along_leaders() - leader.route_left();
                let behind = left as f32 - leads as f32;
                match d == 0.0 || d.signum() == behind.signum() {
                    true => d,
                    false => behind / 2.0,
                }
            }
        };
        let pace = (regiment + ahead / 2.0).min(most);
        match pace <= WAITING_PACE {
            true => 0.0,
            false => pace / regiment,
        }
    }

    /// The place in the organization at `r` of the member the rest keep
    /// their places from: its leader whenever that's present, else the one
    /// that took over, else the one that takes over now.
    pub(crate) fn pacer(&self, r: usize) -> Option<usize> {
        let organization = &self.organizations[r];
        let present = |&p: &usize| self.units[organization.units[p]].alive();
        (organization.leader.filter(present))
            .or(organization.pacer.filter(present))
            .or_else(|| self.next_pacer(r))
    }

    /// The unit of the organization at `r` that [`World::pacer`] picks.
    pub(crate) fn pacer_unit(&self, r: usize) -> Option<usize> {
        self.pacer(r).map(|p| self.organizations[r].units[p])
    }

    /// Who takes over leading the organization at `r` from a leader gone:
    /// the first of its members, in its layout's order, that's with it,
    /// and failing that the first present at all.
    fn next_pacer(&self, r: usize) -> Option<usize> {
        let organization = &self.organizations[r];
        let present = |&p: &usize| self.units[organization.units[p]].alive();
        let with = |p: &usize| present(p) && self.units[organization.units[*p]].with != Some(false);
        (0..organization.units.len())
            .find(with)
            .or_else(|| (0..organization.units.len()).find(present))
    }

    /// Has each organization keep who leads it: the member in its leader's
    /// place whenever there is one, else whoever took over from it, until
    /// that one goes too.
    pub(crate) fn keep_pacers(&mut self) {
        for r in 0..self.organizations.len() {
            let pacer = self.pacer(r);
            self.organizations[r].pacer = pacer;
        }
    }

    /// Has each regiment's member on its way to its place along a copy of
    /// its leader's route set its pace as it takes up a leg and on its
    /// beat: the pace that brings it back to its place. One well ahead of
    /// its place waits for it while the leader drives, and with the leader
    /// stopped its move ends there.
    fn keep_places(&mut self, tops: &[f32]) {
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            if !unit.alive() || unit.course.goal.is_none() || unit.closing.is_some() {
                self.units[u].course.pace = 1.0;
                continue;
            }
            let fresh = unit.course.leg.is_none();
            if fresh {
                let reach = self.rules.leg_reach;
                self.units[u].take_leg(reach);
            }
            let unit = &self.units[u];
            // It looked last step, and draws its next look this one, unless
            // it's standing to use an ability, which puts its looks off.
            let using = unit.in_use(self.time);
            let beat = unit.look == 0.0 && !using;
            if !(beat || fresh && unit.course.leg.is_some()) {
                continue;
            }
            if unit.course.sources.is_empty() {
                self.units[u].course.pace = 1.0;
                continue;
            }
            let r = unit.organization;
            // One waiting for the rest of its group doesn't look until it
            // goes on.
            if self.waiting_for_group(r) {
                continue;
            }
            let leader = self.pacer_unit(r).map(|l| &self.units[l]);
            let driving = leader.is_some_and(|l| l.moving());
            // A leader going after a target of its own is no guide to the
            // place its members are making for.
            let pace = match leader.is_some_and(|l| l.closing.is_some()) {
                true => 1.0,
                false => self.place_pace(r, u, tops[r], self.unit_speed(u)),
            };
            let facing = self.regiment_facing(r);
            let unit = &mut self.units[u];
            match (pace > 0.0, driving) {
                (true, _) | (false, true) => unit.course.pace = pace,
                (false, false) => {
                    unit.halt();
                    unit.facing = facing;
                    continue;
                }
            }
        }
    }

    /// The speed the organization at `r` hands its members: its own, none
    /// while it waits for the rest of its group or below
    /// [`REGIMENT_SPEED_MIN`], and for a unit on its own, no more than it
    /// was last given, a rise in its top speed waiting for its next move.
    fn handed_speed(&mut self, r: usize) -> f32 {
        // Standing for its group isn't a speed it's given.
        if self.waiting_for_group(r) {
            return 0.0;
        }
        let mut speed = self.regiment_speed(r);
        if self.lone(r) {
            let organization = &mut self.organizations[r];
            speed = speed.min(organization.given_speed);
            organization.given_speed = speed;
        }
        match speed < REGIMENT_SPEED_MIN {
            true => 0.0,
            false => speed,
        }
    }

    /// Moves every unit on along its path. One that's run out of path
    /// short of where it was to stop finds another way from where it is,
    /// until it's tried enough. One that's arrived faces its regiment's
    /// way, or as it came for a unit on its own; one that's given up keeps
    /// its facing. Regiments' members keep their places on the way, and
    /// one going back to its moving regiment goes at its catch-up speed.
    pub(crate) fn travel(&mut self) {
        let waiting: Vec<bool> = (0..self.organizations.len())
            .map(|r| self.waiting_for_group(r))
            .collect();
        let tops: Vec<f32> = (0..self.organizations.len())
            .map(|r| self.handed_speed(r))
            .collect();
        for (r, &top) in tops.iter().enumerate() {
            self.organizations[r].handed = top;
        }
        self.keep_places(&tops);
        let underway: Vec<bool> = (0..self.organizations.len())
            .map(|r| self.regiment_moving(r))
            .collect();
        let (now, step) = (self.time, self.step());
        // Members judged with their regiments this step share its zone.
        let mut zones = BTreeMap::new();
        let around = Surroundings::new(self);
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            let r = unit.organization;
            // Only one driving needs its speeds, which are dear to work out.
            let (limit, own) = match unit.moving() && !unit.in_air() {
                true => (
                    self.speed_limit(u).unwrap_or(f32::INFINITY),
                    self.unit_speed(u),
                ),
                false => (0.0, 0.0),
            };
            let facing = self.regiment_facing(r);
            let alone = self.lone(r);
            let unit = &mut self.units[u];
            unit.previous = unit.position;
            unit.blocked = None;
            // A move's count of time away from its regiment starts as it's
            // first driven.
            if unit.kept_up.is_none() && unit.course.goal.is_some() {
                unit.kept_up = Some(now);
            }
            if unit.in_air() {
                continue;
            }
            // One waiting for the rest of its group stands, not turning,
            // as does one using an ability till the use is over.
            let using = unit.in_use(now);
            if using || waiting[r] && unit.astray.is_none() && unit.errand.is_none() {
                (unit.speed, unit.set_off) = (0.0, false);
                continue;
            }
            let top = match (unit.astray, unit.errand) {
                (_, Some(Errand::Rejoin)) if underway[r] => self.rules.catchup_speed * own,
                (Some(astray), _) => astray.pace * own,
                (None, Some(_)) => own,
                (None, None) => tops[r],
            };
            // One on an order of its own arrives as it came.
            let alone = alone || unit.astray.is_some() || unit.errand.is_some();
            let reach = self.rules.leg_reach;
            if unit.look == 0.0 {
                unit.take_leg(reach);
                // A leg it snapped onto it looks at no sooner.
                let snapped = unit.course.leg.is_some_and(|l| l.snapped);
                let straight = unit.going_straight() && !snapped;
                self.units[u].look = self.look_seconds(u, straight);
            }
            let (now, pathing) = (self.time, &self.pathing);
            let (before, rest) = self.units.split_at_mut(u);
            let (unit, after) = rest.split_first_mut().expect("u is a unit");
            unit.ignoring.retain(|&(_, till)| now < till);
            let moving = !unit.course.path.is_empty();
            let others = |v: usize| match v < u {
                true => before.get(v),
                false => after.get(v.wrapping_sub(u + 1)),
            };
            let blocker = |unit: &Unit, to, began| {
                let shape = unit.shape?;
                let here = Obstacle::new(unit.position, began, shape);
                let probe = (to, unit.facing);
                around.blocker(pathing, others, unit, probe, Some(&here), Others::All)
            };
            let stood = !unit.set_off;
            let looked = match unit.drive((top.min(limit), own), reach, step, blocker) {
                Ok(looked) => looked,
                Err(b) => {
                    self.units[u].blocked = Some(b);
                    self.blocked(&around, u, b);
                    true
                }
            };
            let unit = &mut self.units[u];
            if stood && unit.set_off && now < unit.summoning_till {
                unit.summoning_till = f32::INFINITY;
            }
            if looked {
                self.think(u);
                // One going back is back from its first look inside, not
                // only once it stops.
                if self.units[u].errand == Some(Errand::Rejoin) {
                    self.judge_with(u, &mut zones);
                    if self.with_regiment(u) {
                        self.back_with_regiment(u);
                    }
                }
            }
            // It judges its stage done only when it looks, or checks where
            // it is on running out of route. A look a blocked step brings
            // on deals with that step first, unlike the original's
            // ([movement#lone-unit-held-at-corner]): planning again would
            // drop the way round it just found, every step.
            //
            // [movement#lone-unit-held-at-corner]: ../../../docs/spec/movement.toml
            let blocked = self.units[u].blocked.is_some();
            if looked && !blocked || self.units[u].course.path.is_empty() {
                self.end_area_stage(u);
            }
            self.arrive_or_try_again(u, (!alone).then_some(facing));
            if !self.units[u].moving() {
                self.units[u].set_off = false;
            }
            if moving && self.units[u].course.path.is_empty() {
                self.judge_with(u, &mut zones);
                if self.units[u].walked_out_of.is_some() {
                    self.walked_out(u);
                }
            }
            let unit = &mut self.units[u];
            if let Some(t) = &mut unit.trailer {
                t.follow(unit.position, unit.facing);
            }
        }
    }

    /// Has the unit at `u`, once it's run out of path short of where it was
    /// to stop, find another way from where it is, until it's tried enough;
    /// otherwise it stops, turning to `facing` if it got there.
    fn arrive_or_try_again(&mut self, u: usize, facing: Option<[f32; 2]>) {
        let unit = &self.units[u];
        let (true, Some(goal)) = (unit.course.path.is_empty(), unit.course.goal) else {
            return;
        };
        let (exact, ways) = (unit.exact, unit.ways);
        // Going to a thing, another way there is still to that thing.
        let (onto, approaching) = (unit.course.onto, unit.approaching);
        let there = self.got_to(u, goal, arrival_reach(exact));
        // A stage over areas done, once it's in or beside the area, the
        // next is planned afresh. The end of a tile route cut short isn't
        // the end of a stage: planning on from there is another try.
        let done = unit.stage_done;
        let ways = if done { 0 } else { ways };
        let again = (!there && ways < WAYS_TRIED)
            .then(|| match onto {
                Some(t) => self.plan_onto(u, goal, t, false),
                // Only a unit on its own plans its own way onto what it
                // was moved onto.
                None if self.lone(self.units[u].organization) => {
                    self.plan_led(u, goal, exact, false)
                }
                None => self.plan(u, goal, exact, false),
            })
            .flatten();
        if again.is_none() && !there {
            self.fail_move(u);
        }
        let unit = &mut self.units[u];
        match again {
            // Given up, it stops where it is, as it faces.
            None => {
                unit.halt();
                if let Some(facing) = facing.filter(|_| there) {
                    unit.facing = facing;
                }
            }
            Some(route) => {
                // Trying another way is the same move.
                let shelling = unit.shelling;
                unit.take_route(route, goal, exact);
                (unit.ways, unit.shelling) = (ways + 1, shelling);
                (unit.course.onto, unit.approaching) = (onto, approaching);
            }
        }
    }

    /// Has the unit at `u`, once it's in or beside the area a stage of its
    /// move was heading for, end the stage: a regiment's leader marks it
    /// done, driving on, for its regiment to plan the next, and any other
    /// plans it itself.
    fn end_area_stage(&mut self, u: usize) {
        let unit = &self.units[u];
        let Some(area) = unit.course.stage_area else {
            return;
        };
        if !self.pathing.path_areas().in_or_beside(area, unit.position) {
            return;
        }
        let r = unit.organization;
        let leads = !self.lone(r)
            && self.organizations[r].route_end.is_some()
            && self.pacer_unit(r) == Some(u);
        let unit = &mut self.units[u];
        // It keeps the area, and its way, for its regiment to judge the
        // stage by.
        if leads {
            (unit.course.stage_area, unit.stage_done) = (Some(area), true);
            return;
        }
        // Planned again at once, as when it's run out of route.
        unit.course.path.clear();
        unit.course.sources.clear();
        (unit.course.leg, unit.course.detours) = (None, 0);
        (unit.course.stage_area, unit.stage_done) = (None, true);
    }

    /// The members of the regiment at `r`, but for its leader at `l`, that
    /// something is in the way of, each with the points it's going round it
    /// by, next last: none for one yet to find a way.
    fn ways_round(&self, r: usize, l: usize) -> Vec<(usize, Vec<[f32; 2]>)> {
        (self.organizations[r].units.iter().copied())
            .filter(|&u| u != l && self.units[u].errand.is_none())
            .filter_map(|u| {
                let (unit, course) = (&self.units[u], &self.units[u].course);
                let own = course
                    .path
                    .len()
                    .saturating_sub(usize::from(course.detours));
                let points = course.path[own..].to_vec();
                (unit.blocked.is_some() || !points.is_empty()).then_some((u, points))
            })
            .collect()
    }

    /// Has each member in `rounds`, handed a route for its regiment's next
    /// stage, go on round what was in its way first. Unlike in the original
    /// ([movement#replanning-member-at-corner]), where a regiment planning
    /// again every step can have it wait at a corner until it's left behind.
    ///
    /// [movement#replanning-member-at-corner]: ../../../docs/spec/movement.toml
    fn keep_ways_round(&mut self, rounds: Vec<(usize, Vec<[f32; 2]>)>) {
        if rounds.is_empty() {
            return;
        }
        let around = Surroundings::new(self);
        for (u, mut points) in rounds {
            let unit = &self.units[u];
            if !unit.alive() || !unit.moving() || unit.course.detours > 0 {
                continue;
            }
            match (points.is_empty(), unit.blocked) {
                (false, _) => {
                    points.reverse();
                    self.detour_by(u, &points);
                }
                // The step it was blocked on only moved its next point to
                // where there's room, and the new route has it back.
                (true, Some(b)) => {
                    for _ in 0..2 {
                        let course = &self.units[u].course;
                        if course.detours == 0 && course.wait == 0.0 && !course.path.is_empty() {
                            self.blocked(&around, u, b);
                        }
                    }
                }
                (true, None) => {}
            }
        }
    }

    /// Whether the regiment at `r`, led by the unit at `l`, is on a stage of
    /// a long way whose area its own position is in or beside, and not
    /// taken up with a fight or with its leader gone after something.
    fn stage_reached(&self, r: usize, l: usize) -> bool {
        let organization = &self.organizations[r];
        let area = self.units[l].course.stage_area;
        let paths = self.pathing.path_areas();
        let busy = organization.task.resume.is_some()
            || !organization.engaged.is_empty()
            || self.units[l].closing.is_some();
        organization.stage
            && !busy
            && !self.lone(r)
            && area.is_some_and(|a| paths.in_or_beside(a, organization.banner.at))
    }

    /// Game seconds until the unit at `u` next looks at how its move is going,
    /// drawn afresh each time: sooner while it's driving `straight` for a
    /// spot of its own.
    fn look_seconds(&self, u: usize, straight: bool) -> f32 {
        let [fewest, most] = match straight {
            true => LOOKS_STRAIGHT,
            false => LOOKS,
        };
        // Drawn without drawing on the match's chances, each unit its own.
        let time = self.time.to_bits().rotate_left(16);
        let mut seed = self.rng ^ time ^ (u as u32).wrapping_mul(0x9e37_79b9);
        fewest + next_chance(&mut seed) * (most - fewest)
    }

    /// Has the unit at `u` look at how the leg it's driving is going:
    /// gives up turning onto a last leg that ends somewhere it can't turn
    /// onto, and, once it's done turning but is left well to the side of
    /// its leg, makes for the leg again at an angle, or straight for the
    /// leg's end where that comes first, unless something's in the way.
    fn think(&mut self, u: usize) {
        let unit = &self.units[u];
        let (Some(&next), Some(leg)) = (unit.course.path.last(), unit.course.leg) else {
            return;
        };
        // On its way round something, it keeps to that way.
        if unit.course.detours > 0 {
            return;
        }
        if unit.course.path.len() == 1 && !leg.snapped && unit.too_tight(next) {
            let unit = &mut self.units[u];
            unit.facing = leg.heading;
            unit.course.leg = Some(Leg {
                snapped: true,
                ..leg
            });
            return;
        }
        if unit.facing != leg.heading {
            return;
        }
        let at = unit.position;
        let [hx, hy] = leg.heading;
        let back = displacement(next, at);
        // How far to the leg's left it is, and short of its end.
        let aside = cross(leg.heading, back);
        let short = -dot(leg.heading, back);
        if aside.abs() < OFF_LINE {
            return;
        }
        // At 45°, or as much less as turning in and back out again leaves
        // room for.
        let room = match unit.turn_radius > 0.0 {
            true => 1.0 - aside.abs() / (2.0 * unit.turn_radius),
            false => -1.0,
        };
        let angle = libm::acosf(room.max(-1.0)).min(FRAC_PI_4);
        let along = aside.abs() / libm::tanf(angle);
        let dash = along >= short;
        let to = match dash {
            true => next,
            false => [
                at[0] + hy * aside + hx * along,
                at[1] - hx * aside + hy * along,
            ],
        };
        // What's clear as it is stays so without what it's caught on.
        let clear = |pathing: &Pathing| path::clear(pathing, unit.domain, at, to);
        if !clear(&self.pathing) && !clear(&self.pathing_for(u)) {
            return;
        }
        let unit = &mut self.units[u];
        unit.from = at;
        unit.course.leg = None;
        if dash {
            unit.facing = heading(at, next).unwrap_or(unit.facing);
            unit.course.detour = true;
            return;
        }
        unit.course.path.push(to);
        // Made from the same point of the leader's as the one it leads to.
        if let Some(&source) = unit.course.sources.last() {
            unit.course.sources.push(source);
        }
    }

    /// Has each organization's own position look where its leader is once
    /// a second, each on its own second, and slide that way at its
    /// catch-up pace. One standing in a fight doesn't look, so its
    /// members going after their targets don't take it with them.
    pub(crate) fn keep_banners(&mut self) {
        let step = self.step();
        for r in 0..self.organizations.len() {
            let fighting = !self.organizations[r].engaged.is_empty();
            if self.on_beat(r) && !fighting {
                let leader = self.pacer_unit(r).map(|l| self.units[l].position);
                self.organizations[r].banner.aim =
                    leader.unwrap_or_else(|| self.leader_position(r));
            }
            let banner = &mut self.organizations[r].banner;
            // There already, its pace needn't be worked out. Still set, as
            // equal zeros can differ in sign, which the match's hash sees.
            if banner.at == banner.aim {
                banner.at = banner.aim;
                continue;
            }
            let catchup = self.rules.catchup_speed * self.regiment_speed(r);
            let pace = catchup.max(self.rules.banner_catchup_floor);
            let banner = &mut self.organizations[r].banner;
            let (at, aim) = (banner.at, banner.aim);
            let left = crate::distance(at, aim);
            banner.at = match left <= pace * step {
                true => aim,
                false => {
                    let share = pace * step / left;
                    crate::lerp(at, aim, share)
                }
            };
        }
    }
}

#[cfg(test)]
impl World {
    /// Plays ticks until the organization at `r` has just looked, so its
    /// next look is a second away.
    pub(crate) fn just_looked(&mut self, r: usize) {
        while self.organizations[r].looks.last.map(|l| l + self.step()) != Some(self.time) {
            self.tick();
        }
    }

    /// Has each organization given a move while standing plan it now, as
    /// it would at its next look, for tests about what comes after.
    pub(crate) fn plan_pending(&mut self) {
        for r in 0..self.organizations.len() {
            if let Some(p) = self.organizations[r].task.pending {
                self.plan_given(r, p);
            }
        }
    }
}

impl Banner {
    /// One standing at `at`.
    pub(crate) fn at(at: [f32; 2]) -> Banner {
        Banner { at, aim: at }
    }
}

#[cfg(test)]
mod tests {

    use crate::testing::*;

    use tgdata::Shape;
    use tgmap::{Domain, Obstacle, Pathing, Tile};

    use crate::{
        ARRIVAL_REACH, Command, EXACT_REACH, Sides, TICK, Unit, World, distance, heading, within,
    };

    #[test]
    fn units_looking_at_their_move_sweep_their_shape_a_second_and_a_half_ahead() {
        let mut w = battle(&[1], vec![soldier(Vec::new())], at_war());
        let unit = &mut w.units[0];
        (unit.position, unit.facing) = ([10.0, 10.0], [0.0, 1.0]);
        unit.shape = Some(Shape::Circle { radius: 0.5 });
        let send = |unit: &mut Unit, to: [f32; 2]| {
            unit.take(vec![to], false);
            unit.take_leg(0.5);
            (unit.speed, unit.look) = (2.0, 0.0);
        };
        let blocked = |unit: &Unit, at: [f32; 2]| {
            let enemy = Obstacle::new(at, [0.0, 1.0], Shape::Circle { radius: 0.5 });
            unit.sweep(TICK).iter().any(|o| o.overlaps(&enemy))
        };
        send(unit, [10.0, 30.0]);
        // 3 ahead at 2 a second, its front at 13.5.
        assert!(blocked(unit, [10.0, 13.8]));
        assert!(!blocked(unit, [10.0, 14.2]));
        assert!(!blocked(unit, [11.2, 12.0]));
        // No further than its next point.
        send(unit, [10.0, 11.0]);
        assert!(!blocked(unit, [10.0, 12.2]));
        // Only as it looks, driving straight along its leg.
        send(unit, [10.0, 30.0]);
        unit.look = 3.0 * TICK;
        assert!(unit.sweep(TICK).is_empty());
        (unit.look, unit.facing) = (0.0, [0.6, 0.8]);
        assert!(unit.sweep(TICK).is_empty());
        // Nor while it stands, its route still set.
        (unit.facing, unit.speed) = ([0.0, 1.0], 0.0);
        assert!(unit.sweep(TICK).is_empty() && unit.next_step(TICK).is_none());
    }

    #[test]
    fn units_stood_somewhere_afresh_keep_nothing_of_what_they_were_doing() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        run(&mut w, 1.0);
        w.organizations[0].route_end = None;
        let u = &mut w.units[0];
        u.target = Some(crate::Target::Unit(1));
        u.shot = Some((3.0 * TICK, 0));
        u.closing = Some(1.0);
        u.stand_at([4.0, 6.0], [1.0, 0.0]);
        assert!(!u.moving() && u.speed == 0.0 && u.closing.is_none());
        assert_eq!((u.position, u.previous), ([4.0, 6.0], [4.0, 6.0]));
        assert_eq!((u.target, u.shot), (None, None));
        // It stays there, facing as it was stood.
        run(&mut w, 1.0);
        assert_eq!(w.units[0].position, [4.0, 6.0]);
        assert_eq!(w.units[0].facing, [1.0, 0.0]);
    }

    #[test]
    fn organizations_move_at_their_slowest_members_speed() {
        let mut w = led_from_its_place(Pathing::uniform(20, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        w.plan_pending();
        // Both at the slower's 2 a second, before the member's first look
        // has it keep to its place.
        run(&mut w, 0.5);
        assert!(near(w.units[0].position, [10.0, 11.0]));
        assert!(near(w.units[1].position, [11.0, 11.0]));
        assert!(w.units.iter().all(Unit::moving));
        run(&mut w, 6.0);
        assert!(near(w.units[0].position, [10.0, 20.0]));
        assert!(!w.units.iter().any(Unit::moving));
    }

    #[test]
    fn units_start_as_hurt_as_the_map_has_them() {
        let mut m = member(2, [10.0, 10.0], 2.0);
        m.fighter = Some(tgdata::Fighter {
            health: 200.0,
            ..tgdata::Fighter::default()
        });
        m.health = 0.25;
        let mut organization = organization(2, "soldier", 7, m);
        organization.primary = Some(0);
        organization.formations[0].id = String::new();
        let w = World::from_organizations(
            Sides::default(),
            Pathing::uniform(20, Domain::Land),
            &[organization],
        );
        assert_eq!(w.units[0].health, 50.0);
    }

    fn speeding(amount: f32) -> tgdata::CombatEffect {
        tgdata::CombatEffect {
            speed: amount,
            ..Default::default()
        }
    }

    #[test]
    fn a_retreating_regiment_takes_its_retreat_formation() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.rules
            .formation_effects
            .insert("file".into(), speeding(0.25));
        w.organizations[0].retreat = Some(1);
        assert_eq!(w.regiment_speed(0), 2.0);
        let run = crate::Command::Run {
            organization: 0,
            to: [10.0, 30.0],
            facing: None,
        };
        w.apply(7, run).unwrap();
        assert_eq!(w.organizations[0].current_formation(), 1);
        assert_eq!(w.regiment_speed(0), 2.5);
        // Its members take their places in it: the other behind the leader.
        let places = w.destination_places(0);
        assert!(near(places[1].1, [10.0, 9.0]), "{places:?}");
        // Without one, it keeps the formation it's in.
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.organizations[0].order = crate::Order::Run;
        assert_eq!(w.organizations[0].current_formation(), 0);
    }

    #[test]
    fn a_regiments_leader_has_its_position_for_its_place_whatever_its_offset() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.organizations[0].position = [10.0, 30.0];
        // The leader's offset is -1,0; the other's 1,0 as written.
        let places = w.destination_places(0);
        assert_eq!(places, [(0, [10.0, 30.0]), (1, [11.0, 30.0])]);
        // One that takes over has it too, and the place left keeps its
        // offset.
        w.units[0].die(0.0);
        w.keep_pacers();
        let places = w.destination_places(0);
        assert_eq!(places, [(0, [9.0, 30.0]), (1, [10.0, 30.0])]);
    }

    #[test]
    fn a_regiment_moves_at_its_formations_and_its_fights_speed() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        assert_eq!(w.regiment_speed(0), 2.0);
        w.rules
            .formation_effects
            .insert("line".into(), speeding(0.25));
        assert_eq!(w.regiment_speed(0), 2.5);
        // Engaged it adds its state's; targeted, without engaging back,
        // the other's.
        w.rules
            .combat_effects
            .insert(tgdata::ENGAGED.into(), speeding(0.25));
        w.rules
            .combat_effects
            .insert(tgdata::TARGETED.into(), speeding(-0.1));
        w.organizations[1]
            .engaged
            .push(crate::Piece::Organization(0));
        w.keep_targeted();
        assert!((w.regiment_speed(0) - 2.3).abs() < 1e-5);
        w.organizations[0]
            .engaged
            .push(crate::Piece::Organization(1));
        assert_eq!(w.regiment_speed(0), 3.0);
        // The amounts add, never below a twentieth.
        w.rules
            .formation_effects
            .insert("line".into(), speeding(-5.0));
        assert!((w.regiment_speed(0) - 0.1).abs() < 1e-5);
    }

    #[test]
    fn a_regiment_keeps_to_its_slowest_member_as_its_properties_have_it() {
        let mut w = battle(&[1], vec![soldier(Vec::new())], at_war());
        let mut tank = w.units[0].clone();
        tank.template = "tank".into();
        tank.speed_max = 1.0;
        w.units.push(tank);
        w.organizations[0].units.push(1);
        assert_eq!(w.regiment_speed(0), 1.0);
        // A technology on tanks speeds up only the tank.
        let mut engines = speeding(3.0);
        engines.requires = vec!["tank".into()];
        w.rules.combat_effects.insert("engines".into(), engines);
        w.rules.kinds.insert("tank".into(), kind(&["tank"]));
        w.grant(1, tgdata::Id::from("engines"));
        assert_eq!(w.regiment_speed(0), 2.0);
        // Once the slowest is gone the rest go at their own.
        w.units[0].die(0.0);
        assert_eq!(w.regiment_speed(0), 4.0);
    }

    #[test]
    fn units_speed_up_to_their_top_speed_and_stop_at_once() {
        let mut w = vehicle(2.0, 0.0, None);
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        // 2 a second faster each second, a tick's worth at a time, until
        // it's at 2 a second after a second: it's gone 1 and a tick's
        // worth further.
        run(&mut w, 1.0);
        assert!((w.units[0].speed - 2.0).abs() < 1e-4);
        assert!(
            near(w.units[0].position, [10.0, 11.0 + TICK]),
            "{:?}",
            w.units[0].position
        );
        run(&mut w, 15.0);
        assert!(near(w.units[0].position, [10.0, 30.0]));
        assert_eq!(w.units[0].speed, 0.0);
    }

    #[test]
    fn units_that_turn_over_time_drive_round_corners() {
        let mut w = vehicle(0.0, 1.0, None);
        move_to(&mut w, 7, 0, [20.0, 10.0]);
        w.plan_pending();
        w.tick();
        // A radian a second toward +x, at 2 a second that way.
        let u = &w.units[0];
        let (sin, cos) = libm::sincosf(TICK);
        let gone = 2.0 * TICK;
        assert!(near(u.facing, [sin, cos]), "{:?}", u.facing);
        assert!(near(u.position, [10.0 + gone * sin, 10.0 + gone * cos]));
        run(&mut w, 2.0);
        assert!(w.units[0].position[1] > 10.5, "it swings wide");
        while w.units[0].moving() {
            w.tick();
        }
        let u = &w.units[0];
        // Left to the side of where it was going, but near enough.
        assert!(!near(u.position, [20.0, 10.0]));
        assert!(
            within(u.position, [20.0, 10.0], ARRIVAL_REACH),
            "{:?}",
            u.position
        );
    }

    #[test]
    fn units_turn_faster_as_their_top_speed_rises() {
        let mut w = vehicle(0.0, 1.0, None);
        let faster = tgdata::CombatEffect {
            speed: 1.0,
            ..Default::default()
        };
        w.rules.formation_effects.insert("lone".into(), faster);
        move_to(&mut w, 7, 0, [20.0, 10.0]);
        w.plan_pending();
        w.tick();
        // Twice as fast, it turns twice as far, keeping its circle.
        let (sin, cos) = libm::sincosf(2.0 * TICK);
        assert!(
            near(w.units[0].facing, [sin, cos]),
            "{:?}",
            w.units[0].facing
        );
    }

    #[test]
    fn units_that_turn_over_time_stop_near_what_is_inside_their_turning_circle() {
        // It turns round a radius of 2 at its top speed.
        for to in [
            [10.0, 4.0],
            [11.0, 10.0],
            [8.0, 10.5],
            [10.0, 9.0],
            [4.0, 8.0],
        ] {
            let mut w = vehicle(0.0, 1.0, None);
            move_to(&mut w, 7, 0, to);
            w.plan_pending();
            let mut ticks = 0;
            while w.units[0].moving() {
                w.tick();
                ticks += 1;
                assert!(ticks < 300, "{to:?}: {:?}", w.units[0].position);
            }
            let at = w.units[0].position;
            assert!(within(at, to, ARRIVAL_REACH), "{to:?}: {at:?}");
        }
    }

    #[test]
    fn trailers_follow_their_hitch_round_corners() {
        let trailer = tgmap::Trailer {
            template: "gun".into(),
            hitch: [0.0, -2.0],
            coupling: [0.0, 1.0],
            placed: None,
            trailer: None,
        };
        let mut w = vehicle(0.0, 0.0, Some(trailer));
        let t = w.units[0].trailer.as_ref().unwrap();
        assert!(near(t.position, [10.0, 7.0]), "{:?}", t.position);
        assert!(near(t.facing, [0.0, 1.0]));
        move_to(&mut w, 7, 0, [20.0, 10.0]);
        w.plan_pending();
        w.tick();
        // The truck turns to +x at once and goes a tick at 2 a second: the
        // hitch swings out behind it and the trailer swings round after it.
        let t = w.units[0].trailer.as_ref().unwrap();
        let hitch = [8.0 + 2.0 * TICK, 10.0];
        let coupled = tgmap::from_local(t.position, t.facing, [0.0, 1.0]);
        assert!(near(coupled, hitch), "{coupled:?}");
        assert!(t.facing[0] < 0.0 && t.facing[1] > 0.0, "{:?}", t.facing);
        run(&mut w, 10.0);
        let t = w.units[0].trailer.as_ref().unwrap();
        assert!(near(t.facing, [1.0, 0.0]), "{:?}", t.facing);
        assert!(near(t.position, [17.0, 10.0]), "{:?}", t.position);
    }

    #[test]
    fn formations_turn_to_face_the_way_they_go() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        // Facing +x now, so the right-hand man ends up on the -y side of
        // the leader, who stands at the regiment's position.
        move_to(&mut w, 7, 0, [30.0, 10.0]);
        run(&mut w, 20.0);
        assert!(
            near(w.units[0].position, [30.0, 10.0]),
            "{:?}",
            w.units[0].position
        );
        // It stops within reach of its place, at whichever look finds it there.
        assert!(distance(w.units[1].position, [30.0, 9.0]) <= EXACT_REACH);
        assert!(near(w.units[0].facing, [1.0, 0.0]));
    }

    /// The two soldiers sent up to 10,30, the slower right-hand man,
    /// whose speed is the regiment's, standing at `at`.
    fn moved_with_the_right_hand_man_at(at: [f32; 2]) -> World {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.units[1].position = at;
        let to = [10.0, 30.0];
        move_to(&mut w, 7, 0, to);
        w.plan_pending();
        w
    }

    #[test]
    fn a_member_behind_its_place_catches_up_with_it() {
        let mut w = moved_with_the_right_hand_man_at([11.0, 6.0]);
        run(&mut w, 6.0);
        // At the regiment's speed of 2 it would still be 4 behind; it
        // closes in faster, up to 1.75 times its own top speed, on the
        // place that trails the leader.
        let (leader, behind) = (w.units[0].position[1], w.units[1].position[1]);
        assert!(leader - behind < 2.0, "{leader} {behind}");
        run(&mut w, 10.0);
        assert!(near(w.units[0].position, [10.0, 30.0]));
        // A leg ends within a hundredth of its end.
        assert!(distance(w.units[1].position, [11.0, 30.0]) <= 0.01);
    }

    #[test]
    fn a_member_well_ahead_of_its_place_waits_for_it() {
        let mut w = moved_with_the_right_hand_man_at([11.0, 22.0]);
        // From the moment it takes up its leg its place, beside the
        // leader, is well behind it, so it stands.
        run(&mut w, 1.5);
        let stood = w.units[1].position;
        run(&mut w, 1.0);
        assert!(near(w.units[1].position, stood));
        assert!(w.units[1].moving());
        run(&mut w, 15.0);
        assert!(near(w.units[1].position, [11.0, 30.0]));
    }

    #[test]
    fn a_member_keeps_its_place_round_the_regiments_trailing_position() {
        let mut w = moved_with_the_right_hand_man_at([11.0, 10.0]);
        run(&mut w, 2.0);
        // Beside the leader, the right-hand man is ahead of his place by as
        // far as the regiment's own position trails the leader.
        let o = &mut w.organizations[0];
        let leader = w.units[0].position;
        (o.banner.at, o.banner.aim) = ([leader[0], leader[1] - 2.0], leader);
        w.units[1].position = [leader[0] + 2.0, leader[1]];
        w.units[1].look = 0.0;
        w.tick();
        let pace = w.units[1].course.pace;
        // The regiment's speed less half the 2 it's ahead, over its speed.
        let regiment = w.regiment_speed(0);
        assert!((pace - (regiment - 1.0) / regiment).abs() < 0.05, "{pace}");
    }

    #[test]
    fn a_regiments_time_before_it_gives_up_runs_from_the_order() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        let ordered = w.time;
        move_to(&mut w, 7, 0, [10.0, 35.0]);
        w.time += 5.0 * TICK;
        w.plan_pending();
        assert_eq!(w.organizations[0].sent, ordered);
    }

    #[test]
    fn a_member_catches_up_no_faster_than_its_catchup_speed() {
        let mut w = led_from_its_place(Pathing::uniform(20, Domain::Land));
        w.units[1].position = [11.0, 1.0];
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        w.rules.catchup_speed = 1.25;
        run(&mut w, 1.2);
        let from = w.units[1].position[1];
        run(&mut w, 1.0);
        // Far behind, it would ask for far more than 1.25 × its 2.
        let went = w.units[1].position[1] - from;
        assert!((went - 2.5).abs() < 0.05, "{went}");
    }

    #[test]
    fn a_regiments_own_position_trails_its_leader_on_the_march() {
        let mut w = moved_with_the_right_hand_man_at([11.0, 1.0]);
        w.organizations[0].leader = Some(0);
        run(&mut w, 3.0);
        let behind = distance(w.units[0].position, w.organizations[0].banner.at);
        assert!(behind > 0.5 && behind < 4.0, "{behind}");
        // Once its leader stops, it catches up with him.
        run(&mut w, 20.0);
        assert!(distance(w.units[0].position, w.organizations[0].banner.at) < 1e-3);
    }

    #[test]
    fn a_regiments_own_position_catches_up_no_slower_than_the_floor() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        // 0.1 × the regiment's 2 would be well under the floor of 0.5.
        w.rules.catchup_speed = 0.1;
        w.organizations[0].leader = Some(0);
        let [x, y] = w.organizations[0].banner.at;
        w.units[0].position = [x, y + 10.0];
        run(&mut w, 1.0);
        let was = w.organizations[0].banner.at;
        run(&mut w, 1.0);
        let went = distance(was, w.organizations[0].banner.at);
        assert!((went - 0.5).abs() < 0.01, "{went}");
    }

    /// The pace the right-hand man keeps, 2 to his leader's right, both
    /// heading north from 10, his leader with `leads` and he with `path`
    /// left (next point last), at a regiment speed of 2.
    fn pace_on(leads: Vec<[f32; 2]>, path: Vec<[f32; 2]>, detour: bool) -> f32 {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.units[0].course.path = leads;
        w.units[1].course.path = path;
        w.units[1].course.detour = detour;
        w.rules.catchup_speed = 1.75;
        w.place_pace(0, 1, 2.0, 2.0)
    }

    #[test]
    fn members_keep_place_round_corners_on_other_legs_and_on_detours() {
        let leads = vec![[9.0, 40.0], [9.0, 30.0]];
        // Level with its place, on the same leg, it keeps the regiment's speed.
        assert!(
            (pace_on(leads.clone(), vec![[11.0, 40.0], [11.0, 30.0]], false) - 1.0).abs() < 1e-4
        );
        // Near a right turn it's on the inside, so slows; a left, it's
        // outside, so speeds up.
        let inside = pace_on(leads.clone(), vec![[30.0, 12.0], [11.0, 12.0]], false);
        let outside = pace_on(leads.clone(), vec![[-5.0, 12.0], [11.0, 12.0]], false);
        assert!(inside < 1.0 && outside > 1.0, "{inside} {outside}");
        // A point behind the leader though less far to go, it goes by
        // the points: half a point's worth faster.
        let behind = pace_on(
            leads.clone(),
            vec![[11.0, 39.0], [11.0, 30.0], [11.0, 12.0]],
            false,
        );
        assert!((behind - (2.0 + 0.25) / 2.0).abs() < 1e-4, "{behind}");
        // On a detour 4 or more behind, flat out.
        let detour = pace_on(leads, vec![[11.0, 60.0]], true);
        assert!((detour - 1.75).abs() < 1e-4, "{detour}");
    }

    #[test]
    fn members_follow_the_leaders_route_alongside_it_meeting_its_corners() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.organizations[0].pacer = None;
        w.organizations[0].travelling = true;
        // North to 9,30, then east to 29,30: a right turn.
        let route = vec![[29.0, 30.0], [9.0, 30.0]];
        w.take_copy(0, 0, 1, &route, ([29.0, 28.0], false), false);
        // 2 to the leader's right, it turns inside the corner, before it.
        let unit = &w.units[1];
        assert_eq!(unit.course.path.len(), 2);
        assert!(
            near(unit.course.path[1], [11.0, 28.0]),
            "{:?}",
            unit.course.path
        );
        assert!(near(unit.course.path[0], [29.0, 28.0]));
        // Its first leg holds the leader's heading, north.
        let [fx, fy] = [
            unit.course.path[1][0] - unit.from[0],
            unit.course.path[1][1] - unit.from[1],
        ];
        assert!(fx.abs() < 1e-4 && fy > 0.0);
    }

    #[test]
    fn a_member_walled_off_from_its_place_goes_round_to_it() {
        // A wall right across the member's line north, but not the leader's.
        let wall = Obstacle::new(
            [13.0, 21.0],
            [0.0, 1.0],
            Shape::Rect {
                width: 6.0,
                height: 2.0,
            },
        );
        let mut pathing = Pathing::uniform(20, Domain::Land);
        pathing.block(&wall);
        let mut w = world(pathing.clone());
        w.scenery.push(wall);
        for unit in &mut w.units {
            unit.shape = Some(Shape::Circle { radius: 0.5 });
        }
        move_to(&mut w, 7, 0, [9.0, 30.0]);
        // Its place has room, so it goes round the wall to it.
        for _ in 0..(20.0 / crate::TICK) as usize {
            w.tick();
            let tile = Tile::at(w.units[1].position);
            assert!(
                pathing.passable(tile, Domain::Land),
                "{:?}",
                w.units[1].position
            );
        }
        let at = w.units[1].position;
        assert!(within(at, [10.0, 30.0], ARRIVAL_REACH), "{at:?}");
    }

    #[test]
    fn members_go_back_to_their_places_after_being_kept_from_them() {
        let mut pathing = Pathing::uniform(20, Domain::Land);
        // The right-hand man's place at 10.5,20 is blocked.
        pathing.set_blocked(Tile::new(5, 10));
        let mut w = world(pathing);
        move_to(&mut w, 7, 0, [9.5, 20.0]);
        run(&mut w, 10.0);
        assert!(!near(w.units[1].position, [10.5, 20.0]));
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        run(&mut w, 10.0);
        // Facing along the last leg of a way from just off the line.
        assert!(distance(w.units[0].position, [10.0, 30.0]) < 0.2);
        assert!(distance(w.units[1].position, [11.0, 30.0]) < 0.2);
    }

    #[test]
    fn changing_formation_rearranges_them_where_they_stand() {
        let mut w = led_from_its_place(Pathing::uniform(20, Domain::Land));
        w.apply(
            7,
            Command::Formation {
                organization: 0,
                formation: 1,
            },
        )
        .unwrap();
        run(&mut w, 5.0);
        assert!(near(w.units[0].position, [10.0, 10.0]));
        assert!(near(w.units[1].position, [10.0, 9.0]));
        assert!(near(w.units[1].facing, [0.0, 1.0]));
    }

    #[test]
    fn units_go_around_what_blocks_them() {
        let mut pathing = Pathing::uniform(20, Domain::Land);
        for x in 0..15 {
            pathing.set_blocked(Tile::new(x, 8));
        }
        let mut w = world(pathing.clone());
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        for _ in 0..crate::testing::steps_in(40.0) {
            w.tick();
            for u in &w.units {
                let tile = Tile::at(u.position);
                assert!(pathing.passable(tile, Domain::Land), "{:?}", u.position);
            }
        }
        // Facing along the way's last leg, back round the wall's end.
        let facing = w.organizations[0].facing;
        assert!(facing[0] < -0.5, "{facing:?}");
        for u in &w.units {
            assert!(!u.moving() && near(u.facing, facing));
            let off = distance(u.position, [10.0, 30.0]);
            assert!(off <= 1.0 + ARRIVAL_REACH, "{off}");
        }
    }

    #[test]
    fn units_pass_through_scenery_they_stand_in() {
        // A rock around the left-hand man, blocking every tile near him.
        let rock = Obstacle {
            position: [9.0, 10.0],
            facing: [0.0, 1.0],
            shape: Shape::Circle { radius: 3.0 },
            soft: Shape::Circle { radius: 4.0 },
        };
        let mut pathing = Pathing::uniform(20, Domain::Land);
        pathing.block(&rock);
        let mut w = world(pathing);
        w.scenery.push(rock);
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        run(&mut w, 10.0);
        assert!(distance(w.units[0].position, [10.0, 30.0]) < 0.05);
    }

    #[test]
    fn units_pass_through_what_their_shape_overlaps() {
        // A wall right across the map, 2 ahead of them: it doesn't block
        // their tiles, but the left-hand man is big enough to overlap it.
        let wall = Obstacle {
            position: [20.0, 12.5],
            facing: [0.0, 1.0],
            shape: Shape::Rect {
                width: 40.0,
                height: 1.0,
            },
            soft: Shape::Rect {
                width: 41.0,
                height: 2.0,
            },
        };
        let mut pathing = Pathing::uniform(20, Domain::Land);
        pathing.block(&wall);
        let mut w = world(pathing);
        w.scenery.push(wall);
        w.units[0].shape = Some(Shape::Circle { radius: 2.5 });
        w.units[1].shape = Some(Shape::Circle { radius: 0.5 });
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        run(&mut w, 10.0);
        assert!(distance(w.units[0].position, [10.0, 30.0]) < 0.05);
        assert!(w.units[1].position[1] < 12.0);
    }

    #[test]
    fn a_regiment_turns_to_the_facing_its_move_was_dragged_out_with() {
        let order = |facing| crate::Command::Move {
            organization: 0,
            to: [10.0, 30.0],
            facing,
        };
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.apply(7, order(Some([2.0, 0.0]))).unwrap();
        run(&mut w, 15.0);
        assert!(near(w.organizations[0].facing, [1.0, 0.0]));
        // Its leader at its position, the right-hand man to the south.
        assert!(distance(w.units[0].position, [10.0, 30.0]) < 0.5);
        assert!(distance(w.units[1].position, [10.0, 29.0]) < 0.5);
        // Without one, it faces along its last leg.
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.apply(7, order(None)).unwrap();
        run(&mut w, 15.0);
        assert!(near(w.organizations[0].facing, [0.0, 1.0]));
        // A unit on its own pays it no heed.
        let mut w = lone_vehicle();
        w.apply(7, order(Some([1.0, 0.0]))).unwrap();
        run(&mut w, 15.0);
        assert!(near(w.units[0].position, [10.0, 30.0]) || !w.units[0].moving());
        assert!(near(w.units[0].facing, [0.0, 1.0]));
    }

    #[test]
    fn a_regiment_sent_to_face_a_way_turns_to_it_once_there() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.send(0, [10.0, 30.0], [1.0, 0.0]);
        run(&mut w, 13.0);
        // It arrives, rather than giving the move up.
        let r = &w.organizations[0];
        assert!(r.route_end.is_none() && r.tries == 0 && r.turn_to.is_none());
        assert!(distance(r.position, [10.0, 30.0]) < 1e-3);
        run(&mut w, 2.0);
        // Its leader at its position, the right-hand man to the south.
        assert!(distance(w.units[0].position, [10.0, 30.0]) < 0.5);
        assert!(distance(w.units[1].position, [10.0, 29.0]) < 0.5);
        assert!(
            w.units
                .iter()
                .all(|u| !u.moving() && near(u.facing, [1.0, 0.0]))
        );
    }

    #[test]
    fn a_member_that_joins_a_moving_regiment_is_handed_a_copy_of_its_route() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 60.0]);
        run(&mut w, 2.0);
        // Put back as a fresh member, standing well behind.
        w.units[1].stand_at([11.0, 2.0], [0.0, 1.0]);
        run(&mut w, 1.1);
        let unit = &w.units[1];
        assert!(unit.moving() && !unit.course.sources.is_empty());
        assert!(
            near(unit.course.path[0], [11.0, 60.0]),
            "{:?}",
            unit.course.path
        );
    }

    #[test]
    fn a_member_back_inside_its_moving_regiments_zone_is_handed_a_fresh_copy() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.organizations[0].control_range = 4.0;
        move_to(&mut w, 7, 0, [10.0, 70.0]);
        run(&mut w, 1.0);
        // Cut off well behind, it's seen to be away at the next look...
        w.units[1].position = [11.0, 1.0];
        run(&mut w, 1.1);
        assert_eq!(w.units[1].with, Some(false));
        // ...and handed a copy afresh once it's back beside the leader.
        let beside = w.units[0].position;
        w.units[1].position = [beside[0] + 2.0, beside[1]];
        w.units[1].course.path.clear();
        run(&mut w, 1.1);
        let unit = &w.units[1];
        assert_eq!(unit.with, Some(true));
        assert!(
            unit.moving() && !unit.course.sources.is_empty(),
            "{:?}",
            unit.course.path
        );
    }

    #[test]
    fn a_regiment_whose_leader_falls_on_the_way_still_arrives() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.send(0, [10.0, 30.0], [1.0, 0.0]);
        run(&mut w, 3.0);
        w.units[0].die(w.time);
        run(&mut w, 15.0);
        // The one left takes over and, once at its place, turns east.
        assert!(w.organizations[0].route_end.is_none());
        assert!(
            near(w.units[1].facing, [1.0, 0.0]),
            "{:?}",
            w.units[1].facing
        );
    }

    #[test]
    fn a_regiment_faces_along_the_leg_its_leader_is_on() {
        let mut pathing = Pathing::uniform(20, Domain::Land);
        for x in 0..15 {
            pathing.set_blocked(Tile::new(x, 8));
        }
        let mut w = world(pathing);
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        let r = &w.organizations[0];
        let leader = &w.units[0];
        let next = *leader.course.path.last().unwrap();
        let first = heading(leader.position, next);
        // It sets off facing along the first leg, its places turned with it.
        assert_eq!(r.heading, first);
        assert_ne!(Some(r.facing), first);
        let mut headings = vec![w.regiment_facing(0)];
        for _ in 0..crate::testing::steps_in(40.0) {
            w.tick();
            let r = &w.organizations[0];
            if r.route_end.is_none() {
                break;
            }
            if headings.last() != Some(&w.regiment_facing(0)) {
                headings.push(w.regiment_facing(0));
            }
        }
        assert!(headings.len() >= 3, "{headings:?}");
        // There, it faces along the last leg.
        assert_eq!(w.organizations[0].heading, None);
        assert_eq!(Some(&w.organizations[0].facing), headings.last());
    }

    #[test]
    fn a_regiments_places_are_set_out_from_its_trailing_position_on_the_way() {
        let mut w = led_from_its_place(Pathing::uniform(20, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        run(&mut w, 3.0);
        let r = &w.organizations[0];
        let at = w.regiment_position(0);
        // The leader's place is the regiment's position, whatever its
        // offset, which trails it rather than standing where it was sent.
        let [(_, leads), (_, right)] = w.formation_places(0)[..] else {
            panic!();
        };
        assert!(near(leads, at));
        assert!(near(right, [at[0] + 1.0, at[1]]));
        assert!(distance(at, r.position) > 5.0);
        assert!(distance(leads, w.units[0].position) < 4.0);
    }

    #[test]
    fn a_regiment_arrives_once_its_own_position_is_where_it_was_sent() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        w.plan_pending();
        while w.units[0].moving() {
            w.tick();
        }
        // The leader's there, but the regiment's position, trailing it,
        // isn't yet.
        assert!(w.organizations[0].route_end.is_some());
        run(&mut w, 3.0);
        assert!(w.organizations[0].route_end.is_none());
        assert!(within(w.regiment_position(0), [10.0, 20.0], ARRIVAL_REACH));
    }

    #[test]
    fn a_regiment_looks_again_the_step_after_it_plans_and_a_second_after_otherwise() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 35.0]);
        while w.organizations[0].task.pending.is_some() {
            w.tick();
        }
        let planned = w.time - TICK;
        assert_eq!(w.organizations[0].looks.next, Some(planned + TICK));
        w.tick();
        // Its leader driving, it looks a second after that look.
        let looks = w.organizations[0].looks;
        assert_eq!(looks.last, Some(planned + TICK));
        assert_eq!(looks.next, Some(planned + TICK + 1.0));
    }

    #[test]
    fn a_regiment_whose_leader_is_there_waits_for_its_own_position_rather_than_give_up() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        let to = [10.0, 35.0];
        move_to(&mut w, 7, 0, to);
        w.plan_pending();
        while w.units[0].moving() {
            w.tick();
        }
        let sent = w.organizations[0].sent;
        assert!(w.time - sent > w.rules.move_fail_seconds);
        let leader = w.units[0].position;
        // Its next look plans a leg the leader stands on already, so the
        // leader stays put and the regiment looks again the step after.
        let tries = w.organizations[0].tries;
        while w.organizations[0].tries == tries {
            w.tick();
        }
        let looks = w.organizations[0].looks;
        assert_eq!(looks.next, looks.last.map(|l| l + TICK));
        run_until(&mut w, 3.0, |w| w.organizations[0].route_end.is_none());
        assert_eq!(w.units[0].position, leader);
        assert_eq!(w.regiment_position(0), to);
    }

    #[test]
    fn a_regiment_whose_leader_stops_short_sends_it_again_then_gives_up() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 70.0]);
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].tries, 1);
        // Its leader stops short, and is sent on again along the route at
        // its next look, which then waits 2 s.
        let resent = super::RESENT_LOOK;
        for tries in [2, 3] {
            w.units[0].halt();
            run(&mut w, resent);
            assert_eq!(w.organizations[0].tries, tries);
            assert!(w.units[0].moving());
        }
        // Tried three times, it gives up only once 5 seconds have gone by
        // since the order, resting where it stands.
        w.units[0].halt();
        run(&mut w, resent);
        let r = &w.organizations[0];
        assert!(r.route_end.is_none() && !r.travelling);
        assert!(distance(r.position, [10.0, 70.0]) > 10.0);
    }

    #[test]
    fn a_regiment_speed_below_a_tenth_stops_its_members() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        w.organizations[0].task.ordered_speed = Some(0.09);
        run(&mut w, 2.0);
        assert!(near(w.units[0].position, [9.0, 10.0]));
        assert!(near(w.units[1].position, [11.0, 10.0]));
        w.organizations[0].task.ordered_speed = Some(0.1);
        run(&mut w, 2.0);
        assert!(w.units[0].position[1] > 10.1);
    }

    #[test]
    fn a_unit_on_its_own_speeds_up_only_at_its_next_move() {
        let mut w = vehicle(0.0, 0.0, None);
        w.units[0].template = "tank".into();
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        run(&mut w, 1.0);
        let faster = speeding(1.0);
        w.rules.formation_effects.insert("lone".into(), faster);
        let y = w.units[0].position[1];
        run(&mut w, 1.0);
        assert!((w.units[0].position[1] - y - 2.0).abs() < 1e-3);
        // Slowed, it drops at once.
        w.rules
            .formation_effects
            .insert("lone".into(), speeding(-0.5));
        let y = w.units[0].position[1];
        run(&mut w, 1.0);
        assert!((w.units[0].position[1] - y - 1.0).abs() < 1e-3);
        w.rules
            .formation_effects
            .insert("lone".into(), speeding(1.0));
        move_to(&mut w, 7, 0, [10.0, 40.0]);
        run(&mut w, 0.5);
        let y = w.units[0].position[1];
        run(&mut w, 1.0);
        assert!((w.units[0].position[1] - y - 4.0).abs() < 1e-3);
    }

    #[test]
    fn a_unit_on_its_own_sets_off_once_its_group_stops_waiting() {
        let mut w = vehicle(0.0, 0.0, None);
        w.units[0].template = "tank".into();
        w.organizations[0].group_speed = Some(0.0);
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        run(&mut w, 1.0);
        let y = w.units[0].position[1];
        w.organizations[0].group_speed = None;
        run(&mut w, 1.0);
        assert!(w.units[0].position[1] - y > 0.5);
    }

    #[test]
    fn a_regiment_doing_what_has_no_formation_holds_its_broken_formations_speed() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        (w.rules.formation_effects).insert("line".into(), speeding(-0.25));
        w.rules
            .broken_effects
            .insert("squad".into(), speeding(0.25));
        assert_eq!(w.regiment_speed(0), 1.5);
        let doing = w.activity(0);
        (w.rules.formationless_states).insert(doing.into());
        assert_eq!(w.regiment_speed(0), 2.5);
    }

    #[test]
    fn an_exhausted_regiment_takes_up_a_new_formation_at_once_and_a_routing_one_later() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.organizations[0].mind = crate::Mind::Routing {
            to: None,
            until: 1000.0,
            retry: 1000.0,
        };
        w.set_formation(7, 0, 1).unwrap();
        assert_eq!(w.organizations[0].formation, 1);
        assert!(!w.underway(0));
        w.organizations[0].mind = crate::Mind::Exhausted;
        w.set_formation(7, 0, 0).unwrap();
        w.set_formation(7, 0, 1).unwrap();
        assert!(w.underway(0));
        // Fighting, it keeps to its combat formation.
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let o = &mut w.organizations[0];
        (o.mind, o.combat) = (crate::Mind::Exhausted, Some(0));
        o.engaged.push(crate::Piece::Organization(0));
        w.set_formation(7, 0, 1).unwrap();
        assert!(!w.underway(0));
    }

    #[test]
    fn a_regiment_finds_it_is_targeted_at_its_next_check() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        (w.rules.combat_effects).insert(tgdata::TARGETED.into(), speeding(-0.1));
        while w.time % 1.0 != TICK {
            w.tick();
        }
        w.organizations[1]
            .engaged
            .push(crate::Piece::Organization(0));
        w.tick();
        assert_eq!(w.regiment_speed(0), 2.0);
        run(&mut w, 1.0);
        assert!((w.regiment_speed(0) - 1.8).abs() < 1e-5);
    }

    #[test]
    fn a_regiment_a_building_fires_on_is_in_a_fight_but_not_targeted() {
        let mut pillbox = building(20, 2, [16.0, 10.0]);
        pillbox.fighter.weapons = vec![rifle(12.0, 1.0)];
        let mut w = with_buildings(
            battle(&[1], vec![soldier(Vec::new())], at_war()),
            &[pillbox],
        );
        (w.rules.combat_effects).insert(tgdata::TARGETED.into(), speeding(-0.1));
        assert!(!w.fighting(0));
        w.buildings[0].aimed = vec![Some(crate::Target::Unit(0))];
        assert!(w.fighting(0));
        run(&mut w, 1.0);
        assert_eq!(w.fight_state(0), None);
        assert_eq!(w.regiment_speed(0), 2.0);
    }

    #[test]
    fn only_a_regiment_engaged_by_another_regiment_is_targeted() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[1]
            .engaged
            .push(crate::Piece::Organization(0));
        run(&mut w, 1.0);
        assert_eq!(w.fight_state(0), Some(tgdata::TARGETED));
        // Not by a unit on its own.
        w.units[1].template = "squad".into();
        assert!(w.lone(1));
        run(&mut w, 1.0);
        assert_eq!(w.fight_state(0), None);
        // Nor is a unit on its own.
        w.units[1].template = "soldier".into();
        w.units[0].template = "squad".into();
        w.organizations[0].checked_as = None;
        run(&mut w, 1.0);
        assert_eq!(w.fight_state(0), None);
    }

    #[test]
    fn what_a_regiment_hands_down_reaches_only_members_of_the_kind_it_needs() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.units[0].template = "tank".into();
        w.rules.kinds.insert("tank".into(), kind(&["tank"]));
        let mut tanks = speeding(0.5);
        tanks.requires = vec!["tank".into()];
        w.rules
            .formation_effects
            .insert("line".into(), tanks.clone());
        assert_eq!((w.unit_speed(0), w.unit_speed(1)), (4.5, 2.0));
        // So do the properties it holds for a time, but for a special
        // operation's, which reach every member.
        w.rules.formation_effects.clear();
        w.rules.combat_effects.insert("diesel".into(), tanks);
        let held = |by| crate::Held {
            property: "diesel".into(),
            until: f32::INFINITY,
            by,
        };
        w.organizations[0].properties.push(held(None));
        assert_eq!((w.unit_speed(0), w.unit_speed(1)), (4.5, 2.0));
        w.organizations[0].properties = vec![held(Some(7))];
        assert_eq!((w.unit_speed(0), w.unit_speed(1)), (4.5, 3.0));
    }

    #[test]
    fn a_member_well_ahead_of_its_place_ends_its_move_once_its_leader_has_stopped() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        let r = &mut w.organizations[0];
        (r.route_end, r.position, r.facing, r.task.ordered_speed) =
            (Some([10.0, 20.0]), [10.0, 20.0], [1.0, 0.0], Some(0.15));
        // Its leader stands short, and it's level with the leader's point.
        w.units[1].take(vec![[11.0, 20.0]], false);
        w.units[1].position = [11.0, 20.0 - 1e-3];
        w.units[1].course.sources = vec![[11.0, 20.0 - 1e-3]];
        w.tick();
        let unit = &w.units[1];
        assert!(unit.course.goal.is_none() && !unit.moving());
        assert_eq!(unit.facing, [1.0, 0.0]);
    }

    #[test]
    fn a_member_cut_off_from_its_moving_regiment_makes_its_way_back_at_its_catchup_speed() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.organizations[0].control_range = 4.0;
        w.units[1].position = [36.0, 2.0];
        move_to(&mut w, 7, 0, [10.0, 60.0]);
        // Away from it for 2 seconds of its route, it goes back.
        run(&mut w, 3.0);
        assert_eq!(w.units[1].errand, Some(crate::astray::Errand::Rejoin));
        // It heads for the regiment at its catch-up speed.
        run(&mut w, 0.5);
        let unit = &w.units[1];
        assert!((unit.speed - 1.75 * 2.0).abs() < 1e-4, "{}", unit.speed);
        // Back with it, it's handed the regiment's speed with a fresh copy.
        run_until(&mut w, 30.0, |w| w.units[1].errand.is_none());
        run(&mut w, 1.0);
        let unit = &w.units[1];
        assert!(unit.errand.is_none() && unit.with == Some(true));
        assert!((unit.speed - 2.0).abs() < 1e-4, "{}", unit.speed);
    }

    /// The regiment routing, each member keeping where it stood from the
    /// leader: the right-hand man 2 to his right.
    fn routing(w: &mut World) {
        let r = &mut w.organizations[0];
        r.mind = crate::Mind::Routing {
            to: None,
            until: f32::INFINITY,
            retry: f32::INFINITY,
        };
        r.broken_places = vec![[0.0, 0.0], [2.0, 0.0]];
        (r.control_range, r.travelling, r.position) = (4.0, true, [10.0, 30.0]);
    }

    #[test]
    fn a_member_away_from_a_regiment_with_no_formation_makes_for_the_routes_first_point() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        routing(&mut w);
        w.units[1].position = [30.0, 10.0];
        w.take_places(0);
        // Not a copy of the route, but a way of its own to the first point
        // moved by where it stood from the leader.
        let unit = &w.units[1];
        assert!(unit.course.sources.is_empty());
        assert_eq!(unit.course.goal, Some([12.0, 30.0]));
    }

    #[test]
    fn a_member_of_a_regiment_with_no_formation_drives_at_its_speed() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        routing(&mut w);
        w.take_places(0);
        // Fallen behind where it stood from the leader, it doesn't hurry.
        w.units[1].position[1] -= 3.0;
        run(&mut w, 1.0);
        assert!(w.units[1].moving());
        assert_eq!(w.units[1].course.pace, 1.0);
    }

    #[test]
    fn a_member_joining_a_regiment_with_no_formation_turns_its_offset_with_the_route() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        routing(&mut w);
        let r = &mut w.organizations[0];
        // 2 south of the leader on the map, to its right facing east.
        (r.broken_places, r.facing) = (vec![[0.0, 0.0], [0.0, -2.0]], [1.0, 0.0]);
        w.units[0].position = [10.0, 10.0];
        w.units[1].position = [10.0, 8.0];
        // East, then north.
        let route = [[30.0, 30.0], [30.0, 10.0]];
        w.take_copy(0, 0, 1, &route, ([32.0, 30.0], false), true);
        let path = &w.units[1].course.path;
        assert!(near(path[0], [32.0, 30.0]), "{path:?}");
        assert!(near(path[1], [32.0, 8.0]), "{path:?}");
    }

    #[test]
    fn a_regiment_in_another_formation_than_it_set_off_in_sets_off_afresh() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        assert_eq!(w.organizations[0].moving_in, 0);
        // Its order now a retreat, in its retreat formation.
        (w.organizations[0].retreat, w.organizations[0].order) = (Some(1), crate::Order::Run);
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].moving_in, 1);
        let places = w.destination_places(0);
        assert!(near(w.units[1].course.goal.unwrap(), places[1].1));
    }

    #[test]
    fn a_member_joining_a_regiment_with_no_formation_is_handed_a_copy() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        routing(&mut w);
        w.take_places(0);
        w.units[1].halt();
        w.units[1].with = None;
        run(&mut w, 1.0);
        let unit = &w.units[1];
        assert!(!unit.course.sources.is_empty());
        // Moved by where it last stood from the leader, 2 to its right,
        // not where it stands now.
        let (end, from) = (unit.course.goal.unwrap(), unit.course.sources[0]);
        assert!(near([end[0] - from[0], end[1] - from[1]], [2.0, 0.0]));
    }

    #[test]
    fn a_member_of_a_regiment_with_no_formation_ends_where_its_route_moved_bodily_does() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        routing(&mut w);
        // 3 right of the leader, not where it stood as the rout began.
        w.organizations[0].control_range = 10.0;
        w.units[1].position = [12.0, 10.0];
        w.take_places(0);
        assert_eq!(w.units[1].course.goal, Some([13.0, 30.0]));
    }

    /// [`world`] in a herding formation, sent 20 north.
    fn herd_set_off(herding: bool) -> World {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        let f = &mut w.organizations[0].formations[0];
        (f.organized, f.herding) = (false, herding);
        w.organizations[0].control_range = 10.0;
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        w
    }

    #[test]
    fn a_herds_member_mills_about_then_takes_up_the_route_moved_by_where_it_stood() {
        let w = herd_set_off(true);
        assert!(w.unorganized(0));
        let l = w.pacer_unit(0).unwrap();
        let m = 1 - l;
        let (lead, unit) = (&w.units[l].course, &w.units[m].course);
        // Its first point is a spot of its own near where it stands.
        let start = w.units[m].position;
        let &mill = unit.path.last().unwrap();
        assert!(
            distance(mill, start) <= super::HERD_MILLING + 1e-4,
            "{mill:?}"
        );
        assert_eq!(unit.sources.len(), unit.path.len());
        // The rest is the leader's route moved by where it stood from it.
        let [dx, dy] = crate::displacement(w.units[l].position, start);
        let moved: Vec<[f32; 2]> = (lead.path.iter()).map(|p| [p[0] + dx, p[1] + dy]).collect();
        assert_eq!(unit.path[..unit.path.len() - 1], moved[..]);
        // The leader goes straight along its route.
        assert!(w.units[l].from == w.units[l].position);
    }

    #[test]
    fn a_regiment_in_a_formation_that_isnt_organized_or_herding_doesnt_mill_about() {
        let w = herd_set_off(false);
        assert!(w.unorganized(0));
        let l = w.pacer_unit(0).unwrap();
        let (lead, unit) = (&w.units[l].course, &w.units[1 - l].course);
        assert_eq!(unit.path.len(), lead.path.len());
        let [dx, dy] = crate::displacement(w.units[l].position, w.units[1 - l].position);
        assert!(near(
            unit.path[0],
            [lead.path[0][0] + dx, lead.path[0][1] + dy]
        ));
    }

    #[test]
    fn an_organized_formation_keeps_its_places() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        assert!(!w.unorganized(0));
    }

    #[test]
    fn a_routing_regiment_has_no_formation_and_an_exhausted_one_does() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.organizations[0].broken_places = vec![[0.0, 0.0], [2.0, 0.0]];
        assert!(!w.unorganized(0));
        w.organizations[0].mind = crate::Mind::Routing {
            to: None,
            until: 1000.0,
            retry: 1000.0,
        };
        assert!(w.unorganized(0));
        w.organizations[0].mind = crate::Mind::Exhausted;
        assert!(!w.unorganized(0));
    }

    #[test]
    fn a_unit_that_turns_at_once_turns_back_in_to_its_line() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        let unit = &mut w.units[1];
        unit.take(vec![[11.0, 40.0]], false);
        // Held to the leader's heading, north, 3 off its line.
        unit.from = [11.0, 10.0];
        unit.position = [14.0, 12.0];
        unit.look = 1.0;
        for _ in 0..=crate::testing::steps_in(unit.look) {
            if w.units[1].drive((2.0, 2.0), 0.1, TICK, |_, _, _| None) == Ok(true) {
                w.think(1);
            }
        }
        // It turns in at 45 degrees, to a point on its line.
        let unit = &w.units[1];
        let f = std::f32::consts::FRAC_1_SQRT_2;
        assert!(near(unit.facing, [-f, f]), "{:?}", unit.facing);
        assert_eq!(unit.course.path.len(), 2);
        assert!((unit.course.path[1][0] - 11.0).abs() < 1e-3);
    }

    #[test]
    fn members_face_their_regiments_way_on_arriving_and_units_on_their_own_as_they_came() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.organizations[0].heading = Some([1.0, 0.0]);
        w.organizations[0].route_end = Some([10.0, 20.0]);
        w.organizations[0].position = [10.0, 20.0];
        // Its regiment doesn't look, and send its leader again, meanwhile.
        w.organizations[0].looks.next = Some(f32::INFINITY);
        w.units[1].take(vec![[11.0, 10.5]], false);
        run(&mut w, 1.0);
        assert_eq!(w.units[1].facing, [1.0, 0.0]);
        let mut w = vehicle(0.0, 0.0, None);
        w.units[0].template = "tank".into();
        move_to(&mut w, 7, 0, [20.0, 10.0]);
        w.organizations[0].facing = [0.0, -1.0];
        run(&mut w, 10.0);
        assert!(
            near(w.units[0].facing, [1.0, 0.0]),
            "{:?}",
            w.units[0].facing
        );
    }

    #[test]
    fn a_unit_that_gives_up_its_move_keeps_its_facing() {
        let mut pathing = Pathing::uniform(20, Domain::Land);
        for x in 0..20 {
            pathing.set_blocked(Tile::new(x, 8));
        }
        let mut w = world(pathing);
        w.organizations[0].facing = [1.0, 0.0];
        w.units[1].take(vec![[11.0, 10.5]], false);
        w.units[1].course.goal = Some([11.0, 30.0]);
        w.units[1].ways = super::WAYS_TRIED;
        run(&mut w, 1.0);
        let unit = &w.units[1];
        assert!(unit.course.goal.is_none());
        assert_eq!(unit.facing, [0.0, 1.0]);
    }

    #[test]
    fn a_new_order_on_the_way_takes_effect_that_step() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 60.0]);
        run(&mut w, 1.0);
        w.just_looked(0);
        move_to(&mut w, 7, 0, [60.0, 10.0]);
        let old = w.units[1].course.path.clone();
        w.tick();
        assert!(w.underway(0));
        assert_ne!(w.units[1].course.path, old);
        let place = w.destination_places(0)[0].1;
        assert_eq!(w.organizations[0].route_end, Some(place));
        assert!(distance(place, [60.0, 10.0]) < 1.1);
    }

    #[test]
    fn a_member_sets_its_pace_as_it_takes_up_a_leg() {
        let mut w = moved_with_the_right_hand_man_at([11.0, 2.0]);
        w.tick();
        // Well behind, it's going faster than the regiment from the off.
        assert!(w.units[1].course.pace > 1.0, "{}", w.units[1].course.pace);
    }

    #[test]
    fn a_member_as_far_along_its_leaders_route_as_the_leader_keeps_its_pace() {
        let leads = vec![[9.0, 40.0], [9.0, 30.0]];
        // A point behind, its own copy longer than the leader's, but as
        // far from the leader's points.
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.units[0].course.path = leads.clone();
        w.units[1].course.path = vec![[11.0, 40.0], [11.0, 30.0], [11.0, 12.0]];
        w.units[1].course.sources = vec![[9.0, 40.0], [9.0, 30.0], [9.0, 10.0]];
        w.units[1].position = [9.0, 10.0];
        let pace = w.place_pace(0, 1, 2.0, 2.0);
        assert!((pace - 1.0).abs() < 1e-4, "{pace}");
    }

    #[test]
    fn a_regiment_whose_leader_falls_is_led_by_the_first_member_still_with_it() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let third = w.units[1].clone();
        w.units.push(third);
        w.organizations[0].units.push(2);
        let offsets = &mut w.organizations[0].formations[0].offsets;
        offsets.push([3.0, 0.0]);
        w.organizations[0].leader = Some(0);
        w.keep_pacers();
        assert_eq!(w.organizations[0].pacer, Some(0));
        w.units[0].die(0.0);
        w.units[1].with = Some(false);
        w.keep_pacers();
        assert_eq!(w.organizations[0].pacer, Some(2));
        // It keeps the lead once the straggler's back.
        w.units[1].with = Some(true);
        w.keep_pacers();
        assert_eq!(w.organizations[0].pacer, Some(2));
        // Until its leader's place is filled again.
        w.units[0].died = None;
        w.units[0].health = 1.0;
        w.keep_pacers();
        assert_eq!(w.pacer(0), Some(0));
    }

    /// A unit on its own, a vehicle turning round a radius of 2.
    fn lone_vehicle() -> World {
        let mut w = vehicle(0.0, 1.0, None);
        w.units[0].template = "tank".into();
        assert!(w.lone(0));
        w
    }

    /// Water from y = 16 up.
    pub(super) fn lake(side: usize, from: i32) -> Pathing {
        let mut pathing = Pathing::uniform(side, Domain::Land);
        for x in 0..side as i32 {
            for y in from..side as i32 {
                pathing.set(Tile::new(x, y), Domain::Naval);
            }
        }
        pathing
    }

    #[test]
    fn a_unit_never_drives_into_a_thing_its_tiles_let_it_reach() {
        let mut w = lone_vehicle();
        w.units[0].shape = Some(Shape::Circle { radius: 1.0 });
        // A rock that blocks no tiles, square in its way.
        let rock = Obstacle::new([10.0, 16.0], [0.0, 1.0], Shape::Circle { radius: 1.5 });
        w.scenery.push(rock.clone());
        move_to(&mut w, 7, 0, [10.0, 22.0]);
        for _ in 0..steps_in(10.0) {
            w.tick();
            let body = Obstacle::new(
                w.units[0].position,
                w.units[0].facing,
                Shape::Circle { radius: 1.0 },
            );
            assert!(
                !rock.overlaps(&body),
                "into the rock at {:?}",
                w.units[0].position
            );
        }
        // It went round.
        assert!(
            within(w.units[0].position, [10.0, 22.0], ARRIVAL_REACH),
            "at {:?}",
            w.units[0].position
        );
    }

    #[test]
    fn the_building_a_unit_is_going_onto_still_stops_it_at_its_edge() {
        let mut w = lone_vehicle();
        w.units[0].shape = Some(Shape::Circle { radius: 1.0 });
        // Its south edge at 11.
        w.add_buildings(&[building(5, 7, [10.0, 14.0])]);
        let b = w.buildings.len() - 1;
        w.units[0].take(vec![[10.0, 14.0]], true);
        w.units[0].course.onto = Some(crate::Target::Building(b));
        run(&mut w, 5.0);
        assert!(w.stranded().is_empty(), "{:?}", w.units[0].position);
        assert!(w.units[0].position[1] > 9.5, "{:?}", w.units[0].position);
    }

    #[test]
    fn a_unit_drives_out_of_a_building_it_stands_in() {
        let mut w = lone_vehicle();
        w.units[0].shape = Some(Shape::Circle { radius: 1.0 });
        // Its footprint takes in the vehicle at 10,10.
        let house = building(5, 7, [10.0, 11.0]);
        w.pathing.block(house.obstacle.as_ref().unwrap());
        w.add_buildings(&[house]);
        move_to(&mut w, 7, 0, [10.0, 25.0]);
        run(&mut w, 15.0);
        assert!(within(w.units[0].position, [10.0, 25.0], ARRIVAL_REACH));
    }

    #[test]
    fn a_unit_keeps_its_whole_shape_off_ground_closed_to_it() {
        let mut w = lone_vehicle();
        w.pathing = lake(20, 8);
        w.units[0].shape = Some(Shape::Circle { radius: 1.0 });
        // Its centre's tile is land, but its circle would reach the water
        // at 16.
        move_to(&mut w, 7, 0, [10.0, 15.5]);
        for _ in 0..steps_in(10.0) {
            w.tick();
            assert!(
                w.units[0].position[1] + 1.0 <= 16.0,
                "at {:?}",
                w.units[0].position
            );
        }
        assert!(!w.units[0].moving(), "at {:?}", w.units[0].position);
    }

    #[test]
    fn a_lone_unit_sent_into_a_lake_stops_at_the_shore_and_gives_up_there() {
        let mut w = lone_vehicle();
        w.pathing = lake(20, 8);
        move_to(&mut w, 7, 0, [10.0, 19.0]);
        // Headed for the shore, it's still to get to where it was sent.
        assert_eq!(w.units[0].course.goal, Some([10.0, 19.0]));
        run(&mut w, 5.0);
        let u = &w.units[0];
        assert!(!u.moving() && u.course.goal.is_none());
        assert!(
            u.position[1] < 16.0 && u.position[1] > 13.0,
            "{:?}",
            u.position
        );
        assert!(!w.organizations[0].travelling);
        assert!(w.organizations[0].route_end.is_none());
    }

    #[test]
    fn a_regiment_sent_into_a_lake_gives_up_once_its_leader_is_at_the_shore() {
        let mut w = led_from_its_place(lake(20, 8));
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        run_until(&mut w, 1.0, |w| w.organizations[0].route_end.is_some());
        run_until(&mut w, 5.0, |w| w.organizations[0].route_end.is_none());
        // Planning again from the shore spot pulls back onto the leader
        // itself, so there's no route and no waiting out the tries.
        assert!(near(w.units[0].position, [10.0, 14.0]));
        let r = &w.organizations[0];
        assert!(r.route_end.is_none() && !r.travelling);
        assert!(r.tries < 3);
        // It rests where it stopped, not where it was sent.
        assert!(r.position[1] < 16.0, "{:?}", r.position);
        assert!(w.units.iter().all(|u| u.position[1] < 16.0));
    }

    #[test]
    fn a_regiment_closed_in_where_its_leader_stands_gives_up_without_moving() {
        let mut pathing = Pathing::uniform(20, Domain::Land);
        // Everything round the leader's tile, 4,5, is blocked.
        for (x, y) in [
            (3, 4),
            (4, 4),
            (5, 4),
            (3, 5),
            (5, 5),
            (3, 6),
            (4, 6),
            (5, 6),
        ] {
            pathing.set_blocked(Tile::new(x, y));
        }
        let mut w = world(pathing);
        let before: Vec<[f32; 2]> = w.units.iter().map(|u| u.position).collect();
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        // It's set off, but nobody moves.
        assert!(w.organizations[0].travelling);
        run(&mut w, 3.0);
        assert!(w.organizations[0].route_end.is_some());
        run(&mut w, 4.0);
        assert!(w.organizations[0].route_end.is_none());
        assert!(!w.organizations[0].travelling);
        let after: Vec<[f32; 2]> = w.units.iter().map(|u| u.position).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn a_route_longer_than_the_tile_limit_is_driven_a_stage_at_a_time() {
        let mut w = long_way();
        // 350 tiles: cut once, and planned again from there.
        let to = [700.0, 10.0];
        move_to(&mut w, 7, 0, to);
        assert!(w.units[0].course.stage);
        run(&mut w, 30.0);
        let at = w.units[0].position;
        assert!(within(at, to, ARRIVAL_REACH), "{at:?}");
    }

    #[test]
    fn a_route_cut_short_more_times_than_a_move_may_plan_is_given_up() {
        let mut w = long_way();
        // 770 tiles: the end of a cut route isn't the end of a stage, so a
        // fourth plan would be needed.
        let to = [1550.0, 10.0];
        move_to(&mut w, 7, 0, to);
        run(&mut w, 60.0);
        let unit = &w.units[0];
        assert!(!unit.moving());
        assert!(
            unit.position[0] > 1000.0 && unit.position[0] < 1540.0,
            "{:?}",
            unit.position
        );
    }

    /// A unit on its own on ground 800 tiles across, fast and turning at
    /// once.
    fn long_way() -> World {
        let mut w = lone_vehicle();
        w.pathing = Pathing::uniform(800, Domain::Land);
        w.units[0].speed_max = 40.0;
        w.units[0].turn_radius = 0.0;
        w
    }

    #[test]
    fn a_move_whose_tile_route_is_cut_short_where_it_stands_fails_at_once() {
        let mut pathing = Pathing::uniform(300, Domain::Land);
        // A corridor east along row 0 and back along row 2: 254 steps out
        // it's no nearer row 2's start than where it began.
        for x in 0..299 {
            pathing.set_blocked(Tile::new(x, 1));
        }
        for x in 0..300 {
            pathing.set_blocked(Tile::new(x, 3));
        }
        let mut w = lone_vehicle();
        w.pathing = pathing;
        w.units[0].stand_at([1.0, 1.0], [1.0, 0.0]);
        put_organization(&mut w, 0, [1.0, 1.0]);
        assert!(w.no_route(0, [1.0, 5.0]));
        move_to(&mut w, 7, 0, [1.0, 5.0]);
        assert!(!w.organizations[0].travelling && !w.units[0].moving());
    }

    #[test]
    fn ethereal_things_are_not_kept_to_their_area() {
        let mut pathing = Pathing::uniform(20, Domain::Land);
        // A channel all the way across.
        for y in 0..20 {
            pathing.set(Tile::new(8, y), Domain::Naval);
        }
        let mut w = lone_vehicle();
        w.pathing = pathing;
        w.rules.terrain_rules.areas = true;
        assert!(w.no_route(0, [30.0, 10.0]));
        w.units[0].ethereal = true;
        assert!(!w.no_route(0, [30.0, 10.0]));
    }

    /// Water across rows 8 to 11, with an island beyond, on a map divided
    /// into areas.
    fn island_beyond_water() -> World {
        let mut pathing = lake(20, 8);
        for x in 0..20 {
            for y in 12..20 {
                pathing.set(Tile::new(x, y), Domain::Land);
            }
        }
        let mut w = led_from_its_place(pathing);
        w.rules.terrain_rules.areas = true;
        w
    }

    #[test]
    fn a_regiment_moved_onto_a_building_plans_with_it_left_out() {
        // A hall too big to come within reach of its middle: where the
        // regiment makes for is on the tiles it blocks.
        let mut hall = building(5, 7, [40.0, 50.0]);
        let big = Shape::Rect {
            width: 36.0,
            height: 36.0,
        };
        let o = hall.obstacle.as_mut().unwrap();
        (o.shape, o.soft) = (big, big);
        let w = world(Pathing::uniform(40, Domain::Land));
        let mut w = with_buildings(w, &[hall]);
        for unit in &mut w.units {
            unit.shape = Some(Shape::Circle { radius: 0.5 });
        }
        let onto = crate::Command::MoveOnto {
            organization: 0,
            piece: crate::Piece::Building(0),
        };
        w.apply(7, onto).unwrap();
        w.plan_pending();
        let end = w.organizations[0].route_end.unwrap();
        assert!(!w.pathing.passable(Tile::at(end), Domain::Land), "{end:?}");
        // It ends up against the side it came from, in none of it, and
        // gives the move up.
        run(&mut w, 60.0);
        assert!(!w.underway(0), "{:?}", w.units[0].position);
        assert!(w.stranded().is_empty(), "{:?}", w.stranded());
        let hall = w.buildings[0].obstacle.as_ref().unwrap();
        let off = hall.distance(w.units[0].position);
        assert!(off > 0.0 && off <= 2.0, "{off}");
        assert_eq!(w.organizations[0].task.follow, None);
        assert!(w.resting(0));
    }

    #[test]
    fn a_regiment_sent_onto_another_island_fails_at_once() {
        let mut w = island_beyond_water();
        let before: Vec<[f32; 2]> = w.units.iter().map(|u| u.position).collect();
        assert!(w.no_route(0, [10.0, 30.0]));
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.plan_pending();
        let r = &w.organizations[0];
        assert!(!r.travelling && r.route_end.is_none());
        run(&mut w, 1.0);
        let after: Vec<[f32; 2]> = w.units.iter().map(|u| u.position).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn a_new_order_on_the_way_that_cant_be_made_is_given_up_that_step_where_it_is() {
        let mut w = island_beyond_water();
        move_to(&mut w, 7, 0, [10.0, 0.5]);
        w.plan_pending();
        run(&mut w, 2.0);
        w.just_looked(0);
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        w.tick();
        let r = &w.organizations[0];
        assert!(!r.travelling && r.route_end.is_none());
        // It rests where its own position had trailed to, not where it
        // was going.
        let leader = w.units[0].position;
        assert!(
            distance(r.position, leader) < 2.0,
            "{:?} {leader:?}",
            r.position
        );
    }

    #[test]
    fn a_regiment_sent_into_the_water_between_heads_for_the_near_shore() {
        let mut w = island_beyond_water();
        assert!(!w.no_route(0, [10.0, 20.0]));
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        w.plan_pending();
        assert!(w.organizations[0].travelling);
        run(&mut w, 2.0);
        let leader = &w.units[0];
        assert!(leader.position[1] > 10.0 && leader.position[1] < 16.0);
    }

    #[test]
    fn a_move_with_no_chain_but_an_open_line_still_sets_off() {
        // Shallows all the way across, open to land units and ships: its
        // terrain makes it water, so no chain of land areas leads over it.
        let mut pathing = Pathing::uniform(20, Domain::Land);
        let mut terrains = tgmap::TileTerrains::uniform(20, Default::default());
        let shallows = tgmap::TileTerrain {
            water: true,
            ..Default::default()
        };
        for y in 0..20 {
            pathing.open_to_both(Tile::new(8, y));
            terrains.set(Tile::new(8, y), shallows.clone());
        }
        pathing.set_regions(&tgmap::Regions::cut(&pathing, &terrains));
        let mut w = world(pathing);
        w.rules.terrain_rules.areas = true;
        let (from, to) = (w.units[0].position, [30.0, 10.0]);
        assert!(w.pathing.chain(from, to).is_none());
        assert!(!w.no_route(0, to));
    }

    #[test]
    fn looks_come_every_one_to_one_point_three_seconds_and_sooner_dashing() {
        let mut w = lone_vehicle();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..40 {
            w.tick();
            let n = w.look_seconds(0, false);
            assert!((1.0..=1.3).contains(&n));
            seen.insert(n.to_bits());
            let dashing = w.look_seconds(0, true);
            assert!((0.3..=0.6).contains(&dashing));
        }
        assert!(seen.len() > 1, "{seen:?}");
    }

    #[test]
    fn a_unit_looks_sooner_on_its_way_round_something() {
        let mut w = lone_vehicle();
        let at = w.units[0].position;
        w.units[0].take(vec![[at[0], at[1] + 20.0]], true);
        w.tick();
        assert!(w.units[0].look > 0.6, "{}", w.units[0].look);
        // A point to go round by, and it looks as on a dash.
        w.detour_by(0, &[[at[0] + 1.0, at[1] + 4.0]]);
        w.units[0].look = 0.0;
        w.tick();
        assert!(w.units[0].course.detours > 0);
        assert!(w.units[0].look <= 0.6, "{}", w.units[0].look);
    }

    /// The lone vehicle at 10,10 facing north on a leg north along x = 12,
    /// 2 to its right, with `blocked` tiles.
    fn off_its_line(blocked: &[(i32, i32)]) -> World {
        let mut w = lone_vehicle();
        for &(x, y) in blocked {
            w.pathing.set_blocked(Tile::new(x, y));
        }
        let u = &mut w.units[0];
        u.course.path = vec![[12.0, 36.0]];
        u.from = [12.0, 0.0];
        u.course.goal = Some([12.0, 36.0]);
        u.take_leg(0.1);
        w
    }

    #[test]
    fn units_off_their_line_make_no_detour_through_what_is_in_the_way() {
        let mut w = off_its_line(&[]);
        w.think(0);
        assert_eq!(
            w.units[0].course.path.len(),
            2,
            "{:?}",
            w.units[0].course.path
        );
        // The turn-in point, 2 ahead at 45°, is on a blocked tile.
        let mut w = off_its_line(&[(6, 6)]);
        w.think(0);
        assert_eq!(w.units[0].course.path, [[12.0, 36.0]]);
        assert!(w.units[0].course.leg.is_some());
    }

    #[test]
    fn corners_are_led_into_past_a_point_lying_on_the_next() {
        let mut w = lone_vehicle();
        let u = &mut w.units[0];
        // North to 10,20, then a point all but on it, then east.
        u.course.path = vec![[30.0, 20.0], [10.0, 20.0001], [10.0, 20.0]];
        let [x, y] = u.onward().unwrap();
        assert!((x - 1.0).abs() < 1e-3 && y.abs() < 1e-3, "{x} {y}");
        u.take_leg(0.1);
        // A right angle round a radius of 2 is led into 2 early.
        let aim = u.course.leg.unwrap().aim;
        assert!(distance(aim, [10.0, 18.0]) < 1e-3, "{aim:?}");
        // With nothing after those two, there's no corner to lead into.
        u.course.path = vec![[10.0, 20.0001], [10.0, 20.0]];
        assert_eq!(u.onward(), None);
        // Nor on a leg straight for a spot of its own.
        u.course.path = vec![[30.0, 20.0], [10.0, 20.0]];
        (u.course.leg, u.course.straight) = (None, true);
        u.take_leg(0.1);
        assert_eq!(u.course.leg.unwrap().aim, [10.0, 20.0]);
    }

    #[test]
    fn a_way_straight_back_leads_into_its_turn_as_one_nearly_so() {
        let mut w = lone_vehicle();
        let u = &mut w.units[0];
        // North to 10,20, then straight back south.
        u.course.path = vec![[10.0, 12.0], [10.0, 20.0]];
        u.take_leg(0.1);
        // Each passed, as it's already beyond where the way back ends.
        assert!(
            u.course.path.is_empty() && u.course.leg.is_none(),
            "{:?}",
            u.course.leg
        );
    }

    #[test]
    fn a_point_is_skipped_only_once_the_unit_is_level_with_it() {
        let mut w = lone_vehicle();
        let u = &mut w.units[0];
        // North to 10,15 then east, round a radius of 8: the corner's lead
        // puts its aim behind the unit, but the point is still ahead.
        u.turn_radius = 8.0;
        u.course.path = vec![[20.0, 15.0], [10.0, 15.0]];
        u.take_leg(0.1);
        assert_eq!(u.course.path.len(), 2);
        assert!(u.course.leg.is_some_and(|l| l.aim[1] < 10.0));
        // Level with it, it's skipped.
        u.course.leg = None;
        u.position = [10.0, 15.0];
        u.take_leg(0.1);
        assert_eq!(u.course.path.len(), 1);
    }

    #[test]
    fn legs_are_passed_within_the_datas_reach_of_their_end() {
        let mut w = lone_vehicle();
        let u = &mut w.units[0];
        u.course.path = vec![[10.0, 30.0], [10.0, 10.4]];
        u.take_leg(0.1);
        assert_eq!(u.course.path.len(), 2);
        u.course.leg = None;
        u.take_leg(0.5);
        assert_eq!(u.course.path, [[10.0, 30.0]]);
    }

    #[test]
    fn close_destinations_go_straight_only_before_the_move_has_planned() {
        let mut w = lone_vehicle();
        // An exact move 1.5 ahead, and one 1.5 behind.
        for to in [[10.0, 11.5], [10.0, 8.5]] {
            let first = w.plan(0, to, true, true).unwrap();
            assert!(first.straight && first.points == [to]);
            let again = w.plan(0, to, true, false).unwrap();
            assert!(!again.straight);
        }
        // Inside its turning circle, it turns to face it at once, but only
        // on a first plan.
        let beside = [11.0, 10.5];
        assert!(!w.plan(0, beside, false, false).unwrap().straight);
        assert_eq!(w.units[0].facing, [0.0, 1.0]);
        assert!(w.plan(0, beside, false, true).unwrap().straight);
        assert_ne!(w.units[0].facing, [0.0, 1.0]);
    }

    #[test]
    fn a_move_to_somewhere_already_near_has_to_end_right_there() {
        let mut w = lone_vehicle();
        w.take_place(0, [10.0, 10.05], [0.0, 1.0], false);
        assert!(!w.units[0].moving() && w.units[0].course.goal.is_none());
        // Nearer than a move's end counts as there, it goes the last bit
        // and has to get right there.
        w.take_place(0, [10.0, 10.4], [0.0, 1.0], false);
        assert!(w.units[0].moving() && w.units[0].exact);
        run(&mut w, 2.0);
        assert!(distance(w.units[0].position, [10.0, 10.4]) <= EXACT_REACH);
        // Further off, anywhere near will do.
        w.take_place(0, [10.0, 11.0], [0.0, 1.0], false);
        assert!(w.units[0].moving() && !w.units[0].exact);
    }

    #[test]
    fn units_sent_on_their_own_to_somewhere_already_near_have_to_end_right_there() {
        // A unit on its own whose organization was headed elsewhere.
        let mut w = lone_vehicle();
        let r = &mut w.organizations[0];
        (r.travelling, r.position) = (true, [10.0, 10.35]);
        w.take_places(0);
        assert!(w.units[0].moving() && w.units[0].exact);
        // A regiment's member sent off alone.
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let to = [11.3, 10.0];
        assert!(w.send_astray(1, to, 0.0));
        assert!(w.units[1].moving() && w.units[1].exact);
        run(&mut w, 2.0);
        assert!(within(w.units[1].position, to, EXACT_REACH));
    }

    #[test]
    fn a_regiments_leader_handed_a_spot_inside_its_turning_circle_drives_round_to_it() {
        // A regiment of one, turning round a radius of 2.
        let mut w = vehicle(0.0, 1.0, None);
        assert!(!w.lone(0));
        let facing = w.units[0].facing;
        move_to(&mut w, 7, 0, [11.0, 10.5]);
        w.plan_pending();
        // No turning on the spot or straight leg, as one on its own gets.
        assert_eq!(w.units[0].facing, facing);
        assert!(!w.units[0].course.straight);
    }

    #[test]
    fn a_unit_sent_to_a_place_it_is_already_at_stops_closing_in() {
        let mut w = lone_vehicle();
        w.units[0].closing = Some(1.0);
        w.take_place(0, [10.0, 10.05], [0.0, 1.0], false);
        assert!(w.units[0].closing.is_none() && !w.units[0].moving());
    }

    #[test]
    fn a_regiment_once_there_sends_every_member_right_into_its_place() {
        let nudged = || {
            let mut w = led_from_its_place(Pathing::uniform(20, Domain::Land));
            let (u, place) = w.formation_places(0)[0];
            w.units[u].position = [place[0] + 0.3, place[1]];
            (w, u, place)
        };
        // Arriving, even one nearly there goes right into it.
        let (mut w, u, place) = nudged();
        w.end_route(0);
        assert!(w.units[u].moving() && w.units[u].exact);
        run(&mut w, 2.0);
        assert!(distance(w.units[u].position, place) <= EXACT_REACH);
        // Giving up, one nearly there stays put.
        let (mut w, u, _) = nudged();
        w.stay(0, None);
        assert!(!w.units[u].moving());
    }

    #[test]
    fn only_units_on_their_own_sent_to_unpack_or_onto_a_thing_arrive_exactly() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.organizations[0].task.unpack_at = Some(([10.0, 30.0], [0.0, 1.0]));
        assert!(!w.exact_move(0));
        let mut w = lone_vehicle();
        assert!(!w.exact_move(0));
        w.organizations[0].task.unpack_at = Some(([10.0, 30.0], [0.0, 1.0]));
        assert!(w.exact_move(0));
        w.organizations[0].task.unpack_at = None;
        w.organizations[0].task.follow = Some(crate::Piece::Organization(0));
        assert!(w.exact_move(0));
    }

    #[test]
    fn units_going_to_a_building_arrive_once_their_outline_is_at_its() {
        let mut w = lone_vehicle();
        let mut house = building(5, 7, [10.0, 16.0]);
        house.obstacle.as_mut().unwrap().shape = Shape::Rect {
            width: 4.0,
            height: 4.0,
        };
        w.add_buildings(&[house]);
        let b = w.buildings.len() - 1;
        w.units[0].shape = Some(Shape::Circle { radius: 1.0 });
        // Its outline 0.05 short of the building's south edge at 14.
        w.units[0].position = [10.0, 12.95];
        w.units[0].course.onto = Some(crate::Target::Building(b));
        assert!(w.got_to(0, [10.0, 16.0], EXACT_REACH));
        w.units[0].position = [10.0, 12.5];
        assert!(!w.got_to(0, [10.0, 16.0], EXACT_REACH));
        // Going nowhere in particular, only its position counts.
        w.units[0].position = [10.0, 12.95];
        w.units[0].course.onto = None;
        assert!(!w.got_to(0, [10.0, 16.0], EXACT_REACH));
        // Moved onto the building, it goes by its outline too.
        w.organizations[0].task.follow = Some(crate::Piece::Building(b));
        assert!(w.got_to(0, [10.0, 16.0], EXACT_REACH));
        // Going to a unit, however much ground that covers, only its
        // position counts.
        w.organizations[0].task.follow = None;
        let mut other = w.units[0].clone();
        other.id = 99;
        w.units.push(other);
        let v = w.units.len() - 1;
        w.units[v].position = [10.0, 16.0];
        w.units[v].shape = Some(Shape::Rect {
            width: 4.0,
            height: 4.0,
        });
        w.units[0].course.onto = Some(crate::Target::Unit(v));
        assert!(!w.got_to(0, [10.0, 16.0], EXACT_REACH));
    }

    #[test]
    fn a_regiment_whose_move_fails_keeps_where_it_stands_and_drops_an_attack() {
        let mut pathing = Pathing::uniform(20, Domain::Land);
        // An island to the north, cut off by water.
        for x in 0..20 {
            pathing.set(Tile::new(x, 10), Domain::Naval);
        }
        let mut w = world(pathing);
        w.rules.terrain_rules.areas = true;
        // The right-hand man stands a little off his place.
        w.units[1].position = [11.3, 10.0];
        let position = w.organizations[0].position;
        w.advance(0, [10.0, 30.0], crate::Order::Attack, None, None);
        // Planned at its look, the move fails.
        assert_eq!(w.organizations[0].order, crate::Order::Attack);
        w.plan_pending();
        let r = &w.organizations[0];
        assert_eq!(r.order, crate::Order::Move);
        assert!(!r.travelling && r.position == position);
        // Already in his place, near enough, he stays put.
        assert!(!w.units[1].moving());
        run(&mut w, 2.0);
        assert_eq!(w.units[1].position, [11.3, 10.0]);
    }

    #[test]
    fn a_member_that_gives_up_on_its_place_is_sent_once_more_and_then_left() {
        let mut pathing = Pathing::uniform(20, Domain::Land);
        // The right-hand man's place at 11,20 is blocked.
        pathing.set_blocked(Tile::new(5, 10));
        let mut w = world(pathing);
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        w.plan_pending();
        while w.organizations[0].route_end.is_some() {
            w.tick();
        }
        // Once everyone's stopped, it's sent again, then left be.
        assert!(w.organizations[0].resend_places);
        run(&mut w, 5.0);
        assert!(!w.organizations[0].resend_places);
        let at = w.units[1].position;
        assert!(!within(at, [11.0, 20.0], ARRIVAL_REACH));
        for _ in 0..(10.0 / crate::TICK) as usize {
            w.tick();
            assert!(w.units[1].course.goal.is_none() && w.units[1].position == at);
        }
    }

    #[test]
    fn trailers_tow_trailers_of_their_own() {
        let second = tgmap::Trailer {
            template: "limber".into(),
            hitch: [0.0, -1.0],
            coupling: [0.0, 1.0],
            placed: None,
            trailer: None,
        };
        let first = tgmap::Trailer {
            template: "gun".into(),
            hitch: [0.0, -2.0],
            coupling: [0.0, 1.0],
            placed: None,
            trailer: Some(Box::new(second)),
        };
        let mut w = vehicle(0.0, 0.0, Some(first));
        // Straight behind: the first at 10,7, its own at 10,5.
        let t = w.units[0].trailer.as_ref().unwrap();
        assert!(near(t.trailer.as_ref().unwrap().position, [10.0, 5.0]));
        move_to(&mut w, 7, 0, [30.0, 10.0]);
        run(&mut w, 15.0);
        let t = w.units[0].trailer.as_ref().unwrap();
        let towed = t.trailer.as_ref().unwrap();
        let hitch = tgmap::from_local(t.position, t.facing, [0.0, -1.0]);
        let coupled = tgmap::from_local(towed.position, towed.facing, [0.0, 1.0]);
        assert!(near(coupled, hitch), "{coupled:?} {hitch:?}");
        assert!(near(towed.facing, [1.0, 0.0]), "{:?}", towed.facing);
    }

    /// 40 tiles of land with water across the middle, but for a gap at the
    /// right.
    fn round_a_lake() -> Pathing {
        let mut pathing = Pathing::uniform(40, Domain::Land);
        for x in 0..35 {
            for y in 18..22 {
                pathing.set(Tile::new(x, y), Domain::Naval);
            }
        }
        pathing
    }

    #[test]
    fn a_unit_on_its_own_goes_round_a_lake_an_area_at_a_time() {
        let mut w = lone_vehicle();
        w.pathing = round_a_lake();
        w.units[0].turn_radius = 0.0;
        let to = [10.0, 70.0];
        move_to(&mut w, 7, 0, to);
        let first = w.units[0].course.stage_area;
        assert!(first.is_some());
        let mut areas = vec![first];
        for _ in 0..(90.0 / crate::TICK) as usize {
            w.tick();
            let a = w.units[0].course.stage_area;
            if a.is_some() && areas.last() != Some(&a) {
                areas.push(a);
            }
        }
        // A stage at a time, each planned from where the last ended.
        assert!(areas.len() > 1, "{areas:?}");
        assert!(
            within(w.units[0].position, to, ARRIVAL_REACH),
            "{:?}",
            w.units[0].position
        );
        let lake = |u: &Unit| !w.pathing.passable(Tile::at(u.position), Domain::Land);
        assert!(!lake(&w.units[0]));
    }

    #[test]
    fn a_regiment_goes_round_a_lake_handing_out_each_stage() {
        let mut w = world(round_a_lake());
        let to = [10.0, 70.0];
        move_to(&mut w, 7, 0, to);
        w.plan_pending();
        assert!(w.organizations[0].stage);
        let mut stages = 0;
        let mut was = w.units[0].course.stage_area;
        for _ in 0..(120.0 / crate::TICK) as usize {
            w.tick();
            let now = w.units[0].course.stage_area;
            stages += usize::from(now.is_some() && now != was);
            was = now;
        }
        assert!(stages >= 1, "{stages}");
        let r = &w.organizations[0];
        assert!(r.route_end.is_none() && within(r.position, to, ARRIVAL_REACH));
        for (u, place) in w.formation_places(0) {
            let at = w.units[u].position;
            assert!(within(at, place, ARRIVAL_REACH), "{at:?} {place:?}");
        }
    }

    /// A member sized like a truck: its soft shape reaches well past its
    /// blocking one.
    fn truck_at(id: u32, at: [f32; 2]) -> tgmap::Member {
        let mut m = member(id, at, 2.0);
        (m.template, m.shape) = ("truck".into(), Some(Shape::Circle { radius: 0.65 }));
        let mut fighter = soldier(Vec::new());
        fighter.soft = Shape::Rect {
            width: 1.5,
            height: 3.0,
        };
        m.fighter = Some(fighter);
        m
    }

    /// 40 tiles of land with `lakes`, each from its first tile over so many
    /// tiles each way.
    fn with_lakes(lakes: &[(i32, i32, i32, i32)]) -> Pathing {
        let mut pathing = Pathing::uniform(40, Domain::Land);
        for &(x, y, width, height) in lakes {
            for x in x..x + width {
                for y in y..y + height {
                    pathing.set(Tile::new(x, y), Domain::Naval);
                }
            }
        }
        pathing
    }

    /// Whether the unit at `u` is ever blocked by the ground on a stage of
    /// the way, as `w` plays on for a minute.
    fn clips(w: &mut World, u: usize) -> bool {
        let mut clipped = false;
        for _ in 0..crate::testing::steps_in(60.0) {
            w.tick();
            let ground = matches!(w.units[u].blocked, Some(crate::Blocker::Ground(_)));
            clipped |= ground && w.organizations[w.units[u].organization].stage;
        }
        clipped
    }

    /// Unlike in the original ([movement#lone-unit-held-at-corner]), a
    /// truck that clips a lake's corner beside the area its stage heads
    /// for, where each look plans the same stage again, isn't held there.
    ///
    /// [movement#lone-unit-held-at-corner]: ../../../docs/spec/movement.toml
    #[test]
    fn a_truck_clipping_a_corner_beside_its_stages_area_goes_round_it() {
        let truck = organization(1, "truck", 7, truck_at(10, [71.0, 26.0]));
        let lake = with_lakes(&[(17, 17, 11, 14)]);
        let mut w = World::from_organizations(Sides::default(), lake, &[truck]);
        w.units[0].turn_radius = 1.0;
        let to = [12.0, 56.0];
        move_to(&mut w, 7, 0, to);
        assert!(clips(&mut w, 0));
        let at = w.units[0].position;
        assert!(within(at, to, ARRIVAL_REACH), "{at:?}");
    }

    /// [movement#replanning-leader-at-corner]: planning again every step
    /// doesn't hold a regiment's leader at a corner.
    ///
    /// [movement#replanning-leader-at-corner]: ../../../docs/spec/movement.toml
    #[test]
    fn a_regiment_whose_leader_clips_a_corner_gets_past_it() {
        let mut o = organization(1, "squad", 7, truck_at(2, [71.0, 26.0]));
        o.members.push(truck_at(3, [73.0, 26.0]));
        o.formations = vec![tgmap::Formation {
            id: "line".into(),
            offsets: vec![[-1.0, 0.0], [1.0, 0.0]],
            aggressive: false,
            organized: true,
            herding: false,
        }];
        let lake = with_lakes(&[(17, 17, 11, 14)]);
        let mut w = World::from_organizations(Sides::default(), lake, &[o]);
        for unit in &mut w.units {
            unit.turn_radius = 1.0;
        }
        let to = [12.0, 56.0];
        move_to(&mut w, 7, 0, to);
        assert!(clips(&mut w, 0));
        for (u, place) in w.formation_places(0) {
            let at = w.units[u].position;
            assert!(within(at, place, 2.0 * ARRIVAL_REACH), "{at:?} {place:?}");
        }
        assert!(within(w.organizations[0].banner.at, to, ARRIVAL_REACH));
    }

    /// Unlike in the original ([movement#replanning-member-at-corner]), a
    /// member that clips a corner while its regiment plans again every step
    /// isn't held there and left behind.
    ///
    /// [movement#replanning-member-at-corner]: ../../../docs/spec/movement.toml
    #[test]
    fn a_member_clipping_a_corner_as_its_regiment_replans_keeps_up() {
        let mut o = organization(1, "squad", 7, truck_at(2, [45.0, 13.0]));
        o.members.push(truck_at(3, [47.0, 13.0]));
        o.formations = vec![tgmap::Formation {
            id: "line".into(),
            offsets: vec![[-1.0, 0.0], [1.0, 0.0]],
            aggressive: false,
            organized: true,
            herding: false,
        }];
        let lakes = with_lakes(&[(18, 20, 22, 8), (1, 11, 21, 21)]);
        let mut w = World::from_organizations(Sides::default(), lakes, &[o]);
        for unit in &mut w.units {
            unit.turn_radius = 1.0;
        }
        move_to(&mut w, 7, 0, [10.0, 64.0]);
        assert!(clips(&mut w, 1));
        let [leader, member] = [0, 1].map(|u| w.units[u].position);
        assert!(within(member, leader, 4.0), "{member:?} {leader:?}");
    }

    /// Unlike in the original ([movement#destination-made-standable]), a
    /// member whose place is in a lake comes to rest by its leader, not on
    /// its own side of the lake.
    ///
    /// [movement#destination-made-standable]: ../../../docs/spec/movement.toml
    #[test]
    fn a_member_whose_place_is_in_a_lake_rests_by_its_leader() {
        let mut o = organization(1, "squad", 7, truck_at(2, [31.0, 40.0]));
        o.members.push(truck_at(3, [33.0, 40.0]));
        o.formations = vec![tgmap::Formation {
            id: "line".into(),
            offsets: vec![[-3.0, 0.0], [3.0, 0.0]],
            aggressive: false,
            organized: true,
            herding: false,
        }];
        let lake = with_lakes(&[(28, 12, 9, 8)]);
        let mut w = World::from_organizations(Sides::default(), lake, &[o]);
        for unit in &mut w.units {
            unit.turn_radius = 1.0;
        }
        move_to(&mut w, 7, 0, [62.0, 40.0]);
        for _ in 0..crate::testing::steps_in(60.0) {
            w.tick();
        }
        let (_, place) = w.formation_places(0)[1];
        assert!(!w.pathing.passable(Tile::at(place), Domain::Land));
        let [leader, member] = [0, 1].map(|u| w.units[u].position);
        assert!(!w.units[1].moving());
        assert!(within(member, leader, 3.0), "{member:?} {leader:?}");
    }

    /// [movement#short-range-route]: its first steps are swept, so a way
    /// that only grazes a corner between two cells isn't taken, over and
    /// over.
    ///
    /// [movement#short-range-route]: ../../../docs/spec/movement.toml
    #[test]
    fn a_short_range_route_doesnt_graze_a_corner_between_cells() {
        let truck = organization(1, "truck", 7, truck_at(10, [42.549835, 78.355354]));
        let lakes = with_lakes(&[(15, 24, 6, 15)]);
        let mut w = World::from_organizations(Sides::default(), lakes, &[truck]);
        let from = w.units[0].position;
        w.units[0].course.path = vec![[29.0, 79.0]];
        w.short_route(&crate::bumping::Surroundings::new(&w), 0);
        let &first = w.units[0].course.path.last().expect("a way round");
        assert!(w.units[0].course.detours > 0);
        for step in 0..=100 {
            let at = crate::lerp(from, first, step as f32 / 100.0);
            let there = Obstacle::new(at, [0.0, 1.0], Shape::Circle { radius: 0.65 });
            let closed = w.pathing.closed_under(&there, Domain::Land);
            assert!(closed.is_none(), "{at:?} on the way to {first:?}");
        }
    }

    /// [movement#short-range-route]: the way found starts from where the
    /// truck stands, not from the middle of its cell, so its first step
    /// along it is clear.
    ///
    /// [movement#short-range-route]: ../../../docs/spec/movement.toml
    #[test]
    fn a_short_range_route_starts_clear_of_the_corner_it_is_for() {
        let truck = organization(1, "truck", 7, truck_at(10, [35.0, 72.0]));
        let lakes = with_lakes(&[(7, 2, 12, 13), (20, 13, 11, 6)]);
        let mut w = World::from_organizations(Sides::default(), lakes, &[truck]);
        w.units[0].turn_radius = 1.0;
        let to = [55.0, 15.0];
        move_to(&mut w, 7, 0, to);
        let mut found = false;
        for _ in 0..crate::testing::steps_in(60.0) {
            w.tick();
            found |= w.units[0].short_route_at.is_some();
        }
        assert!(found);
        let at = w.units[0].position;
        assert!(within(at, to, ARRIVAL_REACH), "{at:?}");
    }

    #[test]
    fn a_regiments_stage_is_done_once_its_own_position_reaches_the_area() {
        let mut w = world(round_a_lake());
        move_to(&mut w, 7, 0, [10.0, 70.0]);
        w.plan_pending();
        let start = w.organizations[0].banner.at;
        assert!((0..(60.0 / crate::TICK) as usize).any(|_| {
            w.tick();
            w.units[0].stage_done
        }));
        let area = w.units[0].course.stage_area.expect("kept");
        // Held back out of the area, the regiment waits for its position.
        assert!(!w.pathing.path_areas().in_or_beside(area, start));
        // Its leader drives on to the stage's end and stops there.
        let tries = w.organizations[0].tries;
        for _ in 0..crate::testing::steps_in(10.0) {
            (w.organizations[0].banner.at, w.organizations[0].banner.aim) = (start, start);
            w.tick();
        }
        assert!(w.units[0].stage_done && !w.units[0].moving());
        assert_eq!(w.organizations[0].tries, tries);
        // Let go, it catches its leader up and hands out the next stage.
        run(&mut w, 20.0);
        assert!(w.units[0].moving() || w.units[0].course.stage_area != Some(area));
        assert_eq!(w.organizations[0].tries, 1);
    }

    #[test]
    fn a_unit_going_to_a_thing_keeps_going_to_it_on_another_way_there() {
        let mut w = lone_vehicle();
        let house = building(5, 7, [10.0, 30.0]);
        w.add_buildings(&[house]);
        let b = w.buildings.len() - 1;
        let t = crate::Target::Building(b);
        w.units[0].course.goal = Some([10.0, 30.0]);
        (w.units[0].course.onto, w.units[0].approaching) = (Some(t), Some(t));
        w.arrive_or_try_again(0, None);
        let unit = &w.units[0];
        assert!(!unit.course.path.is_empty());
        assert_eq!((unit.course.onto, unit.approaching), (Some(t), Some(t)));
        // Onto the house itself, it being no obstacle to it.
        assert_eq!(unit.course.path[0], [10.0, 30.0]);
    }

    #[test]
    fn a_unit_that_can_see_its_way_across_heads_straight_there() {
        let mut w = lone_vehicle();
        w.pathing = round_a_lake();
        // Beside the gap, nothing closed lies on the line.
        w.units[0].stand_at([75.0, 20.0], [0.0, 1.0]);
        move_to(&mut w, 7, 0, [75.0, 60.0]);
        assert_eq!(w.units[0].course.stage_area, None);
    }

    #[test]
    fn a_standing_regiment_plans_its_move_that_step_and_drives_the_next() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let positions = |w: &World| w.units.iter().map(|u| u.position).collect::<Vec<_>>();
        // Wherever in its second between looks the order comes.
        for _ in 0..crate::testing::steps_in(2.0) {
            w.tick();
            let mut w = w.clone();
            let before = positions(&w);
            move_to(&mut w, 7, 0, [10.0, 30.0]);
            assert!(w.underway(0) && w.destination(0) == [10.0, 30.0]);
            w.tick();
            assert!(w.organizations[0].task.pending.is_none());
            assert_eq!(positions(&w), before);
            w.tick();
            let now = positions(&w);
            assert!(now.iter().zip(&before).all(|(n, b)| n != b));
        }
    }

    #[test]
    fn an_order_brings_on_a_look_but_a_formation_does_not() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.just_looked(0);
        w.set_formation(7, 0, 1).unwrap();
        w.tick();
        assert_ne!(w.organizations[0].looks.last, Some(w.time - TICK));
        w.apply(7, Command::Stop { organization: 0 }).unwrap();
        w.tick();
        assert_eq!(w.organizations[0].looks.last, Some(w.time - TICK));
    }

    #[test]
    fn a_unit_on_its_own_plans_its_move_at_once() {
        let mut w = lone_vehicle();
        move_to(&mut w, 7, 0, [10.0, 30.0]);
        assert!(w.organizations[0].task.pending.is_none() && w.units[0].moving());
    }
}
