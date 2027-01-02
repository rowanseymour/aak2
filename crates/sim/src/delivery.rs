//! Deliveries: organizations a building recruits or an operation summons to a
//! place, and crates an operation drops, flown in from the map's edge and
//! dropped there by parachute.

use std::f32::consts::FRAC_PI_4;

use data::{Airlift, Id, Shape};
use map::{Domain, Obstacle};

use crate::airfields::{Attitude, Level, Path};
use crate::{Moved, Notice, Refused, Seen, World, ahead, distance, heading};

/// How far around a blocked landing spot a clear one is looked for, in
/// rings a world unit apart of [`RING`] points each.
const RINGS: u32 = 16;
const RING: u32 = 8;

/// The slowest an aircraft flies.
const CREEP: f32 = 0.1;

/// The longest an aircraft waits to let the next go, in seconds.
const HOLD: f32 = 0.6;

/// What a delivery's aircraft carries, as it drops it.
#[derive(Clone)]
enum Load {
    /// What it's yet to begin dropping.
    Cargo(Cargo),
    /// The organization it's dropping, by index into
    /// [`World::organizations`], once its first member is out.
    Organization(usize),
    /// The building it's dropped, by index into [`World::buildings`], and
    /// the ground it takes up once it's down, wherever that is.
    Building(usize, Option<Obstacle>),
    /// Nothing, what it brought of this template lost with it shot down,
    /// gone, or not let appear.
    Lost(Id),
}

/// Hashed as what it's dropped, its cargo being its template's.
impl crate::hash::Digest for Load {
    fn digest(&self, h: &mut crate::hash::Hasher) {
        let (organization, building) = match *self {
            Load::Organization(r) => (Some(r), None),
            Load::Building(b, _) => (None, Some(b)),
            Load::Cargo(_) | Load::Lost(_) => (None, None),
        };
        organization.digest(h);
        building.digest(h);
    }
}

/// What a delivery brings.
#[derive(Clone)]
pub(crate) enum Cargo {
    Organization(Box<map::Organization>),
    /// A single building, such as a crate.
    Building(Box<map::Building>),
}

impl Cargo {
    pub(crate) fn template(&self) -> &Id {
        match self {
            Cargo::Organization(o) => &o.template,
            Cargo::Building(b) => &b.template,
        }
    }

    /// How many things it lets go one by one.
    pub(crate) fn members(&self) -> usize {
        match self {
            Cargo::Organization(o) => o.members.len(),
            Cargo::Building(_) => 1,
        }
    }
}

/// An aircraft bringing an organization or a building onto the map.
#[derive(Clone)]
pub struct Delivery {
    /// Its object's id.
    pub id: u32,
    /// The aircraft's template.
    pub template: Id,
    pub owner: u32,
    pub position: [f32; 2],
    /// Where it was a tick ago, as [`Unit::previous`](crate::Unit::previous).
    pub previous: [f32; 2],
    /// The way it's flying, a unit vector.
    pub facing: [f32; 2],
    /// How far above the ground under its target it flies, level over
    /// whatever it crosses.
    pub height: f32,
    /// How high the ground under its target is.
    pub level: f32,
    pub attitude: Attitude,
    /// Where it was sent to drop its organization.
    pub target: [f32; 2],
    /// Where its organization's banner stood as it appeared, its target
    /// until then.
    appeared: [f32; 2],
    /// The HQ whose place it holds for its organization, by its
    /// organization's object id.
    pub hq: Option<u32>,
    load: Load,
    /// What its load cost its owner, none unless it was recruited.
    paid: f32,
    /// The game time it left the map.
    pub left: Option<f32>,
    airlift: Airlift,
    /// Where it came in, and goes out.
    entry: [f32; 2],
    /// The way its run goes, from where it came in over its target.
    line: [f32; 2],
    /// How far along its run the mark it lets the next go at is, if it
    /// hasn't waited too long by then.
    mark: f32,
    /// What it's flying: to its mark, or once it's let everything go,
    /// home.
    leg: Path,
    homeward: bool,
    /// The speed it's flying at.
    speed: f32,
    /// How many members it's let go, dropped or not, and how many
    /// seconds ago the last, once one's gone.
    released: usize,
    held: Option<f32>,
    /// The aircraft as a unit, by index into [`World::units`], which can be
    /// shot down.
    pub plane: Option<usize>,
    /// Its fall, once it's shot down.
    plunge: Option<Plunge>,
    /// The game time it came down, shot down.
    pub down: Option<f32>,
    /// The name a trigger gave what it delivers, empty for none.
    pub name: String,
}

/// What a save keeps of a delivery under way.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedRun {
    /// Where it came in, the way its run goes, and where it lets the
    /// next go.
    pub entry: [f32; 2],
    pub line: [f32; 2],
    pub release: [f32; 2],
    /// Its top speed.
    pub top: f32,
    /// What it has still to fly of its flight as it was laid, and
    /// whether it's circling.
    pub path: map::FlightPath,
    pub circling: bool,
    /// The template of what it brings, or brought.
    pub cargo: Id,
    /// How many it has let go.
    pub released: usize,
    /// The thing id of the regiment it's dropping, or has.
    pub regiment: Option<u32>,
    /// How many it brings in all.
    pub members: usize,
    /// Whether it has more to let go, rather than heading back out.
    pub dropping: bool,
    /// While it has yet to let any go, the money its cargo cost and its
    /// upkeep, as [`SavedTrip::cargo_cost`](crate::SavedTrip::cargo_cost).
    pub cargo_cost: Option<(f32, data::Amounts)>,
}

/// An aircraft shot down, falling out of its flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Plunge {
    /// Its speed along the ground, which never changes, and how fast it
    /// sinks.
    across: f32,
    sinking: f32,
}

impl Plunge {
    /// A fall starting at `across` along the ground, sinking at `sinking`:
    /// negative for one shot while it climbed.
    pub(crate) fn new(across: f32, sinking: f32) -> Plunge {
        Plunge { across, sinking }
    }

    /// How steeply it's diving, as how far it sinks for each unit it goes
    /// along the ground.
    pub(crate) fn dive(&self) -> f32 {
        self.sinking / self.across.max(f32::MIN_POSITIVE)
    }

    /// Sinks it faster by `pull` times its whole speed, returning its speed
    /// along the ground and how fast it now sinks.
    pub(crate) fn step(&mut self, pull: f32) -> (f32, f32) {
        self.sinking += pull * libm::hypotf(self.across, self.sinking);
        (self.across, self.sinking)
    }
}

impl Delivery {
    /// How far along its run it's flown.
    fn flown(&self) -> f32 {
        let [x, y] = [0, 1].map(|i| self.position[i] - self.entry[i]);
        x * self.line[0] + y * self.line[1]
    }

    /// Where along its line it is, `past` short of where the tick has it.
    fn drop_point(&self, past: f32) -> [f32; 2] {
        let along = (self.flown() - past).max(0.0);
        ahead(self.entry, self.line, along)
    }

    /// Where it is, its height included.
    fn at(&self) -> [f32; 3] {
        let [x, y] = self.position;
        [x, y, self.level + self.height]
    }

    /// How it flies, at a top speed of `top`.
    fn flying(&self, top: f32) -> Level {
        level_flight(&self.airlift, self.level, top)
    }

    /// Lays the leg it flies next from where it is, its top speed `top`:
    /// on along its line to its mark while it's `dropping`, changing to
    /// `speed`, else home to where it came in, arriving pointed back the
    /// way its run went.
    fn lay_leg(&mut self, dropping: bool, speed: f32, top: f32, now: f32) {
        let flying = self.flying(top);
        self.leg = match dropping {
            true => {
                let on = (self.mark - self.flown()).max(0.0);
                let to = ahead(self.position, self.line, on);
                flying.straight(self.at(), self.line, self.speed, to, speed)
            }
            false => {
                let back = self.line.map(|c| -c);
                flying.to_point(self.at(), self.facing, self.speed, self.entry, back, now)
            }
        };
        self.homeward = !dropping;
    }

    /// The template of what it's yet to begin dropping.
    pub fn cargo(&self) -> Option<&Id> {
        self.carried().map(Cargo::template)
    }

    fn carried(&self) -> Option<&Cargo> {
        match &self.load {
            Load::Cargo(cargo) => Some(cargo),
            _ => None,
        }
    }

    /// The organization it's dropping, by index into
    /// [`World::organizations`], once its first member is out.
    pub fn organization(&self) -> Option<usize> {
        match self.load {
            Load::Organization(r) => Some(r),
            _ => None,
        }
    }

    /// The building it's dropped, by index into [`World::buildings`].
    pub fn building(&self) -> Option<usize> {
        match self.load {
            Load::Building(b, _) => Some(b),
            _ => None,
        }
    }

    /// Whether it's been shot down and is falling.
    pub fn falling(&self) -> bool {
        self.plunge.is_some()
    }

    /// How steeply it's diving, as how far it sinks for each unit it goes
    /// along the ground: 0 in level flight.
    pub fn dive(&self) -> f32 {
        self.plunge.map_or(0.0, |p| p.dive())
    }

    /// How high over the ground its aircraft comes to rest.
    pub(crate) fn taxi_height(&self) -> f32 {
        self.airlift.taxi_height
    }

    /// How far short of where the tick has it its next drop was due, at
    /// its mark, which it's `reached`, or once it had held the next as
    /// long as it will; `None` for one not due. A tick lasts `step`
    /// seconds.
    fn due(&self, reached: bool, step: f32) -> Option<f32> {
        let past_mark = reached.then(|| (self.flown() - self.mark).max(0.0));
        // Steps don't add up to the hold exactly.
        let over = self.held.map(|h| h - HOLD).filter(|o| *o > -step / 100.0);
        let past_hold = over.map(|o| o.max(0.0) * self.speed);
        match (past_mark, past_hold) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }
}

/// How an aircraft of `airlift` flies a delivery, over ground at
/// `ground` at a top speed of `top`.
fn level_flight(airlift: &Airlift, ground: f32, top: f32) -> Level {
    Level {
        ground,
        height: airlift.height,
        radius: airlift.turn_radius,
        top,
    }
}

impl Moved for Delivery {
    fn moved(&self) -> ([f32; 2], [f32; 2]) {
        (self.previous, self.position)
    }
}

/// A unit coming down by parachute.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Descent {
    /// How far above the ground it is, and was a tick ago.
    pub height: f32,
    pub previous: f32,
    /// How far up it was let go, where, and where it lands.
    from: f32,
    start: [f32; 2],
    lands: [f32; 2],
}

impl Descent {
    /// One let go `from` up over `start`, coming down at `lands`.
    pub(crate) fn new(from: f32, start: [f32; 2], lands: [f32; 2]) -> Self {
        Descent {
            height: from,
            previous: from,
            from,
            start,
            lands,
        }
    }

    /// Falls `by` further, saying where it's over the ground while it's
    /// still in the air.
    fn fall(&mut self, by: f32) -> Option<[f32; 2]> {
        self.previous = self.height;
        self.height = (self.height - by).max(0.0);
        (self.height > 0.0)
            .then(|| crate::lerp(self.start, self.lands, 1.0 - self.height / self.from))
    }

    /// Where it lands.
    pub fn lands(&self) -> [f32; 2] {
        self.lands
    }

    /// How far above the ground it was let go.
    pub fn dropped_from(&self) -> f32 {
        self.from
    }

    /// Where it is over the ground, `t` of the way from the last tick to
    /// this one.
    pub fn over(&self, t: f32) -> [f32; 2] {
        crate::lerp(self.start, self.lands, 1.0 - self.left(t))
    }

    /// How much of its fall is still ahead of it, `t` of the way from
    /// the last tick to this one: 1 as it's let go, 0 on the ground.
    pub fn left(&self, t: f32) -> f32 {
        match self.from > 0.0 {
            true => (self.previous + (self.height - self.previous) * t) / self.from,
            false => 0.0,
        }
    }
}

impl World {
    /// Seconds since what's coming down as `descent` was let go, `t` of the
    /// way from the last tick to this one.
    pub fn falling_for(&self, descent: &Descent, t: f32) -> f32 {
        let rate = self.rules.gravity * self.step();
        match rate > 0.0 {
            true => descent.from * (1.0 - descent.left(t)) / rate,
            false => 0.0,
        }
    }

    /// Whether an organization of `template` could be delivered to `at` for
    /// `player`: every member in its place there, and the organization's own
    /// spot, on ground the side has explored with room to stand. What
    /// stands on ground out of its sight doesn't count against it.
    pub fn room_to_land(&self, player: u32, template: &Id, at: [f32; 2]) -> bool {
        let Some(mut organization) = self.rules.raisable.get(template).cloned() else {
            return false;
        };
        organization.place(at, [0.0, -1.0]);
        let members = organization.members.iter().map(|m| (m.position, m.shape));
        members
            .chain([(at, None)])
            .all(|(position, shape)| self.room_seen(player, &spot(position, [0.0, -1.0], shape)))
    }

    /// Whether something of `shape`, or a point, at `at` is on the map, on
    /// land, and clear of everything that blocks.
    pub(crate) fn clear_at(&self, at: [f32; 2], shape: Option<Shape>) -> bool {
        self.clear(&spot(at, [0.0, -1.0], shape))
    }

    /// Whether `spot` is on ground `player` has explored, with room to
    /// stand there as far as it can tell: what stands where it can't see
    /// now doesn't count against it.
    pub(crate) fn room_seen(&self, player: u32, spot: &Obstacle) -> bool {
        self.room_in_sight(player, spot, spot, None, false)
    }

    /// As [`World::room_seen`], for something standing on `footprint` that
    /// needs `spot` clear but for `under`, which it stands on, with the
    /// enemy units `player` sees counting against it too when `enemies`
    /// ([objects#enemy-units-only]).
    ///
    /// [objects#enemy-units-only]: ../../../docs/spec/objects.toml
    pub(crate) fn room_in_sight(
        &self,
        player: u32,
        footprint: &Obstacle,
        spot: &Obstacle,
        under: Option<&Obstacle>,
        enemies: bool,
    ) -> bool {
        let clear = match self.ground_seen(player, footprint) {
            Seen::Unexplored => false,
            Seen::Explored => self.pathing.room_for(spot, Domain::Land, &[]),
            Seen::Visible => self.clear_but(spot, under),
        };
        // Which units it sees takes the longest to say, so only ground that's
        // clear otherwise asks.
        if !clear || !enemies {
            return clear;
        }
        let sighted = self.sees_units(player);
        let sighted = self.unit_spots(|u| sighted[u] && self.in_way_of(player, u));
        self.pathing.room_for(spot, Domain::Land, &sighted)
    }

    /// How well `player` sees the ground under `footprint`: as the least
    /// explored of it is.
    pub(crate) fn ground_seen(&self, player: u32, footprint: &Obstacle) -> Seen {
        let (lo, hi) = footprint.bounds(footprint.shape);
        let corners = [lo, hi, [lo[0], hi[1]], [hi[0], lo[1]]];
        let under = corners.into_iter().chain([footprint.position]);
        (under.map(|c| self.seen(player, c)).min()).unwrap_or(Seen::Unexplored)
    }

    /// Whether the unit at `u` is in the way of a building `player` places:
    /// only when it's an enemy's, or has no side at all.
    pub(crate) fn in_way_of(&self, player: u32, u: usize) -> bool {
        let owner = self.owner(crate::Target::Unit(u));
        self.sides.player(owner).is_none()
            || self.sides.relation(player, owner) == crate::Relation::Enemy
    }

    /// Where the living units for which `keep` holds stand, each as the
    /// shape it blocks with.
    pub(crate) fn unit_spots(&self, keep: impl Fn(usize) -> bool) -> Vec<Obstacle> {
        (self.units.iter().enumerate())
            .filter(|&(i, u)| u.alive() && keep(i))
            .filter_map(|(_, u)| Some(spot(u.position, u.facing, Some(u.shape?))))
            .collect()
    }

    /// Whether `spot` is on the map, on land, and clear of everything
    /// that blocks.
    pub(crate) fn clear(&self, spot: &Obstacle) -> bool {
        self.clear_but(spot, None)
    }

    /// As [`World::clear`], but for `under`, which what's to go there
    /// stands on.
    pub(crate) fn clear_but(&self, spot: &Obstacle, under: Option<&Obstacle>) -> bool {
        let others = self.obstacles().filter(|&o| Some(o) != under);
        self.pathing.room_for(spot, Domain::Land, others)
    }

    /// Everything on the map that blocks: standing buildings and scenery.
    pub(crate) fn obstacles(&self) -> impl Iterator<Item = &Obstacle> {
        let standing = self.buildings.iter().filter(|b| !b.gone());
        standing
            .filter_map(|b| b.obstacle.as_ref())
            .chain(&self.scenery)
    }

    /// Whether `player` may have `template` flown in from `building`. The
    /// place is tested only as it's aimed ([deliveries#order-like-recruit]).
    ///
    /// [deliveries#order-like-recruit]: ../../../docs/spec/deliveries.toml
    pub(crate) fn may_deliver(
        &self,
        player: u32,
        building: usize,
        template: &Id,
    ) -> Result<&map::Organization, Refused> {
        let organization = self.may_commission(player, building, template)?;
        match self.rules.airlifts.contains_key(template) {
            true => Ok(organization),
            false => Err(Refused::Unable),
        }
    }

    /// The deliveries holding a place at the HQ `hq` for an organization
    /// they've yet to begin dropping.
    pub fn bound_for(&self, hq: u32) -> impl Iterator<Item = usize> + '_ {
        (0..self.deliveries.len()).filter(move |&d| {
            let delivery = &self.deliveries[d];
            delivery.hq == Some(hq) && delivery.carried().is_some() && delivery.left.is_none()
        })
    }

    /// The upkeep of what a delivery has yet to begin dropping, which it
    /// costs its owner in its place until it leaves.
    pub(crate) fn delivery_ledger(&self, d: usize) -> crate::Ledger {
        let delivery = &self.deliveries[d];
        let cargo = delivery.carried().filter(|_| delivery.left.is_none());
        crate::Ledger {
            upkeep: cargo.map(|c| self.cargo_upkeep(c)).unwrap_or_default(),
            ..Default::default()
        }
    }

    /// The upkeep of `cargo`, which what brings it is charged in its place
    /// ([saved-state#cargo-cost-upkeep]).
    ///
    /// [saved-state#cargo-cost-upkeep]: ../../../docs/spec/saved-state.toml
    pub(crate) fn cargo_upkeep(&self, cargo: &Cargo) -> data::Amounts {
        match cargo {
            Cargo::Organization(o) => self.commission_ledger(o).upkeep,
            Cargo::Building(b) => self.economy_of(&b.template).upkeep.clone(),
        }
    }

    /// Sends an aircraft in to drop `organization`, which the building at `b`
    /// recruited for `paid`, at `to`; false for an organization nothing
    /// flies.
    pub(crate) fn dispatch(
        &mut self,
        b: usize,
        organization: map::Organization,
        paid: f32,
        to: [f32; 2],
    ) -> bool {
        let building = &self.buildings[b];
        let (player, from, facing) = (building.owner, building.position, building.facing);
        let (entry, hq) = (self.entry(from, to), self.hq_of(b));
        let template = organization.template.clone();
        let cargo = Cargo::Organization(Box::new(organization));
        let Some(d) = self.airlift(player, cargo, entry, to, facing, hq) else {
            return false;
        };
        self.deliveries[d].paid = paid;
        // Heard as it sets off, not as it lands.
        self.happen(crate::triggers::Happening::Recruited { player, template });
        self.notices.push(Notice::Recruited {
            player,
            building: b,
            delivery: d,
        });
        true
    }

    /// Sends an aircraft in to drop `cargo` at `to` for `player` with no
    /// building behind it, coming in from the edge farthest from there;
    /// false for cargo nothing flies.
    pub(crate) fn fly_in(&mut self, player: u32, cargo: Cargo, to: [f32; 2]) -> bool {
        let entry = self.farthest_edge(to);
        let facing = crate::summons::FACING;
        (self.airlift(player, cargo, entry, to, facing, None)).is_some()
    }

    /// Sends an aircraft in from `from` to drop what `template` raises at
    /// `to` for `player`, as a trigger does, naming it `name` once it's
    /// dropped; false for what nothing flies.
    pub(crate) fn fly_in_named(
        &mut self,
        player: u32,
        template: &Id,
        from: [f32; 2],
        to: [f32; 2],
        name: &str,
    ) -> bool {
        let Some(cargo) = self.cargo_of(template, player) else {
            return false;
        };
        let facing = crate::summons::FACING;
        let Some(d) = self.airlift(player, cargo, from, to, facing, None) else {
            return false;
        };
        self.deliveries[d].name = name.to_string();
        true
    }

    /// Sends an aircraft in from `entry` to drop `cargo` at `to`,
    /// holding a place for it at `hq`, returning its index.
    fn airlift(
        &mut self,
        owner: u32,
        cargo: Cargo,
        entry: [f32; 2],
        to: [f32; 2],
        facing: [f32; 2],
        hq: Option<u32>,
    ) -> Option<usize> {
        let airlift = self.rules.airlifts.get(cargo.template()).cloned()?;
        let top = self.plane_speed(owner, &airlift);
        let line = heading(entry, to).unwrap_or(facing);
        // The drop is centred on the target as if it were flown at half
        // speed throughout, one let go every `delay`.
        let pace = top / 2.0;
        let lead = match &cargo {
            Cargo::Organization(o) => (o.members.iter())
                .map(|m| self.carry(&m.template, airlift.height, pace))
                .fold(0.0, f32::max),
            Cargo::Building(b) => self.carry(&b.template, airlift.height, pace),
        };
        let before = (cargo.members().saturating_sub(1) / 2) as f32;
        let (d, id) = (self.deliveries.len(), self.take_ids(1));
        let mark = distance(entry, to) - lead - airlift.delay * pace * before;
        let level = self.pathing.height(to);
        let flying = level_flight(&airlift, level, top);
        let set_out = [entry[0], entry[1], level + airlift.height];
        let release = ahead(entry, line, mark.max(0.0));
        self.deliveries.push(Delivery {
            id,
            template: airlift.transport.clone(),
            owner,
            position: entry,
            previous: entry,
            facing: line,
            height: airlift.height,
            level,
            attitude: Attitude::level(level + airlift.height, line),
            target: to,
            appeared: to,
            hq,
            load: Load::Cargo(cargo),
            paid: 0.0,
            left: None,
            entry,
            line,
            mark,
            // Made at the edge already at full speed.
            leg: flying.straight(set_out, line, top, release, top),
            homeward: false,
            speed: top,
            released: 0,
            held: None,
            plane: None,
            plunge: None,
            down: None,
            airlift,
            name: String::new(),
        });
        // The aircraft is a unit of its own, there to be shot at.
        let template = self.deliveries[d].template.clone();
        if let Some(r) = self.raise(&template, owner, entry, line) {
            let u = self.organizations[r].units[0];
            self.units[u].aloft = true;
            self.deliveries[d].plane = Some(u);
        }
        Some(d)
    }

    /// Sets the deliveries a saved game had under way flying again from
    /// where their planes were ([saved-games#load-plane-carries-on]):
    /// each plane, a unit already, goes on along its saved path, dropping
    /// its load from its saved release point, then heads back to where it
    /// came in. A plane whose load nothing flies, or that came from a
    /// building rather than the map's edge, is left where it stood.
    ///
    /// [saved-games#load-plane-carries-on]: ../../../docs/spec/saved-games.toml
    pub(crate) fn resume_deliveries(&mut self, aloft: &[map::Aloft]) {
        for plane in aloft {
            let Some(transport) = plane.transport.as_ref().filter(|t| t.assigned) else {
                continue;
            };
            let Some(Some(entry)) = transport.summon else {
                log::warn!(
                    "plane {}: a delivery from a building isn't resumed",
                    plane.id
                );
                continue;
            };
            let states = plane.mind.states.as_ref();
            let Some(run) = states.and_then(|s| s.delivery.as_ref()) else {
                continue;
            };
            let cargo = Id::from(transport.template.as_str());
            let Some(airlift) = self.rules.airlifts.get(&cargo).cloned() else {
                log::warn!("plane {}: nothing flies {cargo}", plane.id);
                continue;
            };
            let Some(u) = self.units.iter().position(|u| u.id == plane.id) else {
                continue;
            };
            let target = transport.destination;
            let line = crate::normalised(run.state.line)
                .or_else(|| heading(entry, target))
                .unwrap_or(crate::summons::FACING);
            let at = [plane.at[0], plane.at[1]];
            let along = |p: [f32; 2]| crate::dot(crate::displacement(entry, p), line);
            let (owner, top) = (plane.kingdom, self.plane_speed(plane.kingdom, &airlift));
            let flight = plane.aircraft.flight.as_ref();
            // A circle is flown only for want of the leg it's on.
            let path = flight.filter(|f| !f.circling);
            let path = path.and_then(|f| Some((Path::of_saved(&f.path, None)?, f.path.speed)));
            let pace = match &path {
                Some((_, speed)) => *speed,
                None => flight.map_or(1.0, |f| f.speed) * top,
            }
            .max(CREEP);
            let delivered = transport.delivered;
            let all_out = transport.started && delivered >= transport.to_deliver;
            let resumed = match transport.started {
                true => {
                    let regiment = transport.last_delivered.filter(|&id| id != 0);
                    Some(self.resumed_drop(regiment, &cargo, delivered, all_out))
                }
                false => self.cargo_of(&cargo, owner).map(|c| (Load::Cargo(c), 0)),
            };
            let Some((load, released)) = resumed else {
                log::warn!("plane {}: what it drops isn't here", plane.id);
                continue;
            };
            let paid = match transport.started {
                true => 0.0,
                false => self.saved_money(&transport.cargo_cost),
            };
            // Still by its target and going nowhere, its regiment is where
            // it appeared.
            let appeared = match load {
                Load::Organization(r) if !self.on_its_way(r) => {
                    let at = self.organizations[r].position;
                    let by = distance(at, target) <= crate::making::BANNER_RINGS as f32 + 0.01;
                    if by { at } else { target }
                }
                _ => target,
            };
            let dropping = released < self.carrying(&load);
            let mark = along(run.state.release);
            let level = self.pathing.height(target);
            let id = self.take_ids(1);
            let hq = transport.hq.filter(|&hq| hq != 0);
            let facing = match dropping {
                true => line,
                false => crate::normalised(plane.facing).unwrap_or(line),
            };
            let flying = level_flight(&airlift, level, top);
            // One with no more to drop, its regiment gone, turns for home
            // from its run in.
            let turning = !dropping && !all_out;
            let leg = match path.filter(|_| !turning) {
                Some((path, _)) => path,
                None if dropping => {
                    let asked = states.map(|s| s.fly.state.speed * top);
                    let speed = asked.filter(|&s| s > 0.0).unwrap_or(pace);
                    let to = ahead(at, line, (mark - along(at)).max(0.0));
                    flying.straight(plane.at, line, pace, to, speed)
                }
                None => {
                    let back = line.map(|c| -c);
                    flying.to_point(plane.at, facing, pace, entry, back, self.time)
                }
            };
            self.deliveries.push(Delivery {
                id,
                template: plane.template.clone(),
                owner,
                position: at,
                previous: at,
                facing,
                height: plane.at[2] - level,
                level,
                attitude: Attitude::level(plane.at[2], facing),
                target,
                appeared,
                hq,
                load,
                paid,
                left: None,
                entry,
                line,
                mark,
                leg,
                homeward: !dropping,
                speed: pace,
                released,
                held: None,
                plane: Some(u),
                plunge: None,
                down: None,
                airlift,
                name: transport.delivered_name.clone().unwrap_or_default(),
            });
            self.units[u].aloft = true;
        }
    }

    /// What a save keeps of the delivery at `d`, under way: its plane
    /// goes on from it after loading ([saved-games#save-plane]).
    ///
    /// [saved-games#save-plane]: ../../../docs/spec/saved-games.toml
    pub fn saved_run(&self, d: usize) -> SavedRun {
        let delivery = &self.deliveries[d];
        let cargo = match &delivery.load {
            Load::Cargo(cargo) => cargo.template().clone(),
            &Load::Organization(r) => self.organizations[r].template.clone(),
            &Load::Building(b, _) => self.buildings[b].template.clone(),
            Load::Lost(template) => template.clone(),
        };
        // A single thing is no regiment to put more into.
        let regiment = (delivery.organization())
            .filter(|&r| !self.lone(r))
            .map(|r| self.organizations[r].id);
        let members = self.carrying(&delivery.load);
        let carried = delivery.carried();
        SavedRun {
            cargo_cost: carried.map(|c| (delivery.paid, self.cargo_upkeep(c))),
            dropping: delivery.released < members,
            members: members.max(delivery.released),
            entry: delivery.entry,
            line: delivery.line,
            release: ahead(delivery.entry, delivery.line, delivery.mark),
            top: self.plane_speed(delivery.owner, &delivery.airlift),
            path: delivery.leg.saved(delivery.speed),
            circling: delivery.leg.circles(),
            cargo,
            released: delivery.released,
            regiment,
        }
    }

    /// How many things `load` is in all, let go or not.
    fn carrying(&self, load: &Load) -> usize {
        match load {
            Load::Cargo(cargo) => cargo.members(),
            &Load::Organization(r) => self.organizations[r].units.len(),
            Load::Building(..) => 1,
            Load::Lost(_) => 0,
        }
    }

    /// What a saved delivery's plane that has begun dropping has to do with
    /// what it brought, and how many it's let go: the `regiment` its
    /// transport names, any still aboard, unless it's `all_out`, made again
    /// from `cargo`, its template. With that gone, or a single thing let
    /// go, there's no more to come ([saved-games#save-plane-transport]).
    ///
    /// [saved-games#save-plane-transport]: ../../../docs/spec/saved-games.toml
    fn resumed_drop(
        &mut self,
        regiment: Option<u32>,
        cargo: &Id,
        delivered: u32,
        all_out: bool,
    ) -> (Load, usize) {
        let regiment = regiment.and_then(|id| self.organizations.iter().position(|o| o.id == id));
        let Some(r) = regiment else {
            return (Load::Lost(cargo.clone()), delivered as usize);
        };
        // Whichever have died, none is let go again.
        if all_out {
            return (Load::Organization(r), self.organizations[r].units.len());
        }
        let released = self.refill_aboard(r, cargo, delivered);
        // With its aircraft, so out of supply, as one let go in play is.
        self.organizations[r].in_supply = false;
        (Load::Organization(r), released)
    }

    /// What a plane sent with `cargo`'s template for `owner` carries: a
    /// regiment, or a single thing such as a crate; none for what can't be
    /// made.
    fn cargo_of(&mut self, cargo: &Id, owner: u32) -> Option<Cargo> {
        if let Some(mut organization) = self.rules.raisable.get(cargo).cloned() {
            organization.owner = owner;
            return Some(Cargo::Organization(Box::new(organization)));
        }
        let made = self.rules.drops.get(cargo);
        let made = made.or_else(|| self.rules.made_buildings.get(cargo));
        let mut building = made?.clone();
        building.id = self.take_ids(1);
        Some(Cargo::Building(Box::new(building)))
    }

    /// Makes again the members of the organization at `r`, of template
    /// `cargo`, that a transport saved partway through letting them go
    /// still has aboard, and marks it arriving; how many it has let go,
    /// `delivered` as the transport counts them, the dead and those who
    /// found nowhere to land included.
    /// Those still aboard are its places yet to fill, after those let go:
    /// waiting in it as a save of this project's keeps them, else made
    /// again from its template.
    pub(crate) fn refill_aboard(&mut self, r: usize, cargo: &Id, delivered: u32) -> usize {
        let had = self.organizations[r].units.len();
        let organization = self.rules.raisable.get(cargo);
        let aboard = organization.map(|o| o.members.clone()).unwrap_or_default();
        for mut member in aboard.into_iter().skip(had) {
            member.id = self.take_ids(1);
            let mut unit = self.new_unit(&member, r);
            unit.awaited = true;
            self.organizations[r].units.push(self.units.len());
            self.units.push(unit);
        }
        self.organizations[r].arriving = true;
        (delivered as usize).min(self.organizations[r].units.len())
    }

    /// Whether the organization at `r` is an aircraft a delivery flies,
    /// which goes where the delivery takes it.
    pub fn flown(&self, r: usize) -> bool {
        let units = &self.organizations[r].units;
        !units.is_empty() && units.iter().all(|&u| self.units[u].aloft)
    }

    /// The top speed `owner`'s aircraft flying `airlift` has: its speed
    /// as the side's technologies on its kind change it.
    fn plane_speed(&self, owner: u32, airlift: &data::Airlift) -> f32 {
        let effect = self.held_effect(owner, &airlift.transport, [], &[], []);
        airlift.speed * (1.0 + effect.speed).max(crate::value::MULTIPLY_FLOOR)
    }

    /// Where on the map's edge an aircraft with nothing to fly in over
    /// comes in to `to`: straight along whichever axis has the farther
    /// edge from it, from that edge.
    fn farthest_edge(&self, to: [f32; 2]) -> [f32; 2] {
        let size = self.pathing.size();
        let [x, y] = to;
        let (dx, dy) = (x.max(size - x), y.max(size - y));
        let edge = |c: f32| if c > size - c { 0.0 } else { size };
        let entry = match dx > dy {
            true => [edge(x), y],
            false => [x, edge(y)],
        };
        self.pathing.inside(entry)
    }

    /// Where on the map's edge an aircraft sent from `from` to `to` comes
    /// in: where the line from `to` through `from`, carried on far past
    /// the map, crosses it, so that it flies in over where it was sent
    /// from.
    fn entry(&self, from: [f32; 2], to: [f32; 2]) -> [f32; 2] {
        let size = self.pathing.size();
        let far = [size * (from[0] - to[0]), size * (from[1] - to[1])];
        // Where the way from `to` to `far` crosses the line `axis` = `at`,
        // if it does within the map's side there.
        let crossing = |axis: usize, at: f32| {
            let (a, b) = (to[axis] - at, far[axis] - at);
            let other = 1 - axis;
            let along = to[other] + (far[other] - to[other]) * a / (a - b);
            let mut point = [at; 2];
            point[other] = along;
            (a * b < 0.0 && (0.0..=size).contains(&along)).then_some(point)
        };
        let sides = [(1, 0.0), (0, size), (1, size), (0, 0.0)];
        let crossed = sides.into_iter().find_map(|(axis, at)| crossing(axis, at));
        self.pathing.inside(crossed.unwrap_or([0.0, 0.0]))
    }

    /// How far up what of `template` the delivery at `d` lets go at `at`
    /// falls from, and where it lands, thrown on at the speed it's flying
    /// as it lets go.
    fn drop_fall(&self, d: usize, template: &Id, at: [f32; 2]) -> (f32, [f32; 2]) {
        let delivery = &self.deliveries[d];
        let (height, pace, line) = (delivery.airlift.height, delivery.speed, delivery.line);
        let own = self.rules.falls.get(template).map_or(0.0, |f| f.height);
        let from = (height - own).max(0.0);
        let on = self.carry(template, from, pace);
        (from, self.pathing.inside(ahead(at, line, on)))
    }

    /// How far on from where it's let go something of `template` lands,
    /// dropped from `height` by what's flying at `speed`.
    fn carry(&self, template: &Id, height: f32, speed: f32) -> f32 {
        let drag = self.rules.falls.get(template).map_or(0.0, |f| f.drag);
        let seconds = libm::sqrtf(2.0 * height.max(0.0) / self.rules.gravity);
        (seconds * speed - drag).max(0.0)
    }

    /// Flies deliveries on, dropping what they bring as they pass over
    /// where it goes, and brings down what's been dropped.
    pub(crate) fn deliver(&mut self) {
        for d in 0..self.deliveries.len() {
            let delivery = &self.deliveries[d];
            if delivery.left.is_some() || delivery.down.is_some() {
                continue;
            }
            let shot = delivery.plane.is_some_and(|u| self.units[u].died.is_some());
            if shot && delivery.plunge.is_none() {
                self.shot_down(d);
            }
            self.deliveries[d].attitude.next_tick();
            match self.deliveries[d].plunge.is_some() {
                true => self.plunge(d),
                false => self.fly(d),
            }
            let delivery = &mut self.deliveries[d];
            let ([x, y], [x0, y0]) = (delivery.position, delivery.previous);
            let altitude = delivery.level + delivery.height;
            delivery.attitude.moved([x - x0, y - y0], altitude);
            // One just down has been put where it came down.
            if self.deliveries[d].down.is_none() {
                self.carry_plane(d);
            }
        }
        self.descend();
        self.descend_buildings();
        for d in 0..self.deliveries.len() {
            let delivery = &self.deliveries[d];
            let Some(r) = delivery.organization() else {
                continue;
            };
            let organization = &self.organizations[r];
            // What a plane shot down still held never comes.
            let out = delivery.released == organization.units.len() || delivery.plunge.is_some();
            let down = (organization.units.iter()).all(|&u| self.units[u].descent.is_none());
            if organization.arriving && out && down {
                self.organizations[r].arriving = false;
            }
        }
    }

    /// Whether the organization at `r` is still with the aircraft bringing
    /// it: it has members yet to let go, and isn't lost.
    pub(crate) fn with_transport(&self, r: usize) -> bool {
        let members = self.organizations[r].units.len();
        (self.deliveries.iter())
            .any(|d| d.organization() == Some(r) && d.released < members && d.plunge.is_none())
    }

    /// Has the delivery at `d`'s aircraft, just shot down, drop out of its
    /// flight: what it's yet to drop is lost with it, freeing its place
    /// at its HQ, and it carries on the way it was heading at the speed
    /// it was flying, level, starting to fall.
    fn shot_down(&mut self, d: usize) {
        let delivery = &mut self.deliveries[d];
        if let Load::Cargo(cargo) = &delivery.load {
            delivery.load = Load::Lost(cargo.template().clone());
        }
        // Its flight is level.
        delivery.plunge = Some(Plunge::new(delivery.speed, 0.0));
        log::debug!("{} {} shot down", delivery.template, delivery.id);
    }

    /// Takes a plane at `at` heading `facing` a step further down its
    /// plunge `p`: where it's over the map now, however near the edge it
    /// was hit, and how far it's sunk.
    pub(crate) fn plunge_on(
        &self,
        p: &mut Plunge,
        at: [f32; 2],
        facing: [f32; 2],
    ) -> ([f32; 2], f32) {
        let step = self.step();
        let pull = self.rules.plane_fall_tweak * self.rules.gravity * step;
        let (across, sinking) = p.step(pull);
        let on = ahead(at, facing.map(|f| f * across), step);
        (self.pathing.inside(on), sinking * step)
    }

    /// Brings the delivery at `d`'s aircraft down a tick further: on at
    /// the same speed along the ground, sinking faster each tick by the
    /// whole speed it has, until it comes to rest at its `taxi_height`
    /// over the ground, whatever's there, where its remains start and
    /// its on-death ability goes off.
    fn plunge(&mut self, d: usize) {
        let Some(mut p) = self.deliveries[d].plunge else {
            return;
        };
        let (position, facing) = (self.deliveries[d].position, self.deliveries[d].facing);
        let (at, sunk) = self.plunge_on(&mut p, position, facing);
        let delivery = &mut self.deliveries[d];
        delivery.plunge = Some(p);
        delivery.previous = delivery.position;
        let floor = self.pathing.height(at) + delivery.airlift.taxi_height - delivery.level;
        delivery.position = at;
        delivery.height -= sunk;
        if delivery.height > floor {
            return;
        }
        delivery.height = floor;
        delivery.down = Some(self.time);
        let Some(u) = delivery.plane else {
            return;
        };
        let (facing, now) = (delivery.facing, self.time);
        self.carry_plane(d);
        let unit = &mut self.units[u];
        (unit.aloft, unit.landed, unit.facing) = (false, Some(now), facing);
        self.set_off_death(crate::Target::Unit(u));
    }

    /// Keeps the delivery at `d`'s aircraft, as a unit, where it flies.
    fn carry_plane(&mut self, d: usize) {
        let delivery = &self.deliveries[d];
        let Some(u) = delivery.plane else {
            return;
        };
        let (position, previous, facing) = (delivery.position, delivery.previous, delivery.facing);
        let gone = delivery.left;
        let unit = &mut self.units[u];
        (unit.position, unit.previous, unit.facing) = (position, previous, facing);
        if let Some(time) = gone.filter(|_| unit.left.is_none()) {
            unit.left = Some(crate::Left::Disbanded(time));
            unit.aloft = false;
        }
    }

    /// Flies the delivery at `d` on along its leg: over where it drops
    /// what it brings, letting each go as it's due, then home, the way
    /// every plane's legs are laid ([airfields#leg-path]).
    ///
    /// [airfields#leg-path]: ../../../docs/spec/airfields.toml
    fn fly(&mut self, d: usize) {
        let (now, seconds) = (self.time, self.step());
        let delivery = &self.deliveries[d];
        let members = self.carrying(&delivery.load);
        let top = self.plane_speed(delivery.owner, &delivery.airlift);
        let dropping = delivery.released < members;
        let delivery = &mut self.deliveries[d];
        // A circle flown long enough is laid again.
        if !dropping && (!delivery.homeward || delivery.leg.stale(now)) {
            delivery.lay_leg(false, top, top, now);
        }
        let flown = delivery.leg.fly(seconds);
        let [x, y, z] = flown.at;
        delivery.previous = delivery.position;
        delivery.position = [x, y];
        delivery.height = z - delivery.level;
        delivery.speed = flown.speed.max(CREEP);
        if !dropping {
            delivery.position = self.pathing.inside([x, y]);
            if let Some(way) = crate::normalised([flown.way[0], flown.way[1]]) {
                delivery.facing = way;
            }
            if flown.done {
                delivery.left = Some(now);
            }
            return;
        }
        delivery.held = delivery.held.map(|h| h + seconds);
        if let Some(past) = delivery.due(flown.done, seconds) {
            self.release(d, past);
            let delivery = &mut self.deliveries[d];
            delivery.held = Some(past / delivery.speed);
            // Slowing to half speed by its next mark.
            let dropping = delivery.released < members;
            delivery.lay_leg(dropping, top / 2.0, top, now);
        }
    }

    /// Lets go the next of what the delivery at `d` brings, `past` short
    /// of where the tick has it, putting its organization on the map with the
    /// first.
    fn release(&mut self, d: usize, past: f32) {
        let cargo = self.deliveries[d].carried().cloned();
        if let Some(Cargo::Building(building)) = cargo {
            return self.release_building(d, *building, past);
        }
        if let Some(Cargo::Organization(mut cargo)) = cargo {
            let (owner, name) = (self.deliveries[d].owner, self.deliveries[d].name.clone());
            let delivery = &self.deliveries[d];
            let (target, line, hq) = (delivery.target, delivery.line, delivery.hq);
            let back = line.map(|c| -c);
            let stand = match self.refused_its_name(owner, &cargo, &name) {
                true => None,
                false => self.banner_spot(owner, &cargo, target, line, back),
            };
            let Some(stand) = stand else {
                let delivery = &mut self.deliveries[d];
                // None of it's left to let go, in a save either.
                delivery.released = cargo.members.len();
                delivery.load = Load::Lost(cargo.template);
                return;
            };
            cargo.owner = owner;
            cargo.place(stand, line);
            let r = self.add_new_organization(*cargo);
            let organization = &mut self.organizations[r];
            (organization.position, organization.facing) = (stand, line);
            (organization.hq, organization.arriving) = (hq, true);
            // With its aircraft, so out of supply from the start.
            organization.in_supply = false;
            for &u in &organization.units {
                self.units[u].awaited = true;
            }
            self.deliveries[d].load = Load::Organization(r);
            self.deliveries[d].appeared = stand;
            self.name_delivered(r, name);
            log::debug!(
                "{} {} dropping from {} {}",
                self.organizations[r].template,
                self.organizations[r].id,
                self.deliveries[d].template,
                self.deliveries[d].id
            );
        }
        let delivery = &mut self.deliveries[d];
        let Some(r) = delivery.organization() else {
            return;
        };
        let u = self.organizations[r].units[delivery.released];
        // Disbanded since, it has no more to come.
        if self.units[u].left.is_some() {
            delivery.released = self.organizations[r].units.len();
            return;
        }
        let (line, appeared) = (delivery.line, delivery.appeared);
        let at = delivery.drop_point(past);
        delivery.released += 1;
        // Its marks are set by its plain speed.
        delivery.mark += delivery.airlift.delay * delivery.airlift.speed;
        let (from, aimed) = self.drop_fall(d, &self.units[u].template, at);
        let shape = self.units[u].shape;
        // One with nowhere to land within reach never arrives.
        let Some(lands) = self.landing(aimed, line, shape) else {
            return;
        };
        // On the map from here, there to be shot at, though not to act.
        let full = self.max_health(u);
        let unit = &mut self.units[u];
        (unit.awaited, unit.health) = (false, full);
        unit.stand_at(at, line);
        unit.descent = Some(Descent::new(from, at, lands));
        self.join_side(self.units[u].id);
        self.score_made(u);
        // Its organization is where its leader is: from when he's let go,
        // formed around where he comes down, unless it's been sent on.
        let organization = &self.organizations[r];
        let leads = organization.primary_unit() == Some(u);
        if leads && organization.position == appeared {
            let organization = &mut self.organizations[r];
            (organization.position, organization.banner) = (lands, crate::Banner::at(lands));
            self.take_places(r);
        }
    }

    /// Lets go `building`, which the delivery at `d` brings, `past` short
    /// of where the tick has it: on the map from here, in nothing's way
    /// until it's down.
    fn release_building(&mut self, d: usize, mut building: map::Building, past: f32) {
        let delivery = &mut self.deliveries[d];
        delivery.released += 1;
        let (line, at) = (delivery.line, delivery.drop_point(past));
        let (from, lands) = self.drop_fall(d, &building.template, at);
        (building.owner, building.position, building.facing) = (self.deliveries[d].owner, at, line);
        let footprint = building.obstacle.take();
        let b = self.buildings.len();
        self.add_buildings(&[building]);
        // Its zone waits for its own beat.
        self.buildings[b].supply.judged = true;
        self.buildings[b].descent = Some(Descent::new(from, at, lands));
        let delivery = &mut self.deliveries[d];
        delivery.load = Load::Building(b, footprint);
        log::debug!(
            "{} {} dropping from {} {}",
            self.buildings[b].template,
            self.buildings[b].id,
            delivery.template,
            delivery.id
        );
    }

    /// Brings down the buildings deliveries have dropped. Each looks for
    /// room as it lands, and one that finds none is taken off the map;
    /// one destroyed on the way down lands where it was going, its remains
    /// starting there.
    fn descend_buildings(&mut self) {
        // Each step what falls drops faster by gravity times the step's
        // length squared.
        let fallen = self.rules.gravity * self.step() * self.step();
        for d in 0..self.deliveries.len() {
            let Some(b) = self.deliveries[d].building() else {
                continue;
            };
            let building = &mut self.buildings[b];
            let Some(mut descent) = building.descent else {
                continue;
            };
            let destroyed = matches!(building.state, crate::State::Destroyed(_));
            if building.gone() && !destroyed {
                building.descent = None;
                continue;
            }
            if let Some(at) = descent.fall(fallen) {
                (building.position, building.descent) = (at, Some(descent));
                continue;
            }
            building.descent = None;
            if destroyed {
                (building.position, building.landed) = (descent.lands, Some(self.time));
                continue;
            }
            let footprint = match &mut self.deliveries[d].load {
                Load::Building(_, footprint) => footprint.take(),
                _ => None,
            };
            let line = self.deliveries[d].line;
            let shape = footprint.as_ref().map(|o| o.shape);
            // What it lands on stays in its way, so units count against it.
            let units = self.unit_spots(|_| true);
            let clear = |at: [f32; 2]| {
                let spot = spot(at, line, shape);
                self.clear(&spot) && self.pathing.room_for(&spot, Domain::Land, &units)
            };
            let Some(at) = self.landing_where(descent.lands, line, clear) else {
                log::debug!(
                    "{} {} found no room to land",
                    self.buildings[b].template,
                    self.buildings[b].id
                );
                self.remove(b, crate::State::Sold(self.time));
                continue;
            };
            let building = &mut self.buildings[b];
            building.position = at;
            if let Some(mut o) = footprint {
                (o.position, o.facing) = (at, building.facing);
                self.pathing.block(&o);
                self.clear_under(&o);
                self.put_over_units(&o);
                self.buildings[b].obstacle = Some(o);
            }
        }
    }

    /// The clear spot nearest `aimed` for something of `shape` to land
    /// on: there, else the first clear of the points on rings around it,
    /// nearest ring first, each ring's from the one along `line` round
    /// clockwise seen from above.
    fn landing(&self, aimed: [f32; 2], line: [f32; 2], shape: Option<Shape>) -> Option<[f32; 2]> {
        self.landing_where(aimed, line, |at| self.clear(&spot(at, line, shape)))
    }

    /// As [`World::landing`], for spots `clear` says are clear.
    fn landing_where(
        &self,
        aimed: [f32; 2],
        line: [f32; 2],
        clear: impl Fn([f32; 2]) -> bool,
    ) -> Option<[f32; 2]> {
        let clear = |at: [f32; 2]| clear(at).then_some(at);
        let rings = (1..=RINGS).flat_map(|ring| (0..RING).map(move |i| (ring as f32, i as f32)));
        let around = rings.map(|(radius, i)| {
            let angle = i * FRAC_PI_4;
            let offset = [radius * libm::sinf(angle), radius * libm::cosf(angle)];
            map::from_local(aimed, line, offset)
        });
        clear(aimed).or_else(|| around.into_iter().find_map(clear))
    }

    /// Brings down what's been dropped, straight from where it was let
    /// go to where it lands, where it makes for its place in its
    /// organization, or, killed on the way, its remains start again, its
    /// on-death ability going off again.
    fn descend(&mut self) {
        let fallen = self.rules.gravity * self.step() * self.step();
        let now = self.time;
        for u in 0..self.units.len() {
            let unit = &mut self.units[u];
            let Some(mut descent) = unit.descent else {
                continue;
            };
            if unit.left.is_some() {
                unit.descent = None;
                continue;
            }
            if let Some(at) = descent.fall(fallen) {
                (unit.position, unit.descent) = (at, Some(descent));
                continue;
            }
            let facing = unit.facing;
            unit.stand_at(descent.lands, facing);
            unit.previous = unit.position;
            unit.descent = None;
            if unit.died.is_some() {
                unit.landed = Some(now);
                self.set_off_death(crate::Target::Unit(u));
                continue;
            }
            // Down, it plays its landing, and makes for its place in its
            // organization's formation.
            let summon =
                (self.animations_in(u, self.units[u].stance.as_ref())).and_then(|set| set.summon);
            if let Some(seconds) = summon {
                self.units[u].summoning_till = now + (seconds.max(0.0));
            }
            let unit = &self.units[u];
            let organization = &self.organizations[unit.organization];
            let p = organization.slot_of(u).unwrap_or(0);
            let (place, facing) = (organization.place_of(p), organization.facing);
            self.take_place(u, place, facing, false);
        }
    }
}

/// The ground something of `shape` takes up standing at `at`.
pub(crate) fn spot(at: [f32; 2], facing: [f32; 2], shape: Option<Shape>) -> Obstacle {
    let shape = shape.unwrap_or(Shape::Point);
    Obstacle {
        position: at,
        facing,
        shape,
        soft: shape,
    }
}

crate::hash::digest!(Delivery {
    id, template, owner, position, previous, facing, height, level, attitude, target, appeared, hq, load,
    paid, left, entry, line, mark, leg, homeward, speed, released, held, plane, plunge, down, name,
} skip {
    // Its template's.
    airlift,
});

crate::hash::digest!(Plunge { across, sinking });

crate::hash::digest!(Descent {
    height,
    previous,
    from,
    start,
    lands
});

#[cfg(test)]
pub(crate) mod tests {
    use data::{Fall, Id};

    use crate::testing::*;
    use crate::{Command, Notice, Refused, World, distance};

    /// [`headquarters`], which can also have a [`raised_company`] flown
    /// in by a plane like the game's, taking a second to send for it.
    pub(crate) fn airfield() -> World {
        let mut w = headquarters();
        let mut company = raised_company(&mut w, 1);
        // Three abreast, led by the last one out on the right.
        company.formations[0].offsets = vec![[-2.0, 0.0], [-1.0, 0.0], [0.0, 0.0]];
        company.primary = Some(2);
        recruits(&mut w, "house", company, 1.0);
        w.rules.airlifts.insert(Id::from("company"), airlift());
        let fall = Fall {
            height: 2.0,
            drag: 0.0,
        };
        w.rules.falls.insert(Id::from("soldier"), fall);
        w
    }

    #[test]
    fn a_trigger_flies_in_from_its_own_place_and_names_what_it_drops() {
        let mut w = airfield();
        let company = Id::from("company");
        assert!(!w.fly_in_named(1, &Id::from("house"), [5.0, 5.0], [30.0, 30.0], "x"));
        assert!(w.fly_in_named(1, &company, [5.0, 5.0], [30.0, 30.0], "Reinforcements"));
        assert_eq!(w.deliveries[0].entry, [5.0, 5.0]);
        assert_eq!(w.deliveries[0].hq, None);
        run_until(&mut w, 60.0, |w| w.deliveries[0].organization().is_some());
        let r = w.deliveries[0].organization().unwrap();
        let named = ("Reinforcements".to_string(), w.organizations[r].id);
        assert!(w.triggers.names.contains(&named));
        // Nothing's posted as recruited.
        assert!(
            !w.notices
                .iter()
                .any(|n| matches!(n, Notice::Recruited { .. }))
        );
    }

    #[test]
    fn a_regiment_whose_name_is_taken_as_it_would_drop_never_appears() {
        // `deliveries#trigger-delivery-name`
        let mut w = airfield_with_plane();
        let company = Id::from("company");
        for _ in 0..2 {
            assert!(w.fly_in_named(1, &company, [5.0, 5.0], [60.0, 60.0], "Relief"));
        }
        // One on its way takes no name.
        assert!(!w.name_taken("relief"));
        let before = w.organizations.len();
        run_until(&mut w, 60.0, |w| w.deliveries[1].released > 0);
        let dropped = w.deliveries[0].organization().unwrap();
        assert_eq!(w.deliveries[1].organization(), None);
        let refused = Notice::NotCreated {
            player: 1,
            template: company.clone(),
        };
        assert_eq!(w.notices.iter().filter(|n| **n == refused).count(), 1);
        // Saved now, it still has nothing to let go once loaded.
        let mut loaded = w.clone();
        let saved = saved_plane(&w, 1);
        loaded.deliveries.clear();
        loaded.resume_deliveries(&[saved]);
        loaded.triggers.names.clear();
        for (w, d) in [(&mut w, 1), (&mut loaded, 0)] {
            run_until(w, 120.0, |w| w.deliveries[d].left.is_some());
            assert_eq!(w.deliveries[d].organization(), None);
        }
        let companies = |w: &World| {
            (w.organizations[before..].iter())
                .filter(|o| o.template == company)
                .count()
        };
        assert_eq!((companies(&w), companies(&loaded)), (1, 1));
        let holder = w.organizations[dropped].id;
        assert_eq!(w.triggers.names, [("Relief".to_string(), holder)]);
    }

    /// `w` with a rock of `radius` at `at`.
    fn with_rock(w: &mut World, at: [f32; 2], radius: f32) {
        let shape = data::Shape::Circle { radius };
        w.scenery.push(super::spot(at, [0.0, 1.0], Some(shape)));
    }

    #[test]
    fn a_regiment_dropped_on_a_blocked_spot_appears_back_towards_the_plane() {
        // `deliveries#regiment-appears`
        let mut w = airfield();
        let to = [60.0, 40.0];
        assert!(w.fly_in_named(1, &Id::from("company"), [5.0, 40.0], to, ""));
        with_rock(&mut w, to, 1.2);
        run_until(&mut w, 60.0, |w| w.deliveries[0].organization().is_some());
        let r = w.deliveries[0].organization().unwrap();
        assert!(near(w.organizations[r].position, [58.0, 40.0]));
        assert_eq!(w.organizations[r].facing, [1.0, 0.0]);
        // It still forms up round where its leader lands.
        run_until(&mut w, 60.0, |w| w.deliveries[0].released == 3);
        let leader = w.organizations[r].primary_unit().unwrap();
        let lands = w.units[leader].descent.expect("falling").lands();
        assert_eq!(w.organizations[r].position, lands);
    }

    #[test]
    fn a_regiment_saved_mid_drop_where_it_appeared_forms_up_round_its_leader() {
        let mut w = airfield_with_plane();
        let to = [60.0, 40.0];
        assert!(w.fly_in_named(1, &Id::from("company"), [5.0, 40.0], to, ""));
        with_rock(&mut w, to, 1.2);
        run_until(&mut w, 60.0, |w| w.deliveries[0].released == 1);
        let r = w.deliveries[0].organization().unwrap();
        let saved = saved_plane(&w, 0);
        w.deliveries.clear();
        w.resume_deliveries(&[saved]);
        run_until(&mut w, 60.0, |w| w.deliveries[0].released == 3);
        let leader = w.organizations[r].primary_unit().unwrap();
        let lands = w.units[leader].descent.expect("falling").lands();
        assert_eq!(w.organizations[r].position, lands);
    }

    #[test]
    fn a_regiment_sent_on_with_all_those_out_dead_still_goes() {
        let mut w = airfield();
        assert!(w.fly_in_named(1, &Id::from("company"), [5.0, 40.0], [60.0, 40.0], ""));
        run_until(&mut w, 60.0, |w| w.deliveries[0].released == 2);
        w.kill(0);
        w.kill(1);
        let to = [60.0, 65.0];
        move_to(&mut w, 1, 0, to);
        run(&mut w, 30.0);
        assert!(distance(w.units[2].position, to) < 1.0);
    }

    #[test]
    fn a_regiment_with_no_open_spot_to_drop_at_never_appears() {
        // `deliveries#regiment-appears`
        let mut w = airfield_with_plane();
        let (company, entry) = (Id::from("company"), [5.0, 5.0]);
        assert!(w.fly_in_named(1, &company, entry, [60.0, 60.0], "Relief"));
        with_rock(&mut w, [60.0, 60.0], 8.0);
        let before = w.organizations.len();
        run_until(&mut w, 60.0, |w| w.deliveries[0].left.is_some());
        let refused = Notice::NotCreated {
            player: 1,
            template: company,
        };
        assert_eq!(w.notices.iter().filter(|n| **n == refused).count(), 1);
        assert_eq!(w.deliveries[0].organization(), None);
        assert_eq!(w.organizations.len(), before);
        assert!(!w.name_taken("Relief"));
        assert!(distance(w.deliveries[0].position, entry) < 0.5);
    }

    #[test]
    fn a_plane_made_at_the_edge_sets_out_at_full_speed() {
        let mut w = airfield();
        let company = Id::from("company");
        assert!(w.fly_in_named(1, &company, [5.0, 5.0], [60.0, 60.0], "x"));
        let top = w.deliveries[0].airlift.speed;
        w.tick();
        let flown = w.deliveries[0].flown();
        assert!(
            (flown - top * crate::TICK).abs() < 1e-4,
            "{flown} against {top}"
        );
    }

    #[test]
    fn planes_fly_at_the_top_speed_their_sides_technologies_give_them() {
        let flown = |superchargers: bool| {
            let mut w = airfield();
            w.rules.kinds.insert("plane".into(), kind(&["aircraft"]));
            let effect = data::CombatEffect {
                speed: 0.25,
                requires: vec!["aircraft".into()],
                ..data::CombatEffect::default()
            };
            w.rules
                .combat_effects
                .insert("superchargers".into(), effect);
            if superchargers {
                w.grant(1, Id::from("superchargers"));
            }
            w.apply(1, deliver([40.0, 20.0])).unwrap();
            run_until(&mut w, 60.0, |w| !w.deliveries.is_empty());
            run(&mut w, 1.0);
            (w.deliveries[0].flown(), w.deliveries[0].mark)
        };
        let ((plain, plain_mark), (fast, fast_mark)) = (flown(false), flown(true));
        assert!(fast > plain, "{fast} against {plain}");
        // Faster, it lets go further back, to drop round the same place.
        assert!(fast_mark < plain_mark);
    }

    /// [`airfield`] whose plane is a unit of its own, of 500 health,
    /// that blasts 150 within 5 of where it comes down.
    fn airfield_with_plane() -> World {
        let mut w = airfield();
        let mut plane = truck();
        plane.template = "plane".into();
        plane.unpacks = None;
        let mut blast = rifle(0.0, 150.0);
        (blast.area, blast.spell) = (5.0, true);
        let mut fighter = soldier(Vec::new());
        (fighter.health, fighter.flags) = (500.0, vec![Id::from("air")]);
        fighter.on_death = Some(blast);
        let m = &mut plane.members[0];
        (m.template, m.fighter) = ("plane".into(), Some(fighter));
        w.rules.raisable.insert(Id::from("plane"), plane);
        w
    }

    #[test]
    fn a_resigned_sides_plane_flies_on_but_what_it_drops_goes() {
        // `deliveries#delivery-side-resigns`, `deliveries#delivered-after-resigning`
        let mut w = airfield_with_plane();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        run_until(&mut w, 60.0, |w| {
            w.deliveries.first().is_some_and(|d| d.released == 1)
        });
        let u = w.deliveries[0].plane.expect("a plane");
        let r = w.deliveries[0].organization().unwrap();
        // It holds no place at an HQ, which would keep it.
        w.organizations[r].hq = None;
        w.fates.get_mut(&1).unwrap().resigned = true;
        run_until(&mut w, 2.5, |w| w.destroyed(r));
        assert!(w.gone_for_good(r));
        run(&mut w, 1.0);
        assert!(w.units[u].alive());
        let units = w.organizations[r].units.clone();
        assert!(
            units
                .iter()
                .all(|&u| !w.units[u].alive() && w.units[u].descent.is_none())
        );
        run_until(&mut w, 60.0, |w| w.deliveries[0].left.is_some());
        assert!(!w.units[u].alive() && w.destroyed(r));
    }

    #[test]
    fn a_plane_shot_down_falls_on_and_blasts_where_it_comes_down() {
        let mut w = airfield_with_plane();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        while w.deliveries.is_empty() || w.deliveries[0].speed < 6.0 {
            w.tick();
        }
        let u = w.deliveries[0].plane.expect("a plane");
        assert!(w.units[u].alive() && w.units[u].in_air());
        assert_eq!(w.units[u].position, w.deliveries[0].position);
        // No order moves it.
        let r = w.units[u].organization;
        assert!(!w.commands(1, r));
        // An enemy at the crash site and one well away.
        let near = w
            .raise(&Id::from("truck"), 2, [1.0, 1.0], [0.0, 1.0])
            .unwrap();
        let far = w
            .raise(&Id::from("truck"), 2, [38.0, 38.0], [0.0, 1.0])
            .unwrap();
        let (near, far) = (
            w.organizations[near].units[0],
            w.organizations[far].units[0],
        );
        let speed = w.deliveries[0].speed;
        let kill = crate::combat::Hit::strike(crate::Target::Unit(u), 1000.0, 2, None);
        w.land(kill);
        assert!(!w.units[u].alive());
        // Whatever it carried is lost with it.
        w.tick();
        assert_eq!(w.deliveries[0].cargo(), None);
        assert!(w.bound_for(0).next().is_none());
        let mut dives = Vec::new();
        let (started, shot_at) = (w.time, w.deliveries[0].position);
        while w.deliveries[0].down.is_none() {
            assert!(w.time - started < 25.0, "still falling");
            // Its remains wait for it to come down, falling as it goes.
            assert!(w.unit_remains(u).is_none());
            assert_eq!(w.stance_states(u), ["dead", "falling"]);
            dives.push(w.deliveries[0].dive());
            w.units[near].position = w.deliveries[0].position;
            w.tick();
        }
        // Diving ever more steeply, on at the speed it was going.
        assert!(dives.windows(2).all(|d| d[1] > d[0]));
        let seconds = w.time - started;
        let on = distance(shot_at, w.units[u].position);
        assert!(
            (on - speed * seconds).abs() < speed * 0.1,
            "{on} in {seconds}s at {speed}"
        );
        // Down the 16 from its height to its taxi height in about 4s.
        assert!((3.0..5.0).contains(&seconds), "{seconds}s");
        let landed = w.units[u].landed.expect("down");
        assert_eq!(w.unit_remains(u).expect("down").sinking, landed);
        let (taxi, dive) = w.crashed(u).expect("down");
        assert_eq!(
            (taxi, dive),
            (w.deliveries[0].airlift.taxi_height, w.deliveries[0].dive())
        );
        assert!(dive > 0.0);
        assert!(!w.units[u].in_air() && w.stance_states(u) == ["dead"]);
        // A spell, its full 150 kills the one there outright.
        assert!(!w.units[near].alive() && w.units[far].health == 100.0);
    }

    #[test]
    fn a_plane_whose_death_outlasts_its_fall_sets_off_its_on_death_ability_only_as_it_hits() {
        // `combat#death-ability-and-remains`
        let mut w = airfield_with_plane();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        while w.deliveries.is_empty() || w.deliveries[0].speed < 6.0 {
            w.tick();
        }
        let u = w.deliveries[0].plane.expect("a plane");
        let enemy = w
            .raise(&Id::from("truck"), 2, [1.0, 1.0], [0.0, 1.0])
            .unwrap();
        let enemy = w.organizations[enemy].units[0];
        w.units[enemy].health = 1000.0;
        let kill = crate::combat::Hit::strike(crate::Target::Unit(u), 1000.0, 2, None);
        w.land(kill);
        let died = w.units[u].died.expect("dead");
        // A death the data gave it, longer than its fall.
        w.units[u].dying = 10.0;
        while w.deliveries[0].down.is_none() {
            w.units[enemy].position = w.deliveries[0].position;
            w.tick();
        }
        assert!(w.time < died + w.units[u].dying);
        assert_eq!(w.units[enemy].health, 850.0);
        while w.time <= died + w.units[u].dying {
            w.tick();
        }
        assert_eq!(w.units[enemy].health, 850.0);
    }

    #[test]
    fn only_what_can_hit_air_engages_and_shoots_at_a_plane_flying_over() {
        let mut w = airfield_with_plane();
        // Gunners of player 2's beside its way in, one with a rifle that
        // can hit aircraft and one with one that can't.
        let gunner = |air: bool| {
            let mut gun = rifle(20.0, 100.0);
            gun.recharge = 0.5;
            let targets = &mut gun.targets;
            // Leaving the airfield be.
            targets.excluded.push(Id::from("building"));
            match air {
                true => targets.required.push(Id::from("air")),
                false => targets.excluded.push(Id::from("air")),
            }
            let mut o = truck();
            (o.template, o.unpacks) = (if air { "flak" } else { "rifles" }.into(), None);
            (o.control_range, o.operational_range) = (Some(18.0), Some(34.0));
            o.formations[0].aggressive = true;
            // A regiment of one, as a lone unit engages nothing.
            o.members[0].template = "gunner".into();
            o.members[0].fighter = Some(soldier(vec![gun]));
            o
        };
        for (air, at) in [(true, [6.0, 33.0]), (false, [6.0, 6.0])] {
            let o = gunner(air);
            let template = o.template.clone();
            w.rules.raisable.insert(template.clone(), o);
            w.raise(&template, 2, at, [0.0, 1.0]).unwrap();
        }
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        run(&mut w, 2.0);
        let u = w.deliveries[0].plane.expect("a plane");
        let r = w.units[u].organization;
        let fired = |w: &World, gunner: usize| w.units[w.organizations[gunner].units[0]].shot;
        let mut engaged = [false; 2];
        for _ in 0..(16.0 / crate::TICK) as u32 {
            for (g, e) in engaged.iter_mut().enumerate() {
                *e |= w.organizations[g]
                    .engaged
                    .contains(&crate::Piece::Organization(r));
            }
            w.tick();
        }
        assert_eq!(engaged, [true, false]);
        assert!(fired(&w, 0).is_some() && fired(&w, 1).is_none());
        assert!(w.units[u].health < 500.0);
    }

    #[test]
    fn men_coming_down_can_be_shot_but_dont_fight_and_the_dead_land_as_remains() {
        let mut w = airfield();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        while w.units.first().is_none_or(|u| u.descent.is_none()) {
            w.tick();
        }
        let man = 0;
        w.rules.remains.insert("soldier".into(), [5.0, 3.0]);
        // Dying on the ground standing, and under his parachute as he
        // falls.
        let die = |ids: &str| data::Death {
            ids: ids.into(),
            filter: data::ANY_DAMAGE,
            threshold: 0.0,
            weight: 1.0,
            length: 1.0,
        };
        let falling = data::Stance {
            ids: "falling".into(),
            health: 1.0,
            states: vec!["falling".into()],
            property: None,
            look: Some("falling".into()),
        };
        w.rules.stances.insert("soldier".into(), vec![falling]);
        let mut sets = plays(vec![die("die_standing")]);
        sets.extend(plays(vec![die("die_falling")]));
        sets[1].look = Some("falling".into());
        w.rules.animation_sets.insert("soldier".into(), sets);
        w.units[man].fighter = Some(soldier(vec![rifle(30.0, 10.0)]));
        w.raise(&Id::from("truck"), 2, [30.0, 20.0], [0.0, 1.0])
            .unwrap();
        w.tick();
        let unit = &w.units[man];
        assert!(unit.alive() && unit.target.is_none());
        let kill = crate::combat::Hit::strike(crate::Target::Unit(man), 1000.0, 2, None);
        w.land(kill);
        let died = w.units[man].died.expect("dead");
        w.tick();
        assert_eq!(w.units[man].death, Some(Id::from("die_falling")));
        // Dead, he comes down all the same, falling till he's down, and
        // lies where he lands.
        while w.units[man].descent.is_some() {
            assert!(w.unit_remains(man).is_none());
            assert_eq!(w.stance_states(man), ["dead", "falling"]);
            w.tick();
        }
        assert_eq!(w.stance_states(man), ["dead"]);
        let landed = w.units[man].landed.expect("landed");
        assert!(landed > died);
        let rot = 5.0;
        assert_eq!(w.unit_remains(man).expect("down").sinking, landed + rot);
        assert!(!w.units[man].moving());
    }

    /// A man coming down, killed under his parachute by a death of
    /// `length` seconds, with a blast of 10 that reaches the enemy
    /// wherever he is; and that enemy, and the game time he died.
    fn killed_coming_down_with_a_blast(length: f32) -> (World, usize, usize, f32) {
        let mut w = airfield();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        while w.units.first().is_none_or(|u| u.descent.is_none()) {
            w.tick();
        }
        let man = 0;
        let falling = data::Stance {
            ids: "falling".into(),
            health: 1.0,
            states: vec!["falling".into()],
            property: None,
            look: Some("falling".into()),
        };
        w.rules.stances.insert("soldier".into(), vec![falling]);
        // Falling has no set of its own, so he dies from his plain one.
        let mut sets = plays(vec![data::Death {
            ids: "die1".into(),
            filter: data::ANY_DAMAGE,
            threshold: 0.0,
            weight: 1.0,
            length,
        }]);
        sets.extend(plays(Vec::new()));
        sets[1].look = Some("kneel".into());
        w.rules.animation_sets.insert("soldier".into(), sets);
        let mut blast = rifle(0.0, 10.0);
        (blast.area, blast.spell) = (100.0, true);
        let mut fighter = soldier(Vec::new());
        fighter.on_death = Some(blast);
        w.units[man].fighter = Some(fighter);
        let enemy = w
            .raise(&Id::from("truck"), 2, [30.0, 20.0], [0.0, 1.0])
            .unwrap();
        let enemy = w.organizations[enemy].units[0];
        let kill = crate::combat::Hit::strike(crate::Target::Unit(man), 1000.0, 2, None);
        w.land(kill);
        let died = w.units[man].died.expect("dead");
        assert_eq!(w.units[enemy].health, 100.0);
        (w, man, enemy, died)
    }

    #[test]
    fn a_man_killed_coming_down_sets_off_his_on_death_ability_as_his_death_ends_and_as_he_lands() {
        let (mut w, man, enemy, died) = killed_coming_down_with_a_blast(1.0);
        let mut healths = Vec::new();
        while w.units[man].descent.is_some() {
            w.tick();
            healths.push((w.time - crate::TICK - died, w.units[enemy].health));
        }
        let played = 1.0;
        let landed = w.units[man].landed.expect("landed");
        assert!(landed > died + played);
        for (since, health) in healths {
            let expected = match since {
                s if s < played => 100.0,
                s if s < landed - died => 90.0,
                _ => 80.0,
            };
            assert_eq!(health, expected, "{since} ticks after his death");
        }
    }

    #[test]
    fn a_man_down_plays_his_landing_from_the_moment_he_touches_down() {
        let mut w = airfield();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        while w.units.first().is_none_or(|u| u.descent.is_none()) {
            w.tick();
        }
        let mut sets = plays(Vec::new());
        sets[0].summon = Some(1.0);
        w.rules.animation_sets.insert("soldier".into(), sets);
        while w.units[0].descent.is_some() {
            w.tick();
        }
        assert_eq!(w.units[0].summoning_till, w.time - crate::TICK + 1.0);
    }

    #[test]
    fn a_man_setting_off_during_his_landing_stays_summoning() {
        let mut w = airfield();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        while w.units.first().is_none_or(|u| u.descent.is_none()) {
            w.tick();
        }
        let mut sets = plays(Vec::new());
        sets[0].summon = Some(10.0);
        w.rules.animation_sets.insert("soldier".into(), sets);
        while w.units[0].descent.is_some() {
            w.tick();
        }
        let (at, r) = (w.units[0].position, w.units[0].organization);
        crate::testing::move_to(&mut w, 1, r, [at[0] - 10.0, at[1]]);
        crate::testing::run_until(&mut w, 5.0, |w| w.units[0].position != at);
        assert_eq!(w.units[0].summoning_till, f32::INFINITY);
    }

    #[test]
    fn a_man_down_before_his_death_ends_sets_off_his_on_death_ability_again_as_it_does() {
        // `combat#paratrooper-death-animation`
        let length = 60.0;
        let (mut w, man, enemy, died) = killed_coming_down_with_a_blast(length);
        w.rules.remains.insert("soldier".into(), [5.0, 3.0]);
        while w.units[man].descent.is_some() {
            assert_eq!(w.units[enemy].health, 100.0);
            w.tick();
        }
        let played = died + length;
        assert!(w.units[man].landed.expect("landed") < played);
        while w.time <= played {
            assert_eq!(w.units[enemy].health, 90.0);
            w.tick();
        }
        assert_eq!(w.units[enemy].health, 80.0);
        let rot = 5.0;
        assert_eq!(w.unit_remains(man).expect("down").sinking, played + rot);
    }

    #[test]
    fn a_man_down_on_the_tick_his_death_ends_sets_off_his_on_death_ability_twice() {
        // `combat#paratrooper-death-animation`
        let length = 60.0;
        let landed = {
            let (mut w, man, ..) = killed_coming_down_with_a_blast(length);
            while w.units[man].descent.is_some() {
                w.tick();
            }
            w.units[man].landed.expect("landed")
        };
        let (mut w, man, enemy, died) = killed_coming_down_with_a_blast(length);
        w.units[man].dying = landed - died;
        while w.units[man].descent.is_some() {
            assert_eq!(w.units[enemy].health, 100.0);
            w.tick();
        }
        assert_eq!(w.units[man].landed, Some(landed));
        assert_eq!(w.units[enemy].health, 80.0);
    }

    #[test]
    fn a_regiment_whose_every_man_is_killed_coming_down_leaves_at_once() {
        let mut w = airfield();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        let released = |w: &World| w.deliveries.first().map_or(0, |d| d.released);
        let kill = |w: &mut World, u: usize| {
            let hit = crate::combat::Hit::strike(crate::Target::Unit(u), 1000.0, 2, None);
            w.land(hit);
        };
        while released(&w) < 1 {
            w.tick();
        }
        let r = w.deliveries[0].organization().expect("dropping");
        let members = w.organizations[r].units.clone();
        assert!(members.len() > 1);
        // Those still to be let go are still to come.
        kill(&mut w, members[0]);
        assert!(!w.destroyed(r) && w.organization_on_map(r));
        while released(&w) < members.len() {
            w.tick();
        }
        for &u in &members[1..] {
            assert!(w.units[u].descent.is_some());
            kill(&mut w, u);
        }
        assert!(w.organizations[r].arriving);
        assert!(w.destroyed(r) && !w.organization_on_map(r));
    }

    #[test]
    fn paratroopers_are_out_of_supply_until_the_last_is_let_go() {
        let mut w = airfield();
        (w.rules.supplies).insert(Id::from("house"), crate::testing::supply(100.0, false, 0.0));
        let logistics = data::Logistics {
            detached: true,
            ..crate::testing::logistics(None)
        };
        w.rules.logistics.insert(Id::from("company"), logistics);
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        let out =
            |w: &World| (w.deliveries.first()).and_then(|d| Some((d.organization()?, d.released)));
        while out(&w).is_none_or(|(_, released)| released < 3) {
            w.tick();
            if let Some((r, _)) = out(&w).filter(|&(_, released)| released < 3) {
                assert!(w.with_transport(r) && !w.organizations[r].in_supply);
            }
        }
        // The last let go is still coming down, but it's done with the plane.
        let (r, _) = out(&w).unwrap();
        let members = &w.organizations[r].units;
        assert!(members.iter().any(|&u| w.units[u].descent.is_some()));
        assert!(!w.with_transport(r));
        run(&mut w, 1.0);
        assert!(w.organizations[r].in_supply);
    }

    /// What a save keeps of the delivery at `d`'s plane, as this
    /// project's saves write it.
    fn saved_plane(w: &World, d: usize) -> map::Aloft {
        use tgck::map::{
            Aircraft, AircraftMind, Block, DropRun, Flight, FlightStates, MindBase, Transport,
            Updatable,
        };
        let run = w.saved_run(d);
        let delivery = &w.deliveries[d];
        let u = delivery.plane.unwrap();
        let [x, y] = w.units[u].position;
        let idle = Updatable { version: 1, id: -1 };
        map::Aloft {
            id: w.units[u].id,
            template: w.units[u].template.clone(),
            kingdom: delivery.owner,
            at: [x, y, delivery.level + delivery.height],
            facing: delivery.facing,
            aircraft: Aircraft {
                version: 3,
                flight: Some(Flight {
                    low: false,
                    speed: run.path.target_speed / run.top,
                    height: 1.0,
                    unused: [0.0; 3],
                    path: run.path,
                    circling: run.circling,
                    old: None,
                    sorties: [0; 3],
                    old2: None,
                }),
                updatable: idle,
            },
            mind: AircraftMind {
                version: 3,
                base: MindBase {
                    updatable: idle,
                    version: 3,
                    denizen_jobs: 0,
                    home: 0,
                    commands: Vec::new(),
                    attack_target: 0,
                    states: vec!["aai_transport".into()],
                    command: None,
                },
                states: Some(FlightStates {
                    sortie: 0,
                    fly: Block::unused(2),
                    guard: Block::unused(0),
                    recon: Block::unused(0),
                    escort: Block::unused(0),
                    attack: Block::unused(0),
                    home: Block::unused(0),
                    take_off: Block::unused(0),
                    landing: Block::unused(0),
                    waiting: Block::unused(0),
                    delivery: Some(Block {
                        activity: 2,
                        version: 0,
                        state: DropRun {
                            started: run.released > 0,
                            to: delivery.target,
                            run_start: run.release,
                            line: run.line,
                            release: run.release,
                            ..DropRun::default()
                        },
                    }),
                }),
            },
            transport: Some(Transport {
                version: 6,
                template: run.cargo.to_string(),
                layout: None,
                destination: delivery.target,
                started: run.released > 0,
                assigned: true,
                to_deliver: run.members as u32,
                delivered: run.released as u32,
                old: None,
                last_delivered: Some(run.regiment.unwrap_or(0)),
                next_slot: run.released as u32,
                cargo_cost: saved_cost(w, run.cargo_cost.as_ref()),
                cargo_upkeep: Vec::new(),
                summon: Some(Some(run.entry)),
                delivered_name: Some(String::new()),
                hq: Some(0),
            }),
        }
    }

    /// Flies a company in to (60, 60) on [`airfield_with_plane`] until
    /// `released` of its 3 are let go, then has the delivery saved, put
    /// away and resumed from what was saved, as loading does; with
    /// `kept` false, the places of those still aboard are left out, as
    /// in AA's saves.
    fn resumed(released: usize, kept: bool) -> World {
        let mut w = airfield_with_plane();
        assert!(w.fly_in_named(1, &Id::from("company"), [5.0, 5.0], [60.0, 60.0], ""));
        run_until(&mut w, 60.0, |w| w.deliveries[0].released >= released);
        let saved = saved_plane(&w, 0);
        if let (false, Some(r)) = (kept, w.deliveries[0].organization()) {
            w.organizations[r].units.truncate(released);
        }
        w.deliveries.clear();
        w.resume_deliveries(&[saved]);
        w
    }

    #[test]
    fn a_saved_delivery_flies_the_rest_of_its_path_as_it_was_laid() {
        // `saved-games#load-plane-path`: on its run in, letting go, and
        // turning home.
        for (released, seconds) in [(0, 3.0), (1, 0.1), (3, 0.1), (3, 4.0)] {
            let mut w = airfield_with_plane();
            assert!(w.fly_in_named(1, &Id::from("company"), [5.0, 5.0], [60.0, 60.0], ""));
            run_until(&mut w, 60.0, |w| w.deliveries[0].released >= released);
            run(&mut w, seconds);
            let mut loaded = w.clone();
            let saved = saved_plane(&w, 0);
            loaded.deliveries.clear();
            loaded.resume_deliveries(std::slice::from_ref(&saved));
            let again = saved_plane(&loaded, 0);
            assert_eq!(again.aircraft, saved.aircraft, "{released} {seconds}");
            for _ in 0..8 {
                w.tick();
                loaded.tick();
                let (a, b) = (&w.deliveries[0], &loaded.deliveries[0]);
                assert!(near(a.position, b.position), "{released} {seconds}");
                assert!((a.speed - b.speed).abs() < 1e-3, "{released} {seconds}");
            }
        }
    }

    #[test]
    fn a_delivery_saved_heading_home_drops_none_again_whichever_have_died() {
        for dead in 0..3 {
            let mut w = airfield_with_plane();
            let entry = [5.0, 5.0];
            assert!(w.fly_in_named(1, &Id::from("company"), entry, [60.0, 60.0], ""));
            run_until(&mut w, 60.0, |w| w.deliveries[0].released == 3);
            run(&mut w, 1.0);
            let saved = saved_plane(&w, 0);
            // A lost man's place loads waiting to be filled, under
            // another id.
            let r = w.deliveries[0].organization().unwrap();
            let u = w.organizations[r].units[dead];
            (w.units[u].awaited, w.units[u].id) = (true, 9999);
            w.deliveries.clear();
            w.resume_deliveries(&[saved]);
            assert!(w.deliveries[0].homeward, "{dead}");
            // Nor once it's saved and loaded again.
            let run_home = w.saved_run(0);
            assert_eq!((run_home.members, run_home.released), (3, 3), "{dead}");
            run_until(&mut w, 60.0, |w| w.deliveries[0].left.is_some());
            assert!(w.units[u].awaited, "{dead}");
            assert!(distance(w.deliveries[0].position, entry) < 0.5);
        }
    }

    #[test]
    fn a_delivery_saved_mid_drop_drops_none_again_when_one_out_has_died() {
        // `saved-state#delivery-progress`
        let mut w = airfield_with_plane();
        let company = Id::from("company");
        assert!(w.fly_in_named(1, &company, [5.0, 5.0], [60.0, 60.0], ""));
        run_until(&mut w, 60.0, |w| w.deliveries[0].released == 2);
        let saved = saved_plane(&w, 0);
        // A lost man's place loads waiting to be filled.
        let r = w.deliveries[0].organization().unwrap();
        let dead = w.organizations[r].units[0];
        w.units[dead].awaited = true;
        w.deliveries.clear();
        w.resume_deliveries(&[saved]);
        assert_eq!(w.deliveries[0].released, 2);
        run_until(&mut w, 60.0, |w| w.deliveries[0].left.is_some());
        assert!(w.units[dead].awaited);
        assert!(!w.units[w.organizations[r].units[2]].awaited);
    }

    #[test]
    fn a_delivery_saved_mid_drop_goes_home_with_its_regiment_gone() {
        // `saved-games#save-plane-transport`
        let mut w = airfield_with_plane();
        let (company, entry) = (Id::from("company"), [5.0, 5.0]);
        assert!(w.fly_in_named(1, &company, entry, [60.0, 60.0], ""));
        run_until(&mut w, 60.0, |w| w.deliveries[0].released == 1);
        let mut saved = saved_plane(&w, 0);
        let r = w.deliveries[0].organization().unwrap();
        let transport = saved.transport.as_mut().unwrap();
        assert_eq!(transport.last_delivered, Some(w.organizations[r].id));
        transport.last_delivered = Some(9999);
        w.deliveries.clear();
        w.resume_deliveries(&[saved]);
        assert!(w.deliveries[0].homeward);
        run_until(&mut w, 60.0, |w| w.deliveries[0].left.is_some());
        assert_eq!(w.deliveries[0].released, 1);
        assert!(distance(w.deliveries[0].position, entry) < 0.5);
    }

    #[test]
    fn a_long_run_in_is_laid_in_pieces() {
        // `airfields#long-pieces`
        let mut w = airfield();
        let company = Id::from("company");
        assert!(w.fly_in_named(1, &company, [5.0, 5.0], [60.0, 60.0], ""));
        let run = w.saved_run(0);
        let length = distance(run.entry, run.release);
        assert_eq!(run.path.pieces.len(), (length / 20.0) as usize);
        assert!((run.path.length - length).abs() < 1e-2);
        // Those it's flown are gone, its length still the whole.
        crate::testing::run(&mut w, 4.0);
        let later = w.saved_run(0).path;
        assert_eq!(later.pieces, run.path.pieces[1..]);
        assert_eq!(later.length, run.path.length);
    }

    #[test]
    fn a_saved_delivery_flies_on_and_drops_all_it_brings_once() {
        for (released, kept) in [(0, true), (1, true), (2, true), (1, false)] {
            let mut w = resumed(released, kept);
            assert_eq!(w.deliveries.len(), 1, "{released} {kept}");
            assert_eq!(w.deliveries[0].released, released);
            run_until(&mut w, 60.0, |w| w.deliveries[0].left.is_some());
            let companies: Vec<_> = (0..w.organizations.len())
                .filter(|&r| w.organizations[r].template.as_str() == "company")
                .collect();
            assert_eq!(companies.len(), 1, "{released} {kept}");
            let units = &w.organizations[companies[0]].units;
            assert_eq!(units.len(), 3, "{released} {kept}");
            assert!(units.iter().all(|&u| !w.units[u].awaited));
        }
    }

    fn deliver(to: [f32; 2]) -> Command {
        Command::Deliver {
            building: 0,
            template: Id::from("company"),
            to,
        }
    }

    #[test]
    fn a_delivery_whose_transport_cant_be_made_is_refunded_unheard() {
        let mut w = airfield();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        w.buildings[0].queue[0].paid = 30.0;
        let money = w.stockpile(1) + 30.0;
        // Nothing flies it after all.
        w.rules.airlifts.clear();
        let heard = |w: &World| {
            (w.triggers.happened.iter())
                .any(|h| matches!(h, crate::triggers::Happening::Recruited { .. }))
        };
        while !w.buildings[0].queue.is_empty() {
            w.produce();
            assert!(!heard(&w));
        }
        assert_eq!(w.stockpile(1), money);
        assert!(w.deliveries.is_empty() && w.organizations.is_empty());
    }

    #[test]
    fn a_saved_delivery_keeps_its_cargos_cost_and_upkeep_till_it_starts_dropping() {
        // `saved-state#cargo-cost-upkeep`
        let mut w = airfield_with_plane();
        w.rules.economy.resources = vec![data::ResourceKind::stockpiled("money")];
        w.apply(1, deliver([60.0, 60.0])).unwrap();
        w.buildings[0].queue[0].paid = 30.0;
        run_until(&mut w, 60.0, |w| !w.deliveries.is_empty());
        let (paid, upkeep) = w.saved_run(0).cargo_cost.expect("aboard");
        assert_eq!((paid, upkeep.get("ammo")), (30.0, 16.0));
        let saved = saved_plane(&w, 0);
        w.deliveries.clear();
        w.resume_deliveries(&[saved]);
        assert_eq!(w.saved_run(0).cargo_cost, Some((30.0, upkeep)));
        run_until(&mut w, 60.0, |w| w.deliveries[0].released > 0);
        assert_eq!(w.saved_run(0).cargo_cost, None);
    }

    #[test]
    fn a_building_flown_in_unpaid_for_costs_its_own_upkeep_on_the_way() {
        // `saved-state#cargo-cost-upkeep`
        let mut w = airfield();
        let crated = Id::from("crate");
        let mut dropped = building(9, 1, [0.0, 0.0]);
        dropped.template = crated.clone();
        w.rules.drops.insert(crated.clone(), dropped);
        w.rules.airlifts.insert(crated.clone(), airlift());
        let economy = data::Economy {
            upkeep: amounts(&[("oil", 5.0)]),
            ..Default::default()
        };
        w.rules.economies.insert(crated.clone(), economy);
        let before = w.ledger(1).upkeep.get("oil");
        assert!(w.fly_in_named(1, &crated, [5.0, 5.0], [60.0, 60.0], ""));
        let (paid, upkeep) = w.saved_run(0).cargo_cost.expect("aboard");
        assert_eq!((paid, upkeep.get("oil")), (0.0, 5.0));
        assert_eq!(w.ledger(1).upkeep.get("oil"), before + 5.0);
    }

    #[test]
    fn a_delivered_regiment_counts_its_units_as_theyre_let_go_but_not_as_recruited() {
        // `scoring#delivered-not-recruited`
        use data::{Count, CountedAs};
        let mut w = airfield();
        let organization = CountedAs {
            organization: true,
            ..Default::default()
        };
        let unit = CountedAs {
            unit: true,
            ..Default::default()
        };
        w.rules.counted_as.insert("company".into(), organization);
        w.rules.counted_as.insert("soldier".into(), unit);
        let count = |w: &World, c| w.statistic(1, &data::Statistic::Count(c)).unwrap();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        run_until(&mut w, 60.0, |w| !w.organizations.is_empty());
        assert_eq!(count(&w, Count::UnitsProduced), 1.0);
        run(&mut w, 20.0);
        assert_eq!(count(&w, Count::UnitsProduced), 3.0);
        assert_eq!(count(&w, Count::OrganizationsRecruited), 0.0);
    }

    #[test]
    fn deliveries_fly_in_over_their_building_and_drop_a_line_along_their_way() {
        let mut w = airfield();
        let to = [40.0, 20.0];
        w.apply(1, deliver(to)).unwrap();
        assert_eq!(w.buildings[0].queue.len(), 1);
        run(&mut w, 1.0);
        // From the edge behind the building, a tile in: on the way from
        // the target to a point as far off the map as the building is
        // from the target, times the map's size.
        let plane = &w.deliveries[0];
        let entry = [2.0, 20.0 - 20.0 * 40.0 / 1640.0];
        let line = plane.facing;
        assert!(near(plane.previous, entry) && line[0] > 0.99 && line[1] > 0.0);
        assert_eq!(plane.cargo(), Some(&Id::from("company")));
        let sent = Notice::Recruited {
            player: 1,
            building: 0,
            delivery: 0,
        };
        assert!(w.notices.contains(&sent));
        // It costs what it carries would, and nothing's out yet.
        let upkeep = w.ledger(1).upkeep;
        assert_eq!(upkeep.get("ammo"), 16.0);
        assert!(w.organizations.is_empty());
        // The organization is there from the first one out, none yet down.
        while w.deliveries[0].organization().is_none() {
            w.tick();
        }
        let r = &w.organizations[0];
        assert!(r.arriving && !w.destroyed(0) && !w.lacks_supply(0));
        assert_eq!((r.position, r.facing), (to, line));
        // The first out is on the map, coming down, none yet landed.
        assert_eq!(w.survivors(0).collect::<Vec<_>>(), [0]);
        assert_eq!(w.ledger(1).upkeep, upkeep);
        let falling = w.units[0].descent.expect("falling");
        assert_eq!(falling.previous, 15.0);
        run(&mut w, 2.0);
        let lower = w.units[0].descent.expect("falling");
        assert!(lower.height < 10.0 && w.units[0].position[0] > 30.0);
        // Timed from when he was let go, between ticks too.
        let since = |t| w.falling_for(&lower, t) - w.falling_for(&falling, 0.0);
        assert!((since(1.0) - 2.0 - crate::TICK).abs() < 1e-3);
        assert!((since(0.5) - 2.0 - crate::TICK / 2.0).abs() < 1e-3);
        assert_eq!(w.falling_for(&falling, 0.0), 0.0);
        // They come down in a line along its way.
        let mut landed = [[0.0; 2]; 3];
        for _ in 0..80 {
            w.tick();
            for (u, unit) in w.units.iter().enumerate() {
                if let Some(d) = unit.descent {
                    landed[u] = map::to_local(to, line, d.lands());
                }
            }
        }
        assert!(landed.iter().all(|p| p[0].abs() < 1e-3), "{landed:?}");
        // The first is let go half a gap and a fall's carry at half
        // speed short of the target, and thrown on at full speed; the
        // second at the mark the plane slows to half speed by; the third
        // as far on as it flies before it's held one as long as it will.
        let ahead: Vec<f32> = landed.iter().map(|p| p[1]).collect();
        let fall = (30.0f32 / 49.05).sqrt();
        let from = -1.4 - 3.5 * (34.0f32 / 49.05).sqrt();
        assert!((ahead[0] - (from + 7.0 * fall)).abs() < 1e-3, "{landed:?}");
        assert!(
            (ahead[1] - (from + 2.8 + 3.5 * fall)).abs() < 0.05,
            "{landed:?}"
        );
        assert!((ahead[2] - ahead[1] - 2.1).abs() < 0.05, "{landed:?}");
        // Once down they form up around where their leader landed,
        // facing the way the plane flew.
        run(&mut w, 8.0);
        let r = &w.organizations[0];
        assert!(!r.arriving && r.facing == line);
        assert!(w.units.iter().all(|u| u.alive()));
        let led = map::from_local(to, line, landed[2]);
        assert!(near(r.position, led));
        for (u, right) in [(0, -2.0), (1, -1.0), (2, 0.0)] {
            let place = map::from_local(r.position, line, [right, 0.0]);
            let unit = &w.units[u];
            assert!(distance(unit.position, place) < 0.6 && unit.facing == line);
        }
        // Then home the way it came.
        run(&mut w, 30.0);
        assert!(w.deliveries[0].left.is_some());
        assert!(distance(w.deliveries[0].position, entry) < 0.5);
    }

    #[test]
    fn a_plane_turns_home_by_a_half_turn_to_its_left() {
        let mut w = airfield();
        let entry = [75.0, 60.0];
        assert!(w.fly_in_named(1, &Id::from("company"), entry, [45.0, 60.0], ""));
        run_until(&mut w, 60.0, |w| w.deliveries[0].homeward);
        let [x, y] = w.deliveries[0].position;
        // It turns tighter for having slowed to let the last go.
        let r = 18.0 * w.deliveries[0].speed / 7.0;
        assert!(r < 18.0);
        let (mut passed, mut lowest, mut highest) = (f32::INFINITY, y, y);
        while w.deliveries[0].left.is_none() {
            w.tick();
            let at = w.deliveries[0].position;
            passed = passed.min(distance(at, [x - r, y - r]));
            (lowest, highest) = (lowest.min(at[1]), highest.max(at[1]));
        }
        // Flying towards lower x, its left is lower y: out two turn radii
        // that way, never the other, then on to where it came in.
        assert!(passed < 1.0, "{passed}");
        assert!((lowest - (y - 2.0 * r)).abs() < 1.0, "{lowest} {r}");
        assert!(highest < y + 0.1, "{highest}");
        assert!(distance(w.deliveries[0].position, entry) < 0.5);
    }

    #[test]
    fn a_delivery_planes_nose_follows_its_path_in_and_home() {
        // `airfields#plane-attitude`
        let mut w = airfield();
        assert!(w.fly_in_named(1, &Id::from("company"), [75.0, 60.0], [45.0, 60.0], ""));
        w.tick();
        let plane = &w.deliveries[0];
        let level = plane.level + plane.height;
        assert_eq!(plane.attitude.altitude, [level; 2]);
        let [nx, ny, nz] = plane.attitude.nose();
        assert!(nx < -0.9999 && ny.abs() < 1e-4 && nz == 0.0);
        // Round its turn home its nose points along each tick's move,
        // level, swinging through the way out to the way back.
        run_until(&mut w, 60.0, |w| w.deliveries[0].homeward);
        let mut lowest = 0.0f32;
        while w.deliveries[0].left.is_none() {
            w.tick();
            let d = &w.deliveries[0];
            let ([x, y], [x0, y0]) = (d.position, d.previous);
            let [nx, ny, nz] = d.attitude.nose();
            let along = (nx * (x - x0) + ny * (y - y0)) / distance(d.position, d.previous);
            assert!(along > 0.999 && nz.abs() < 1e-4, "{:?}", d.attitude);
            assert!((d.attitude.altitude[1] - level).abs() < 1e-3);
            lowest = lowest.min(ny);
        }
        assert!(lowest < -0.99);
        assert!(w.deliveries[0].attitude.nose()[0] > 0.99);
    }

    #[test]
    fn deliveries_need_explored_ground_with_room_for_every_member() {
        let mut w = airfield();
        let truck = Command::Deliver {
            building: 0,
            template: Id::from("truck"),
            to: [40.0, 20.0],
        };
        assert_eq!(w.check(1, &truck), Err(Refused::Unable));
        let company = Id::from("company");
        let room = |w: &World, at| w.room_to_land(1, &company, at);
        // On the building, and off the map.
        assert!(!room(&w, [20.0, 20.0]));
        assert!(!room(&w, [90.0, 20.0]));
        assert!(room(&w, [40.0, 20.0]));
        w.set_fog(data::FogSetting::Full);
        assert!(!room(&w, [70.0, 70.0]));
        // Only aiming tests the place: the order is taken anywhere on the
        // map.
        for to in [[20.0, 20.0], [70.0, 70.0]] {
            assert_eq!(w.check(1, &deliver(to)), Ok(()));
        }
        assert_eq!(w.check(1, &deliver([90.0, 20.0])), Err(Refused::Unable));
    }

    #[test]
    fn those_dropped_onto_what_blocks_land_beside_it() {
        let mut w = airfield();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        run(&mut w, 2.0);
        // A house goes up where the first would land.
        let mut w = with_buildings(w, &[building(30, 2, [41.0, 20.0])]);
        while w.units.first().is_none_or(|u| u.descent.is_none()) {
            w.tick();
        }
        // On a ring out from where he'd have come down.
        let lands = w.units[0].descent.expect("falling").lands();
        let aimed = [
            40.0 - 1.4 - 3.5 * (34.0f32 / 49.05).sqrt() + 7.0 * (30.0f32 / 49.05).sqrt(),
            20.0,
        ];
        assert!(distance(lands, aimed) > 0.9, "{lands:?}");
        run(&mut w, 15.0);
        assert!(w.units[0].alive());
    }

    #[test]
    fn those_still_falling_follow_an_organization_sent_on() {
        let mut w = airfield();
        w.apply(1, deliver([40.0, 20.0])).unwrap();
        while w
            .deliveries
            .first()
            .is_none_or(|d| d.organization().is_none())
        {
            w.tick();
        }
        let to = [40.0, 50.0];
        move_to(&mut w, 1, 0, to);
        // Its leader, the last let go, doesn't call it back.
        run_until(&mut w, 60.0, |w| w.deliveries[0].released == 3);
        assert_eq!(w.organizations[0].position, to);
        run(&mut w, 45.0);
        let at: Vec<_> = w.units.iter().map(|u| (u.alive(), u.position)).collect();
        assert!(
            at.iter().all(|&(alive, p)| alive && distance(p, to) < 2.5),
            "{at:?}"
        );
    }

    #[test]
    fn deliveries_on_their_way_hold_their_place_at_their_hq() {
        let mut w = division();
        let b = unpacked_hq(&mut w);
        w.buildings[b].deploy = w.buildings[0].deploy;
        let company = raised_company(&mut w, 1);
        recruits(&mut w, "depot", company, 1.0);
        w.rules.airlifts.insert(Id::from("company"), airlift());
        let order = Command::Deliver {
            building: b,
            template: Id::from("company"),
            to: [50.0, 40.0],
        };
        let hqs = w.hqs();
        let free = w.free_places(&hqs[0]);
        w.apply(1, order).unwrap();
        run(&mut w, 1.5);
        assert_eq!(w.deliveries.len(), 1);
        assert_eq!(w.bound_for(50).count(), 1);
        assert_eq!(w.free_places(&hqs[0]), free - 1);
        run(&mut w, 30.0);
        let r = w.deliveries[0].organization().expect("dropped");
        assert_eq!(w.organizations[r].hq, Some(50));
        assert_eq!(w.free_places(&hqs[0]), free - 1);
    }

    #[test]
    fn deliveries_to_an_hq_lost_on_their_way_arrive_unattached() {
        let mut w = division();
        let b = unpacked_hq(&mut w);
        w.buildings[b].deploy = w.buildings[0].deploy;
        let company = raised_company(&mut w, 1);
        recruits(&mut w, "depot", company, 1.0);
        w.rules.airlifts.insert(Id::from("company"), airlift());
        let order = Command::Deliver {
            building: b,
            template: Id::from("company"),
            to: [50.0, 40.0],
        };
        w.apply(1, order).unwrap();
        run(&mut w, 1.5);
        assert_eq!(w.bound_for(50).count(), 1);
        // The HQ is taken while the company's on its way.
        w.change_hands(b, 2);
        assert_eq!(w.bound_for(50).count(), 0);
        run(&mut w, 30.0);
        let r = w.deliveries[0].organization().expect("dropped");
        assert_eq!(w.organizations[r].hq, None);
    }
}
