//! Bombard orders: an organization shelling a thing or a place with its
//! members' bombarding weapons, from where they stand or as near as each
//! needs to get. Until one of its members has the target in reach the
//! organization moves towards it; then it stops, and about once a second
//! hands each member that can bombard what to shell, a member out of reach
//! driving towards it.

use serde::{Deserialize, Serialize};
use tgdata::Weapon;

use crate::astray::Errand;
use crate::combat::{Fired, ShotAt};
use crate::hash::digest;
use crate::{
    ARRIVAL_REACH, Left, Notice, Order, Piece, Refused, Seen, State, Target, World, distance,
    drifted, within,
};

/// Seconds between an organization's orders to its bombarding members.
const REORDER: f32 = 1.0;

/// The most seconds a member in reach waits for its weapon before it
/// looks again.
const WAIT: f32 = 1.0;

/// What a bombard order is given on.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Shelled {
    /// An organization or building.
    Thing(Piece),
    /// One unit, by index into [`World::units`]: as one of a regiment's
    /// units ordered alone shells it, or what shells instead of attacking
    /// is ordered to attack it.
    Unit(usize),
    /// A spot on the ground.
    Place([f32; 2]),
}

/// A bombard order being carried out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bombardment {
    pub target: Shelled,
    /// Where a thing stood as the order was given, or the place. A
    /// member's copy has where it stood as the member was last told, which
    /// it drives to while out of reach.
    pub spot: [f32; 2],
    /// Whether the organization itself is moving towards it, none of its
    /// members having it in reach.
    pub moving: bool,
}

crate::hash::digest_enum!(Shelled { Thing(p), Place(at), Unit(u) });

digest!(Bombardment {
    target,
    spot,
    moving
});

/// Why a bombard order ends.
pub(crate) enum Ended {
    /// Its target is dead, or none of its members can shell it.
    Done,
    /// Its target moves and its side can't see it any more.
    LostInFog,
}

impl World {
    /// Whether the unit at `u` can use `weapon` to bombard now.
    fn shells_with(&self, u: usize, weapon: &Weapon) -> bool {
        weapon.bombard && self.has(u, weapon)
    }

    /// Whether the unit at `u` has a bombarding weapon it can use now.
    pub fn can_bombard(&self, u: usize) -> bool {
        (self.weapons(Target::Unit(u)).iter()).any(|w| self.shells_with(u, w))
    }

    /// Whether any of the organization at `r`'s members can bombard, which
    /// gives it Bombard.
    pub fn bombards_at_all(&self, r: usize) -> bool {
        self.survivors(r).any(|u| self.can_bombard(u))
    }

    /// Whether the organization at `r` has Bombard of its own: it can
    /// bombard, and its Attack doesn't already shell for a locked
    /// bombarding slot.
    pub fn offers_bombard(&self, r: usize) -> bool {
        self.bombards_at_all(r) && (!self.organizations[r].locked_bombard || self.only_bombards(r))
    }

    /// Whether the organization at `r` is a lone unit whose weapons, at
    /// least one, are all bombarding ones, which leaves it no Attack; its
    /// defender's don't count. A regiment keeps Attack whatever its
    /// members have.
    pub fn only_bombards(&self, r: usize) -> bool {
        if !self.lone(r) {
            return false;
        }
        let mut armed = self
            .survivors(r)
            .filter(|&u| self.wielded(u).next().is_some())
            .peekable();
        armed.peek().is_some() && armed.all(|u| self.wielded(u).all(|w| w.bombard))
    }

    /// What the unit at `u` shells for `b`: of an organization, whichever
    /// of its members is nearest.
    fn shell_aim(&self, u: usize, b: Bombardment) -> Option<ShotAt> {
        let from = self.units[u].position;
        match b.target {
            Shelled::Place(at) => Some(ShotAt::Ground(at)),
            Shelled::Thing(Piece::Building(x)) => Some(ShotAt::Thing(Target::Building(x))),
            Shelled::Unit(v) => (self.units[v].alive()).then_some(ShotAt::Thing(Target::Unit(v))),
            Shelled::Thing(Piece::Organization(e)) => (self.survivors(e))
                .min_by(|&a, &c| {
                    let d = |v: usize| distance(from, self.units[v].position);
                    d(a).total_cmp(&d(c))
                })
                .map(|v| ShotAt::Thing(Target::Unit(v))),
        }
    }

    /// Whether the unit at `u` could aim `weapon` at `aimed`, however far
    /// it is: only a weapon that [can be](Weapon::aims_at_ground) is aimed
    /// at the ground.
    fn bears(&self, u: usize, weapon: &Weapon, aimed: ShotAt) -> bool {
        match aimed {
            ShotAt::Thing(t) => self.fighter(t).is_some() && self.bears_on(u, weapon, t),
            ShotAt::Ground(at) => {
                let s = Target::Unit(u);
                self.could_aim_at_spot(s, weapon, at, self.gap_to_spot(s, at))
            }
        }
    }

    /// The unit at `u`'s weapons it can shell `aimed` with, by index, and
    /// whether each is in reach of it: centre to centre, within its range.
    /// The shot's own edge-to-edge test then always passes, the gap between
    /// two shapes being never more than between their centres. A
    /// regiment's in reach where its own position is, or what's aimed at.
    fn shelling_weapons(&self, u: usize, aimed: ShotAt, b: Bombardment) -> Vec<(usize, bool)> {
        let Some(fighter) = &self.units[u].fighter else {
            return Vec::new();
        };
        let ranges = self.ranges(u);
        let from = self.units[u].position;
        let mut apart = distance(from, self.aimed_point(aimed));
        if let Shelled::Thing(Piece::Organization(e)) = b.target {
            apart = apart.min(distance(from, self.organizations[e].banner.at));
        }
        (fighter.weapons.iter().enumerate())
            .filter(|(_, w)| self.shells_with(u, w) && self.bears(u, w, aimed))
            .map(|(w, _)| (w, apart <= ranges[w]))
            .collect()
    }

    /// Whether some member of the organization at `r` could shell `b`:
    /// from where it stands, or, when `closing`, from wherever one that
    /// can move gets to.
    fn bombardable(&self, r: usize, b: Bombardment, closing: bool) -> bool {
        self.survivors(r)
            .any(|u| self.unit_bombardable(u, b, closing))
    }

    /// Whether the unit at `u` could shell `b`, as [`World::bombardable`]
    /// has it for a whole organization.
    fn unit_bombardable(&self, u: usize, b: Bombardment, closing: bool) -> bool {
        let moves = closing && self.units[u].speed_max > 0.0;
        self.shell_aim(u, b).is_some_and(|aimed| {
            (self.shelling_weapons(u, aimed, b).iter()).any(|&(_, near)| moves || near)
        })
    }

    /// Whether some member of the organization at `r` could take a bombard
    /// order on `target` where it is now: one that can't move only from
    /// where it stands.
    pub fn could_bombard(&self, r: usize, target: Shelled) -> bool {
        self.bombardable(r, self.bombardment(target), true)
    }

    /// Whether some member of the organization at `r` is already in reach
    /// to shell `target` where it stands.
    pub(crate) fn bombards_from_here(&self, r: usize, target: Shelled) -> bool {
        self.bombardable(r, self.bombardment(target), false)
    }

    /// Whether `player` may have the organization at `r` bombard `target`.
    pub(crate) fn may_bombard(
        &self,
        player: u32,
        r: usize,
        target: Shelled,
    ) -> Result<(), Refused> {
        // One unit is shelled only by a regiment's unit ordered alone, or
        // by what shells instead of attacking ordered to attack it.
        if let Shelled::Unit(_) = target {
            return Err(Refused::Unable);
        }
        self.may_shell(player, r, target)
    }

    /// Whether `player` may have the organization at `r` shell `target`,
    /// however it came to: as [`World::may_bombard`], but one unit too.
    pub(crate) fn may_shell(&self, player: u32, r: usize, target: Shelled) -> Result<(), Refused> {
        self.may_command(player, r)?;
        let taken = match self.fogged(self.organizations[r].owner, target) {
            true => self.bombards_at_all(r),
            false => self.could_bombard(r, target),
        };
        match !self.shelled_gone(target) && taken {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }

    /// Whether `target` is no longer there to shell.
    pub(crate) fn shelled_gone(&self, target: Shelled) -> bool {
        !match target {
            Shelled::Place(_) => true,
            Shelled::Thing(piece) => self.piece_exists(piece) && self.piece_stands(piece),
            Shelled::Unit(v) => self.units.get(v).is_some_and(|v| v.alive()),
        }
    }

    /// Whether `target` is a thing `owner` doesn't see now, of which it
    /// can't judge whether its regiment could shell it.
    fn fogged(&self, owner: u32, target: Shelled) -> bool {
        match target {
            Shelled::Thing(Piece::Organization(e)) => {
                !self.survivors(e).any(|u| self.sees_unit(owner, u))
            }
            Shelled::Thing(Piece::Building(b)) => !self.sees_building(owner, b),
            Shelled::Unit(u) => !self.sees_unit(owner, u),
            Shelled::Place(_) => false,
        }
    }

    /// A bombard order on `target` where it is now.
    pub(crate) fn bombardment(&self, target: Shelled) -> Bombardment {
        Bombardment {
            target,
            spot: self.spot(target),
            moving: false,
        }
    }

    /// Where `target` is now.
    fn spot(&self, target: Shelled) -> [f32; 2] {
        match target {
            Shelled::Place(at) => at,
            Shelled::Thing(piece) => self.middle(piece),
            Shelled::Unit(u) => self.units[u].position,
        }
    }

    pub(crate) fn order_bombard(&mut self, r: usize, target: Shelled) {
        if !self.repeats_bombard(r, target) {
            self.begin_bombard(r, target);
        }
    }

    /// Whether a bombard order on `target` changes nothing for the
    /// organization at `r`, already shelling that thing out of any fight.
    /// The same place again starts afresh.
    pub(crate) fn repeats_bombard(&self, r: usize, target: Shelled) -> bool {
        let organization = &self.organizations[r];
        organization
            .task
            .bombard
            .is_some_and(|b| b.target == target)
            && organization.engaged.is_empty()
            && !matches!(target, Shelled::Place(_))
    }

    /// Has the organization at `r` drop what it was doing, any fight
    /// included, and bombard `target`, as a bombard order it's taken.
    pub(crate) fn begin_bombard(&mut self, r: usize, target: Shelled) {
        let bombardment = self.bombardment(target);
        // It leaves any fight as a move does.
        self.leave_fight(r);
        let here = self.standing_point(r);
        let organization = &mut self.organizations[r];
        organization.take_order(Order::Move);
        organization.task.bombard = Some(bombardment);
        organization.task.bombarding = true;
        // Those that can't bombard go to their places and stand.
        // It stops now, as planning that later would have those told what to
        // shell drop it.
        let facing = organization.facing;
        self.send_now(r, here, facing);
        self.order_bombarders(r);
    }

    /// Has each organization carrying out a bombard order, and not caught
    /// up in a fight, order its members about once a second.
    pub(crate) fn keep_bombarding(&mut self) {
        let (now, step) = (self.time, self.step());
        let due = |i: usize| crate::staggered(now, step, i, REORDER);
        for r in 0..self.organizations.len() {
            let organization = &self.organizations[r];
            if organization.task.bombard.is_none() || !organization.engaged.is_empty() || !due(r) {
                continue;
            }
            self.order_bombarders(r);
        }
        for u in 0..self.units.len() {
            if let Some(Errand::Bombard(b)) = self.units[u].errand
                && due(u)
            {
                self.bombard_on(u, b);
            }
        }
    }

    /// Has the unit at `u`, a regiment's member, shell `target` on its own,
    /// judged as an organization's order is on this unit alone. Whether it
    /// took the order.
    pub(crate) fn bombard_alone(&mut self, u: usize, target: Shelled) -> bool {
        let gone = self.shelled_gone(target);
        let b = self.bombardment(target);
        if gone || !self.can_bombard(u) || !self.unit_bombardable(u, b, true) {
            return false;
        }
        let unit = &mut self.units[u];
        if matches!(unit.errand, Some(Errand::Bombard(was)) if was.target == target) {
            return true;
        }
        (unit.astray, unit.errand) = (None, Some(Errand::Bombard(b)));
        (unit.target, unit.closing, unit.with) = (None, None, None);
        self.bombard_on(u, b);
        true
    }

    /// Has the unit at `u`, shelling alone for the order `b`, carry on: it
    /// drives towards the spot until it's in reach, and gives the order up
    /// when its target's done with, lost in fog, or out of reach from the
    /// spot, or there's no way there.
    fn bombard_on(&mut self, u: usize, b: Bombardment) {
        let owner = self.owner(Target::Unit(u));
        let now = match self.shelled_by(owner, b, |b| self.unit_can_shell(u, b)) {
            Ok(now) => now,
            Err(_) => return self.end_errand(u),
        };
        let unit = &self.units[u];
        let weapons =
            (self.shell_aim(u, now)).map_or(Vec::new(), |a| self.shelling_weapons(u, a, now));
        let near = weapons.iter().any(|&(_, n)| n);
        let there = within(unit.position, now.spot, ARRIVAL_REACH);
        let stuck = unit.speed_max <= 0.0 || (there && !unit.moving());
        if weapons.is_empty() || (!near && stuck) {
            return self.end_errand(u);
        }
        self.units[u].shelling = Some(now);
        if near || self.units[u].moving() {
            return;
        }
        if self.no_route(u, now.spot) {
            return self.end_errand(u);
        }
        let way = self.way(u, now.spot);
        let unit = &mut self.units[u];
        unit.take(way, false);
        unit.shelling = Some(now);
    }

    /// What the organization at `r` shells now for its order `b`: a thing
    /// that doesn't move, or is gone, is shelled where it stood while that
    /// spot is out of its side's sight.
    fn shelled_now(&self, r: usize, b: Bombardment) -> Result<Bombardment, Ended> {
        let shells = |b| self.can_shell(r, b);
        self.shelled_by(self.organizations[r].owner, b, shells)
    }

    /// What `owner`'s things shell now for the order `b`, as
    /// [`World::shelled_now`] has it, `shells` saying whether they have a
    /// weapon for it.
    fn shelled_by(
        &self,
        owner: u32,
        b: Bombardment,
        shells: impl Fn(Bombardment) -> bool,
    ) -> Result<Bombardment, Ended> {
        let at_spot = self.bombardment(Shelled::Place(b.spot));
        match b.target {
            Shelled::Place(_) => {}
            Shelled::Unit(v) => {
                if !self.units[v].alive() {
                    return Err(Ended::Done);
                }
                if !self.sees_unit(owner, v) {
                    return Err(Ended::LostInFog);
                }
            }
            Shelled::Thing(Piece::Organization(e)) => {
                // Gone from the world without dying, it's shelled where it
                // was until that's seen.
                if self.destroyed(e) {
                    return match self.left_world(e) && self.seen(owner, b.spot) != Seen::Visible {
                        true => Ok(at_spot),
                        false => Err(Ended::Done),
                    };
                }
                if !self.survivors(e).any(|u| self.sees_unit(owner, u)) {
                    return Err(Ended::LostInFog);
                }
            }
            Shelled::Thing(Piece::Building(x)) => {
                let building = &self.buildings[x];
                if matches!(building.state, State::Destroyed(_)) {
                    return Err(Ended::Done);
                }
                if building.gone() {
                    return match self.seen(owner, b.spot) == Seen::Visible {
                        true => Err(Ended::Done),
                        false => Ok(at_spot),
                    };
                }
                if !self.sees_building(owner, x) {
                    return Ok(at_spot);
                }
            }
        }
        shells(b).then_some(b).ok_or(Ended::Done)
    }

    /// Whether the organization at `e` went from the world without dying:
    /// unpacked into a building or disbanded.
    fn left_world(&self, e: usize) -> bool {
        let gone = |u: &usize| {
            matches!(
                self.units[*u].left,
                Some(Left::Unpacked(_) | Left::Disbanded(_))
            )
        };
        self.organizations[e].units.iter().any(gone)
    }

    /// Whether any member of the organization at `r` has a bombarding
    /// weapon for `b`'s target, wherever it is.
    fn can_shell(&self, r: usize, b: Bombardment) -> bool {
        self.survivors(r).any(|u| self.unit_can_shell(u, b))
    }

    /// Whether the unit at `u` has a bombarding weapon for `b`'s target,
    /// wherever it is: for a place, one that bears on it as the unit faces
    /// now and has it outside its `min_range`. Out of range it can drive
    /// closer, but it never backs off.
    fn unit_can_shell(&self, u: usize, b: Bombardment) -> bool {
        let s = Target::Unit(u);
        let shells = |can: &dyn Fn(&Weapon) -> bool| {
            (self.weapons(s).iter()).any(|w| self.shells_with(u, w) && can(w))
        };
        match self.shell_aim(u, b) {
            Some(ShotAt::Thing(t)) => {
                self.fighter(t).is_some() && shells(&|w| self.can_target(s, w, t))
            }
            Some(aimed @ ShotAt::Ground(_)) => shells(&|w| self.bears(u, w, aimed)),
            None => false,
        }
    }

    /// Hands what to shell to each member of the organization at `r` that
    /// can bombard, sending those out of reach towards it, or ends the
    /// order.
    fn order_bombarders(&mut self, r: usize) {
        let Some(b) = self.organizations[r].task.bombard else {
            return;
        };
        let now = match self.shelled_now(r, b) {
            Ok(now) => now,
            Err(why) => return self.end_bombard(r, why),
        };
        let now = Bombardment {
            moving: false,
            ..now
        };
        if !self.bombardable(r, now, false) {
            return self.bombard_from_nearer(r, b, now);
        }
        // In reach, it stops where it is, its members that can't bombard
        // taking their places.
        if b.moving {
            self.set_bombard_moving(r, false);
            self.stand_here(r);
        }
        // Each is told afresh where the thing stands now, out of reach
        // driving there.
        let told = Bombardment {
            spot: self.spot(now.target),
            ..now
        };
        for u in self.survivors(r).collect::<Vec<_>>() {
            if !self.can_bombard(u) {
                continue;
            }
            let was = self.units[u].shelling.map(|s| s.spot);
            self.units[u].shelling = Some(told);
            self.close_on(u, told, was);
        }
    }

    /// Moves the organization at `r`, none of whose members has its order
    /// `b`'s target `now` in reach, towards it as a move does, giving its
    /// members no orders meanwhile; or ends the order where it's got there
    /// with still none in reach.
    fn bombard_from_nearer(&mut self, r: usize, b: Bombardment, now: Bombardment) {
        // A regiment closed in stands still while it tries again, till its
        // move gives up.
        let trying = self.organizations[r].route_end.is_some() || self.underway(r);
        if b.moving && !trying {
            if let Shelled::Thing(p) = b.target {
                self.found_no_way(r, p);
            }
            return self.end_bombard(r, Ended::Done);
        }
        for u in self.survivors(r).collect::<Vec<_>>() {
            self.units[u].shelling = None;
        }
        // A thing that moves is followed; anything else is gone to where
        // the order has it.
        let there = match now.target {
            Shelled::Thing(Piece::Organization(e)) => self.centre(e),
            Shelled::Unit(v) => self.units[v].position,
            Shelled::Thing(Piece::Building(_)) | Shelled::Place(_) => now.spot,
        };
        // Where it's headed, whether it's planned its way there yet or not.
        let organization = &self.organizations[r];
        let headed = organization
            .task
            .pending
            .map_or(organization.position, |p| p.to);
        if !b.moving || drifted(headed, there, self.centre(r)) {
            // A re-aim tries afresh, but the time it has before it may give
            // up runs from when it last set off, though it's yet to plan
            // its way: at the order, or moving on after its units stopped
            // to fire.
            let set_off = match b.moving {
                true => self.set_off_at(r),
                false => Some(self.time),
            };
            self.set_bombard_moving(r, true);
            self.send_along(r, there);
            self.keep_time(r, set_off);
        }
    }

    fn set_bombard_moving(&mut self, r: usize, moving: bool) {
        if let Some(b) = &mut self.organizations[r].task.bombard {
            b.moving = moving;
        }
    }

    /// Sends the unit at `u`, if `b` is out of its reach, towards `b`'s
    /// spot; one that can't move gives the order up instead. One that
    /// finds no way there stays where it is, the order going on for the
    /// rest. `was` is the spot it was last told, which it may be on its
    /// way to.
    fn close_on(&mut self, u: usize, b: Bombardment, was: Option<[f32; 2]>) {
        let unit = &self.units[u];
        let weapons = (self.shell_aim(u, b)).map_or(Vec::new(), |a| self.shelling_weapons(u, a, b));
        let near = weapons.iter().any(|&(_, n)| n);
        if weapons.is_empty() || (unit.speed_max <= 0.0 && !near) {
            self.units[u].shelling = None;
            return;
        }
        // One on its way there is left to get there; one stopped short,
        // or headed where the thing no longer stands, is sent on again.
        if near
            || (unit.moving() && was == Some(b.spot))
            || within(unit.position, b.spot, ARRIVAL_REACH)
            || self.no_route(u, b.spot)
        {
            return;
        }
        let way = self.way(u, b.spot);
        let unit = &mut self.units[u];
        unit.take(way, false);
        unit.shelling = Some(b);
    }

    /// Has the unit at `u`, given something to shell, fire its best
    /// bombarding weapon in reach at it, stopping where it is to.
    pub(crate) fn bombard_with(&mut self, u: usize, fired: &mut Fired) {
        let Some(b) = self.units[u].shelling else {
            return;
        };
        let Some(aimed) = self.shell_aim(u, b) else {
            self.units[u].shelling = None;
            return;
        };
        let weapons = self.shelling_weapons(u, aimed, b);
        if weapons.is_empty() {
            self.units[u].shelling = None;
            return;
        }
        let rank = |w: usize| {
            let ready = self.ready(u, w);
            let score = match aimed {
                ShotAt::Thing(t) => {
                    let rating = match ready {
                        true => crate::abilities::Rating::UseNow,
                        false => crate::abilities::Rating::Wait,
                    };
                    self.score(u, w, rating, t)
                }
                ShotAt::Ground(_) => self.weapons(Target::Unit(u))[w].choice.priority,
            };
            (ready, score)
        };
        let best = (weapons.iter())
            .filter(|&&(_, near)| near)
            .map(|&(w, _)| (w, rank(w)))
            .max_by(|(_, a), (_, c)| a.0.cmp(&c.0).then(a.1.total_cmp(&c.1)));
        let Some((w, (ready, _))) = best else {
            return;
        };
        if self.units[u].moving() {
            self.units[u].halt();
        }
        self.units[u].target = aimed.thing();
        if !ready {
            let most = WAIT;
            self.units[u].busy = self.time + self.recharged_in(u, w, most);
            return;
        }
        // As any attack: its turret turned there first, or else it faces it.
        if !self.turn_to_use(u, w, self.aimed_point(aimed)) {
            return;
        }
        let using = self.use_of(u, w, aimed);
        self.start_attack(u, using, fired);
    }

    /// Ends the organization at `r`'s bombard order, telling its side if
    /// it lost its target in fog. One on its way towards the target stands
    /// where it is. Its members aren't stopped: one shelling a place goes
    /// on till it's sent somewhere.
    pub(crate) fn end_bombard(&mut self, r: usize, why: Ended) {
        let organization = &self.organizations[r];
        let moving = organization.task.bombard.is_some_and(|b| b.moving);
        if moving && organization.engaged.is_empty() && self.underway(r) {
            self.stand_here(r);
        }
        let organization = &mut self.organizations[r];
        organization.task.bombard = None;
        organization.task.bombarding = false;
        if let Ended::LostInFog = why {
            self.notices.push(Notice::BombardTargetLost {
                player: organization.owner,
                organization: r,
            });
        }
        for &u in &self.organizations[r].units {
            let unit = &mut self.units[u];
            if unit
                .shelling
                .is_some_and(|s| matches!(s.target, Shelled::Thing(_)))
            {
                unit.shelling = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tgdata::{FogSetting, Id, Weapon};

    use super::*;
    use crate::testing::*;
    use crate::{Command, Piece};

    /// As [`shelling`], the mortarman with a rifleman at 20,10 in his
    /// regiment, who can't bombard.
    fn shelling_with_rifleman(weapons: Vec<Weapon>) -> World {
        let man = |id, at, fighter| tgmap::Member {
            fighter: Some(fighter),
            ..member(id, at, 2.0)
        };
        let mut ours = organization(1, "squad", 1, man(2, [10.0, 10.0], soldier(weapons)));
        ours.members
            .push(man(4, [20.0, 10.0], soldier(vec![rifle(5.0, 10.0)])));
        ours.formations[0].offsets.push([10.0, 0.0]);
        (ours.operational_range, ours.control_range) = (Some(34.0), Some(18.0));
        let theirs = organization(5, "squad", 2, man(6, [10.0, 35.0], soldier(Vec::new())));
        let pathing = tgmap::Pathing::uniform(40, tgmap::Domain::Land);
        let mut w = World::from_organizations(at_war(), pathing, &[ours, theirs]);
        w.rules.engage_reaction = 0.0;
        w
    }

    /// Player 1's mortarman at 10,10, armed with `weapons`, and player 2's
    /// unarmed man at 10,35, beyond the fight either would pick.
    fn shelling(weapons: Vec<Weapon>) -> World {
        let mut w = battle(
            &[1, 2],
            vec![soldier(weapons), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        let unit = &mut w.units[1];
        (unit.position, unit.previous) = ([10.0, 35.0], [10.0, 35.0]);
        put_organization(&mut w, 1, [10.0, 35.0]);
        w
    }

    fn bombard(target: Shelled) -> Command {
        Command::Bombard {
            organization: 0,
            target,
        }
    }

    const ENEMY: Shelled = Shelled::Thing(Piece::Organization(1));

    #[test]
    fn only_organizations_with_a_bombarding_weapon_take_the_order() {
        let mut w = shelling(vec![rifle(30.0, 10.0)]);
        assert_eq!(w.apply(1, bombard(ENEMY)), Err(Refused::Unable));
        let mut w = shelling(vec![rifle(30.0, 10.0), mortar(30.0)]);
        assert_eq!(w.apply(1, bombard(ENEMY)), Ok(()));
        // An ability needing what the unit doesn't hold isn't there to use.
        let mut needy = mortar(30.0);
        needy.choice.requires = vec![Id::from("howitzers")];
        let mut w = shelling(vec![needy]);
        assert_eq!(w.apply(1, bombard(ENEMY)), Err(Refused::Unable));
    }

    #[test]
    fn a_locked_bombarding_slot_turns_attacks_into_bombard_orders() {
        let attack = Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(1),
            unit: None,
        };
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        for order in [attack.clone(), onto] {
            let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
            assert!(w.offers_bombard(0));
            w.apply(1, order.clone()).unwrap();
            assert!(w.organizations[0].task.bombard.is_none());
            let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
            w.organizations[0].locked_bombard = true;
            // Attack does what Bombard would.
            assert!(!w.offers_bombard(0));
            w.apply(1, order).unwrap();
            assert_eq!(
                w.organizations[0].task.bombard.map(|b| b.target),
                Some(ENEMY)
            );
        }
        // With none that can bombard now, an attack stays one.
        let mut needy = mortar(30.0);
        needy.choice.requires = vec![Id::from("howitzers")];
        let mut w = shelling_with_rifleman(vec![needy]);
        w.organizations[0].locked_bombard = true;
        w.apply(1, attack).unwrap();
        assert!(w.organizations[0].task.bombard.is_none());
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(1))
        );
    }

    #[test]
    fn a_locked_bombarding_slot_turns_attacks_on_the_ground_into_bombard_orders() {
        let attack = |to| Command::Attack {
            organization: 0,
            to,
        };
        let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
        w.organizations[0].locked_bombard = true;
        w.apply(1, attack([10.0, 30.0])).unwrap();
        assert_eq!(
            w.organizations[0].task.bombard.map(|b| b.target),
            Some(Shelled::Place([10.0, 30.0]))
        );
        // One it can't shell is refused, as a bombard order would be.
        let mut near = mortar(30.0);
        near.min_range = 50.0;
        let mut w = shelling_with_rifleman(vec![near]);
        w.organizations[0].locked_bombard = true;
        assert_eq!(w.apply(1, attack([10.0, 30.0])), Err(Refused::Unable));
        // Without the slot it's a plain attack.
        let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
        w.apply(1, attack([10.0, 30.0])).unwrap();
        assert!(w.organizations[0].task.bombard.is_none());
        assert_eq!(w.organizations[0].order, Order::Attack);
    }

    #[test]
    fn a_locked_bombarding_slot_follows_what_it_cant_shell_without_attacking() {
        let attack = Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(1),
            unit: None,
        };
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        for order in [attack, onto] {
            let mut near = mortar(30.0);
            near.min_range = 50.0;
            let mut w = shelling_with_rifleman(vec![near]);
            w.organizations[0].locked_bombard = true;
            w.apply(1, order).unwrap();
            let r = &w.organizations[0];
            assert!(r.task.bombard.is_none());
            assert_eq!(r.order, Order::Move);
            assert_eq!(r.task.follow, Some(Piece::Organization(1)));
        }
    }

    #[test]
    fn the_same_thing_again_changes_nothing_but_the_same_place_starts_afresh() {
        // Given again once settled, its rifleman pushed off his place.
        let again = |target| {
            let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
            w.apply(1, bombard(target)).unwrap();
            run(&mut w, 4.0);
            assert!(!w.units[1].moving());
            w.units[1].position = [30.0, 14.0];
            w.units[2].position = [14.0, 35.0];
            w.apply(1, bombard(target)).unwrap();
            assert!(w.organizations[0].task.bombarding);
            w
        };
        let w = again(ENEMY);
        assert!(near(
            w.organizations[0].task.bombard.unwrap().spot,
            [10.0, 35.0]
        ));
        assert!(!w.units[1].moving());
        let w = again(Shelled::Place([10.0, 34.0]));
        assert!(w.units[1].moving());
    }

    #[test]
    fn the_same_order_given_in_a_fight_leaves_it() {
        for target in [ENEMY, Shelled::Place([10.0, 34.0])] {
            let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
            w.apply(1, bombard(target)).unwrap();
            run(&mut w, 1.0);
            engage(&mut w, 0, vec![Piece::Organization(1)]);
            w.apply(1, bombard(target)).unwrap();
            assert!(w.organizations[0].engaged.is_empty());
            assert_eq!(
                w.organizations[0].task.bombard.map(|b| b.target),
                Some(target)
            );
        }
    }

    #[test]
    fn any_bombard_order_given_in_a_fight_leaves_it() {
        // A first one, and one on a new target.
        for first in [true, false] {
            let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
            if !first {
                w.apply(1, bombard(Shelled::Place([30.0, 30.0]))).unwrap();
                run(&mut w, 1.0);
            }
            engage(&mut w, 0, vec![Piece::Organization(1)]);
            w.apply(1, bombard(ENEMY)).unwrap();
            assert!(w.organizations[0].engaged.is_empty());
            assert_eq!(
                w.organizations[0].task.bombard.map(|b| b.target),
                Some(ENEMY)
            );
            assert!(w.units[0].shelling.is_some());
        }
    }

    #[test]
    fn what_cant_move_takes_only_what_is_in_reach() {
        let mut w = shelling(vec![mortar(10.0)]);
        w.units[0].speed_max = 0.0;
        assert_eq!(w.apply(1, bombard(ENEMY)), Err(Refused::Unable));
        let mut w = shelling(vec![mortar(30.0)]);
        w.units[0].speed_max = 0.0;
        assert_eq!(w.apply(1, bombard(ENEMY)), Ok(()));
    }

    #[test]
    fn a_target_inside_every_least_range_is_refused_from_where_it_stands() {
        // 25 off, inside a least range of 26: no backing off to fire,
        // whether it can move or not.
        let near_miss = Weapon {
            min_range: 26.0,
            ..mortar(40.0)
        };
        let mut w = shelling(vec![near_miss.clone()]);
        assert_eq!(w.apply(1, bombard(ENEMY)), Err(Refused::Unable));
        assert!(!w.could_bombard(0, Shelled::Place([10.0, 35.0])));
        w.units[0].speed_max = 0.0;
        assert_eq!(w.apply(1, bombard(ENEMY)), Err(Refused::Unable));
        // One unit with the target outside its least range is enough.
        let mut w = shelling(vec![near_miss, mortar(40.0)]);
        assert_eq!(w.apply(1, bombard(ENEMY)), Ok(()));
    }

    #[test]
    fn a_thing_in_fog_is_taken_whatever_the_least_range() {
        let w = shelling(vec![Weapon {
            min_range: 50.0,
            ..mortar(60.0)
        }]);
        let mut w = with_buildings(w, &[building(9, 2, [30.0, 30.0])]);
        let house = Shelled::Thing(Piece::Building(0));
        assert_eq!(w.apply(1, bombard(house)), Err(Refused::Unable));
        w.rules.sights.insert(
            Id::from("squad"),
            tgdata::Sight {
                range: 5.0,
                remote: 0.0,
            },
        );
        w.set_fog(FogSetting::Full);
        assert_eq!(w.apply(1, bombard(house)), Ok(()));
    }

    #[test]
    fn the_ground_is_shelled_only_with_what_can_be_aimed_at_it() {
        let place = Shelled::Place([10.0, 30.0]);
        let pointed = Weapon {
            area: 0.0,
            ..mortar(30.0)
        };
        let mut w = shelling(vec![pointed.clone()]);
        assert_eq!(w.apply(1, bombard(place)), Err(Refused::Unable));
        // A volley's spread, or aiming at a spot, will do without an area.
        let volley = Weapon {
            volley_area: 3.0,
            ..pointed.clone()
        };
        let mut w = shelling(vec![volley]);
        assert_eq!(w.apply(1, bombard(place)), Ok(()));
        let spot = Weapon {
            target_location: true,
            ..pointed
        };
        let mut w = shelling(vec![spot]);
        assert_eq!(w.apply(1, bombard(place)), Ok(()));
        let mut w = shelling(vec![mortar(30.0)]);
        assert_eq!(w.apply(1, bombard(place)), Ok(()));
        // Nowhere off the map, where its way would never end.
        let off = Shelled::Place([1e9, 5.0]);
        assert_eq!(w.apply(1, bombard(off)), Err(Refused::Unable));
    }

    #[test]
    fn reach_runs_to_the_full_range() {
        // Centre to centre, 25 to the enemy, which is just in reach.
        let mut w = shelling(vec![mortar(25.0)]);
        w.units[0].speed_max = 0.0;
        assert_eq!(w.apply(1, bombard(ENEMY)), Ok(()));
        assert!(w.could_bombard(0, Shelled::Place([10.0, 35.0])));
    }

    #[test]
    fn too_near_a_place_is_measured_from_the_firers_edge() {
        // 6 from its middle, but 4 from its edge, inside the least range.
        let mut w = shelling(vec![Weapon {
            min_range: 5.0,
            ..mortar(30.0)
        }]);
        let place = Shelled::Place([10.0, 16.0]);
        assert!(w.could_bombard(0, place));
        w.units[0].fighter_mut().target = tgdata::Shape::Circle { radius: 2.0 };
        assert!(!w.could_bombard(0, place));
    }

    #[test]
    fn reach_is_centre_to_centre_whatever_the_shapes() {
        // 25 between middles, 21 between edges, so out of reach.
        let mut w = shelling(vec![mortar(22.0)]);
        for u in [0, 1] {
            w.units[u].fighter_mut().target = tgdata::Shape::Circle { radius: 2.0 };
        }
        w.units[0].speed_max = 0.0;
        assert!(!w.could_bombard(0, ENEMY));
        // One that can move drives in till its middle is in reach.
        w.units[0].speed_max = 2.0;
        w.organizations[0].control_range = 4.0;
        w.apply(1, bombard(ENEMY)).unwrap();
        run_until(&mut w, 10.0, |w| w.units[0].shot.is_some());
        let apart = distance(w.units[0].position, w.units[1].position);
        assert!((21.0..=22.0).contains(&apart), "{apart}");
    }

    #[test]
    fn a_shell_leaves_at_the_key_point_as_the_bombardment_it_was_started_as() {
        let mut gun = mortar(30.0);
        gun.animation = Some("attack1".into());
        gun.choice.lasts = 3.0;
        gun.flight = Some(tgdata::Flight {
            kind: tgdata::FlightKind::Lob,
            speed: 5.0,
            life: 0.0,
        });
        let mut w = shelling(vec![gun]);
        let mut sets = crate::testing::plays(Vec::new());
        sets[0].lengths.insert("attack1".into(), 3.0);
        sets[0].keys.insert("attack1".into(), 1.5);
        let template = w.units[0].template.clone();
        w.rules.animation_sets.insert(template, sets);
        w.apply(1, bombard(Shelled::Place([10.0, 30.0]))).unwrap();
        run_until(&mut w, 10.0, |w| w.units[0].attack.is_some());
        let started = w.units[0].attack.unwrap().started;
        assert!(w.units[0].shot.is_none());
        // Its order over, it goes off all the same.
        w.end_bombard(0, Ended::Done);
        run_until(&mut w, 2.0, |w| w.units[0].shot.is_some());
        assert_eq!(w.units[0].shot, Some((started + 1.5, 0)));
        assert!(w.flying.iter().all(|p| p.bombard));
        assert!(!w.flying.is_empty());
    }

    #[test]
    fn a_place_under_a_rectangular_firer_is_never_too_near_but_under_a_round_one_is() {
        let mut w = shelling(vec![Weapon {
            min_range: 5.0,
            ..mortar(30.0)
        }]);
        let under = Shelled::Place([10.0, 11.0]);
        w.units[0].fighter_mut().target = tgdata::Shape::Rect {
            width: 4.0,
            height: 4.0,
        };
        assert!(w.could_bombard(0, under));
        // A shot at the ground where a man died under it goes off too.
        w.units[1].position = [10.0, 11.0];
        w.units[1].die(0.0);
        let shell = &w.units[0].fighter.as_ref().unwrap().weapons[0];
        let shot = w.shot_at(
            Target::Unit(0),
            shell,
            30.0,
            ShotAt::Thing(Target::Unit(1)),
            [0.0; 2],
        );
        assert_eq!(shot, Some(ShotAt::Ground([10.0, 11.0])));
        w.units[0].fighter_mut().target = tgdata::Shape::Circle { radius: 2.0 };
        assert!(
            w.gap_to_spot(Target::Unit(0), [10.0, 11.0])
                .is_some_and(|g| g < 0.0)
        );
        assert!(!w.could_bombard(0, under));
    }

    #[test]
    fn places_out_of_reach_of_what_cant_move_cant_be_bombarded() {
        // The bombard cursor marks a place out of range by this.
        let mut w = shelling(vec![mortar(10.0)]);
        let at = |at| Shelled::Place(at);
        assert!(w.could_bombard(0, at([10.0, 30.0])));
        w.units[0].speed_max = 0.0;
        assert!(!w.could_bombard(0, at([10.0, 30.0])));
        assert!(w.could_bombard(0, at([10.0, 15.0])));
    }

    #[test]
    fn a_rout_stops_the_shelling_even_with_nowhere_to_run() {
        let mut w = shelling(vec![mortar(30.0)]);
        w.rules.morale_rules.rout.random_candidates = 0;
        w.rules.morale_rules.routing_time = 3.0;
        (w.organizations[0].morale, w.organizations[0].morale_max) = (50.0, 100.0);
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.0);
        w.rout(0);
        run(&mut w, 4.0);
        assert!(!w.organizations[0].routing());
        let health = w.units[1].health;
        run(&mut w, 10.0);
        assert_eq!(w.units[1].health, health);
    }

    #[test]
    fn units_in_reach_shell_from_where_they_stand_as_bombardment() {
        let mut w = shelling(vec![mortar(30.0)]);
        w.organizations[0].formations[0].aggressive = false;
        w.apply(1, bombard(ENEMY)).unwrap();
        assert!(w.organizations[0].task.bombarding);
        assert!(w.aggressive(0));
        run(&mut w, 1.0);
        assert!(near(w.units[0].position, [10.0, 10.0]));
        assert!(w.units[1].health < 100.0);
        // Bombardment keeps what it hits out of supply rather than drawing
        // it into a fight.
        assert!(!w.organizations[1].bombarded.is_empty());
        assert!(w.organizations[1].engaged.is_empty());
    }

    #[test]
    fn shelling_turns_to_the_target_first_as_any_attack() {
        // Shelling a place to its north, then turned to face east before
        // its next shot.
        let turned_away = |weapon: Weapon, turrets: Vec<tgdata::Turret>| {
            let mut w = shelling(vec![weapon]);
            w.units[0].fighter_mut().turrets = turrets;
            w.apply(1, bombard(Shelled::Place([10.0, 30.0]))).unwrap();
            run_until(&mut w, 2.0, |w| w.units[0].shot.is_some());
            (w.units[0].shot, w.units[0].facing) = (None, [1.0, 0.0]);
            run_until(&mut w, 12.0, |w| {
                let fired = w.units[0].shot.is_some();
                assert!(fired || w.units[0].facing == [1.0, 0.0]);
                fired
            });
            w
        };
        // Without a turret, it faces the place at once as it fires.
        let w = turned_away(mortar(30.0), Vec::new());
        assert!(near(w.units[0].facing, [0.0, 1.0]));
        // With one, the turret comes round to it and the unit doesn't.
        let turret = tgdata::Turret {
            turn_rate: std::f32::consts::FRAC_PI_2,
            sweep: std::f32::consts::TAU,
            start: 0.0,
            reset: None,
            offset: [0.0; 2],
            node: None,
        };
        let aimed = Weapon {
            aimed_by: Some(0),
            ..mortar(30.0)
        };
        let w = turned_away(aimed, vec![turret]);
        assert_eq!(w.units[0].facing, [1.0, 0.0]);
        let yaw = w.units[0].turrets[0].yaw.abs();
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "{yaw}");
    }

    #[test]
    fn only_shelling_that_does_damage_is_bombardment() {
        let mut w = shelling(vec![Weapon {
            hits: vec![tgdata::WeaponHit {
                targets: tgdata::Targets::default(),
                on_user: false,
                does: tgdata::Does::Morale(2.0),
            }],
            ..mortar(30.0)
        }]);
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.0);
        assert!(w.units[0].shot.is_some());
        assert!(w.organizations[1].bombarded.is_empty());
    }

    #[test]
    fn fighting_off_an_enemy_that_comes_near_is_no_bombardment() {
        let mut w = shelling(vec![mortar(30.0)]);
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.0);
        assert!(!w.organizations[1].bombarded.is_empty());
        // It comes near, and its shelling turns to an engagement.
        let unit = &mut w.units[1];
        (unit.position, unit.previous) = ([10.0, 16.0], [10.0, 16.0]);
        put_organization(&mut w, 1, [10.0, 16.0]);
        w.organizations[1].bombarded.clear();
        while w.organizations[0].engaged.is_empty() {
            w.tick();
        }
        let health = w.units[1].health;
        run(&mut w, 3.0);
        assert!(w.organizations[0].task.bombarding && w.units[1].health < health);
        assert!(w.organizations[1].bombarded.is_empty());
    }

    #[test]
    fn out_of_reach_the_regiment_itself_moves_towards_its_target() {
        let mut w = shelling(vec![mortar(15.0)]);
        // Too short a control range to take the enemy on as it nears.
        w.organizations[0].control_range = 4.0;
        w.apply(1, bombard(ENEMY)).unwrap();
        let spot = w.organizations[0].task.bombard.unwrap().spot;
        assert!(near(spot, [10.0, 35.0]));
        // The target moving off doesn't move the spot, but the regiment
        // follows it, giving its members no orders.
        w.units[1].position = [20.0, 35.0];
        run(&mut w, 1.0);
        assert!(near(w.organizations[0].task.bombard.unwrap().spot, spot));
        assert!(w.organizations[0].task.bombard.unwrap().moving);
        assert!(w.units[0].shelling.is_none());
        assert_eq!(w.activity(0), "mind_bombard");
        assert!(!w.busy_elsewhere(0));
        assert!(w.units[0].position[1] > 10.5);
        run(&mut w, 8.0);
        // Once in reach it stops and shells.
        assert!(!w.organizations[0].task.bombard.unwrap().moving);
        assert!(w.units[1].health < 100.0);
        assert!(!w.units[0].moving());
        assert_eq!(w.activity(0), "mind_bombard");
        assert_eq!(w.unit_activity(0), "mind_bombard");
        assert!(distance(w.units[0].position, w.units[1].position) < 15.0);
    }

    #[test]
    fn a_regiment_on_its_way_stands_where_it_is_once_the_order_ends() {
        let mut w = shelling(vec![mortar(15.0)]);
        w.organizations[0].control_range = 4.0;
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.5);
        assert!(w.organizations[0].task.bombard.unwrap().moving && w.underway(0));
        w.destroy(1);
        run(&mut w, 1.5);
        assert!(w.organizations[0].task.bombard.is_none());
        let here = w.units[0].position;
        run(&mut w, 3.0);
        assert!(distance(w.units[0].position, here) < 1.0);
        assert!(w.units[0].position[1] < 20.0);
    }

    #[test]
    fn a_regiment_is_in_reach_where_its_own_position_is() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![mortar(21.0)]), soldier(Vec::new())],
            at_war(),
        );
        // Its man 22.4 off, its position further still and then 20 off.
        w.units[1].position = [0.0, 30.0];
        w.organizations[1].banner.at = [0.0, 35.0];
        assert!(!w.bombards_from_here(0, ENEMY));
        w.organizations[1].banner.at = [10.0, 30.0];
        assert!(w.bombards_from_here(0, ENEMY));
    }

    #[test]
    fn a_regiment_that_gets_there_with_none_in_reach_gives_up() {
        let mut w = shelling(vec![mortar(10.0)]);
        // A wall right across the map, from y 22 to 24, short of its reach.
        for x in 0..w.pathing.side as i32 {
            w.pathing.set_blocked(tgmap::Tile::new(x, 11));
        }
        w.organizations[0].control_range = 4.0;
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.0);
        assert!(w.organizations[0].task.bombarding);
        run(&mut w, 15.0);
        assert!(!w.organizations[0].task.bombarding);
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn a_regiment_with_no_route_gives_up_for_good_without_word() {
        // A lone mortarman with a channel right across the map between him
        // and the enemy.
        let mut w = shelling(vec![mortar(10.0)]);
        for x in 0..w.pathing.side as i32 {
            w.pathing.set(tgmap::Tile::new(x, 12), tgmap::Domain::Naval);
        }
        w.rules.terrain_rules.areas = true;
        w.organizations[0].control_range = 4.0;
        w.notices.clear();
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.5);
        assert!(w.organizations[0].task.bombard.is_none());
        assert!(
            w.notices
                .iter()
                .all(|n| !matches!(n, Notice::BombardTargetLost { .. }))
        );
        // Nothing tries again once there's a way.
        for x in 0..w.pathing.side as i32 {
            w.pathing.set(tgmap::Tile::new(x, 12), tgmap::Domain::Land);
        }
        run(&mut w, 3.0);
        assert!(!w.units[0].moving());
        assert!(near(w.units[0].position, [10.0, 10.0]));
    }

    #[test]
    fn a_regiment_brought_short_gives_up_only_once_five_seconds_have_passed() {
        // A wall right across the map just ahead, so it's stopped short at
        // once and tries again and again.
        let mut w = shelling(vec![mortar(10.0)]);
        let open = w.pathing.clone();
        for x in 0..w.pathing.side as i32 {
            w.pathing.set_blocked(tgmap::Tile::new(x, 6));
        }
        w.organizations[0].control_range = 4.0;
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 4.5);
        assert!(w.organizations[0].task.bombarding);
        assert!(w.organizations[0].tries >= 3);
        run(&mut w, 2.0);
        assert!(w.organizations[0].task.bombard.is_none());
        // Over for good, once the way's open too.
        w.pathing = open;
        let at = w.units[0].position;
        run(&mut w, 3.0);
        assert!(near(w.units[0].position, at));
    }

    #[test]
    fn a_regiment_re_aimed_tries_afresh_but_its_time_runs_from_setting_off() {
        // Closed in where it stands, so it tries again and again, and given
        // longer than its tries take before it may give up.
        let mut w = shelling(vec![mortar(10.0)]);
        for x in 3..=7 {
            for y in 3..=7 {
                if (x, y) != (5, 5) {
                    w.pathing.set_blocked(tgmap::Tile::new(x, y));
                }
            }
        }
        w.rules.move_fail_seconds = 8.0;
        w.organizations[0].control_range = 4.0;
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 6.0);
        assert!(w.organizations[0].tries >= 3);
        // Off to the side, far enough for it to turn after it.
        w.units[1].position = [25.0, 35.0];
        put_organization(&mut w, 1, [25.0, 35.0]);
        run(&mut w, 2.5);
        // Past its time, but it's not tried three times since.
        assert!(w.organizations[0].task.bombard.is_some_and(|b| b.moving));
        run(&mut w, 3.0);
        assert!(w.organizations[0].task.bombard.is_none());
    }

    #[test]
    fn a_regiment_on_the_move_shells_whats_in_reach_from_the_step_its_ordered() {
        // Wherever in its second the order comes.
        for ticks in 8..24 {
            let mut w = shelling(vec![mortar(40.0)]);
            let mut second = w.units[0].clone();
            (second.id, second.position) = (77, [13.0, 6.0]);
            w.units.push(second);
            let u = w.units.len() - 1;
            w.organizations[0].units.push(u);
            for f in &mut w.organizations[0].formations {
                f.offsets.push([3.0, -4.0]);
            }
            move_to(&mut w, 1, 0, [30.0, 10.0]);
            for _ in 0..ticks {
                w.tick();
            }
            assert!(w.units[0].moving() && w.units[u].moving());
            w.apply(1, bombard(ENEMY)).unwrap();
            for t in 0..4 {
                w.tick();
                let told = [0, u].map(|u| w.units[u].shelling.is_some());
                assert_eq!(told, [true; 2], "ordered after {ticks}, {t} on");
            }
        }
    }

    #[test]
    fn a_re_aim_before_the_regiment_has_a_route_keeps_its_time() {
        let mut w = shelling(vec![mortar(10.0)]);
        w.apply(1, bombard(ENEMY)).unwrap();
        let set_off = w.time;
        w.order_bombarders(0);
        assert!(
            w.organizations[0].task.pending.is_some(),
            "planned at its look"
        );
        w.time += 5.0 * crate::TICK;
        w.plan_pending();
        assert_eq!(
            w.organizations[0].sent, set_off,
            "its time runs from the order"
        );
        // Its route given up while its members are still on their way, and
        // the target off to the side: each re-aim waits for its look.
        w.drop_route(0);
        for (x, later) in [(25.0, 30.0 * crate::TICK), (-5.0, 60.0 * crate::TICK)] {
            w.time += later;
            w.units[1].position = [x, 35.0];
            put_organization(&mut w, 1, [x, 35.0]);
            w.order_bombarders(0);
            let pending = w.organizations[0].task.pending;
            assert_eq!(pending.map(|p| p.to), Some([x, 35.0]));
        }
        w.plan_pending();
        assert_eq!(w.organizations[0].sent, set_off);
        assert_eq!(w.organizations[0].tries, 1, "though its tries start over");
    }

    #[test]
    fn shelling_a_place_hits_what_stands_there() {
        let mut w = shelling(vec![mortar(30.0)]);
        w.apply(1, bombard(Shelled::Place([10.0, 34.0]))).unwrap();
        run(&mut w, 1.0);
        assert!(w.units[1].health < 100.0);
        // It never ends by itself.
        w.units[1].position = [30.0, 35.0];
        run(&mut w, 5.0);
        assert!(w.organizations[0].task.bombarding);
    }

    #[test]
    fn shelling_a_place_ends_once_none_can() {
        let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
        w.apply(1, bombard(Shelled::Place([10.0, 34.0]))).unwrap();
        run(&mut w, 1.0);
        w.units[0].die(w.time);
        run(&mut w, 1.5);
        assert!(w.organizations[0].task.bombard.is_none());
        assert!(!w.units[1].moving());
    }

    #[test]
    fn shelling_a_place_ends_once_its_inside_every_least_range() {
        // 20 off, beyond its reach of 15: too far still counts as able, as
        // it can drive closer.
        let mut w = shelling(vec![Weapon {
            min_range: 10.0,
            ..mortar(15.0)
        }]);
        w.apply(1, bombard(Shelled::Place([10.0, 30.0]))).unwrap();
        run(&mut w, 1.5);
        assert!(w.organizations[0].task.bombarding);
        assert!(w.units[0].position[1] > 10.5);
        w.units[0].position = [10.0, 25.0];
        run(&mut w, 1.5);
        assert!(w.organizations[0].task.bombard.is_none());
    }

    #[test]
    fn a_member_with_no_way_to_its_target_leaves_the_rest_shelling() {
        // The rifleman's place holds a mortar too short to reach, with a
        // channel right across the map between him and the enemy.
        let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
        w.units[1].fighter_mut().weapons = vec![mortar(5.0)];
        for x in 0..w.pathing.side as i32 {
            w.pathing.set(tgmap::Tile::new(x, 12), tgmap::Domain::Naval);
        }
        w.rules.terrain_rules.areas = true;
        assert!(w.no_route(1, [10.0, 35.0]));
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 3.0);
        assert!(w.organizations[0].task.bombarding);
        assert!(w.units[2].health < 100.0);
        assert!(!w.units[1].moving());
        // It tries again each second the order lasts, so sets off once
        // there's a way.
        for x in 0..w.pathing.side as i32 {
            w.pathing.set(tgmap::Tile::new(x, 12), tgmap::Domain::Land);
        }
        run_until(&mut w, 1.1, |w| w.units[1].moving());
        assert!(w.units[1].moving());
    }

    /// As [`shelling_with_rifleman`], the rifleman's place holding a
    /// mortar too short to reach the enemy, the mortarman's reaching it.
    fn shelling_with_short_mortar() -> World {
        let mut w = shelling_with_rifleman(vec![mortar(30.0)]);
        w.units[1].fighter_mut().weapons = vec![mortar(5.0)];
        w
    }

    /// Moves player 2's man, and his regiment, to `at`.
    fn shift_enemy(w: &mut World, at: [f32; 2]) {
        let unit = &mut w.units[2];
        (unit.position, unit.previous) = (at, at);
        put_organization(w, 1, at);
    }

    #[test]
    fn members_out_of_reach_drive_to_where_the_thing_stands_each_second() {
        let mut w = shelling_with_short_mortar();
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.5);
        assert_eq!(w.units[1].course.path.last(), Some(&[10.0, 35.0]));
        // Still in the mortarman's reach, but somewhere else.
        shift_enemy(&mut w, [22.0, 35.0]);
        run(&mut w, 1.1);
        assert_eq!(w.units[1].course.path.last(), Some(&[22.0, 35.0]));
    }

    #[test]
    fn a_member_at_its_spot_still_out_of_reach_is_sent_on_a_second_later() {
        let mut w = shelling_with_short_mortar();
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.5);
        // There, but the thing has moved on.
        let unit = &mut w.units[1];
        (unit.position, unit.previous) = ([10.0, 35.0], [10.0, 35.0]);
        unit.halt();
        shift_enemy(&mut w, [22.0, 35.0]);
        run(&mut w, 1.1);
        assert_eq!(w.units[1].course.path.last(), Some(&[22.0, 35.0]));
    }

    #[test]
    fn the_order_ends_with_its_target_or_another_order() {
        let mut w = shelling(vec![mortar(30.0)]);
        w.apply(1, bombard(ENEMY)).unwrap();
        w.units[1].health = 1.0;
        run(&mut w, 3.0);
        assert!(!w.units[1].alive());
        assert!(w.organizations[0].task.bombard.is_none());
        assert!(!w.organizations[0].task.bombarding);

        let mut w = shelling(vec![mortar(30.0)]);
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 0.5);
        let stop = Command::Stop { organization: 0 };
        w.apply(1, stop).unwrap();
        assert!(!w.organizations[0].task.bombarding);
        assert!(w.units[0].shelling.is_none());
    }

    #[test]
    fn an_order_that_sends_nobody_anywhere_still_ends_their_shelling() {
        let mut w = shelling(vec![mortar(30.0)]);
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 0.5);
        assert!(w.units[0].shelling.is_some());
        // Engaged, a stop sends nobody to their places.
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        w.apply(1, Command::Stop { organization: 0 }).unwrap();
        assert!(w.units[0].shelling.is_none());
    }

    #[test]
    fn a_target_that_moves_lost_in_fog_ends_the_order_with_word() {
        let mut w = shelling(vec![mortar(30.0)]);
        w.rules.sights.insert(
            Id::from("squad"),
            tgdata::Sight {
                range: 40.0,
                remote: 0.0,
            },
        );
        w.set_fog(FogSetting::Full);
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.0);
        assert!(w.organizations[0].task.bombarding);
        w.rules.sights.insert(
            Id::from("squad"),
            tgdata::Sight {
                range: 5.0,
                remote: 0.0,
            },
        );
        w.notices.clear();
        run(&mut w, 1.5);
        assert!(!w.organizations[0].task.bombarding);
        let lost = Notice::BombardTargetLost {
            player: 1,
            organization: 0,
        };
        assert_eq!(w.notices, vec![lost]);
    }

    #[test]
    fn a_building_out_of_sight_is_shelled_where_it_stood() {
        let w = shelling(vec![mortar(40.0)]);
        let mut w = with_buildings(w, &[building(9, 2, [30.0, 30.0])]);
        w.rules.sights.insert(
            Id::from("squad"),
            tgdata::Sight {
                range: 5.0,
                remote: 0.0,
            },
        );
        w.set_fog(FogSetting::Full);
        let house = Shelled::Thing(Piece::Building(0));
        // A thing in fog is taken.
        w.apply(1, bombard(house)).unwrap();
        run(&mut w, 1.0);
        assert!(w.organizations[0].task.bombarding);
        let shelling = w.units[0].shelling.unwrap();
        assert_eq!(shelling.target, Shelled::Place([30.0, 30.0]));
        assert!(w.buildings[0].health < w.buildings[0].fighter.health);
    }

    #[test]
    fn a_regiment_gone_without_dying_is_shelled_where_it_was_till_seen() {
        let mut w = shelling(vec![mortar(30.0)]);
        let sight = |w: &mut World, range| {
            let sight = tgdata::Sight { range, remote: 0.0 };
            w.rules.sights.insert(Id::from("squad"), sight);
        };
        sight(&mut w, 40.0);
        w.set_fog(FogSetting::Full);
        w.apply(1, bombard(ENEMY)).unwrap();
        run(&mut w, 1.0);
        assert!(w.organizations[0].task.bombarding);
        // It disbands as its spot goes out of sight.
        sight(&mut w, 5.0);
        w.tick();
        w.units[1].left = Some(Left::Disbanded(w.time));
        run(&mut w, 1.5);
        assert!(w.organizations[0].task.bombarding);
        assert_eq!(
            w.units[0].shelling.map(|s| s.target),
            Some(Shelled::Place([10.0, 35.0]))
        );
        // Once the spot's seen, the order's over.
        sight(&mut w, 40.0);
        run(&mut w, 1.5);
        assert!(!w.organizations[0].task.bombarding);
    }
}
