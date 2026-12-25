//! Giving a saved game's organizations back the orders they were carrying
//! out and those they had queued ([saved-games#load-made-again]).
//!
//! [saved-games#load-made-again]: ../../../docs/spec/saved-games.toml

use std::collections::HashMap;

use tgmap::{Carried, Obstacle, Orders, Spirit, Underway};

use crate::morale::Mind;
use crate::{Command, Order, Piece, Projectile, Shelled, Target, World};
use tgdata::Id;

/// How far apart, and how many, the rings looked round a stray unit for
/// somewhere it fits.
const STRAY_STEP: f32 = 0.25;
const STRAY_RINGS: u32 = 32;

/// What a thing id names: an organization or building, or a unit of an
/// organization's.
#[derive(Clone, Copy)]
pub(crate) enum Named {
    Piece(Piece),
    Unit(usize),
}

impl World {
    /// Gives each organization, by thing id, the orders `orders` says it
    /// had: the one it was carrying out, then those it had queued.
    pub(crate) fn resume_orders(&mut self, orders: &HashMap<u32, Orders>) {
        let mut ids: Vec<&u32> = orders.keys().collect();
        // In the same order on every machine.
        ids.sort();
        let told = self.notices.len();
        let named = self.named_ids();
        // As a trigger's, which reach even those no player commands.
        self.triggers.ordering = true;
        for id in ids {
            let Some(&Named::Piece(Piece::Organization(r))) = named.get(id) else {
                continue;
            };
            let (owner, facing) = (self.organizations[r].owner, self.organizations[r].facing);
            let o = &orders[id];
            let given =
                (o.current.iter().map(|c| (c, false))).chain(o.queued.iter().map(|c| (c, true)));
            for (carried, queued) in given {
                // A rampage is no order: it goes on where it was, its leg's
                // route given back with the rest of what it was doing.
                if let Carried::Rampage { leg, gathering, .. } = *carried {
                    self.resume_rampage(r, leg, gathering);
                    continue;
                }
                let Some(commands) = self.commands_for(&named, r, carried) else {
                    log::debug!("organization {id} can't carry on {carried:?}");
                    continue;
                };
                // The first of them it's able to carry out.
                let done = commands.into_iter().any(|c| {
                    let c = match queued {
                        true => Command::Queued {
                            command: Box::new(c),
                        },
                        false => c,
                    };
                    self.apply(owner, c).is_ok()
                });
                if !done {
                    log::debug!("organization {id} can't carry on {carried:?}");
                }
            }
            let beside = matches!(o.current, Some(Carried::GuardThing(_)));
            self.face_as_saved(r, facing, beside);
        }
        self.triggers.ordering = false;
        // Orders given back aren't news to anyone.
        self.notices.truncate(told);
    }

    /// Gives each organization and unit, by thing id, back what
    /// `underway` says it was in the middle of once its orders are back
    /// ([saved-games#load-activities]): its route, a rout, re-form or
    /// exhaustion, and the fight it was in.
    ///
    /// [saved-games#load-activities]: ../../../docs/spec/saved-games.toml
    pub(crate) fn resume_underway(&mut self, underway: &HashMap<u32, Underway>) {
        let named = self.named_ids();
        let saved_route = |id: u32| underway.get(&id).and_then(|u| u.route.clone());
        for r in 0..self.organizations.len() {
            let Some(saved) = underway.get(&self.organizations[r].id) else {
                continue;
            };
            let engaged: Vec<(Piece, u8)> = (saved.engaged.iter())
                .filter_map(|&(id, tier)| Some((self.piece_by_id(&named, id)?, tier)))
                .filter(|&(p, _)| p != Piece::Organization(r))
                .collect();
            if let Some(spirit) = saved.spirit {
                self.resume_spirit(r, spirit, saved.route.as_ref());
            }
            // One at rest or reforming turns to the way it had still to
            // face ([saved-state#group-pending-facing]); one moving gets
            // it back from its order.
            //
            // [saved-state#group-pending-facing]: ../../../docs/spec/saved-state.toml
            let routing = matches!(saved.spirit, Some(Spirit::Routing { .. }));
            let o = &self.organizations[r];
            let moving = o.task.pending.is_some() || o.route_end.is_some() || o.turn_to.is_some();
            if let Some(facing) = saved.facing
                && saved.route.is_none()
                && engaged.is_empty()
                && !routing
                && !moving
            {
                self.turn_in_place(r, facing);
            }
            if !engaged.is_empty() {
                let organization = &mut self.organizations[r];
                // A move under the fight is taken up again once it's over.
                if let Some(p) = organization.task.pending.take()
                    && !matches!(organization.order, Order::Pursue(_))
                {
                    organization.task.resume = Some((p.to, p.facing));
                }
                for (enemy, tier) in engaged {
                    organization.engaged.push(enemy);
                    organization.joined_tiers.push((enemy, tier));
                }
                for &u in &self.organizations[r].units.clone() {
                    let handed = underway.get(&self.units[u].id).and_then(|s| s.handed);
                    if let Some(enemy) = handed.and_then(|id| self.piece_by_id(&named, id)) {
                        self.units[u].handed = Some(enemy);
                    }
                }
                continue;
            }
            if let Some(route) = &saved.route {
                self.resume_route(r, route, &saved_route);
            }
        }
        // One walking out carries on to its place along its saved route, its
        // room checked there as in play, but driving as any move does
        // ([saved-games#load-walking-out]).
        //
        // [saved-games#load-walking-out]: ../../../docs/spec/saved-games.toml
        // One given an order as it loaded is no longer walking out, as in
        // play.
        let ordered: Vec<bool> = (0..self.organizations.len())
            .map(|r| self.underway(r))
            .collect();
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            let Some(saved) = underway.get(&unit.id) else {
                continue;
            };
            let Some(deploy) = saved.deploy else {
                continue;
            };
            if !unit.alive() || ordered[unit.organization] {
                continue;
            }
            let way = (saved.route.as_ref()).map_or_else(|| vec![deploy.to], |r| r.points.clone());
            let unit = &mut self.units[u];
            unit.take(way, true);
            unit.course.goal = Some(deploy.to);
            unit.walked_out_of = Some(deploy.from);
            unit.walk_out_checks = u8::try_from(deploy.blocked).unwrap_or(u8::MAX);
        }
        self.resume_own_routes(underway);
        // Each carries on at the speed it had, not from a standstill
        // ([saved-state#mover-speed]).
        //
        // [saved-state#mover-speed]: ../../../docs/spec/saved-state.toml
        for unit in self.units.iter_mut().filter(|u| u.alive()) {
            if let Some(speed) = underway.get(&unit.id).and_then(|s| s.speed) {
                unit.speed = speed;
            }
        }
    }

    /// Has each unit still standing that saved a route of its own drive on
    /// along it ([saved-games#load-route-kept]): one closing in on an enemy
    /// or going back to its place has one its regiment doesn't.
    ///
    /// [saved-games#load-route-kept]: ../../../docs/spec/saved-games.toml
    fn resume_own_routes(&mut self, underway: &HashMap<u32, Underway>) {
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            let r = unit.organization;
            let Some(saved) = underway.get(&unit.id) else {
                continue;
            };
            let Some(route) = saved.route.as_ref().filter(|r| !r.points.is_empty()) else {
                continue;
            };
            let stays = !unit.alive()
                || unit.in_air()
                || unit.moving()
                || saved.deploy.is_some()
                || self.organizations[r].unpacked_into.is_some()
                || self.flown(r);
            if stays {
                continue;
            }
            let exact = self.exact_move(r);
            let unit = &mut self.units[u];
            // What its orders gave it back to shell, it's driving to.
            let shelling = unit.shelling;
            unit.take(route.points.clone(), exact);
            unit.shelling = shelling;
            // Only a copy of its leader's route has it keep its place along
            // that; each point of a way of its own is saved as its own source.
            if route.sources != route.points {
                unit.course.sources.clone_from(&route.sources);
            }
            unit.ways = u8::try_from(route.plans).unwrap_or(u8::MAX);
        }
    }

    /// Turns the regiment at `r` back to the `facing` it was saved with
    /// where an order given back sent it to where it already stands, which
    /// had it face the way there. One told which way to face does so, but
    /// one guarding `beside` something was told none
    /// ([saved-state#guard-state]).
    ///
    /// [saved-state#guard-state]: ../../../docs/spec/saved-state.toml
    fn face_as_saved(&mut self, r: usize, facing: [f32; 2], beside: bool) {
        let o = &self.organizations[r];
        let sent = o.task.pending.is_some() || o.route_end.is_some();
        let told = o.turn_to.is_some() && !beside;
        if o.facing == facing || sent || told || self.lone(r) {
            return;
        }
        let organization = &mut self.organizations[r];
        (organization.facing, organization.turn_to) = (facing, None);
        self.take_places(r);
    }

    /// Puts the organization at `r` back in the `spirit` its morale had
    /// it in, a routing one running on to where its `route` ends.
    fn resume_spirit(&mut self, r: usize, spirit: Spirit, route: Option<&tgmap::SavedRoute>) {
        let rules = self.rules.morale_rules;
        let now = self.time;
        match spirit {
            Spirit::Routing { since } => {
                let organization = &mut self.organizations[r];
                organization.take_order(Order::Move);
                organization.queue.clear();
                organization.mind = Mind::Routing {
                    to: route.map(|route| route.to),
                    until: since + rules.routing_time,
                    retry: now,
                };
                self.break_formation(r);
                if let Some(route) = route {
                    self.send_along(r, route.to);
                }
            }
            Spirit::Reforming { since } => {
                // It stays where it stands.
                self.organizations[r].mind = Mind::Reforming {
                    until: since + rules.reform_time,
                };
            }
            Spirit::Exhausted => {
                self.organizations[r].mind = Mind::Exhausted;
            }
        }
    }

    /// Sets the shells, bombs and grenades a saved game had in flight on
    /// their way again ([saved-games#load-shell-carries-on]), each landing
    /// when its saved seconds left run out with the damage it saved. One
    /// whose shooter isn't in the save lands as though its shooter had died
    /// in flight. One whose ability the data has no weapon for is dropped
    /// and never lands.
    ///
    /// [saved-games#load-shell-carries-on]: ../../../docs/spec/saved-games.toml
    /// [saved-games#load-shell-fields]: ../../../docs/spec/saved-games.toml
    pub(crate) fn resume_flying(&mut self, flying: &[tgmap::Flying]) {
        let named = self.named_ids();
        // A lone unit's id names its organization, which is only the unit.
        let thing = |id: u32| match named.get(&id)? {
            Named::Unit(u) => Some(Ok(Target::Unit(*u))),
            Named::Piece(Piece::Building(b)) => Some(Ok(Target::Building(*b))),
            Named::Piece(Piece::Organization(r)) => {
                let lone = (self.organizations[*r].units.iter()).find(|&&u| self.units[u].id == id);
                Some(lone.map(|&u| Target::Unit(u)).ok_or(*r))
            }
        };
        for f in flying {
            let p = &f.projectile;
            let Some(shot) = self.rules.weapons.get(&Id::from(p.ability.as_str())) else {
                log::warn!("shell {}: no weapon {:?} to have fired it", f.id, p.ability);
                continue;
            };
            let from = match thing(p.shooter) {
                Some(Ok(from)) => Some(from),
                _ => None,
            };
            let named_by = |w: &crate::Weapon| w.id.as_ref() == shot.id.as_ref();
            let weapon = from.and_then(|s| self.weapons(s).iter().position(named_by));
            let target = match thing(p.target) {
                Some(Ok(t)) => Some(t),
                _ => None,
            };
            self.flying.push(Projectile {
                from,
                by: f.kingdom,
                weapon,
                shot: shot.clone(),
                // A record from before damage was saved lands with none
                // ([saved-games#load-shell-fields]).
                damage: p.damage.unwrap_or(0.0),
                target,
                set_off: [p.start[0], p.start[1]],
                at: [p.end[0], p.end[1]],
                lands: self.time + p.time_left,
                fired: p.fired_at,
                bombard: p.reason == Some(3),
                saved_as: Some(f.id),
            });
        }
    }

    /// What each thing id names in the match.
    pub(crate) fn named_ids(&self) -> HashMap<u32, Named> {
        let units = (self.units.iter().enumerate()).map(|(u, unit)| (unit.id, Named::Unit(u)));
        let buildings = (self.buildings.iter().enumerate())
            .map(|(b, building)| (building.id, Named::Piece(Piece::Building(b))));
        let organizations = (self.organizations.iter().enumerate())
            .map(|(r, o)| (o.id, Named::Piece(Piece::Organization(r))));
        // A lone unit's id is its organization's too, which it's ordered as.
        units.chain(buildings).chain(organizations).collect()
    }

    /// What a regiment of its own aimed at `id` is aimed at: the
    /// organization or building, or the organization of a unit.
    fn piece_by_id(&self, named: &HashMap<u32, Named>, id: u32) -> Option<Piece> {
        match *named.get(&id)? {
            Named::Piece(p) => Some(p),
            Named::Unit(u) => Some(Piece::Organization(self.units[u].organization)),
        }
    }

    /// The commands that carry out `carried` for the organization at `r`,
    /// to be tried in turn; none where what it's aimed at is gone.
    fn commands_for(
        &self,
        named: &HashMap<u32, Named>,
        r: usize,
        carried: &Carried,
    ) -> Option<Vec<Command>> {
        let organization = r;
        Some(match *carried {
            Carried::Move { to, facing } => vec![Command::Move {
                organization,
                to,
                facing,
            }],
            Carried::Run { to, facing } => vec![Command::Run {
                organization,
                to,
                facing,
            }],
            Carried::Attack(to) => vec![Command::Attack { organization, to }],
            // Onto an enemy is an attack on it.
            Carried::MoveOnto(id) => {
                let piece = self.piece_by_id(named, id)?;
                vec![
                    self.pursuit(named, r, id)?,
                    Command::MoveOnto {
                        organization,
                        piece,
                    },
                ]
            }
            Carried::Pursue(id) => vec![self.pursuit(named, r, id)?],
            Carried::Guard { at, facing } => vec![Command::Guard {
                organization,
                to: at,
                facing,
            }],
            Carried::GuardThing(id) => vec![Command::GuardPiece {
                organization,
                piece: self.piece_by_id(named, id)?,
            }],
            Carried::Bombard(id) => {
                let target = match *named.get(&id)? {
                    Named::Piece(p) => Shelled::Thing(p),
                    Named::Unit(u) => Shelled::Unit(u),
                };
                vec![Command::Bombard {
                    organization,
                    target,
                }]
            }
            Carried::BombardPlace(at) => vec![Command::Bombard {
                organization,
                target: Shelled::Place(at),
            }],
            Carried::Explore(to) => vec![Command::Explore { organization, to }],
            Carried::Repair(id) => vec![Command::Repair {
                organization,
                piece: self.piece_by_id(named, id)?,
            }],
            Carried::Build {
                ref template,
                at,
                facing,
            } => vec![Command::Build {
                organization,
                template: template.clone(),
                at,
                facing,
            }],
            Carried::Unpack { at, facing } => vec![Command::Unpack {
                organization,
                at,
                facing,
            }],
            Carried::Rampage { .. } => Vec::new(),
        })
    }

    /// The organization at `r` going after the thing with id `id`: a unit
    /// itself, else the organization or building.
    fn pursuit(&self, named: &HashMap<u32, Named>, r: usize, id: u32) -> Option<Command> {
        let (enemy, unit) = match *named.get(&id)? {
            Named::Piece(p) => (p, None),
            Named::Unit(u) => (Piece::Organization(self.units[u].organization), Some(u)),
        };
        Some(Command::Pursue {
            organization: r,
            enemy,
            unit,
        })
    }
}

impl World {
    /// What the organization at `r` is carrying out and has queued, as a
    /// saved game keeps it: what it's aimed at by thing id.
    pub fn orders(&self, r: usize) -> Orders {
        let o = &self.organizations[r];
        Orders {
            current: self.current_order(r),
            queued: o.queue.iter().filter_map(|c| self.carried(c)).collect(),
        }
    }

    /// What the organization at `r` is in the middle of beyond its
    /// orders, as a saved game keeps it.
    pub fn midway(&self, r: usize) -> Underway {
        let o = &self.organizations[r];
        let rules = self.rules.morale_rules;
        let spirit = match o.mind {
            Mind::Steady => None,
            Mind::Routing { until, .. } => Some(Spirit::Routing {
                since: until - rules.routing_time,
            }),
            Mind::Reforming { until } => Some(Spirit::Reforming {
                since: until - rules.reform_time,
            }),
            Mind::Exhausted => Some(Spirit::Exhausted),
        };
        let tier = |p: &Piece| {
            let mut tiers = o.joined_tiers.iter();
            tiers.find(|(q, _)| q == p).map_or(0, |&(_, t)| t)
        };
        let route = (o.route_end.is_some() && !o.route.is_empty()).then(|| tgmap::SavedRoute {
            to: o.position,
            points: o.route.clone(),
            sources: o.route.clone(),
            plans: u32::from(o.tries),
            formation: i32::try_from(o.moving_in).ok(),
            speed: 0.0,
            precision: 0,
        });
        Underway {
            route,
            spirit,
            engaged: (self.saved_fight(r))
                .map(|p| (self.thing_id(p.into()), tier(&p)))
                .collect(),
            handed: None,
            facing: o.turn_to,
            speed: None,
            deploy: None,
        }
    }

    /// The enemies of the organization at `r`'s fight that a saved game
    /// keeps: only those AA would keep as it loads
    /// ([saved-state#engage-targets-in-reach]). Each must be an enemy
    /// still there, within its operational range, with something its
    /// members can fire on. It must also be inside the control zone round
    /// where the organization is saved, unless it's what the organization
    /// was ordered to attack. A tier 1 thing, such as a city block, is kept
    /// only as that.
    ///
    /// [saved-state#engage-targets-in-reach]: ../../../docs/spec/saved-state.toml
    fn saved_fight(&self, r: usize) -> impl Iterator<Item = Piece> + '_ {
        let o = &self.organizations[r];
        let reach = o.control(&self.rules.guard_rules);
        let zone = self.pathing.zone(self.saved_regiment_position(r), reach);
        let inside = move |p: Piece| match p {
            Piece::Organization(e) => {
                (self.survivors(e)).any(|u| zone.holds(self.saved_position(u)))
            }
            Piece::Building(b) => self.in_zone(&zone, crate::Target::Building(b)),
        };
        (o.engaged.iter().copied()).filter(move |&p| {
            // An order naming one unit makes that unit the target, not its regiment.
            let attacked = o.order == Order::Pursue(p) && o.task.quarry.is_none();
            self.can_engage(r, p)
                && self.within_range(r, p)
                && (attacked || self.piece_tier(r, p) != 1)
                && (attacked || inside(p))
        })
    }

    /// What the unit at `u` is in the middle of, as a saved game keeps it:
    /// the route it's driving, and the enemy its regiment handed it.
    pub fn unit_midway(&self, u: usize) -> Underway {
        let unit = &self.units[u];
        let c = &unit.course;
        let route = (c.goal.is_some() && !c.path.is_empty()).then(|| {
            let sources = match c.sources.len() == c.path.len() {
                true => c.sources.clone(),
                false => c.path.clone(),
            };
            let r = unit.organization;
            let leads = self.pacer_unit(r) == Some(u) || self.lone(r);
            tgmap::SavedRoute {
                to: c.goal.unwrap_or(unit.position),
                points: c.path.clone(),
                sources,
                plans: u32::from(unit.ways),
                formation: None,
                speed: self.organizations[r].handed,
                precision: match leads {
                    true => 0,
                    false => tgmap::SavedRoute::KEEPING_PLACE,
                },
            }
        });
        let engaged = self.saved_fight(unit.organization).next().is_some();
        let deploy = (unit.walked_out_of.filter(|_| unit.moving())).map(|from| tgmap::Deploy {
            to: c.goal.unwrap_or(unit.position),
            from,
            blocked: u32::from(unit.walk_out_checks),
        });
        Underway {
            route,
            handed: (unit.handed.filter(|_| engaged)).map(|p| self.thing_id(p.into())),
            speed: (unit.speed > 0.0).then_some(unit.speed),
            deploy,
            ..Underway::default()
        }
    }

    /// Where a saved game should put the unit at `u`: where it stands, or
    /// if it has strayed onto ground it can't cross, the nearest spot it
    /// fits, since AA drops it with its regiment otherwise
    /// ([saved-state#saved-unit-room]).
    ///
    /// [saved-state#saved-unit-room]: ../../../docs/spec/saved-state.toml
    pub fn saved_position(&self, u: usize) -> [f32; 2] {
        let unit = &self.units[u];
        let Some(shape) = unit.shape.filter(|_| !unit.ethereal) else {
            return unit.position;
        };
        let fits = |at: [f32; 2]| {
            let there = Obstacle::new(at, unit.facing, shape);
            self.pathing.on_map(&there) && self.pathing.ground_for(&there, unit.domain)
        };
        let spots = crate::summons::rings(unit.position, unit.facing, STRAY_STEP, STRAY_RINGS);
        spots
            .into_iter()
            .find(|&at| fits(at))
            .unwrap_or(unit.position)
    }

    /// Where a saved game should put the organization at `r`: its own
    /// position, trailing its leader's, round which loading judges which
    /// members are with it ([saved-state#members-with-regiment-on-load]).
    /// One unpacked is where it was put, and a unit on its own is where
    /// that's saved.
    ///
    /// [saved-state#members-with-regiment-on-load]: ../../../docs/spec/saved-state.toml
    pub fn saved_regiment_position(&self, r: usize) -> [f32; 2] {
        let organization = &self.organizations[r];
        match organization.unpacked_into {
            Some(_) => organization.position,
            None if self.lone(r) => self.saved_leader_position(r),
            None => organization.banner.at,
        }
    }

    /// Where a saved game has the leader of the organization at `r`, or
    /// with none alive, the middle of it.
    pub fn saved_leader_position(&self, r: usize) -> [f32; 2] {
        let leader = self.organizations[r].leader_unit();
        match leader.filter(|&u| self.units[u].alive()) {
            Some(u) => self.saved_position(u),
            None => self.centre(r),
        }
    }

    /// What the organization at `r` is carrying out, if anything.
    fn current_order(&self, r: usize) -> Option<Carried> {
        let o = &self.organizations[r];
        let t = &o.task;
        if let Some((leg, gathering)) = self.rampaging(r) {
            return Some(Carried::Rampage {
                leg,
                speed: o.speed,
                gathering,
            });
        }
        if let Some((at, facing)) = t.unpack_at {
            return Some(Carried::Unpack { at, facing });
        }
        if let Some(b) = &t.build {
            return Some(Carried::Build {
                template: b.template.clone(),
                at: b.at,
                facing: b.facing,
            });
        }
        if let Some(p) = t.mending {
            return Some(Carried::Repair(self.thing_id(p.into())));
        }
        if let Some(b) = &t.bombard {
            return Some(match b.target {
                Shelled::Thing(p) => Carried::Bombard(self.thing_id(p.into())),
                Shelled::Unit(u) => Carried::Bombard(self.units[u].id),
                Shelled::Place(at) => Carried::BombardPlace(at),
            });
        }
        if let Some(g) = &t.guard {
            return Some(match g.of {
                Some(p) => Carried::GuardThing(self.thing_id(p.into())),
                None => Carried::Guard {
                    at: g.post,
                    facing: g.facing,
                },
            });
        }
        if let Some(e) = &t.explore {
            return Some(Carried::Explore(e.point));
        }
        if let Some(p) = t.follow {
            return Some(Carried::MoveOnto(self.thing_id(p.into())));
        }
        let facing = Some(o.facing);
        // A fight on the way holds up where it's headed, which it takes up
        // again once done.
        let headed = t.resume.map_or(o.position, |(to, _)| to);
        match o.order {
            Order::Pursue(p) if t.onto_enemy => Some(Carried::MoveOnto(self.thing_id(p.into()))),
            Order::Pursue(p) => Some(Carried::Pursue(match t.quarry {
                Some(u) => self.units[u].id,
                None => self.thing_id(p.into()),
            })),
            Order::Run => Some(Carried::Run { to: headed, facing }),
            Order::Attack => Some(Carried::Attack(headed)),
            Order::Move => {
                if let Some(p) = &t.pending {
                    let facing = p.ordered.then_some(p.facing);
                    return Some(Carried::Move { to: p.to, facing });
                }
                if let Some(to) = t.rally {
                    return Some(Carried::Move { to, facing: None });
                }
                if let Some((to, facing)) = t.resume {
                    return Some(Carried::Move {
                        to,
                        facing: Some(facing),
                    });
                }
                (o.travelling || o.route_end.is_some()).then_some(Carried::Move {
                    to: o.position,
                    facing,
                })
            }
        }
    }

    /// The order a queued `command` gives, as a saved game keeps it.
    fn carried(&self, command: &Command) -> Option<Carried> {
        Some(match *command {
            Command::Move { to, facing, .. } => Carried::Move { to, facing },
            Command::Run { to, facing, .. } => Carried::Run { to, facing },
            Command::Attack { to, .. } => Carried::Attack(to),
            Command::Pursue { enemy, unit, .. } => Carried::Pursue(match unit {
                Some(u) => self.units[u].id,
                None => self.thing_id(enemy.into()),
            }),
            Command::MoveOnto { piece, .. } => Carried::MoveOnto(self.thing_id(piece.into())),
            Command::Guard { to, facing, .. } => Carried::Guard { at: to, facing },
            Command::GuardPiece { piece, .. } => Carried::GuardThing(self.thing_id(piece.into())),
            Command::Bombard { target, .. } => match target {
                Shelled::Thing(p) => Carried::Bombard(self.thing_id(p.into())),
                Shelled::Unit(u) => Carried::Bombard(self.units[u].id),
                Shelled::Place(at) => Carried::BombardPlace(at),
            },
            Command::Explore { to, .. } => Carried::Explore(to),
            Command::Repair { piece, .. } => Carried::Repair(self.thing_id(piece.into())),
            Command::Build {
                ref template,
                at,
                facing,
                ..
            } => Carried::Build {
                template: template.clone(),
                at,
                facing,
            },
            Command::Unpack { at, facing, .. } => Carried::Unpack { at, facing },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{at_war, battle, member, organization, rifle, soldier};
    use crate::testing::{
        move_to, near, order, pursue, raised_company, run, run_until, skirmish, world,
    };
    use tgmap::{Domain, Pathing};

    /// A shell `shooter` fired with `ability` at `target`, saved with
    /// `left` of its second's flight to go.
    fn shell(shooter: u32, ability: &str, target: u32, left: f32) -> tgmap::Flying {
        tgmap::Flying {
            id: 99,
            template: "mortar01".into(),
            kingdom: 1,
            at: [10.0, 15.0, 2.0],
            projectile: tgck::map::Projectile {
                updatable: tgck::map::Updatable { version: 1, id: 7 },
                version: 4,
                shooter,
                target,
                start: [10.0, 10.0, 1.0],
                end: [10.0, 20.0, 1.0],
                ability: ability.into(),
                damage: Some(30.0),
                time_left: left,
                flight_time: 1.0,
                fired_at: 99.5,
                old: None,
                reason: Some(3),
            },
        }
    }

    #[test]
    fn a_saved_shell_lands_when_its_seconds_left_run_out() {
        // Out of each other's range, so neither fires itself.
        let mortar = crate::Weapon {
            id: Some("gbr_mortar_bombard".into()),
            ..rifle(1.0, 30.0)
        };
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![mortar]), soldier(vec![])],
            at_war(),
        );
        w.time = 100.0;
        let weapon = w.units[0].fighter.as_ref().unwrap().weapons[0].clone();
        w.rules.weapons.insert("gbr_mortar_bombard".into(), weapon);
        // A lone unit, named by its organization's id.
        w.units[0].id = w.organizations[0].id;
        w.resume_flying(&[
            shell(1, "gbr_mortar_bombard", 4, 0.5),
            // What the data has no weapon for never lands.
            shell(1, "gbr_rifle_ranged", 4, 0.5),
        ]);
        assert_eq!(w.flying.len(), 1);
        let p = &w.flying[0];
        assert_eq!(
            (p.from, p.weapon, p.target, p.by),
            (Some(Target::Unit(0)), Some(0), Some(Target::Unit(1)), 1)
        );
        assert_eq!((p.lands, p.fired, p.damage), (100.5, 99.5, 30.0));
        assert!(p.bombard());
        // So a save writes it back as the same thing.
        assert_eq!(p.saved_as, Some(99));
        run(&mut w, 0.5 - crate::TICK / 2.0);
        assert_eq!(w.units[1].health, 100.0);
        run(&mut w, crate::TICK);
        assert_eq!(w.units[1].health, 70.0);
        assert!(w.flying.is_empty());
    }

    #[test]
    fn a_saved_shell_whose_shooter_isnt_in_the_save_lands_for_its_side() {
        let mut w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
        w.time = 100.0;
        let mortar = crate::Weapon {
            id: Some("gbr_mortar_bombard".into()),
            ..rifle(1.0, 30.0)
        };
        w.rules.weapons.insert("gbr_mortar_bombard".into(), mortar);
        // Its saved damage, not its weapon's own.
        let mut saved = shell(8, "gbr_mortar_bombard", 4, 0.5);
        saved.projectile.damage = Some(45.0);
        w.resume_flying(&[saved]);
        let p = &w.flying[0];
        assert_eq!((p.from, p.weapon, p.by, p.damage), (None, None, 1, 45.0));
        run(&mut w, 0.5 + crate::TICK / 2.0);
        assert_eq!(w.units[1].health, 55.0);
        assert_eq!(w.units[1].struck.map(|s| (s.from, s.by)), Some((None, 1)));
        assert_eq!(w.landings[0].from, None);
    }

    #[test]
    fn a_shell_saved_before_its_damage_was_lands_with_the_least() {
        let mortar = crate::Weapon {
            id: Some("gbr_mortar_bombard".into()),
            ..rifle(1.0, 30.0)
        };
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![mortar.clone()]), soldier(vec![])],
            at_war(),
        );
        w.time = 100.0;
        w.rules.weapons.insert("gbr_mortar_bombard".into(), mortar);
        w.units[0].id = w.organizations[0].id;
        let mut saved = shell(1, "gbr_mortar_bombard", 4, 0.5);
        (saved.projectile.version, saved.projectile.damage) = (1, None);
        w.resume_flying(&[saved]);
        assert_eq!(w.flying[0].damage, 0.0);
        run(&mut w, 0.5 + crate::TICK / 2.0);
        assert_eq!(w.units[1].health, 99.0);
    }

    /// `w` as a saved game keeps it, loaded into `fresh`, the match as it
    /// was made: its clock, where each unit stands and each organization's
    /// morale as saved, then each one's orders and what it was in the
    /// middle of.
    fn saved_and_loaded(w: &World, mut fresh: World) -> World {
        (fresh.steps, fresh.time, fresh.rng) = (w.steps, w.time, w.rng);
        for (u, unit) in w.units.iter().enumerate() {
            fresh.units[u].position = unit.position;
            fresh.units[u].facing = unit.facing;
        }
        let mut orders = HashMap::new();
        let mut underway = HashMap::new();
        for (r, o) in w.organizations.iter().enumerate() {
            let loaded = &mut fresh.organizations[r];
            (loaded.morale, loaded.morale_max) = (o.morale, o.morale_max);
            orders.insert(o.id, w.orders(r));
            underway.insert(o.id, w.midway(r));
            for &u in &o.units {
                underway.insert(w.units[u].id, w.unit_midway(u));
            }
        }
        fresh.resume_orders(&orders);
        fresh.resume_underway(&underway);
        fresh
    }

    /// The route each of the organization at `r`'s units is driving.
    fn paths(w: &World, r: usize) -> Vec<Vec<[f32; 2]>> {
        let units = w.organizations[r].units.iter();
        units.map(|&u| w.units[u].course.path.clone()).collect()
    }

    #[test]
    fn units_loaded_on_the_move_carry_on_at_the_speed_they_had() {
        let pathing = || Pathing::uniform(40, Domain::Land);
        let mut w = world(pathing());
        move_to(&mut w, 7, 0, [30.0, 30.0]);
        run(&mut w, 2.0);
        let speeds: Vec<f32> = w.units.iter().map(|u| u.speed).collect();
        assert!(speeds.iter().any(|&s| s > 0.0), "{speeds:?}");
        let loaded = saved_and_loaded(&w, world(pathing()));
        let loaded_speeds: Vec<f32> = loaded.units.iter().map(|u| u.speed).collect();
        assert_eq!(loaded_speeds, speeds);
    }

    #[test]
    fn a_herd_loaded_walking_a_leg_walks_on_along_it_at_the_speed_it_had() {
        let herd = || {
            let o = organization(1, "herd", 7, member(2, [40.0, 40.0], 2.0));
            let pathing = Pathing::uniform(40, Domain::Land);
            let mut w = World::from_organizations(at_war(), pathing, &[o]);
            let rampage = tgdata::Rampage {
                wait_chance: 0.0,
                points_to_try: 50,
                direction: [-45.0, 45.0],
                distance: [4.0, 8.0],
                max_detached_ratio: 0.25,
                aggressive: false,
            };
            w.rules.rampages.insert("herd".into(), rampage);
            w
        };
        let mut w = herd();
        run_until(&mut w, 5.0, |w| {
            w.units[0].moving() && w.units[0].speed > 0.0
        });
        let speed = w.units[0].speed;
        let mut loaded = saved_and_loaded(&w, herd());
        assert_eq!(paths(&loaded, 0), paths(&w, 0));
        assert_eq!(loaded.units[0].speed, speed);
        w.tick();
        loaded.tick();
        assert_eq!(loaded.units[0].position, w.units[0].position);
        assert_eq!(loaded.rampaging(0), w.rampaging(0));
    }

    #[test]
    fn units_loaded_closing_in_on_an_enemy_drive_on_at_the_speed_they_had() {
        let mut w = skirmish();
        for unit in &mut w.units {
            unit.acceleration = 1.0;
        }
        w.organizations[0].formations[0].aggressive = true;
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        let closing = |w: &World| {
            let u = &w.units[0];
            !w.organizations[0].engaged.is_empty() && u.closing.is_some() && u.moving()
        };
        run_until(&mut w, 20.0, closing);
        run(&mut w, 0.25);
        let speed = w.units[0].speed;
        assert!(closing(&w) && speed > 0.0, "{speed}");
        let mut fresh = skirmish();
        for unit in &mut fresh.units {
            unit.acceleration = 1.0;
        }
        let mut loaded = saved_and_loaded(&w, fresh);
        assert_eq!(paths(&loaded, 0), paths(&w, 0));
        assert_eq!(loaded.units[0].speed, speed);
        // A way of its own, not one it keeps its place along.
        assert!(loaded.units[0].course.sources.is_empty());
        loaded.tick();
        assert!(loaded.units[0].speed >= speed);
    }

    #[test]
    fn a_unit_loaded_driving_to_shell_a_place_still_has_it_to_shell() {
        let mut w = skirmish();
        let shelling = Some(w.bombardment(Shelled::Place([10.0, 50.0])));
        w.units[0].shelling = shelling;
        let route = tgmap::SavedRoute {
            to: [10.0, 50.0],
            points: vec![[10.0, 50.0]],
            sources: vec![[10.0, 50.0]],
            plans: 1,
            formation: None,
            speed: 0.0,
            precision: 0,
        };
        let underway = Underway {
            route: Some(route),
            ..Underway::default()
        };
        w.resume_underway(&HashMap::from([(w.units[0].id, underway)]));
        assert!(w.units[0].moving());
        assert_eq!(w.units[0].shelling, shelling);
    }

    #[test]
    fn a_reforming_regiment_turns_where_it_stands_to_the_way_it_had_still_to_face() {
        let pathing = || Pathing::uniform(40, Domain::Land);
        let mut w = world(pathing());
        let id = w.organizations[0].id;
        let facing = [-1.0, 0.0];
        assert_ne!(w.organizations[0].facing, facing);
        let positions: Vec<[f32; 2]> = w.units.iter().map(|u| u.position).collect();
        let underway = Underway {
            spirit: Some(Spirit::Reforming { since: w.time }),
            facing: Some(facing),
            ..Underway::default()
        };
        w.resume_underway(&HashMap::from([(id, underway)]));
        assert_eq!(w.organizations[0].facing, facing);
        // No one is sent anywhere.
        assert!(w.units.iter().all(|u| !u.moving()));
        let after: Vec<[f32; 2]> = w.units.iter().map(|u| u.position).collect();
        assert_eq!(after, positions);
    }

    #[test]
    fn a_guard_loaded_at_its_post_faces_the_way_it_did() {
        let pathing = || Pathing::uniform(40, Domain::Land);
        let mut w = world(pathing());
        let facing = [0.6, -0.8];
        w.organizations[0].facing = facing;
        let [x, y] = w.organizations[0].position;
        let guard = Carried::Guard {
            at: [x + 0.2, y + 0.1],
            facing: None,
        };
        let orders = Orders {
            current: Some(guard),
            queued: Vec::new(),
        };
        w.resume_orders(&HashMap::from([(w.organizations[0].id, orders)]));
        assert!(w.organizations[0].task.guard.is_some());
        assert_eq!(w.organizations[0].facing, facing);
        assert!(w.units.iter().all(|u| u.end_facing == facing));
    }

    #[test]
    fn a_guard_loaded_beside_what_it_guards_faces_the_way_it_did() {
        let mut w = battle(&[1, 1], vec![soldier(vec![]), soldier(vec![])], at_war());
        let (post, away) = w.beside(0, Piece::Organization(1));
        let facing = [-away[0], -away[1]];
        let o = &mut w.organizations[0];
        (o.position, o.banner, o.facing) = (post, crate::Banner::at(post), facing);
        w.units[0].position = post;
        let orders = Orders {
            current: Some(Carried::GuardThing(w.organizations[1].id)),
            queued: Vec::new(),
        };
        w.resume_orders(&HashMap::from([(w.organizations[0].id, orders)]));
        assert!(w.organizations[0].task.guard.is_some());
        assert_eq!(w.organizations[0].facing, facing);
        assert_eq!(w.organizations[0].turn_to, None);
    }

    #[test]
    fn a_regiment_loaded_on_the_move_trails_its_leader_and_faces_along_its_leg() {
        let pathing = || Pathing::uniform(40, Domain::Land);
        let mut w = world(pathing());
        move_to(&mut w, 7, 0, [30.0, 30.0]);
        run(&mut w, 2.0);
        let (at, facing) = (w.saved_regiment_position(0), w.regiment_facing(0));
        assert_eq!(at, w.organizations[0].banner.at);
        assert_ne!(at, w.saved_leader_position(0));

        let mut fresh = world(pathing());
        fresh.organizations[0].facing = facing;
        let loaded = saved_and_loaded(&w, fresh);
        assert_eq!(loaded.regiment_facing(0), facing);
    }

    #[test]
    fn a_regiment_loads_at_its_own_position_rather_than_its_leaders() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        let mut company = raised_company(&mut w, 7);
        company.primary = Some(0);
        company.place([20.0, 20.0], [0.0, 1.0]);
        company.position = Some([17.0, 20.0]);
        let r = w.add_organization(&company);
        assert_eq!(w.organizations[r].position, [17.0, 20.0]);
        assert_eq!(w.saved_regiment_position(r), [17.0, 20.0]);
        assert_eq!(w.saved_leader_position(r), [20.0, 20.0]);
    }

    #[test]
    fn a_regiment_loaded_on_the_move_drives_on_along_its_saved_route() {
        let pathing = || Pathing::uniform(40, Domain::Land);
        let mut w = world(pathing());
        move_to(&mut w, 7, 0, [30.0, 30.0]);
        run(&mut w, 2.0);
        assert!(w.organizations[0].route_end.is_some());
        let tries = w.organizations[0].tries;

        let mut loaded = saved_and_loaded(&w, world(pathing()));
        let (saved, o) = (&w.organizations[0], &loaded.organizations[0]);
        assert_eq!(
            (o.route.clone(), o.route_end),
            (saved.route.clone(), saved.route_end)
        );
        assert_eq!(
            (o.position, o.tries, o.travelling),
            (saved.position, tries, true)
        );
        assert!(o.task.pending.is_none());
        // Its time before it may give up runs from the load.
        assert_eq!(o.sent, loaded.time);
        assert_eq!(paths(&loaded, 0), paths(&w, 0));

        run(&mut w, 1.0);
        run(&mut loaded, 1.0);
        // Starting from a standstill, as a unit's speed isn't kept, it
        // drops a little behind.
        for (a, b) in w.units.iter().zip(&loaded.units) {
            let behind = crate::geometry::distance(a.position, b.position);
            assert!(behind < 1.0, "{:?} {:?}", a.position, b.position);
        }
        run_until(&mut loaded, 30.0, |w| {
            w.organizations[0].route_end.is_none()
        });
        assert!(near(loaded.organizations[0].banner.at, [30.0, 30.0]));
    }

    #[test]
    fn a_routing_regiment_loads_running_to_the_same_place_till_the_same_time() {
        let mut w = skirmish();
        w.organizations[0].morale_max = 50.0;
        w.rout(0);
        run(&mut w, 1.0);
        let Mind::Routing {
            to: Some(to),
            until,
            ..
        } = w.organizations[0].mind
        else {
            panic!("{:?}", w.organizations[0].mind);
        };
        let loaded = saved_and_loaded(&w, skirmish());
        let o = &loaded.organizations[0];
        assert!(
            matches!(o.mind, Mind::Routing { to: Some(t), until: u, .. } if t == to && u == until)
        );
        assert_eq!(o.route, w.organizations[0].route);
        assert_eq!(paths(&loaded, 0), paths(&w, 0));
    }

    #[test]
    fn reforming_and_exhausted_regiments_load_as_they_were() {
        for mind in [Mind::Reforming { until: 7.5 }, Mind::Exhausted] {
            let mut w = skirmish();
            w.organizations[0].mind = mind;
            let loaded = saved_and_loaded(&w, skirmish());
            assert_eq!(loaded.organizations[0].mind, mind);
        }
    }

    #[test]
    fn a_fight_loads_with_its_enemies_and_the_move_it_broke_out_on() {
        let mut w = skirmish();
        w.organizations[0].formations[0].aggressive = true;
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        run(&mut w, 4.5);
        let enemy = Piece::Organization(1);
        assert_eq!(w.organizations[0].engaged, [enemy]);

        let mut loaded = saved_and_loaded(&w, skirmish());
        let (saved, o) = (&w.organizations[0], &loaded.organizations[0]);
        assert_eq!(o.engaged, saved.engaged);
        assert_eq!(o.joined_tiers, saved.joined_tiers);
        assert_eq!(o.task.resume.map(|(to, _)| to), Some([10.0, 50.0]));
        assert!(o.task.pending.is_none() && o.route_end.is_none());
        // It wins the fight and carries on where it was going.
        run_until(&mut loaded, 40.0, |w| {
            near(w.units[0].position, [10.0, 50.0])
        });
    }

    #[test]
    fn a_fight_with_an_enemy_out_of_the_control_zone_is_saved_only_if_ordered() {
        let mut w = skirmish();
        w.organizations[0].formations[0].aggressive = true;
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        run(&mut w, 4.5);
        let enemy = Piece::Organization(1);
        assert_eq!(w.midway(0).engaged.len(), 1);

        // Still engaged and within operational range (34), but beyond the
        // control zone (18): AA drops it on loading.
        let o = &w.organizations[0];
        assert!(o.control(&w.rules.guard_rules) < 26.0 && o.operational_range > 26.0);
        let away = |p: [f32; 2]| [p[0], p[1] + 12.0];
        w.organizations[1].banner.at = away(w.organizations[1].banner.at);
        for u in w.organizations[1].units.clone() {
            w.units[u].position = away(w.units[u].position);
        }
        assert_eq!(w.organizations[0].engaged, [enemy]);
        assert!(w.midway(0).engaged.is_empty());
        for &u in &w.organizations[0].units {
            assert_eq!(w.unit_midway(u).handed, None);
        }

        // As what it was ordered to attack, it's kept wherever it is.
        w.organizations[0].order = Order::Pursue(enemy);
        assert_eq!(w.midway(0).engaged.len(), 1);
        // But not when the order named one of its units.
        w.organizations[0].task.quarry = w.organizations[1].units.first().copied();
        assert!(w.midway(0).engaged.is_empty());
    }

    #[test]
    fn a_unit_strayed_onto_closed_ground_is_saved_at_the_nearest_spot_it_fits() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.units[0].shape = Some(tgdata::Shape::Circle { radius: 0.35 });
        let at = w.units[0].position;
        assert_eq!(w.saved_position(0), at);

        let tile = tgmap::Tile::at(at);
        w.pathing.close(tile);
        let to = w.saved_position(0);
        assert_ne!(tgmap::Tile::at(to), tile);
        let shape = tgdata::Shape::Circle { radius: 0.35 };
        let there = Obstacle::new(to, w.units[0].facing, shape);
        assert!(w.pathing.ground_for(&there, Domain::Land));
        assert!(crate::distance(at, to) < 2.5, "{at:?} to {to:?}");
    }

    /// The orders of `w`'s organization at `r`, given back to `fresh`'s.
    fn reload(w: &World, r: usize, mut fresh: World) -> World {
        let orders = HashMap::from([(w.organizations[r].id, w.orders(r))]);
        fresh.resume_orders(&orders);
        fresh
    }

    #[test]
    fn a_saved_move_and_its_queue_carry_on() {
        let pathing = || Pathing::uniform(40, Domain::Land);
        let mut w = world(pathing());
        let to = [30.0, 30.0];
        let next = [5.0, 30.0];
        order(
            &mut w,
            7,
            Command::Move {
                organization: 0,
                to,
                facing: None,
            },
        );
        let queued = Command::Guard {
            organization: 0,
            to: next,
            facing: None,
        };
        let queued = Command::Queued {
            command: Box::new(queued),
        };
        order(&mut w, 7, queued);
        run(&mut w, 1.0);
        let saved = w.orders(0);
        assert_eq!(
            saved.current,
            Some(Carried::Move {
                to,
                facing: Some(w.organizations[0].facing)
            })
        );
        assert_eq!(
            saved.queued,
            [Carried::Guard {
                at: next,
                facing: None
            }]
        );

        let mut loaded = reload(&w, 0, world(pathing()));
        assert_eq!(loaded.orders(0).queued, saved.queued);
        run_until(&mut loaded, 60.0, |w| {
            w.organizations[0].task.guard.is_some()
        });
        assert_eq!(
            loaded.organizations[0].task.guard.map(|g| g.post),
            Some(next)
        );
    }

    #[test]
    fn a_saved_order_to_one_no_player_commands_carries_on() {
        // `selection#uncommanded-things`
        let fresh = || {
            let mut w = world(Pathing::uniform(40, Domain::Land));
            w.organizations[0].uncommanded = true;
            w
        };
        let mut w = fresh();
        let to = [30.0, 30.0];
        let sent = Command::Move {
            organization: 0,
            to,
            facing: None,
        };
        crate::testing::by_trigger(&mut w, 7, sent.clone());
        run(&mut w, 1.0);
        let loaded = reload(&w, 0, fresh());
        assert!(loaded.underway(0));
        assert_eq!(loaded.destination(0), to);
        // Its owner's still don't reach it.
        assert!(loaded.check(7, &sent).is_err());
    }

    #[test]
    fn a_move_held_up_by_a_fight_saves_where_it_was_headed() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        let to = [30.0, 30.0];
        let facing = [0.0, 1.0];
        w.organizations[0].task.resume = Some((to, facing));
        assert_eq!(
            w.orders(0).current,
            Some(Carried::Move {
                to,
                facing: Some(facing)
            })
        );
        w.organizations[0].order = Order::Attack;
        assert_eq!(w.orders(0).current, Some(Carried::Attack(to)));
    }

    #[test]
    fn a_saved_pursuit_goes_on_after_the_same_enemy() {
        let mut w = skirmish();
        order(&mut w, 1, pursue(0, 1));
        let saved = w.orders(0);
        assert_eq!(saved.current, Some(Carried::Pursue(w.organizations[1].id)));

        let loaded = reload(&w, 0, skirmish());
        let enemy = Piece::Organization(1);
        assert_eq!(loaded.organizations[0].order, Order::Pursue(enemy));
    }

    #[test]
    fn a_saved_move_onto_a_friend_follows_it_and_onto_an_enemy_attacks_it() {
        let mut w = skirmish();
        let orders = |id| Orders {
            current: Some(Carried::MoveOnto(id)),
            queued: Vec::new(),
        };
        let enemy = w.organizations[1].id;
        w.resume_orders(&HashMap::from([(w.organizations[0].id, orders(enemy))]));
        assert!(matches!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(1))
        ));

        let mut w = crate::testing::battle(
            &[1, 3],
            vec![
                crate::testing::soldier(vec![]),
                crate::testing::soldier(vec![]),
            ],
            crate::testing::at_war(),
        );
        let friend = w.organizations[1].id;
        w.resume_orders(&HashMap::from([(w.organizations[0].id, orders(friend))]));
        assert_eq!(w.organizations[0].task.follow, Some(Piece::Organization(1)));
    }

    #[test]
    fn an_idle_organization_saves_no_orders_and_unknown_ids_are_passed_over() {
        let mut w = skirmish();
        assert_eq!(w.orders(0), Orders::default());
        let gone = Orders {
            current: Some(Carried::Pursue(999)),
            queued: Vec::new(),
        };
        w.resume_orders(&HashMap::from([
            (w.organizations[0].id, gone),
            (998, Orders::default()),
        ]));
        assert_eq!(w.organizations[0].order, Order::Move);
    }
}
