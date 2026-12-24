//! Organizations keeping a post, at a place or beside what they guard.

use tgdata::AirJob;

use crate::bombard::Ended;
use crate::{Guard, Order, Organization, Piece, Shelled, Step, Target, World, distance, heading};

/// Seconds a guard stands before trying again for an intruder it found no
/// way to.
const RETRY: f32 = 0.6;

impl World {
    /// Has an organization guard `of` from `post`, leaving any fight it's in
    /// to set off there.
    pub(crate) fn post(
        &mut self,
        organization: usize,
        of: Option<Piece>,
        post: [f32; 2],
        facing: Option<[f32; 2]>,
    ) {
        let from = of.map_or(post, |of| self.middle(of));
        // It leaves any fight as a move does.
        self.leave_fight(organization);
        let r = &mut self.organizations[organization];
        r.take_order(Order::Move);
        r.task.guard = Some(Guard {
            of,
            post,
            facing,
            from,
            step: Step::Unsent,
            unreachable: None,
        });
        self.go_to_post(organization);
    }

    /// The post of an organization guarding `piece`, and the way it faces
    /// there: off the piece's edge by half the organization's control range, on
    /// the side the organization is, facing away.
    pub(crate) fn beside(&self, organization: usize, piece: Piece) -> ([f32; 2], [f32; 2]) {
        let r = &self.organizations[organization];
        let here = self.centre(organization);
        let there = self.middle(piece);
        let away = heading(there, here).unwrap_or(r.facing);
        (self.post_beside(organization, piece, away), away)
    }

    /// The point `away` from `piece` that an organization guarding it rests at,
    /// kept on the map.
    fn post_beside(&self, organization: usize, piece: Piece, away: [f32; 2]) -> [f32; 2] {
        let radius = match piece {
            Piece::Organization(o) => {
                let template = &self.organizations[o].template;
                let soft = self.triggers.organization_soft.get(template);
                soft.map_or(0.0, |&s| crate::geometry::bounding_radius(s))
            }
            Piece::Building(b) => self.buildings[b].radius(),
        };
        let off = radius + self.organizations[organization].control_range / 2.0;
        crate::onto_map(
            crate::ahead(self.middle(piece), away, off),
            self.pathing.size(),
        )
    }

    /// Where something an organization can engage or guard is.
    pub(crate) fn middle(&self, piece: Piece) -> [f32; 2] {
        match piece {
            Piece::Organization(e) => self.centre(e),
            Piece::Building(b) => self.buildings[b].position,
        }
    }

    /// Has each organization keeping a guard that isn't engaged go after the
    /// nearest intruder, or stand while that's one it can't attack or is
    /// waiting to try for again, or else
    /// go to its post, which follows what it guards; the guard ends once
    /// that's gone.
    pub(crate) fn keep_guard(&mut self) {
        // Who's engaged with what, looked up once for all that guard things.
        let escorts = |r: &Organization| r.task.guard.is_some_and(|g| g.of.is_some());
        let engaging: Vec<(usize, Piece)> = match self.organizations.iter().any(escorts) {
            true => (self.organizations.iter().enumerate())
                .flat_map(|(e, r)| r.engaged.iter().map(move |&with| (e, with)))
                .collect(),
            false => Vec::new(),
        };
        for r in 0..self.organizations.len() {
            let Some(guard) = self.organizations[r].task.guard else {
                continue;
            };
            if self.destroyed(r) {
                continue;
            }
            if guard.of.is_some_and(|of| self.left(of)) {
                self.call_off(r);
                self.organizations[r].task.guard = None;
                // On its way to the post or not, it rests where it is.
                if self.organizations[r].engaged.is_empty() && self.underway(r) {
                    self.stand_here(r);
                }
                continue;
            }
            if !self.organizations[r].engaged.is_empty() {
                continue;
            }
            let after = self.going_after(r);
            let waiting = |e| {
                guard
                    .unreachable
                    .is_some_and(|(u, at)| u == e && self.time < at)
            };
            match self.intruder(r, guard, after, &engaging) {
                // Refused the attack, or with no way to it, it neither passes
                // over it for another nor goes back to its post.
                Some(e) if !self.hostile(r, e) || !self.may_target(r, e, None) || waiting(e) => {
                    self.hold_guard(r, after)
                }
                Some(e) if after == Some(e) => {}
                Some(e) => self.go_after(r, e),
                None => {
                    if after.is_some() {
                        self.call_off(r);
                    }
                    self.go_to_post(r);
                }
            }
        }
    }

    /// The intruder an organization keeping a guard is going after: what
    /// it's pursuing or bombarding.
    fn going_after(&self, r: usize) -> Option<Piece> {
        let organization = &self.organizations[r];
        match (organization.order, organization.task.bombard) {
            (Order::Pursue(e), _) => Some(e),
            (_, Some(b)) => match b.target {
                Shelled::Thing(e) => Some(e),
                _ => None,
            },
            _ => None,
        }
    }

    /// Has an organization keeping a guard go after the intruder `e`:
    /// bombarding it if it can shell it, else attacking it.
    fn go_after(&mut self, r: usize, e: Piece) {
        let Some(guard) = self.organizations[r].task.guard else {
            return;
        };
        let guard = Some(Guard {
            step: Step::Unsent,
            ..guard
        });
        let shelled = Shelled::Thing(e);
        if self.could_bombard(r, shelled) {
            self.begin_bombard(r, shelled);
            self.organizations[r].task.guard = guard;
            return;
        }
        if self.organizations[r].task.bombard.is_some() {
            self.end_bombard(r, Ended::Done);
        }
        let organization = &mut self.organizations[r];
        organization.order = Order::Pursue(e);
        organization.task.resume = None;
        organization.task.guard = guard;
        self.chase(r, e, true);
    }

    /// Has an organization keeping a guard stand where it is, calling off
    /// what it was `after`.
    fn hold_guard(&mut self, r: usize, after: Option<Piece>) {
        if after.is_some() {
            self.call_off(r);
        }
        let Some(guard) = &mut self.organizations[r].task.guard else {
            return;
        };
        if !matches!(guard.step, Step::Unsent | Step::Sent) {
            return;
        }
        guard.step = Step::Held;
        if self.underway(r) {
            self.stand_here(r);
        }
    }

    /// Has an organization keeping a guard, which found no way to the
    /// intruder `e`, try for it again in a while.
    pub(crate) fn found_no_way(&mut self, r: usize, e: Piece) {
        let again = self.time + RETRY;
        if let Some(guard) = &mut self.organizations[r].task.guard {
            guard.unreachable = Some((e, again));
        }
    }

    /// Calls off a guard's attack on, or bombardment of, its intruder.
    fn call_off(&mut self, r: usize) {
        if self.organizations[r].task.bombard.is_some() {
            self.end_bombard(r, Ended::Done);
        }
        match self.organizations[r].order {
            Order::Pursue(_) => self.give_up(r),
            _ => {
                if let Some(guard) = &mut self.organizations[r].task.guard {
                    guard.step = Step::Unsent;
                }
            }
        }
    }

    /// Sends a guard with nobody to fight to its post, if it's not been
    /// since it last fought or the post has moved, and has it rest once
    /// it's got as near as it can.
    fn go_to_post(&mut self, r: usize) {
        let Some(mut guard) = self.organizations[r].task.guard else {
            return;
        };
        if guard.step == Step::Held {
            guard.step = Step::Unsent;
        }
        let underway = self.underway(r);
        // Beside a thing, the post is worked out afresh whenever the thing
        // moves, along the line from it to where the guard is now, so the
        // guard trails it.
        if let Some(of) = guard.of {
            let there = self.middle(of);
            if guard.step == Step::Unsent || there != guard.from {
                let (post, facing) = self.beside(r, of);
                if guard.step != Step::Unsent && post != guard.post {
                    (guard.step, guard.unreachable) = (Step::Unsent, None);
                }
                (guard.post, guard.facing, guard.from) = (post, Some(facing), there);
            }
        }
        let before = self.organizations[r].current_formation();
        if guard.step == Step::Unsent {
            guard.step = Step::Sent;
            self.organizations[r].task.guard = Some(guard);
            match guard.facing {
                Some(facing) => self.send(r, guard.post, facing),
                None => self.send_along(r, guard.post),
            }
            return;
        }
        if guard.step == Step::Sent && !underway {
            guard.step = Step::Arrived;
        }
        self.organizations[r].task.guard = Some(guard);
        if self.organizations[r].current_formation() != before {
            self.take_places(r);
        }
    }

    /// The intruder a guard goes after, enemy or not: the nearest of the
    /// intruders what it guards has noticed if it sends out defenders, or
    /// else of the organizations `engaging` it or, with none, of what it's
    /// engaged with first or fires on. The one it's `after` already counts
    /// as nearer, so the guard doesn't flit between two much the same way
    /// off.
    fn intruder(
        &self,
        r: usize,
        guard: Guard,
        after: Option<Piece>,
        engaging: &[(usize, Piece)],
    ) -> Option<Piece> {
        let of = guard.of?;
        let fair = |e: Piece| self.piece_stands(e);
        let base = self.defending_base(of);
        let mut found: Vec<Piece> = match base {
            Some(base) => self.airbase(base).intruders.clone(),
            None => (engaging.iter())
                .filter(|&&(_, with)| with == of)
                .map(|&(e, _)| Piece::Organization(e))
                .collect(),
        };
        found.retain(|&e| fair(e));
        if found.is_empty() && base.is_none() {
            found.extend(match of {
                Piece::Organization(g) => self.organizations[g].engaged.first().copied(),
                Piece::Building(b) => self.buildings[b].target.map(|t| self.piece(t)),
            });
            found.retain(|&e| fair(e));
        }
        let here = self.centre(r);
        let far = |e: Piece| {
            let bias = if after == Some(e) {
                self.rules.guard_rules.bias
            } else {
                0.0
            };
            distance(here, self.middle(e)) - bias
        };
        found.into_iter().min_by(|&a, &b| far(a).total_cmp(&far(b)))
    }

    /// What of `piece` sends out its own defenders, as an airfield or a
    /// carrier does.
    fn defending_base(&self, piece: Piece) -> Option<Target> {
        let defends = |base: Target| {
            (self.airfield(base)).is_some_and(|a| a.group(AirJob::Defensive).is_some())
        };
        self.targets_of(piece).find(|&t| defends(t))
    }
}

#[cfg(test)]
mod tests {

    use crate::testing::*;

    use tgmap::Tile;

    use crate::{
        ARRIVAL_REACH, Command, Order, Piece, Refused, Shelled, State, Target, World, distance,
        within,
    };

    /// A guard of player 1's, an ally's organization for it to guard and an
    /// enemy out of range, 10 apart in a row, the guard noticing nothing
    /// for itself.
    fn escort() -> World {
        escort_of(None)
    }

    /// As [`escort`], the guarded organization's template having `soft` as
    /// its soft shape.
    fn escort_of(soft: Option<tgdata::Shape>) -> World {
        let mut w = battle(
            &[1, 3, 2],
            vec![
                soldier(vec![rifle(6.0, 50.0)]),
                soldier(Vec::new()),
                soldier(vec![rifle(6.0, 1.0)]),
            ],
            at_war(),
        );
        w.organizations[0].control_range = 4.0;
        // The enemy takes on nothing unless told to.
        w.organizations[2].formations[0].aggressive = false;
        if let Some(soft) = soft {
            let template = w.organizations[1].template.clone();
            w.triggers.organization_soft = std::sync::Arc::new([(template, soft)].into());
        }
        let guard = Command::GuardPiece {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, guard).unwrap();
        w
    }

    #[test]
    fn a_guard_dragged_out_faces_that_way_at_its_post() {
        let mut w = skirmish();
        let guard = |facing| Command::Guard {
            organization: 0,
            to: [10.0, 12.0],
            facing,
        };
        w.apply(1, guard(Some([-3.0, 0.0]))).unwrap();
        assert_eq!(
            w.organizations[0].task.guard.unwrap().facing,
            Some([-1.0, 0.0])
        );
        // Given the same post again, it turns to the new facing.
        w.apply(1, guard(Some([0.0, 2.0]))).unwrap();
        assert_eq!(
            w.organizations[0].task.guard.unwrap().facing,
            Some([0.0, 1.0])
        );
    }

    #[test]
    fn a_guard_given_without_a_facing_ends_facing_as_a_move_would() {
        // A wall from y 20 to 22 the route bends round at its east end.
        let facing_after = |command: fn([f32; 2]) -> Command| {
            let mut w = battle(&[1], vec![soldier(Vec::new())], at_war());
            for x in 0..15 {
                w.pathing.set_blocked(Tile::new(x, 10));
            }
            w.apply(1, command([10.0, 30.0])).unwrap();
            run(&mut w, 30.0);
            assert!(within(w.units[0].position, [10.0, 30.0], ARRIVAL_REACH));
            w.units[0].facing
        };
        let guarded = facing_after(|to| Command::Guard {
            organization: 0,
            to,
            facing: None,
        });
        let moved = facing_after(|to| Command::Move {
            organization: 0,
            to,
            facing: None,
        });
        assert!(near(guarded, moved), "{guarded:?} {moved:?}");
        // Not the straight line from where it set off.
        assert!(!near(guarded, [0.0, 1.0]));
    }

    #[test]
    fn guard_orders_given_mid_fight_leave_it_for_the_post() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        let guard = |to| Command::Guard {
            organization: 0,
            to,
            facing: None,
        };
        w.apply(1, guard([10.0, 12.0])).unwrap();
        run(&mut w, 1.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        // The same order again is taken afresh, leaving the enemy behind
        // as a move does.
        w.apply(1, guard([10.0, 12.0])).unwrap();
        assert!(w.organizations[0].engaged.is_empty());
        let left: Vec<_> = (w.organizations[0].left_behind.iter())
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(left, [Target::Unit(1)]);
        assert_eq!(w.organizations[0].task.guard.unwrap().post, [10.0, 12.0]);
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        // Another post, it sets off for at once.
        w.apply(1, guard([4.0, 4.0])).unwrap();
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 2.0);
        assert!(w.organizations[0].engaged.is_empty());
        assert!(w.units[0].position[1] < 11.5);
    }

    #[test]
    fn guard_orders_on_a_thing_given_mid_fight_leave_it_for_the_post() {
        let mut w = escort();
        run(&mut w, 5.0);
        engage(&mut w, 0, vec![Piece::Organization(2)]);
        let guard = Command::GuardPiece {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, guard).unwrap();
        assert!(w.organizations[0].engaged.is_empty());
        assert!(w.organizations[0].task.guard.is_some());
    }

    #[test]
    fn guards_rest_at_their_post_ready_to_fight_and_come_back_after() {
        let mut w = skirmish();
        // Unarmed, so it never fires on them to draw them in.
        w.units[1].fighter = Some(soldier(Vec::new()));
        let guard = Command::Guard {
            organization: 0,
            to: [10.0, 12.0],
            facing: None,
        };
        w.apply(1, guard.clone()).unwrap();
        // On the way it's as on a move.
        assert_eq!(w.organizations[0].current_formation(), 0);
        assert!(!w.organizations[0].guarding());
        run(&mut w, 0.5);
        assert!(w.organizations[0].engaged.is_empty());
        // Once there it's in its combat formation, and takes on the enemy
        // 18 off, further than its control range of 18 takes in.
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].current_formation(), 1);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        run(&mut w, 10.0);
        assert!(!w.units[1].alive());
        run(&mut w, 10.0);
        assert!(near(w.units[0].position, [10.0, 12.0]));
        assert!(w.organizations[0].guarding());
        assert_eq!(
            w.organizations[0].control(&w.rules.guard_rules),
            18.0 * 1.25
        );
        // The same order again changes nothing; another ends it.
        w.apply(1, guard).unwrap();
        assert!(w.organizations[0].guarding());
        w.apply(1, Command::Stop { organization: 0 }).unwrap();
        assert_eq!(w.organizations[0].task.guard, None);
        assert_eq!(w.organizations[0].current_formation(), 0);
    }

    #[test]
    fn guards_stay_beside_what_they_guard_on_the_side_they_came_from() {
        let mut w = escort();
        // Its leader there, it waits 2 s for its own position to catch up.
        run(&mut w, 6.5);
        // Half its control range off, facing away.
        assert!(within(w.units[0].position, [10.0, 18.0], ARRIVAL_REACH));
        assert_eq!(w.units[0].facing, [0.0, -1.0]);
        assert!(w.organizations[0].guarding());
        // An enemy that's fighting nobody is left alone.
        assert_eq!(w.organizations[0].order, Order::Move);
    }

    #[test]
    fn guards_of_a_regiment_stand_off_its_soft_radius() {
        let mut w = escort_of(Some(tgdata::Shape::Circle { radius: 1.0 }));
        run(&mut w, 5.0);
        // Its soft radius and half the guard's control range off.
        assert!(within(w.units[0].position, [10.0, 17.0], ARRIVAL_REACH));
    }

    #[test]
    fn guards_trail_what_they_guard_as_it_moves() {
        let mut w = escort();
        run(&mut w, 5.0);
        move_to(&mut w, 3, 1, [40.0, 20.0]);
        w.plan_pending();
        run(&mut w, 1.0);
        assert!(!w.organizations[0].guarding());
        run(&mut w, 24.0);
        // Behind it, not off the side it first stood on.
        let [x, y] = w.units[0].position;
        assert!(x < 40.0 - 1.5 && (y - 20.0).abs() < 1.0, "{x}, {y}");
        assert!((distance(w.units[0].position, [40.0, 20.0]) - 2.0).abs() < ARRIVAL_REACH);
        assert!(w.organizations[0].guarding());
    }

    #[test]
    fn guards_never_chase_an_intruder_that_slips_away() {
        let mut w = escort();
        run(&mut w, 5.0);
        let mut tough = soldier(Vec::new());
        tough.health = 1e6;
        w.units[2].fighter = Some(tough);
        w.units[2].health = 1e6;
        w.organizations[2].engaged.push(Piece::Organization(1));
        w.tick();
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(2))
        );
        run(&mut w, 8.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(2)]);
        // It pulls back out of the guard's control zone, within its
        // operational range.
        w.organizations[2].engaged.clear();
        w.units[2].speed_max *= 3.0;
        move_to(&mut w, 2, 2, [10.0, 45.0]);
        for _ in 0..(6.0 / crate::TICK) as usize {
            w.tick();
            assert_eq!(w.organizations[0].task.chased, None);
        }
        assert!(distance(w.centre(0), w.centre(2)) > 4.0);
        assert!(!w.organizations[0].broken());
    }

    #[test]
    fn guards_bombard_intruders_they_can_shell() {
        let mut w = escort();
        w.units[0].fighter = Some(soldier(vec![mortar(30.0)]));
        run(&mut w, 5.0);
        w.organizations[2].engaged.push(Piece::Organization(1));
        w.tick();
        let shelling = Some(Shelled::Thing(Piece::Organization(2)));
        assert_eq!(w.organizations[0].task.bombard.map(|b| b.target), shelling);
        assert_eq!(w.organizations[0].order, Order::Move);
        assert_eq!(w.activity(0), "mind_bombard");
        assert!(w.organizations[0].task.guard.is_some());
        // Once it's no longer fighting what's guarded, back to the post.
        w.organizations[2].engaged.clear();
        w.organizations[1].engaged.clear();
        w.tick();
        assert_eq!(w.organizations[0].task.bombard, None);
        run(&mut w, 5.0);
        assert!(within(w.units[0].position, [10.0, 18.0], ARRIVAL_REACH));
        assert!(w.organizations[0].guarding());
    }

    #[test]
    fn guards_keep_trying_to_shell_intruders_they_cant_get_to() {
        let mut w = escort();
        w.units[0].fighter = Some(soldier(vec![mortar(5.0)]));
        // Unarmed, so it never draws the guard into a fight.
        w.units[2].fighter = Some(soldier(Vec::new()));
        run(&mut w, 6.5);
        // A wall from y 24 to 26, short of its reach of the intruder.
        for x in 0..40 {
            w.pathing.set_blocked(Tile::new(x, 12));
        }
        w.organizations[2].engaged.push(Piece::Organization(1));
        w.tick();
        assert!(w.organizations[0].task.bombard.is_some());
        run(&mut w, 15.0);
        // Each go lasts till its move gives up, 5 seconds at least.
        let tries = trying(&mut w, 22.0, |w| w.organizations[0].task.bombard.is_some());
        assert!(tries >= 3, "{tries}");
        // Once it's no longer fighting what's guarded, back beside it, on
        // the side that left it.
        w.organizations[2].engaged.clear();
        w.organizations[1].engaged.clear();
        run(&mut w, 5.0);
        assert_eq!(w.organizations[0].task.bombard, None);
        assert!(distance(w.units[0].position, w.centre(1)) < 2.0 + ARRIVAL_REACH);
        assert!(w.organizations[0].guarding());
    }

    /// Runs `w` for `seconds` with the guard of [`escort`] kept where it
    /// stands and off its post, and returns how often it set out after its
    /// intruder afresh, as `after` has it.
    fn trying(w: &mut World, seconds: f32, after: fn(&World) -> bool) -> usize {
        let at = w.units[0].position;
        let mut tries = 0;
        let mut was = after(w);
        for _ in 0..(seconds / crate::TICK) as usize {
            w.tick();
            let now = after(w);
            tries += usize::from(now && !was);
            was = now;
            assert!(within(w.units[0].position, at, 0.5), "{at:?}");
            assert!(!w.organizations[0].guarding());
        }
        tries
    }

    #[test]
    fn guards_of_what_sends_out_defenders_go_after_what_it_noticed() {
        let mut w = escort();
        w.rules.airfields = crate::airfields::tests::field().rules.airfields;
        w.add_buildings(&[building_of("airfield", 20, 3, [30.0, 20.0])]);
        let guard = Command::GuardPiece {
            organization: 0,
            piece: Piece::Building(0),
        };
        w.apply(1, guard).unwrap();
        // Neither what the airfield fires on nor who engages it counts;
        // what it noticed does.
        w.buildings[0].target = Some(crate::Target::Unit(2));
        w.organizations[2].engaged.push(Piece::Building(0));
        w.keep_guard();
        assert_eq!(w.organizations[0].order, Order::Move);
        w.buildings[0].airbase.intruders = vec![Piece::Organization(2)];
        w.keep_guard();
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(2))
        );
    }

    #[test]
    fn guards_go_after_whoever_fights_what_they_guard_until_its_gone() {
        let mut w = escort();
        run(&mut w, 6.5);
        w.apply(
            2,
            Command::Attack {
                organization: 2,
                to: [10.0, 20.0],
            },
        )
        .unwrap();
        engage(&mut w, 2, vec![Piece::Organization(1)]);
        w.tick();
        assert!(w.organizations[2].engaged.contains(&Piece::Organization(1)));
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(2))
        );
        assert_eq!(
            w.organizations[0].task.guard.unwrap().of,
            Some(Piece::Organization(1))
        );
        run(&mut w, 10.0);
        assert!(w.destroyed(2));
        // Back beside it, on the side the fight left it.
        run(&mut w, 10.0);
        assert!(within(w.units[0].position, [10.0, 22.0], ARRIVAL_REACH));
        assert!(w.organizations[0].guarding());
        w.destroy(1);
        w.tick();
        assert_eq!(w.organizations[0].task.guard, None);
    }

    #[test]
    fn guards_keep_trying_for_intruders_they_cant_reach() {
        let mut w = escort();
        // Unarmed, so it never draws the guard into a fight.
        w.units[2].fighter = Some(soldier(Vec::new()));
        run(&mut w, 5.0);
        for x in 0..40 {
            w.pathing.set_blocked(Tile::new(x, 12));
        }
        w.organizations[2].engaged.push(Piece::Organization(1));
        w.tick();
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(2))
        );
        // As far as it can get by 3s, where it stays, trying again about
        // every 0.6s rather than going back to its post.
        run(&mut w, 4.0);
        let pursuing =
            |w: &World| w.organizations[0].order == Order::Pursue(Piece::Organization(2));
        let tries = trying(&mut w, 5.0, pursuing);
        assert!((5..=9).contains(&tries), "{tries}");
        assert!(w.units[0].position[1] > 22.0);
        // Once it's no longer fighting what's guarded, back to the post.
        w.organizations[2].engaged.clear();
        run(&mut w, 6.0);
        assert_eq!(w.organizations[0].order, Order::Move);
        assert!(distance(w.units[0].position, w.centre(1)) < 2.0 + ARRIVAL_REACH);
        assert!(w.organizations[0].guarding());
    }

    #[test]
    fn guards_stop_where_they_are_once_what_they_guard_is_gone() {
        let mut w = escort();
        run(&mut w, 0.5);
        assert!(w.underway(0));
        w.destroy(1);
        w.tick();
        assert_eq!(w.organizations[0].task.guard, None);
        let at = w.units[0].position;
        run(&mut w, 3.0);
        assert!(within(w.units[0].position, at, 0.5), "{at:?}");
        assert!(w.units[0].position[1] < 18.0 - ARRIVAL_REACH);
    }

    #[test]
    fn guards_stand_while_the_nearest_intruder_isnt_their_enemy() {
        let mut w = escort();
        // Its rifle could fire on the ally, but it's no enemy to attack.
        let mut anything = rifle(6.0, 50.0);
        anything.targets.required.clear();
        w.units[0].fighter = Some(soldier(vec![anything]));
        // Guarding the enemy, which the ally is fighting.
        let guard = Command::GuardPiece {
            organization: 0,
            piece: Piece::Organization(2),
        };
        w.apply(1, guard).unwrap();
        run(&mut w, 0.3);
        assert!(w.underway(0));
        w.organizations[1].engaged.push(Piece::Organization(2));
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].order, Order::Move);
        assert!(!w.underway(0));
        let at = w.units[0].position;
        run(&mut w, 3.0);
        assert!(within(w.units[0].position, at, 0.1));
        assert!(!w.organizations[0].guarding());
    }

    #[test]
    fn guards_keep_to_disabled_buildings_and_posts_on_the_map() {
        // 3 from the map's edge, the guard beyond it.
        let mut w = siege(&[building(20, 1, [10.0, 3.0])]);
        w.units[0].position = [10.0, 0.5];
        let guard = Command::GuardPiece {
            organization: 0,
            piece: Piece::Building(0),
        };
        w.apply(1, guard.clone()).unwrap();
        assert_eq!(w.organizations[0].task.guard.unwrap().post[1], 0.0);
        w.buildings[0].state = State::Disabled;
        w.tick();
        assert!(w.organizations[0].task.guard.is_some());
        assert!(w.check(1, &guard).is_ok());
    }

    #[test]
    fn organizations_guard_anything_but_themselves() {
        let w = escort();
        let guard = |organization, piece| Command::GuardPiece {
            organization,
            piece,
        };
        assert!(w.check(1, &guard(0, Piece::Organization(2))).is_ok());
        let unable = Err(Refused::Unable);
        assert_eq!(w.check(1, &guard(0, Piece::Organization(0))), unable);
        assert_eq!(w.check(1, &guard(0, Piece::Organization(9))), unable);
        assert_eq!(w.check(1, &guard(0, Piece::Building(0))), unable);
    }

    #[test]
    fn guarding_what_is_gone_is_taken_and_ends_at_once() {
        let mut w = escort();
        run(&mut w, 1.0);
        engage(&mut w, 0, vec![Piece::Organization(2)]);
        w.destroy(1);
        let guard = Command::GuardPiece {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, guard).unwrap();
        // It left its fight for the order.
        assert!(w.organizations[0].engaged.is_empty());
        w.tick();
        assert!(w.organizations[0].task.guard.is_none());
        assert_eq!(w.organizations[0].order, Order::Move);
        // Moving onto it is still refused.
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        assert_eq!(w.check(1, &onto), Err(Refused::Unable));
    }

    /// [`escort`] with a second enemy 10 beyond the first, and the guard's
    /// rifle firing on no vehicle, which the nearer enemy is.
    fn escort_past_a_vehicle(guard: Vec<tgdata::Weapon>) -> World {
        let mut w = battle(
            &[1, 3, 2, 2],
            vec![
                soldier(guard),
                soldier(Vec::new()),
                soldier(vec![rifle(6.0, 1.0)]),
                soldier(vec![rifle(6.0, 1.0)]),
            ],
            at_war(),
        );
        w.organizations[0].control_range = 4.0;
        for r in &mut w.organizations[2..] {
            r.formations[0].aggressive = false;
        }
        w.units[2].fighter_mut().flags = vec!["vehicle".into()];
        let guard = Command::GuardPiece {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, guard).unwrap();
        w
    }

    /// Has both enemies of [`escort_past_a_vehicle`] engage what's guarded
    /// while the guard is on its way to its post, and returns where the
    /// guard stands once it's had time to answer.
    fn intrude(w: &mut World) -> [f32; 2] {
        run(w, 0.3);
        assert!(w.underway(0));
        w.organizations[2].engaged.push(Piece::Organization(1));
        w.organizations[3].engaged.push(Piece::Organization(1));
        run(w, 1.0);
        assert_eq!(w.organizations[0].order, Order::Move);
        assert!(!w.underway(0));
        let at = w.units[0].position;
        assert!(at[1] < 18.0 - ARRIVAL_REACH);
        at
    }

    #[test]
    fn guards_stand_while_the_nearest_intruder_is_one_they_cant_attack() {
        let mut rifle = rifle(6.0, 50.0);
        rifle.targets.excluded.push("vehicle".into());
        let mut w = escort_past_a_vehicle(vec![rifle]);
        let at = intrude(&mut w);
        // It neither passes over it for the other nor goes to its post.
        run(&mut w, 3.0);
        assert_eq!(w.organizations[0].order, Order::Move);
        assert!(within(w.units[0].position, at, 0.1));
        assert!(!w.organizations[0].guarding());
        // Once that one's off the list, it goes after the next.
        w.organizations[2].engaged.clear();
        run(&mut w, 1.0);
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(3))
        );
    }

    #[test]
    fn unarmed_guards_stand_while_there_are_intruders_then_go_to_their_post() {
        let mut w = escort_past_a_vehicle(Vec::new());
        let at = intrude(&mut w);
        run(&mut w, 3.0);
        assert!(within(w.units[0].position, at, 0.1));
        for r in &mut w.organizations[2..] {
            r.engaged.clear();
        }
        run(&mut w, 5.0);
        assert!(w.organizations[0].guarding());
    }

    #[test]
    fn lone_units_refuse_a_guard_order_and_carry_on() {
        use crate::scripted::Aim;
        use crate::targets::Thing;
        for (piece, trigger) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut w = escort();
            w.organizations[0].template = w.units[0].template.clone();
            assert!(w.lone(0));
            move_to(&mut w, 1, 0, [30.0, 10.0]);
            run(&mut w, 1.0);
            assert!(w.units[0].moving());
            match (piece, trigger) {
                (true, false) => {
                    let guard = Command::GuardPiece {
                        organization: 0,
                        piece: Piece::Organization(2),
                    };
                    assert_eq!(w.apply(1, guard), Err(crate::Refused::Unable));
                }
                (false, false) => {
                    let guard = Command::Guard {
                        organization: 0,
                        to: [10.0, 30.0],
                        facing: None,
                    };
                    assert_eq!(w.apply(1, guard), Err(crate::Refused::Unable));
                }
                (true, true) => {
                    let on = Aim::On(Thing::Organization(2));
                    assert!(!w.order_by_trigger(
                        Thing::Organization(0),
                        crate::scripted::ScriptCommand::Guard,
                        on
                    ));
                }
                (false, true) => {
                    let at = Aim::At([10.0, 30.0]);
                    assert!(!w.order_by_trigger(
                        Thing::Organization(0),
                        crate::scripted::ScriptCommand::Guard,
                        at
                    ));
                }
            }
            assert_eq!(w.organizations[0].task.guard, None);
            run(&mut w, 20.0);
            assert!(
                crate::distance(w.units[0].position, [30.0, 10.0]) < 2.0 * crate::ARRIVAL_REACH
            );
        }
    }
}
