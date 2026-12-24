//! The geometry of flight: the path a plane flies a leg by, laid as
//! smooth curves through the air, and where it is and points along it.

use std::f32::consts::FRAC_PI_2;

use super::RUNNING;
use crate::{ahead, cross, displacement, distance, dot, rotated};

/// What a leg of a flight asks: where it ends, the way the plane points
/// there if it asks one and how steeply that way runs down, and its
/// height and speed by then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Plan {
    pub(super) to: [f32; 2],
    pub(super) heading: Option<[f32; 2]>,
    /// How far the way it asks sinks for each unit it goes across.
    pub(super) dive: f32,
    pub(super) height: f32,
    pub(super) speed: f32,
}

impl Plan {
    /// A leg arriving level, if it asks a way at all.
    pub(super) fn level(to: [f32; 2], heading: Option<[f32; 2]>, height: f32, speed: f32) -> Plan {
        Plan {
            to,
            heading,
            dive: 0.0,
            height,
            speed,
        }
    }

    /// A leg along a runway: at a point of it, raised by `raised`.
    pub(super) fn taxiing(
        taxi_height: f32,
        to: [f32; 2],
        way: [f32; 2],
        raised: f32,
        speed: f32,
    ) -> Plan {
        Plan::level(to, Some(way), taxi_height + raised, speed)
    }

    /// The way it asks the plane to arrive, in three dimensions.
    fn way(&self) -> Option<[f32; 3]> {
        let [x, y] = self.heading?;
        unit3([x, y, -self.dive])
    }
}

/// One piece of a plane's path: a smooth curve through the air, the way
/// it points at its end, its length, and the plane's speed at its start
/// and its end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Bend {
    pub(super) curve: [[f32; 3]; 4],
    pub(super) way: [f32; 3],
    pub(super) length: f32,
    pub(super) speed: [f32; 2],
}

impl Bend {
    pub(super) fn new(curve: [[f32; 3]; 4], way: [f32; 3], speed: [f32; 2]) -> Bend {
        Bend {
            curve,
            way,
            length: span_length(&curve, 0.0, 1.0, 0),
            speed,
        }
    }

    /// The plane's speed `t` of the way along.
    fn speed_at(&self, t: f32) -> f32 {
        self.speed[0] + (self.speed[1] - self.speed[0]) * t
    }

    /// The `t` that `d` further along from `from` comes to, by the
    /// curve's parameter, which may be 1 or beyond
    /// ([airfields#piece-progress]).
    ///
    /// [airfields#piece-progress]: ../../../../docs/spec/airfields.toml
    fn advance(&self, from: f32, d: f32) -> f32 {
        let mut change = d / self.length;
        let mut to = from + change;
        for _ in 0..CORRECTIONS {
            change /= 2.0;
            let got = span_length(&self.curve, from, to, 0);
            if got < d * (1.0 - CLOSE_ENOUGH) {
                to += change;
            } else if got > d * (1.0 + CLOSE_ENOUGH) {
                to -= change;
            } else {
                break;
            }
        }
        to
    }

    /// Where it ends and the way it points there, kept as it was built
    /// since a piece of no length has no curve to read it off.
    pub(super) fn end(&self) -> ([f32; 3], [f32; 3]) {
        (self.curve[3], self.way)
    }

    /// Where it is `t` of the way along, and the way it points there.
    pub(super) fn at(&self, t: f32) -> ([f32; 3], [f32; 3]) {
        let way = bezier_way(&self.curve, t).unwrap_or(self.way);
        (bezier(&self.curve, t), way)
    }
}

/// How tight a plane turns: its `turn_radius` at its top speed.
#[derive(Debug, Clone, Copy)]
pub(super) struct Turns {
    pub(super) radius: f32,
    pub(super) speed_max: f32,
}

impl Turns {
    /// The radius it turns in at `speed`.
    pub(super) fn at(self, speed: f32) -> f32 {
        match self.speed_max > 0.0 {
            true => self.radius * speed / self.speed_max,
            false => self.radius,
        }
    }

    /// `speed` as a share of its top speed.
    fn share(self, speed: f32) -> f32 {
        match self.speed_max > 0.0 {
            true => speed / self.speed_max,
            false => 1.0,
        }
    }
}

/// What a plane's path is laid by: how it turns, the float-or-ground
/// height under each point, and whether it's flying near the ground,
/// where each leg is one piece straight to its height.
pub(super) struct Lay<'a> {
    pub(super) turns: Turns,
    pub(super) ground: &'a dyn Fn([f32; 2]) -> f32,
    pub(super) low: bool,
}

/// How long a piece is before it's flown as shorter ones, and how long
/// those are.
const LONG_PIECE: f32 = 20.1;
const SHORT_PIECE: f32 = 20.0;

/// The share of a leg's height the height a piece ends at keeps within.
const BAND: [f32; 2] = [0.25, 1.25];

impl Lay<'_> {
    /// The height a piece ends at over `at`, from `now`, for a leg at
    /// `height` above the ground: within a band of it, or right at it
    /// near the ground.
    pub(super) fn end_height(&self, at: [f32; 2], now: f32, height: f32) -> f32 {
        let ground = (self.ground)(at);
        if self.low {
            return ground + height;
        }
        let [low, high] = BAND.map(|b| b * height);
        ground + (now - ground).clamp(low.min(high), low.max(high))
    }

    /// The curve from `p0`, its nose `u`, at `speed`, to `q`, arriving
    /// pointed `w` if that's asked, at `end`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn curve(
        &self,
        p0: [f32; 3],
        u: [f32; 3],
        speed: f32,
        q: [f32; 3],
        w: Option<[f32; 3]>,
        end: f32,
    ) -> Bend {
        let length = length3(sub3(q, p0));
        let speeds = [speed, end];
        let Some(e) = unit3(sub3(q, p0)).filter(|_| length > 1e-4) else {
            return Bend {
                curve: [p0; 4],
                way: w.unwrap_or(u),
                length: 0.0,
                speed: speeds,
            };
        };
        let along = w.unwrap_or(e);
        let f = 0.33 + 0.11 * (1.0 - dot3(along, u));
        let mut a = self.turns.share(speed.max(1e-4)) * f * length;
        if w.is_none() && a > length / 2.0 {
            a = length / 2.1;
        }
        a *= dot3(e, u).max(0.5);
        let mut p1 = ahead3(p0, u, a);
        let mut p2 = match w {
            Some(w) => ahead3(q, w, -self.turns.share(end) * f * length),
            None => {
                let mut p2 = lerp3(q, ahead3(p0, u, 2.0 * a), 0.5);
                if u[2] < 0.0 {
                    p2[2] = p2[2].min(p1[2]);
                }
                p2
            }
        };
        let overshot = dot3(sub3(p1, q), along) > 0.0 && dot3(sub3(p2, p0), u) > 0.0;
        if dot3(along, u) >= 0.8 && !overshot {
            p1 = ahead3(p0, u, length / 3.0);
            p2 = ahead3(q, along, -length / 3.0);
        }
        // Neither handle may cross the line of flight it starts from.
        if let Some(line) = crate::normalised(flat(u))
            && let Some(side) = beside(flat(p0), line, q).filter(|o| o.abs() > 0.1)
        {
            for _ in 0..CUTS {
                if beside(flat(p0), line, p2).is_some_and(|o| o * side > 0.0) {
                    break;
                }
                p2 = lerp3(q, p2, 0.8);
            }
        }
        if let Some(line) = crate::normalised(flat(along))
            && let Some(side) = beside(flat(q), line, p0).filter(|o| o.abs() >= 0.1)
        {
            for _ in 0..CUTS {
                if beside(flat(q), line, p1).is_some_and(|o| o * side > 0.0) {
                    break;
                }
                p1 = lerp3(p0, p1, 0.8);
            }
        }
        let way = w.or_else(|| unit3(sub3(q, p2))).unwrap_or(e);
        Bend::new([p0, p1, p2, q], way, speeds)
    }

    /// Lays the pieces from `from` (where the plane is, its nose and its
    /// speed) to `to` at `height` above the ground there, within the
    /// band, arriving pointed `way` if that's asked, at `speed`: one
    /// piece, or several for a long one. Where they end, and the way the
    /// plane points there.
    pub(super) fn lay(
        &self,
        bends: &mut Vec<Bend>,
        (p0, u, v): ([f32; 3], [f32; 3], f32),
        to: [f32; 2],
        way: Option<[f32; 3]>,
        [height, speed]: [f32; 2],
    ) -> ([f32; 3], [f32; 3]) {
        let q = [to[0], to[1], self.end_height(to, p0[2], height)];
        let bend = self.curve(p0, u, v, q, way, speed);
        if self.low || bend.length <= LONG_PIECE {
            bends.push(bend);
            return bend.end();
        }
        let n = (bend.length / SHORT_PIECE).floor() as usize;
        let marks = spaced(&bend, n);
        let (mut p, mut u, mut v) = (p0, u, v);
        for (i, (mark, along)) in marks.into_iter().enumerate() {
            let last = i + 1 == n;
            let q = [mark[0], mark[1], self.end_height(flat(mark), p[2], height)];
            let along = if last { bend.way } else { along };
            let piece = self.curve(p, u, v, q, Some(along), speed);
            bends.push(piece);
            (p, u) = piece.end();
            v = speed;
        }
        (p, u)
    }

    /// Lays a quarter turn of `radius` to `side` (1 for the left) from
    /// `from`, ending pointed that way.
    fn quarter(
        &self,
        bends: &mut Vec<Bend>,
        from: ([f32; 3], [f32; 3], f32),
        side: f32,
        radius: f32,
        height_speed: [f32; 2],
    ) -> ([f32; 3], [f32; 3]) {
        let (p, u, _) = from;
        let h = facing_of(u);
        let across = rotated(h, side * FRAC_PI_2);
        let to = ahead(ahead(flat(p), h, radius), across, radius);
        let way = [across[0], across[1], 0.0];
        self.lay(bends, from, to, Some(way), height_speed)
    }
}

/// The `n` points evenly spaced along `bend`, the last its end, with the
/// way it runs at each.
fn spaced(bend: &Bend, n: usize) -> Vec<([f32; 3], [f32; 3])> {
    let mut lengths = vec![0.0; FINE + 1];
    let mut last = bend.curve[0];
    for i in 1..=FINE {
        let p = bezier(&bend.curve, i as f32 / FINE as f32);
        lengths[i] = lengths[i - 1] + length3(sub3(p, last));
        last = p;
    }
    let total = lengths[FINE];
    (1..=n)
        .map(|k| {
            let goal = total * k as f32 / n as f32;
            let i = lengths.partition_point(|&l| l < goal).clamp(1, FINE);
            let span = lengths[i] - lengths[i - 1];
            let part = if span > 0.0 {
                (goal - lengths[i - 1]) / span
            } else {
                1.0
            };
            bend.at(((i - 1) as f32 + part) / FINE as f32)
        })
        .collect()
}

/// The way a plane points across the map with its nose `u`.
pub(super) fn facing_of(u: [f32; 3]) -> [f32; 2] {
    crate::normalised(flat(u)).unwrap_or([1.0, 0.0])
}

/// How far `p` is to the left of the line through `o` along `line`,
/// across the map; `None` for a point on it.
fn beside(o: [f32; 2], line: [f32; 2], p: [f32; 3]) -> Option<f32> {
    let off = cross(line, displacement(o, flat(p)));
    (off != 0.0).then_some(off)
}

/// The way a plane flies a leg: the pieces from where it was to the leg's
/// point, or for want of any, a circle to its right since the game time it
/// started it; and how far along it it's come.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Path {
    pub(super) plan: Plan,
    pub(super) bends: Vec<Bend>,
    /// The piece it's on, and how far along that it is by the curve's
    /// parameter, from 0 to 1.
    pub(super) piece: usize,
    pub(super) t: f32,
    pub(super) circling: Option<f32>,
    /// How long all of it was as laid.
    pub(super) length: f32,
}

/// How many times a step along a piece is corrected, and how near the
/// distance it covers must come to what it flies for it to stop.
const CORRECTIONS: usize = 4;
const CLOSE_ENOUGH: f32 = 0.1;

/// The slowest a plane covers ground along its path.
const SLOWEST: f32 = 0.1;

/// How far apart a span's chord and its line through its thirds may be
/// for their mean to stand as its length, and how many times it's halved
/// at most.
const MEASURED: f32 = 0.1;
const HALVINGS: u32 = 16;

/// The length of `curve` from `t0` to `t1`: the mean of the chord across
/// the span and the line through its thirds, once they're near enough,
/// else of its halves ([airfields#piece-progress]).
///
/// [airfields#piece-progress]: ../../../../docs/spec/airfields.toml
pub(super) fn span_length(curve: &[[f32; 3]; 4], t0: f32, t1: f32, depth: u32) -> f32 {
    let p = |k: f32| bezier(curve, t0 + (t1 - t0) * k / 3.0);
    let [a, b, c, d] = [p(0.0), p(1.0), p(2.0), p(3.0)];
    let chord = length3(sub3(d, a));
    let thirds = length3(sub3(b, a)) + length3(sub3(c, b)) + length3(sub3(d, c));
    if thirds - chord <= MEASURED || depth >= HALVINGS {
        return (chord + thirds) / 2.0;
    }
    let mid = (t0 + t1) / 2.0;
    span_length(curve, t0, mid, depth + 1) + span_length(curve, mid, t1, depth + 1)
}

/// How many straight pieces a curve's length over the ground is measured
/// over, and how many its points are spaced along it by.
pub(super) const SAMPLES: usize = 16;
const FINE: usize = 64;

/// How many times a handle is cut short to keep it from crossing over.
const CUTS: usize = 64;

/// The most pieces a path has; with more needed, there's none.
const MOST_BENDS: usize = 99;

/// Seconds a plane circles for before deciding again.
const CIRCLE_FOR: f32 = 2.0;

impl Path {
    /// From `at`, its nose `nose`, at `speed`, through `plan`'s point, a
    /// piece at a time; or near the ground, in one piece.
    pub(super) fn new(
        at: [f32; 3],
        nose: [f32; 3],
        speed: f32,
        plan: Plan,
        lay: &Lay,
        time: f32,
    ) -> Path {
        let mut bends = Vec::new();
        let mut now = (at, nose, speed);
        let way = plan.way();
        let goal = [plan.height, plan.speed];
        let rise = |p: [f32; 3]| (lay.ground)(plan.to) + plan.height - p[2];
        let reached = lay.low
            || (0..MOST_BENDS).any(|_| {
                let (p, u, v) = now;
                let r = lay.turns.at(v);
                let h = facing_of(u);
                let left = rotated(h, FRAC_PI_2);
                let d = displacement(flat(p), plan.to);
                // On the line of flight counts as left.
                let side = if cross(h, d) >= 0.0 { 1.0 } else { -1.0 };
                let Some(towards) = crate::heading(flat(p), plan.to) else {
                    return true;
                };
                let off = dot(h, towards);
                let near = |s: f32| {
                    let c = ahead(flat(p), left, s * r);
                    let across = distance(c, plan.to);
                    across * across + rise(p) * rise(p) < r * r
                };
                let asked = plan.heading.filter(|_| off > 0.0);
                let (q, w) = if near(1.0) || near(-1.0) {
                    lay.quarter(&mut bends, now, -side, r, goal)
                } else if plan.heading.is_some() && off <= 0.0 {
                    let turned = lay.quarter(&mut bends, now, side, r, goal);
                    lay.quarter(&mut bends, (turned.0, turned.1, plan.speed), side, r, goal)
                } else if let Some(along) = asked.filter(|&w| dot(h, w) < RUNNING) {
                    let k = 2.0 * (1.0 - dot(h, along)) * r;
                    let from = displacement(plan.to, flat(p));
                    let across = match cross(along, from) >= 0.0 {
                        true => rotated(along, FRAC_PI_2),
                        false => rotated(along, -FRAC_PI_2),
                    };
                    let setup = ahead(ahead(plan.to, along, -k), across, k / 2.0);
                    lay.lay(&mut bends, now, setup, way, goal)
                } else if off < RUNNING {
                    lay.quarter(&mut bends, now, side, r, goal)
                } else {
                    return true;
                };
                now = (q, w, plan.speed);
                false
            });
        if !reached {
            return Path::circle(at, nose, speed, plan, lay, time);
        }
        lay.lay(&mut bends, now, plan.to, way, goal);
        Path::of(plan, bends, None)
    }

    /// A circle to the right of the plane's `turn_radius` from `at`, its
    /// nose `nose`, four quarter turns at its height and `speed`, for
    /// want of a path to `plan`'s point.
    pub(super) fn circle(
        at: [f32; 3],
        nose: [f32; 3],
        speed: f32,
        plan: Plan,
        lay: &Lay,
        time: f32,
    ) -> Path {
        let radius = lay.turns.radius;
        let level = Lay {
            turns: lay.turns,
            ground: &|_| 0.0,
            low: true,
        };
        let mut bends = Vec::new();
        let mut now = (at, nose, speed);
        for _ in 0..4 {
            let (p, w) = level.quarter(&mut bends, now, -1.0, radius, [at[2], speed]);
            now = (p, w, speed);
        }
        Path::of(plan, bends, Some(time))
    }

    /// Flies on along it for `seconds`: where it then is, the way it
    /// points and its speed there, and whether it got to its point, which
    /// a circle, flown round, never reaches. Getting there, it flies on
    /// straight for the rest of the time at the leg's speed
    /// ([airfields#piece-progress], [airfields#leg-path]).
    ///
    /// [airfields#piece-progress]: ../../../../docs/spec/airfields.toml
    /// [airfields#leg-path]: ../../../../docs/spec/airfields.toml
    pub(crate) fn fly(&mut self, seconds: f32) -> Flown {
        let mut left = seconds;
        // Pieces of no length take no time; a whole circle of them ends it.
        let mut idle = 0;
        while left > 0.0 && idle <= self.bends.len() {
            let bend = self.bends[self.piece];
            let speed = bend.speed_at(self.t).max(SLOWEST);
            let to = match bend.length > 0.0 {
                true => bend.advance(self.t, speed * left),
                false => 1.0,
            };
            if to < 1.0 {
                self.t = to;
                break;
            }
            left -= span_length(&bend.curve, self.t, 1.0, 0) / speed;
            idle = if bend.length > 0.0 { 0 } else { idle + 1 };
            match (self.piece + 1 < self.bends.len(), self.circling.is_some()) {
                (true, _) => (self.piece, self.t) = (self.piece + 1, 0.0),
                (false, true) => (self.piece, self.t) = (0, 0.0),
                (false, false) => {
                    self.t = 1.0;
                    let (end, way) = bend.end();
                    let way = self.plan.way().unwrap_or(way);
                    let end = [self.plan.to[0], self.plan.to[1], end[2]];
                    let over = left.max(0.0) * self.plan.speed;
                    return Flown {
                        at: ahead3(end, way, over),
                        way,
                        speed: bend.speed[1],
                        done: true,
                    };
                }
            }
        }
        let (bend, t) = self.on();
        let (at, way) = bend.at(t);
        Flown {
            at,
            way,
            speed: bend.speed_at(t),
            done: false,
        }
    }

    pub(super) fn of(plan: Plan, bends: Vec<Bend>, circling: Option<f32>) -> Path {
        Path {
            plan,
            length: bends.iter().map(|b| b.length).sum(),
            bends,
            piece: 0,
            t: 0.0,
            circling,
        }
    }

    /// The piece it's on and how far through that it is, from 0 to 1.
    pub(super) fn on(&self) -> (&Bend, f32) {
        (&self.bends[self.piece], self.t)
    }

    /// Which piece it's on, and how far through that it is, from 0 to 1.
    pub(super) fn current(&self) -> (usize, f32) {
        (self.piece, self.t)
    }

    /// Whether it's a circle flown long enough to decide again.
    pub(crate) fn stale(&self, now: f32) -> bool {
        self.circling.is_some_and(|t| now >= t + CIRCLE_FOR)
    }
}

/// How a delivery's plane flies: level, at `height` over ground at
/// `ground`, turning in `radius` at its top speed `top`.
pub(crate) struct Level {
    pub(crate) ground: f32,
    pub(crate) height: f32,
    pub(crate) radius: f32,
    pub(crate) top: f32,
}

impl Level {
    fn lay<T>(&self, with: impl FnOnce(&Lay) -> T) -> T {
        with(&Lay {
            turns: Turns {
                radius: self.radius,
                speed_max: self.top,
            },
            ground: &|_| self.ground,
            low: false,
        })
    }

    /// The way straight on along `way` to `to`, from `at` flying at
    /// `pace`, changing to `speed`.
    pub(crate) fn straight(
        &self,
        at: [f32; 3],
        way: [f32; 2],
        pace: f32,
        to: [f32; 2],
        speed: f32,
    ) -> Path {
        let plan = Plan::level(to, Some(way), self.height, speed);
        let nose = [way[0], way[1], 0.0];
        let mut bends = Vec::new();
        let goal = [self.height, speed];
        self.lay(|lay| lay.lay(&mut bends, (at, nose, pace), to, Some(nose), goal));
        Path::of(plan, bends, None)
    }

    /// The way to `to` at top speed, arriving pointed `end`, from `at`
    /// pointed `facing` at `pace`, laid as any leg's is.
    pub(crate) fn to_point(
        &self,
        at: [f32; 3],
        facing: [f32; 2],
        pace: f32,
        to: [f32; 2],
        end: [f32; 2],
        now: f32,
    ) -> Path {
        let plan = Plan::level(to, Some(end), self.height, self.top);
        let nose = [facing[0], facing[1], 0.0];
        self.lay(|lay| Path::new(at, nose, pace, plan, lay, now))
    }
}

/// Where a plane is after a step along its path, the way it points and
/// its speed there, and whether it's reached the path's point.
pub(crate) struct Flown {
    pub(crate) at: [f32; 3],
    pub(crate) way: [f32; 3],
    pub(crate) speed: f32,
    pub(crate) done: bool,
}

/// How high a plane is and the way its nose points, as of the last tick
/// and this one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attitude {
    /// How high it is over the level the map's heights are from.
    pub altitude: [f32; 2],
    /// The way its nose points, in three dimensions: the way it moved
    /// over the last tick but one, and over the last.
    pub nose: [[f32; 3]; 2],
}

impl Attitude {
    /// One at `altitude`, level, facing `facing`, as it's been.
    pub(crate) fn level(altitude: f32, facing: [f32; 2]) -> Attitude {
        Attitude {
            altitude: [altitude; 2],
            nose: [[facing[0], facing[1], 0.0]; 2],
        }
    }

    /// Starts a tick, this tick's becoming the last's.
    pub(crate) fn next_tick(&mut self) {
        self.altitude[0] = self.altitude[1];
        self.nose[0] = self.nose[1];
    }

    /// Takes it `across` the map and to `altitude`, its nose pointing the
    /// way it moved, kept as it was if it didn't.
    pub(crate) fn moved(&mut self, across: [f32; 2], altitude: f32) {
        let moved = [across[0], across[1], altitude - self.altitude[1]];
        if let Some(nose) = unit3(moved) {
            self.nose[1] = nose;
        }
        self.altitude[1] = altitude;
    }

    /// The way its nose points now.
    pub fn nose(&self) -> [f32; 3] {
        self.nose[1]
    }
}

/// The point `t` of the way along the cubic curve through `c`.
pub(super) fn bezier(c: &[[f32; 3]; 4], t: f32) -> [f32; 3] {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    [0, 1, 2].map(|i| (0..4).map(|k| w[k] * c[k][i]).sum())
}

/// The way the cubic curve through `c` runs at `t`.
fn bezier_way(c: &[[f32; 3]; 4], t: f32) -> Option<[f32; 3]> {
    let u = 1.0 - t;
    let w = [
        -3.0 * u * u,
        3.0 * u * u - 6.0 * u * t,
        6.0 * u * t - 3.0 * t * t,
        3.0 * t * t,
    ];
    unit3([0, 1, 2].map(|i| (0..4).map(|k| w[k] * c[k][i]).sum()))
}

pub(super) fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn length3(a: [f32; 3]) -> f32 {
    dot3(a, a).sqrt()
}

/// `a` scaled to a length of 1, unless it has none.
pub(super) fn unit3(a: [f32; 3]) -> Option<[f32; 3]> {
    let length = length3(a);
    (length > 1e-6).then(|| a.map(|c| c / length))
}

/// `by` along `way` from `at`.
fn ahead3(at: [f32; 3], way: [f32; 3], by: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| at[i] + way[i] * by)
}

/// `t` of the way from `a` to `b`.
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// `a` across the map, its height left out.
pub(super) fn flat(a: [f32; 3]) -> [f32; 2] {
    [a[0], a[1]]
}

crate::hash::digest!(Plan {
    to,
    heading,
    dive,
    height,
    speed
});

crate::hash::digest!(Attitude { altitude, nose });

crate::hash::digest!(Path {
    plan,
    bends,
    piece,
    t,
    circling,
    length
});

crate::hash::digest!(Bend {
    curve,
    way,
    length,
    speed
});
