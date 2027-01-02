//! Organizations moved onto something, keeping near it.

use map::Obstacle;

use crate::bumping::Surroundings;
use crate::geometry::{bounding_radius, distance};
use crate::movement::Look;
use crate::{EXACT_REACH, Order, PURSUIT_DRIFT, Piece, Target, World, drifted, heading, within};

/// How small the gap between a unit on its own and a thing that can move,
/// by their soft bounding circles, has to be for the unit to have come
/// close enough.
const CLOSE_ENOUGH: f32 = 5.0;

/// How far a unit's aim on a building has to change for it to plan
/// again.
pub(crate) const NEW_AIM: f32 = 0.0001;

impl World {
    /// Where the organization at `r` makes for to be near `piece`: its
    /// place round it in its group, or else the thing's own position
    /// ([movement#regiment-onto-thing]), or for a unit on its own,
    /// [where it's aimed](Self::lone_aim); and the way it faces there.
    ///
    /// [movement#regiment-onto-thing]: ../../../docs/spec/movement.toml
    pub(crate) fn near(&self, r: usize, piece: Piece) -> ([f32; 2], [f32; 2]) {
        let here = self.standing_point(r);
        let alone = self.lone(r);
        let there = match alone {
            true => self.lone_aim(r, piece),
            false => self.stands_at(piece),
        };
        let way = heading(here, there);
        let way = way.unwrap_or(self.organizations[r].facing);
        match self.group_aim(r) {
            Some(aim) => (aim, way),
            None => (there, way),
        }
    }

    /// Where `piece` stands, for something moved onto it: a building's
    /// position, a regiment's own, or wherever a unit on its own is.
    fn stands_at(&self, piece: Piece) -> [f32; 2] {
        match piece {
            Piece::Organization(e) => self.standing_point(e),
            Piece::Building(b) => self.buildings[b].position,
        }
    }

    /// Where a unit on its own, the organization at `r`, is aimed on its
    /// move onto `piece`: by the soft shape of a building in no regiment
    /// or of another unit on its own ([`Obstacle::aim_from`]), or where
    /// a regiment stands, its building's included
    /// ([movement#move-to-thing-aim]).
    ///
    /// [movement#move-to-thing-aim]: ../../../docs/spec/movement.toml
    fn lone_aim(&self, r: usize, piece: Piece) -> [f32; 2] {
        match piece {
            Piece::Building(_) if self.can_move(piece) => self.stands_at(piece),
            Piece::Building(b) => self.outline_aim(b, self.centre(r)),
            Piece::Organization(e) => match self.leader_unit(e).filter(|_| self.lone(e)) {
                Some(v) => self.unit_outline_aim(v, self.centre(r)),
                None => self.stands_at(piece),
            },
        }
    }

    /// Where something at `from` going to the unit at `v` is aimed, by
    /// its soft shape ([`Obstacle::aim_from`]).
    pub(crate) fn unit_outline_aim(&self, v: usize, from: [f32; 2]) -> [f32; 2] {
        let unit = &self.units[v];
        match self.soft_shape(v) {
            Some(soft) => Obstacle::new(unit.position, unit.facing, soft).aim_from(from),
            None => unit.position,
        }
    }

    /// Whether `piece` is a thing that can move: a unit or a regiment, a
    /// building's regiment included though its building never moves
    /// ([movement#lone-unit-onto-thing]).
    ///
    /// [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
    pub(crate) fn can_move(&self, piece: Piece) -> bool {
        match piece {
            Piece::Organization(_) => true,
            Piece::Building(b) => self.buildings[b].organization.is_some(),
        }
    }

    /// Where something at `from` going to the building at `b` is aimed,
    /// by its soft shape ([`Obstacle::aim_from`]).
    pub(crate) fn outline_aim(&self, b: usize, from: [f32; 2]) -> [f32; 2] {
        let building = &self.buildings[b];
        Obstacle::new(building.position, building.facing, building.fighter.soft).aim_from(from)
    }

    /// How near a regiment moved onto something comes to it.
    pub(crate) fn reach_of(&self, r: usize) -> f32 {
        self.rules.pursuit_reach * self.organizations[r].control(&self.rules.guard_rules)
    }

    /// Whether the organization at `r` is within reach of `piece`, which
    /// it was moved onto. A regiment is by its own position, with
    /// the thing in its control zone, as an attack has
    /// it ([movement#regiment-onto-thing]). A unit on its own is close
    /// enough to a thing that can move by the gap between their soft
    /// bounding circles, and never to a building in no regiment, which
    /// only arriving ends its move onto ([movement#lone-unit-onto-thing]).
    ///
    /// [movement#regiment-onto-thing]: ../../../docs/spec/movement.toml
    /// [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
    pub(crate) fn in_reach(&self, r: usize, piece: Piece) -> bool {
        if self.lone(r) {
            return self.can_move(piece) && self.lone_gap(r, piece) < CLOSE_ENOUGH;
        }
        let reach = self.reach_of(r);
        within(
            self.organizations[r].banner.at,
            self.stands_at(piece),
            reach,
        ) && self.pursued_in_control(r, piece)
    }

    /// The gap between a unit on its own, the organization at `r`, and
    /// `piece`, by its soft bounding circle and that of another unit on
    /// its own, or of a regiment, which is its template's.
    fn lone_gap(&self, r: usize, piece: Piece) -> f32 {
        let thing = self.soft_of(piece);
        distance(self.centre(r), self.stands_at(piece)) - self.lone_soft(r) - thing
    }

    /// The soft bounding radius of `piece` as a unit on its own moved
    /// onto it has it: another such unit's, or a regiment's, which is its
    /// template's; a building in no regiment has none.
    fn soft_of(&self, piece: Piece) -> f32 {
        let regiment = |template| {
            let soft = self.triggers.organization_soft.get(template);
            soft.map_or(0.0, |&s| bounding_radius(s))
        };
        match piece {
            Piece::Organization(e) if self.lone(e) => self.lone_soft(e),
            Piece::Organization(e) => regiment(&self.organizations[e].template),
            Piece::Building(b) => {
                (self.buildings[b].organization.as_ref()).map_or(0.0, |o| regiment(&o.template))
            }
        }
    }

    /// The soft bounding radius of the organization at `r`, a unit on
    /// its own; a regiment has none.
    fn lone_soft(&self, r: usize) -> f32 {
        let unit = self.leader_unit(r).filter(|_| self.lone(r));
        unit.and_then(|u| self.soft_shape(u))
            .map_or(0.0, bounding_radius)
    }

    /// Whether the organization at `r` keeps company with something: moved
    /// onto it, with no fight or chase on, and both still there. What it was
    /// moved onto is forgotten once gone, and a regiment on its way there
    /// stands where it is, as does a unit on its own that was moved onto
    /// a thing that can move.
    pub(crate) fn company(&mut self, r: usize) -> Option<Piece> {
        let piece = self.organizations[r].task.follow?;
        if self.destroyed(r) {
            return None;
        }
        if self.left(piece) {
            // Its order's over, a fight on the way or not
            // ([combat#efficiency-target]).
            //
            // [combat#efficiency-target]: ../../../docs/spec/combat.toml
            let going = match self.lone(r) {
                true => self.can_move(piece) && self.has_goal(r),
                false => self.on_its_way(r),
            };
            let stop = going && !self.organizations[r].interrupted();
            let organization = &mut self.organizations[r];
            (organization.task.follow, organization.task.resume) = (None, None);
            if organization.order == Order::Attack {
                organization.order = Order::Move;
            }
            if stop {
                self.stand_here(r);
            }
            return None;
        }
        (!self.organizations[r].interrupted()).then_some(piece)
    }

    /// Whether the organization at `r`, a unit on its own, has somewhere
    /// it's still to get to.
    fn has_goal(&self, r: usize) -> bool {
        (self.leader_unit(r)).is_some_and(|u| self.units[u].course.goal.is_some())
    }

    /// Where a unit on its own at `u` is aimed on its move onto `piece` as
    /// it looks: its place in its group round the thing or else its
    /// [aim](Self::lone_aim), or with something else in the way on a point of the thing's outline, the thing's own position
    /// ([movement#move-to-thing-aim]).
    ///
    /// [movement#move-to-thing-aim]: ../../../docs/spec/movement.toml
    fn aim_at_look(&self, around: &Surroundings, u: usize, piece: Piece) -> [f32; 2] {
        let r = self.units[u].organization;
        let to = (self.group_aim(r)).unwrap_or_else(|| self.lone_aim(r, piece));
        let middle = self.stands_at(piece);
        let onto = match piece {
            Piece::Building(b) => Some(Target::Building(b)),
            Piece::Organization(e) => self.leader_unit(e).map(Target::Unit),
        };
        let outline = to != middle && to != self.units[u].position;
        match onto.filter(|_| outline) {
            Some(t) if !self.room_beside(around, u, to, t) => middle,
            _ => to,
        }
    }

    /// Where `piece` is, the way it faces and its speed, for a unit going
    /// along with it, if it's driving ([movement#going-along-with-thing]).
    ///
    /// [movement#going-along-with-thing]: ../../../docs/spec/movement.toml
    fn driven(&self, piece: Piece) -> Option<([f32; 2], [f32; 2], f32)> {
        let Piece::Organization(e) = piece else {
            return None;
        };
        let at = self.stands_at(piece);
        if !self.lone(e) {
            return (self.banner_raised(e))
                .then(|| (at, self.regiment_facing(e), self.unhurried_speed(e)));
        }
        let unit = &self.units[self.leader_unit(e)?];
        let speed = unit.travel_speed();
        (unit.driving() && speed > 0.0).then_some((at, unit.facing, speed))
    }

    /// Has the unit at `u`, looking at its move for `why`, see first to the
    /// thing that [can move](Self::can_move) it was moved onto, on its own:
    /// drop its route if its aim's too far off where that was planned to,
    /// then, close enough, go along with the thing or stop, or else follow
    /// it ([movement#lone-unit-onto-thing], [movement#going-along-ends]).
    /// Whether that's all it does at this look.
    ///
    /// [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
    /// [movement#going-along-ends]: ../../../docs/spec/movement.toml
    pub(crate) fn look_beside(&mut self, around: &Surroundings, u: usize, why: Look) -> bool {
        let r = self.units[u].organization;
        let course = &self.units[u].course;
        let beside = course.beside;
        let along = why == Look::Level || course.leg.is_some_and(|l| l.along);
        let off_route = beside || along;
        if !self.lone(r) {
            return false;
        }
        let Some(piece) = self.company(r).filter(|&p| self.can_move(p)) else {
            // A fight comes first: it stands where it stood till that's over.
            if beside {
                self.units[u].stop_beside();
            } else if along {
                self.units[u].take_up_again();
            }
            return off_route;
        };
        let to = self.aim_at_look(around, u, piece);
        // By how far it has to go, less its own soft bounding radius and,
        // aimed at the thing's position, the thing's.
        let thing = match to == self.stands_at(piece) {
            true => self.soft_of(piece),
            false => 0.0,
        };
        let here = self.units[u].position;
        let gap = (distance(here, to) - self.lone_soft(r) - thing).max(0.0);
        if distance(self.sent_to(r), to) > PURSUIT_DRIFT * gap {
            self.aim_afresh(r, u, to);
        }
        let reach = self.rules.leg_reach;
        if self.in_reach(r, piece) {
            let driven = self.driven(piece);
            let unit = &mut self.units[u];
            match why {
                // Planned no route, it has none once its one leg is blocked
                // ([movement#going-along-blocked]).
                //
                // [movement#going-along-blocked]: ../../../docs/spec/movement.toml
                Look::Blocked(_) if unit.course.straight => unit.drop_path(),
                Look::Passed | Look::Level => unit.take_leg(reach),
                _ => {}
            }
            unit.course.beside = false;
            match driven.filter(|_| unit.moving()) {
                Some(driven) => unit.go_along(driven),
                None => unit.stop_beside(),
            }
            return true;
        }
        let unit = &mut self.units[u];
        if off_route {
            unit.take_up_again();
        }
        // With no route left, it plans again as its step ends.
        !unit.moving() || off_route && !matches!(why, Look::Blocked(_))
    }

    /// Has each unit on its own that a saved game has standing by `stood`,
    /// close enough to the thing it was moved onto, stand there still,
    /// rather than set off with its order given back.
    pub(crate) fn stand_beside_again(&mut self, stood: impl Fn(u32) -> bool) {
        for r in 0..self.organizations.len() {
            let Some(u) = self.leader_unit(r).filter(|_| self.lone(r)) else {
                continue;
            };
            let unit = &self.units[u];
            let close =
                (self.organizations[r].task.follow).is_some_and(|piece| self.in_reach(r, piece));
            if close && unit.moving() && stood(unit.id) {
                self.units[u].stop_beside();
            }
        }
    }

    /// Has the organization at `r`, the unit at `u` on its own, make for
    /// `to` from now on, its route dropped and its plans counted afresh.
    fn aim_afresh(&mut self, r: usize, u: usize, to: [f32; 2]) {
        let organization = &mut self.organizations[r];
        organization.position = to;
        organization.route_end = Some(to);
        (organization.travelling, organization.given_speed) = (true, f32::INFINITY);
        organization.sent = self.time;
        let unit = &mut self.units[u];
        unit.drop_path();
        (unit.course.goal, unit.course.stage_area) = (Some(to), None);
        (unit.exact, unit.ways, unit.stage_done) = (true, 0, false);
        unit.short_route_at = None;
    }

    /// Has each unit on its own moved onto something see to it
    /// ([movement#lone-unit-onto-thing]). Onto a building in no
    /// regiment, it plans again at a look whenever its aim has changed,
    /// and is done once it has arrived or given up. Onto a thing that
    /// [can move](Self::can_move), it sees to it
    /// [at the looks it takes](Self::look_beside), and here only once its
    /// move's over. A regiment sees to it at its
    /// [looks](Self::look_at_company).
    ///
    /// [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
    pub(crate) fn keep_company(&mut self) {
        for r in 0..self.organizations.len() {
            let Some(piece) = self.company(r).filter(|_| self.lone(r)) else {
                continue;
            };
            let Some(u) = self.leader_unit(r) else {
                continue;
            };
            let moving = self.underway(r);
            if self.can_move(piece) {
                let unit = &self.units[u];
                let over = !(moving || self.has_goal(r) || unit.course.beside || unit.in_air());
                if over && self.on_beat(r) {
                    self.look_beside(&Surroundings::new(self), u, Look::Due);
                }
                continue;
            }
            if !moving {
                self.organizations[r].task.follow = None;
                continue;
            }
            if self.units[u].look != 0.0 {
                continue;
            }
            let here = self.centre(r);
            let to = self.aim_at_look(&Surroundings::new(self), u, piece);
            let facing = self.near(r, piece).1;
            let headed = self.sent_to(r);
            let moved = (to[0] - headed[0]).abs().max((to[1] - headed[1]).abs());
            if moved < NEW_AIM {
                continue;
            }
            // With a new aim it's judged for arrival before it plans.
            if self.got_to(u, to, EXACT_REACH) {
                self.send(r, here, facing);
                self.organizations[r].task.follow = None;
            } else {
                self.send(r, to, facing);
            }
        }
    }

    /// Has the regiment at `r`, at a look, see to what it was moved onto
    /// before anything else ([movement#regiment-onto-thing]). Within
    /// reach of a thing that never moves, it stops where it is, its order
    /// over; of one that [can](Self::can_move), it plans nothing and
    /// sends nobody, those on the way driving on to the end of the routes
    /// they hold. Out of reach, it sets off again after what's moved
    /// [`PURSUIT_DRIFT`](crate::PURSUIT_DRIFT) off where it was headed.
    /// One whose group is timing its arrival carries on to its place.
    /// Whether that's all it does at this look, being in reach with a
    /// move under way or yet to be planned.
    ///
    /// [movement#regiment-onto-thing]: ../../../docs/spec/movement.toml
    pub(crate) fn look_at_company(&mut self, r: usize) -> bool {
        let Some(piece) = self.company(r).filter(|_| !self.lone(r)) else {
            return false;
        };
        if self.in_reach(r, piece) {
            // Its group timing its arrival, it carries on to its place.
            if self.group_aim(r).is_some() && self.organizations[r].taking_part {
                return false;
            }
            let organization = &mut self.organizations[r];
            let moving = organization.route_end.is_some() || organization.task.pending.is_some();
            organization.task.pending = None;
            if !self.can_move(piece) {
                self.organizations[r].task.follow = None;
                if moving {
                    let (here, facing) = (self.standing_point(r), self.organizations[r].facing);
                    self.send_now(r, here, facing);
                }
            } else if moving && !self.driving_on(r) {
                // Its leader stopped short of the route's end, by the
                // thing's own units say, it stands there.
                let here = self.standing_point(r);
                let reforming = self.organizations[r].hand_out;
                self.drop_route(r);
                let organization = &mut self.organizations[r];
                (organization.position, organization.travelling) = (here, false);
                // A formation chosen meanwhile it takes up at its next look.
                organization.hand_out = reforming;
            }
            return moving;
        }
        let (to, facing) = self.near(r, piece);
        if drifted(self.sent_to(r), to, self.standing_point(r)) {
            let since = self.set_off_at(r);
            self.send(r, to, facing);
            self.keep_time(r, since);
        }
        false
    }

    /// Whether the leader of the regiment at `r` is still on the route he
    /// was handed.
    fn driving_on(&self, r: usize) -> bool {
        let leader = self.leader_unit(r);
        self.organizations[r].route_end.is_some()
            && leader.is_some_and(|l| self.units[l].course.goal.is_some())
    }
}

#[cfg(test)]
mod tests {
    use crate::bumping::Surroundings;
    use crate::movement::Look;
    use crate::testing::*;
    use crate::{Command, Piece, Refused, distance};

    /// Two regiments of player 1's, the second 30 up from the first.
    fn pair() -> crate::World {
        let mut w = battle(
            &[1, 1],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        w.units[1].position = [10.0, 40.0];
        put_organization(&mut w, 1, [10.0, 40.0]);
        w
    }

    #[test]
    fn moved_onto_a_regiment_it_drives_in_among_it_and_follows_it_off() {
        let mut w = pair();
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, onto).unwrap();
        run(&mut w, 30.0);
        // It drives on to the regiment's own position, and rests there,
        // its order standing.
        let gap = distance(w.centre(0), w.centre(1));
        assert!(gap < 0.5, "{gap}");
        assert!(!w.underway(0));
        assert_eq!(w.state(0), Some(data::RESTING));
        assert_eq!(w.organizations[0].task.follow, Some(Piece::Organization(1)));
        let away = Command::Move {
            organization: 1,
            to: [10.0, 75.0],
            facing: None,
        };
        w.apply(1, away).unwrap();
        // It shows as moving as soon as what it's near does, before it
        // sets off itself.
        run_until(&mut w, 2.0, |w| w.units[1].moving());
        assert!(!w.underway(0));
        assert_eq!(w.state(0), None);
        assert_eq!(w.activity(0), "mind_moving");
        run(&mut w, 40.0);
        let gap = distance(w.centre(0), w.centre(1));
        assert!(w.centre(0)[1] > 60.0 && gap <= 10.8, "{gap}");
        assert!(!w.underway(0));
        // A new order ends it.
        let stop = Command::Stop { organization: 0 };
        w.apply(1, stop).unwrap();
        assert_eq!(w.organizations[0].task.follow, None);
    }

    #[test]
    fn a_regiment_heads_for_the_thing_itself_and_is_in_reach_by_its_own_position() {
        let mut w = pair();
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, onto).unwrap();
        w.plan_pending();
        assert_eq!(w.organizations[0].route_end, Some([10.0, 40.0]));
        // Its members beside the other regiment, its own position still
        // out of reach, it isn't there yet.
        w.units[0].position = [10.0, 35.0];
        w.organizations[0].banner.at = [10.0, 29.1];
        assert!(!w.in_reach(0, Piece::Organization(1)));
        // The boundary counts.
        w.organizations[0].banner.at = [10.0, 29.2];
        assert!(w.in_reach(0, Piece::Organization(1)));
        // By the other's own position too, not where its members stand.
        w.organizations[1].banner.at = [10.0, 41.0];
        assert!(!w.in_reach(0, Piece::Organization(1)));
    }

    /// Player 7's tanks, each on its own, at each of `at`.
    fn tanks(at: &[[f32; 2]]) -> crate::World {
        let orgs: Vec<_> = (at.iter().enumerate())
            .map(|(i, &p)| {
                let mut m = member(10 + i as u32, p, 2.0);
                m.template = "tank".into();
                // As AA's vehicles are, softer than they block.
                m.shape = Some(data::Shape::Circle { radius: 0.8 });
                m.fighter = Some(data::Fighter {
                    soft: data::Shape::Rect {
                        width: 1.6,
                        height: 3.0,
                    },
                    ..soldier(Vec::new())
                });
                organization(1 + i as u32, "tank", 7, m)
            })
            .collect();
        let pathing = map::Pathing::uniform(40, map::Domain::Land);
        crate::World::from_organizations(crate::Sides::default(), pathing, &orgs)
    }

    #[test]
    fn a_unit_on_its_own_giving_up_keeps_its_order_only_close_enough() {
        // `movement#lone-unit-onto-thing`, `movement#unit-move-failure`
        let other = Piece::Organization(1);
        for (y, kept) in [(15.0, Some(other)), (40.0, None)] {
            let mut w = tanks(&[[10.0, 10.0], [10.0, y]]);
            w.organizations[0].task.follow = Some(other);
            w.stay(0, None);
            assert_eq!(w.organizations[0].task.follow, kept, "{y}");
        }
    }

    /// A house of player 7's, `size` square, at `at`.
    fn house(size: f32, at: [f32; 2]) -> map::Building {
        let mut house = building(9, 7, at);
        let shape = data::Shape::Rect {
            width: size,
            height: size,
        };
        let o = house.obstacle.as_mut().unwrap();
        (o.shape, o.soft) = (shape, shape);
        (house.fighter.soft, house.fighter.target) = (shape, shape);
        (house.fighter.soft_square, house.fighter.target_square) = (true, true);
        house
    }

    #[test]
    fn a_unit_on_its_own_moved_onto_a_building_stops_against_the_side_it_met() {
        // A house, and a hall far wider than anything's reach.
        for size in [6.0, 36.0] {
            let mut w = with_buildings(tanks(&[[38.0, 10.0]]), &[house(size, [40.0, 50.0])]);
            assert!(w.lone(0));
            let onto = Command::MoveOnto {
                organization: 0,
                piece: Piece::Building(0),
            };
            w.apply(7, onto).unwrap();
            // Aimed at the point of its side nearest the tank.
            let side = 50.0 - size / 2.0;
            assert_eq!(w.sent_to(0), [38.0, side]);
            run(&mut w, 40.0);
            let at = w.units[0].position;
            assert!(!w.underway(0), "{size}: {at:?}");
            assert_eq!(w.organizations[0].task.follow, None);
            assert!(w.stranded().is_empty(), "{size}: {:?}", w.stranded());
            // Against that side, by its blocking circle of 0.8, having
            // slid a short way along it.
            assert!(at[1] <= side - 0.8 && at[1] > side - 1.0, "{size}: {at:?}");
            assert!((at[0] - 38.0).abs() < 1.5, "{size}: {at:?}");
        }
    }

    /// A block 10 square at 40,50 facing `facing`, and the truck watched
    /// in the game ([movement#own-destination-watched]) at `from` by the
    /// block's own axes.
    ///
    /// [movement#own-destination-watched]: ../../../docs/spec/movement.toml
    fn truck_by_a_block(facing: [f32; 2], from: [f32; 2]) -> crate::World {
        let mut block = house(10.0, BLOCK);
        block.facing = facing;
        block.obstacle.as_mut().unwrap().facing = facing;
        let from = map::from_local(BLOCK, facing, from);
        let mut w = with_buildings(tanks(&[from]), &[block]);
        w.units[0].shape = Some(data::Shape::Circle { radius: 0.65 });
        w.units[0].fighter_mut().soft = data::Shape::Rect {
            width: 1.5,
            height: 3.0,
        };
        w.units[0].speed_max = 3.0;
        w
    }

    const BLOCK: [f32; 2] = [40.0, 50.0];

    #[test]
    fn a_unit_on_its_own_stopped_by_a_side_slides_towards_its_nearer_end() {
        // `movement#blocked-by-own-destination`: facing straight in, and as
        // far off it as the truck watched.
        for (start, off) in [(0.2, 0.0), (2.5, 0.0), (4.0, 0.0), (0.2, 66.0f32)] {
            for end in [1.0, -1.0] {
                for facing in [[0.6, 0.8], [0.0, -1.0]] {
                    let mut w = truck_by_a_block(facing, [-11.96, start * end]);
                    w.units[0].turn_radius = 3.0;
                    let (sin, cos) = libm::sincosf(off.to_radians());
                    w.units[0].facing = map::from_local([0.0, 0.0], facing, [cos, sin * end]);
                    let onto = Command::MoveOnto {
                        organization: 0,
                        piece: Piece::Building(0),
                    };
                    w.apply(7, onto).unwrap();
                    let along = |w: &crate::World| {
                        let [across, along] = map::to_local(BLOCK, facing, w.units[0].position);
                        (across, along * end)
                    };
                    let mut met = (-12.0, 0.0);
                    for _ in 0..16 * 15 {
                        w.tick();
                        if along(&w).0 > met.0 + 0.01 {
                            met = along(&w);
                        }
                    }
                    let (across, at) = along(&w);
                    assert!(!w.underway(0));
                    // Against the side, a look's worth of driving further
                    // towards the end it met it nearer.
                    assert!((-5.84..=-5.65).contains(&across), "{across}");
                    let slid = at - met.1;
                    assert!(met.1 > 0.0 && slid > 0.8 && slid < 2.0, "{met:?} {at}");
                }
            }
        }
    }

    #[test]
    fn a_unit_on_its_own_from_off_a_buildings_corner_comes_round_to_a_side_and_is_done() {
        // Square to the map it draws back clear of the side's line by its
        // soft bounding radius of 1.677, and turned, of the block's
        // bounding circle of 7.071.
        for (facing, back) in [([0.0, -1.0], 6.677), ([0.6, 0.8], 8.748)] {
            let mut w = truck_by_a_block(facing, [-11.55, -10.38]);
            let onto = Command::MoveOnto {
                organization: 0,
                piece: Piece::Building(0),
            };
            w.apply(7, onto).unwrap();
            // Off a corner, the block's position is its aim.
            assert_eq!(w.sent_to(0), BLOCK);
            let (mut met, mut furthest) = (false, 0.0f32);
            let mut aims = Vec::new();
            for _ in 0..16 * 20 {
                w.tick();
                let [across, along] = map::to_local(BLOCK, facing, w.units[0].position);
                // How far it draws back once the corner has stopped it.
                met |= along > -5.5;
                if met && across < -5.0 {
                    furthest = furthest.max(-along);
                }
                let aim = map::to_local(BLOCK, facing, w.sent_to(0));
                if w.underway(0) && aims.last() != Some(&aim) {
                    aims.push(aim);
                }
            }
            assert!((furthest - back).abs() < 0.01, "{facing:?}: {furthest}");
            // Beside the side, the nearest point of it became its aim:
            // drawn back far, it had still to drive in to it, and drawn
            // back little, its soft shape was on the block already.
            match aims.get(1) {
                Some(aim) => assert!(aim[0] > -5.0 && (aim[1] + 5.0).abs() < 0.001, "{aim:?}"),
                None => assert!(back < 7.0, "{facing:?}: {aims:?}"),
            }
            // Against that side by its blocking circle of 0.65, slid back
            // towards the corner, or its outline near enough already as
            // it came beside it, its move over.
            let [across, along] = map::to_local(BLOCK, facing, w.units[0].position);
            assert!(along <= -5.65 && along > -6.68, "{facing:?}: {along}");
            assert!((-6.5..-4.0).contains(&across), "{facing:?}: {across}");
            assert!(!w.underway(0));
            assert_eq!(w.organizations[0].task.follow, None);
            assert_eq!(w.activity(0), "mind_resting");
            assert!(w.stranded().is_empty(), "{:?}", w.stranded());
        }
    }

    #[test]
    fn a_unit_on_its_own_moved_onto_a_regiments_building_stays_close_to_it_still_moving() {
        // Off a corner, at a side from far off, and at a slant from close
        // by.
        for from in [[-9.2, -11.2], [-14.0, 0.5], [-8.0, -3.0]] {
            let facing = [0.0, -1.0];
            let mut w = truck_by_a_block(facing, from);
            let within = organization(99, "hq", 7, member(98, BLOCK, 2.0));
            w.buildings[0].organization = Some(Box::new(within));
            let soft = data::Shape::Circle { radius: 1.0 };
            w.triggers.organization_soft = std::sync::Arc::new([("hq".into(), soft)].into());
            let onto = Command::MoveOnto {
                organization: 0,
                piece: Piece::Building(0),
            };
            w.apply(7, onto).unwrap();
            // The regiment's position is its aim, wherever it comes from.
            assert_eq!(w.sent_to(0), BLOCK);
            run(&mut w, 20.0);
            // Close enough by its soft bounding radius of 1.677 and the
            // regiment's of 1: a look or the building stopped it there.
            let at = w.units[0].position;
            let off = distance(at, BLOCK);
            assert!(off < 7.677 && off > 5.65, "{from:?}: {off}");
            // There it stands, its order standing and showing as moving.
            run(&mut w, 150.0);
            assert_eq!(w.units[0].position, at, "{from:?}");
            assert!(!w.units[0].driving());
            assert_eq!(w.organizations[0].task.follow, Some(Piece::Building(0)));
            assert_eq!(w.activity(0), "mind_moving");
            assert!(w.stranded().is_empty(), "{:?}", w.stranded());
            // A new order moves it off.
            let away = Command::Move {
                organization: 0,
                to: map::from_local(BLOCK, facing, [-15.0, -15.0]),
                facing: None,
            };
            w.apply(7, away).unwrap();
            run(&mut w, 20.0);
            assert!(distance(w.units[0].position, BLOCK) > 15.0);
            assert_eq!(w.activity(0), "mind_resting");
        }
    }

    #[test]
    fn a_unit_on_its_own_aims_at_the_buildings_position_with_no_room_on_its_outline() {
        // A shed against the side of the house the tank comes at.
        let buildings = [house(6.0, [40.0, 50.0]), house(4.0, [38.0, 45.0])];
        let mut w = with_buildings(tanks(&[[38.0, 10.0]]), &buildings);
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Building(0),
        };
        w.apply(7, onto).unwrap();
        // That counts only from its first look on the way.
        assert_eq!(w.sent_to(0), [38.0, 47.0]);
        run(&mut w, 2.0);
        assert_eq!(w.sent_to(0), [40.0, 50.0]);
    }

    #[test]
    fn a_unit_standing_on_the_nearest_point_of_a_building_is_in_the_way() {
        // One standing just outside the side the first tank comes at.
        let tanks = tanks(&[[38.0, 10.0], [38.0, 46.5]]);
        let mut w = with_buildings(tanks, &[house(6.0, [40.0, 50.0])]);
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Building(0),
        };
        w.apply(7, onto).unwrap();
        assert_eq!(w.sent_to(0), [38.0, 47.0]);
        run(&mut w, 2.0);
        assert_eq!(w.sent_to(0), [40.0, 50.0]);
        // On the move, it's in nobody's way.
        w.units[1].take(vec![[70.0, 46.5]], false);
        w.units[1].speed = 0.1;
        assert!(w.units[1].driving());
        let around = crate::bumping::Surroundings::new(&w);
        assert!(w.room_beside(&around, 0, [38.0, 47.0], crate::Target::Building(0)));
    }

    #[test]
    fn a_unit_on_its_own_stops_close_to_a_thing_that_moves_and_follows_it() {
        let mut w = tanks(&[[40.0, 10.0], [40.0, 40.0]]);
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(7, onto).unwrap();
        // Aimed at the point of its soft shape, 3 long, nearest the tank.
        assert_eq!(w.sent_to(0), [40.0, 38.5]);
        run(&mut w, 30.0);
        // The gap between their soft bounding circles, of 1.7 each, under 5.
        let gap = distance(w.centre(0), w.centre(1)) - 3.4;
        assert!(gap < 5.0 && gap > 2.0, "{gap}");
        assert!(!w.units[0].driving());
        assert_eq!(w.organizations[0].task.follow, Some(Piece::Organization(1)));
        let away = Command::Move {
            organization: 1,
            to: [40.0, 70.0],
            facing: None,
        };
        w.apply(7, away).unwrap();
        run(&mut w, 40.0);
        let gap = distance(w.centre(0), w.centre(1)) - 3.4;
        assert!(w.centre(0)[1] > 55.0 && gap < 5.0, "{gap}");
        assert!(!w.units[0].driving());
    }

    /// A tank at `at` going north along a route planned to `aim`, where
    /// the one ahead of it at 40,40 was then, which drives east at `speed`.
    fn close_behind(at: [f32; 2], aim: [f32; 2], speed: f32) -> crate::World {
        let mut w = tanks(&[at, [40.0, 40.0]]);
        // Round, so each one's position is the aim of a move onto it.
        for unit in &mut w.units {
            unit.fighter_mut().soft = data::Shape::Circle { radius: 1.0 };
        }
        let organization = &mut w.organizations[0];
        organization.task.follow = Some(Piece::Organization(1));
        (organization.position, organization.route_end) = (aim, Some(aim));
        organization.travelling = true;
        organization.moving_in = organization.current_formation();
        w.units[0].take(vec![aim, [at[0], at[1] + 30.0]], true);
        (w.units[0].facing, w.units[0].speed) = ([0.0, 1.0], 2.0);
        w.units[1].take(vec![[70.0, 40.0]], false);
        (w.units[1].facing, w.units[1].speed) = ([1.0, 0.0], speed);
        w
    }

    fn look(w: &mut crate::World, why: Look) -> bool {
        let around = Surroundings::new(w);
        w.look_beside(&around, 0, why)
    }

    #[test]
    fn a_unit_on_its_own_close_to_a_driving_thing_goes_along_with_it() {
        // `movement#going-along-with-thing`: faster than it can go itself,
        // for a point a second ahead of the thing.
        let mut w = close_behind([36.0, 35.0], [40.0, 40.0], 3.0);
        w.units[0].acceleration = 0.0;
        assert!(look(&mut w, Look::Due));
        let leg = w.units[0].course.leg.unwrap();
        assert_eq!((leg.heading, leg.aim), ([1.0, 0.0], [43.0, 40.0]));
        assert!(leg.along && !leg.snapped);
        assert_eq!(w.units[0].look, 1.0);
        // Till its next look it takes no notice of the thing stopping, and
        // keeps its distance to the side.
        w.units[1].halt();
        w.units[0].facing = [1.0, 0.0];
        run(&mut w, 0.5);
        assert_eq!(w.units[0].speed, 3.0);
        assert!(near(w.units[0].position, [37.5, 35.0]));
        // Which has it stop, its route kept.
        run(&mut w, 0.6);
        assert!(w.units[0].moving() && !w.units[0].driving());
        assert_eq!(w.units[0].speed, 0.0);
        assert_eq!(w.activity(0), "mind_moving");
    }

    #[test]
    fn it_faces_the_things_way_at_once_only_from_a_leg_it_faced_at_once() {
        for snapped in [false, true] {
            let mut w = close_behind([36.0, 35.0], [40.0, 40.0], 2.0);
            w.units[0].turn_radius = 3.0;
            w.units[0].take_leg(0.1);
            w.units[0].course.leg.as_mut().unwrap().snapped = snapped;
            assert!(look(&mut w, Look::Due));
            w.tick();
            assert_eq!(w.units[0].facing == [1.0, 0.0], snapped);
        }
    }

    #[test]
    fn its_route_is_dropped_once_the_things_too_far_from_where_it_was_planned_to() {
        // `movement#going-along-ends`: with a gap of 4.5 between them the
        // thing may have moved 1.72.
        for (moved, along) in [(1.0, true), (2.0, false)] {
            let mut w = close_behind([40.0, 33.5], [40.0 - moved, 40.0], 2.0);
            assert!(look(&mut w, Look::Due));
            assert_eq!(w.units[0].moving(), along, "{moved}");
            assert_eq!(w.units[0].course.leg.is_some_and(|l| l.along), along);
            let aim = if along {
                [40.0 - moved, 40.0]
            } else {
                [40.0, 40.0]
            };
            assert_eq!(w.sent_to(0), aim);
            // With none it stands, though the thing drives on, until the
            // gap's 5.
            if !along {
                run(&mut w, 0.9);
                assert_eq!(w.units[0].position, [40.0, 33.5]);
                run_until(&mut w, 10.0, |w| w.units[0].driving());
                assert!(!w.in_reach(0, Piece::Organization(1)));
            }
        }
    }

    #[test]
    fn level_with_the_thing_it_goes_along_with_it_uses_its_route_up() {
        // Well ahead of it, it's level at every step.
        let mut w = close_behind([45.0, 36.0], [40.0, 40.0], 2.0);
        w.units[0].course.path[1] = [60.0, 36.0];
        assert!(look(&mut w, Look::Due));
        assert_eq!(w.units[0].course.path.len(), 2);
        w.tick();
        assert_eq!(w.units[0].course.path.len(), 1);
        run(&mut w, 0.5);
        assert!(!w.units[0].moving() && w.units[0].course.beside);
    }

    #[test]
    fn out_of_reach_again_it_takes_up_its_route_at_the_speed_it_had() {
        let mut w = close_behind([40.0, 35.0], [40.0, 40.0], 3.0);
        assert!(look(&mut w, Look::Due));
        // Away from it, yet still by where its route was planned to.
        w.units[0].position = [40.0, 30.0];
        assert!(look(&mut w, Look::Due));
        let unit = &w.units[0];
        assert!(unit.course.leg.is_none() && unit.course.path.len() == 2);
        assert_eq!((unit.from, unit.course.matched), ([40.0, 30.0], Some(3.0)));
        w.units[0].acceleration = 0.0;
        w.tick();
        assert_eq!(w.units[0].speed, 3.0);
        // One that had stopped goes at its own.
        w.units[0].position = [40.0, 35.0];
        w.units[1].halt();
        assert!(look(&mut w, Look::Due));
        w.units[0].position = [40.0, 30.0];
        assert!(look(&mut w, Look::Due));
        w.tick();
        assert_eq!(w.units[0].speed, 2.0);
    }

    #[test]
    fn blocked_going_along_it_tries_again_unless_it_had_planned_no_route() {
        // `movement#going-along-blocked`
        for straight in [false, true] {
            let mut w = close_behind([36.0, 35.0], [40.0, 40.0], 2.0);
            w.units[0].course.straight = straight;
            w.units[0].facing = [1.0, 0.0];
            assert!(look(&mut w, Look::Due));
            let rock = data::Shape::Circle { radius: 1.0 };
            w.scenery = vec![map::Obstacle::new([37.85, 35.0], [0.0, 1.0], rock)];
            w.tick();
            assert!(w.units[0].blocked.is_some());
            assert_eq!(w.units[0].position, [36.0, 35.0]);
            assert_eq!(w.units[0].moving(), !straight);
            assert_eq!(w.units[0].course.beside, straight);
            w.tick();
            assert_eq!(w.units[0].blocked.is_some(), !straight);
        }
    }

    #[test]
    fn standing_close_enough_it_stands_there_still_once_loaded() {
        let mut w = close_behind([40.0, 35.0], [40.0, 40.0], 2.0);
        w.units[1].halt();
        assert!(look(&mut w, Look::Due));
        assert!(w.units[0].moving() && w.units[0].course.beside);
        assert_eq!(w.halted(0), Some(crate::Halted::Beside));
        // Its order given back as a save's are, it sets off afresh, but
        // for one saved standing.
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        for stood in [false, true] {
            w.apply(7, onto.clone()).unwrap();
            assert!(w.units[0].driving());
            let saved = map::Underway {
                speed: (!stood).then_some(2.0),
                ..Default::default()
            };
            w.resume_underway(&std::collections::HashMap::from([(w.units[0].id, saved)]));
            assert_eq!(w.units[0].driving(), !stood);
        }
        let at = w.units[0].position;
        run(&mut w, 3.0);
        assert_eq!(w.units[0].position, at);
    }

    #[test]
    fn running_out_of_route_close_enough_it_stops_rather_than_planning_again() {
        let mut w = close_behind([40.0, 35.0], [40.0, 40.0], 2.0);
        w.units[1].halt();
        // Short of the thing, where its route ends.
        w.units[0].course.path = vec![[40.0, 35.1]];
        (w.units[0].look, w.units[0].ways) = (1.0, 1);
        w.tick();
        let unit = &w.units[0];
        assert!(!unit.moving() && unit.course.beside);
        assert_eq!((unit.ways, unit.speed), (1, 0.0));
    }

    #[test]
    fn in_a_group_its_aim_is_its_place_round_the_thing() {
        let mut w = tanks(&[[40.0, 10.0], [40.0, 40.0], [44.0, 10.0]]);
        let onto = |organization| Command::MoveOnto {
            organization,
            piece: Piece::Organization(1),
        };
        let orders = vec![onto(0), onto(2)];
        let group = Command::Group {
            orders,
            selection: None,
        };
        w.apply(7, group).unwrap();
        let aims = [0, 2].map(|r| w.group_aim(r).expect("a place in the group"));
        assert_ne!(aims[0], aims[1]);
        let around = Surroundings::new(&w);
        for (r, aim) in [0, 2].into_iter().zip(aims) {
            let u = w.leader_unit(r).unwrap();
            assert_eq!(w.aim_at_look(&around, u, Piece::Organization(1)), aim);
        }
    }

    #[test]
    fn it_stops_once_the_thing_it_goes_along_with_is_gone() {
        let mut w = close_behind([40.0, 35.0], [40.0, 40.0], 2.0);
        assert!(look(&mut w, Look::Due));
        w.units[1].die(0.0);
        run(&mut w, 0.2);
        assert!(!w.underway(0));
        assert_eq!(w.organizations[0].task.follow, None);
    }

    #[test]
    fn a_regiments_driving_by_its_own_position_heading_and_slowest_member() {
        let mut w = pair();
        let onto = Piece::Organization(1);
        assert_eq!(w.driven(onto), None);
        move_to(&mut w, 1, 1, [40.0, 40.0]);
        run(&mut w, 1.0);
        // However slow its order has it go.
        w.organizations[1].task.ordered_speed = Some(0.5);
        let (at, facing, speed) = w.driven(onto).unwrap();
        assert_eq!((at, speed), (w.organizations[1].banner.at, 2.0));
        assert!(near(facing, [1.0, 0.0]));
        // A fight on the way interrupts it.
        w.organizations[1].engaged.push(Piece::Organization(0));
        assert_eq!(w.driven(onto), None);
    }

    #[test]
    fn a_unit_ordered_onto_a_slow_thing_it_is_close_to_keeps_by_it() {
        let mut w = tanks(&[[40.0, 30.0], [40.0, 37.0]]);
        w.units[1].speed_max = 0.3;
        move_to(&mut w, 7, 1, [40.0, 70.0]);
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(7, onto).unwrap();
        let mut along = 0;
        for _ in 0..16 * 60 {
            w.tick();
            along += i32::from(w.units[0].course.leg.is_some_and(|l| l.along));
        }
        // Some of the way beside it, and never far off.
        assert!(along > 16, "{along}");
        let gap = distance(w.centre(0), w.centre(1)) - 3.4;
        assert!(w.centre(1)[1] > 50.0 && gap < 7.0, "{gap}");
        assert_eq!(w.organizations[0].task.follow, Some(Piece::Organization(1)));
    }

    #[test]
    fn it_drives_on_to_the_end_of_its_route_though_what_its_moved_onto_comes_its_way() {
        let mut w = pair();
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        order(&mut w, 1, onto);
        let towards = Command::Move {
            organization: 1,
            to: [10.0, 10.0],
            facing: None,
        };
        order(&mut w, 1, towards);
        run_until(&mut w, 10.0, |w| w.in_reach(0, Piece::Organization(1)));
        // Within reach well short of where it's headed, nobody tells it
        // to stop.
        let headed = w.sent_to(0);
        assert!(distance(w.centre(0), headed) > 5.0);
        run(&mut w, 2.0);
        assert!(w.underway(0));
        assert_eq!(w.sent_to(0), headed);
        // It stands where its route ran out while the other's in reach,
        // or goes back after it once it's out of it.
        run(&mut w, 30.0);
        assert!(!w.underway(0));
        assert!(w.in_reach(0, Piece::Organization(1)));
    }

    #[test]
    fn moved_onto_a_building_it_stops_short_and_is_done() {
        let w = battle(&[1], vec![soldier(Vec::new())], at_war());
        let mut w = with_buildings(w, &[building(9, 1, [10.0, 50.0])]);
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Building(0),
        };
        w.apply(1, onto).unwrap();
        run(&mut w, 30.0);
        let gap = distance(w.centre(0), [10.0, 50.0]);
        assert!(gap <= 10.8 && gap > 5.0, "{gap}");
        assert_eq!(w.organizations[0].task.follow, None);
        assert!(w.resting(0));
    }

    #[test]
    fn moved_onto_a_regiments_building_its_order_stays() {
        let w = battle(&[1], vec![soldier(Vec::new())], at_war());
        let mut w = with_buildings(w, &[building(9, 1, [10.0, 50.0])]);
        let within = organization(99, "hq", 1, member(98, [10.0, 50.0], 2.0));
        w.buildings[0].organization = Some(Box::new(within));
        w.units[0].shape = Some(data::Shape::Circle { radius: 0.5 });
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Building(0),
        };
        w.apply(1, onto).unwrap();
        run(&mut w, 40.0);
        // The building, 6 square, is in its way: it drives to the first spot
        // short of it, a tile at a time, and stands there at rest
        // ([movement#move-target-in-the-way]).
        //
        // [movement#move-target-in-the-way]: ../../../docs/spec/movement.toml
        let gap = 50.0 - w.centre(0)[1];
        assert!((3.5..6.5).contains(&gap), "{gap}");
        assert_eq!(w.organizations[0].task.follow, Some(Piece::Building(0)));
        assert!(!w.underway(0) && w.resting(0));
        assert!(!w.organizations[0].travelling);
        assert_eq!(w.organizations[0].route_end, None);
    }

    #[test]
    fn a_formation_chosen_as_its_leader_is_stopped_in_reach_is_taken_up() {
        let mut w = pair();
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        order(&mut w, 1, onto);
        run_until(&mut w, 30.0, |w| w.in_reach(0, Piece::Organization(1)));
        w.units[0].halt();
        w.organizations[0].hand_out = true;
        assert!(w.look_at_company(0));
        assert!(w.organizations[0].hand_out && w.organizations[0].route_end.is_none());
        run(&mut w, 2.0);
        assert!(!w.organizations[0].hand_out);
    }

    #[test]
    fn a_regiment_already_in_reach_never_sets_off() {
        let w = battle(
            &[1, 1],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        let mut w = with_buildings(w, &[building(9, 1, [10.0, 18.0])]);
        w.organizations[0].entrenched = Some(Vec::new());
        // Its men stand off from its own position, which is where it is.
        w.units[0].position = [11.0, 10.0];
        for piece in [Piece::Building(0), Piece::Organization(1)] {
            let onto = Command::MoveOnto {
                organization: 0,
                piece,
            };
            w.apply(1, onto).unwrap();
            run(&mut w, 3.0);
            assert_eq!(w.organizations[0].banner.at, [10.0, 10.0]);
            assert!(w.entrenched(0), "{piece:?}");
            assert_eq!(w.organizations[0].route_end, None);
            // Done with a building, it still keeps to a regiment.
            let kept = matches!(piece, Piece::Organization(_)).then_some(piece);
            assert_eq!(w.organizations[0].task.follow, kept);
        }
    }

    #[test]
    fn regiments_moved_onto_one_thing_stop_on_the_side_each_came_from() {
        let w = battle(
            &[1, 1],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        let mut w = with_buildings(w, &[building(9, 1, [40.0, 40.0])]);
        for (r, at) in [(0, [10.0, 40.0]), (1, [70.0, 40.0])] {
            w.units[r].position = at;
            put_organization(&mut w, r, at);
        }
        for organization in 0..2 {
            let onto = Command::MoveOnto {
                organization,
                piece: Piece::Building(0),
            };
            w.apply(1, onto).unwrap();
        }
        run(&mut w, 30.0);
        let (west, east) = (w.centre(0), w.centre(1));
        assert!(west[0] < 40.0 && east[0] > 40.0, "{west:?} {east:?}");
        for at in [west, east] {
            let gap = distance(at, [40.0, 40.0]);
            assert!(gap <= 10.8 && gap > 5.0, "{gap}");
        }
    }

    #[test]
    fn nothing_moves_onto_what_is_gone() {
        let mut w = pair();
        let onto = |piece| Command::MoveOnto {
            organization: 0,
            piece,
        };
        w.units[1].die(0.0);
        assert_eq!(
            w.apply(1, onto(Piece::Organization(1))),
            Err(Refused::Unable)
        );
    }
}
