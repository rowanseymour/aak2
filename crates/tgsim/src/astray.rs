//! A regiment's units given orders of their own, out of formation, and
//! how they give them up and go back to their regiments:
//! [triggers](../../../docs/spec/triggers.toml#who-takes-order), and members
//! that stray from their regiments:
//! [movement](../../../docs/spec/movement.toml#with-regiment).

use tgmap::Zone;

use crate::delivery::spot;
use crate::summons::rings_round;
use crate::{ARRIVAL_REACH, Bombardment, Order, Target, World, bounding_radius, within};

/// The most rings of spots round its place a member set down by it is
/// looked for room in, and how many there are for a regiment whose
/// control range is `reach` and a member whose blocking shape reaches
/// `radius` ([movement#stray-teleport-spot]).
///
/// [movement#stray-teleport-spot]: ../../../docs/spec/movement.toml
const JUMP_RINGS: f32 = 20.0;

fn jump_rings(reach: f32, radius: f32) -> u32 {
    let tile = tgmap::pathing::CELL_SIZE;
    let apart = match radius {
        r if r < tile / 4.0 => tile / 4.0,
        r if r > tile => r / 2.0,
        r => r,
    };
    (reach / apart).floor().clamp(1.0, JUMP_RINGS) as u32
}

/// A move of its own that a regiment's member was ordered on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Astray {
    /// Where it was sent.
    pub(crate) to: [f32; 2],
    /// The share of its top speed it goes at.
    pub(crate) pace: f32,
}

crate::hash::digest!(Astray { to, pace });

/// An order other than a move that a regiment's member carries out on its
/// own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Errand {
    /// Going after this very thing, however far that takes it.
    Attack(Target),
    /// Fighting as if its regiment were engaged.
    Fight,
    /// Shelling as this order has it, its [`Unit::shelling`](crate::Unit)
    /// what it shells now.
    Bombard(Bombardment),
    /// Going back to its regiment, out of formation and fighting nothing,
    /// to stand once it's with it again.
    Rejoin,
}

crate::hash::digest_enum!(Errand { Attack(t), Fight, Bombard(b), Rejoin });

impl World {
    /// Sends the unit at `u`, a regiment's member, to `to` on its own, out
    /// of formation, at `pace` of its top speed, or all of it for 0.
    /// Whether it set off: what's dead, in the air or finds no route
    /// doesn't.
    pub(crate) fn send_astray(&mut self, u: usize, to: [f32; 2], pace: f32) -> bool {
        let unit = &self.units[u];
        if !unit.alive() || unit.in_air() || unit.speed_max <= 0.0 {
            return false;
        }
        // Sent where it nearly is already, it has to get right there.
        let exact = within(unit.position, to, ARRIVAL_REACH);
        let there = within(unit.position, to, crate::EXACT_REACH);
        let route = match there {
            true => None,
            false => match self.plan(u, to, exact, true) {
                Some(route) => Some(route),
                None => return false,
            },
        };
        let unit = &mut self.units[u];
        match route {
            Some(route) => unit.take_route(route, to, exact),
            None => unit.halt(),
        }
        // A move is a new order, ending any other it had of its own.
        (unit.errand, unit.closing, unit.target, unit.shelling) = (None, None, None, None);
        let pace = match pace > 0.0 && pace < 1.0 {
            true => pace,
            false => 1.0,
        };
        unit.astray = Some(Astray { to, pace });
        true
    }

    /// Drops the moves of their own of those no longer in a regiment.
    pub(crate) fn keep_astray(&mut self) {
        for u in 0..self.units.len() {
            if self.units[u].astray.is_some()
                && (!self.units[u].alive() || self.lone(self.units[u].organization))
            {
                self.units[u].astray = None;
            }
        }
    }

    /// Has each regiment's member, about once a second, look at whether
    /// it's strayed from its regiment. One on a move gives it up and goes
    /// back once it's been away from its regiment for
    /// [`Rules::reattach_seconds`](crate::Rules) of it, unless the move
    /// ends inside the zone of a regiment that isn't running or routing;
    /// one resting away from it goes back at its next look, every 2
    /// seconds. Nothing calls back one busy with something other than a
    /// move, nor the leader, where its regiment is.
    pub(crate) fn keep_with_regiments(&mut self) {
        self.take_up_returned();
        self.jump_back_strays();
        let (now, step, reattach) = (self.time, self.step(), self.rules.reattach_seconds);
        for u in 0..self.units.len() {
            if !self.on_beat(u) || !self.may_stray(u) || self.busy_elsewhere(u) {
                continue;
            }
            let r = self.units[u].organization;
            let zone = self.regiment_zone(r);
            let unit = &self.units[u];
            let with = zone.holds(unit.position);
            let Some(goal) = unit.course.goal else {
                if !with && crate::staggered(now, step, u, 2.0 * crate::BEAT) {
                    self.go_back(u);
                }
                continue;
            };
            let organization = &self.organizations[r];
            let held = !organization.routing() && organization.order != Order::Run;
            if with || held && zone.holds(goal) {
                self.units[u].kept_up = Some(now);
            } else if unit.kept_up.is_some_and(|t| now - t >= reattach) {
                self.go_back(u);
            }
        }
    }

    /// Has each regiment's member, once a second, count how long it's
    /// been away from its regiment with nothing to do or going back, and
    /// once that's [`Rules::teleport_seconds`](crate::Rules) tries to set
    /// it down by its place, counting afresh after
    /// ([movement#stray-teleport-count]).
    ///
    /// [movement#stray-teleport-count]: ../../../docs/spec/movement.toml
    fn jump_back_strays(&mut self) {
        let soon = self.time + crate::TICK / 100.0;
        for u in 0..self.units.len() {
            if !self.on_beat(u) {
                continue;
            }
            if !self.counts_as_away(u) {
                self.units[u].jump_due = None;
                continue;
            }
            match self.units[u].jump_due {
                None => self.units[u].jump_due = Some(self.time + self.rules.teleport_seconds),
                Some(due) if due <= soon => {
                    self.units[u].jump_due = None;
                    self.jump_back(u);
                }
                Some(_) => {}
            }
        }
    }

    /// Whether the unit at `u` is a regiment's member away from it with
    /// nothing to do, or going back to it.
    fn counts_as_away(&self, u: usize) -> bool {
        let unit = &self.units[u];
        let idle = match unit.errand {
            Some(Errand::Rejoin) => true,
            Some(_) => false,
            None => unit.course.goal.is_none() && unit.astray.is_none(),
        };
        let fighting = unit.target.is_some() || unit.closing.is_some() || unit.shelling.is_some();
        idle && !fighting && self.may_stray(u) && !self.with_regiment(u)
    }

    /// Sets the unit at `u` down, as it faces, at the first spot with
    /// room for it among its place in its regiment's formation and the
    /// rings round that, inside the regiment's zone; with none it stays
    /// where it is ([movement#stray-teleport], [movement#stray-teleport-spot]).
    /// What it was doing goes on ([movement#stray-teleport-after]).
    ///
    /// [movement#stray-teleport]: ../../../docs/spec/movement.toml
    /// [movement#stray-teleport-spot]: ../../../docs/spec/movement.toml
    /// [movement#stray-teleport-after]: ../../../docs/spec/movement.toml
    fn jump_back(&mut self, u: usize) {
        let unit = &self.units[u];
        let r = unit.organization;
        let Some(place) = self.formation_place(r, u) else {
            return;
        };
        let reach = self.organizations[r].control(&self.rules.guard_rules);
        let rings = jump_rings(reach, unit.shape.map_or(0.0, bounding_radius));
        let (facing, shape, domain) = (unit.facing, unit.shape, unit.domain);
        let (zone, blocking) = (self.regiment_zone(r), self.blocking());
        let spots = rings_round(place, facing, reach / rings as f32, rings);
        let free = std::iter::once(place).chain(spots).find(|&p| {
            let there = spot(p, facing, shape);
            zone.holds(p) && self.pathing.room_for(&there, domain, &blocking)
        });
        let Some(to) = free else {
            return;
        };
        let unit = &mut self.units[u];
        (unit.position, unit.previous, unit.stepped_from) = (to, to, None);
        // One going back is listed for its regiment to take up at its
        // next look; one resting is back now.
        if self.units[u].errand.is_none() && self.with_regiment(u) {
            self.units[u].came_back = true;
        }
    }

    /// Whether the unit at `u` is a regiment's member that can stray from
    /// it: alive, on the ground, able to move, not its leader, and not
    /// still to join it. A regiment with no zone cuts none off.
    fn may_stray(&self, u: usize) -> bool {
        let unit = &self.units[u];
        let r = unit.organization;
        self.organizations[r].control(&self.rules.guard_rules) > 0.0
            && unit.alive()
            && !unit.in_air()
            && unit.descent.is_none()
            && unit.speed_max > 0.0
            && !unit.awaited
            && unit.walked_out_of.is_none()
            && !self.lone(r)
            && self.pacer_unit(r) != Some(u)
    }

    /// Whether what the unit at `u` is doing is something other than a
    /// move, though it may walk it somewhere: fighting, bombarding,
    /// repairing, building or unpacking, for its regiment or on its own.
    /// Its regiment's approach to what it's to bombard is a move.
    pub(crate) fn busy_elsewhere(&self, u: usize) -> bool {
        let unit = &self.units[u];
        let r = unit.organization;
        let bombard = self.organizations[r].task.bombard;
        let regiment = match self.carrying_out(r) {
            "mind_bombard" => bombard.is_none_or(|b| !b.moving),
            "mind_engaged" | "mind_building" | "mind_repairing" | "mind_unpacking" => true,
            _ => false,
        };
        regiment || unit.errand.is_some() || unit.shelling.is_some() || unit.closing.is_some()
    }

    /// Whether the organization at `r` is on the move: it's somewhere to
    /// get to, or its leader is driving.
    pub(crate) fn regiment_moving(&self, r: usize) -> bool {
        self.organizations[r].route_end.is_some()
            || self.pacer_unit(r).is_some_and(|l| self.units[l].moving())
    }

    /// The control zone of the organization at `r`, round its own
    /// position.
    pub(crate) fn regiment_zone(&self, r: usize) -> Zone {
        let organization = &self.organizations[r];
        let reach = organization.control(&self.rules.guard_rules);
        self.pathing.zone(organization.banner.at, reach)
    }

    /// Whether the unit at `u` is with its regiment: its leader, or inside
    /// its control zone.
    pub(crate) fn with_regiment(&self, u: usize) -> bool {
        let r = self.units[u].organization;
        self.pacer_unit(r) == Some(u) || self.regiment_zone(r).holds(self.units[u].position)
    }

    /// Sends the unit at `u`, a regiment's member, after `t` on its own,
    /// however far that takes it. Whether it took the order: one with no
    /// weapon for `t`, or that `t` isn't an enemy of, doesn't.
    pub(crate) fn attack_alone(&mut self, u: usize, t: Target) -> bool {
        let r = self.units[u].organization;
        let s = Target::Unit(u);
        let armed = self.wielded(u).any(|w| self.can_target(s, w, t));
        if !armed || self.fighter(t).is_none() || !self.hostile(r, self.piece(t)) {
            return false;
        }
        let unit = &mut self.units[u];
        (unit.astray, unit.errand) = (None, Some(Errand::Attack(t)));
        (unit.target, unit.closing, unit.shelling) = (Some(t), None, None);
        unit.short = None;
        // Only leaving its regiment from here on counts towards being taken
        // back.
        unit.with = None;
        true
    }

    /// Has the unit at `u`, a regiment's member, fight on its own as if
    /// its regiment were engaged, from its place in the formation. Whether
    /// it took the order: one that can't move doesn't.
    pub(crate) fn fight_alone(&mut self, u: usize) -> bool {
        if self.units[u].speed_max <= 0.0 {
            return false;
        }
        let unit = &mut self.units[u];
        (unit.astray, unit.errand) = (None, Some(Errand::Fight));
        (unit.target, unit.closing, unit.shelling) = (None, None, None);
        unit.with = None;
        self.send_to_place(u);
        true
    }

    /// Sends the unit at `u` to its place in its regiment's formation.
    fn send_to_place(&mut self, u: usize) {
        let r = self.units[u].organization;
        if let Some(place) = self.formation_place(r, u) {
            let facing = self.organizations[r].facing;
            let exact = false;
            self.take_place(u, place, facing, exact);
        }
    }

    /// Ends the unit at `u`'s own order: with its regiment it stands where
    /// it is; away from it it heads back.
    pub(crate) fn end_errand(&mut self, u: usize) {
        let with = self.with_regiment(u);
        let unit = &mut self.units[u];
        (unit.errand, unit.closing, unit.shelling) = (None, None, None);
        unit.halt();
        if !with {
            self.go_back(u);
        }
    }

    /// Has the unit at `u` go back to its regiment: it drops whatever it
    /// was doing and heads alone for the regiment's position, fighting
    /// nothing on the way, until it's with it again.
    pub(crate) fn go_back(&mut self, u: usize) {
        let unit = &mut self.units[u];
        unit.astray = None;
        (unit.errand, unit.closing, unit.shelling) = (Some(Errand::Rejoin), None, None);
        (unit.target, unit.handed) = (None, None);
        // Back with a moving regiment, it's handed a copy of its route.
        unit.with = Some(false);
        unit.halt();
        self.head_back(u);
    }

    /// Sends the unit at `u` towards its regiment's own position. One
    /// that finds no way stands, to try again at its next look.
    fn head_back(&mut self, u: usize) {
        let r = self.units[u].organization;
        let to = self.organizations[r].banner.at;
        match self.plan(u, to, true, true) {
            Some(route) => self.units[u].take_route(route, to, true),
            None => self.units[u].halt(),
        }
    }

    /// Has the unit at `u`, back with its regiment, stand where it is for
    /// its regiment to take up: a resting one sends it to its place, while
    /// a moving one hands it its route and an engaged one its target.
    pub(crate) fn back_with_regiment(&mut self, u: usize) {
        let unit = &mut self.units[u];
        (unit.errand, unit.came_back) = (None, true);
        unit.halt();
    }

    /// Has each regiment resting or at its guard post, at its look every 2
    /// seconds, send the members that have come back to it since its last
    /// to their places. One that never left stays where it is, and one
    /// that came back to a regiment standing at its work waits for it to
    /// rest or move.
    fn take_up_returned(&mut self) {
        let (now, step) = (self.time, self.step());
        for r in 0..self.organizations.len() {
            let still = matches!(self.carrying_out(r), "mind_resting" | "mind_guarding");
            let resting = still && !self.regiment_moving(r);
            if !resting || self.lone(r) || !crate::staggered(now, step, r, 2.0 * crate::BEAT) {
                continue;
            }
            for u in self.organizations[r].units.clone() {
                let unit = &self.units[u];
                if unit.came_back && unit.alive() && unit.errand.is_none() && unit.astray.is_none()
                {
                    self.units[u].came_back = false;
                    self.send_to_place(u);
                }
            }
        }
    }

    /// Calls off what the members of the organization at `r` were ordered
    /// alone, other than moves, which its own next move replaces.
    pub(crate) fn call_back(&mut self, r: usize) {
        for &u in &self.organizations[r].units {
            let unit = &mut self.units[u];
            if unit.errand.take().is_some() {
                (unit.closing, unit.shelling, unit.target) = (None, None, None);
            }
        }
    }

    /// Has each regiment's member on an order of its own carry on with it
    /// or give it up: one after a thing gives it up once the thing's gone
    /// or no longer an enemy, or joins its regiment's fight; one heading
    /// back stands once it's back with it.
    pub(crate) fn keep_errands(&mut self) {
        for u in 0..self.units.len() {
            let Some(errand) = self.units[u].errand else {
                continue;
            };
            let r = self.units[u].organization;
            if !self.units[u].alive() || self.lone(r) {
                self.units[u].errand = None;
                continue;
            }
            let engaged = !self.organizations[r].engaged.is_empty();
            match errand {
                Errand::Attack(t) => {
                    if self.fighter(t).is_none() || !self.hostile(r, self.piece(t)) {
                        self.end_errand(u);
                    } else if engaged && self.on_beat(u) {
                        // Drawn into its regiment's fight, as any member not
                        // fighting for it is.
                        self.units[u].errand = None;
                    }
                }
                Errand::Rejoin => {
                    let unit = &self.units[u];
                    if unit.course.goal.is_none() {
                        // Stopped short, it looks again where it is.
                        match self.with_regiment(u) {
                            true => self.back_with_regiment(u),
                            false if self.on_beat(u) => self.head_back(u),
                            false => {}
                        }
                    } else if self.on_beat(u) && self.regiment_left(u) {
                        self.head_back(u);
                    }
                }
                Errand::Fight | Errand::Bombard(_) => {}
            }
        }
    }

    /// Whether the regiment of the unit at `u`, going back to it, has moved
    /// off from where the unit is headed by more than about 0.38 of the way
    /// there, as a unit moving to another thing plans again.
    fn regiment_left(&self, u: usize) -> bool {
        let unit = &self.units[u];
        let at = self.organizations[unit.organization].banner.at;
        let Some(goal) = unit.course.goal else {
            return false;
        };
        let drift = crate::displacement(goal, at);
        let way = crate::displacement(unit.position, at);
        let squared = |[x, y]: [f32; 2]| x * x + y * y;
        squared(drift) > crate::PURSUIT_DRIFT * squared(way)
    }
}

#[cfg(test)]
mod tests {
    use tgmap::{Domain, Pathing};

    use super::Errand;
    use crate::testing::*;
    use crate::{Piece, World, distance};

    /// [`world`]'s squad with a control zone 4 across, its member 1
    /// standing well outside it.
    fn strayed() -> World {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.organizations[0].control_range = 4.0;
        w.units[1].position = [11.0, 30.0];
        w
    }

    #[test]
    fn a_member_resting_away_from_its_regiment_goes_back_to_it() {
        let mut w = strayed();
        run(&mut w, 2.0 + 2.0 * crate::TICK);
        assert_eq!(w.units[1].errand, Some(Errand::Rejoin));
        assert_eq!(w.unit_activity(1), "mind_reattaching");
        // It heads for the regiment's position, at its own top speed while
        // the regiment rests.
        assert_eq!(w.units[1].course.goal, Some(w.organizations[0].banner.at));
        run(&mut w, 0.5);
        let speed = w.units[1].speed;
        assert!((speed - 2.0).abs() < 1e-4, "{speed}");
        // Back the moment it's inside the zone.
        run_until(&mut w, 20.0, |w| w.units[1].errand.is_none());
        assert!(w.with_regiment(1));
        assert!(distance(w.units[1].position, w.organizations[0].banner.at) > 1.0);
        // Its resting regiment sends it to its place at its next look.
        run(&mut w, 2.0 + 2.0 * crate::TICK);
        assert_eq!(w.units[1].course.goal, Some([11.0, 10.0]));
    }

    #[test]
    fn a_regiment_at_its_guard_post_sends_a_returned_member_to_its_place() {
        let mut w = strayed();
        w.units[1].position = [11.0, 10.0];
        let guard = crate::Command::Guard {
            organization: 0,
            to: [10.0, 10.0],
            facing: None,
        };
        w.apply(7, guard).unwrap();
        run_until(&mut w, 10.0, |w| w.organizations[0].guarding());
        w.units[1].position = [11.0, 30.0];
        run_until(&mut w, 20.0, |w| w.units[1].errand == Some(Errand::Rejoin));
        run_until(&mut w, 20.0, |w| w.units[1].errand.is_none());
        assert_eq!(w.carrying_out(0), "mind_guarding");
        run(&mut w, 2.0 + 2.0 * crate::TICK);
        let place = w.formation_place(0, 1);
        assert!(place.is_some() && w.units[1].course.goal == place);
    }

    #[test]
    fn a_member_off_its_place_but_never_away_is_left_be() {
        let mut w = strayed();
        w.units[1].position = [11.0, 12.0];
        run(&mut w, 5.0);
        assert!(w.units[1].errand.is_none());
        assert!(w.units[1].course.goal.is_none());
    }

    #[test]
    fn a_member_walking_to_a_place_inside_the_zone_is_never_called_back() {
        let mut w = strayed();
        w.units[1].position = [11.0, 40.0];
        let facing = w.organizations[0].facing;
        w.take_place(1, [11.0, 10.0], facing, true);
        // Away far longer than the count, it keeps on for its place.
        run(&mut w, 6.0);
        assert!(!w.with_regiment(1));
        assert!(w.units[1].errand.is_none());
        assert_eq!(w.units[1].course.goal, Some([11.0, 10.0]));
    }

    #[test]
    fn the_leader_never_strays() {
        let mut w = strayed();
        w.units[1].position = [11.0, 10.0];
        w.units[0].position = [9.0, 30.0];
        run(&mut w, 5.0);
        assert!(w.units[0].errand.is_none());
    }

    #[test]
    fn a_member_going_back_follows_its_regiment_as_it_moves() {
        let mut w = strayed();
        w.units[1].position = [36.0, 10.0];
        run(&mut w, 2.5);
        assert_eq!(w.units[1].errand, Some(Errand::Rejoin));
        move_to(&mut w, 7, 0, [10.0, 35.0]);
        run(&mut w, 4.0);
        // It's turned after where the regiment has got to.
        let goal = w.units[1].course.goal.expect("going back");
        assert!(goal[1] > 12.0, "{goal:?}");
        run_until(&mut w, 30.0, |w| w.units[1].errand.is_none());
        assert!(w.with_regiment(1));
    }

    #[test]
    fn a_member_of_an_engaged_regiment_isnt_called_back() {
        let mut w = strayed();
        w.organizations[0].engaged = vec![Piece::Organization(0)];
        // An engagement with nothing to fight ends, so hold it.
        for _ in 0..crate::testing::steps_in(5.0) {
            w.organizations[0].engaged = vec![Piece::Organization(0)];
            w.tick();
        }
        assert_ne!(w.units[1].errand, Some(Errand::Rejoin));
    }

    #[test]
    fn a_member_going_back_is_handed_no_target() {
        let mut w = strayed();
        w.go_back(1);
        w.organizations[0].engaged = vec![Piece::Organization(0)];
        w.hand_out_target(0, true);
        assert!(w.units[1].handed.is_none());
        assert!(w.units[0].handed.is_some());
        let mut rng = 0;
        assert!(w.decide_attack(1, &mut rng).is_none());
    }

    #[test]
    fn a_member_away_ten_seconds_is_set_down_at_its_place() {
        // `movement#stray-teleport`, `movement#stray-teleport-count`
        let mut w = strayed();
        // Too far to walk back in the time.
        w.units[1].position = [11.0, 70.0];
        run(&mut w, 9.0);
        assert_eq!(w.units[1].errand, Some(Errand::Rejoin));
        assert!(w.units[1].position[1] > 40.0);
        // Resting away and going back are one count.
        let mut facing = w.units[1].facing;
        for _ in 0..40 {
            if w.units[1].position[1] < 40.0 {
                break;
            }
            facing = w.units[1].facing;
            w.tick();
        }
        assert!(distance(w.units[1].position, [11.0, 10.0]) < 0.2);
        assert!(distance(w.units[1].facing, facing) < 0.1);
        // Going back ends at its next look, now it's with its regiment.
        run_until(&mut w, 5.0, |w| w.units[1].errand.is_none());
        assert!(w.with_regiment(1), "{:?}", w.units[1].position);
    }

    #[test]
    fn a_member_set_down_takes_the_first_free_spot_round_its_place() {
        // `movement#stray-teleport-spot`
        let mut w = strayed();
        w.units[1].position = [11.0, 70.0];
        // A rock over its place.
        w.scenery.push(tgmap::Obstacle {
            position: [11.0, 10.0],
            facing: [0.0, 1.0],
            shape: tgdata::Shape::Circle { radius: 0.4 },
            soft: tgdata::Shape::Circle { radius: 0.4 },
        });
        run(&mut w, 11.0 + 2.0 * crate::TICK);
        let at = w.units[1].position;
        assert_ne!(at, [11.0, 10.0]);
        assert!(w.regiment_zone(0).holds(at), "{at:?}");
        assert!(distance(at, [11.0, 10.0]) <= 4.0, "{at:?}");
    }

    #[test]
    fn a_resting_member_set_down_is_listed_for_its_regiment_to_take_up() {
        // `movement#stray-teleport-after`
        let mut w = strayed();
        w.jump_back(1);
        assert!(w.with_regiment(1));
        assert_eq!(w.units[1].errand, None);
        assert!(w.units[1].came_back);
    }

    #[test]
    fn a_member_on_a_move_of_its_own_isnt_set_down() {
        // `movement#stray-teleport-count`
        let mut w = strayed();
        w.units[1].position = [11.0, 70.0];
        run(&mut w, 5.0);
        // Busy with something else at a check, it loses its count.
        assert!(w.send_astray(1, [11.0, 72.0], 0.0));
        run(&mut w, 1.0 + 2.0 * crate::TICK);
        assert_eq!(w.units[1].jump_due, None);
    }

    #[test]
    fn rings_round_a_place_are_spaced_by_the_members_size() {
        // `movement#stray-teleport-spot`
        assert_eq!(super::jump_rings(18.0, 0.5), 20);
        assert_eq!(super::jump_rings(6.0, 0.5), 12);
        assert_eq!(super::jump_rings(6.0, 0.1), 12);
        assert_eq!(super::jump_rings(6.0, 3.0), 4);
        assert_eq!(super::jump_rings(0.2, 0.5), 1);
    }
}
