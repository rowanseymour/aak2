//! Airfields' aircraft: the stock each keeps and rebuilds, and what it
//! sends out from its runway and brings home again: air attacks with
//! their escorts, air recon, and the fighters that see off intruders.
//! What keeps a stock is a base: a building such as an airfield, or a
//! unit such as a carrier.

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

use tgdata::{AirJob, FlightKind, Id, Weapon};

use crate::abilities::Rating;
use crate::combat::Aimed;
use crate::delivery::Plunge;
use crate::targets::User;
mod saved;

pub use saved::{SavedAir, SavedGroup, SavedJob, SavedPhase, SavedSortie, SavedStock};

use crate::{
    Footing, Left, Notice, Piece, Refused, Relation, State, Target, World, ahead, bounding_radius,
    distance, dot, rotated, turn_between, within, within_strictly,
};

/// How far short of its target a plane starts its run in, as a share of
/// its longest weapon's range.
const STANDOFF: f32 = 1.75;

/// The least the cosine of the angle between where a plane points and its
/// target comes to for it to fire on it.
const POINTED: f32 = 0.9;

/// How far the point a plane flies over its target at moves before it
/// aims afresh.
const REAIM: f32 = 1.0;

/// The least that cosine comes to for a plane to carry on with its run in.
const RUNNING: f32 = 0.5;

/// Seconds a plane flies straight ahead after its run in, at the height
/// it had, then rising back to its own.
const CLIMB_OUT: f32 = 2.0;
const CLIMB_ON: f32 = 3.0;

/// How far past a runway's end a plane has its height after taking off,
/// and past its start the point it lands from, in the runway's lengths;
/// and how far past its start both are for a runway without a length.
const CLIMB_LENGTHS: f32 = 4.0;
const CLIMB_UNSIZED: f32 = 24.0;

/// How far short of a landing runway's touchdown a plane comes in from,
/// in its landing lengths; and the length taken for one without.
const APPROACH_LENGTHS: f32 = 3.0;
const LANDING_UNSIZED: f32 = 6.0;

/// A place in an airfield's stock, for one plane.
#[derive(Debug, Clone, PartialEq)]
pub struct Berth {
    /// The plane's template.
    pub template: Id,
    /// Its health as a share of its most: 0 for a place that's empty.
    pub health: f32,
    /// Whether its plane is away, by index into [`World::sorties`].
    pub out: Option<usize>,
}

impl Berth {
    /// Whether its plane is at home, at full health.
    pub fn ready(&self) -> bool {
        self.out.is_none() && self.health >= 1.0
    }
}

/// What a base keeps for its aircraft: an airfield building's, or a
/// carrier's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Airbase {
    /// The places in its stock.
    pub hangar: Vec<Berth>,
    /// Whether its air attacks take an escort.
    pub escort: bool,
    /// When its runway last launched a plane, as a saved game had it.
    pub launched: Option<f32>,
    /// The enemies it has noticed near it, in the order it noticed them.
    pub intruders: Vec<Piece>,
    /// What's in its guard zone, by the tile each is on and whose it is.
    pub(crate) inside: BTreeMap<Target, Footing>,
}

/// A plane an airfield has sent out.
#[derive(Debug, Clone)]
pub struct Sortie {
    /// Its base, and its place in the base's stock; or once it's making
    /// for another, that one.
    pub airfield: Target,
    pub berth: usize,
    /// Whether it's making for a building other than the one it came
    /// from, which has no place kept for it.
    elsewhere: bool,
    pub template: Id,
    /// The side it flies for, which keeps it if its airfield changes hands.
    pub owner: u32,
    /// An air attack's planes share a wave with their escort.
    pub wave: u32,
    pub job: Job,
    pub stage: Stage,
    /// The plane as a unit, by index into [`World::units`], once it's out.
    pub plane: Option<usize>,
    /// How far above the ground it flies, the water's surface over water;
    /// once it's shot down, how high it is, the bed under any water being
    /// what it falls to.
    pub height: f32,
    /// How fast its height changed over the last tick it flew.
    rising: f32,
    pub attitude: Attitude,
    /// The game time it took off.
    took_off: Option<f32>,
    /// What it has left to pay its weapons' mana with.
    pub mana: f32,
    /// The thing it's after now, for an attack on a thing.
    pub target: Option<Target>,
    /// Where it is in a pass over its target.
    leg: Leg,
    /// The legs it has still to fly taking off or landing, and the path
    /// of the one it's on.
    legs: Vec<Plan>,
    /// Where its home was when it last worked out the point it comes in
    /// to land from, while it's heading there.
    approached_from: Option<[f32; 2]>,
    path: Option<Path>,
    /// The side the next turn away goes to: 1 for the left.
    side: f32,
    /// The speed it's flying at.
    speed: f32,
    plunge: Option<Plunge>,
    /// Whether it's been told to use an ability, which stops it dead
    /// where it is for good, flying on no further.
    held: bool,
    /// The weapon it picked last tick, to fire this one.
    primed: Option<usize>,
    /// Where its target was when its load was judged spent mid-pass,
    /// which it attacks from then on in its stead.
    quit: Option<[f32; 2]>,
    /// Whether it holds its fire for the rest of the pass, its load
    /// judged spent or its target lost.
    cease: bool,
    /// Whether it lost its target mid-pass, to head home, or for a
    /// defender to pick again, as the turn away begins.
    lost: bool,
    /// Whether it's a defender caught circling where it is for good, its
    /// intruder gone from under it mid-pass.
    circling: bool,
    /// Whether it flew a laid path this tick, rather than steering after
    /// something at a height above the ground.
    pathed: bool,
}

/// What a plane is sent out for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Job {
    /// An air attack.
    Attack(AirAim),
    /// Flying with its wave's attack, or attacking what last hit any of
    /// them.
    Escort { after: Option<Piece> },
    /// Flying to a place and back, seeing what's on the way.
    Recon([f32; 2]),
    /// Seeing off its airfield's intruders, attacking one of them.
    Defend { on: Option<Piece> },
}

/// Where an air attack is aimed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AirAim {
    Thing(Piece),
    Place([f32; 2]),
}

/// Where a plane is in its sortie.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stage {
    /// At its airfield's hangar, waiting its turn on the runway.
    Waiting,
    /// Taxiing out and taking off.
    TakingOff,
    /// Off on its job.
    Out,
    /// Flying home and landing.
    Home,
    /// Back in its stock, since this game time.
    Landed(f32),
    /// Shot down, falling.
    Falling,
    /// Down, since this game time.
    Down(f32),
    /// Gone with the airfield it can't come home to, since this game time.
    Lost(f32),
}

impl Stage {
    /// Whether it's over, the plane home or gone.
    pub fn over(self) -> bool {
        matches!(self, Stage::Landed(_) | Stage::Down(_) | Stage::Lost(_))
    }

    /// Whether it's yet to finish its job.
    fn on_job(self) -> bool {
        matches!(self, Stage::Waiting | Stage::TakingOff | Stage::Out)
    }
}

/// A leg of a pass over the target, with what it flies to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Leg {
    /// Off the runway, about to start its first approach.
    Start,
    /// To the point short of the target the run in starts from.
    Approach(Plan),
    /// In at the target, coming down.
    Run(Plan),
    /// Straight ahead at the height it came out of the run at, then on
    /// rising back to its own.
    ClimbOut(Plan),
    ClimbOn(Plan),
    /// Round to a point off to one side, to come at the target again.
    Turn(Plan),
    /// Level over the target, for a plane that makes no passes.
    Over(Plan),
    /// Round and round over the place it was sent to, once there.
    Circle,
}

/// A part of a pass: the approach, the run in, the climb out's level
/// and rising parts, and the turn away.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    Approach,
    Run,
    ClimbOut,
    ClimbOn,
    Turn,
}

/// How an escort goes on with its attack this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Escorting {
    /// At its enemy.
    On,
    /// Circling while its killed enemy's remains are on the map.
    Circling,
    /// Done escorting, its pass finished with its enemy's remains still
    /// there.
    Done,
    /// With its enemy off the map.
    Dropped,
}

impl Leg {
    /// The part of a pass it is, the approach for one not in a pass.
    fn part(self) -> Part {
        match self {
            Leg::Run(_) => Part::Run,
            Leg::ClimbOut(_) => Part::ClimbOut,
            Leg::ClimbOn(_) => Part::ClimbOn,
            Leg::Turn(_) => Part::Turn,
            _ => Part::Approach,
        }
    }

    /// Whether it's out of a pass: starting, on the way to one or
    /// between two.
    fn between(self) -> bool {
        matches!(
            self,
            Leg::Start | Leg::Approach(_) | Leg::Turn(_) | Leg::Over(_) | Leg::Circle
        )
    }
}

/// What a leg of a flight asks: where it ends, the way the plane points
/// there if it asks one and how steeply that way runs down, and its
/// height and speed by then.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Plan {
    to: [f32; 2],
    heading: Option<[f32; 2]>,
    /// How far the way it asks sinks for each unit it goes across.
    dive: f32,
    height: f32,
    speed: f32,
}

impl Plan {
    /// A leg arriving level, if it asks a way at all.
    fn level(to: [f32; 2], heading: Option<[f32; 2]>, height: f32, speed: f32) -> Plan {
        Plan {
            to,
            heading,
            dive: 0.0,
            height,
            speed,
        }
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
struct Bend {
    curve: [[f32; 3]; 4],
    way: [f32; 3],
    length: f32,
    speed: [f32; 2],
}

impl Bend {
    fn new(curve: [[f32; 3]; 4], way: [f32; 3], speed: [f32; 2]) -> Bend {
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
    /// [airfields#piece-progress]: ../../../docs/spec/airfields.toml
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
    fn end(&self) -> ([f32; 3], [f32; 3]) {
        (self.curve[3], self.way)
    }

    /// Where it is `t` of the way along, and the way it points there.
    fn at(&self, t: f32) -> ([f32; 3], [f32; 3]) {
        let way = bezier_way(&self.curve, t).unwrap_or(self.way);
        (bezier(&self.curve, t), way)
    }
}

/// How tight a plane turns: its `turn_radius` at its top speed.
#[derive(Debug, Clone, Copy)]
struct Turns {
    radius: f32,
    speed_max: f32,
}

impl Turns {
    /// The radius it turns in at `speed`.
    fn at(self, speed: f32) -> f32 {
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
struct Lay<'a> {
    turns: Turns,
    ground: &'a dyn Fn([f32; 2]) -> f32,
    low: bool,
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
    fn end_height(&self, at: [f32; 2], now: f32, height: f32) -> f32 {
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
    fn curve(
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
    fn lay(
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
fn facing_of(u: [f32; 3]) -> [f32; 2] {
    crate::normalised(flat(u)).unwrap_or([1.0, 0.0])
}

/// How far `p` is to the left of the line through `o` along `line`,
/// across the map; `None` for a point on it.
fn beside(o: [f32; 2], line: [f32; 2], p: [f32; 3]) -> Option<f32> {
    let d = [p[0] - o[0], p[1] - o[1]];
    let off = line[0] * d[1] - line[1] * d[0];
    (off != 0.0).then_some(off)
}

/// The way a plane flies a leg: the pieces from where it was to the leg's
/// point, or for want of any, a circle to its right since the game time it
/// started it; and how far along it it's come.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Path {
    plan: Plan,
    bends: Vec<Bend>,
    /// The piece it's on, and how far along that it is by the curve's
    /// parameter, from 0 to 1.
    piece: usize,
    t: f32,
    circling: Option<f32>,
    /// How long all of it was as laid.
    length: f32,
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
/// [airfields#piece-progress]: ../../../docs/spec/airfields.toml
fn span_length(curve: &[[f32; 3]; 4], t0: f32, t1: f32, depth: u32) -> f32 {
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
const SAMPLES: usize = 16;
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
    fn new(at: [f32; 3], nose: [f32; 3], speed: f32, plan: Plan, lay: &Lay, time: f32) -> Path {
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
                let d = [plan.to[0] - p[0], plan.to[1] - p[1]];
                // On the line of flight counts as left.
                let side = if h[0] * d[1] - h[1] * d[0] >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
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
                    let from = [p[0] - plan.to[0], p[1] - plan.to[1]];
                    let across = match along[0] * from[1] - along[1] * from[0] >= 0.0 {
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
    fn circle(at: [f32; 3], nose: [f32; 3], speed: f32, plan: Plan, lay: &Lay, time: f32) -> Path {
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
    /// [airfields#piece-progress]: ../../../docs/spec/airfields.toml
    /// [airfields#leg-path]: ../../../docs/spec/airfields.toml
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

    fn of(plan: Plan, bends: Vec<Bend>, circling: Option<f32>) -> Path {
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
    fn on(&self) -> (&Bend, f32) {
        (&self.bends[self.piece], self.t)
    }

    /// Which piece it's on, and how far through that it is, from 0 to 1.
    fn current(&self) -> (usize, f32) {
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
fn bezier(c: &[[f32; 3]; 4], t: f32) -> [f32; 3] {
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

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length3(a: [f32; 3]) -> f32 {
    dot3(a, a).sqrt()
}

/// `a` scaled to a length of 1, unless it has none.
fn unit3(a: [f32; 3]) -> Option<[f32; 3]> {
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
fn flat(a: [f32; 3]) -> [f32; 2] {
    [a[0], a[1]]
}

/// Where a runway's planes wait, the way they face there, how far they
/// taxi straight out, and where the runway starts, the way it runs and
/// its length, on the map, with the height each raises planes taxiing
/// there by; and where they land, for a runway with a way of its own
/// for that.
struct Strip {
    hangar: [f32; 2],
    hangar_height: f32,
    hangar_way: [f32; 2],
    hangar_length: f32,
    start: [f32; 2],
    height: f32,
    way: [f32; 2],
    length: f32,
    landing: Option<LandingStrip>,
}

/// A landing runway's way on the map: where planes touch down, the way
/// they run on and how far, and where they go to in its hangar, the way
/// they face there and how far they taxi along it, with the heights.
struct LandingStrip {
    touchdown: [f32; 2],
    height: f32,
    way: [f32; 2],
    length: f32,
    hangar: [f32; 2],
    hangar_height: f32,
    hangar_way: [f32; 2],
    hangar_length: f32,
}

impl Strip {
    /// The point `along` the runway from its start.
    fn along(&self, along: f32) -> [f32; 2] {
        ahead(self.start, self.way, along)
    }

    /// How far past its start planes taking off have their height.
    fn climb(&self) -> f32 {
        match self.length > 0.0 {
            true => self.length + CLIMB_LENGTHS * self.length,
            false => CLIMB_UNSIZED,
        }
    }

    /// How far past its start planes come in to land from, where it has
    /// no landing way of its own.
    fn come_in(&self) -> f32 {
        match self.length > 0.0 {
            true => CLIMB_LENGTHS * self.length,
            false => CLIMB_UNSIZED,
        }
    }

    /// Where a plane coming home heads first, and the way it points
    /// there: out beyond the runway it lands on.
    fn approach(&self) -> ([f32; 2], [f32; 2]) {
        match &self.landing {
            None => (self.along(self.come_in()), against(self.way)),
            Some(l) => {
                let length = match l.length > 0.0 {
                    true => l.length,
                    false => LANDING_UNSIZED,
                };
                (ahead(l.touchdown, l.way, -APPROACH_LENGTHS * length), l.way)
            }
        }
    }

    /// The point planes taxi straight out to from the hangar.
    fn taxied(&self) -> [f32; 2] {
        ahead(self.hangar, self.hangar_way, self.hangar_length)
    }
}

impl World {
    /// What `base` keeps and sends out, if it has a stock of aircraft.
    pub fn airfield(&self, base: Target) -> Option<&tgdata::Airfield> {
        let template = match base {
            Target::Building(b) => &self.buildings.get(b)?.template,
            Target::Unit(u) => &self.units.get(u)?.template,
        };
        self.rules.airfields.get(template)
    }

    /// What `base` keeps for its aircraft.
    pub fn airbase(&self, base: Target) -> &Airbase {
        match base {
            Target::Building(b) => &self.buildings[b].airbase,
            Target::Unit(u) => &self.units[u].airbase,
        }
    }

    pub(crate) fn airbase_mut(&mut self, base: Target) -> &mut Airbase {
        match base {
            Target::Building(b) => &mut self.buildings[b].airbase,
            Target::Unit(u) => &mut self.units[u].airbase,
        }
    }

    /// Every base with a stock.
    fn bases(&self) -> Vec<Target> {
        let buildings = (0..self.buildings.len()).map(Target::Building);
        let units = (0..self.units.len()).map(Target::Unit);
        (buildings.chain(units))
            .filter(|&t| !self.airbase(t).hangar.is_empty())
            .collect()
    }

    /// Whether `base` is there to send planes out and take them in: a
    /// standing building, disabled or not, or a living unit.
    fn base_standing(&self, base: Target) -> bool {
        match base {
            Target::Building(b) => {
                matches!(self.buildings[b].state, State::Standing | State::Disabled)
            }
            Target::Unit(u) => self.units[u].alive(),
        }
    }

    /// Whether `base` is going up, packing or unpacking, and so sends
    /// nothing out.
    fn base_busy(&self, base: Target) -> bool {
        match base {
            Target::Building(b) => self.buildings[b].busy(),
            Target::Unit(_) => false,
        }
    }

    /// Whether `base` has left the map: destroyed, packed up or sold, or
    /// for a unit dead or gone.
    fn base_left(&self, base: Target) -> bool {
        match base {
            Target::Building(b) => self.buildings[b].gone(),
            Target::Unit(u) => !self.units[u].alive(),
        }
    }

    /// Where `base` stands and the way it faces.
    fn base_place(&self, base: Target) -> ([f32; 2], [f32; 2]) {
        match base {
            Target::Building(b) => (self.buildings[b].position, self.buildings[b].facing),
            Target::Unit(u) => (self.units[u].position, self.units[u].facing),
        }
    }

    /// Whether `base` is packed into a truck, which has no runway.
    fn base_packed(&self, base: Target) -> bool {
        matches!(base, Target::Building(b) if matches!(self.buildings[b].state, State::Packed(..)))
    }

    /// The stock a building of `template` has, every place full if
    /// `stocked`, else empty.
    pub(crate) fn hangar(&self, template: &Id, stocked: bool) -> Vec<crate::Berth> {
        let stock = self.rules.airfields.get(template).map(|a| &a.stock);
        (stock.into_iter().flatten())
            .map(|t| Berth {
                template: t.clone(),
                health: if stocked { 1.0 } else { 0.0 },
                out: None,
            })
            .collect()
    }

    /// Empties the stock of `base`, as one put up or recruited in play
    /// starts.
    pub(crate) fn empty_hangar(&mut self, base: Target) {
        for berth in &mut self.airbase_mut(base).hangar {
            berth.health = 0.0;
        }
    }

    /// The places in `base`'s stock whose planes are ready for the group
    /// it sends on `job`, at most as many as go out.
    fn ready_for(&self, base: Target, job: AirJob) -> Vec<usize> {
        let Some(group) = self.airfield(base).and_then(|a| a.group(job)) else {
            return Vec::new();
        };
        let hangar = &self.airbase(base).hangar;
        let ready = (hangar.iter().enumerate())
            .filter(|(_, berth)| berth.ready() && group.templates.contains(&berth.template))
            .map(|(i, _)| i);
        let ready: Vec<usize> = ready.take(group.most).collect();
        match ready.len() >= group.fewest.max(1) {
            true => ready,
            false => Vec::new(),
        }
    }

    /// Whether `base` has enough planes ready to send out on `job`.
    pub fn planes_ready(&self, base: Target, job: AirJob) -> bool {
        !self.ready_for(base, job).is_empty()
    }

    /// What sending its group on `job` from `base` costs in money: an air
    /// attack or air recon.
    pub fn air_cost(&self, base: Target, job: AirJob) -> f32 {
        let money = Id::from(crate::economy::money(&self.rules.economy));
        let costs = self.airfield(base).map(|a| match job {
            AirJob::Recon => &a.recon_cost,
            _ => &a.attack_cost,
        });
        costs.and_then(|c| c.get(&money)).copied().unwrap_or(0.0)
    }

    /// Whether `base` is `player`'s and there to take orders: a standing
    /// building, disabled or not, or a living unit.
    fn base_for(&self, player: u32, base: Target) -> Result<(), Refused> {
        match base {
            Target::Building(b) if b < self.buildings.len() => {
                match self.base_standing(base) && self.owner(base) == player {
                    true => Ok(()),
                    false => Err(Refused::NotYours),
                }
            }
            Target::Building(_) => Err(Refused::NotYours),
            Target::Unit(u) if u < self.units.len() => {
                match self.units[u].alive() && self.owner(base) == player {
                    true => Ok(()),
                    false => Err(Refused::NotYours),
                }
            }
            Target::Unit(_) => Err(Refused::NotYours),
        }
    }

    /// Whether `base` is `player`'s and can send its group on `job`: a
    /// base with a group for it, there and neither going up nor packing
    /// or unpacking.
    fn sending_airfield(&self, player: u32, base: Target, job: AirJob) -> Result<(), Refused> {
        self.base_for(player, base)?;
        let group = self.airfield(base).and_then(|a| a.group(job));
        if self.base_busy(base) || group.is_none() {
            return Err(Refused::Unable);
        }
        Ok(())
    }

    /// Whether `player` may send `base`'s group on `job` now, an air
    /// attack on `on` or air recon: one its side can't afford is taken,
    /// to tell it so.
    pub(crate) fn may_send(
        &self,
        player: u32,
        base: Target,
        job: AirJob,
        on: Option<Piece>,
    ) -> Result<(), Refused> {
        self.sending_airfield(player, base, job)?;
        if on.is_some_and(|p| !self.piece_exists(p)) {
            return Err(Refused::Unable);
        }
        if !self.affords(player, base, job) {
            return Ok(());
        }
        if !self.planes_ready(base, job) {
            return Err(Refused::Unable);
        }
        Ok(())
    }

    fn affords(&self, player: u32, base: Target, job: AirJob) -> bool {
        self.air_cost(base, job) <= self.stockpile(player)
    }

    /// Pays for `base`'s group on `job`, or tells its side it can't,
    /// returning whether it was paid for.
    fn pay_for(&mut self, player: u32, base: Target, job: AirJob) -> bool {
        let cost = self.air_cost(base, job);
        if !self.affords(player, base, job) {
            (self.notices).push(Notice::AirUnaffordable {
                player,
                base,
                job,
                cost,
            });
            return false;
        }
        self.spend(player, cost);
        true
    }

    /// A wave number of its own, never handed out before.
    fn new_wave(&mut self) -> u32 {
        let wave = self.next_wave;
        self.next_wave += 1;
        wave
    }

    /// Sends `base`'s planes in `berths` out on `job`, as one
    /// wave.
    fn send_wave(&mut self, base: Target, berths: &[usize], job: Job) {
        let wave = self.new_wave();
        for &berth in berths {
            self.send_out(base, berth, wave, job);
        }
    }

    /// Sends an air attack from `base` on `on`, or at `at`
    /// for none, paying for it; or tells its side it can't afford one.
    pub(crate) fn order_air_attack(
        &mut self,
        player: u32,
        base: Target,
        at: [f32; 2],
        on: Option<Piece>,
    ) -> Result<(), Refused> {
        self.may_send(player, base, AirJob::Offensive, on)?;
        if !self.pay_for(player, base, AirJob::Offensive) {
            return Ok(());
        }
        let aim = match on {
            Some(piece) => AirAim::Thing(piece),
            None => AirAim::Place(self.pathing.inside(at)),
        };
        let ready = self.ready_for(base, AirJob::Offensive);
        self.send_wave(base, &ready, Job::Attack(aim));
        // Its escort, if that's on and ready, takes off after it.
        self.send_escorts(base);
        Ok(())
    }

    /// Sends air recon from `base` to `at`, paying for it; or
    /// tells its side it can't afford it.
    pub(crate) fn order_air_recon(
        &mut self,
        player: u32,
        base: Target,
        at: [f32; 2],
    ) -> Result<(), Refused> {
        self.may_send(player, base, AirJob::Recon, None)?;
        if !self.pay_for(player, base, AirJob::Recon) {
            return Ok(());
        }
        let at = self.pathing.inside(at);
        let ready = self.ready_for(base, AirJob::Recon);
        self.send_wave(base, &ready, Job::Recon(at));
        Ok(())
    }

    /// Sets `base`'s escort on or off.
    pub(crate) fn set_escort(
        &mut self,
        player: u32,
        base: Target,
        on: bool,
    ) -> Result<(), Refused> {
        self.may_set_escort(player, base)?;
        self.airbase_mut(base).escort = on;
        if !on {
            // What's escorting leaves its attack, which may take another
            // once it's switched on again, and comes home; what's yet to
            // take off stays.
            for s in 0..self.sorties.len() {
                let sortie = &self.sorties[s];
                if sortie.airfield != base || !matches!(sortie.job, Job::Escort { .. }) {
                    continue;
                }
                self.sorties[s].wave = self.new_wave();
                match self.sorties[s].stage {
                    Stage::Waiting => self.stay_home(s),
                    _ => self.head_home(s),
                }
            }
        }
        Ok(())
    }

    /// Whether `player` may set `base`'s escort.
    pub(crate) fn may_set_escort(&self, player: u32, base: Target) -> Result<(), Refused> {
        self.base_for(player, base)?;
        match self.airfield(base).and_then(|a| a.group(AirJob::Escort)) {
            Some(_) => Ok(()),
            None => Err(Refused::Unable),
        }
    }

    /// Sends `base`'s escort group with each of its air
    /// attacks still out that has had none, while its escort is on and
    /// the group is ready.
    fn send_escorts(&mut self, base: Target) {
        if !self.airbase(base).escort || !self.base_standing(base) {
            return;
        }
        let mut waves: Vec<u32> = (self.sorties.iter())
            .filter(|o| o.airfield == base && o.stage.on_job() && matches!(o.job, Job::Attack(_)))
            .map(|o| o.wave)
            .collect();
        waves.sort();
        waves.dedup();
        for wave in waves {
            let escorted = (self.sorties.iter())
                .any(|o| o.wave == wave && matches!(o.job, Job::Escort { .. }));
            if escorted {
                continue;
            }
            let escort = self.ready_for(base, AirJob::Escort);
            if escort.is_empty() {
                return;
            }
            for berth in escort {
                self.send_out(base, berth, wave, Job::Escort { after: None });
            }
        }
    }

    /// Puts the plane in `base`'s place `berth` at its
    /// hangar, to wait its turn on the runway.
    fn send_out(&mut self, base: Target, berth: usize, wave: u32, job: Job) {
        let strip = self.strip(base);
        let owner = self.owner(base);
        let place = &self.airbase(base).hangar[berth];
        let (template, health) = (place.template.clone(), place.health);
        let s = self.sorties.len();
        let raised = self.raise(&template, owner, strip.hangar, strip.hangar_way);
        let plane = raised.map(|r| self.organizations[r].units[0]);
        let taxi = self.taxi(&template);
        let mut mana = 0.0;
        if let Some(u) = plane {
            let health = self.max_health(u) * health;
            let unit = &mut self.units[u];
            (unit.aloft, unit.health) = (true, health);
            mana = unit.fighter.as_ref().map_or(0.0, |f| f.mana);
        }
        self.sorties.push(Sortie {
            airfield: base,
            berth,
            elsewhere: false,
            template,
            owner,
            wave,
            job,
            stage: match plane {
                Some(_) => Stage::Waiting,
                None => Stage::Lost(self.time),
            },
            plane,
            height: taxi.taxi_height + strip.hangar_height,
            rising: 0.0,
            attitude: Attitude::level(
                taxi.taxi_height + strip.hangar_height + self.pathing.float_height(strip.hangar),
                strip.hangar_way,
            ),
            took_off: None,
            mana,
            target: None,
            leg: Leg::Start,
            legs: Vec::new(),
            approached_from: None,
            path: None,
            side: 1.0,
            speed: 0.0,
            plunge: None,
            held: false,
            primed: None,
            quit: None,
            cease: false,
            lost: false,
            circling: false,
            pathed: false,
        });
        if plane.is_some() {
            self.airbase_mut(base).hangar[berth].out = Some(s);
        }
    }

    /// Takes the plane of sortie `s`, still waiting, off the map and back
    /// into its place.
    fn stay_home(&mut self, s: usize) {
        let now = self.time;
        let sortie = &mut self.sorties[s];
        sortie.stage = Stage::Landed(now);
        if let Some(u) = sortie.plane {
            let unit = &mut self.units[u];
            (unit.aloft, unit.left) = (false, Some(Left::Disbanded(now)));
        }
        let (base, berth) = (sortie.airfield, sortie.berth);
        self.airbase_mut(base).hangar[berth].out = None;
    }

    /// `base`'s runway and hangar on the map.
    fn strip(&self, base: Target) -> Strip {
        let runway = self
            .airfield(base)
            .and_then(|a| a.runway)
            .unwrap_or_default();
        let (at, facing) = self.base_place(base);
        let way = |w: [f32; 2]| {
            crate::normalised(tgmap::from_local([0.0; 2], facing, w)).unwrap_or(facing)
        };
        Strip {
            hangar: tgmap::from_local(at, facing, runway.hangar_offset),
            hangar_height: runway.hangar_height,
            hangar_way: way(runway.hangar_orientation),
            hangar_length: runway.hangar_length,
            start: tgmap::from_local(at, facing, runway.offset),
            height: runway.height,
            way: way(runway.orientation),
            length: runway.length,
            landing: runway.landing.map(|l| LandingStrip {
                touchdown: tgmap::from_local(at, facing, l.offset),
                height: l.height,
                way: way(l.orientation),
                length: l.length,
                hangar: tgmap::from_local(at, facing, l.hangar_offset),
                hangar_height: l.hangar_height,
                hangar_way: way(l.hangar_orientation),
                hangar_length: l.hangar_length,
            }),
        }
    }

    /// How planes of `template` are on the ground.
    fn taxi(&self, template: &Id) -> tgdata::Aircraft {
        (self.rules.aircraft.get(template).copied()).unwrap_or(tgdata::Aircraft {
            height: 0.0,
            taxi_height: 0.0,
            taxi_speed: 1.0,
            taxi_scale: 1.0,
            turn_radius: 0.0,
            bank_factor: 0.0,
        })
    }

    /// Notices each airfield's intruders, sends what goes out by itself
    /// and launches the next plane waiting on each runway, then flies on
    /// and brings home or down each plane out.
    pub(crate) fn fly_sorties(&mut self) {
        for base in self.bases() {
            self.watch_for_intruders(base);
            self.send_defenders(base);
            self.send_escorts(base);
            self.launch_next(base);
        }
        let step = self.step();
        for s in 0..self.sorties.len() {
            let sortie = &mut self.sorties[s];
            sortie.attitude.next_tick();
            sortie.pathed = false;
            let shot = (self.sorties[s].plane).is_some_and(|u| self.units[u].died.is_some());
            match self.sorties[s].stage {
                Stage::Waiting | Stage::TakingOff | Stage::Out | Stage::Home if shot => {
                    self.sortie_shot_down(s);
                    let sortie = &mut self.sorties[s];
                    sortie.attitude.altitude[1] = sortie.height;
                }
                Stage::Waiting => {
                    // Gone with an airfield gone before it took off.
                    if self.base_left(self.sorties[s].airfield) {
                        self.lose_plane(s);
                    }
                }
                Stage::TakingOff | Stage::Out | Stage::Home if self.sorties[s].held => self.hang(s),
                Stage::TakingOff | Stage::Out | Stage::Home => {
                    let before = self.sorties[s].height;
                    let from = self.sorties[s].plane.map(|u| self.units[u].position);
                    self.fly_sortie(s);
                    let sortie = &mut self.sorties[s];
                    sortie.rising = (sortie.height - before) / step;
                    if let Some(from) = from {
                        self.nose_along(s, from);
                    }
                }
                Stage::Falling => {
                    self.fall_sortie(s);
                    let sortie = &mut self.sorties[s];
                    sortie.attitude.altitude[1] = sortie.height;
                }
                _ => {}
            }
        }
    }

    /// Points sortie `s`'s plane's nose the way it moved this tick, from
    /// `from`, keeping it as it was if it didn't move.
    fn nose_along(&mut self, s: usize, from: [f32; 2]) {
        let Some(u) = self.sorties[s].plane else {
            return;
        };
        let at = self.units[u].position;
        let ground = self.pathing.float_height(at);
        let sortie = &mut self.sorties[s];
        let mut altitude = sortie.height + ground;
        // Steering at a height above the tile-by-tile ground, it climbs
        // or sinks no more steeply than it moves across, so it doesn't
        // jump at each tile's edge.
        if !sortie.pathed {
            let most = distance(from, at);
            let was = sortie.attitude.altitude[1];
            altitude = was + (altitude - was).clamp(-most, most);
            sortie.height = altitude - ground;
        }
        (sortie.attitude).moved([at[0] - from[0], at[1] - from[1]], altitude);
    }

    /// Stops the plane at `u`, if an airfield sent it out and it's flying,
    /// where it is for the rest of the match, as a plane told to use an
    /// ability is.
    pub(crate) fn hold_flight(&mut self, u: usize) {
        let flying = |x: &Sortie| {
            x.plane == Some(u) && matches!(x.stage, Stage::TakingOff | Stage::Out | Stage::Home)
        };
        if let Some(sortie) = self.sorties.iter_mut().find(|x| flying(x)) {
            sortie.held = true;
            self.units[u].speed = 0.0;
        }
    }

    /// Keeps sortie `s`'s held plane where it is, a tick on.
    fn hang(&mut self, s: usize) {
        let sortie = &mut self.sorties[s];
        (sortie.speed, sortie.rising, sortie.path) = (0.0, 0.0, None);
        if let Some(u) = sortie.plane {
            let unit = &mut self.units[u];
            (unit.previous, unit.speed) = (unit.position, 0.0);
        }
    }

    /// Sends the first plane waiting at `base` down its
    /// runway, once its delay has passed since the last took off.
    fn launch_next(&mut self, base: Target) {
        let delay = (self.airfield(base).and_then(|a| a.runway)).map_or(0.0, |r| r.delay);
        if delay <= 0.0 || !self.base_standing(base) {
            return;
        }
        if self
            .last_takeoff(base)
            .is_some_and(|t| self.time < t + delay)
        {
            return;
        }
        let alive = |o: &Sortie| o.plane.is_some_and(|u| self.units[u].died.is_none());
        let Some(s) = (self.sorties.iter())
            .position(|o| o.airfield == base && o.stage == Stage::Waiting && alive(o))
        else {
            return;
        };
        let legs = self.takeoff_legs(s);
        let template = self.sorties[s].template.clone();
        let taxi = self.taxi(&template);
        let sortie = &mut self.sorties[s];
        (sortie.stage, sortie.took_off, sortie.legs) = (Stage::TakingOff, Some(self.time), legs);
        sortie.speed = taxi.taxi_speed;
        log::debug!("{template} took off from {base:?}");
    }

    /// When `base`'s runway last launched a plane, if it has.
    fn last_takeoff(&self, base: Target) -> Option<f32> {
        (self.sorties.iter())
            .filter(|o| o.airfield == base && !o.elsewhere)
            .filter_map(|o| o.took_off)
            .chain(self.airbase(base).launched)
            .reduce(f32::max)
    }

    /// The legs sortie `s`'s plane flies from its hangar, along its
    /// airfield's runway and up to its height.
    fn takeoff_legs(&self, s: usize) -> Vec<Plan> {
        let strip = self.strip(self.sorties[s].airfield);
        let taxi = self.taxi(&self.sorties[s].template);
        let full = self.sorties[s].plane.map_or(0.0, |u| self.flying_speed(u));
        // Each leg on the ground at its runway point's height.
        let ground = |to, way, raised: f32, speed| Plan {
            to,
            heading: Some(way),
            dive: 0.0,
            height: taxi.taxi_height + raised,
            speed,
        };
        let mut legs = Vec::new();
        if strip.hangar_length > 0.0 {
            let (way, raised) = (strip.hangar_way, strip.hangar_height);
            legs.push(ground(strip.taxied(), way, raised, taxi.taxi_speed));
        }
        if !within(strip.hangar, strip.start, 1e-4) {
            legs.push(ground(
                strip.start,
                strip.way,
                strip.height,
                taxi.taxi_speed,
            ));
        }
        if strip.length > 0.0 {
            let end = strip.along(strip.length);
            legs.push(ground(end, strip.way, strip.height, full));
        }
        legs.push(Plan {
            to: strip.along(strip.climb()),
            heading: Some(strip.way),
            dive: 0.0,
            height: taxi.height,
            speed: full,
        });
        legs
    }

    /// How fast the plane at `u` flies: its top speed as its properties
    /// change it.
    fn flying_speed(&self, u: usize) -> f32 {
        self.top_speed(u, 0.0)
    }

    /// How far above the ground planes of `template` fly.
    fn operational_height(&self, template: &Id) -> f32 {
        self.taxi(template).height
    }

    /// Takes sortie `s` up or down a tick towards `height`, at most `rate`
    /// a second.
    fn towards_height(&mut self, s: usize, height: f32, rate: f32) {
        let most = rate * self.step();
        let sortie = &mut self.sorties[s];
        sortie.height += (height - sortie.height).clamp(-most, most);
    }

    /// Flies the plane of sortie `s`, at `u`, a tick along its path for
    /// `plan`, laying one from where it is if it's on none for it, or has
    /// circled long enough to decide again; whether it's at the end of it.
    fn fly_plan(&mut self, s: usize, u: usize, plan: Plan) -> bool {
        let now = self.time;
        let kept = (self.sorties[s].path.as_ref()).is_some_and(|p| p.plan == plan && !p.stale(now));
        let path = match self.sorties[s].path.take().filter(|_| kept) {
            Some(path) => path,
            None => {
                let at = self.units[u].position;
                let sortie = &self.sorties[s];
                let from = [at[0], at[1], sortie.height + self.pathing.float_height(at)];
                self.lay_path(s, u, (from, sortie.attitude.nose(), sortie.speed), plan)
            }
        };
        self.fly_path(s, u, path)
    }

    /// The path sortie `s`'s plane at `u` lays for `plan` from `from`: a
    /// position, the way its nose points there and its speed.
    fn lay_path(&self, s: usize, u: usize, from: ([f32; 3], [f32; 3], f32), plan: Plan) -> Path {
        let ground = |p: [f32; 2]| self.pathing.float_height(p);
        let lay = Lay {
            turns: Turns {
                radius: self.turn_radius(u),
                speed_max: self.units[u].speed_max,
            },
            ground: &ground,
            low: self.drawn_small(s),
        };
        let (at, nose, speed) = from;
        Path::new(at, nose, speed, plan, &lay, self.time)
    }

    /// Flies the plane of sortie `s`, at `u`, round and round a circle
    /// from where it is, for good.
    fn fly_circle(&mut self, s: usize, u: usize) {
        let path = match self.sorties[s].path.take() {
            Some(path) if path.circling.is_some() => path,
            _ => self.circle_path(s, u, self.sorties[s].height),
        };
        self.fly_path(s, u, path);
    }

    /// The circle sortie `s`'s plane at `u` starts from where it is,
    /// `height` above the ground.
    fn circle_path(&self, s: usize, u: usize, height: f32) -> Path {
        let sortie = &self.sorties[s];
        let lay = Lay {
            turns: Turns {
                radius: self.turn_radius(u),
                speed_max: self.units[u].speed_max,
            },
            ground: &|_| 0.0,
            low: false,
        };
        let at = self.units[u].position;
        let from = [at[0], at[1], height + self.pathing.float_height(at)];
        let plan = Plan::level(at, None, height, sortie.speed);
        let nose = sortie.attitude.nose();
        Path::circle(from, nose, sortie.speed, plan, &lay, self.time)
    }

    /// Flies the plane of sortie `s`, at `u`, a tick along `path`, whether
    /// that's its end.
    fn fly_path(&mut self, s: usize, u: usize, mut path: Path) -> bool {
        let step = self.step();
        let (at, facing) = (self.units[u].position, self.units[u].facing);
        let sortie = &mut self.sorties[s];
        let Flown {
            at: on,
            way,
            speed,
            done,
        } = path.fly(step);
        sortie.speed = speed;
        sortie.path = (!done).then_some(path);
        sortie.pathed = true;
        let flat_on = self.pathing.inside(flat(on));
        self.sorties[s].height = on[2] - self.pathing.float_height(flat_on);
        let unit = &mut self.units[u];
        (unit.previous, unit.position) = (at, flat_on);
        unit.facing = crate::normalised(flat(way)).unwrap_or(facing);
        unit.speed = speed;
        done
    }

    /// Flies sortie `s`'s plane at `u` a tick along the legs it has left,
    /// whether it has none left.
    fn fly_legs(&mut self, s: usize, u: usize) -> bool {
        let legs = &self.sorties[s].legs;
        let (Some(&first), Some(&last)) = (legs.first(), legs.last()) else {
            return true;
        };
        if !self.drawn_small(s) {
            if self.fly_plan(s, u, first) {
                self.sorties[s].legs.remove(0);
            }
            return self.sorties[s].legs.is_empty();
        }
        // Low, its legs are laid as one path ([airfields#leg-path]).
        let kept = self.sorties[s].path.take().filter(|p| p.plan == last);
        let path = kept.unwrap_or_else(|| self.lay_legs(s, u));
        if self.fly_path(s, u, path) {
            self.sorties[s].legs.clear();
        }
        self.sorties[s].legs.is_empty()
    }

    /// The path sortie `s`'s plane at `u` lays from where it is for all
    /// its legs, each laid on from where the one before ends, the last
    /// being the leg it's for.
    fn lay_legs(&self, s: usize, u: usize) -> Path {
        let sortie = &self.sorties[s];
        let at = self.units[u].position;
        let here = [at[0], at[1], sortie.height + self.pathing.float_height(at)];
        let mut from = (here, sortie.attitude.nose(), sortie.speed);
        let mut bends = Vec::new();
        for &plan in &sortie.legs {
            let path = self.lay_path(s, u, from, plan);
            if let Some(b) = path.bends.last() {
                from = (b.curve[3], b.way, b.speed[1]);
            }
            bends.extend(path.bends);
        }
        let last = *sortie.legs.last().expect("a leg to lay");
        Path::of(last, bends, None)
    }

    /// The radius of the circle the plane at `u` turns in.
    fn turn_radius(&self, u: usize) -> f32 {
        self.taxi(&self.units[u].template).turn_radius
    }

    /// The radians the plane at `u` turns through in a tick.
    fn turning(&self, u: usize, speed: f32) -> f32 {
        let radius = self.turn_radius(u);
        match radius > 0.0 {
            true => speed / radius * self.step(),
            false => std::f32::consts::PI,
        }
    }

    /// The plane at `u`'s weapons.
    fn plane_weapons(&self, u: usize) -> impl Iterator<Item = &Weapon> + '_ {
        let weapons = self.units[u]
            .fighter
            .as_ref()
            .map_or(&[][..], |f| &f.weapons);
        weapons.iter().filter(move |w| self.has(u, w))
    }

    /// Whether the plane of sortie `s` can still use any of its weapons.
    fn has_load(&self, s: usize, u: usize) -> bool {
        let mana = self.sorties[s].mana;
        self.plane_weapons(u).any(|w| w.mana_cost <= mana)
    }

    /// Whether the plane at `u` of sortie `s`'s side can attack `t`.
    fn can_attack(&self, s: usize, u: usize, t: Target) -> bool {
        if self.fighter(t).is_none() || t == Target::Unit(u) {
            return false;
        }
        let user = User {
            player: self.sorties[s].owner,
            thing: Some(Target::Unit(u)),
        };
        (self.plane_weapons(u)).any(|w| self.reaches(user, &w.targets, t))
    }

    /// The thing sortie `s`'s plane, at `u`, attacks of `piece`: the one
    /// it's after while it still can, else for a regiment the nearest of
    /// its things it can attack; none once there's nothing left to attack.
    fn target_in(&self, s: usize, u: usize, piece: Piece) -> Option<Target> {
        let of = |t: Target| match (t, piece) {
            (Target::Unit(v), Piece::Organization(r)) => self.units[v].organization == r,
            (Target::Building(x), Piece::Building(b)) => x == b,
            _ => false,
        };
        let kept = self.sorties[s].target.filter(|&t| of(t));
        if let Some(t) = kept.filter(|&t| self.can_attack(s, u, t)) {
            return Some(t);
        }
        let from = self.units[u].position;
        (self.targets_of(piece))
            .filter(|&t| self.can_attack(s, u, t))
            .min_by(|&a, &b| self.reach(from, a).total_cmp(&self.reach(from, b)))
    }

    /// What sortie `s` attacks now, for an attack on a thing, keeping it
    /// as its target.
    fn pick_target(&mut self, s: usize, u: usize) -> Option<Target> {
        let piece = match self.sorties[s].job {
            Job::Attack(AirAim::Thing(piece)) => Some(piece),
            Job::Escort { after } => after,
            Job::Defend { on } => on,
            Job::Attack(AirAim::Place(_)) | Job::Recon(_) => None,
        };
        let found = piece.and_then(|p| self.target_in(s, u, p));
        self.sorties[s].target = found;
        found
    }

    /// Where sortie `s` aims, ahead of a moving target by as far as it
    /// moves in the time the plane takes to get there: to it, for a plane
    /// that makes passes, else edge to edge, as reach is measured.
    fn aim_point(&self, s: usize, u: usize) -> Option<[f32; 2]> {
        let from = self.units[u].position;
        if let Some(at) = self.sorties[s].quit {
            return Some(at);
        }
        match (self.sorties[s].job, self.sorties[s].target) {
            (Job::Attack(AirAim::Place(at)), _) => Some(at),
            (_, Some(t)) => {
                let at = self.position(t);
                let apart = match self.strafes(u) {
                    true => distance(from, at),
                    false => (self.gap(Target::Unit(u), t)).unwrap_or_else(|| distance(from, at)),
                };
                let speed = self.sorties[s].speed.max(f32::MIN_POSITIVE);
                Some(ahead(at, self.velocity(t), apart / speed))
            }
            _ => None,
        }
    }

    /// Whether the plane at `u` attacks things on the ground in diving
    /// passes: whether any of its weapons fires straight, or fires
    /// nothing. One whose weapons all drop or lob instead flies level at
    /// its target.
    fn strafes(&self, u: usize) -> bool {
        let fighter = self.units[u].fighter.as_ref();
        fighter.is_some_and(|f| {
            (f.weapons.iter()).any(|w| w.flight.is_none_or(|f| f.kind == FlightKind::Straight))
        })
    }

    /// Flies the plane of sortie `s` a tick on.
    fn fly_sortie(&mut self, s: usize) {
        let Some(u) = self.sorties[s].plane else {
            return;
        };
        match self.sorties[s].stage {
            Stage::TakingOff => {
                if self.fly_legs(s, u) {
                    let sortie = &mut self.sorties[s];
                    (sortie.stage, sortie.leg, sortie.path) = (Stage::Out, Leg::Start, None);
                }
                return;
            }
            Stage::Home => return self.fly_home(s, u),
            _ => {}
        }
        self.sorties[s].speed = self.flying_speed(u);
        match self.sorties[s].job {
            Job::Attack(_) => self.fly_attack(s, u),
            Job::Escort { .. } => self.fly_escort(s, u),
            Job::Recon(at) => self.fly_recon(s, u, at),
            Job::Defend { .. } => self.fly_defence(s, u),
        }
    }

    /// Turns sortie `s` for home and flies it there a tick.
    fn go_home(&mut self, s: usize, u: usize) {
        self.head_home(s);
        if self.sorties[s].stage == Stage::Home && self.units[u].alive() {
            self.fly_home(s, u);
        }
    }

    /// A tick of an attack: passes over the target until it's gone or the
    /// plane's load is spent, then home. Spent mid-pass, it gives the
    /// target up for where it was and finishes the pass, holding its
    /// fire; it goes home from where a pass starts or turns away.
    fn fly_attack(&mut self, s: usize, u: usize) {
        let quit = self.sorties[s].quit;
        let target = match quit {
            Some(_) => None,
            None => self.pick_target(s, u),
        };
        let between = self.sorties[s].leg.between();
        if let Job::Attack(AirAim::Thing(piece)) = self.sorties[s].job
            && quit.is_none()
            && target.is_none()
        {
            // A regiment with nothing left, or a building off the map, ends
            // it at once; a target dead where it was, at the turn away.
            let dead = match piece {
                Piece::Building(b) => {
                    (!matches!(self.buildings[b].state, State::Packed(..) | State::Sold(_)))
                        .then_some(b)
                }
                Piece::Organization(_) => None,
            };
            let Some(b) = dead.filter(|_| !between) else {
                return self.go_home(s, u);
            };
            let at = self.position(Target::Building(b));
            let sortie = &mut self.sorties[s];
            (sortie.quit, sortie.lost) = (Some(at), true);
            (sortie.cease, sortie.primed) = (true, None);
        }
        if self.sorties[s].lost && between {
            return self.go_home(s, u);
        }
        let aimed = match (self.sorties[s].quit, self.sorties[s].job, target) {
            (Some(at), _, _) | (None, Job::Attack(AirAim::Place(at)), _) => Aimed::Ground(at),
            (None, _, Some(t)) => Aimed::Thing(t),
            _ => return self.go_home(s, u),
        };
        if self.load_spent(s, u, aimed) {
            match self.sorties[s].leg {
                leg if leg.between() => return self.go_home(s, u),
                _ if self.sorties[s].cease => {}
                _ => {
                    let at = self.aimed_point(aimed);
                    let sortie = &mut self.sorties[s];
                    (sortie.quit, sortie.target) = (Some(at), None);
                    (sortie.cease, sortie.primed) = (true, None);
                }
            }
        }
        if self.attack_tick(s, u).is_none() {
            self.go_home(s, u);
        }
    }

    /// Whether the plane of sortie `s`, at `u`, has spent its load on
    /// `aimed`, weighing its attacks as it does each tick: one ready wins,
    /// then one only out of reach; else the first it has settles it, and
    /// it's spent if that one is short of load.
    fn load_spent(&self, s: usize, u: usize, aimed: Aimed) -> bool {
        #[derive(PartialEq)]
        enum Weighed {
            Ready,
            OutOfReach,
            Recharging,
            Short,
        }
        let mana = self.sorties[s].mana;
        let ranges = self.ranges(u);
        let user = User {
            player: self.sorties[s].owner,
            thing: Some(Target::Unit(u)),
        };
        let Some(fighter) = self.units[u].fighter.as_ref() else {
            return false;
        };
        let weighed: Vec<Weighed> = (fighter.weapons.iter().enumerate())
            .filter(|&(_, w)| self.has(u, w))
            .filter_map(|(i, w)| {
                let (bears, gap) = match aimed {
                    Aimed::Thing(t) => (
                        self.reaches(user, &w.targets, t),
                        self.gap(Target::Unit(u), t),
                    ),
                    Aimed::Ground(at) => (w.area > 0.0, self.gap_to_spot(Target::Unit(u), at)),
                };
                bears.then(|| match () {
                    _ if gap.is_some_and(|g| g > ranges[i]) => Weighed::OutOfReach,
                    _ if w.mana_cost > mana => Weighed::Short,
                    _ if self.ready(u, i) => Weighed::Ready,
                    _ => Weighed::Recharging,
                })
            })
            .collect();
        if weighed
            .iter()
            .any(|w| *w == Weighed::Ready || *w == Weighed::OutOfReach)
        {
            return false;
        }
        weighed.first() == Some(&Weighed::Short)
    }

    /// A tick of going after sortie `s`'s target: straight after a plane
    /// in the air, else a tick of a pass, or of flying level over it for a
    /// plane that makes none. Whether a pass ended, or none for no target
    /// to go after, or none a plane that makes passes can for a place.
    fn attack_tick(&mut self, s: usize, u: usize) -> Option<bool> {
        if let Some(Target::Unit(v)) = self.sorties[s].target
            && self.units[v].in_air()
            && self.sorties[s].quit.is_none()
        {
            self.chase_plane(s, u, v);
            return Some(false);
        }
        let aim = self.aim_point(s, u)?;
        if !self.strafes(u) {
            self.fly_over(s, u, aim);
            return Some(false);
        }
        let place = self.sorties[s].quit.is_none()
            && matches!(self.sorties[s].job, Job::Attack(AirAim::Place(_)));
        (!place).then(|| self.make_pass(s, u, aim))
    }

    /// A tick of flying level over `aim` at the plane's height, asking no
    /// way, and over it again from wherever it gets to; over a place, it
    /// circles once there.
    fn fly_over(&mut self, s: usize, u: usize, aim: [f32; 2]) {
        let height = self.operational_height(&self.sorties[s].template);
        let speed = self.sorties[s].speed;
        let over = |to| Leg::Over(Plan::level(to, None, height, speed));
        let plan = match self.sorties[s].leg {
            Leg::Circle => return self.fly_circle(s, u),
            Leg::Over(p) if distance(p.to, aim) < REAIM => p,
            _ => Plan::level(aim, None, height, speed),
        };
        self.sorties[s].leg = Leg::Over(plan);
        if !self.fly_plan(s, u, plan) {
            return;
        }
        let place = matches!(self.sorties[s].job, Job::Attack(AirAim::Place(_)));
        let next = match place {
            true => Leg::Circle,
            false => over(self.aim_point(s, u).unwrap_or(aim)),
        };
        (self.sorties[s].leg, self.sorties[s].path) = (next, None);
    }

    /// A tick of flying straight after the plane at `v`, at the height it
    /// flies at; or for an escort in a run in, a dive as a run in at where
    /// it will be, until the run in ends ([airfields#escort-pass-part]).
    ///
    /// [airfields#escort-pass-part]: ../../../docs/spec/airfields.toml
    fn chase_plane(&mut self, s: usize, u: usize, v: usize) {
        let escort = matches!(self.sorties[s].job, Job::Escort { .. });
        if escort
            && matches!(self.sorties[s].leg, Leg::Run(_))
            && let Some(aim) = self.aim_point(s, u)
        {
            self.make_pass(s, u, aim);
            return;
        }
        let speed = self.sorties[s].speed;
        let height = self.operational_height(&self.units[v].template);
        self.towards_height(s, height, speed);
        self.sorties[s].path = None;
        let (at, facing) = (self.units[u].position, self.units[u].facing);
        let there = self.units[v].position;
        let want = crate::heading(at, there).unwrap_or(facing);
        let most = self.turning(u, speed);
        self.steer(u, want, most, speed);
    }

    /// A tick of a pass over `aim`: an approach to a point short of it at
    /// the plane's height, a run in at it coming down, a climb out
    /// straight ahead, and a turn away to one side to come round again
    /// ([airfields#attack-passes]). Whether the pass ended with this tick.
    ///
    /// [airfields#attack-passes]: ../../../docs/spec/airfields.toml
    /// [saved-games#load-plane-reaimed]: ../../../docs/spec/saved-games.toml
    fn make_pass(&mut self, s: usize, u: usize, aim: [f32; 2]) -> bool {
        let half = self.operational_height(&self.sorties[s].template) / 2.0;
        // A run in follows the point ahead of the target whenever it isn't
        // the one the run was aimed at ([saved-games#load-plane-reaimed]).
        if let Leg::Run(p) = self.sorties[s].leg
            && p.to != aim
        {
            self.sorties[s].leg = Leg::Run(Plan { to: aim, ..p });
        }
        let leg = self.sorties[s].leg;
        let flown = match leg {
            Leg::Start => None,
            Leg::Approach(p) | Leg::Run(p) | Leg::ClimbOut(p) | Leg::ClimbOn(p) | Leg::Turn(p) => {
                Some(self.fly_plan(s, u, p))
            }
            // Turned to strafing from flying over: a fresh approach.
            Leg::Over(_) | Leg::Circle => None,
        };
        let unit = &self.units[u];
        let (at, facing) = (unit.position, unit.facing);
        let towards = crate::heading(at, aim).unwrap_or(facing);
        let pointing = dot(facing, towards);
        let done = flown == Some(true);
        let height = self.sorties[s].height;
        let quit = self.sorties[s].cease;
        let side = self.sorties[s].side;
        let next = match leg {
            Leg::Start | Leg::Over(_) | Leg::Circle => Some(Part::Approach),
            Leg::Approach(_) if done => Some(Part::Run),
            // Its load spent, or its point reached, it goes on to the
            // rising part.
            Leg::Run(_) if quit || done => Some(Part::ClimbOn),
            // Coming down along the line to a point half its height below
            // the ground there.
            Leg::Run(_) if height <= half || pointing < RUNNING => Some(Part::ClimbOut),
            Leg::ClimbOut(_) if done => Some(Part::ClimbOn),
            Leg::ClimbOn(_) if done => {
                let sortie = &mut self.sorties[s];
                (sortie.side, sortie.cease) = (-side, false);
                Some(Part::Turn)
            }
            // Only the first pass has an approach: the turn away ends as
            // far out, pointed at the target.
            Leg::Turn(_) if done => Some(Part::Run),
            _ => None,
        };
        let ended = matches!(leg, Leg::Turn(_)) && done;
        if let Some(part) = next {
            let next = self.pass_leg(s, u, aim, part, side);
            let sortie = &mut self.sorties[s];
            (sortie.leg, sortie.path) = (next, None);
            if flown.is_none()
                && let Leg::Approach(p) = next
            {
                self.fly_plan(s, u, p);
            }
        }
        ended
    }

    /// The leg sortie `s`'s plane at `u` lays from where it is for `part`
    /// of a pass over `aim`, a turn away going to `side` (1 for the left)
    /// ([airfields#attack-passes]).
    ///
    /// [airfields#attack-passes]: ../../../docs/spec/airfields.toml
    fn pass_leg(&self, s: usize, u: usize, aim: [f32; 2], part: Part, side: f32) -> Leg {
        let longest = self.plane_weapons(u).map(|w| w.range).fold(0.0, f32::max);
        let standoff = STANDOFF * longest;
        let sortie = &self.sorties[s];
        let full = self.operational_height(&sortie.template);
        let speed = sortie.speed;
        let (at, facing) = (self.units[u].position, self.units[u].facing);
        let towards = crate::heading(at, aim).unwrap_or(facing);
        let back = |way: [f32; 2]| ahead(aim, way, -standoff);
        let plan = |to, heading, height| Plan {
            to,
            heading,
            dive: 0.0,
            height,
            speed,
        };
        // Ahead along its nose, shorter for its pitch.
        let nose = flat(sortie.attitude.nose());
        let straight = |seconds: f32, height| {
            let to = ahead(at, nose.map(|f| f * speed), seconds);
            plan(to, Some(facing), height)
        };
        match part {
            // Arriving pointed from its point straight down at the target.
            Part::Approach => {
                let to = back(towards);
                let drop = self.pathing.float_height(to) + full - self.pathing.float_height(aim);
                let dive = if standoff > 0.0 { drop / standoff } else { 0.0 };
                Leg::Approach(Plan {
                    dive,
                    ..plan(to, Some(towards), full)
                })
            }
            Part::Run => Leg::Run(plan(aim, None, -full / 2.0)),
            Part::ClimbOut => Leg::ClimbOut(straight(CLIMB_OUT, sortie.height)),
            Part::ClimbOn => Leg::ClimbOn(straight(CLIMB_ON, full)),
            // The legs that bring it round to the target arrive pointed at
            // it.
            Part::Turn => {
                let turned = back(rotated(towards, side * FRAC_PI_4));
                Leg::Turn(plan(turned, crate::heading(turned, aim), full))
            }
        }
    }

    /// A tick of an escort: attacking what last hit one of its wave's
    /// planes, or else circling, until the attack's done
    /// ([airfields#escort-retaliation]).
    ///
    /// [airfields#escort-retaliation]: ../../../docs/spec/airfields.toml
    fn fly_escort(&mut self, s: usize, u: usize) {
        let wave = self.sorties[s].wave;
        let attacking = |o: &Sortie| o.wave == wave && matches!(o.job, Job::Attack(_));
        let attacks: Vec<usize> = (0..self.sorties.len())
            .filter(|&o| attacking(&self.sorties[o]))
            .collect();
        if !attacks.iter().any(|&o| self.sorties[o].stage.on_job()) {
            return self.go_home(s, u);
        }
        // What most lately hit any of the wave's planes, if an enemy.
        let wave_planes = (0..self.sorties.len())
            .filter(|&o| self.sorties[o].wave == wave && !self.sorties[o].stage.over())
            .filter_map(|o| self.sorties[o].plane);
        let owner = self.sorties[s].owner;
        let hit = (wave_planes.filter_map(|p| self.units[p].struck))
            .filter(|h| self.sides.relation(h.by, owner) == Relation::Enemy)
            .max_by(|a, b| a.at.total_cmp(&b.at))
            .and_then(|h| h.from)
            .filter(|&t| self.can_attack(s, u, t));
        // Until its enemy's off the map it goes after no other
        // ([airfields#escort-enemy-gone]).
        let engaged = matches!(self.sorties[s].job, Job::Escort { after: Some(_) });
        if let Some(t) = hit.filter(|_| !engaged) {
            self.escort_after(s, u, t);
        }
        let chased = self.sorties[s].target.and_then(|t| self.plane_of(t));
        match self.escort_attacking(s, u) {
            Escorting::On if self.attack_tick(s, u).is_some() => return,
            Escorting::On | Escorting::Dropped => {}
            Escorting::Circling => return self.fly_circle(s, u),
            Escorting::Done => return self.go_home(s, u),
        }
        // With no enemy it's given no leg: it flies out what's left of
        // its path, then circles where that ends, its next attack starting
        // in the part of the pass this one was in
        // ([airfields#escort-attack-dropped]).
        let sortie = &mut self.sorties[s];
        (sortie.job, sortie.target, sortie.quit) = (Job::Escort { after: None }, None, None);
        (sortie.lost, sortie.cease, sortie.primed) = (false, false, None);
        sortie.circling = false;
        let at = self.units[u].position;
        let sortie = &self.sorties[s];
        let from = [at[0], at[1], sortie.height + self.pathing.float_height(at)];
        let from = (from, sortie.attitude.nose(), sortie.speed);
        // A leg just begun has its path laid as it's flown; a chase, on to
        // about where it last aimed at the plane, at that one's height.
        let leg = match (chased, sortie.leg) {
            (Some(v), _) => {
                let height = self.operational_height(&self.units[v].template);
                Some(Plan::level(
                    self.units[v].position,
                    None,
                    height,
                    sortie.speed,
                ))
            }
            (None, Leg::Approach(p) | Leg::Run(p) | Leg::ClimbOut(p))
            | (None, Leg::ClimbOn(p) | Leg::Turn(p)) => Some(p),
            _ => None,
        };
        let path = match (self.sorties[s].path.take(), leg) {
            (Some(path), None) => path,
            (Some(path), Some(_)) if chased.is_none() => path,
            (_, Some(plan)) => self.lay_path(s, u, from, plan),
            (None, None) => return self.fly_circle(s, u),
        };
        if self.fly_path(s, u, path) {
            let circle = self.circle_path(s, u, self.sorties[s].height);
            self.sorties[s].path = Some(circle);
        }
    }

    /// Sets sortie `s`'s escort at `u` on `t`, which hit its wave, its
    /// attack starting in the part of the pass its last was in, laid
    /// afresh from where it is ([airfields#escort-pass-part]).
    ///
    /// [airfields#escort-pass-part]: ../../../docs/spec/airfields.toml
    fn escort_after(&mut self, s: usize, u: usize, t: Target) {
        let piece = self.piece(t);
        let sortie = &mut self.sorties[s];
        (sortie.job, sortie.target) = (Job::Escort { after: Some(piece) }, Some(t));
        (sortie.quit, sortie.lost, sortie.cease) = (None, false, false);
        sortie.circling = false;
        let part = sortie.leg.part();
        // The turn away it was on already turned the side for the next.
        let side = match part {
            Part::Turn => -sortie.side,
            _ => sortie.side,
        };
        let leg = match (part, self.aim_point(s, u)) {
            (Part::Approach, _) | (_, None) => Leg::Start,
            (part, Some(aim)) => self.pass_leg(s, u, aim, part, side),
        };
        let sortie = &mut self.sorties[s];
        (sortie.leg, sortie.path) = (leg, None);
    }

    /// How sortie `s`'s escort at `u` goes on with its attack on its
    /// enemy: on while it can attack it, and once it's killed, by the part
    /// of the pass it's in while its remains are on the map; dropped when
    /// it's off the map ([airfields#escort-enemy-gone]).
    ///
    /// [airfields#escort-enemy-gone]: ../../../docs/spec/airfields.toml
    fn escort_attacking(&mut self, s: usize, u: usize) -> Escorting {
        let on_map = |w: &World, t: Target| match t {
            Target::Unit(v) => w.unit_on_map(v),
            Target::Building(b) => w.building_on_map(b),
        };
        let between = self.sorties[s].leg.between();
        let body = self.sorties[s].target;
        if self.sorties[s].quit.is_some() {
            return match () {
                _ if !body.is_some_and(|t| on_map(self, t)) => Escorting::Dropped,
                _ if self.sorties[s].circling => Escorting::Circling,
                // At the turn away with it still there, it's done.
                _ if between => Escorting::Done,
                _ => Escorting::On,
            };
        }
        if self.pick_target(s, u).is_some() {
            return Escorting::On;
        }
        let Some(t) = body.filter(|&t| on_map(self, t)) else {
            return Escorting::Dropped;
        };
        // Killed: it fires no more, and finishes the pass it's in.
        let at = self.position(t);
        let chased = self.plane_of(t);
        let sortie = &mut self.sorties[s];
        (sortie.quit, sortie.target, sortie.lost) = (Some(at), Some(t), true);
        (sortie.cease, sortie.primed) = (true, None);
        match (sortie.leg, chased) {
            // On the approach or the turn away, it circles where it is.
            (leg, _) if leg.between() => {
                let height = self.operational_height(&self.sorties[s].template);
                let circle = self.circle_path(s, u, height);
                let sortie = &mut self.sorties[s];
                (sortie.circling, sortie.path) = (true, Some(circle));
                Escorting::Circling
            }
            // A chase in the climb out flies out its leg, then the rest.
            (Leg::ClimbOut(_) | Leg::ClimbOn(_), Some(v)) => {
                let height = self.operational_height(&self.units[v].template);
                let sortie = &mut self.sorties[s];
                let leg = Plan::level(at, None, height, sortie.speed);
                sortie.leg = match sortie.leg {
                    Leg::ClimbOut(_) => Leg::ClimbOut(leg),
                    _ => Leg::ClimbOn(leg),
                };
                sortie.path = None;
                Escorting::On
            }
            _ => Escorting::On,
        }
    }

    /// The unit `t` is, if it's a plane.
    fn plane_of(&self, t: Target) -> Option<usize> {
        match t {
            Target::Unit(v) if self.rules.aircraft.contains_key(&self.units[v].template) => Some(v),
            _ => None,
        }
    }

    /// A tick of air recon: to the point at its height, then straight
    /// home.
    fn fly_recon(&mut self, s: usize, u: usize, to: [f32; 2]) {
        if self.fly_plan(s, u, self.recon_plan(s, u, to)) {
            self.head_home(s);
        }
    }

    /// The leg sortie `s`'s plane at `u` flies out to `to` on recon.
    fn recon_plan(&self, s: usize, u: usize, to: [f32; 2]) -> Plan {
        let height = self.operational_height(&self.sorties[s].template);
        Plan::level(to, None, height, self.flying_speed(u))
    }

    /// A tick of a defender: attacking the intruder it's fighting while
    /// that's still one it can attack, else the nearest it can. Losing
    /// it mid-pass, it finishes the pass, firing on only if it still can
    /// attack it, and picks again as the turn away begins; unless it's
    /// gone from under it, which leaves it circling for good. Home with
    /// none left, its airfield gone, or once it's out of shots and has
    /// finished its pass.
    fn fly_defence(&mut self, s: usize, u: usize) {
        let base = self.sorties[s].airfield;
        if self.home_gone(base) {
            return self.go_home(s, u);
        }
        if self.sorties[s].circling {
            return self.fly_circle(s, u);
        }
        // Once packed, the truck has no intruders, but nothing's forgotten.
        let packed = self.base_packed(base);
        let intruders = match packed {
            false => self.airbase(base).intruders.clone(),
            true => Vec::new(),
        };
        let old = match self.sorties[s].job {
            Job::Defend { on } => on,
            _ => None,
        };
        let between = self.sorties[s].leg.between();
        if self.sorties[s].lost && between {
            let sortie = &mut self.sorties[s];
            (sortie.quit, sortie.lost, sortie.cease) = (None, false, false);
            (sortie.target, sortie.job) = (None, Job::Defend { on: None });
        }
        let chasing = matches!(
            self.sorties[s].target,
            Some(Target::Unit(v)) if self.units[v].in_air()
        );
        let on = match self.sorties[s].job {
            Job::Defend { on } => on.map(|p| self.become_of(p)),
            _ => None,
        };
        // Still firing on it mid-pass, it can be caught circling.
        let firing = !between && !chasing && self.sorties[s].quit.is_none();
        let catchable = firing && self.has_load(s, u);
        let on = if self.sorties[s].lost {
            if let Some(p) = on.filter(|&p| firing && self.target_in(s, u, p).is_none()) {
                if catchable && self.gone_from_under(s, u, p) {
                    return self.start_circling(s, u);
                }
                self.lose_mid_pass(s, u, p);
            }
            on
        } else {
            let kept = (on.filter(|p| packed || intruders.contains(p)))
                .filter(|&p| self.target_in(s, u, p).is_some());
            match on.filter(|_| kept.is_none() && !between && !chasing) {
                Some(p) if catchable && self.gone_from_under(s, u, p) => {
                    return self.start_circling(s, u);
                }
                Some(p) => {
                    self.lose_mid_pass(s, u, p);
                    Some(p)
                }
                None => kept.or_else(|| self.nearest_intruder(s, u, &intruders)),
            }
        };
        if on != old && old.is_some() && on.is_some() && (between || chasing) {
            // A fresh attack on the new one.
            let sortie = &mut self.sorties[s];
            (sortie.leg, sortie.path, sortie.target) = (Leg::Start, None, None);
            sortie.primed = None;
        }
        self.sorties[s].job = Job::Defend { on };
        let aiming = self.sorties[s].quit.is_some() || self.pick_target(s, u).is_some();
        if on.is_none() || !aiming {
            return self.go_home(s, u);
        }
        let loaded = self.has_load(s, u);
        let chasing = !loaded
            && matches!(self.sorties[s].target, Some(Target::Unit(v)) if self.units[v].in_air());
        if chasing {
            return self.go_home(s, u);
        }
        match self.attack_tick(s, u) {
            Some(ended) if loaded || !ended => {}
            _ => self.go_home(s, u),
        }
    }

    /// Whether the home sortie planes of `base` would come back to is gone:
    /// the airfield left the map, or once packed, the truck it became.
    fn home_gone(&self, base: Target) -> bool {
        match base {
            Target::Building(b) => match self.buildings[b].state {
                State::Packed(_, truck) => self.left(Piece::Organization(truck)),
                _ => self.base_left(base),
            },
            Target::Unit(_) => self.base_left(base),
        }
    }

    /// What `piece` is now, following it through packing and unpacking.
    pub(crate) fn become_of(&self, mut piece: Piece) -> Piece {
        for _ in 0..4 {
            piece = match piece {
                Piece::Building(b) => match self.buildings[b].state {
                    State::Packed(_, truck) => Piece::Organization(truck),
                    _ => return piece,
                },
                Piece::Organization(r) => match self.organizations[r].unpacked_into {
                    Some(b) => Piece::Building(b),
                    None => return piece,
                },
            };
        }
        piece
    }

    /// Whether `piece`, which sortie `s`'s plane, at `u`, can no longer
    /// attack, went from under it rather than being killed: a building
    /// sold, or a regiment left with nothing it can attack while not all
    /// dead. Seeing what it aimed at die is only that.
    fn gone_from_under(&self, s: usize, u: usize, piece: Piece) -> bool {
        let killed = match self.sorties[s].target {
            Some(Target::Unit(v)) => self.units[v].died.is_some(),
            Some(Target::Building(b)) => matches!(self.buildings[b].state, State::Destroyed(_)),
            None => false,
        };
        if killed {
            return false;
        }
        match piece {
            Piece::Building(b) => matches!(self.buildings[b].state, State::Sold(_)),
            Piece::Organization(r) => {
                let units = &self.organizations[r].units;
                !units.iter().all(|&v| self.units[v].died.is_some())
                    && self.target_in(s, u, piece).is_none()
            }
        }
    }

    /// Leaves sortie `s`'s plane, at `u`, circling where it is, firing at
    /// nothing, for good.
    fn start_circling(&mut self, s: usize, u: usize) {
        let sortie = &mut self.sorties[s];
        (sortie.circling, sortie.cease, sortie.lost) = (true, true, false);
        (sortie.target, sortie.quit, sortie.primed) = (None, None, None);
        sortie.path = None;
        self.fly_circle(s, u);
    }

    /// The nearest of `intruders` that sortie `s`'s plane, at `u`, can
    /// attack.
    fn nearest_intruder(&self, s: usize, u: usize, intruders: &[Piece]) -> Option<Piece> {
        let from = self.units[u].position;
        (intruders.iter().copied())
            .filter_map(|p| Some((p, self.target_in(s, u, p)?)))
            .min_by(|(_, a), (_, c)| {
                distance(from, self.position(*a)).total_cmp(&distance(from, self.position(*c)))
            })
            .map(|(p, _)| p)
    }

    /// Has sortie `s`'s plane, at `u`, finish its pass over `piece`, lost
    /// as an intruder mid-pass: on at it if it can still attack it, else
    /// at where it was, holding its fire.
    fn lose_mid_pass(&mut self, s: usize, u: usize, piece: Piece) {
        self.sorties[s].lost = true;
        if self.target_in(s, u, piece).is_some() {
            return;
        }
        let at = match (piece, self.sorties[s].target) {
            (_, Some(t)) => self.position(t),
            (Piece::Building(b), None) => self.position(Target::Building(b)),
            (Piece::Organization(r), None) => self.leader_position(r),
        };
        let sortie = &mut self.sorties[s];
        (sortie.quit, sortie.target) = (Some(at), None);
        (sortie.cease, sortie.primed) = (true, None);
    }

    /// Whether `piece` is still an intruder of `base`: an
    /// enemy of its side's that can be targeted, within its guard
    /// operational range and, for a regiment, with some of its units
    /// still with it.
    fn still_intruding(&self, base: Target, piece: Piece) -> bool {
        let (owner, (at, _)) = (self.owner(base), self.base_place(base));
        let range = self
            .airfield(base)
            .map_or(0.0, |a| a.guard_operational_range);
        if !self.piece_exists(piece)
            || self.sides.relation(owner, self.piece_owner(piece)) != Relation::Enemy
        {
            return false;
        }
        let near = |t: Target| within_strictly(at, self.position(t), range);
        match piece {
            Piece::Building(x) => {
                let t = Target::Building(x);
                self.fighter(t).is_some() && near(t)
            }
            Piece::Organization(r) => {
                let from = self.leader_position(r);
                let units: Vec<Target> = (self.survivors(r))
                    .map(Target::Unit)
                    .filter(|&t| self.fighter(t).is_some())
                    .collect();
                let with = |t: &Target| matches!(*t, Target::Unit(v) if !self.strays(r, v, from));
                units.iter().any(with) && units.iter().copied().any(near)
            }
        }
    }

    /// Forgets `base`'s intruders that no longer are, and notices enemies
    /// its side sees coming into its guard zone: stepping onto one of its
    /// tiles, the zone coming to cover theirs, or changing sides in it.
    fn watch_for_intruders(&mut self, base: Target) {
        let defends = self.airfield(base).and_then(|a| a.group(AirJob::Defensive));
        if defends.is_none() || self.base_left(base) {
            let airbase = self.airbase_mut(base);
            (airbase.intruders, airbase.inside) = (Vec::new(), BTreeMap::new());
            return;
        }
        let range = self.airfield(base).map_or(0.0, |a| a.guard_range);
        let intruders = std::mem::take(&mut self.airbase_mut(base).intruders);
        let mut intruders: Vec<Piece> =
            (intruders.into_iter())
                .map(|p| self.become_of(p))
                .fold(Vec::new(), |mut kept, p| {
                    if !kept.contains(&p) {
                        kept.push(p);
                    }
                    kept
                });
        intruders.retain(|&p| self.still_intruding(base, p));
        let (owner, (at, _)) = (self.owner(base), self.base_place(base));
        let zone = self.pathing.zone(at, range);
        let inside = self.footings(&zone);
        let was = &self.airbase(base).inside;
        let seen = |t: Target| match t {
            Target::Unit(v) => self.sees_unit(owner, v),
            Target::Building(x) => self.sees_building(owner, x),
        };
        let noticed: Vec<Piece> = (inside.iter())
            .filter(|&(t, footing)| {
                crate::engagement::came_in(was.get(t), footing)
                    && self.sides.relation(owner, footing.1) == Relation::Enemy
                    && seen(*t)
            })
            .map(|(&t, _)| self.piece(t))
            .collect();
        for piece in noticed {
            if !intruders.contains(&piece) && self.still_intruding(base, piece) {
                intruders.push(piece);
            }
        }
        let airbase = self.airbase_mut(base);
        (airbase.intruders, airbase.inside) = (intruders, inside);
    }

    /// Sends out `base`'s defensive group, free, again and
    /// again while it has intruders and the group's planes are ready.
    fn send_defenders(&mut self, base: Target) {
        if self.airbase(base).intruders.is_empty()
            || !self.base_standing(base)
            || self.base_busy(base)
        {
            return;
        }
        loop {
            let defenders = self.ready_for(base, AirJob::Defensive);
            if defenders.is_empty() {
                return;
            }
            self.send_wave(base, &defenders, Job::Defend { on: None });
            // What couldn't be put on the map stays ready; don't try again.
            if defenders
                .iter()
                .all(|&p| self.airbase(base).hangar[p].out.is_none())
            {
                return;
            }
        }
    }

    /// Whether `base` is gone for good, leaving its planes
    /// nowhere to come home to.
    fn airfield_gone(&self, base: Target) -> bool {
        match base {
            Target::Building(b) => matches!(
                self.buildings[b].state,
                State::Destroyed(_) | State::Sold(_)
            ),
            Target::Unit(u) => !self.units[u].alive(),
        }
    }

    /// Turns sortie `s` for home, on the legs that bring it in to land.
    fn head_home(&mut self, s: usize) {
        let sortie = &mut self.sorties[s];
        if sortie.stage != Stage::Out {
            return;
        }
        (sortie.stage, sortie.target, sortie.path) = (Stage::Home, None, None);
        self.find_home(s);
    }

    /// Lays sortie `s`'s legs in to land at its airfield; or with that
    /// gone, at the nearest of its side's bases with places for it. With
    /// none, or one without a runway, as a truck its airfield was packed
    /// into is, has it die where it is.
    fn find_home(&mut self, s: usize) {
        let sortie = &self.sorties[s];
        let base = sortie.airfield;
        let home = match base {
            _ if self.base_packed(base) => None,
            _ if self.airfield_gone(base) => self.another_home(s),
            _ => Some(base),
        };
        let runway = |home: Target| self.airfield(home).is_some_and(|a| a.runway.is_some());
        let Some(home) = home.filter(|&h| runway(h)) else {
            return self.lose_plane(s);
        };
        if home != base {
            let sortie = &mut self.sorties[s];
            (sortie.airfield, sortie.elsewhere) = (home, true);
            log::debug!("{} making for {home:?} instead", sortie.template);
        }
        self.aim_approach(s);
    }

    /// Sets sortie `s` heading for the point it comes in to land from,
    /// worked out from where its home is now.
    fn aim_approach(&mut self, s: usize) {
        let home = self.sorties[s].airfield;
        let (to, way) = self.strip(home).approach();
        let height = self.operational_height(&self.sorties[s].template);
        let there = self.base_place(home).0;
        let sortie = &mut self.sorties[s];
        sortie.legs = vec![Plan {
            to,
            heading: Some(way),
            dive: 0.0,
            height,
            speed: sortie.speed,
        }];
        (sortie.approached_from, sortie.path) = (Some(there), None);
    }

    /// Whether sortie `s`'s plane at `u`, heading for the point it comes
    /// in to land from, works it out again: its home has moved on from
    /// where it was then by more than the reach of its soft shape, or by
    /// anything once the plane is near the point.
    fn reaims(&self, s: usize, u: usize) -> bool {
        let sortie = &self.sorties[s];
        let (Some(from), Some(approach)) = (sortie.approached_from, sortie.legs.first()) else {
            return false;
        };
        let home = sortie.airfield;
        let moved = distance(from, self.base_place(home).0);
        let reach = self.fighter(home).map_or(0.0, |f| bounding_radius(f.soft));
        let close = within(
            self.units[u].position,
            approach.to,
            2.0 * self.units[u].speed_max,
        );
        moved > reach || close && moved > 0.0
    }

    /// Lays sortie `s`'s legs down onto its home's runway, from the point
    /// it came in from, fixed on the map from here on. A home without a
    /// landing way of its own has it land along the take-off's backwards;
    /// one with has it land forwards along that.
    fn land_legs(&mut self, s: usize) {
        let strip = self.strip(self.sorties[s].airfield);
        let taxi = self.taxi(&self.sorties[s].template);
        let (came, slow) = (self.sorties[s].speed, taxi.taxi_speed);
        let ground = |to, way, raised: f32, speed| Plan {
            to,
            heading: Some(way),
            dive: 0.0,
            height: taxi.taxi_height + raised,
            speed,
        };
        let mut legs = Vec::new();
        match &strip.landing {
            None => {
                let (raised, back) = (strip.height, against(strip.way));
                legs.push(ground(strip.along(strip.length), back, raised, came));
                if strip.length > 0.0 {
                    legs.push(ground(strip.start, back, raised, slow));
                }
                if strip.hangar_length > 0.0 {
                    let (raised, back) = (strip.hangar_height, against(strip.hangar_way));
                    legs.push(ground(strip.taxied(), back, raised, slow));
                    legs.push(ground(strip.hangar, back, raised, slow));
                }
            }
            Some(l) => {
                legs.push(ground(l.touchdown, l.way, l.height, came));
                if l.length != 0.0 {
                    let rolled = ahead(l.touchdown, l.way, l.length);
                    legs.push(ground(rolled, l.way, l.height, slow));
                }
                if l.hangar_length != 0.0 {
                    let (way, raised) = (l.hangar_way, l.hangar_height);
                    let stored = ahead(l.hangar, way, l.hangar_length);
                    legs.push(ground(l.hangar, way, raised, slow));
                    legs.push(ground(stored, way, raised, slow));
                }
            }
        }
        let sortie = &mut self.sorties[s];
        (sortie.legs, sortie.approached_from, sortie.path) = (legs, None, None);
    }

    /// The nearest base of sortie `s`'s side still there, other than the
    /// one it's making for, whose stock has places for its kind of plane:
    /// another airfield or a carrier.
    fn another_home(&self, s: usize) -> Option<Target> {
        let sortie = &self.sorties[s];
        let at = sortie.plane.map_or([0.0; 2], |u| self.units[u].position);
        self.nearest_base(at, sortie.owner, &sortie.template, Some(sortie.airfield))
    }

    /// Has the plane of sortie `s`, with nowhere to come home to, die
    /// where it is.
    fn lose_plane(&mut self, s: usize) {
        let sortie = &self.sorties[s];
        let Some(u) = sortie.plane.filter(|&u| self.units[u].alive()) else {
            return;
        };
        log::debug!(
            "{} {} has no airfield to go home to",
            sortie.template,
            self.units[u].id
        );
        self.kill(u);
    }

    /// A tick of the flight home: out beyond the runway, down onto it and
    /// back along it, landing at the end. One whose home has gone looks
    /// for another.
    fn fly_home(&mut self, s: usize, u: usize) {
        let base = self.sorties[s].airfield;
        if self.base_packed(base) || self.airfield_gone(base) {
            self.sorties[s].path = None;
            self.find_home(s);
            if !self.units[u].alive() {
                return;
            }
        }
        let approaching = self.sorties[s].approached_from.is_some();
        if approaching && self.reaims(s, u) {
            self.aim_approach(s);
        }
        if !self.fly_legs(s, u) {
            return;
        }
        match approaching {
            true => self.land_legs(s),
            false => self.land_sortie(s, u),
        }
    }

    /// Brings the plane of sortie `s` back into its place in its
    /// airfield's stock, keeping its health; at another building, into
    /// one of its empty places of its kind, or off the map with none.
    fn land_sortie(&mut self, s: usize, u: usize) {
        let now = self.time;
        let health = self.health_share(Target::Unit(u)).unwrap_or(0.0);
        let unit = &mut self.units[u];
        (unit.aloft, unit.left) = (false, Some(Left::Disbanded(now)));
        let sortie = &self.sorties[s];
        let base = sortie.airfield;
        let hangar = &self.airbase(base).hangar;
        let berth = match sortie.elsewhere {
            false => Some(sortie.berth),
            true => (hangar.iter())
                .position(|p| p.template == sortie.template && p.out.is_none() && p.health <= 0.0),
        };
        self.sorties[s].stage = match berth {
            Some(_) => Stage::Landed(now),
            None => Stage::Lost(now),
        };
        if let Some(berth) = berth {
            let place = &mut self.airbase_mut(base).hangar[berth];
            (place.out, place.health) = (None, health.clamp(0.0, 1.0));
        }
        log::debug!(
            "{} {} landed at {base:?}",
            self.units[u].template,
            self.units[u].id
        );
    }

    /// Has the plane of sortie `s`, just shot down, drop out of its flight
    /// as steeply as it was climbing or coming down, freeing its place in
    /// its airfield's stock.
    fn sortie_shot_down(&mut self, s: usize) {
        let over = (self.sorties[s].plane).map_or(0.0, |u| {
            let at = self.units[u].position;
            self.pathing.float_height(at)
        });
        let sortie = &mut self.sorties[s];
        sortie.stage = Stage::Falling;
        sortie.height += over;
        sortie.plunge = Some(Plunge::new(sortie.speed, -sortie.rising));
        // One making for another building has no place there.
        let (base, berth, elsewhere) = (sortie.airfield, sortie.berth, sortie.elsewhere);
        if !elsewhere {
            let place = &mut self.airbase_mut(base).hangar[berth];
            (place.out, place.health) = (None, 0.0);
        }
        self.fall_sortie(s);
    }

    /// Brings the plane of sortie `s` down a tick further, on the way it
    /// was heading, until it comes to rest at its taxi height over the
    /// ground, under any water, where its on-death ability goes off.
    fn fall_sortie(&mut self, s: usize) {
        let (Some(u), Some(mut plunge)) = (self.sorties[s].plane, self.sorties[s].plunge) else {
            return;
        };
        let (at, sunk) = self.plunge_on(&mut plunge, self.units[u].position, self.units[u].facing);
        self.sorties[s].plunge = Some(plunge);
        let unit = &mut self.units[u];
        (unit.previous, unit.position) = (unit.position, at);
        let floor = self.pathing.height(at) + self.taxi(&self.sorties[s].template).taxi_height;
        let sortie = &mut self.sorties[s];
        sortie.height -= sunk;
        if sortie.height > floor {
            return;
        }
        sortie.height = floor;
        sortie.stage = Stage::Down(self.time);
        let now = self.time;
        let unit = &mut self.units[u];
        (unit.aloft, unit.landed) = (false, Some(now));
        self.set_off_death(crate::Target::Unit(u));
    }

    /// Turns the plane at `u` towards `want` by at most `most` radians and
    /// flies it on at `speed`.
    fn steer(&mut self, u: usize, want: [f32; 2], most: f32, speed: f32) {
        let step = self.step();
        let unit = &mut self.units[u];
        let turn = turn_between(unit.facing, want).clamp(-most, most);
        unit.facing = rotated(unit.facing, turn);
        unit.previous = unit.position;
        let on = ahead(unit.position, unit.facing.map(|f| f * speed), step);
        unit.position = self.pathing.inside(on);
        unit.speed = speed;
    }

    /// Has each plane out after a target drop on, or fire at, it whenever
    /// it's pointed at it and within reach, with the ability it would
    /// choose against it: picked on one tick, it goes off on the next.
    pub(crate) fn air_shots(&mut self, fired: &mut crate::combat::Fired) {
        let step = self.step();
        for s in 0..self.sorties.len() {
            let sortie = &self.sorties[s];
            let Some(u) = sortie.plane.filter(|_| sortie.stage == Stage::Out) else {
                continue;
            };
            if !self.units[u].alive() {
                continue;
            }
            for ago in &mut self.units[u].fired_ago {
                *ago += step;
            }
            let sortie = &self.sorties[s];
            // A held plane fires only what it's told to.
            if sortie.held || sortie.cease {
                continue;
            }
            let aimed = match (sortie.quit, sortie.job, sortie.target) {
                (Some(at), _, _) | (None, Job::Attack(AirAim::Place(at)), _) => Aimed::Ground(at),
                (None, _, Some(t)) => Aimed::Thing(t),
                _ => continue,
            };
            if let Some(w) = self.sorties[s].primed.take() {
                let cost = self.units[u]
                    .fighter
                    .as_ref()
                    .map_or(0.0, |f| f.weapons[w].mana_cost);
                self.sorties[s].mana -= cost;
                log::debug!(
                    "{} {} used {w} on {aimed:?}, {} mana left",
                    self.units[u].template,
                    self.units[u].id,
                    self.sorties[s].mana
                );
                self.fire(u, w, aimed, aimed.into(), fired);
            }
            if !self.pointed_at(s, u, aimed) {
                continue;
            }
            self.sorties[s].primed = self.air_weapon(s, u, aimed);
        }
    }

    /// Whether sortie `s`'s plane, at `u`, is pointed at `aimed` to fire on
    /// it: one that makes passes in three dimensions at the target itself,
    /// so diving at it; one that doesn't by the level part of its nose at
    /// where it aims ahead of it, so never in a steep dive or climb.
    fn pointed_at(&self, s: usize, u: usize, aimed: Aimed) -> bool {
        let at = self.units[u].position;
        let nose = self.sorties[s].attitude.nose();
        let target = self.aimed_point(aimed);
        if self.strafes(u) {
            let ground = self.pathing.float_height(target);
            let height = match aimed {
                Aimed::Thing(t) => match (self.sortie_of(t), t) {
                    (Some(x), _) => self.sorties[x].attitude.altitude[1],
                    (None, Target::Unit(v)) if self.units[v].in_air() => {
                        let delivering = self.deliveries.iter().find(|d| d.plane == Some(v));
                        match delivering {
                            Some(d) => d.level + d.height,
                            None => ground + self.operational_height(&self.units[v].template),
                        }
                    }
                    _ => ground,
                },
                Aimed::Ground(_) => ground,
            };
            let from = [at[0], at[1], self.sorties[s].attitude.altitude[1]];
            let to = [target[0], target[1], height];
            return unit3(sub3(to, from)).is_some_and(|way| dot3(nose, way) >= POINTED);
        }
        let towards = self.aim_point(s, u).unwrap_or(target);
        crate::heading(at, towards).is_some_and(|way| dot(flat(nose), way) >= POINTED)
    }

    /// The weapon the plane at `u` of sortie `s` uses on `aimed` now, if
    /// any is ready, in reach and paid for: on a thing, the one it would
    /// choose against it; on the ground, the best scoring that hits an
    /// area.
    fn air_weapon(&mut self, s: usize, u: usize, aimed: Aimed) -> Option<usize> {
        let mana = self.sorties[s].mana;
        let fighter = self.units[u].fighter.as_ref()?;
        let payable = |w: usize| fighter.weapons[w].mana_cost <= mana;
        let ranges = self.ranges(u);
        match aimed {
            Aimed::Thing(t) => {
                let mut rng = self.rng;
                let pick = self.choose(u, &ranges, t, &mut rng);
                self.rng = rng;
                pick.filter(|p| p.rating == Rating::UseNow && payable(p.weapon))
                    .map(|p| p.weapon)
            }
            Aimed::Ground(at) => {
                let gap = self.gap_to_spot(Target::Unit(u), at);
                (fighter.weapons.iter().enumerate())
                    .filter(|&(w, weapon)| {
                        self.has(u, weapon)
                            && weapon.area > 0.0
                            && gap.is_none_or(|g| g <= ranges[w])
                            && self.ready(u, w)
                            && payable(w)
                    })
                    .map(|(w, _)| (w, self.score_at(u, w, Rating::UseNow, None)))
                    .fold(None, |best: Option<(usize, f32)>, (w, score)| match best {
                        Some((_, b)) if b >= score => best,
                        _ => Some((w, score)),
                    })
                    .map(|(w, _)| w)
            }
        }
    }

    /// Rebuilds and repairs each base's planes: one place at a time, a
    /// damaged plane at home before an empty place, at its plane's
    /// resupply rate, slowed by its side's shortage and while an airfield
    /// is under siege.
    pub(crate) fn rebuild_planes(&mut self) {
        for base in self.bases() {
            let going_up = matches!(base, Target::Building(b) if self.buildings[b].constructing);
            if !self.base_standing(base) || going_up {
                continue;
            }
            let hangar = &self.airbase(base).hangar;
            let home = |p: &&crate::Berth| p.out.is_none() && p.health < 1.0;
            let damaged = (hangar.iter().enumerate())
                .filter(|(_, p)| home(p))
                .find(|(_, p)| p.health > 0.0);
            let empty = (hangar.iter().enumerate()).find(|(_, p)| home(p));
            let Some((i, place)) = damaged.or(empty) else {
                continue;
            };
            let rate = self
                .rules
                .resupply_rates
                .get(&place.template)
                .copied()
                .unwrap_or(0.0);
            let short = self.short(self.owner(base)).unwrap_or(0.0);
            // A carrier is never under siege.
            let besieged = match base {
                Target::Building(b) => self.buildings[b].besieged.is_some(),
                Target::Unit(_) => false,
            };
            let siege = match besieged {
                true => self.rules.denizen_siege_rate,
                false => 1.0,
            };
            let gain = rate * (1.0 - short) * siege * self.step();
            let place = &mut self.airbase_mut(base).hangar[i];
            place.health = (place.health + gain).min(1.0);
        }
    }

    /// How far above the ground the plane at `u` flies, for one an
    /// airfield sent out: once it's shot down, its own height, as
    /// [`Sortie::height`] has it.
    pub fn flight_height(&self, u: usize) -> Option<f32> {
        (self.sorties.iter())
            .find(|s| s.plane == Some(u) && !s.stage.over())
            .map(|s| s.height)
    }

    /// How steeply sortie `s`'s plane is diving, shot down, as how far it
    /// sinks for each unit it goes along the ground: 0 while it flies.
    pub fn sortie_dive(&self, s: usize) -> f32 {
        self.sorties[s].plunge.map_or(0.0, |p| p.dive())
    }

    /// How the aircraft at `u` lies, shot down and come to rest: its taxi
    /// height over the ground and how steeply it was diving as it hit, as
    /// [`World::sortie_dive`] puts it; `None` for one that hasn't come
    /// down so.
    pub fn crashed(&self, u: usize) -> Option<(f32, f32)> {
        let unit = &self.units[u];
        unit.died.and(unit.landed)?;
        let down = |x: &&Sortie| x.plane == Some(u) && matches!(x.stage, Stage::Down(_));
        if let Some(x) = self.sorties.iter().find(down) {
            let dive = x.plunge.map_or(0.0, |p| p.dive());
            return Some((self.taxi(&x.template).taxi_height, dive));
        }
        let down = |d: &&crate::Delivery| d.plane == Some(u) && d.down.is_some();
        let d = self.deliveries.iter().find(down)?;
        Some((d.taxi_height(), d.dive()))
    }

    /// Whether sortie `s`'s plane is drawn smaller near the ground: while
    /// it's waiting, taking off, landing, or on a run in and the climb out
    /// after it. On its way home it's landing once it's past the point it
    /// comes in from.
    fn drawn_small(&self, s: usize) -> bool {
        let sortie = &self.sorties[s];
        let landing = sortie.stage == Stage::Home && sortie.approached_from.is_none();
        landing
            || matches!(
                (sortie.stage, sortie.leg),
                (Stage::Waiting | Stage::TakingOff, _)
                    | (Stage::Out, Leg::Run(_) | Leg::ClimbOut(_) | Leg::ClimbOn(_))
            )
    }

    /// How planes of `template` fly: their heights, speeds and how far
    /// they bank.
    pub fn aircraft(&self, template: &Id) -> tgdata::Aircraft {
        self.taxi(template)
    }

    /// What sortie `s`'s plane is drawn at, of its size: smaller near the
    /// ground, growing to full size at its operational height.
    pub fn flight_scale(&self, s: usize) -> f32 {
        let sortie = &self.sorties[s];
        let low = self.drawn_small(s);
        let taxi = self.taxi(&sortie.template);
        let span = taxi.height - taxi.taxi_height;
        match (low, span > 0.0) {
            (false, _) => 1.0,
            (true, false) => taxi.taxi_scale,
            (true, true) => {
                let up = ((sortie.height - taxi.taxi_height) / span).clamp(0.0, 1.0);
                taxi.taxi_scale + (1.0 - taxi.taxi_scale) * up
            }
        }
    }
}

/// The way opposite `w`.
fn against(w: [f32; 2]) -> [f32; 2] {
    [-w[0], -w[1]]
}

crate::hash::digest!(Berth {
    template,
    health,
    out
});

crate::hash::digest!(Airbase {
    hangar,
    escort,
    launched,
    intruders,
    inside
});

crate::hash::digest!(Sortie {
    airfield,
    berth,
    elsewhere,
    template,
    owner,
    wave,
    job,
    stage,
    plane,
    height,
    rising,
    attitude,
    took_off,
    mana,
    target,
    leg,
    legs,
    approached_from,
    path,
    side,
    speed,
    plunge,
    held,
    primed,
    quit,
    cease,
    lost,
    circling,
    pathed,
});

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

crate::hash::digest_enum!(Job { Attack(aim), Escort { after }, Recon(at), Defend { on } });

crate::hash::digest_enum!(AirAim { Thing(piece), Place(at) });

crate::hash::digest_enum!(Stage { Waiting, Out, Home, Landed(t), Falling, Down(t), Lost(t), TakingOff });

crate::hash::digest_enum!(Leg { Start, Approach(p), Run(p), ClimbOut(p), ClimbOn(p), Turn(p), Over(p), Circle });

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testing::*;
    use crate::{Command, Pathing};
    use tgdata::{AirGroup, Aircraft, Airfield, Landing, Runway, Shape};
    use tgmap::Domain;

    /// The airfield's index in [`World::buildings`].
    pub(crate) const FIELD: usize = 1;

    /// The airfield as a base.
    pub(crate) const BASE: Target = Target::Building(FIELD);

    /// A plane of `template` that flies at `speed`, of `health`, armed
    /// with `weapons` and `mana` to pay for them.
    fn plane(
        template: &str,
        speed: f32,
        health: f32,
        weapons: Vec<Weapon>,
        mana: f32,
    ) -> tgmap::Organization {
        let mut o = truck();
        (o.template, o.unpacks) = (template.into(), None);
        let mut fighter = soldier(weapons);
        (fighter.health, fighter.mana) = (health, mana);
        fighter.flags = vec![Id::from("air")];
        let m = &mut o.members[0];
        (m.template, m.speed, m.fighter) = (template.into(), speed, Some(fighter));
        o
    }

    /// Bombs as the stock bomber's: dropped, 75 within 6, reaching 15,
    /// every 5 seconds, at 5 of its 60 mana, on enemies on the ground.
    fn bomb() -> Weapon {
        let mut bomb = rifle(15.0, 75.0);
        (bomb.area, bomb.recharge, bomb.mana_cost) = (6.0, 5.0, 5.0);
        bomb.targets.excluded = vec![Id::from("air")];
        // Ready ones scoring above those recharging.
        (bomb.choice.priority, bomb.choice.weight.wait) = (1.0, 0.0);
        bomb.flight = Some(tgdata::Flight {
            kind: FlightKind::Bomb,
            speed: 0.0,
            life: 0.0,
        });
        bomb
    }

    /// Player 1's airfield at 20,50 on a map 120 across, with 500 money:
    /// two bombers and two fighters, the attack one bomber, the escort
    /// one or two fighters, recon and defence one fighter, a runway from
    /// 5 ahead of it with a second between take-offs, an attack costing
    /// 150 and recon 25, noticing intruders within 30 and forgetting them
    /// beyond 48. Player 2 has a house at 80,50.
    pub(crate) fn field() -> World {
        let mut w = economy();
        w.pathing = Pathing::uniform(120, Domain::Land);
        let airfield = building_of("airfield", 6, 1, [20.0, 50.0]);
        let house = building(7, 2, [80.0, 50.0]);
        w.add_buildings(&[airfield, house]);
        let ids = |ids: &[&str]| ids.iter().map(|&i| Id::from(i)).collect::<Vec<_>>();
        let group = |template: &str, [fewest, most]: [usize; 2], jobs: &[AirJob]| AirGroup {
            templates: ids(&[template]),
            fewest,
            most,
            jobs: jobs.to_vec(),
            formation: vec![[-9.0, 15.0, -2.0], [9.0, 15.0, -2.0]],
        };
        w.rules.airfields.insert(
            Id::from("airfield"),
            Airfield {
                stock: ids(&["bomber", "bomber", "fighter", "fighter"]),
                groups: vec![
                    group("bomber", [1, 1], &[AirJob::Offensive]),
                    group("fighter", [1, 1], &[AirJob::Defensive, AirJob::Recon]),
                    group("fighter", [1, 2], &[AirJob::Escort]),
                ],
                runway: Some(Runway {
                    offset: [0.0, 5.0],
                    height: 0.0,
                    orientation: [-1.0, 0.0],
                    length: 4.8,
                    hangar_offset: [2.5, 1.0],
                    hangar_height: 0.0,
                    hangar_orientation: [0.0, 1.0],
                    hangar_length: 2.45,
                    delay: 1.0,
                    landing: None,
                }),
                attack_cost: [(Id::from("money"), 150.0)].into(),
                recon_cost: [(Id::from("money"), 25.0)].into(),
                guard_range: 30.0,
                guard_operational_range: 48.0,
            },
        );
        // The stock as the map has it.
        w.buildings[FIELD].airbase.hangar = w.hangar(&Id::from("airfield"), true);
        let mut gun = rifle(14.0, 10.0);
        (gun.recharge, gun.mana_cost) = (0.2, 1.0);
        for (template, speed, health, weapons, mana, height, radius) in [
            ("bomber", 7.0, 300.0, vec![bomb()], 60.0, 17.0, 18.0),
            ("fighter", 11.0, 100.0, vec![gun], 20.0, 15.0, 8.0),
        ] {
            let o = plane(template, speed, health, weapons, mana);
            w.rules.raisable.insert(Id::from(template), o);
            let aircraft = Aircraft {
                height,
                taxi_height: 1.0,
                taxi_speed: 3.0,
                taxi_scale: 0.4,
                turn_radius: radius,
                bank_factor: 0.0,
            };
            w.rules.aircraft.insert(Id::from(template), aircraft);
            w.rules.resupply_rates.insert(Id::from(template), 0.05);
        }
        w
    }

    fn attack(on: Option<Piece>, at: [f32; 2]) -> Command {
        Command::AirAttack { base: BASE, at, on }
    }

    fn on_house() -> Command {
        attack(Some(Piece::Building(2)), [80.0, 50.0])
    }

    /// The field with its attack made by a fighter, whose guns fire
    /// straight, so that it makes passes.
    pub(crate) fn strafing() -> World {
        let mut w = field();
        let airfield = w.rules.airfields.get_mut(&Id::from("airfield")).unwrap();
        airfield.groups[0].templates = vec![Id::from("fighter")];
        w
    }

    #[test]
    fn an_air_attack_takes_off_bombs_its_target_and_comes_home() {
        let mut w = field();
        assert!(w.buildings[FIELD].airbase.hangar.iter().all(Berth::ready));
        assert!(w.planes_ready(BASE, AirJob::Offensive));
        w.apply(1, on_house()).unwrap();
        // Paid for as it goes out: one bomber, the first.
        assert_eq!(w.stockpile(1), 350.0);
        assert_eq!(w.sorties.len(), 1);
        assert_eq!(w.buildings[FIELD].airbase.hangar[0].out, Some(0));
        w.tick();
        let u = w.sorties[0].plane.expect("out");
        assert!(w.units[u].in_air() && !w.commands(1, w.units[u].organization));
        // Off the ground, up to its height, along the runway, 5 ahead of
        // the airfield, which faces -y.
        assert!(w.flight_height(u).unwrap() < 2.0);
        run_until(&mut w, 10.0, |w| w.flight_height(u) == Some(17.0));
        assert!((w.units[u].position[1] - 45.0).abs() < 0.01);
        assert!(near(w.units[u].facing, [1.0, 0.0]));
        run_until(&mut w, 60.0, |w| w.buildings[2].health < 100.0);
        assert!(w.sorties[0].mana < 60.0);
        run_until(&mut w, 300.0, |w| w.sorties[0].stage.over());
        // The house went, and the bomber came home and back into its place.
        assert!(w.buildings[2].gone());
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
        assert!(!w.units[u].alive() && !w.units[u].in_air());
        assert!(w.buildings[FIELD].airbase.hangar[0].ready());
    }

    #[test]
    fn an_air_attack_the_side_cant_afford_tells_it_so_and_sends_nothing() {
        let mut w = field();
        w.set_stockpile(1, 100.0);
        // Taken, to be told, however few planes are ready.
        for berth in &mut w.buildings[FIELD].airbase.hangar[..2] {
            berth.health = 0.5;
        }
        assert_eq!(w.check(1, &on_house()), Ok(()));
        w.take_notices();
        assert_eq!(w.apply(1, on_house()), Ok(()));
        let told = Notice::AirUnaffordable {
            player: 1,
            base: BASE,
            job: AirJob::Offensive,
            cost: 150.0,
        };
        assert_eq!(w.take_notices(), [told]);
        assert!(w.sorties.is_empty() && w.stockpile(1) == 100.0);
    }

    #[test]
    fn without_planes_ready_nothing_goes_out_or_is_paid_or_said() {
        let mut w = field();
        // One being repaired, the other away.
        w.buildings[FIELD].airbase.hangar[0].health = 0.5;
        w.buildings[FIELD].airbase.hangar[1].out = Some(9);
        w.take_notices();
        assert_eq!(w.apply(1, on_house()), Err(Refused::Unable));
        assert!(w.take_notices().is_empty());
        assert!(w.sorties.is_empty() && w.stockpile(1) == 500.0);
        // Not for other sides, or buildings with no planes.
        let mut w = field();
        assert_eq!(w.apply(2, on_house()), Err(Refused::NotYours));
        let mut hq = on_house();
        if let Command::AirAttack { base, .. } = &mut hq {
            *base = Target::Building(0);
        }
        assert_eq!(w.apply(1, hq), Err(Refused::Unable));
    }

    #[test]
    fn each_order_sends_another_group_while_planes_are_ready() {
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        w.apply(1, on_house()).unwrap();
        assert_eq!(w.stockpile(1), 200.0);
        let berths: Vec<_> = w.sorties.iter().map(|s| s.berth).collect();
        assert_eq!(berths, [0, 1]);
        assert_ne!(w.sorties[0].wave, w.sorties[1].wave);
        assert_eq!(w.apply(1, on_house()), Err(Refused::Unable));
        assert_eq!(w.stockpile(1), 200.0);
    }

    #[test]
    fn a_place_is_bombed_until_the_bombs_run_out() {
        let mut w = field();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        // Over the place, it circles there at its height.
        run_until(&mut w, 60.0, |w| w.sorties[0].leg == Leg::Circle);
        run(&mut w, 10.0);
        assert_eq!(w.sorties[0].leg, Leg::Circle);
        assert!((w.sorties[0].height - 17.0).abs() < 0.01);
        run_until(&mut w, 400.0, |w| w.sorties[0].stage == Stage::Home);
        // Twelve bombs of five from sixty.
        assert!(w.sorties[0].mana < 5.0, "{}", w.sorties[0].mana);
        run_until(&mut w, 200.0, |w| w.sorties[0].stage.over());
        assert!(w.buildings[FIELD].airbase.hangar[0].ready());
    }

    #[test]
    fn a_free_bomb_needing_what_the_side_lacks_doesnt_keep_it_out() {
        let mut w = field();
        let mut napalm = bomb();
        napalm.mana_cost = 0.0;
        napalm.choice.requires = vec![Id::from("tech_napalm")];
        let bomber = w.rules.raisable.get_mut(&Id::from("bomber")).unwrap();
        let fighter = bomber.members[0].fighter.as_mut().unwrap();
        fighter.weapons.push(napalm);
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 400.0, |w| w.sorties[0].stage == Stage::Home);
        assert!(w.sorties[0].mana < 5.0);
    }

    #[test]
    fn guns_that_hit_no_area_arent_fired_at_the_ground() {
        let mut w = field();
        let airfield = w.rules.airfields.get_mut(&Id::from("airfield")).unwrap();
        airfield.groups[0].templates = vec![Id::from("fighter")];
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run(&mut w, 40.0);
        let u = w.sorties[0].plane.unwrap();
        assert_eq!(w.units[u].health, 100.0);
        assert!(w.units[u].shot.is_none());
    }

    #[test]
    fn bombs_flagged_for_bombardment_keep_what_they_hit_out_of_supply() {
        let bombed = |bombard: bool| {
            let mut w = field();
            for o in w.rules.raisable.values_mut() {
                for m in &mut o.members {
                    if let Some(f) = m.fighter.as_mut() {
                        f.weapons.iter_mut().for_each(|w| w.bombard = bombard);
                    }
                }
            }
            let mut o = truck();
            (o.template, o.unpacks, o.primary) = ("one".into(), None, Some(0));
            w.rules.raisable.insert(Id::from("one"), o);
            let r = w
                .raise(&Id::from("one"), 2, [80.0, 20.0], [0.0, 1.0])
                .unwrap();
            let u = w.organizations[r].units[0];
            w.apply(1, attack(Some(Piece::Organization(r)), [80.0, 20.0]))
                .unwrap();
            run_until(&mut w, 60.0, |w| w.units[u].health < 100.0);
            let plane = w.sorties[0].plane.unwrap();
            let by = Piece::Organization(w.units[plane].organization);
            (w.organizations[r].bombarded.iter().map(|b| b.by)).collect::<Vec<_>>() == [by]
        };
        assert!(bombed(true));
        assert!(!bombed(false));
    }

    #[test]
    fn on_a_regiment_it_bombs_its_nearest_thing_then_the_next() {
        let mut w = field();
        let mut o = truck();
        (o.template, o.unpacks, o.primary) = ("pair".into(), None, None);
        let mut second = o.members[0].clone();
        second.id = 1;
        o.members.push(second);
        o.formations[0].offsets = vec![[0.0, 0.0], [0.0, 10.0]];
        w.rules.raisable.insert(Id::from("pair"), o);
        let r = w
            .raise(&Id::from("pair"), 2, [80.0, 20.0], [0.0, 1.0])
            .unwrap();
        let units = w.organizations[r].units.clone();
        w.apply(1, attack(Some(Piece::Organization(r)), [80.0, 20.0]))
            .unwrap();
        run_until(&mut w, 30.0, |w| w.sorties[0].target.is_some());
        let first = w.sorties[0].target;
        let from = w.units[w.sorties[0].plane.unwrap()].position;
        let nearest = (units.iter().copied())
            .min_by(|&a, &b| {
                distance(from, w.units[a].position).total_cmp(&distance(from, w.units[b].position))
            })
            .unwrap();
        assert_eq!(first, Some(Target::Unit(nearest)));
        w.units[nearest].die(w.time);
        w.tick();
        let other = units.into_iter().find(|&v| v != nearest).unwrap();
        assert_eq!(w.sorties[0].target, Some(Target::Unit(other)));
        w.units[other].die(w.time);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Home);
    }

    #[test]
    fn a_plane_shot_down_falls_and_its_place_is_rebuilt() {
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        let u = w.sorties[0].plane.unwrap();
        w.land(crate::combat::Hit::strike(Target::Unit(u), 1000.0, 2, None));
        let shot = w.time;
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Falling);
        let place = &w.buildings[FIELD].airbase.hangar[0];
        assert!(place.out.is_none() && place.health < 0.01);
        run_until(&mut w, 10.0, |w| {
            matches!(w.sorties[0].stage, Stage::Down(_))
        });
        assert!(!w.units[u].in_air() && w.units[u].landed.is_some());
        // Rebuilt from the moment it's lost, twenty seconds from nothing
        // to whole.
        run_until(&mut w, 30.0, |w| {
            w.buildings[FIELD].airbase.hangar[0].ready()
        });
        let seconds = w.time - shot;
        assert!((seconds - 20.0).abs() < 0.5, "{seconds}s");
    }

    #[test]
    fn a_plane_shot_climbing_falls_from_its_climb() {
        // `combat#fall-speed`
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 20.0, |w| {
            w.sorties[0].stage == Stage::TakingOff && w.sorties[0].rising > 1.0
        });
        let u = w.sorties[0].plane.unwrap();
        w.land(crate::combat::Hit::strike(Target::Unit(u), 1000.0, 2, None));
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Falling);
        let height = w.sorties[0].height;
        w.tick();
        assert!(w.sorties[0].height > height && w.sortie_dive(0) < 0.0);
        run_until(&mut w, 10.0, |w| w.sortie_dive(0) > 0.0);
    }

    #[test]
    fn a_plane_shot_down_over_water_falls_to_the_bed() {
        // `combat#plane-impact-height`, `airfields#flight-heights`
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        w.pathing.set_heights(|_| -4.0);
        w.pathing.set_float_heights(|_| 0.0);
        let u = w.sorties[0].plane.unwrap();
        w.land(crate::combat::Hit::strike(Target::Unit(u), 1000.0, 2, None));
        w.tick();
        // As high as it flew over the surface, until it sinks.
        assert!(w.sorties[0].height > 16.0);
        run_until(&mut w, 10.0, |w| {
            matches!(w.sorties[0].stage, Stage::Down(_))
        });
        // Its taxi height, 1, over the bed, lying as it dived.
        assert_eq!(w.sorties[0].height, -3.0);
        let (taxi, dive) = w.crashed(u).expect("down");
        assert_eq!((taxi, dive), (1.0, w.sortie_dive(0)));
        assert!(dive > 0.0);
    }

    #[test]
    fn planes_are_rebuilt_one_place_at_a_time_the_damaged_first() {
        let mut w = field();
        w.empty_hangar(BASE);
        w.buildings[FIELD].airbase.hangar[3].health = 0.5;
        run(&mut w, 1.0);
        let healths = |w: &World| {
            w.buildings[FIELD]
                .airbase
                .hangar
                .iter()
                .map(|p| p.health)
                .collect::<Vec<_>>()
        };
        let h = healths(&w);
        assert!(h[3] > 0.54 && h[..3].iter().all(|&h| h == 0.0), "{h:?}");
        run(&mut w, 10.0);
        let h = healths(&w);
        assert!(h[3] == 1.0 && h[0] > 0.0 && h[1] == 0.0, "{h:?}");
        // A quarter as fast under siege.
        let mut w = field();
        w.empty_hangar(BASE);
        w.buildings[FIELD].besieged = Some(f32::INFINITY);
        run(&mut w, 4.0);
        let h = healths(&w);
        assert!((h[0] - 0.05).abs() < 0.01, "{h:?}");
    }

    #[test]
    fn an_airfield_put_up_in_play_starts_with_its_stock_empty() {
        let w = field();
        let hangar = w.hangar(&Id::from("airfield"), false);
        assert_eq!(hangar.len(), 4);
        assert!(hangar.iter().all(|p| p.health == 0.0 && p.out.is_none()));
    }

    #[test]
    fn a_plane_whose_airfield_is_destroyed_dies_turning_for_home() {
        let mut w = field();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        let u = w.sorties[0].plane.unwrap();
        w.buildings[FIELD].state = State::Destroyed(w.time);
        // Still on its job, until that's done.
        run(&mut w, 2.0);
        assert!(w.units[u].alive());
        w.head_home(0);
        w.tick();
        assert!(!w.units[u].alive());
        run_until(&mut w, 10.0, |w| {
            matches!(w.sorties[0].stage, Stage::Down(_))
        });
    }

    #[test]
    fn an_escort_circles_until_the_attack_is_hit_and_goes_after_what_hit_it() {
        // `airfields#escort-retaliation`
        let mut w = field();
        assert_eq!(
            w.apply(
                1,
                Command::Escort {
                    base: BASE,
                    on: true
                }
            ),
            Ok(())
        );
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        // The bomber and both fighters, a second apart, for nothing more.
        let jobs: Vec<_> = w
            .sorties
            .iter()
            .map(|s| matches!(s.job, Job::Escort { .. }))
            .collect();
        assert_eq!(jobs, [false, true, true]);
        assert_eq!(w.stockpile(1), 350.0);
        // With nothing hitting the attack, it circles where its take-off
        // ends rather than flying with the bomber.
        run_until(&mut w, 20.0, |w| w.sorties[1].stage == Stage::Out);
        let bomber = w.sorties[0].plane.unwrap();
        let escort = w.sorties[1].plane.unwrap();
        let off = w.units[escort].position;
        let across = 2.0 * w.turn_radius(escort) + 1.0;
        for _ in 0..8 * 16 {
            w.tick();
            assert!(distance(w.units[escort].position, off) < across);
            let path = w.sorties[1].path.as_ref();
            assert!(path.is_some_and(|p| p.circling.is_some()));
        }
        assert!(distance(w.units[bomber].position, w.units[escort].position) > across);
        // An enemy hits the bomber.
        let enemy = w
            .raise(&Id::from("truck"), 2, [60.0, 60.0], [0.0, 1.0])
            .unwrap();
        let regiment = enemy;
        let enemy = w.organizations[enemy].units[0];
        w.units[bomber].struck = Some(struck(2, Some(Target::Unit(enemy)), w.time));
        w.tick();
        assert_eq!(
            w.sorties[1].job,
            Job::Escort {
                after: Some(Piece::Organization(regiment))
            }
        );
        assert_eq!(w.sorties[1].target, Some(Target::Unit(enemy)));
        // With the enemy gone, it flies out the leg it was on, then
        // circles again.
        run(&mut w, 1.0);
        let leg = w.sorties[1].path.as_ref().map(|p| p.plan);
        assert!(leg.is_some());
        w.kill(enemy);
        w.tick();
        assert_eq!(w.sorties[1].job, Job::Escort { after: None });
        assert_eq!(w.sorties[1].path.as_ref().map(|p| p.plan), leg);
        run_until(&mut w, 30.0, |w| {
            w.sorties[1]
                .path
                .as_ref()
                .is_some_and(|p| p.circling.is_some())
        });
        // Once the attack's done, it comes home.
        w.head_home(0);
        w.tick();
        w.tick();
        assert_eq!(w.sorties[1].stage, Stage::Home);
        run_until(&mut w, 200.0, |w| w.sorties.iter().all(|s| s.stage.over()));
        // Switched off, none goes with the next.
        w.apply(
            1,
            Command::Escort {
                base: BASE,
                on: false,
            },
        )
        .unwrap();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        assert_eq!(w.sorties.len(), 4);
    }

    /// The field with escorts on, an attack out with one, and an enemy
    /// truck that hit the bomber: the world, once the escort is on its run
    /// in at the truck, and the truck.
    fn escort_running_in() -> (World, usize) {
        let mut w = field();
        w.apply(1, escort(true)).unwrap();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[1].stage == Stage::Out);
        let truck = w
            .raise(&Id::from("truck"), 2, [60.0, 60.0], [0.0, 1.0])
            .unwrap();
        let truck = w.organizations[truck].units[0];
        w.units[truck].health = 1e6;
        w.rules.remains.insert(Id::from("truck"), [5.0, 3.0]);
        let bomber = w.sorties[0].plane.unwrap();
        w.units[bomber].struck = Some(struck(2, Some(Target::Unit(truck)), w.time));
        run_until(&mut w, 60.0, |w| matches!(w.sorties[1].leg, Leg::Run(_)));
        (w, truck)
    }

    #[test]
    fn an_escorts_enemy_killed_mid_run_in_is_attacked_until_its_body_goes() {
        // `airfields#escort-enemy-gone`
        let (mut w, truck) = escort_running_in();
        w.kill(truck);
        w.tick();
        // The run in breaks off into the rising part, firing no more.
        assert!(
            matches!(w.sorties[1].leg, Leg::ClimbOn(_)),
            "{:?}",
            w.sorties[1].leg
        );
        assert!(w.sorties[1].cease);
        assert_ne!(w.sorties[1].job, Job::Escort { after: None });
        // At the turn away with the body still there, it's done escorting.
        run_until(&mut w, 30.0, |w| w.sorties[1].stage == Stage::Home);
        assert!(w.unit_on_map(truck));
    }

    /// The escort of [`escort_running_in`], its truck gone and it set on
    /// an enemy plane that hit the bomber, chasing it in the climb out:
    /// the world and the plane.
    fn escort_chasing() -> (World, usize) {
        let (mut w, truck) = escort_running_in();
        w.units[truck].left = Some(Left::Disbanded(w.time));
        w.tick();
        let r = enemy_plane(&mut w, [40.0, 70.0]);
        let v = w.organizations[r].units[0];
        let bomber = w.sorties[0].plane.unwrap();
        w.units[bomber].struck = Some(struck(2, Some(Target::Unit(v)), w.time));
        w.tick();
        assert_eq!(w.sorties[1].target, Some(Target::Unit(v)));
        // From a run in it dives as a run in, then chases in the climb out.
        run_until(&mut w, 10.0, |w| {
            matches!(w.sorties[1].leg, Leg::ClimbOut(_))
        });
        run(&mut w, 0.5);
        assert!(matches!(w.sorties[1].leg, Leg::ClimbOut(_)));
        assert!(w.sorties[1].path.is_none());
        (w, v)
    }

    #[test]
    fn an_escort_whose_chased_plane_leaves_flies_on_to_where_it_was_and_circles() {
        // `airfields#escort-pass-part`, `airfields#escort-attack-dropped`
        let (mut w, v) = escort_chasing();
        w.units[v].left = Some(Left::Disbanded(w.time));
        let there = w.units[v].position;
        w.tick();
        assert_eq!(w.sorties[1].job, Job::Escort { after: None });
        let path = w.sorties[1].path.as_ref().unwrap();
        assert!(path.circling.is_none());
        assert_eq!(path.plan.to, there);
        let fighter = w.operational_height(&w.units[v].template);
        assert_eq!(path.plan.height, fighter);
        run_until(&mut w, 30.0, |w| {
            (w.sorties[1].path.as_ref()).is_some_and(|p| p.circling.is_some())
        });
        let u = w.sorties[1].plane.unwrap();
        assert!(distance(w.units[u].position, there) < 1.0);
    }

    #[test]
    fn an_escort_that_shoots_down_the_plane_it_chases_in_the_climb_out_flies_on_from_there() {
        // `airfields#escort-enemy-gone`
        let (mut w, v) = escort_chasing();
        w.kill(v);
        w.tick();
        let Leg::ClimbOut(chase) = w.sorties[1].leg else {
            panic!("{:?}", w.sorties[1].leg)
        };
        assert!(distance(chase.to, w.units[v].position) < 1.0);
        assert!(w.sorties[1].cease && w.sorties[1].stage == Stage::Out);
    }

    #[test]
    fn an_escorts_enemy_killed_on_its_approach_has_it_circle_taking_on_no_other() {
        // `airfields#escort-enemy-gone`
        let mut w = field();
        w.apply(1, escort(true)).unwrap();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[1].stage == Stage::Out);
        let r = enemy_plane(&mut w, [30.0, 60.0]);
        let v = w.organizations[r].units[0];
        let bomber = w.sorties[0].plane.unwrap();
        w.units[bomber].struck = Some(struck(2, Some(Target::Unit(v)), w.time));
        w.tick();
        assert_eq!(w.sorties[1].target, Some(Target::Unit(v)));
        w.kill(v);
        w.tick();
        assert!(w.sorties[1].circling && w.sorties[1].cease);
        let path = w.sorties[1].path.as_ref().unwrap();
        assert!(path.circling.is_some());
        let full = w.operational_height(&w.sorties[1].template);
        assert_eq!(path.plan.height, full);
        // Another enemy hitting the attack doesn't draw it off.
        let other = w
            .raise(&Id::from("truck"), 2, [40.0, 70.0], [0.0, 1.0])
            .unwrap();
        let other = w.organizations[other].units[0];
        w.units[bomber].struck = Some(struck(2, Some(Target::Unit(other)), w.time));
        w.tick();
        assert_eq!(w.sorties[1].target, Some(Target::Unit(v)));
        // Its remains gone, the attack's dropped.
        w.units[v].left = Some(Left::Disbanded(w.time));
        w.tick();
        assert!(!w.sorties[1].circling);
        assert_ne!(w.sorties[1].target, Some(Target::Unit(v)));
    }

    #[test]
    fn an_escorts_enemy_gone_before_its_turn_away_is_dropped_and_it_flies_on() {
        // `airfields#escort-enemy-gone`, `airfields#escort-attack-dropped`
        let (mut w, truck) = escort_running_in();
        w.rules.remains.insert(Id::from("truck"), [0.25, 0.25]);
        w.kill(truck);
        run_until(&mut w, 30.0, |w| !w.unit_on_map(truck));
        w.tick();
        assert_eq!(w.sorties[1].stage, Stage::Out);
        assert_eq!(w.sorties[1].job, Job::Escort { after: None });
        assert!(!w.sorties[1].cease);
        // Its next attack starts in the part of the pass it was in.
        assert!(matches!(w.sorties[1].leg, Leg::ClimbOn(_)));
    }

    #[test]
    fn an_escorts_enemy_leaving_mid_run_in_leaves_it_flying_the_run_in_out_below_ground() {
        // `airfields#escort-enemy-gone`
        let (mut w, truck) = escort_running_in();
        w.units[truck].left = Some(Left::Disbanded(w.time));
        let Leg::Run(run) = w.sorties[1].leg else {
            unreachable!()
        };
        w.tick();
        // Dropped at once, nothing broken off.
        assert_eq!(w.sorties[1].job, Job::Escort { after: None });
        assert_eq!(w.sorties[1].leg, Leg::Run(run));
        assert_eq!(w.sorties[1].path.as_ref().map(|p| p.plan), Some(run));
        // Down to half its height below the ground, then circling there,
        // still drawn small.
        run_until(&mut w, 30.0, |w| {
            w.sorties[1]
                .path
                .as_ref()
                .is_some_and(|p| p.circling.is_some())
        });
        assert!(w.sorties[1].height < -7.0, "{}", w.sorties[1].height);
        assert!(w.drawn_small(1));
        // Its next enemy it goes straight in at; already that low, the run
        // in breaks off at once into the climb out.
        let other = w
            .raise(&Id::from("truck"), 2, [40.0, 70.0], [0.0, 1.0])
            .unwrap();
        let other = w.organizations[other].units[0];
        let bomber = w.sorties[0].plane.unwrap();
        w.units[bomber].struck = Some(struck(2, Some(Target::Unit(other)), w.time));
        w.tick();
        assert!(
            matches!(w.sorties[1].leg, Leg::ClimbOut(_)),
            "{:?}",
            w.sorties[1].leg
        );
        assert_eq!(w.sorties[1].target, Some(Target::Unit(other)));
    }

    fn escort(on: bool) -> Command {
        Command::Escort { base: BASE, on }
    }

    /// An enemy regiment of player 2's of one truck at `at`.
    fn intruder(w: &mut World, at: [f32; 2]) -> usize {
        w.raise(&Id::from("truck"), 2, at, [0.0, 1.0]).unwrap()
    }

    #[test]
    fn planes_wait_at_the_hangar_and_take_off_a_delay_apart() {
        // `airfields#plane-appears`, `airfields#runway-takeoff`
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        w.apply(1, on_house()).unwrap();
        // Both at the hangar at once, drawn small; the first goes at once.
        let second = w.sorties[1].plane.unwrap();
        assert!(near(w.units[second].position, [17.5, 49.0]));
        assert_eq!(w.flight_scale(1), 0.4);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::TakingOff);
        assert_eq!(w.sorties[1].stage, Stage::Waiting);
        run_until(&mut w, 2.0, |w| w.sorties[1].stage == Stage::TakingOff);
        let delay = 1.0;
        let [first, second] = [0, 1].map(|s| w.sorties[s].took_off.unwrap());
        assert_eq!(second - first, delay);
    }

    #[test]
    fn a_plane_taxis_out_runs_down_the_runway_and_climbs_away() {
        // `airfields#takeoff-run`
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        w.tick();
        let u = w.sorties[0].plane.unwrap();
        // Out of the hangar, onto the runway's start, along it and up to
        // its height four lengths past its end.
        let legs: Vec<_> = w.sorties[0].legs.iter().map(|p| (p.to, p.height)).collect();
        let ends = [[17.5, 46.55], [20.0, 45.0], [24.8, 45.0], [44.0, 45.0]];
        for (i, (to, height)) in legs.iter().enumerate() {
            assert!(near(*to, ends[i]), "{i}: {to:?}");
            let want = if i < 3 { 1.0 } else { 17.0 };
            assert_eq!(*height, want);
        }
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        // Just past it, by what was left of the step.
        assert!(distance(w.units[u].position, [44.0, 45.0]) < 0.5);
        assert_eq!(w.flight_height(u), Some(17.0));
        assert_eq!(w.flight_scale(0), 1.0);
    }

    /// Where each piece of the path from the origin, pointed up the map at
    /// height 10 and speed 11, to `to` (pointed `heading`) ends, with a
    /// `turn_radius` of 8 at a top speed of 11.
    fn bends_to(
        to: [f32; 2],
        heading: Option<[f32; 2]>,
        direct: bool,
    ) -> Vec<([f32; 2], [f32; 2])> {
        let plan = Plan {
            to,
            heading,
            dive: 0.0,
            height: 10.0,
            speed: 11.0,
        };
        let lay = Lay {
            turns: Turns {
                radius: 8.0,
                speed_max: 11.0,
            },
            ground: &|_| 0.0,
            low: direct,
        };
        let path = Path::new([0.0, 0.0, 10.0], [0.0, 1.0, 0.0], 11.0, plan, &lay, 0.0);
        assert!(path.circling.is_none());
        (path.bends.iter())
            .map(|b| b.end())
            .map(|(at, way)| (flat(at), facing_of(way)))
            .collect()
    }

    fn ends_near(found: &[([f32; 2], [f32; 2])], want: &[([f32; 2], [f32; 2])]) -> bool {
        found.len() == want.len()
            && (found.iter().zip(want)).all(|((at, way), (to, w))| near(*at, *to) && near(*way, *w))
    }

    #[test]
    fn a_plane_flies_on_past_a_legs_point_for_the_rest_of_the_step() {
        // `airfields#leg-path`
        let level = Level {
            ground: 0.0,
            height: 10.0,
            radius: 8.0,
            top: 10.0,
        };
        let from = [0.0, 0.0, 10.0];
        let mut path = level.straight(from, [0.0, 1.0], 5.0, [0.0, 20.0], 5.0);
        // A tenth of a second past the point, it goes on at the leg's 5.
        let flown = path.fly(20.0 / 5.0 + 0.1);
        assert!(flown.done);
        assert!(near3(flown.at, [0.0, 20.5, 10.0]), "{:?}", flown.at);
    }

    /// A path of `bends`, each from its start to its end, at 10.
    fn path_of(bends: &[[[f32; 3]; 4]]) -> Path {
        let bends: Vec<Bend> = (bends.iter())
            .map(|&c| Bend::new(c, [1.0, 0.0, 0.0], [10.0, 10.0]))
            .collect();
        let end = flat(bends.last().unwrap().curve[3]);
        Path::of(Plan::level(end, None, 0.0, 10.0), bends, None)
    }

    #[test]
    fn a_plane_goes_along_a_piece_by_its_curve_not_its_length() {
        // `airfields#piece-progress`
        // Bunched at its start, the curve is slow to leave it: four
        // corrections short of the 5 it flies, t gets to 31/96.
        let mut path = path_of(&[[[0.0; 3], [0.0; 3], [0.0; 3], [30.0, 0.0, 0.0]]]);
        let flown = path.fly(0.5);
        assert!(!flown.done);
        assert!((path.t - 31.0 / 96.0).abs() < 1e-5, "{}", path.t);
        let x = 30.0 * path.t * path.t * path.t;
        assert!(near3(flown.at, [x, 0.0, 0.0]), "{:?}", flown.at);
        assert!(x < 1.1);
    }

    #[test]
    fn a_plane_carries_whats_left_of_a_step_onto_its_next_piece() {
        // `airfields#piece-progress`
        let straight = |a: f32, b: f32| {
            let p = |x: f32| [x, 0.0, 0.0];
            [p(a), p(a + (b - a) / 3.0), p(a + 2.0 * (b - a) / 3.0), p(b)]
        };
        let mut path = path_of(&[straight(0.0, 10.0), straight(10.0, 20.0)]);
        let flown = path.fly(1.5);
        assert_eq!(path.piece, 1);
        assert!((path.t - 0.5).abs() < 1e-4, "{}", path.t);
        assert!(near3(flown.at, [15.0, 0.0, 0.0]), "{:?}", flown.at);
    }

    #[test]
    fn a_pieces_length_is_measured_until_chord_and_thirds_agree() {
        // `airfields#piece-progress`
        let curve = [
            [0.0; 3],
            [0.0, 10.0, 0.0],
            [10.0, 10.0, 0.0],
            [10.0, 0.0, 0.0],
        ];
        let length = span_length(&curve, 0.0, 1.0, 0);
        // Finely sampled, it's about 20.0: each span measured is within
        // 0.1 of its line through its thirds.
        let fine: f32 = (1..=1000)
            .map(|i| {
                let t = |i: i32| i as f32 / 1000.0;
                length3(sub3(bezier(&curve, t(i)), bezier(&curve, t(i - 1))))
            })
            .sum();
        assert!((length - fine).abs() < 0.2, "{length} vs {fine}");
    }

    #[test]
    fn a_plane_turns_tighter_the_slower_it_flies() {
        // `airfields#turn-radius`
        let turns = Turns {
            radius: 8.0,
            speed_max: 11.0,
        };
        assert_eq!(turns.at(11.0), 8.0);
        assert_eq!(turns.at(5.5), 4.0);
    }

    #[test]
    fn a_path_is_made_a_piece_at_a_time() {
        // `airfields#leg-behind`
        // Straight ahead, in pieces no longer than 20.1.
        let found = bends_to([0.0, 50.0], None, false);
        let want = [([0.0, 25.0], [0.0, 1.0]), ([0.0, 50.0], [0.0, 1.0])];
        assert!(ends_near(&found, &want), "{found:?}");
        // Too near to turn onto, on its right: a quarter turn left first.
        let found = bends_to([1.0, 0.0], None, false);
        assert!(
            near(found[0].0, [-8.0, 8.0]) && near(found[0].1, [-1.0, 0.0]),
            "{found:?}"
        );
        assert!(near(found.last().unwrap().0, [1.0, 0.0]));
        // More than 60° off to its right: a quarter turn right first.
        let found = bends_to([50.0, 10.0], None, false);
        assert!(
            near(found[0].0, [8.0, 8.0]) && near(found[0].1, [1.0, 0.0]),
            "{found:?}"
        );
        // Behind it, asked to arrive pointed somewhere: a half turn round
        // to its side.
        let found = bends_to([30.0, -40.0], Some([0.0, -1.0]), false);
        assert!(
            near(found[1].0, [16.0, 0.0]) && near(found[1].1, [0.0, -1.0]),
            "{found:?}"
        );
        // Ahead but asked to arrive pointed 90° off: to a set-up point back
        // 2 radii from it and one across, on its side of the line.
        let found = bends_to([0.0, 100.0], Some([1.0, 0.0]), false);
        assert!(found.iter().any(|f| near(f.0, [-16.0, 92.0])), "{found:?}");
        let (at, way) = *found.last().unwrap();
        assert!(near(at, [0.0, 100.0]) && near(way, [1.0, 0.0]));
        // Drawn small near the ground, it goes in one piece whatever.
        let found = bends_to([30.0, -40.0], Some([0.0, -1.0]), true);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_plane_with_no_turn_radius_turns_where_it_is() {
        // `airfields#leg-behind`
        let plan = Plan {
            to: [0.0, -40.0],
            heading: Some([0.0, -1.0]),
            dive: 0.0,
            height: 10.0,
            speed: 11.0,
        };
        let lay = Lay {
            turns: Turns {
                radius: 0.0,
                speed_max: 11.0,
            },
            ground: &|_| 0.0,
            low: false,
        };
        let path = Path::new([0.0, 0.0, 10.0], [0.0, 1.0, 0.0], 11.0, plan, &lay, 0.0);
        assert!(path.circling.is_none());
        let (at, way) = path.bends.last().unwrap().end();
        assert!(near(flat(at), [0.0, -40.0]) && near(facing_of(way), [0.0, -1.0]));
    }

    #[test]
    fn with_no_path_a_plane_circles_right_and_decides_again() {
        // `airfields#circling`
        let plan = Plan {
            to: [0.0, 50.0],
            heading: None,
            dive: 0.0,
            height: 10.0,
            speed: 11.0,
        };
        let lay = Lay {
            turns: Turns {
                radius: 8.0,
                speed_max: 22.0,
            },
            ground: &|_| 0.0,
            low: false,
        };
        let path = Path::circle([0.0, 0.0, 12.0], [0.0, 1.0, 0.0], 11.0, plan, &lay, 100.0);
        let ends: Vec<_> = (path.bends.iter())
            .map(|b| b.end())
            .map(|(at, way)| (flat(at), facing_of(way)))
            .collect();
        let want = [
            ([8.0, 8.0], [1.0, 0.0]),
            ([16.0, 0.0], [0.0, -1.0]),
            ([8.0, -8.0], [-1.0, 0.0]),
            ([0.0, 0.0], [0.0, 1.0]),
        ];
        assert!(ends_near(&ends, &want), "{ends:?}");
        let heights = path.bends.iter().flat_map(|b| b.curve.map(|c| c[2]));
        assert!(heights.into_iter().all(|h| h == 12.0));
        assert!(!path.stale(100.0 + 1.9));
        assert!(path.stale(100.0 + 2.0));
    }

    #[test]
    fn a_pass_approaches_runs_in_climbs_out_and_turns() {
        // `airfields#strafers-and-bombers`, `airfields#attack-passes`,
        // `airfields#leg-path`
        let mut w = strafing();
        w.buildings[2].health = 1e6;
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        w.tick();
        assert!(matches!(w.sorties[0].leg, Leg::Approach(_)));
        run_until(&mut w, 60.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        // The run in starts right at the standoff, 1.75 times the guns'
        // 14, at its height.
        let u = w.sorties[0].plane.unwrap();
        let off = distance(w.units[u].position, [80.0, 50.0]);
        assert!((off - 24.5).abs() < 0.5, "{off}");
        assert!((w.sorties[0].height - 15.0).abs() < 0.5);
        assert!(w.flight_scale(0) < 1.0 || w.sorties[0].height >= 15.0);
        run_until(&mut w, 60.0, |w| {
            matches!(w.sorties[0].leg, Leg::ClimbOut(_))
        });
        let (facing, height) = (w.units[u].facing, w.sorties[0].height);
        assert!(height <= 7.6, "{height}");
        run_until(&mut w, 3.0, |w| matches!(w.sorties[0].leg, Leg::ClimbOn(_)));
        assert!(near(w.units[u].facing, facing));
        assert!((w.sorties[0].height - height).abs() < 0.01);
        run_until(&mut w, 4.0, |w| matches!(w.sorties[0].leg, Leg::Turn(_)));
        assert!(near(w.units[u].facing, facing));
        assert_eq!(w.sorties[0].height, 15.0);
    }

    #[test]
    fn a_run_in_that_gets_to_its_point_goes_straight_on_to_the_rising_part() {
        // `airfields#attack-passes`
        let mut w = strafing();
        w.buildings[2].health = 1e6;
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 60.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        // Just short of the target, high up and pointed at it, with its
        // run's point on it, so nothing else breaks it off.
        let u = w.sorties[0].plane.unwrap();
        let aim = [80.0, 50.0];
        let facing = w.units[u].facing;
        w.units[u].position = ahead(aim, facing, -0.25);
        let sortie = &mut w.sorties[0];
        let plan = Plan::level(aim, None, sortie.height, sortie.speed);
        (sortie.leg, sortie.path) = (Leg::Run(plan), None);
        w.tick();
        assert!(
            matches!(w.sorties[0].leg, Leg::ClimbOn(_)),
            "{:?}",
            w.sorties[0].leg
        );
    }

    #[test]
    fn a_run_in_is_laid_afresh_when_its_point_isnt_the_one_ahead_of_the_target() {
        // `saved-games#load-plane-reaimed`
        let mut w = strafing();
        w.buildings[2].health = 1e6;
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 60.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        w.tick();
        let kept = w.sorties[0].path.clone();
        w.tick();
        let Leg::Run(plan) = w.sorties[0].leg else {
            unreachable!()
        };
        // Aimed where the target is, it's kept.
        assert_eq!(plan.to, [80.0, 50.0]);
        assert_eq!(
            w.sorties[0].path.as_ref().map(|p| p.bends.clone()),
            kept.map(|p| p.bends)
        );
        // Aimed off it, as if the target had moved, it's laid again at it.
        let sortie = &mut w.sorties[0];
        let off = Plan {
            to: [80.0, 53.0],
            ..plan
        };
        sortie.leg = Leg::Run(off);
        sortie.path.as_mut().unwrap().plan = off;
        let before = sortie.path.as_ref().unwrap().bends.clone();
        w.tick();
        let Leg::Run(plan) = w.sorties[0].leg else {
            unreachable!()
        };
        assert_eq!(plan.to, [80.0, 50.0]);
        let path = w.sorties[0].path.as_ref().unwrap();
        assert_ne!(path.bends, before);
        assert_eq!(path.plan, plan);
    }

    #[test]
    fn the_first_turn_away_goes_to_the_left_and_the_next_to_the_right() {
        // `airfields#attack-passes`
        let mut w = strafing();
        w.buildings[2].health = 1e6;
        w.apply(1, on_house()).unwrap();
        let aim = [80.0, 50.0];
        for side in [1.0, -1.0] {
            assert_eq!(w.sorties[0].side, side);
            run_until(&mut w, 60.0, |w| {
                matches!(w.sorties[0].leg, Leg::ClimbOn(_))
            });
            run_until(&mut w, 60.0, |w| matches!(w.sorties[0].leg, Leg::Turn(_)));
            let Leg::Turn(plan) = w.sorties[0].leg else {
                unreachable!()
            };
            // The line from the plane to the target, turned 45°
            // counter-clockwise for the left.
            let u = w.sorties[0].plane.unwrap();
            let towards = crate::heading(w.units[u].position, aim).unwrap();
            let turned = rotated(towards, side * FRAC_PI_4);
            let want = ahead(aim, turned, -24.5);
            assert!(distance(plan.to, want) < 0.01, "{:?} {want:?}", plan.to);
            assert_eq!(w.sorties[0].side, -side);
        }
    }

    #[test]
    fn a_plane_that_makes_passes_sent_at_a_place_goes_straight_home() {
        // `airfields#attack-passes`, `airfields#place-target`
        let mut w = strafing();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Home);
        assert_eq!(w.sorties[0].mana, 20.0);
    }

    /// Laying out on flat ground, turning in 8 at a top speed of 10.
    fn flat_lay(low: bool) -> Lay<'static> {
        Lay {
            turns: Turns {
                radius: 8.0,
                speed_max: 10.0,
            },
            ground: &|_| 0.0,
            low,
        }
    }

    fn near3(a: [f32; 3], b: [f32; 3]) -> bool {
        length3(sub3(a, b)) < 0.01
    }

    #[test]
    fn a_piece_is_a_curve_whose_handles_follow_the_ways_in_and_out() {
        // `airfields#piece-curve`
        let lay = flat_lay(false);
        // Square on: f is 0.44, the start handle halved for the point
        // lying across its heading, the end handle in full.
        let bend = lay.curve(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            10.0,
            [0.0, 30.0, 0.0],
            Some([0.0, 1.0, 0.0]),
            10.0,
        );
        let want = [
            [0.0; 3],
            [6.6, 0.0, 0.0],
            [0.0, 16.8, 0.0],
            [0.0, 30.0, 0.0],
        ];
        assert!(
            (bend.curve.iter().zip(want)).all(|(&c, w)| near3(c, w)),
            "{bend:?}"
        );
        // A climb from level to level, straight on, rises in an S.
        let climb = lay.curve(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            10.0,
            [30.0, 0.0, 15.0],
            Some([1.0, 0.0, 0.0]),
            10.0,
        );
        let pitch = |t: f32| climb.at(t).1[2];
        assert!(pitch(0.0).abs() < 1e-4 && pitch(1.0).abs() < 1e-4);
        assert!(pitch(0.5) > pitch(0.25) && pitch(0.25) > 0.0);
        // Asked no way, it arrives pointed from the end handle.
        let free = lay.curve(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            10.0,
            [20.0, 20.0, 0.0],
            None,
            10.0,
        );
        let way = unit3(sub3(free.curve[3], free.curve[2])).unwrap();
        assert!(near3(free.way, way));
    }

    #[test]
    fn a_piece_ends_within_a_band_of_the_legs_height() {
        // `airfields#height-band`
        let lay = flat_lay(false);
        assert_eq!(lay.end_height([0.0; 2], 20.0, 10.0), 12.5);
        assert_eq!(lay.end_height([0.0; 2], 5.0, 10.0), 5.0);
        assert_eq!(lay.end_height([0.0; 2], 1.0, 10.0), 2.5);
        // Near the ground it goes right to it.
        assert_eq!(flat_lay(true).end_height([0.0; 2], 20.0, 10.0), 10.0);
    }

    #[test]
    fn a_long_piece_is_flown_as_shorter_ones() {
        // `airfields#long-pieces`
        let from = ([0.0, 0.0, 10.0], [0.0, 1.0, 0.0], 5.0);
        let mut bends = Vec::new();
        flat_lay(false).lay(&mut bends, from, [0.0, 50.0], None, [10.0, 10.0]);
        assert_eq!(bends.len(), 2);
        assert!(bends.iter().all(|b| (b.length - 25.0).abs() < 0.1));
        // The first carries the change of speed.
        assert_eq!((bends[0].speed, bends[1].speed), ([5.0, 10.0], [10.0; 2]));
        // Near the ground it's one.
        let mut bends = Vec::new();
        flat_lay(true).lay(&mut bends, from, [0.0, 50.0], None, [10.0, 10.0]);
        assert_eq!(bends.len(), 1);
    }

    #[test]
    fn a_planes_nose_follows_its_path_up_and_down() {
        // `airfields#plane-attitude`
        let mut w = field();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        // Nosing up as it climbs away, level again at the top.
        run_until(&mut w, 20.0, |w| w.sorties[0].attitude.nose()[2] > 0.2);
        assert_eq!(w.sorties[0].stage, Stage::TakingOff);
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        assert!(w.sorties[0].attitude.nose()[2].abs() < 0.02);
        // Nose down on a fighter's run in, the last tick's nose kept
        // beside it.
        let mut w = strafing();
        w.buildings[2].health = 1e6;
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 60.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        run_until(&mut w, 2.0, |w| w.sorties[0].attitude.nose()[2] < -0.3);
        // Stepped by the curve's parameter, a tick can cover more of a
        // tight start than its share of the length.
        let [before, now] = w.sorties[0].attitude.nose;
        assert!(
            before != now && length3(sub3(before, now)) < 0.2,
            "{before:?} {now:?}"
        );
    }

    #[test]
    fn a_bomber_flies_level_over_its_target_dropping_a_stick_each_time() {
        // `airfields#bomber-runs`, `airfields#bomb-drop`,
        // `airfields#bomber-sticks`, `airfields#bomb-load`,
        // `airfields#attack-then-home`
        let mut w = field();
        w.buildings[2].health = 1e6;
        let mut bomber = w.rules.raisable[&Id::from("bomber")].clone();
        let fighter = bomber.members[0].fighter.as_mut().unwrap();
        fighter.weapons = vec![bomb(); 4];
        w.rules.raisable.insert(Id::from("bomber"), bomber);
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        let u = w.sorties[0].plane.unwrap();
        // The tick of each drop and how far short of the house it was.
        let mut drops = Vec::new();
        while w.sorties[0].stage == Stage::Out {
            let mana = w.sorties[0].mana;
            w.tick();
            // It never comes down.
            assert!((w.sorties[0].height - 17.0).abs() < 0.5);
            assert!(matches!(w.sorties[0].leg, Leg::Over(_)));
            if w.sorties[0].mana < mana {
                drops.push((w.time, distance(w.units[u].position, [80.0, 50.0])));
            }
            assert!(w.time < 300.0, "never came home");
        }
        assert_eq!(drops.len(), 12, "{drops:?}");
        // Four on four ticks in a row, as the house comes within reach.
        for stick in drops.chunks(4) {
            assert_eq!(stick[3].0 - stick[0].0, 3.0 * crate::TICK, "{drops:?}");
            assert!(stick[0].1 > 12.0 && stick[0].1 < 20.0, "{drops:?}");
        }
        // Each stick five seconds or more after the last, and it went home
        // with the last.
        assert!(drops.windows(5).all(|d| d[4].0 - d[0].0 >= 5.0));
        assert!(w.time - drops[11].0 < 0.2, "{drops:?}");
    }

    #[test]
    fn a_target_destroyed_mid_pass_sends_it_home_as_the_turn_away_begins() {
        // `airfields#attack-then-home`, `airfields#attack-passes`
        let mut w = strafing();
        w.buildings[2].health = 1e6;
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 120.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        w.buildings[2].state = State::Destroyed(w.time);
        let mana = w.sorties[0].mana;
        // It breaks off into the rising part of the climb out, dropping
        // nothing more.
        w.tick();
        assert!(matches!(w.sorties[0].leg, Leg::ClimbOn(_)));
        run_until(&mut w, 20.0, |w| w.sorties[0].stage != Stage::Out);
        assert_eq!(w.sorties[0].stage, Stage::Home);
        assert!(matches!(w.sorties[0].leg, Leg::Turn(_)));
        assert_eq!(w.sorties[0].mana, mana);
    }

    #[test]
    fn a_plane_after_a_plane_in_the_air_chases_it_at_its_height() {
        // `airfields#air-target-chase`
        let mut w = field();
        let airfield = w.rules.airfields.get_mut(&Id::from("airfield")).unwrap();
        airfield.groups[0].templates = vec![Id::from("fighter")];
        let r = w
            .raise(&Id::from("bomber"), 2, [60.0, 50.0], [0.0, 1.0])
            .unwrap();
        let enemy = w.organizations[r].units[0];
        w.units[enemy].aloft = true;
        w.apply(1, attack(Some(Piece::Organization(r)), [60.0, 50.0]))
            .unwrap();
        run_until(&mut w, 30.0, |w| w.units[enemy].health < 300.0);
        // No passes: still on its first leg, at the bomber's height.
        assert_eq!(w.sorties[0].leg, Leg::Start);
        assert!((w.sorties[0].height - 17.0).abs() < 0.01);
    }

    #[test]
    fn a_bomber_uses_the_bomb_combat_would_choose() {
        // `airfields#bomb-drop`: by score, not by priority alone.
        let mut w = field();
        let mut heavy = bomb();
        heavy.choice.priority = 2.0;
        let mut light = bomb();
        (light.choice.priority, light.choice.bonus.use_now) = (1.0, 100.0);
        let bomber = w.rules.raisable.get_mut(&Id::from("bomber")).unwrap();
        bomber.members[0].fighter.as_mut().unwrap().weapons = vec![heavy, light];
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 60.0, |w| {
            w.sorties[0].plane.is_some() && w.sorties[0].mana < 60.0
        });
        let u = w.sorties[0].plane.unwrap();
        let fired = &w.units[u].fired_ago;
        assert!(fired[0].is_infinite() && fired[1].is_finite(), "{fired:?}");
    }

    #[test]
    fn an_escort_joins_an_attack_out_once_its_ready_or_switched_on() {
        // `airfields#escort-group`
        let mut w = field();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run(&mut w, 3.0);
        assert_eq!(w.sorties.len(), 1);
        w.apply(1, escort(true)).unwrap();
        w.tick();
        let escorts: Vec<_> = (w.sorties.iter())
            .filter(|s| matches!(s.job, Job::Escort { .. }))
            .map(|s| s.wave)
            .collect();
        assert_eq!(escorts, [w.sorties[0].wave; 2]);
        // Not ready when ordered, it goes out once it is.
        let mut w = field();
        w.apply(1, escort(true)).unwrap();
        for berth in &mut w.buildings[FIELD].airbase.hangar[2..] {
            berth.health = 0.9;
        }
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        assert_eq!(w.sorties.len(), 1);
        run_until(&mut w, 5.0, |w| w.sorties.len() > 1);
        assert!(w.sorties[1..].iter().all(|s| s.wave == w.sorties[0].wave));
        // One escort an attack: no more go once it has one.
        let n = w.sorties.len();
        run(&mut w, 5.0);
        assert_eq!(w.sorties.len(), n);
    }

    #[test]
    fn an_escort_attacks_an_enemy_that_hits_its_regiment_through_and_stays_out() {
        // `airfields#escort-retaliation`
        let mut w = field();
        w.apply(1, escort(true)).unwrap();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run(&mut w, 6.0);
        let mut o = truck();
        (o.template, o.unpacks, o.primary) = ("pair".into(), None, None);
        let mut second = o.members[0].clone();
        second.id = 1;
        o.members.push(second);
        o.formations[0].offsets = vec![[0.0, 0.0], [0.0, 10.0]];
        w.rules.raisable.insert(Id::from("pair"), o);
        let r = w
            .raise(&Id::from("pair"), 2, [60.0, 60.0], [0.0, 1.0])
            .unwrap();
        let (first, other) = (w.organizations[r].units[0], w.organizations[r].units[1]);
        let bomber = w.sorties[0].plane.unwrap();
        // Only an enemy's hit counts.
        w.units[bomber].struck = Some(struck(1, Some(Target::Unit(first)), 0.0));
        w.tick();
        assert_eq!(w.sorties[1].job, Job::Escort { after: None });
        let hit = struck(2, Some(Target::Unit(first)), w.time);
        w.units[bomber].struck = Some(hit);
        w.tick();
        let after = Job::Escort {
            after: Some(Piece::Organization(r)),
        };
        assert_eq!(w.sorties[1].job, after);
        // Its weapons spent, it stays with the attack.
        w.sorties[1].mana = 0.0;
        // As an attack on the regiment: the next nearest once one dies.
        w.units[first].die(w.time);
        w.tick();
        assert_eq!(w.sorties[1].target, Some(Target::Unit(other)));
        assert_eq!(w.sorties[1].stage, Stage::Out);
    }

    #[test]
    fn air_recon_costs_flies_to_the_place_and_straight_home() {
        // `airfields#air-recon-cost`, `airfields#recon-group`,
        // `airfields#recon-flight`
        let recon = |at| Command::AirRecon { base: BASE, at };
        let mut w = field();
        w.set_stockpile(1, 20.0);
        w.take_notices();
        assert_eq!(w.apply(1, recon([90.0, 90.0])), Ok(()));
        let told = Notice::AirUnaffordable {
            player: 1,
            base: BASE,
            job: AirJob::Recon,
            cost: 25.0,
        };
        assert_eq!(w.take_notices(), [told]);
        assert!(w.sorties.is_empty());
        // Too few ready: nothing, and nothing paid.
        let mut w = field();
        for berth in &mut w.buildings[FIELD].airbase.hangar[2..] {
            berth.health = 0.5;
        }
        assert_eq!(w.apply(1, recon([90.0, 90.0])), Err(Refused::Unable));
        assert_eq!(w.stockpile(1), 500.0);
        let mut w = field();
        w.apply(1, recon([90.0, 90.0])).unwrap();
        assert_eq!(w.stockpile(1), 475.0);
        assert_eq!(w.sorties.len(), 1);
        assert_eq!(w.sorties[0].template, Id::from("fighter"));
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::Home);
        let u = w.sorties[0].plane.unwrap();
        assert!(distance(w.units[u].position, [90.0, 90.0]) < 1.0);
        run_until(&mut w, 60.0, |w| w.sorties[0].stage.over());
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
    }

    /// Moves the unit at `u` to `to` as a step would, and has the
    /// airfield look for intruders.
    fn step(w: &mut World, u: usize, to: [f32; 2]) {
        let unit = &mut w.units[u];
        (unit.previous, unit.position) = (unit.position, to);
        w.watch_for_intruders(BASE);
    }

    #[test]
    fn an_airfield_notices_what_comes_into_its_guard_zone_and_forgets_it_out_of_range() {
        // `airfields#guard-range`, `airfields#guard-operational-range`
        let mut w = field();
        // What's there as the zone's laid comes in with it.
        let there = intruder(&mut w, [20.0, 70.0]);
        w.watch_for_intruders(BASE);
        assert_eq!(
            w.buildings[FIELD].airbase.intruders,
            [Piece::Organization(there)]
        );
        let mut w = field();
        w.watch_for_intruders(BASE);
        let r = intruder(&mut w, [20.0, 85.0]);
        let u = w.organizations[r].units[0];
        // Standing inside isn't coming in; stepping onto another tile is.
        step(&mut w, u, [20.0, 72.0]);
        w.buildings[FIELD].airbase.intruders.clear();
        w.watch_for_intruders(BASE);
        assert!(w.buildings[FIELD].airbase.intruders.is_empty());
        step(&mut w, u, [20.0, 75.0]);
        assert_eq!(
            w.buildings[FIELD].airbase.intruders,
            [Piece::Organization(r)]
        );
        // Kept short of 48 from the airfield, forgotten at it.
        step(&mut w, u, [20.0, 97.5]);
        assert_eq!(
            w.buildings[FIELD].airbase.intruders,
            [Piece::Organization(r)]
        );
        step(&mut w, u, [20.0, 98.5]);
        assert!(w.buildings[FIELD].airbase.intruders.is_empty());
        // Beyond the zone, coming nearer isn't coming in.
        step(&mut w, u, [20.0, 90.0]);
        assert!(w.buildings[FIELD].airbase.intruders.is_empty());
    }

    #[test]
    fn what_turns_enemy_in_the_guard_zone_comes_into_it() {
        // `airfields#guard-range`, `objects#entering-zone`
        let mut w = field();
        let r = intruder(&mut w, [20.0, 72.0]);
        w.organizations[r].owner = 1;
        w.watch_for_intruders(BASE);
        assert!(w.buildings[FIELD].airbase.intruders.is_empty());
        w.organizations[r].owner = 2;
        w.watch_for_intruders(BASE);
        assert_eq!(
            w.buildings[FIELD].airbase.intruders,
            [Piece::Organization(r)]
        );
    }

    #[test]
    fn a_captured_airfield_doesnt_notice_what_stands_in_its_zone() {
        // `airfields#guard-range`, `objects#entering-zone`
        let mut w = field();
        let r = intruder(&mut w, [20.0, 72.0]);
        w.organizations[r].owner = 1;
        w.watch_for_intruders(BASE);
        w.buildings[FIELD].owner = 2;
        w.watch_for_intruders(BASE);
        assert!(w.buildings[FIELD].airbase.intruders.is_empty());
    }

    #[test]
    fn a_disabled_airfield_works_as_ever() {
        // `airfields#airfield-disabled`, `airfields#defender-targets`
        let mut w = field();
        w.buildings[FIELD].state = State::Disabled;
        w.apply(1, on_house()).unwrap();
        assert!(matches!(w.sorties[0].job, Job::Attack(_)));
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::TakingOff);
        let mut w = field();
        w.buildings[FIELD].state = State::Disabled;
        w.buildings[FIELD].airbase.hangar[0].health = 0.5;
        run(&mut w, 1.0);
        assert!(w.buildings[FIELD].airbase.hangar[0].health > 0.5);
        let mut w = field();
        let r = intruder(&mut w, [30.0, 70.0]);
        let u = w.organizations[r].units[0];
        run_until(&mut w, 30.0, |w| w.units[u].health < 100.0);
        w.buildings[FIELD].state = State::Disabled;
        run(&mut w, 1.0);
        assert_eq!(
            w.buildings[FIELD].airbase.intruders,
            [Piece::Organization(r)]
        );
        assert!(w.sorties.iter().any(|s| s.stage == Stage::Out));
    }

    #[test]
    fn every_ready_defender_goes_out_free_after_the_nearest_intruder_and_home_once_its_gone() {
        // `airfields#defensive-group`, `airfields#defender-targets`
        let mut w = field();
        let r = intruder(&mut w, [30.0, 70.0]);
        w.tick();
        assert!(w.stockpile(1) >= 500.0);
        let defenders: Vec<_> = (w.sorties.iter())
            .filter(|s| matches!(s.job, Job::Defend { .. }))
            .map(|s| s.template.as_str())
            .collect();
        assert_eq!(defenders, ["fighter", "fighter"]);
        let u = w.organizations[r].units[0];
        run_until(&mut w, 30.0, |w| w.units[u].health < 100.0);
        assert_eq!(
            w.sorties[0].job,
            Job::Defend {
                on: Some(Piece::Organization(r))
            }
        );
        w.units[u].die(w.time);
        // Any mid-pass finish it first.
        run_until(&mut w, 60.0, |w| {
            w.sorties.iter().all(|s| s.stage == Stage::Home)
        });
        assert!(w.sorties.iter().all(|s| !s.circling));
    }

    #[test]
    fn a_plane_flying_home_dies_at_once_when_its_airfield_is_destroyed() {
        // `airfields#airfield-destroyed`
        let mut w = field();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        w.head_home(0);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Home);
        let u = w.sorties[0].plane.unwrap();
        assert!(w.units[u].alive());
        w.buildings[FIELD].state = State::Destroyed(w.time);
        w.tick();
        assert!(!w.units[u].alive());
    }

    #[test]
    fn a_plane_comes_down_onto_the_runway_to_land() {
        // `airfields#landing-touchdown`
        let mut w = field();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run(&mut w, 3.0);
        w.head_home(0);
        let mut lowest = f32::MAX;
        while !w.sorties[0].stage.over() {
            w.tick();
            lowest = lowest.min(w.sorties[0].height);
        }
        assert!(lowest < 2.0, "{lowest}");
    }

    #[test]
    fn a_runway_passes_over_a_plane_that_dies_waiting_and_without_a_delay_launches_nothing() {
        // `airfields#runway-takeoff`
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        w.apply(1, on_house()).unwrap();
        w.apply(1, escort(true)).unwrap();
        w.tick();
        let second = w.sorties[1].plane.unwrap();
        w.units[second].die(w.time);
        run_until(&mut w, 2.0, |w| w.sorties[2].stage == Stage::TakingOff);
        let delay = 1.0;
        let took = |s: usize| w.sorties[s].took_off.unwrap();
        assert_eq!(took(2) - took(0), delay);
        let mut w = field();
        let airfield = w.rules.airfields.get_mut(&Id::from("airfield")).unwrap();
        airfield.runway.as_mut().unwrap().delay = 0.0;
        w.apply(1, on_house()).unwrap();
        run(&mut w, 5.0);
        assert_eq!(w.sorties[0].stage, Stage::Waiting);
    }

    #[test]
    fn a_plane_waiting_when_its_airfield_goes_dies_there() {
        // `airfields#airfield-destroyed`
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        w.apply(1, on_house()).unwrap();
        w.tick();
        let u = w.sorties[1].plane.unwrap();
        // Disabled, it's still there to wait at.
        w.buildings[FIELD].state = State::Disabled;
        w.tick();
        assert!(w.units[u].alive());
        w.buildings[FIELD].state = State::Destroyed(w.time);
        w.tick();
        assert!(!w.units[u].alive());
    }

    #[test]
    fn an_attack_gets_one_escort_even_once_its_shot_down() {
        // `airfields#escort-once`
        let mut w = field();
        w.apply(1, escort(true)).unwrap();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| {
            w.sorties.iter().all(|s| s.stage == Stage::Out)
        });
        for s in 1..3 {
            let u = w.sorties[s].plane.unwrap();
            w.units[u].die(w.time);
        }
        w.tick();
        for berth in &mut w.buildings[FIELD].airbase.hangar[2..] {
            berth.health = 1.0;
        }
        run(&mut w, 1.0);
        assert_eq!(w.sorties.len(), 3);
        // Switched off and on again, a new one goes.
        w.apply(1, escort(false)).unwrap();
        w.apply(1, escort(true)).unwrap();
        w.tick();
        let escorts = (w.sorties.iter())
            .filter(|s| s.wave == w.sorties[0].wave && matches!(s.job, Job::Escort { .. }))
            .map(|s| s.berth);
        assert_eq!(escorts.collect::<Vec<_>>(), [2, 3]);
        assert_eq!(w.sorties.len(), 5);
    }

    #[test]
    fn a_defender_out_of_shots_finishes_its_pass_and_comes_home() {
        // `airfields#defender-out-of-shots`
        let mut w = field();
        let r = intruder(&mut w, [30.0, 70.0]);
        let v = w.organizations[r].units[0];
        w.units[v].health = 1e6;
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run_until(&mut w, 20.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        w.sorties[0].mana = 0.0;
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Out);
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::Home);
        assert!(matches!(w.sorties[0].leg, Leg::Run(_)));
        assert!(w.buildings[FIELD].airbase.intruders == [Piece::Organization(r)]);
    }

    /// Player 2's house at `at`, an enemy building for defenders, by its
    /// index in [`World::buildings`].
    fn enemy_house(w: &mut World, at: [f32; 2]) -> usize {
        w.add_buildings(&[building(8, 2, at)]);
        w.buildings.len() - 1
    }

    /// Player 2's plane in the air at `at`, an intruder for defenders.
    fn enemy_plane(w: &mut World, at: [f32; 2]) -> usize {
        let r = w.raise(&Id::from("fighter"), 2, at, [0.0, 1.0]).unwrap();
        let v = w.organizations[r].units[0];
        w.units[v].aloft = true;
        r
    }

    fn defending(w: &World, s: usize) -> Option<Piece> {
        match w.sorties[s].job {
            Job::Defend { on } => on,
            _ => None,
        }
    }

    #[test]
    fn a_defender_losing_its_intruder_on_its_approach_goes_for_the_nearest_at_once() {
        // `airfields#defender-targets`
        let mut w = field();
        let near = intruder(&mut w, [30.0, 70.0]);
        let far = intruder(&mut w, [10.0, 75.0]);
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run_until(&mut w, 5.0, |w| {
            matches!(w.sorties[0].leg, Leg::Approach(_))
        });
        assert_eq!(defending(&w, 0), Some(Piece::Organization(near)));
        let v = w.organizations[near].units[0];
        w.units[v].die(w.time);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Out);
        assert_eq!(defending(&w, 0), Some(Piece::Organization(far)));
        let Leg::Approach(p) = w.sorties[0].leg else {
            panic!("{:?}", w.sorties[0].leg)
        };
        // Its approach is now to the new one.
        let to_far = distance(p.to, w.units[w.organizations[far].units[0]].position);
        assert!((to_far - STANDOFF * 14.0).abs() < 1.0, "{to_far}");
    }

    #[test]
    fn a_defender_chasing_a_plane_goes_for_the_nearest_once_its_down_and_home_with_none() {
        // `airfields#defender-targets`, `airfields#air-target-chase`,
        // `airfields#attack-then-home`
        let mut w = field();
        let plane = enemy_plane(&mut w, [30.0, 70.0]);
        let ground = intruder(&mut w, [5.0, 65.0]);
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run(&mut w, 1.0);
        assert_eq!(defending(&w, 0), Some(Piece::Organization(plane)));
        let v = w.organizations[plane].units[0];
        w.units[v].die(w.time);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Out);
        assert_eq!(defending(&w, 0), Some(Piece::Organization(ground)));
        // With nothing else to go after, it heads home at once.
        let mut w = field();
        let plane = enemy_plane(&mut w, [30.0, 70.0]);
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run(&mut w, 1.0);
        let v = w.organizations[plane].units[0];
        w.units[v].die(w.time);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Home);
    }

    #[test]
    fn a_defender_whose_intruder_dies_mid_pass_finishes_it_holding_fire_then_picks_again() {
        // `airfields#defender-targets`, `airfields#attack-then-home`
        let mut w = field();
        let house = enemy_house(&mut w, [32.0, 62.0]);
        w.buildings[house].health = 1e6;
        let other = intruder(&mut w, [5.0, 65.0]);
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        w.tick();
        assert_eq!(defending(&w, 0), Some(Piece::Building(house)));
        run_until(&mut w, 30.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        w.buildings[house].state = State::Destroyed(w.time);
        w.tick();
        assert_eq!(defending(&w, 0), Some(Piece::Building(house)));
        assert!(w.sorties[0].cease);
        let mana = w.sorties[0].mana;
        run_until(&mut w, 30.0, |w| matches!(w.sorties[0].leg, Leg::Turn(_)));
        assert_eq!(w.sorties[0].mana, mana);
        assert_eq!(defending(&w, 0), Some(Piece::Building(house)));
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Out);
        assert_eq!(defending(&w, 0), Some(Piece::Organization(other)));
        assert!(!w.sorties[0].cease && !w.sorties[0].lost);
    }

    /// A defender out after a tough house of player 2's at 32,62, with a
    /// truck at 5,65 also intruding, on its run in at the house: the world,
    /// the house and the truck's regiment.
    pub(crate) fn running_in_at_a_house() -> (World, usize, usize) {
        let mut w = field();
        let house = enemy_house(&mut w, [32.0, 62.0]);
        w.buildings[house].health = 1e6;
        let other = intruder(&mut w, [5.0, 65.0]);
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run_until(&mut w, 30.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        assert_eq!(defending(&w, 0), Some(Piece::Building(house)));
        (w, house, other)
    }

    /// Ticks `w` for `seconds`, asserting sortie 0 circles all the while,
    /// near where it started, firing nothing.
    fn circles_on(w: &mut World, seconds: f32) {
        let u = w.sorties[0].plane.unwrap();
        let (at, mana) = (w.units[u].position, w.sorties[0].mana);
        for _ in 0..crate::testing::steps_in(seconds) {
            w.tick();
            assert_eq!(w.sorties[0].stage, Stage::Out);
            assert!(w.sorties[0].circling);
            assert!(distance(at, w.units[u].position) < 20.0);
        }
        assert_eq!(w.sorties[0].mana, mana);
    }

    #[test]
    fn a_defender_whose_intruder_is_sold_mid_pass_circles_until_its_airfield_goes() {
        // `airfields#defender-circles`, `airfields#circling`
        let (mut w, house, other) = running_in_at_a_house();
        w.buildings[house].state = State::Sold(w.time);
        w.tick();
        assert!(w.sorties[0].circling);
        // Other intruders, being out of shots, the airfield captured or
        // packed: none of them ends it.
        assert!(w.buildings[FIELD].airbase.intruders == [Piece::Organization(other)]);
        circles_on(&mut w, 20.0);
        w.sorties[0].mana = 0.0;
        w.buildings[FIELD].owner = 3;
        circles_on(&mut w, 2.0);
        let truck = w
            .raise(&Id::from("truck"), 3, [20.0, 50.0], [0.0, 1.0])
            .unwrap();
        w.buildings[FIELD].state = State::Packed(w.time, truck);
        circles_on(&mut w, 5.0);
        // With the truck gone it comes home, which with no runway is
        // dying where it is.
        let u = w.sorties[0].plane.unwrap();
        let t = w.organizations[truck].units[0];
        w.units[t].die(w.time);
        run(&mut w, 0.5);
        assert!(!w.units[u].alive());
    }

    #[test]
    fn a_defender_whose_intruder_is_disbanded_mid_pass_circles_even_once_forgotten() {
        // `airfields#defender-circles`, `airfields#defender-targets`
        let mut w = field();
        let r = intruder(&mut w, [30.0, 70.0]);
        let v = w.organizations[r].units[0];
        w.units[v].health = 1e6;
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run_until(&mut w, 30.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        let airfield = w.rules.airfields.get_mut(&Id::from("airfield")).unwrap();
        airfield.guard_operational_range = 0.0;
        w.tick();
        assert!(w.sorties[0].lost && !w.sorties[0].circling);
        w.disband(r);
        w.tick();
        circles_on(&mut w, 10.0);
        // Its airfield destroyed, it comes home, and so dies.
        let u = w.sorties[0].plane.unwrap();
        w.buildings[FIELD].state = State::Destroyed(w.time);
        run(&mut w, 0.5);
        assert!(!w.units[u].alive());
    }

    #[test]
    fn a_defender_whose_intruder_is_killed_mid_pass_or_out_of_shots_doesnt_circle() {
        // `airfields#defender-circles`
        let mut w = field();
        let r = intruder(&mut w, [30.0, 70.0]);
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run_until(&mut w, 30.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        let v = w.organizations[r].units[0];
        w.units[v].die(w.time);
        w.tick();
        assert!(w.sorties[0].cease && !w.sorties[0].circling);
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::Home);
        // Out of shots it has given its intruder up.
        let (mut w, house, _) = running_in_at_a_house();
        w.sorties[0].mana = 0.0;
        w.buildings[house].state = State::Sold(w.time);
        w.tick();
        assert!(!w.sorties[0].circling);
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::Home);
    }

    #[test]
    fn a_defender_goes_on_against_the_truck_its_intruder_packs_into() {
        // `airfields#defender-circles`
        let (mut w, house, _) = running_in_at_a_house();
        let truck = intruder(&mut w, [32.0, 62.0]);
        w.buildings[house].state = State::Packed(w.time, truck);
        w.tick();
        assert!(!w.sorties[0].circling && !w.sorties[0].cease);
        assert_eq!(defending(&w, 0), Some(Piece::Organization(truck)));
        let t = w.organizations[truck].units[0];
        assert_eq!(w.sorties[0].target, Some(Target::Unit(t)));
        assert!(
            w.buildings[FIELD]
                .airbase
                .intruders
                .contains(&Piece::Organization(truck))
        );
    }

    #[test]
    fn a_defender_of_a_packed_airfield_fights_on_then_comes_home_as_it_would_pick_again() {
        // `airfields#defenders-airfield-changes`
        let mut w = field();
        let r = intruder(&mut w, [30.0, 70.0]);
        let v = w.organizations[r].units[0];
        w.units[v].health = 1e6;
        intruder(&mut w, [5.0, 65.0]);
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run_until(&mut w, 30.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        let u = w.sorties[0].plane.unwrap();
        let truck = w
            .raise(&Id::from("truck"), 1, [20.0, 50.0], [0.0, 1.0])
            .unwrap();
        w.buildings[FIELD].state = State::Packed(w.time, truck);
        run(&mut w, 2.0);
        assert!(w.units[u].alive());
        assert_eq!(defending(&w, 0), Some(Piece::Organization(r)));
        assert_eq!(w.sorties[0].target, Some(Target::Unit(v)));
        // Losing it mid-pass, it finishes the pass, then dies coming home.
        w.units[v].die(w.time);
        w.tick();
        assert!(w.units[u].alive() && w.sorties[0].cease);
        run_until(&mut w, 40.0, |w| !w.units[u].alive());
        assert!(!matches!(w.sorties[0].leg, Leg::Run(_) | Leg::ClimbOut(_)));
    }

    #[test]
    fn a_defender_whose_intruder_is_forgotten_mid_pass_fires_on_then_comes_home() {
        // `airfields#defender-targets`, `airfields#guard-operational-range`
        let mut w = field();
        let r = intruder(&mut w, [30.0, 70.0]);
        let v = w.organizations[r].units[0];
        w.units[v].health = 1e6;
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run_until(&mut w, 30.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        let airfield = w.rules.airfields.get_mut(&Id::from("airfield")).unwrap();
        airfield.guard_operational_range = 0.0;
        w.tick();
        assert!(w.buildings[FIELD].airbase.intruders.is_empty());
        assert_eq!(w.sorties[0].stage, Stage::Out);
        assert_eq!(w.sorties[0].target, Some(Target::Unit(v)));
        assert!(!w.sorties[0].cease);
        let mana = w.sorties[0].mana;
        run_until(&mut w, 30.0, |w| matches!(w.sorties[0].leg, Leg::Turn(_)));
        assert!(w.sorties[0].mana < mana);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Home);
    }

    #[test]
    fn defenders_of_an_airfield_packed_up_come_home_and_die_with_no_runway() {
        // `airfields#defenders-airfield-changes`, `airfields#airfield-packed`
        let mut w = field();
        intruder(&mut w, [30.0, 70.0]);
        w.tick();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        let u = w.sorties[0].plane.unwrap();
        let truck = w
            .raise(&Id::from("truck"), 1, [20.0, 50.0], [0.0, 1.0])
            .unwrap();
        w.buildings[FIELD].state = State::Packed(w.time, truck);
        w.tick();
        assert!(w.buildings[FIELD].airbase.intruders.is_empty());
        assert!(!w.units[u].alive());
    }

    #[test]
    fn a_plane_comes_in_beyond_the_runway_lands_along_it_and_taxis_to_the_hangar() {
        // `airfields#landing-approach`, `airfields#landing-touchdown`,
        // `airfields#legs-fixed-on-map`
        let mut w = field();
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        run(&mut w, 3.0);
        w.head_home(0);
        w.tick();
        let legs = |w: &World| -> Vec<_> {
            (w.sorties[0].legs.iter())
                .map(|p| (p.to, p.height, p.heading))
                .collect()
        };
        // First out beyond the runway, pointed back along it.
        let approach = legs(&w);
        assert_eq!(approach.len(), 1);
        let (to, height, heading) = approach[0];
        assert!(near(to, [39.2, 45.0]) && height == 17.0);
        assert!(near(heading.unwrap(), [-1.0, 0.0]));
        // Drawn full size on the way, whatever its height
        // (`airfields#drawn-size`).
        assert_eq!(w.flight_scale(0), 1.0);
        // Its legs onto the runway are laid once it's there.
        run_until(&mut w, 60.0, |w| w.sorties[0].legs.len() > 1);
        let speed = w.sorties[0].speed;
        assert_eq!(w.sorties[0].legs[0].speed, speed);
        assert_eq!(w.sorties[0].legs[1].speed, 3.0);
        let legs: Vec<_> = (legs(&w).into_iter()).map(|(to, h, _)| (to, h)).collect();
        let ends = [
            ([24.8, 45.0], 1.0),
            ([20.0, 45.0], 1.0),
            ([17.5, 46.55], 1.0),
            ([17.5, 49.0], 1.0),
        ];
        assert_eq!(legs.len(), ends.len());
        for ((to, height), (want, h)) in legs.into_iter().zip(ends) {
            assert!(near(to, want) && height == h, "{to:?} {height}");
        }
        // Down on the runway it's drawn small again.
        let u = w.sorties[0].plane.unwrap();
        run_until(&mut w, 60.0, |w| w.units[u].position[0] < 24.8);
        assert_eq!(w.flight_scale(0), 0.4);
        run_until(&mut w, 60.0, |w| w.sorties[0].stage.over());
        assert!(distance(w.units[u].position, [17.5, 49.0]) < 0.5);
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
    }

    #[test]
    fn a_plane_whose_airfield_is_gone_lands_at_another_of_its_sides_in_an_empty_place() {
        // `airfields#airfield-destroyed`, `airfields#landing-elsewhere`
        let mut w = field();
        let mut other = w.buildings[FIELD].clone();
        other.position = [20.0, 100.0];
        other.airbase.hangar = w.hangar(&Id::from("airfield"), true);
        other.airbase.hangar[1].health = 0.0;
        w.buildings.push(other);
        // Left empty for it.
        w.rules.resupply_rates.insert(Id::from("bomber"), 0.0);
        let b = w.buildings.len() - 1;
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        let u = w.sorties[0].plane.unwrap();
        w.units[u].health = 150.0;
        w.buildings[FIELD].state = State::Destroyed(w.time);
        w.head_home(0);
        w.tick();
        assert!(w.units[u].alive());
        assert_eq!(w.sorties[0].airfield, Target::Building(b));
        run_until(&mut w, 120.0, |w| w.sorties[0].stage.over());
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
        assert_eq!(w.buildings[b].airbase.hangar[1].health, 0.5);
    }

    #[test]
    fn a_plane_whose_new_home_has_no_runway_dies_where_it_is() {
        // `airfields#airfield-destroyed`, `airfields#carrier-airfield-exchange`
        let mut w = field();
        let mut other = w.buildings[FIELD].clone();
        other.template = Id::from("strip");
        other.position = [20.0, 100.0];
        other.airbase.hangar = w.hangar(&Id::from("airfield"), true);
        w.buildings.push(other);
        let mut strip = w.rules.airfields[&Id::from("airfield")].clone();
        strip.runway = None;
        w.rules.airfields.insert(Id::from("strip"), strip);
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        let u = w.sorties[0].plane.unwrap();
        w.buildings[FIELD].state = State::Destroyed(w.time);
        w.head_home(0);
        w.tick();
        assert!(!w.units[u].alive());
    }

    #[test]
    fn defenders_that_cant_be_put_on_the_map_dont_hold_the_airfield_up() {
        // `airfields#defensive-group`
        let mut w = field();
        w.rules.raisable.remove(&Id::from("fighter"));
        intruder(&mut w, [30.0, 70.0]);
        w.tick();
        assert!(w.sorties.iter().all(|s| matches!(s.stage, Stage::Lost(_))));
    }

    /// [`field`] with player 1's carrier at 60,20 facing +x, as the map
    /// has it, and its unit's index: a stock of a bomber and two fighters
    /// in the airfield's groups, an attack costing 100 and recon 25, a
    /// deck as the US carrier's (its runway from its centre 0.5 to its
    /// left, 10 long, its hangar 10 astern; landing from 10 astern along
    /// 10 to its centre and on 10 ahead, all 1.5 up) and a soft circle of
    /// 11.1.
    pub(crate) fn fleet() -> (World, usize) {
        let mut w = field();
        let mut carrier = w.rules.airfields[&Id::from("airfield")].clone();
        carrier.stock = ["bomber", "fighter", "fighter"].map(Id::from).to_vec();
        carrier.attack_cost = [(Id::from("money"), 100.0)].into();
        carrier.runway = Some(Runway {
            offset: [-0.5, 0.0],
            height: 1.5,
            orientation: [0.0, 1.0],
            length: 10.0,
            hangar_offset: [-0.5, -10.0],
            hangar_height: 1.5,
            hangar_orientation: [0.0, 1.0],
            hangar_length: 10.0,
            delay: 1.0,
            landing: Some(Landing {
                offset: [-0.5, -10.0],
                height: 1.5,
                orientation: [0.0, 1.0],
                length: 10.0,
                hangar_offset: [-0.5, 0.0],
                hangar_height: 1.5,
                hangar_orientation: [0.0, 1.0],
                hangar_length: 10.0,
            }),
        });
        w.rules.airfields.insert(Id::from("carrier"), carrier);
        let mut m = crate::testing::member(50, [60.0, 20.0], 2.0);
        (m.template, m.facing) = ("carrier".into(), [1.0, 0.0]);
        let mut hull = soldier(Vec::new());
        (hull.health, hull.soft) = (3000.0, Shape::Circle { radius: 11.1 });
        m.fighter = Some(hull);
        let mut o = organization(49, "carrier", 1, m);
        o.facing = [1.0, 0.0];
        w.rules.raisable.insert(Id::from("carrier"), o.clone());
        let r = w.add_organization(&o);
        let u = w.organizations[r].units[0];
        (w, u)
    }

    /// Whether the legs sortie `s` has left end at `ends`, each at its
    /// height.
    fn legs_end(w: &World, s: usize, ends: &[([f32; 2], f32)]) -> bool {
        let legs = &w.sorties[s].legs;
        legs.len() == ends.len()
            && (legs.iter().zip(ends)).all(|(p, &(to, h))| near(p.to, to) && p.height == h)
    }

    #[test]
    fn a_carrier_keeps_a_stock_and_sends_its_planes_off_its_deck() {
        // `airfields#carrier-is-airfield`, `airfields#taxi-heights`
        let (mut w, c) = fleet();
        let carrier = Target::Unit(c);
        assert!(w.airbase(carrier).hangar.iter().all(Berth::ready));
        assert!(w.planes_ready(carrier, AirJob::Offensive));
        let strike = Command::AirAttack {
            base: carrier,
            at: [80.0, 50.0],
            on: Some(Piece::Building(2)),
        };
        w.apply(1, strike).unwrap();
        assert_eq!(w.stockpile(1), 400.0);
        assert_eq!(w.sorties[0].airfield, carrier);
        assert_eq!(w.airbase(carrier).hangar[0].out, Some(0));
        // At its hangar 10 astern, 1.5 up on the deck; and off at once.
        let u = w.sorties[0].plane.unwrap();
        assert!(near(w.units[u].position, [50.0, 20.5]));
        assert_eq!(w.sorties[0].height, 2.5);
        assert_eq!(w.sorties[0].stage, Stage::Waiting);
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::TakingOff);
        let ends = [
            ([60.0, 20.5], 2.5),
            ([60.0, 20.5], 2.5),
            ([70.0, 20.5], 2.5),
            ([110.0, 20.5], 17.0),
        ];
        let flown = w.sorties[0].legs.len();
        assert!(legs_end(&w, 0, &ends[ends.len() - flown..]), "{flown}");
        run_until(&mut w, 120.0, |w| w.sorties[0].stage.over());
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
    }

    #[test]
    fn a_carriers_plane_comes_in_astern_and_lands_forwards_along_its_deck() {
        // `airfields#landing-approach`, `airfields#landing-runway`,
        // `airfields#stored-at-end`
        let (mut w, c) = fleet();
        let carrier = Target::Unit(c);
        let recon = Command::AirRecon {
            base: carrier,
            at: [90.0, 90.0],
        };
        w.apply(1, recon).unwrap();
        assert_eq!(w.stockpile(1), 475.0);
        assert_eq!(w.sorties[0].template, Id::from("fighter"));
        run_until(&mut w, 60.0, |w| w.sorties[0].stage == Stage::Home);
        // 30 astern of the touchdown, pointed the way the ship faces.
        assert!(legs_end(&w, 0, &[([20.0, 20.5], 15.0)]));
        assert!(near(w.sorties[0].legs[0].heading.unwrap(), [1.0, 0.0]));
        run_until(&mut w, 60.0, |w| w.sorties[0].legs.len() > 1);
        let ends = [
            ([50.0, 20.5], 2.5),
            ([60.0, 20.5], 2.5),
            ([60.0, 20.5], 2.5),
            ([70.0, 20.5], 2.5),
        ];
        assert!(legs_end(&w, 0, &ends));
        let speeds: Vec<_> = w.sorties[0].legs.iter().map(|p| p.speed).collect();
        assert_eq!(speeds, [w.sorties[0].speed, 3.0, 3.0, 3.0]);
        let u = w.sorties[0].plane.unwrap();
        run_until(&mut w, 60.0, |w| w.sorties[0].stage.over());
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
        assert!(distance(w.units[u].position, [70.0, 20.5]) < 0.5);
        assert!(w.airbase(carrier).hangar[1].ready());
    }

    #[test]
    fn the_approach_follows_a_carrier_under_way() {
        // `airfields#approach-follows-home`
        let (mut w, c) = fleet();
        let recon = Command::AirRecon {
            base: Target::Unit(c),
            at: [90.0, 90.0],
        };
        w.apply(1, recon).unwrap();
        run_until(&mut w, 60.0, |w| w.sorties[0].stage == Stage::Home);
        let sail = |w: &mut World, to: [f32; 2]| {
            let unit = &mut w.units[c];
            (unit.position, unit.previous) = (to, to);
        };
        // Far off, it keeps its point until the ship's gone further than
        // its soft circle.
        sail(&mut w, [60.0, 31.0]);
        w.tick();
        assert!(near(w.sorties[0].legs[0].to, [20.0, 20.5]));
        sail(&mut w, [60.0, 31.2]);
        w.tick();
        assert!(near(w.sorties[0].legs[0].to, [20.0, 31.7]));
        // Close, any move at all.
        let u = w.sorties[0].plane.unwrap();
        let close = |w: &World| distance(w.units[u].position, w.sorties[0].legs[0].to) <= 22.0;
        run_until(&mut w, 60.0, close);
        sail(&mut w, [60.0, 32.2]);
        w.tick();
        assert!(near(w.sorties[0].legs[0].to, [20.0, 32.7]));
    }

    #[test]
    fn a_carrier_under_way_leaves_its_planes_where_they_were_laid() {
        // `airfields#legs-fixed-on-map`
        let (mut w, c) = fleet();
        let carrier = Target::Unit(c);
        let escort = Command::Escort {
            base: carrier,
            on: true,
        };
        w.apply(1, escort).unwrap();
        let strike = Command::AirAttack {
            base: carrier,
            at: [80.0, 50.0],
            on: None,
        };
        w.apply(1, strike).unwrap();
        // The bomber and its escort wait at the hangar; the first goes.
        assert_eq!(w.sorties.len(), 3);
        assert!((w.sorties.iter()).all(|o| o.airfield == carrier));
        assert!(matches!(w.sorties[1].job, Job::Escort { .. }));
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::TakingOff);
        let unit = &mut w.units[c];
        (unit.position, unit.previous) = ([60.0, 40.0], [60.0, 40.0]);
        w.tick();
        let waiting = w.sorties[1].plane.unwrap();
        assert_eq!(w.sorties[1].stage, Stage::Waiting);
        assert!(near(w.units[waiting].position, [50.0, 20.5]));
        // The first took off from where the deck was.
        let flown = w.sorties[0].legs.len();
        assert!(near(w.sorties[0].legs[flown - 1].to, [110.0, 20.5]));
        // The next takes off from where it is now.
        run_until(&mut w, 5.0, |w| w.sorties[1].stage == Stage::TakingOff);
        let last = *w.sorties[1].legs.last().unwrap();
        assert!(near(last.to, [110.0, 40.5]));
    }

    #[test]
    fn a_carrier_rebuilds_its_planes_and_is_never_under_siege() {
        // `airfields#carrier-never-under-siege`, `airfields#repair-before-build`
        let (mut w, c) = fleet();
        let carrier = Target::Unit(c);
        w.empty_hangar(carrier);
        w.units[c].besieged = Some(f32::INFINITY);
        run(&mut w, 1.0);
        let healths: Vec<_> = (w.airbase(carrier).hangar.iter())
            .map(|p| p.health)
            .collect();
        assert!((healths[0] - 0.05).abs() < 1e-3, "{healths:?}");
        assert_eq!(healths[1..], [0.0, 0.0]);
    }

    #[test]
    fn a_carrier_recruited_in_play_starts_with_its_stock_empty() {
        // `airfields#carrier-is-airfield`
        let (mut w, _) = fleet();
        let r = w.raise(&Id::from("carrier"), 1, [60.0, 90.0], [1.0, 0.0]);
        let u = w.organizations[r.unwrap()].units[0];
        let hangar = &w.airbase(Target::Unit(u)).hangar;
        assert_eq!(hangar.len(), 3);
        assert!(hangar.iter().all(|p| p.health == 0.0));
    }

    #[test]
    fn a_carriers_guard_zone_moves_with_it() {
        // `airfields#carrier-is-airfield`, `airfields#guard-range`
        let (mut w, c) = fleet();
        let carrier = Target::Unit(c);
        // Beyond its guard zone, standing still.
        let there = intruder(&mut w, [40.0, 62.0]);
        w.tick();
        assert!(w.airbase(carrier).intruders.is_empty());
        // The zone comes to it as the ship moves.
        let unit = &mut w.units[c];
        (unit.position, unit.previous) = ([40.0, 40.0], [40.0, 40.0]);
        w.tick();
        assert_eq!(w.airbase(carrier).intruders, [Piece::Organization(there)]);
        assert!(
            w.sorties
                .iter()
                .any(|s| s.airfield == carrier && matches!(s.job, Job::Defend { .. }))
        );
    }

    #[test]
    fn a_sunk_carriers_waiting_planes_die_and_those_out_land_at_an_airfield() {
        // `airfields#carrier-sunk`, `airfields#carrier-airfield-exchange`
        let (mut w, c) = fleet();
        let carrier = Target::Unit(c);
        // A bomber's place at the airfield, left empty for it.
        w.rules.resupply_rates.insert(Id::from("bomber"), 0.0);
        w.buildings[FIELD].airbase.hangar[1].health = 0.0;
        let strike = |at| Command::AirAttack {
            base: carrier,
            at,
            on: None,
        };
        w.apply(1, strike([70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        let recon = Command::AirRecon {
            base: carrier,
            at: [90.0, 90.0],
        };
        w.apply(1, recon).unwrap();
        let waiting = w.sorties[1].plane.unwrap();
        w.kill(c);
        w.tick();
        assert!(w.units[waiting].died.is_some());
        let bomber = w.sorties[0].plane.unwrap();
        w.head_home(0);
        w.tick();
        assert!(w.units[bomber].alive());
        assert_eq!(w.sorties[0].airfield, BASE);
        run_until(&mut w, 120.0, |w| w.sorties[0].stage.over());
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
        assert_eq!(w.buildings[FIELD].airbase.hangar[1].health, 1.0);
    }

    #[test]
    fn an_airfields_plane_lands_on_a_carrier_when_its_airfield_is_gone() {
        // `airfields#carrier-airfield-exchange`, `airfields#landing-elsewhere`
        let (mut w, c) = fleet();
        let carrier = Target::Unit(c);
        w.rules.resupply_rates.insert(Id::from("bomber"), 0.0);
        w.airbase_mut(carrier).hangar[0].health = 0.0;
        w.apply(1, attack(None, [70.0, 80.0])).unwrap();
        run_until(&mut w, 20.0, |w| w.sorties[0].stage == Stage::Out);
        w.buildings[FIELD].state = State::Destroyed(w.time);
        w.head_home(0);
        w.tick();
        assert_eq!(w.sorties[0].airfield, carrier);
        let u = w.sorties[0].plane.unwrap();
        run_until(&mut w, 120.0, |w| w.sorties[0].stage.over());
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
        assert!(distance(w.units[u].position, [70.0, 20.5]) < 0.5);
        assert_eq!(w.airbase(carrier).hangar[0].health, 1.0);
    }

    #[test]
    fn only_its_owner_orders_a_carrier() {
        // `airfields#carrier-is-airfield`
        let (mut w, c) = fleet();
        let strike = Command::AirAttack {
            base: Target::Unit(c),
            at: [80.0, 50.0],
            on: None,
        };
        assert_eq!(w.apply(2, strike.clone()), Err(Refused::NotYours));
        w.kill(c);
        assert_eq!(w.apply(1, strike), Err(Refused::NotYours));
    }
}
