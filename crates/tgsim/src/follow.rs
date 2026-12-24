//! Organizations moved onto something, keeping near it.

use tgmap::Obstacle;

use crate::bumping::Surroundings;
use crate::geometry::{bounding_radius, distance};
use crate::{EXACT_REACH, PURSUIT_DRIFT, Piece, World, drifted, heading, within};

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
        let here = self.centre(r);
        let there = match self.lone(r) {
            true => self.lone_aim(r, piece),
            false => self.middle(piece),
        };
        let way = heading(here, there);
        let way = way.unwrap_or(self.organizations[r].facing);
        match (self.in_reach(r, piece), self.group_aim(r)) {
            (true, _) => (here, way),
            (false, Some(aim)) => (aim, way),
            (false, None) => (there, way),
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
            Piece::Building(_) if self.can_move(piece) => self.middle(piece),
            Piece::Building(b) => self.outline_aim(b, self.centre(r)),
            Piece::Organization(e) => match self.pacer_unit(e).filter(|_| self.lone(e)) {
                Some(v) => self.unit_outline_aim(v, self.centre(r)),
                None => self.middle(piece),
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
    /// it was moved onto. A regiment is by its own position, which trails
    /// its leader, with the thing in its control zone, as an attack has
    /// it ([movement#regiment-onto-thing]). A unit on its own is close
    /// enough to a thing that can move by the gap between their soft
    /// bounding circles, and never to a building in no regiment, which
    /// only arriving ends its move onto ([movement#lone-unit-onto-thing]).
    ///
    /// [movement#regiment-onto-thing]: ../../../docs/spec/movement.toml
    /// [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
    fn in_reach(&self, r: usize, piece: Piece) -> bool {
        if self.lone(r) {
            return self.can_move(piece) && self.lone_gap(r, piece) < CLOSE_ENOUGH;
        }
        let reach = self.reach_of(r);
        let there = match piece {
            Piece::Organization(e) => self.organizations[e].banner.at,
            Piece::Building(b) => self.buildings[b].position,
        };
        within(self.organizations[r].banner.at, there, reach) && self.pursued_in_control(r, piece)
    }

    /// The gap between a unit on its own, the organization at `r`, and
    /// `piece`, by its soft bounding circle and that of another unit on
    /// its own, or of a regiment, which is its template's.
    fn lone_gap(&self, r: usize, piece: Piece) -> f32 {
        let thing = self.soft_of(piece);
        distance(self.centre(r), self.middle(piece)) - self.lone_soft(r) - thing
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
        let unit = self.pacer_unit(r).filter(|_| self.lone(r));
        unit.and_then(|u| self.soft_shape(u))
            .map_or(0.0, bounding_radius)
    }

    /// Has the unit at `u`, on its own and stopped by something while
    /// close enough to the thing that can move it was moved onto, stay
    /// where it is, its order standing. Whether it did.
    pub(crate) fn stays_close_enough(&mut self, u: usize) -> bool {
        let r = self.units[u].organization;
        let Some(piece) = self.company(r) else {
            return false;
        };
        if !self.lone(r) || !self.in_reach(r, piece) {
            return false;
        }
        let (here, facing) = (self.centre(r), self.units[u].facing);
        self.send(r, here, facing);
        true
    }

    /// Whether the organization at `r` keeps company with something: moved
    /// onto it, with no fight on, and both still there. What it was moved
    /// onto is forgotten once gone.
    fn company(&mut self, r: usize) -> Option<Piece> {
        let piece = self.organizations[r].task.follow?;
        if self.destroyed(r) {
            return None;
        }
        if self.left(piece) {
            self.organizations[r].task.follow = None;
            return None;
        }
        self.organizations[r].engaged.is_empty().then_some(piece)
    }

    /// Has each unit on its own moved onto something see to it at its
    /// looks ([movement#lone-unit-onto-thing]). Onto a building in no
    /// regiment, it plans again whenever its aim has changed, and is done
    /// once it has arrived or given up. Onto a thing that
    /// [can move](Self::can_move), it stops once
    /// close enough and sets off again after what's moved
    /// [`PURSUIT_DRIFT`] off where it was headed, by the gap left
    /// between them. A regiment sees to it at its
    /// [looks](Self::look_at_company).
    ///
    /// [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
    pub(crate) fn keep_company(&mut self) {
        for r in 0..self.organizations.len() {
            let Some(piece) = self.company(r).filter(|_| self.lone(r)) else {
                continue;
            };
            let Some(u) = self.pacer_unit(r) else {
                continue;
            };
            let moving = self.underway(r);
            let follows = self.can_move(piece);
            if !follows && !moving {
                self.organizations[r].task.follow = None;
                continue;
            }
            // Standing, it looks once a second.
            let looks = match moving {
                true => self.units[u].look == 0.0,
                false => self.on_beat(r),
            };
            if !looks {
                continue;
            }
            let here = self.centre(r);
            let (to, facing) = self.near(r, piece);
            // With no room on a point of the thing's outline for
            // something else, the thing's own position is its aim
            // ([movement#move-to-thing-aim]).
            //
            // [movement#move-to-thing-aim]: ../../../docs/spec/movement.toml
            let middle = self.middle(piece);
            let left_out = match piece {
                Piece::Building(b) => self.buildings[b].obstacle.is_some().then_some(b),
                Piece::Organization(_) => None,
            };
            let outline = to != middle && to != here;
            let to = match outline && !self.room_at(&Surroundings::new(self), u, to, left_out) {
                true => middle,
                false => to,
            };
            let headed = self.sent_to(r);
            match piece {
                Piece::Building(_) if !follows => {
                    let moved = (to[0] - headed[0]).abs().max((to[1] - headed[1]).abs());
                    if moved < NEW_AIM {
                        continue;
                    }
                    // With a new aim it's judged for arrival before it
                    // plans.
                    if self.got_to(u, to, EXACT_REACH) {
                        self.send(r, here, facing);
                        self.organizations[r].task.follow = None;
                    } else {
                        self.send(r, to, facing);
                    }
                }
                _ if self.in_reach(r, piece) => {
                    if moving {
                        self.send(r, here, facing);
                    }
                }
                _ => {
                    // By how far it has to go, less its own soft
                    // bounding radius and, aimed at the thing's
                    // position, the thing's.
                    let thing = match to == middle {
                        true => self.soft_of(piece),
                        false => 0.0,
                    };
                    let gap = (distance(here, to) - self.lone_soft(r) - thing).max(0.0);
                    let off = distance(headed, to);
                    if off * off > PURSUIT_DRIFT * gap * gap {
                        self.send(r, to, facing);
                    }
                }
            }
        }
    }

    /// Has the regiment at `r`, at a look, see to what it was moved onto
    /// before anything else ([movement#regiment-onto-thing]): within
    /// reach it stops where it is, done with a building, its look over
    /// if that stopped a move, which this returns; otherwise it sets off
    /// again after what's
    /// moved [`PURSUIT_DRIFT`](crate::PURSUIT_DRIFT) off where it was
    /// headed. One whose group is timing its arrival carries on to its
    /// place.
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
            // Only a move under way or yet to be planned is stopped: one
            // standing looks on as usual.
            let organization = &mut self.organizations[r];
            let moving = organization.route_end.is_some() || organization.task.pending.is_some();
            organization.task.pending = None;
            if moving {
                let (here, facing) = (self.centre(r), self.organizations[r].facing);
                self.send_now(r, here, facing);
            }
            if matches!(piece, Piece::Building(_)) {
                self.organizations[r].task.follow = None;
            }
            return moving;
        }
        let (to, facing) = self.near(r, piece);
        if drifted(self.sent_to(r), to, self.centre(r)) {
            self.send(r, to, facing);
        }
        false
    }
}

#[cfg(test)]
mod tests {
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
    fn moved_onto_a_regiment_it_rests_near_it_and_follows_it_off() {
        let mut w = pair();
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, onto).unwrap();
        run(&mut w, 30.0);
        // It stops within 0.6 of its control range of 18, short of the
        // regiment, and rests there.
        let gap = distance(w.centre(0), w.centre(1));
        assert!(gap <= 10.8 && gap > 5.0, "{gap}");
        assert!(!w.underway(0));
        assert_eq!(w.state(0), Some(tgdata::RESTING));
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
        // trailing out of reach, it isn't there yet.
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
                m.shape = Some(tgdata::Shape::Circle { radius: 0.8 });
                m.fighter = Some(tgdata::Fighter {
                    soft: tgdata::Shape::Rect {
                        width: 1.6,
                        height: 3.0,
                    },
                    ..soldier(Vec::new())
                });
                organization(1 + i as u32, "tank", 7, m)
            })
            .collect();
        let pathing = tgmap::Pathing::uniform(40, tgmap::Domain::Land);
        crate::World::from_organizations(crate::Sides::default(), pathing, &orgs)
    }

    /// A house of player 7's, `size` square, at `at`.
    fn house(size: f32, at: [f32; 2]) -> tgmap::Building {
        let mut house = building(9, 7, at);
        let shape = tgdata::Shape::Rect {
            width: size,
            height: size,
        };
        let o = house.obstacle.as_mut().unwrap();
        (o.shape, o.soft) = (shape, shape);
        (house.fighter.soft, house.fighter.target) = (shape, shape);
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
        let from = tgmap::from_local(BLOCK, facing, from);
        let mut w = with_buildings(tanks(&[from]), &[block]);
        w.units[0].shape = Some(tgdata::Shape::Circle { radius: 0.65 });
        w.units[0].fighter_mut().soft = tgdata::Shape::Rect {
            width: 1.5,
            height: 3.0,
        };
        w.units[0].speed_max = 3.0;
        w
    }

    const BLOCK: [f32; 2] = [40.0, 50.0];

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
                let [across, along] = tgmap::to_local(BLOCK, facing, w.units[0].position);
                // How far it draws back once the corner has stopped it.
                met |= along > -5.5;
                if met && across < -5.0 {
                    furthest = furthest.max(-along);
                }
                let aim = tgmap::to_local(BLOCK, facing, w.sent_to(0));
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
            // Against that side by its blocking circle of 0.65, its move
            // over. Meeting the side square, which way along it it goes
            // round turns on how squarely it faces it.
            let [across, along] = tgmap::to_local(BLOCK, facing, w.units[0].position);
            assert!(along <= -5.65 && along > -5.85, "{facing:?}: {along}");
            assert!((-6.5..5.0).contains(&across), "{facing:?}: {across}");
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
            let soft = tgdata::Shape::Circle { radius: 1.0 };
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
            assert!(!w.underway(0));
            assert_eq!(w.organizations[0].task.follow, Some(Piece::Building(0)));
            assert_eq!(w.activity(0), "mind_moving");
            assert!(w.stranded().is_empty(), "{:?}", w.stranded());
            // A new order moves it off.
            let away = Command::Move {
                organization: 0,
                to: tgmap::from_local(BLOCK, facing, [-15.0, -15.0]),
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
        assert!(!w.underway(0));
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
        assert!(!w.underway(0));
    }

    #[test]
    fn it_stops_as_soon_as_whatever_its_moved_onto_comes_its_way() {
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
        run(&mut w, 7.0);
        // Within reach well short of where it set off for, it's stopped
        // at its first look after.
        assert!(distance(w.centre(0), w.centre(1)) <= 10.8);
        assert!(w.organizations[0].position[1] < 25.0);
        assert!(!w.underway(0));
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
    fn nothing_moves_onto_itself_or_what_is_gone() {
        let mut w = pair();
        let onto = |piece| Command::MoveOnto {
            organization: 0,
            piece,
        };
        let itself = onto(Piece::Organization(0));
        assert_eq!(w.apply(1, itself), Err(Refused::Unable));
        w.units[1].die(0.0);
        assert_eq!(
            w.apply(1, onto(Piece::Organization(1))),
            Err(Refused::Unable)
        );
    }
}
