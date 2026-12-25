//! Deliveries by water: a boat that sails to the shore by where its cargo
//! goes, puts it out one at a time, and sails back to where it came from
//! ([deliveries#trigger-deliveries]) or to the ship that launched it
//! ([deliveries#boat-launch]).
//!
//! [deliveries#trigger-deliveries]: ../../../docs/spec/deliveries.toml
//! [deliveries#boat-launch]: ../../../docs/spec/deliveries.toml

use tgdata::{Id, Sealift};
use tgmap::{Domain, Tile};

use crate::delivery::{Cargo, spot};
use crate::summons::rings;
use crate::targets::Thing;
use crate::{
    Command, Left, Notice, Refused, Walkers, World, bounding_radius, deploy_point, distance,
    heading,
};

/// How many rings round where a boat's sent from it may appear in, a
/// world unit apart.
const APPEAR_RINGS: u32 = 8;

/// How many rings round the point it's put out to a regiment's banner
/// may stand in instead, a world unit apart.
const BANNER_RINGS: u32 = 4;

/// How near its ship a boat whose route has run out has to be to count
/// as home.
const ARRIVED: f32 = 0.1;

/// How near where it was sent a boat whose route has run out has to be
/// to have arrived, and how near when its move was given within that
/// of the place ([deliveries#boat-arrives]).
///
/// [deliveries#boat-arrives]: ../../../docs/spec/deliveries.toml
const ARRIVES: f32 = 0.5;
const ARRIVES_FROM_NEAR: f32 = 0.1;

/// How far its ship may move from where a boat going home is headed
/// before it's sent after it again.
const FOLLOW: f32 = 1.0;

/// How often an unloading boat looks to put the next out, or whether
/// all it put out are at their places ([deliveries#deployment-delay]).
///
/// [deliveries#deployment-delay]: ../../../docs/spec/deliveries.toml
const LOOK: f32 = 0.3;

/// What a boat has aboard.
#[derive(Clone)]
enum Aboard {
    /// What it's yet to begin putting out.
    Cargo(Cargo),
    /// The organization it's putting out, by index into
    /// [`World::organizations`], once its first member is out.
    Organization(usize),
    /// Nothing, its cargo sunk with it.
    Lost,
}

/// Hashed as what it's put out, its cargo being its template's.
impl crate::hash::Digest for Aboard {
    fn digest(&self, h: &mut crate::hash::Hasher) {
        match *self {
            Aboard::Organization(r) => Some(r),
            Aboard::Cargo(_) | Aboard::Lost => None,
        }
        .digest(h);
    }
}

/// Where a boat is in its trip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Leg {
    /// Sailing to its landing point.
    Out,
    /// Putting out what it brings, the next at this game time.
    Unloading(f32),
    /// All put out, waiting till none is still walking to its place.
    Waiting,
    /// Sailing back to where it came from.
    Back,
    /// Back where it came from with what it brought still aboard, which
    /// it never puts out, staying on the map.
    Stranded,
    /// Staying where it is, done: its ship gone, or its move back to
    /// where it appeared given up.
    Adrift,
    /// Stopped short of its landing point, idle with what it brings
    /// still aboard.
    Held,
    /// Sent off by its player once it's begun putting out what it
    /// brings, to be taken off the map where that move ends.
    Leaving,
    /// Off the map, or sunk.
    Over,
}

crate::hash::digest_enum!(Leg {
    Out,
    Unloading(at),
    Waiting,
    Back,
    Stranded,
    Adrift,
    Held,
    Leaving,
    Over
});

/// A boat bringing an organization ashore.
#[derive(Clone)]
pub struct Boat {
    /// The boat, by index into [`World::units`].
    pub unit: usize,
    pub owner: u32,
    /// Where it came from and goes back to, for one that has no ship.
    pub from: Option<[f32; 2]>,
    /// The ship that launched it and that it goes back to, by index into
    /// [`World::units`]; none for a trigger's boat, and for a ship's boat
    /// whose ship was gone from the save it was loaded from.
    pub ship: Option<usize>,
    /// Where it puts its cargo out: the water by the shore it was sent
    /// to, or wherever its player has moved it since.
    pub landing: [f32; 2],
    /// Where what it puts out is sent once its leader's ashore.
    pub sent_to: [f32; 2],
    /// What its cargo cost, given back if it gets home with it all
    /// still aboard.
    paid: f32,
    pub leg: Leg,
    /// How near where its move takes it it has to stop to have arrived.
    reach: f32,
    /// Whether, going home to its ship, it's been sent there.
    homing: bool,
    aboard: Aboard,
    /// How many members it's put out.
    released: usize,
    /// Whether what it put out has been sent on.
    sent: bool,
    /// When, unloading, it next looks to put the next out or to go.
    look: f32,
    walkers: Walkers,
    sealift: Sealift,
    /// The template of what it brings.
    template: Id,
    /// The name a trigger gave what it brings, empty for none.
    name: String,
}

crate::hash::digest!(Boat {
    unit, owner, from, ship, landing, sent_to, paid, leg, reach, homing, aboard, released, sent, look, walkers,
    template, name,
} skip {
    // Fixed by the game's data.
    sealift,
});

/// What a save keeps of a boat's trip ([saved-games#save-boat]).
///
/// [saved-games#save-boat]: ../../../docs/spec/saved-games.toml
#[derive(Debug, Clone, PartialEq)]
pub struct SavedTrip {
    /// The template of what it brings.
    pub cargo: Id,
    /// Where it appeared, and goes back to; none for a ship's boat, which
    /// goes back to its ship.
    pub from: Option<[f32; 2]>,
    /// The thing id of the ship a ship's boat goes back to; none once the
    /// ship is sunk, as a save keeps no wreck.
    pub ship: Option<u32>,
    /// The landing point for a trigger's boat, the aimed place for a
    /// ship's.
    pub landing: [f32; 2],
    /// Whether it has begun putting out what it brings, which, once all
    /// is out, is what has it taken off the map when it gets back.
    pub started: bool,
    /// How many it brings, and how many of those it has put out or no
    /// longer will.
    pub members: usize,
    pub delivered: usize,
    /// The thing id of the regiment it's putting out.
    pub regiment: Option<u32>,
    /// When it puts the next out, if it's unloading.
    pub unloading: Option<f32>,
    /// Whether it holds the actor state `unloading`, any it's put out
    /// still walking to its place.
    pub holding: bool,
    /// The name a trigger gave what it brings, empty for none.
    pub name: String,
    /// While it has yet to begin putting out what it brings, the money
    /// that cost and its upkeep, which the boat carries in its place
    /// ([saved-state#cargo-cost-upkeep]).
    ///
    /// [saved-state#cargo-cost-upkeep]: ../../../docs/spec/saved-state.toml
    pub cargo_cost: Option<(f32, tgdata::Amounts)>,
}

impl Boat {
    /// Whether it holds the state `unloading`, any it put out still
    /// walking to its place.
    pub fn holding_unloading(&self) -> bool {
        self.walkers.holding()
    }

    /// The template of what it's yet to begin putting out.
    pub fn cargo(&self) -> Option<&Id> {
        match &self.aboard {
            Aboard::Cargo(c) => Some(c.template()),
            _ => None,
        }
    }

    /// The organization it's putting out, by index into
    /// [`World::organizations`], once its first member is out.
    pub fn organization(&self) -> Option<usize> {
        match self.aboard {
            Aboard::Organization(r) => Some(r),
            _ => None,
        }
    }
}

impl World {
    /// Sends a boat from `from` to put what `template` raises ashore by
    /// `to` for `player`, as a trigger does, naming it `name`; false,
    /// with nothing made, for what no boat carries or where it can't be
    /// landed.
    pub(crate) fn sail_in_named(
        &mut self,
        player: u32,
        template: &Id,
        from: [f32; 2],
        to: [f32; 2],
        name: &str,
    ) -> bool {
        let Some(sealift) = self.rules.sealifts.get(template).cloned() else {
            return false;
        };
        let Some(mut organization) = self.rules.raisable.get(template).cloned() else {
            return false;
        };
        organization.owner = player;
        if self.sides.player(player).is_none() {
            return false;
        }
        let facing = heading(from, to).unwrap_or(crate::summons::FACING);
        let (shape, domain) = self.made_body(&sealift.transport);
        let spots = rings(from, facing, 1.0, APPEAR_RINGS);
        let Some(at) = self.first_clear_on(spots, facing, shape, domain, &self.blocking()) else {
            return false;
        };
        let Some(landing) = self.landing_point(at, to) else {
            return false;
        };
        let Some(r) = self.raise(&sealift.transport, player, at, facing) else {
            return false;
        };
        let unit = self.organizations[r].units[0];
        self.order_move(r, landing, None);
        self.boats.push(Boat {
            unit,
            owner: player,
            from: Some(at),
            ship: None,
            landing,
            // The boat's landing point, not where it was sent, as the
            // game has it.
            sent_to: landing,
            paid: 0.0,
            leg: Leg::Out,
            reach: arriving_distance(at, landing),
            homing: false,
            aboard: Aboard::Cargo(Cargo::Organization(Box::new(organization))),
            released: 0,
            sent: false,
            look: 0.0,
            walkers: Walkers::default(),
            sealift,
            template: template.clone(),
            name: name.to_string(),
        });
        true
    }

    /// Launches a boat from the ship at `ship`, by index into
    /// [`World::units`], to bring `organization`, which it recruited for
    /// `paid`, ashore by `to` ([deliveries#boat-launch]). With nothing to
    /// carry it, no room for the boat by the ship or no shore of `to`'s
    /// on the way there, the side's told and given back what it paid.
    ///
    /// [deliveries#boat-launch]: ../../../docs/spec/deliveries.toml
    pub(crate) fn launch_boat(
        &mut self,
        ship: usize,
        mut organization: tgmap::Organization,
        to: [f32; 2],
        paid: f32,
    ) {
        let player = self.owner(crate::Target::Unit(ship));
        organization.owner = player;
        let template = organization.template.clone();
        let Some(sealift) = self.rules.sealifts.get(&template).cloned() else {
            self.refund(player, paid);
            return;
        };
        let transport = sealift.transport.clone();
        let (shape, domain) = self.made_body(&transport);
        let unit = &self.units[ship];
        let reach = unit.shape.map_or(0.0, bounding_radius) + shape.map_or(0.0, bounding_radius);
        let spots = self.recruit_spots(unit.position, unit.facing, reach);
        let blocking = self.blocking();
        let room = |&(p, f): &([f32; 2], [f32; 2])| {
            (self.pathing).room_for(&spot(p, f, shape), domain, &blocking)
        };
        let made = spots.into_iter().find(room);
        let landing = made.map(|(at, _)| self.landing_point(at, to));
        if let Some(None) = landing {
            self.notices.push(Notice::InvalidLanding { player });
            self.refund(player, paid);
            return;
        }
        let raised = made.and_then(|(at, facing)| self.raise(&transport, player, at, facing));
        let (Some(r), Some(landing)) = (raised, landing.flatten()) else {
            let template = transport;
            self.notices.push(Notice::NotCreated { player, template });
            self.refund(player, paid);
            return;
        };
        let unit = self.organizations[r].units[0];
        let set_off = self.units[unit].position;
        self.order_move(r, landing, None);
        let boat = self.boats.len();
        self.boats.push(Boat {
            unit,
            owner: player,
            from: None,
            ship: Some(ship),
            landing,
            sent_to: to,
            paid,
            leg: Leg::Out,
            reach: arriving_distance(set_off, landing),
            homing: false,
            aboard: Aboard::Cargo(Cargo::Organization(Box::new(organization))),
            released: 0,
            sent: false,
            look: 0.0,
            walkers: Walkers::default(),
            sealift,
            template: template.clone(),
            name: String::new(),
        });
        // Heard as it sets off, not as it lands.
        self.happen(crate::triggers::Happening::Recruited { player, template });
        self.notices.push(Notice::Launched { player, boat });
    }

    /// Takes the boat at `b` off the map, its trip over.
    fn take_off(&mut self, b: usize) {
        let boat = &mut self.boats[b];
        boat.leg = Leg::Over;
        self.units[boat.unit].left = Some(Left::Disbanded(self.time));
    }

    /// Takes the boat at `b` home to its ship: after it as the ship
    /// moves, and off the map once it touches it; or, with its ship gone,
    /// leaves it where it is ([deliveries#boat-returns]). One that gets
    /// home with all it brought still aboard gives back what it cost.
    ///
    /// [deliveries#boat-stops-short]: ../../../docs/spec/deliveries.toml
    /// [deliveries#boat-returns]: ../../../docs/spec/deliveries.toml
    fn sail_home(&mut self, b: usize) {
        let boat = &self.boats[b];
        let Some(ship) = boat.ship else {
            return;
        };
        let r = self.units[boat.unit].organization;
        // A sunk ship is home until its wreck is taken off the map.
        if !self.unit_on_map(ship) {
            self.boats[b].leg = Leg::Adrift;
            self.order_stop(r);
            return;
        }
        let (u, home) = (&self.units[boat.unit], self.units[ship].position);
        let stride = distance(u.previous, u.position);
        let touch = self.units[ship].shape.map_or(0.0, bounding_radius)
            + u.shape.map_or(0.0, bounding_radius)
            + stride;
        let apart = distance(u.position, home);
        let stopped = !self.underway(r);
        // Its move home given up, it's taken off where it stopped
        // ([deliveries#boat-stops-short]).
        if apart <= touch || (stopped && (apart <= ARRIVED || boat.homing)) {
            self.take_off(b);
            if let Some(template) = self.boats[b].cargo().cloned() {
                let (player, paid) = (self.boats[b].owner, self.boats[b].paid);
                self.notices.push(Notice::NotUnloaded { player, template });
                self.refund(player, paid);
            }
            return;
        }
        if stopped || distance(self.destination(r), home) > FOLLOW {
            self.order_move(r, home, None);
            self.boats[b].homing = true;
        }
    }

    /// The boat on a trip whose unit is at `u`, by index into
    /// [`World::boats`].
    pub fn boat_of(&self, u: usize) -> Option<usize> {
        (self.boats.iter()).position(|b| b.unit == u && b.leg != Leg::Over)
    }

    /// Whether the organization at `r` is a boat come in to land what it
    /// brings, which nothing turns or moves till it's done
    /// ([deliveries#boat-unload-facing]).
    ///
    /// [deliveries#boat-unload-facing]: ../../../docs/spec/deliveries.toml
    pub(crate) fn landing_boat(&self, r: usize) -> bool {
        let landing = |b: &Boat| matches!(b.leg, Leg::Out | Leg::Unloading(_) | Leg::Waiting);
        (self.organizations[r].units.iter())
            .any(|&u| self.boat_of(u).is_some_and(|b| landing(&self.boats[b])))
    }

    /// What a save keeps of the trip of the boat at `b`
    /// ([saved-games#save-boat]): sailing out, unloading, sailing back,
    /// or stranded with what it brought still aboard.
    ///
    /// [saved-games#save-boat]: ../../../docs/spec/saved-games.toml
    pub fn saved_trip(&self, b: usize) -> SavedTrip {
        let boat = &self.boats[b];
        let members = match &boat.aboard {
            Aboard::Cargo(cargo) => cargo.members(),
            &Aboard::Organization(r) => self.organizations[r].units.len(),
            Aboard::Lost => boat.released,
        };
        let r = self.units[boat.unit].organization;
        let (started, delivered, unloading) = match (&boat.aboard, boat.leg) {
            (Aboard::Cargo(_), Leg::Out | Leg::Held) => (false, 0, None),
            (Aboard::Cargo(_), Leg::Unloading(due)) => (false, 0, Some(due)),
            // Going home to its ship with all it brought, which it joins.
            (Aboard::Cargo(_), _) if boat.from.is_none() => (false, members, None),
            // Stranded, all it brings being as good as out: going round
            // its loop, it's unloading again whenever it stops.
            (Aboard::Cargo(_), _) => {
                let unloading = (!self.underway(r)).then_some(self.time);
                (false, members, unloading)
            }
            (_, Leg::Unloading(due)) => (true, boat.released, Some(due)),
            (_, Leg::Waiting) => (true, members, Some(self.time)),
            _ => (true, members, None),
        };
        let cargo_cost = match &boat.aboard {
            Aboard::Cargo(cargo) => Some((boat.paid, self.cargo_upkeep(cargo))),
            _ => None,
        };
        // A sunk ship's wreck isn't saved, so its boat names none.
        let ship = boat.ship.filter(|&s| self.units[s].alive());
        SavedTrip {
            cargo: boat.template.clone(),
            from: boat.from,
            ship: ship.map(|s| self.units[s].id),
            // A trigger's boat sends its cargo to its first landing point,
            // wherever it's been moved since.
            landing: boat.sent_to,
            started,
            members,
            delivered,
            // A single thing is no regiment to put more into.
            regiment: (boat.organization())
                .filter(|&r| !self.lone(r))
                .map(|r| self.organizations[r].id),
            unloading,
            holding: boat.walkers.holding(),
            name: boat.name.clone(),
            cargo_cost,
        }
    }

    /// Sets the boats a saved game had on a trip going on with it
    /// ([saved-games#load-boat-carries-on]): each boat, a unit already
    /// with its route, sails on, puts out what it has yet to, and sails
    /// back, as in play. Which way it's going is told by whether it has
    /// begun putting its cargo out ([saved-games#load-boat-way-back]);
    /// those still aboard are made again from its cargo's template into
    /// the regiment it's putting out ([saved-games#load-boat-passengers]).
    /// A ship's boat goes home to the ship its mind names, or, with that
    /// gone, stays where it is once it's done; one that gets home with
    /// all it brought gives back what the save says that cost.
    ///
    /// [saved-games#load-boat-carries-on]: ../../../docs/spec/saved-games.toml
    /// [saved-games#load-boat-way-back]: ../../../docs/spec/saved-games.toml
    /// [saved-games#load-boat-passengers]: ../../../docs/spec/saved-games.toml
    pub(crate) fn resume_boats(&mut self, afloat: &[tgmap::Afloat]) {
        for saved in afloat {
            let transport = &saved.transport;
            let from = transport.summon.flatten();
            let ship = match from {
                Some(_) => None,
                None => (saved.target)
                    .and_then(|id| self.units.iter().position(|u| u.id == id))
                    .filter(|&s| self.units[s].alive()),
            };
            if from.is_none() && ship.is_none() {
                log::warn!("boat {}: its ship isn't in the save", saved.id);
            }
            let template = Id::from(transport.template.as_str());
            let Some(sealift) = self.rules.sealifts.get(&template).cloned() else {
                log::warn!("boat {}: no boat carries {template}", saved.id);
                continue;
            };
            let Some(unit) = self.units.iter().position(|u| u.id == saved.id) else {
                continue;
            };
            let owner = self.owner(crate::Target::Unit(unit));
            let cargo = || {
                let mut organization = self.rules.raisable.get(&template)?.clone();
                organization.owner = owner;
                Some(Aboard::Cargo(Cargo::Organization(Box::new(organization))))
            };
            let all_out = transport.delivered >= transport.to_deliver;
            let (aboard, released, leg) = if !transport.started {
                let Some(aboard) = cargo() else {
                    log::warn!("boat {}: {template} can't be raised", saved.id);
                    continue;
                };
                let leg = match (all_out, saved.unloading) {
                    // A ship's boat that put nothing out goes home with it.
                    (true, _) if ship.is_some() => Leg::Back,
                    (true, _) if from.is_none() => Leg::Adrift,
                    (true, _) => Leg::Stranded,
                    (false, Some(due)) => Leg::Unloading(due),
                    (false, None) => Leg::Out,
                };
                (aboard, 0, leg)
            } else {
                let regiment = (transport.last_delivered.filter(|&id| id != 0))
                    .and_then(|id| self.organizations.iter().position(|o| o.id == id));
                // With its regiment gone, or a single thing out, there's
                // no more to come.
                let (aboard, released) = match regiment {
                    Some(r) if !all_out => {
                        let released = self.refill_aboard(r, &template, transport.delivered);
                        (Aboard::Organization(r), released)
                    }
                    Some(r) => (Aboard::Organization(r), self.organizations[r].units.len()),
                    None => (Aboard::Lost, transport.delivered as usize),
                };
                let leg = match saved.unloading {
                    Some(_) if all_out => Leg::Waiting,
                    Some(due) => Leg::Unloading(due),
                    None if from.is_none() && ship.is_none() => Leg::Adrift,
                    None => Leg::Back,
                };
                (aboard, released, leg)
            };
            // In play it's sent on once its leader's ashore, so one saved
            // before then has no order yet, and is sent on when it is.
            let sent = match aboard {
                Aboard::Organization(r) => {
                    let leader = self.organizations[r].primary.unwrap_or(0);
                    leader < released && self.underway(r)
                }
                _ => false,
            };
            // What it cost goes once it starts putting it out.
            let paid = match transport.started {
                true => 0.0,
                false => self.saved_money(&transport.cargo_cost),
            };
            // The save has where its cargo's sent and not where the boat
            // unloads, which is where its route out ends, its landing point
            // or wherever it was moved.
            let route_end = self.units[unit].course.goal;
            let r = self.units[unit].organization;
            let home = from.or(ship.map(|s| self.units[s].position));
            let leg = match leg {
                // Going nowhere, it was stopped with all aboard.
                Leg::Out if !self.underway(r) => Leg::Held,
                // Sent somewhere other than home after unloading.
                Leg::Back
                    if route_end
                        .zip(home)
                        .is_some_and(|(to, home)| distance(to, home) > FOLLOW + ARRIVES) =>
                {
                    Leg::Leaving
                }
                leg => leg,
            };
            let landing = match leg {
                Leg::Out => route_end.unwrap_or(transport.destination),
                _ => transport.destination,
            };
            self.boats.push(Boat {
                unit,
                owner,
                from,
                ship,
                landing,
                sent_to: transport.destination,
                paid,
                leg,
                reach: ARRIVES,
                homing: false,
                aboard,
                released,
                sent,
                look: self.time,
                walkers: Walkers::saved(saved.holding),
                sealift,
                template,
                name: transport.delivered_name.clone().unwrap_or_default(),
            });
        }
    }

    /// The money among `amounts`, one for each resource in the order the
    /// data defines them, as a save holds them
    /// ([saved-state#cargo-cost-upkeep]).
    ///
    /// [saved-state#cargo-cost-upkeep]: ../../../docs/spec/saved-state.toml
    pub(crate) fn saved_money(&self, amounts: &[f32]) -> f32 {
        let economy = &self.rules.economy;
        let money = crate::economy::money(economy);
        (economy.resources.iter())
            .position(|r| r.id == money)
            .and_then(|i| amounts.get(i).copied())
            .unwrap_or(0.0)
    }

    /// Whether the organization at `r` is a boat on its trip, which goes
    /// where its trip takes it.
    pub fn ferrying(&self, r: usize) -> bool {
        (self.boats.iter()).any(|b| b.leg != Leg::Over && self.units[b.unit].organization == r)
    }

    /// Whether the organization at `r` is a boat on its trip whose ship is
    /// still there to go back to.
    pub(crate) fn has_ship(&self, r: usize) -> bool {
        (self.organizations[r].units.first())
            .and_then(|&u| self.boat_of(u))
            .and_then(|b| self.boats[b].ship)
            .is_some_and(|ship| self.units[ship].alive())
    }

    /// Where a boat at `at` lands what it brings for `to`: the centre of
    /// the last tile of its own water on the straight line to `to` before
    /// the line reaches the land `to` stands on, if that tile or one
    /// round it is of that land.
    fn landing_point(&self, at: [f32; 2], to: [f32; 2]) -> Option<[f32; 2]> {
        let water = |t: Tile| self.pathing.joined(Domain::Naval, at, t.centre());
        let land = |t: Tile| self.pathing.joined(Domain::Land, to, t.centre());
        let mut last = None;
        for tile in tiles_along(at, to) {
            if land(tile) {
                break;
            }
            if water(tile) {
                last = Some(tile);
            }
        }
        let last = last?;
        let mut near = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| last.offset(dx, dy)));
        near.any(land).then(|| last.centre())
    }

    /// Takes boats on their trips: out to their landing points, putting
    /// out what they bring, and back.
    pub(crate) fn sail(&mut self) {
        for b in 0..self.boats.len() {
            self.send_ashore(b);
            let boat = &self.boats[b];
            if boat.leg == Leg::Over {
                continue;
            }
            if !self.units[boat.unit].alive() {
                self.sunk(b);
                continue;
            }
            let r = self.units[boat.unit].organization;
            // Moved or stopped while unloading, it lets go of the state
            // once the last it put out ends its walk.
            if matches!(boat.leg, Leg::Adrift | Leg::Leaving) {
                self.count_walkers(b);
            }
            match self.boats[b].leg {
                Leg::Leaving if !self.underway(r) => {
                    self.take_off(b);
                    continue;
                }
                Leg::Stranded | Leg::Adrift | Leg::Held | Leg::Leaving => continue,
                _ => {}
            }
            let boat = &self.boats[b];
            if boat.leg == Leg::Back && boat.ship.is_some() {
                self.sail_home(b);
                continue;
            }
            match boat.leg {
                Leg::Out if !self.underway(r) && self.arrived(b, boat.landing) => {
                    self.boats[b].leg = Leg::Unloading(self.time);
                    self.boats[b].look = self.time;
                    self.unload(b);
                }
                Leg::Out if !self.underway(r) => self.stop_short(b),
                Leg::Unloading(_) | Leg::Waiting => self.unload(b),
                // One that put nothing ashore stays, as the game has it.
                Leg::Back if !self.underway(r) && self.boats[b].cargo().is_some() => {
                    self.boats[b].leg = Leg::Stranded;
                }
                Leg::Back if !self.underway(r) => match boat.from {
                    Some(from) if self.arrived(b, from) => self.take_off(b),
                    // Short of where it appeared, it stays where it
                    // stopped ([deliveries#trigger-boat-stops-short]).
                    _ => self.boats[b].leg = Leg::Adrift,
                },
                _ => {}
            }
        }
    }

    /// Whether the boat at `b`, its route run out, is where its move to
    /// `to` took it ([deliveries#boat-arrives]).
    ///
    /// [deliveries#boat-arrives]: ../../../docs/spec/deliveries.toml
    fn arrived(&self, b: usize, to: [f32; 2]) -> bool {
        let boat = &self.boats[b];
        distance(self.units[boat.unit].position, to) <= boat.reach
    }

    /// Has the boat at `b`, its move to its landing point given up short,
    /// turn for its ship with what it brings, or with no ship stay where
    /// it stopped with that aboard ([deliveries#boat-stops-short],
    /// [deliveries#trigger-boat-stops-short]).
    ///
    /// [deliveries#boat-stops-short]: ../../../docs/spec/deliveries.toml
    /// [deliveries#trigger-boat-stops-short]: ../../../docs/spec/deliveries.toml
    fn stop_short(&mut self, b: usize) {
        if self.boats[b].ship.is_none() {
            self.boats[b].leg = Leg::Held;
            return;
        }
        self.boats[b].leg = Leg::Back;
        self.sail_home(b);
    }

    /// Has the boat at `b`, sunk, lose what it's yet to put out.
    fn sunk(&mut self, b: usize) {
        let boat = &mut self.boats[b];
        boat.leg = Leg::Over;
        match boat.aboard {
            Aboard::Organization(r) => self.organizations[r].arriving = false,
            _ => boat.aboard = Aboard::Lost,
        }
    }

    /// Has the boat at `b`, unloading, look every [`LOOK`] for the next
    /// to put out once `deployment_delay` has passed since the last, and
    /// once there's no more and none it put out is still walking to its
    /// place, sends it back ([deliveries#deployment-delay],
    /// [deliveries#boat-returns], [deliveries#trigger-boat-returns]).
    ///
    /// [deliveries#deployment-delay]: ../../../docs/spec/deliveries.toml
    /// [deliveries#boat-returns]: ../../../docs/spec/deliveries.toml
    /// [deliveries#trigger-boat-returns]: ../../../docs/spec/deliveries.toml
    fn unload(&mut self, b: usize) {
        self.count_walkers(b);
        let soon = self.time + self.step() / 100.0;
        let boat = &mut self.boats[b];
        if boat.look > soon {
            return;
        }
        while boat.look <= soon {
            boat.look += LOOK;
        }
        if let Leg::Unloading(due) = boat.leg {
            if due > soon {
                return;
            }
            if self.put_ashore(b) {
                let boat = &mut self.boats[b];
                boat.leg = Leg::Unloading(self.time + boat.sealift.delay);
                return;
            }
            self.boats[b].leg = Leg::Waiting;
        }
        let boat = &mut self.boats[b];
        if boat.walkers.holding() {
            return;
        }
        boat.leg = Leg::Back;
        let (r, from) = (self.units[boat.unit].organization, boat.from);
        if let Some(from) = from {
            boat.reach = arriving_distance(self.units[boat.unit].position, from);
        }
        match (boat.ship, from) {
            (None, Some(from)) => self.order_move(r, from, None),
            // With its ship gone from the save, it stays where it is, as
            // when its ship's gone before it sets off.
            (None, None) => boat.leg = Leg::Adrift,
            (Some(_), _) => self.sail_home(b),
        }
    }

    /// Counts off those the boat at `b` put out that have ended their
    /// walks since it last looked.
    fn count_walkers(&mut self, b: usize) {
        let id = self.units[self.boats[b].unit].id;
        let walking = self.walkers_out_of(id);
        self.boats[b].walkers.look(walking);
    }

    /// Puts out the next of what the boat at `b` brings, its organization
    /// with the first; false when there's none left to.
    fn put_ashore(&mut self, b: usize) -> bool {
        let boat = &self.boats[b];
        let unit = &self.units[boat.unit];
        let deploy = boat.sealift.deploy;
        let made = deploy_point(unit.position, unit.facing, deploy.creation);
        let goes = deploy_point(unit.position, unit.facing, deploy.deployment);
        let facing = heading(made, goes).unwrap_or(unit.facing);
        if let Aboard::Cargo(Cargo::Organization(cargo)) = &self.boats[b].aboard {
            // With no room for it ashore, it stays aboard.
            let Some(r) = self.come_ashore(b, (**cargo).clone(), goes, facing) else {
                return false;
            };
            self.boats[b].aboard = Aboard::Organization(r);
        }
        let boat = &mut self.boats[b];
        let Aboard::Organization(r) = boat.aboard else {
            return false;
        };
        let p = boat.released;
        let Some(&u) = self.organizations[r].units.get(p) else {
            self.organizations[r].arriving = false;
            return false;
        };
        // Disbanded since, it has no more to come.
        if self.units[u].left.is_some() {
            return false;
        }
        boat.released += 1;
        let organization = &self.organizations[r];
        let place = tgmap::from_local(organization.position, facing, organization.offset_of(p));
        let full = self.max_health(u);
        let out_of = self.units[self.boats[b].unit].id;
        let unit = &mut self.units[u];
        (unit.awaited, unit.health) = (false, full);
        unit.stand_at(made, facing);
        // Walking out to its place, it has to get right there.
        unit.take(vec![place], true);
        (unit.walking_out, unit.walked_out_of) = (true, Some(out_of));
        unit.stepped_from = Some((made, facing));
        self.boats[b].walkers.sent(1);
        true
    }

    /// Puts `organization`, which the boat at `b` brings, on the map with
    /// its banner at `at`, or the nearest open spot to it, facing
    /// `facing`, its members all still aboard; none, with the side told,
    /// where there's no open spot.
    fn come_ashore(
        &mut self,
        b: usize,
        mut organization: tgmap::Organization,
        at: [f32; 2],
        facing: [f32; 2],
    ) -> Option<usize> {
        let leader = organization.primary.unwrap_or(0);
        let shape = organization.members.get(leader)?.shape;
        let spots = rings(at, facing, 1.0, BANNER_RINGS);
        let Some(stand) = self.first_clear(spots, facing, shape, &self.blocking()) else {
            let player = self.boats[b].owner;
            let template = organization.template.clone();
            self.notices.push(Notice::NotCreated { player, template });
            return None;
        };
        organization.place(stand, facing);
        let r = self.add_new_organization(organization);
        let organization = &mut self.organizations[r];
        (organization.position, organization.facing) = (stand, facing);
        organization.arriving = true;
        for &u in &organization.units {
            self.units[u].awaited = true;
        }
        // Only a regiment takes the name, not a single thing.
        let name = std::mem::take(&mut self.boats[b].name);
        if !name.is_empty() && !self.lone(r) {
            let id = self.organizations[r].id;
            self.triggers.names.push((name, id));
        }
        log::debug!(
            "{} {} coming ashore from {}",
            self.organizations[r].template,
            self.organizations[r].id,
            self.boats[b].sealift.transport
        );
        Some(r)
    }

    /// Sends what the boat at `b` put out on to the landing point once
    /// its leader's ashore.
    fn send_ashore(&mut self, b: usize) {
        let boat = &self.boats[b];
        let (Some(r), false) = (boat.organization(), boat.sent) else {
            return;
        };
        if self.destroyed(r) {
            return;
        }
        let to = boat.sent_to;
        let organization = &self.organizations[r];
        let ashore = |u: usize| !self.units[u].awaited && self.units[u].walked_out_of.is_none();
        if organization.leader_unit().is_some_and(ashore) {
            self.boats[b].sent = true;
            self.order_move(r, to, None);
        }
    }

    /// Whether `player` may give `command` to the boat on its trip at
    /// `r`: only a trigger may, and only Move, Stop or Disband
    /// ([deliveries#ordering-a-boat]).
    ///
    /// [deliveries#ordering-a-boat]: ../../../docs/spec/deliveries.toml
    pub(crate) fn may_order_boat(
        &self,
        player: u32,
        r: usize,
        command: &Command,
    ) -> Result<(), Refused> {
        let theirs = self.organizations[r].owner == player && self.triggers.ordering;
        if !theirs || self.destroyed(r) {
            return Err(Refused::NotYours);
        }
        let kept = || self.not_disposable(Thing::Unit(self.organizations[r].units[0]));
        match command {
            Command::Move { .. } | Command::Stop { .. } => Ok(()),
            Command::Disband { .. } if !kept() => Ok(()),
            _ => Err(Refused::Unable),
        }
    }

    /// Carries out `command`, a Move, Stop or Disband, for the boat on its
    /// trip at `r` ([deliveries#ordering-a-boat],
    /// [deliveries#ordering-a-boat-unloading]). Until it's begun putting
    /// out what it brings, a Move sends it to unload wherever it arrives,
    /// and a Stop holds it there with all aboard; after, either ends its
    /// unloading, and a Move takes it off the map where the move ends. A
    /// Move's facing is dropped, as for any lone unit
    /// ([deliveries#selecting-a-boat]).
    ///
    /// [deliveries#ordering-a-boat]: ../../../docs/spec/deliveries.toml
    /// [deliveries#ordering-a-boat-unloading]: ../../../docs/spec/deliveries.toml
    /// [deliveries#selecting-a-boat]: ../../../docs/spec/deliveries.toml
    pub(crate) fn order_boat(&mut self, r: usize, command: &Command) {
        let Some(b) = self.organizations[r]
            .units
            .first()
            .and_then(|&u| self.boat_of(u))
        else {
            return;
        };
        let boat = &self.boats[b];
        // One back where it appeared with what it brought, which it never
        // puts out, just goes where it's sent.
        let stranded = boat.leg == Leg::Stranded;
        let started = !matches!(boat.aboard, Aboard::Cargo(_));
        match *command {
            Command::Move { to, .. } => {
                match (stranded, started) {
                    (true, _) => {}
                    (false, true) => {
                        self.end_unloading(b);
                        self.boats[b].leg = Leg::Leaving;
                    }
                    (false, false) => {
                        let at = self.units[self.boats[b].unit].position;
                        let boat = &mut self.boats[b];
                        (boat.leg, boat.landing, boat.homing) = (Leg::Out, to, false);
                        boat.reach = arriving_distance(at, to);
                    }
                }
                self.order_move(r, to, None);
            }
            Command::Stop { .. } => {
                match (stranded, started) {
                    (true, _) => {}
                    (false, true) => {
                        self.end_unloading(b);
                        self.boats[b].leg = Leg::Adrift;
                    }
                    (false, false) => self.boats[b].leg = Leg::Held,
                }
                self.order_stop(r);
            }
            // Whatever's aboard goes with it, unpaid for and untold.
            Command::Disband { .. } => {
                self.end_unloading(b);
                self.boats[b].leg = Leg::Over;
                self.disband(r);
            }
            _ => {}
        }
    }

    /// Has the boat at `b` put out no more of the regiment it's putting
    /// out: those still aboard are never made, and the regiment's sent on
    /// once ashore only if its leader is already out.
    fn end_unloading(&mut self, b: usize) {
        let boat = &self.boats[b];
        let Aboard::Organization(r) = boat.aboard else {
            return;
        };
        let leader = self.organizations[r].primary.unwrap_or(0);
        if boat.released <= leader {
            self.boats[b].sent = true;
        }
        self.organizations[r].arriving = false;
    }

    /// The upkeep of what the boat at `b` has yet to begin putting out,
    /// which it costs its owner in its place.
    pub(crate) fn boat_ledger(&self, b: usize) -> crate::Ledger {
        let upkeep = match &self.boats[b].aboard {
            Aboard::Cargo(cargo) if self.boats[b].leg != Leg::Over => self.cargo_upkeep(cargo),
            _ => Default::default(),
        };
        crate::Ledger {
            upkeep,
            ..Default::default()
        }
    }
}

/// How near `to` a boat given a move there from `at` has to stop to
/// have arrived.
fn arriving_distance(at: [f32; 2], to: [f32; 2]) -> f32 {
    match distance(at, to) <= ARRIVES {
        true => ARRIVES_FROM_NEAR,
        false => ARRIVES,
    }
}

/// The tiles the straight line from `from` to `to` passes through, in
/// order, both ends' included.
fn tiles_along(from: [f32; 2], to: [f32; 2]) -> Vec<Tile> {
    let size = tgmap::pathing::CELL_SIZE;
    let (mut tile, last) = (Tile::at(from), Tile::at(to));
    let way = crate::displacement(from, to);
    let step = way.map(|d| if d > 0.0 { 1 } else { -1 });
    // How far along the line, as a fraction of it, the next tile edge
    // on each axis is, and how far each tile across takes it.
    let next = |axis: usize, at: i32| {
        if way[axis] == 0.0 {
            return f32::INFINITY;
        }
        let edge = (at + i32::from(step[axis] > 0)) as f32 * size;
        (edge - from[axis]) / way[axis]
    };
    let mut crossing = [next(0, tile.x), next(1, tile.y)];
    let across = way.map(|d| {
        if d == 0.0 {
            f32::INFINITY
        } else {
            size / d.abs()
        }
    });
    let mut tiles = vec![tile];
    while tile != last && tiles.len() < 100_000 {
        let axis = usize::from(crossing[1] < crossing[0]);
        if crossing[axis] > 1.0 {
            break;
        }
        match axis {
            0 => tile.x += step[0],
            _ => tile.y += step[1],
        }
        crossing[axis] += across[axis];
        tiles.push(tile);
    }
    tiles
}

#[cfg(test)]
mod tests {
    use tgdata::{DeployPoints, Id, Sealift, Shape};
    use tgmap::{Domain, Tile};

    use super::Leg;
    use crate::targets::Thing;
    use crate::testing::*;
    use crate::{Command, Refused, World};

    /// Open ground whose east, from 60 on, is sea, with a boat that
    /// carries a [`raised_company`] three abreast and a lone
    /// [`truck`] ashore.
    fn coast() -> World {
        let mut w = headquarters();
        for y in 0..w.pathing.side as i32 {
            for x in 30..w.pathing.side as i32 {
                w.pathing.set(Tile::new(x, y), Domain::Naval);
            }
        }
        let mut boat = member(0, [0.0, 0.0], 3.0);
        boat.template = "boat".into();
        let boat = organization(0, "boat", 0, boat);
        w.rules.raisable.insert("boat".into(), boat);
        let body = crate::Body {
            shape: Shape::Circle { radius: 1.0 },
            water: true,
            ethereal: false,
        };
        w.rules.bodies.insert("boat".into(), body);
        let mut company = raised_company(&mut w, 1);
        company.formations[0].offsets = vec![[-2.0, 0.0], [2.0, 0.0], [0.0, 0.0]];
        company.primary = Some(2);
        w.rules.raisable.insert("company".into(), company);
        let sealift = Sealift {
            transport: "boat".into(),
            delay: 0.5,
            deploy: DeployPoints {
                creation: [0.0, 2.5],
                deployment: [0.0, 8.0],
            },
        };
        w.rules.sealifts.insert("company".into(), sealift.clone());
        w.rules.sealifts.insert("truck".into(), sealift);
        w
    }

    fn sail(w: &mut World, template: &str, from: [f32; 2], to: [f32; 2], name: &str) -> bool {
        w.sail_in_named(1, &Id::from(template), from, to, name)
    }

    #[test]
    fn a_boat_lands_its_regiment_on_the_shore_on_its_way_and_sails_back() {
        let mut w = coast();
        assert!(sail(
            &mut w,
            "company",
            [70.0, 40.0],
            [30.0, 40.0],
            "Marines"
        ));
        let boat = w.boats[0].unit;
        assert_eq!(w.units[boat].position, [70.0, 40.0]);
        assert_eq!(w.units[boat].domain, Domain::Naval);
        // It takes only a boat's orders, and only from a trigger.
        let r = w.units[boat].organization;
        assert!(!w.commands(1, r));
        let attack = Command::Attack {
            organization: r,
            to: [65.0, 40.0],
        };
        let stop = Command::Stop { organization: r };
        assert!(w.uncommanded_organization(r));
        assert_eq!(w.check(1, &stop), Err(Refused::NotYours));
        w.triggers.ordering = true;
        assert_eq!(w.check(1, &attack), Err(Refused::Unable));
        assert_eq!(w.check(1, &stop), Ok(()));
        assert_eq!(w.check(2, &stop), Err(Refused::NotYours));
        w.triggers.ordering = false;
        // With nothing to fire, it isn't offered Attack
        // (`commands#water-transport-commands`).
        assert!(!w.offers_attack(r));
        // The last tile of its water before the land, at the line's end.
        assert_eq!(w.boats[0].landing, [61.0, 41.0]);
        run_until(&mut w, 30.0, |w| w.boats[0].organization().is_some());
        let r = w.boats[0].organization().unwrap();
        assert!(w.offers_attack(r));
        let out = |w: &World| {
            (w.organizations[r].units.iter())
                .filter(|&&u| !w.units[u].awaited)
                .count()
        };
        assert_eq!(out(&w), 1);
        // The banner stands 8 ahead of the boat, ashore.
        let banner = w.organizations[r].position;
        assert!(banner[0] < 60.0, "{banner:?}");
        assert_eq!(w.organizations[r].hq, None);
        let named = ("Marines".to_string(), w.organizations[r].id);
        assert!(w.triggers.names.contains(&named));
        // One more at the boat's look after each half second.
        run(&mut w, 0.7);
        assert_eq!(out(&w), 2);
        run(&mut w, 0.7);
        assert_eq!(out(&w), 3);
        // Then back where it came from, and gone.
        run_until(&mut w, 30.0, |w| w.boats[0].leg == Leg::Over);
        assert!(w.units[boat].left.is_some());
        assert!(near(w.units[boat].position, [70.0, 40.0]));
        // The regiment was sent back to the landing point, so it waits
        // at the water's edge.
        run_until(&mut w, 60.0, |w| !w.underway(r));
        let at = w.organizations[r].position;
        assert!(at[0] > 54.0 && at[0] < 61.0, "{at:?}");
    }

    #[test]
    fn a_boat_stopped_off_its_landing_point_isnt_moved_onto_it() {
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let boat = w.boats[0].unit;
        // Off its line as it comes in, it stops level with its point,
        // beside it.
        let landing = w.boats[0].landing;
        run_until(&mut w, 30.0, |w| {
            crate::distance(w.units[boat].position, landing) < 1.0
        });
        let beside = [w.units[boat].position[0], w.units[boat].position[1] + 0.4];
        (w.units[boat].position, w.units[boat].previous) = (beside, beside);
        run_until(&mut w, 30.0, |w| w.boats[0].leg != Leg::Out);
        let (stopped, came_in) = (w.units[boat].position, w.units[boat].facing);
        assert!(
            crate::distance(stopped, w.boats[0].landing) > 0.1,
            "{stopped:?}"
        );
        // It puts its men out from there, the way it came in.
        run_until(&mut w, 30.0, |w| w.boats[0].leg == Leg::Back);
        assert!(w.boats[0].cargo().is_none());
        assert_eq!(w.units[boat].position, stopped);
        assert_eq!(w.units[boat].facing, came_in);
    }

    #[test]
    fn a_trigger_boat_stopped_short_keeps_its_cargo_aboard_where_it_stopped() {
        let mut w = coast();
        let before = w.ledger(1).upkeep;
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let boat = w.boats[0].unit;
        run(&mut w, 2.0);
        // Its move given up well short of its landing point.
        let r = w.units[boat].organization;
        w.order_stop(r);
        run_until(&mut w, 5.0, |w| w.boats[0].leg != Leg::Out);
        assert_eq!(w.boats[0].leg, Leg::Held);
        let stopped = w.units[boat].position;
        assert!(crate::distance(stopped, w.boats[0].landing) > 0.5);
        run(&mut w, 30.0);
        assert_eq!(w.boats[0].leg, Leg::Held);
        assert!(w.boats[0].cargo().is_some());
        assert_eq!(w.units[boat].position, stopped);
        assert_eq!(w.organizations.len(), 1);
        assert!(w.notices.is_empty(), "{:?}", w.notices);
        assert_ne!(w.ledger(1).upkeep, before);
        // A save has it as still on its way out, and it stays held.
        reload(&mut w);
        run(&mut w, 5.0);
        assert_eq!(w.boats[0].leg, Leg::Held);
    }

    #[test]
    fn a_trigger_boat_stopped_short_on_its_way_back_stays_on_the_map() {
        // `deliveries#trigger-boat-stops-short`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let boat = w.boats[0].unit;
        run_until(&mut w, 60.0, |w| w.boats[0].leg == Leg::Back);
        run(&mut w, 1.0);
        let r = w.units[boat].organization;
        w.order_stop(r);
        run_until(&mut w, 5.0, |w| w.boats[0].leg != Leg::Back);
        assert_eq!(w.boats[0].leg, Leg::Adrift);
        run(&mut w, 10.0);
        assert!(w.units[boat].alive() && w.units[boat].left.is_none());
    }

    fn move_to(organization: usize, to: [f32; 2]) -> Command {
        Command::Move {
            organization,
            to,
            facing: Some([0.0, 1.0]),
        }
    }

    /// The boat's organization, and its unit, of the boat at `b`.
    fn boat(w: &World, b: usize) -> (usize, usize) {
        let u = w.boats[b].unit;
        (w.units[u].organization, u)
    }

    #[test]
    fn a_boat_moved_on_its_way_out_unloads_where_it_arrives() {
        // `deliveries#ordering-a-boat`, `deliveries#selecting-a-boat`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let (r, u) = boat(&w, 0);
        let sent_to = w.boats[0].sent_to;
        run(&mut w, 1.0);
        let from = w.units[u].position;
        by_trigger(&mut w, 1, move_to(r, [62.0, 34.0]));
        // No player's reaches it, nor may one be queued behind its trip.
        assert_eq!(
            w.check(1, &move_to(r, [62.0, 34.0])),
            Err(Refused::NotYours)
        );
        w.triggers.ordering = true;
        let queued = Command::Queued {
            command: move_to(r, [64.0, 40.0]).into(),
        };
        assert_eq!(w.check(1, &queued), Err(Refused::Unable));
        w.triggers.ordering = false;
        // Saved on its way, it still goes there to unload.
        run(&mut w, 1.0);
        reload(&mut w);
        run_until(&mut w, 30.0, |w| w.boats[0].leg != Leg::Out);
        assert!(matches!(w.boats[0].leg, Leg::Unloading(_)));
        assert!(near(w.units[u].position, [62.0, 34.0]));
        // The dragged facing is dropped: it faces the way it came.
        let came = crate::heading(from, [62.0, 34.0]).unwrap();
        assert!(near(w.units[u].facing, came), "{:?}", w.units[u].facing);
        // What it brings still goes where it was sent.
        assert_eq!(w.boats[0].sent_to, sent_to);
        assert_eq!(w.saved_trip(0).landing, sent_to);
        run_until(&mut w, 30.0, |w| w.boats[0].released == 3);
    }

    #[test]
    fn a_boat_stopped_on_its_way_out_holds_its_cargo_till_moved() {
        // `deliveries#ordering-a-boat`
        let mut w = coast();
        let before = w.ledger(1).upkeep;
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let (r, u) = boat(&w, 0);
        run(&mut w, 1.0);
        by_trigger(&mut w, 1, Command::Stop { organization: r });
        assert_eq!(w.boats[0].leg, Leg::Held);
        run(&mut w, 1.0);
        let stopped = w.units[u].position;
        run(&mut w, 20.0);
        assert_eq!(w.boats[0].leg, Leg::Held);
        assert_eq!(w.units[u].position, stopped);
        assert!(w.boats[0].cargo().is_some());
        assert_ne!(w.ledger(1).upkeep, before);
        // Moved again, it unloads where it arrives.
        by_trigger(&mut w, 1, move_to(r, [64.0, 40.0]));
        run_until(&mut w, 30.0, |w| w.boats[0].organization().is_some());
        assert!(near(w.units[u].position, [64.0, 40.0]));
    }

    #[test]
    fn a_ships_boat_stopped_on_its_way_out_stays_and_disbanded_brings_nothing_back() {
        // `deliveries#ordering-a-boat`
        let (mut w, ship) = harbour();
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 3.0, |w| !w.boats.is_empty());
        let (r, u) = boat(&w, 0);
        run(&mut w, 1.0);
        by_trigger(&mut w, 1, Command::Stop { organization: r });
        run(&mut w, 20.0);
        assert_eq!(w.boats[0].leg, Leg::Held);
        assert!(w.units[u].alive());
        assert!(w.ledger(1).upkeep.get("ammo") > 0.0);
        // A save has it stopped still.
        reload(&mut w);
        run(&mut w, 5.0);
        assert_eq!(w.boats[0].leg, Leg::Held);
        let (money, organizations) = (w.stockpile(1), w.organizations.len());
        w.notices.clear();
        by_trigger(&mut w, 1, Command::Disband { organization: r });
        assert_eq!(w.boats[0].leg, Leg::Over);
        assert!(w.units[u].left.is_some());
        run(&mut w, 5.0);
        assert_eq!(w.stockpile(1), money);
        assert_eq!(w.organizations.len(), organizations);
        assert_eq!(w.ledger(1).upkeep.get("ammo"), 0.0);
        assert!(w.notices.is_empty(), "{:?}", w.notices);
    }

    #[test]
    fn a_resigned_sides_boat_goes_with_what_its_yet_to_put_out() {
        // `deliveries#delivery-side-resigns`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let (_, u) = boat(&w, 0);
        w.fates.get_mut(&1).unwrap().resigned = true;
        let organizations = w.organizations.len();
        run(&mut w, 2.5);
        assert_eq!(w.boats[0].leg, Leg::Over);
        assert!(w.units[u].left.is_some());
        assert_eq!(w.organizations.len(), organizations);
    }

    #[test]
    fn a_resigned_sides_ships_boat_stays_while_its_ship_does() {
        // `deliveries#delivery-side-resigns`, `deliveries#delivered-after-resigning`
        let (mut w, ship) = harbour();
        w.rules.constructed.insert(Id::from("ship"));
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 3.0, |w| !w.boats.is_empty());
        let (_, u) = boat(&w, 0);
        w.fates.get_mut(&1).unwrap().resigned = true;
        run(&mut w, 3.0);
        assert!(w.units[u].alive() && !w.destroyed(ship));
        // What it puts out goes, with the men still aboard never made.
        run_until(&mut w, 60.0, |w| w.boats[0].organization().is_some());
        let r = w.boats[0].organization().unwrap();
        run_until(&mut w, 5.0, |w| w.destroyed(r));
        let released = w.boats[0].released;
        run_until(&mut w, 10.0, |w| w.boats[0].leg == Leg::Back);
        assert_eq!(w.boats[0].released, released);
        assert!(w.destroyed(r) && w.units[u].alive());
        // Its ship gone, it goes too.
        w.destroy(ship);
        run(&mut w, 2.5);
        assert!(!w.units[u].alive());
    }

    #[test]
    fn a_boat_moved_while_unloading_puts_out_no_more_and_goes_where_the_move_ends() {
        // `deliveries#ordering-a-boat-unloading`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let (r, u) = boat(&w, 0);
        run_until(&mut w, 30.0, |w| w.boats[0].released == 1);
        let company = w.boats[0].organization().unwrap();
        by_trigger(&mut w, 1, move_to(r, [70.0, 30.0]));
        run_until(&mut w, 30.0, |w| w.boats[0].leg == Leg::Over);
        assert_eq!(w.boats[0].released, 1);
        assert!(w.units[u].left.is_some());
        assert!(near(w.units[u].position, [70.0, 30.0]));
        // The rest are never made, and with its leader aboard the
        // regiment stays where it landed.
        let out = |w: &World| (w.survivors(company)).count();
        run(&mut w, 10.0);
        assert_eq!(out(&w), 1);
        assert!(!w.organizations[company].arriving);
        assert!(!w.underway(company));
        assert!(!w.destroyed(company));
    }

    #[test]
    fn a_boat_moved_on_its_way_back_and_saved_is_taken_off_where_the_move_ends() {
        // `deliveries#ordering-a-boat-unloading`, `saved-games#load-boat-way-back`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let (r, u) = boat(&w, 0);
        run_until(&mut w, 60.0, |w| w.boats[0].leg == Leg::Back);
        by_trigger(&mut w, 1, move_to(r, [70.0, 20.0]));
        run(&mut w, 1.0);
        reload(&mut w);
        assert_eq!(w.boats[0].leg, Leg::Leaving);
        run_until(&mut w, 30.0, |w| w.boats[0].leg == Leg::Over);
        assert!(near(w.units[u].position, [70.0, 20.0]));
    }

    #[test]
    fn a_boat_stopped_while_unloading_puts_out_no_more_and_stays() {
        // `deliveries#ordering-a-boat-unloading`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let (r, u) = boat(&w, 0);
        run_until(&mut w, 30.0, |w| w.boats[0].released == 1);
        by_trigger(&mut w, 1, Command::Stop { organization: r });
        run(&mut w, 20.0);
        assert_eq!(w.boats[0].leg, Leg::Adrift);
        assert_eq!(w.boats[0].released, 1);
        assert!(w.units[u].alive());
        // Once its man has walked to his place it lets go of the state.
        assert!(!w.boats[0].holding_unloading());
    }

    /// When each of what the boat at `b` brings was put out, by running
    /// `w` until all are out.
    fn put_out_times(w: &mut World, b: usize) -> Vec<f32> {
        let mut times = Vec::new();
        run_until(w, 60.0, |w| {
            while times.len() < w.boats[b].released {
                times.push(w.time);
            }
            w.boats[b].released == 3
        });
        while times.len() < w.boats[b].released {
            times.push(w.time);
        }
        times
    }

    #[test]
    fn a_boat_puts_its_cargo_out_at_its_looks_after_each_delay() {
        // `deliveries#deployment-delay`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        let times = put_out_times(&mut w, 0);
        for pair in times.windows(2) {
            let apart = pair[1] - pair[0];
            assert!((0.55..=0.7).contains(&apart), "{times:?}");
        }
    }

    #[test]
    fn a_boat_waits_for_all_it_put_out_to_reach_their_places_before_sailing_back() {
        // `deliveries#trigger-boat-returns`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        put_out_times(&mut w, 0);
        let boat = w.units[w.boats[0].unit].id;
        let mut walked = false;
        run_until(&mut w, 30.0, |w| {
            if w.boats[0].leg == Leg::Back {
                return true;
            }
            walked |= w.walking_out_of(boat);
            // The boat holds the state while they walk, they never do.
            let unit = Thing::Unit(w.boats[0].unit);
            assert_eq!(w.in_trigger_state(unit, 38), w.walking_out_of(boat));
            let walker = w.units.iter().position(|u| u.walked_out_of == Some(boat));
            assert!(walker.is_none_or(|u| !w.in_trigger_state(Thing::Unit(u), 38)));
            assert!(matches!(w.boats[0].leg, Leg::Unloading(_) | Leg::Waiting));
            false
        });
        assert!(walked);
        assert!(!w.walking_out_of(boat));
        assert!(!w.saved_trip(0).holding);
    }

    #[test]
    fn a_boat_appears_on_the_nearest_water_or_not_at_all() {
        let mut w = coast();
        // Four inland, it appears on the water's edge.
        assert!(sail(&mut w, "company", [56.0, 40.0], [30.0, 40.0], ""));
        let at = w.units[w.boats[0].unit].position;
        assert!(at[0] >= 60.0 && at[0] <= 64.0, "{at:?}");
        // More than 8 inland, nothing's made.
        let (units, boats) = (w.units.len(), w.boats.len());
        assert!(!sail(&mut w, "company", [40.0, 40.0], [30.0, 40.0], ""));
        assert_eq!((w.units.len(), w.boats.len()), (units, boats));
    }

    #[test]
    fn a_boat_sent_to_the_water_or_with_nothing_to_carry_is_never_made() {
        let mut w = coast();
        assert!(!sail(&mut w, "company", [70.0, 40.0], [75.0, 20.0], ""));
        assert!(!sail(&mut w, "boat", [70.0, 40.0], [30.0, 40.0], ""));
        assert!(w.boats.is_empty() && w.organizations.is_empty());
    }

    #[test]
    fn a_boat_sunk_on_its_way_brings_nothing_and_carries_its_cargos_upkeep_till_then() {
        let mut w = coast();
        let before = w.ledger(1).upkeep;
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        assert_ne!(w.ledger(1).upkeep, before);
        run(&mut w, 1.0);
        w.kill(w.boats[0].unit);
        run(&mut w, 30.0);
        assert_eq!(w.boats[0].leg, Leg::Over);
        assert!(w.boats[0].organization().is_none());
        assert_eq!(w.organizations.len(), 1);
    }

    #[test]
    fn a_boat_with_no_room_ashore_stays_with_its_cargo_for_good() {
        let mut w = coast();
        // A rock over the shore where the regiment would stand.
        w.scenery.push(tgmap::Obstacle {
            position: [52.0, 41.0],
            facing: [0.0, 1.0],
            shape: Shape::Circle { radius: 8.0 },
            soft: Shape::Circle { radius: 8.0 },
        });
        let before = w.ledger(1).upkeep;
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        run_until(&mut w, 60.0, |w| w.boats[0].leg == Leg::Stranded);
        let failed = crate::Notice::NotCreated {
            player: 1,
            template: "company".into(),
        };
        assert!(w.notices.contains(&failed));
        let boat = w.boats[0].unit;
        assert!(w.units[boat].alive());
        assert!(near(w.units[boat].position, [70.0, 40.0]));
        run(&mut w, 10.0);
        assert!(w.units[boat].alive());
        assert_eq!(w.organizations.len(), 1);
        assert_ne!(w.ledger(1).upkeep, before);
    }

    /// What a save keeps of the boat at `b`'s trip, as this project's
    /// saves write it.
    fn saved_boat(w: &World, b: usize) -> tgmap::Afloat {
        let trip = w.saved_trip(b);
        tgmap::Afloat {
            id: w.units[w.boats[b].unit].id,
            transport: tgck::map::Transport {
                version: 6,
                template: trip.cargo.to_string(),
                layout: None,
                destination: trip.landing,
                started: trip.started,
                assigned: true,
                to_deliver: trip.members as u32,
                delivered: trip.delivered as u32,
                old: None,
                last_delivered: Some(trip.regiment.unwrap_or(0)),
                next_slot: 0,
                cargo_cost: saved_cost(w, trip.cargo_cost.as_ref()),
                cargo_upkeep: Vec::new(),
                summon: Some(trip.from),
                delivered_name: Some(trip.name.clone()),
                hq: Some(0),
            },
            unloading: trip.unloading,
            holding: trip.holding,
            target: trip.ship,
        }
    }

    /// Has the trip of `w`'s first boat saved, put away and resumed from
    /// what was saved, as loading does, those still aboard left out as in
    /// AA's saves.
    fn reload(w: &mut World) {
        let saved = saved_boat(w, 0);
        if let Some(r) = w.boats[0].organization() {
            let released = w.boats[0].released;
            w.organizations[r].units.truncate(released);
        }
        w.boats.clear();
        w.resume_boats(&[saved]);
    }

    /// Sails a company in on [`coast`] until `until` holds, then
    /// [`reload`]s the boat's trip.
    fn resumed(until: impl Fn(&World) -> bool) -> World {
        let mut w = coast();
        assert!(sail(
            &mut w,
            "company",
            [70.0, 40.0],
            [30.0, 40.0],
            "Marines"
        ));
        run_until(&mut w, 60.0, until);
        reload(&mut w);
        w
    }

    /// The companies on the map, by index into [`World::organizations`].
    fn companies(w: &World) -> Vec<usize> {
        (0..w.organizations.len())
            .filter(|&r| w.organizations[r].template.as_str() == "company")
            .collect()
    }

    #[test]
    fn a_saved_boat_goes_on_with_its_trip_and_puts_all_it_brings_out_once() {
        type Until = fn(&World) -> bool;
        let stages: [(&str, Until); 5] = [
            ("sailing out", |w| w.time >= 1.0),
            ("one out", |w| w.boats[0].released == 1),
            ("two out", |w| w.boats[0].released == 2),
            ("all out", |w| w.boats[0].released == 3),
            ("sailing back", |w| w.boats[0].leg == Leg::Back),
        ];
        for (stage, until) in stages {
            let mut w = resumed(until);
            assert_eq!(w.boats.len(), 1, "{stage}");
            run_until(&mut w, 60.0, |w| w.boats[0].leg == Leg::Over);
            let boat = w.boats[0].unit;
            assert!(near(w.units[boat].position, [70.0, 40.0]), "{stage}");
            let companies = companies(&w);
            assert_eq!(companies.len(), 1, "{stage}");
            let units = &w.organizations[companies[0]].units;
            assert_eq!(units.len(), 3, "{stage}");
            assert!(units.iter().all(|&u| !w.units[u].awaited), "{stage}");
            let named = ("Marines".to_string(), w.organizations[companies[0]].id);
            assert!(w.triggers.names.contains(&named), "{stage}");
        }
    }

    #[test]
    fn passengers_saved_walking_from_the_boat_all_carry_on_to_their_places() {
        // `saved-games#load-walking-out`
        let mut w = coast();
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        run_until(&mut w, 60.0, |w| w.boats[0].released == 2);
        let r = w.boats[0].organization().unwrap();
        let out: Vec<usize> = w.organizations[r].units[..2].to_vec();
        assert!(out.iter().all(|&u| w.units[u].walking_out));
        let saved: std::collections::HashMap<u32, tgmap::Underway> = (out.iter())
            .map(|&u| (w.units[u].id, w.unit_midway(u)))
            .collect();
        for &u in &out {
            w.units[u].halt();
            w.units[u].walking_out = false;
        }
        w.resume_underway(&saved);
        for &u in &out {
            let unit = &w.units[u];
            assert!(!unit.walking_out && unit.moving(), "{u}");
            assert_eq!(unit.walked_out_of, Some(w.units[w.boats[0].unit].id));
        }
    }

    #[test]
    fn a_boat_saved_waiting_sails_back_once_the_first_it_put_out_is_in_place() {
        // `saved-games#load-boat-waits`
        let mut w = resumed(|w| w.boats[0].leg == Leg::Waiting);
        assert_eq!(w.boats[0].leg, Leg::Waiting);
        let boat = w.units[w.boats[0].unit].id;
        let walking = |w: &World| {
            (w.units.iter())
                .filter(|u| u.alive() && u.moving() && u.walked_out_of == Some(boat))
                .count()
        };
        let before = walking(&w);
        assert!(before > 1, "{before}");
        run_until(&mut w, 30.0, |w| w.boats[0].leg == Leg::Back);
        assert!(walking(&w) > 0, "it waited for all of them");
        assert!(walking(&w) < before);

        // Saved holding it with none walking, it waits for good.
        let mut w = resumed(|w| w.boats[0].leg == Leg::Waiting);
        for unit in &mut w.units {
            if unit.walked_out_of == Some(boat) {
                unit.halt();
            }
        }
        run(&mut w, 10.0);
        assert_eq!(w.boats[0].leg, Leg::Waiting);
    }

    #[test]
    fn a_saved_boat_tells_its_way_out_from_its_way_back() {
        let w = coast();
        let mut sailing = w.clone();
        assert!(sail(
            &mut sailing,
            "company",
            [70.0, 40.0],
            [30.0, 40.0],
            ""
        ));
        run(&mut sailing, 1.0);
        let out = sailing.saved_trip(0);
        assert!(!out.started && out.delivered == 0 && out.unloading.is_none());
        assert!(!out.holding);
        // `saved-games#save-walking-out`
        run_until(&mut sailing, 60.0, |w| w.boats[0].released == 1);
        let r = sailing.boats[0].organization().unwrap();
        let first = sailing.organizations[r].units[0];
        let deploy = sailing.unit_midway(first).deploy.unwrap();
        assert_eq!(deploy.from, sailing.units[sailing.boats[0].unit].id);
        assert!(sailing.saved_trip(0).holding);
        run_until(&mut sailing, 60.0, |w| w.boats[0].leg == Leg::Back);
        let back = sailing.saved_trip(0);
        assert!(back.started && back.delivered == 3 && back.unloading.is_none());
        assert_eq!(
            back.regiment,
            Some(sailing.organizations[companies(&sailing)[0]].id)
        );
        // A single thing is no regiment.
        let mut truck = w.clone();
        assert!(sail(&mut truck, "truck", [70.0, 40.0], [30.0, 40.0], ""));
        run_until(&mut truck, 60.0, |w| w.boats[0].leg == Leg::Back);
        let back = truck.saved_trip(0);
        assert!(back.started && back.delivered == 1 && back.regiment.is_none());
    }

    #[test]
    fn a_saved_stranded_boat_stays_with_its_cargo() {
        let mut w = coast();
        w.scenery.push(tgmap::Obstacle {
            position: [52.0, 41.0],
            facing: [0.0, 1.0],
            shape: Shape::Circle { radius: 8.0 },
            soft: Shape::Circle { radius: 8.0 },
        });
        let before = w.ledger(1).upkeep;
        assert!(sail(&mut w, "company", [70.0, 40.0], [30.0, 40.0], ""));
        run_until(&mut w, 60.0, |w| w.boats[0].leg == Leg::Stranded);
        let trip = w.saved_trip(0);
        assert!(!trip.started && trip.delivered == trip.members);
        let saved = saved_boat(&w, 0);
        w.boats.clear();
        w.resume_boats(&[saved]);
        assert_eq!(w.boats[0].leg, Leg::Stranded);
        run(&mut w, 10.0);
        assert!(w.units[w.boats[0].unit].alive());
        assert!(companies(&w).is_empty());
        assert_ne!(w.ledger(1).upkeep, before);
    }

    #[test]
    fn a_single_thing_brought_ashore_isnt_named() {
        let mut w = coast();
        assert!(sail(&mut w, "truck", [70.0, 40.0], [30.0, 40.0], "HQ"));
        run_until(&mut w, 30.0, |w| w.boats[0].organization().is_some());
        assert!(w.triggers.names.is_empty());
    }

    /// [`coast`] with player 1's ship at 74,40 facing north, which
    /// recruits the company for 100 in 2 seconds, and 500 to spend.
    fn harbour() -> (World, usize) {
        let mut w = coast();
        let mut ship = member(0, [74.0, 40.0], 2.0);
        ship.template = "ship".into();
        ship.shape = Some(Shape::Circle { radius: 2.0 });
        let ship = organization(60, "ship", 1, ship);
        w.rules.raisable.insert("ship".into(), ship);
        let body = crate::Body {
            shape: Shape::Circle { radius: 2.0 },
            water: true,
            ethereal: false,
        };
        w.rules.bodies.insert("ship".into(), body);
        w.rules
            .recruit_lists
            .insert("ship".into(), vec!["company".into()]);
        w.rules.recruit_times.insert("company".into(), 2.0);
        w.rules.economies.insert(
            "company".into(),
            tgdata::Economy {
                cost: amounts(&[("money", 100.0)]),
                upkeep: amounts(&[("ammo", 10.0)]),
                ..Default::default()
            },
        );
        w.rules.economy = tgdata::EconomyRules {
            resources: aa_resources(),
            stockpile_max: 99999.0,
            ..Default::default()
        };
        w.set_stockpile(1, 500.0);
        let r = w
            .raise(&"ship".into(), 1, [74.0, 40.0], [0.0, -1.0])
            .unwrap();
        (w, r)
    }

    fn deliver_from(organization: usize, to: [f32; 2]) -> crate::Command {
        crate::Command::DeliverFrom {
            organization,
            template: "company".into(),
            to,
        }
    }

    #[test]
    fn a_ships_recruit_is_queued_then_its_boat_lands_it_and_goes_home_to_the_ship() {
        // `recruiting#battleship-queue`, `deliveries#boat-launch`,
        // `deliveries#ashore-move-to-target`, `deliveries#boat-returns`
        let (mut w, ship) = harbour();
        let s = w.organizations[ship].units[0];
        assert_eq!(w.recruiting_unit(ship), Some(s));
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        assert_eq!(w.stockpile(1), 400.0);
        assert_eq!(w.yard(s).unwrap().queue.len(), 1);
        assert!(w.boats.is_empty());
        run_until(&mut w, 3.0, |w| !w.boats.is_empty());
        assert!(w.yard(s).unwrap().queue.is_empty());
        let launched = crate::Notice::Launched { player: 1, boat: 0 };
        assert!(w.notices.contains(&launched));
        let boat = w.boats[0].unit;
        // By the ship, clear of it.
        let apart = crate::distance(w.units[boat].position, w.units[s].position);
        assert!((2.9..3.6).contains(&apart), "{apart}");
        assert_eq!(w.boats[0].ship, Some(s));
        // Its cargo's upkeep is the boat's till it's put out.
        assert!(w.ledger(1).upkeep.get("ammo") > 0.0);
        run_until(&mut w, 60.0, |w| w.boats[0].organization().is_some());
        let r = w.boats[0].organization().unwrap();
        // Attached to no HQ, and sent on to the aimed place.
        assert_eq!(w.organizations[r].hq, None);
        run_until(&mut w, 60.0, |w| w.boats[0].leg == Leg::Over);
        assert!(w.units[boat].left.is_some());
        let home = crate::distance(w.units[boat].position, w.units[s].position);
        assert!(home < 4.0, "{home}");
        run_until(&mut w, 60.0, |w| near(w.destination(r), [30.0, 40.0]));
        // The boat's going leaves the regiment it put out.
        crate::testing::run(&mut w, 10.0);
        let units = &w.organizations[r].units;
        assert!(!units.is_empty() && units.iter().all(|&u| w.units[u].left.is_none()));
        let failed = |n: &crate::Notice| matches!(n, crate::Notice::NotUnloaded { .. });
        assert!(!w.notices.iter().any(failed));
    }

    #[test]
    fn a_ships_boat_home_with_all_it_brought_gives_back_its_cost() {
        // `deliveries#boat-returns`
        let (mut w, ship) = harbour();
        // A rock over the shore where the regiment would stand.
        w.scenery.push(tgmap::Obstacle {
            position: [50.0, 41.0],
            facing: [0.0, 1.0],
            shape: Shape::Circle { radius: 10.0 },
            soft: Shape::Circle { radius: 10.0 },
        });
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 120.0, |w| {
            w.boats.first().is_some_and(|b| b.leg == Leg::Over)
        });
        let back = crate::Notice::NotUnloaded {
            player: 1,
            template: "company".into(),
        };
        assert!(w.notices.contains(&back));
        assert!(w.units[w.boats[0].unit].left.is_some());
        assert!(w.stockpile(1) > 490.0, "{}", w.stockpile(1));
    }

    #[test]
    fn a_ships_boat_stopped_short_goes_home_with_its_cargo_for_its_cost() {
        let (mut w, ship) = harbour();
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 60.0, |w| !w.boats.is_empty());
        let boat = w.boats[0].unit;
        let companies = w.organizations.len();
        run(&mut w, 2.0);
        // Its move given up well short of its landing point.
        let r = w.units[boat].organization;
        w.order_stop(r);
        run_until(&mut w, 5.0, |w| w.boats[0].leg != Leg::Out);
        assert_eq!(w.boats[0].leg, Leg::Back);
        assert!(w.boats[0].cargo().is_some());
        run_until(&mut w, 60.0, |w| w.boats[0].leg == Leg::Over);
        assert!(w.units[boat].left.is_some());
        assert_eq!(w.organizations.len(), companies, "nothing was put out");
        let back = crate::Notice::NotUnloaded {
            player: 1,
            template: "company".into(),
        };
        assert!(w.notices.contains(&back));
        assert!(w.stockpile(1) > 490.0, "{}", w.stockpile(1));
    }

    #[test]
    fn a_ships_boat_stopped_short_on_its_way_home_is_taken_off_there() {
        // `deliveries#boat-stops-short`
        let (mut w, ship) = harbour();
        let s = w.organizations[ship].units[0];
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 120.0, |w| {
            w.boats.first().is_some_and(|b| b.leg == Leg::Back)
        });
        let boat = w.boats[0].unit;
        run(&mut w, 1.0);
        let r = w.units[boat].organization;
        w.order_stop(r);
        run_until(&mut w, 5.0, |w| w.boats[0].leg == Leg::Over);
        assert!(w.units[boat].left.is_some());
        let apart = crate::distance(w.units[boat].position, w.units[s].position);
        assert!(apart > 4.0, "{apart}");
    }

    #[test]
    fn a_ships_boat_follows_its_ship_home() {
        // `deliveries#boat-returns`
        let (mut w, ship) = harbour();
        let s = w.organizations[ship].units[0];
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 60.0, |w| {
            w.boats.first().is_some_and(|b| b.leg == Leg::Back)
        });
        crate::testing::move_to(&mut w, 1, ship, [74.0, 10.0]);
        run_until(&mut w, 60.0, |w| w.boats[0].leg == Leg::Over);
        let boat = w.boats[0].unit;
        let home = crate::distance(w.units[boat].position, w.units[s].position);
        assert!(home < 4.0, "{home}");
        // Caught up with it well north of where it was launched.
        assert!(
            w.units[boat].position[1] < 35.0,
            "{:?}",
            w.units[boat].position
        );
    }

    #[test]
    fn a_ships_boat_whose_ship_is_gone_stays_where_it_is() {
        // `deliveries#boat-returns`
        let (mut w, ship) = harbour();
        let s = w.organizations[ship].units[0];
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 60.0, |w| {
            w.boats.first().is_some_and(|b| b.leg == Leg::Back)
        });
        w.kill(s);
        run_until(&mut w, 120.0, |w| w.boats[0].leg == Leg::Adrift);
        assert!(w.units[w.boats[0].unit].alive());
    }

    #[test]
    fn a_saved_ships_boat_goes_on_with_its_trip_and_home_to_its_ship() {
        // `saved-games#load-boat-carries-on`, `saved-games#save-boat`
        type Until = fn(&World) -> bool;
        let stages: [(&str, Until); 3] = [
            ("sailing out", |w| !w.boats.is_empty() && w.time >= 4.0),
            ("unloading", |w| {
                w.boats.first().is_some_and(|b| b.released == 1)
            }),
            ("sailing back", |w| {
                w.boats.first().is_some_and(|b| b.leg == Leg::Back)
            }),
        ];
        for (stage, until) in stages {
            let (mut w, ship) = harbour();
            let s = w.organizations[ship].units[0];
            w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
            run_until(&mut w, 60.0, until);
            let trip = w.saved_trip(0);
            assert_eq!(trip.from, None, "{stage}");
            assert_eq!(trip.ship, Some(w.units[s].id), "{stage}");
            reload(&mut w);
            assert_eq!(w.boats[0].ship, Some(s), "{stage}");
            crate::testing::move_to(&mut w, 1, ship, [74.0, 30.0]);
            run_until(&mut w, 120.0, |w| w.boats[0].leg == Leg::Over);
            let boat = w.boats[0].unit;
            let home = crate::distance(w.units[boat].position, w.units[s].position);
            assert!(home < 4.0, "{stage}: {home}");
            let r = w.boats[0].organization().unwrap();
            assert_eq!(w.organizations[r].units.len(), 3, "{stage}");
        }
    }

    #[test]
    fn a_saved_ships_boat_home_with_all_it_brought_gives_back_its_cost() {
        // `saved-state#cargo-cost-upkeep`, `deliveries#boat-returns`
        let (mut w, ship) = harbour();
        w.scenery.push(tgmap::Obstacle {
            position: [50.0, 41.0],
            facing: [0.0, 1.0],
            shape: Shape::Circle { radius: 10.0 },
            soft: Shape::Circle { radius: 10.0 },
        });
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 60.0, |w| {
            w.boats.first().is_some_and(|b| b.leg == Leg::Back)
        });
        assert_eq!(w.saved_trip(0).cargo_cost.as_ref().unwrap().0, 100.0);
        reload(&mut w);
        let before = w.stockpile(1);
        run_until(&mut w, 120.0, |w| w.boats[0].leg == Leg::Over);
        assert!(
            w.stockpile(1) > before + 90.0,
            "{before} {}",
            w.stockpile(1)
        );
    }

    #[test]
    fn a_saved_ships_boat_whose_ship_isnt_in_the_save_stays_once_done() {
        // `deliveries#boat-returns`
        let (mut w, ship) = harbour();
        let s = w.organizations[ship].units[0];
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run_until(&mut w, 60.0, |w| !w.boats.is_empty() && w.time >= 4.0);
        w.kill(s);
        assert_eq!(w.saved_trip(0).ship, None);
        reload(&mut w);
        assert_eq!(w.boats[0].ship, None);
        run_until(&mut w, 120.0, |w| w.boats[0].leg == Leg::Adrift);
        let r = w.boats[0].organization().unwrap();
        assert_eq!(w.organizations[r].units.len(), 3);
        assert!(w.units[w.boats[0].unit].alive());
    }

    #[test]
    fn a_ships_boat_with_no_shore_of_the_aimed_places_on_its_way_is_never_made() {
        // `deliveries#boat-landing-point-check`
        let (mut w, ship) = harbour();
        // An island across the whole sea, cutting the ship off.
        for y in 0..w.pathing.side as i32 {
            for x in 33..35 {
                w.pathing.set(Tile::new(x, y), Domain::Land);
            }
        }
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run(&mut w, 3.0);
        assert!(w.boats.is_empty());
        assert!(
            w.notices
                .contains(&crate::Notice::InvalidLanding { player: 1 })
        );
        assert_eq!(w.stockpile(1), 500.0);
    }

    #[test]
    fn a_sunk_ships_queue_stops_and_is_given_back_once_its_wreck_is_gone() {
        // `recruiting#battleship-queue`
        let (mut w, ship) = harbour();
        let s = w.organizations[ship].units[0];
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        run(&mut w, 1.0);
        w.kill(s);
        assert_eq!(w.stockpile(1), 300.0);
        run_until(&mut w, 600.0, |w| !w.unit_on_map(s));
        run(&mut w, 0.5);
        assert!(w.boats.is_empty());
        assert_eq!(w.stockpile(1), 500.0);
    }

    #[test]
    fn a_ship_cancels_what_it_queued_for_all_it_cost() {
        // `recruiting#battleship-queue`
        let (mut w, ship) = harbour();
        let s = w.organizations[ship].units[0];
        w.apply(1, deliver_from(ship, [30.0, 40.0])).unwrap();
        let commission = w.yard(s).unwrap().queue[0].id;
        let cancel = crate::Command::CancelFrom {
            organization: ship,
            commission,
        };
        w.apply(1, cancel).unwrap();
        assert_eq!(w.stockpile(1), 500.0);
        run(&mut w, 3.0);
        assert!(w.boats.is_empty());
    }

    #[test]
    fn what_a_ship_cant_recruit_or_pay_for_or_land_is_refused() {
        let (mut w, ship) = harbour();
        assert_eq!(
            w.apply(1, deliver_from(ship, [75.0, 20.0])),
            Err(crate::Refused::NoRoom)
        );
        assert_eq!(
            w.apply(2, deliver_from(ship, [30.0, 40.0])),
            Err(crate::Refused::NotYours)
        );
        w.set_stockpile(1, 50.0);
        assert_eq!(
            w.apply(1, deliver_from(ship, [30.0, 40.0])),
            Err(crate::Refused::Unaffordable)
        );
        // One that recruits nothing has no queue to put it in.
        w.rules.recruit_lists.remove(&Id::from("ship"));
        w.set_stockpile(1, 500.0);
        assert_eq!(
            w.apply(1, deliver_from(ship, [30.0, 40.0])),
            Err(crate::Refused::Unable)
        );
    }
}
