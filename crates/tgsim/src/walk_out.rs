//! A recruit, or a regiment's replacement member
//! ([supply#replacement-appears]), walking out of the building that made
//! it: once it stops, it makes sure it has room to stand, or moves to
//! where it has ([recruiting#walk-out-room]); and the building or boat it
//! walks out of holding the state `unloading` meanwhile
//! ([triggers#state-holders]).
//!
//! [supply#replacement-appears]: ../../../docs/spec/supply.toml
//! [recruiting#walk-out-room]: ../../../docs/spec/recruiting.toml
//! [triggers#state-holders]: ../../../docs/spec/triggers.toml

use tgmap::Obstacle;

use crate::World;
use crate::summons::rings_round;

/// How many rings of open spots round it a recruit with no room looks
/// through, a world unit apart.
const OPEN_SPOT_RINGS: u32 = 8;

/// The failed room check a recruit doesn't survive.
const LAST_CHECK: u8 = 6;

/// What a building or boat put out that's still walking to its place, as
/// its state `unloading` tells it: held while any is, by a count of them,
/// which a save doesn't keep ([saved-games#load-walking-out]).
///
/// [saved-games#load-walking-out]: ../../../docs/spec/saved-games.toml
#[derive(Debug, Clone, Default)]
pub struct Walkers {
    /// How many it's put out that haven't yet ended their walks, as it
    /// counts them, from none after loading.
    count: usize,
    /// How many were walking out of it when last looked at.
    seen: usize,
    holding: bool,
}

crate::hash::digest!(Walkers {
    count,
    seen,
    holding
});

impl Walkers {
    /// As a save leaves them: holding the state or not, with none counted.
    pub(crate) fn saved(holding: bool) -> Walkers {
        Walkers {
            holding,
            ..Default::default()
        }
    }

    /// Whether it holds the state `unloading`.
    pub fn holding(&self) -> bool {
        self.holding
    }

    /// Counts `n` more put out to walk.
    pub(crate) fn sent(&mut self, n: usize) {
        self.count += n;
        self.seen += n;
        self.holding |= n > 0;
    }

    /// Counts off those that have ended their walks, or died on them,
    /// since it last looked, `walking` being out of it now, letting go of
    /// the state once its count is down to none, even with some it didn't
    /// count, saved walking, still on their way.
    pub(crate) fn look(&mut self, walking: usize) {
        if walking < self.seen {
            self.count = self.count.saturating_sub(self.seen - walking);
            if self.count == 0 {
                self.holding = false;
            }
        }
        self.seen = walking;
    }

    /// Whether there's nothing to look for.
    fn idle(&self) -> bool {
        !self.holding && self.seen == 0
    }
}

impl World {
    /// How many units are walking out of the building or boat whose thing
    /// id is `id`.
    pub(crate) fn walkers_out_of(&self, id: u32) -> usize {
        (self.units.iter())
            .filter(|u| u.alive() && u.moving() && u.walked_out_of == Some(id))
            .count()
    }

    /// Has each building count off what it put out that's ended its walk.
    pub(crate) fn count_walkers_out(&mut self) {
        if self.buildings.iter().all(|b| b.walkers.idle()) {
            return;
        }
        let mut walking = std::collections::HashMap::new();
        for unit in &self.units {
            if let Some(id) = unit.walked_out_of.filter(|_| unit.alive() && unit.moving()) {
                *walking.entry(id).or_insert(0) += 1;
            }
        }
        for building in &mut self.buildings {
            let now = walking.get(&building.id).copied().unwrap_or(0);
            building.walkers.look(now);
        }
    }

    /// Has the unit at `u`, stopped on its walk out, check it has room
    /// where it stands, and if not, go to an open spot near by, or be
    /// destroyed once it's failed too often or there's none.
    pub(crate) fn walked_out(&mut self, u: usize) {
        let unit = &self.units[u];
        let (at, facing) = (unit.position, unit.facing);
        if self.walk_out_room(u, at, true) {
            let unit = &mut self.units[u];
            let rejoins = unit.rejoins;
            (unit.walking_out, unit.walked_out_of, unit.rejoins) = (false, None, false);
            // A replacement member only now goes to its place, or after
            // its regiment if that's on its way.
            if rejoins {
                let r = unit.organization;
                let organization = &self.organizations[r];
                if self.underway(r) {
                    self.go_back(u);
                } else if let Some(p) = organization.slot_of(u) {
                    let (place, facing) = (organization.place_of(p), organization.facing);
                    self.take_place(u, place, facing, true);
                }
            }
            return;
        }
        let checks = unit.walk_out_checks.saturating_add(1);
        self.units[u].walk_out_checks = checks;
        let spot = (checks < LAST_CHECK)
            .then(|| {
                rings_round(at, facing, 1.0, OPEN_SPOT_RINGS)
                    .find(|&p| self.walk_out_room(u, p, false))
            })
            .flatten();
        let Some(spot) = spot else {
            self.kill(u);
            return;
        };
        // Still walking out, so straight there, as it walked so far.
        let unit = &mut self.units[u];
        let walk = (unit.walking_out, unit.walked_out_of, unit.rejoins);
        unit.take(vec![spot], true);
        (unit.walking_out, unit.walked_out_of, unit.rejoins) = walk;
    }

    /// Whether the unit at `u` would have room to stand at `at` as it
    /// faces: its blocking shape on the map, over no tile closed to it,
    /// and clear of buildings and scenery, other units being no obstacle.
    /// `driven`, what it overlapped as its last step of driving began
    /// doesn't count.
    fn walk_out_room(&self, u: usize, at: [f32; 2], driven: bool) -> bool {
        let unit = &self.units[u];
        let Some(shape) = unit.shape.filter(|_| !unit.ethereal) else {
            return true;
        };
        let there = Obstacle::new(at, unit.facing, shape);
        if !self.pathing.on_map(&there) || !self.pathing.ground_for(&there, unit.domain) {
            return false;
        }
        let before = (unit.stepped_from)
            .filter(|_| driven)
            .map(|(position, facing)| Obstacle::new(position, facing, shape));
        self.obstacles()
            .all(|o| !o.blocks(&there) || before.as_ref().is_some_and(|b| o.blocks(b)))
    }
}

#[cfg(test)]
mod tests {
    use tgdata::Shape;
    use tgmap::{Domain, Obstacle, Pathing};

    use crate::testing::*;

    const BODY: Shape = Shape::Circle { radius: 1.0 };

    /// A lone vehicle made inside a house, walking out to `to`.
    fn walking_out(to: [f32; 2]) -> crate::World {
        let mut w = vehicle(0.0, 1.0, None);
        w.units[0].template = "tank".into();
        w.units[0].shape = Some(BODY);
        let house = building(5, 7, [10.0, 11.0]);
        w.pathing.block(house.obstacle.as_ref().unwrap());
        let out_of = house.id;
        w.add_buildings(&[house]);
        w.units[0].take(vec![to], true);
        (w.units[0].walking_out, w.units[0].walked_out_of) = (true, Some(out_of));
        w
    }

    /// Walked out to `to`, then caught under a wall put up where it stopped.
    fn walled_in(to: [f32; 2]) -> crate::World {
        let mut w = walking_out(to);
        run(&mut w, 10.0);
        let unit = &mut w.units[0];
        (unit.walking_out, unit.stepped_from) = (true, None);
        unit.walked_out_of = Some(7);
        let wall = building(3, 3, unit.position);
        w.add_buildings(&[wall]);
        w
    }

    #[test]
    fn a_recruit_with_room_where_it_stops_has_walked_out() {
        let mut w = walking_out([10.0, 20.0]);
        run(&mut w, 10.0);
        assert!(w.units[0].alive() && !w.units[0].walking_out);
        assert_eq!(w.units[0].walk_out_checks, 0);
    }

    #[test]
    fn a_recruit_still_inside_its_building_has_room_there() {
        let mut w = walking_out([10.0, 12.0]);
        run(&mut w, 5.0);
        assert!(w.units[0].alive() && !w.units[0].walking_out);
    }

    #[test]
    fn a_recruit_without_room_moves_to_an_open_spot() {
        let mut w = walled_in([10.0, 20.0]);
        w.walked_out(0);
        assert_eq!(w.units[0].walk_out_checks, 1);
        assert!(w.units[0].moving() && w.units[0].walking_out);
        run(&mut w, 10.0);
        assert!(w.units[0].alive() && !w.units[0].walking_out);
        let wall = w.buildings.last().unwrap().obstacle.clone().unwrap();
        let body = Obstacle::new(w.units[0].position, w.units[0].facing, BODY);
        assert!(!wall.overlaps(&body));
    }

    #[test]
    fn a_recruit_with_no_open_spot_near_is_destroyed() {
        let mut w = walking_out([10.0, 20.0]);
        run(&mut w, 10.0);
        (w.units[0].walking_out, w.units[0].walked_out_of) = (true, Some(7));
        w.pathing = Pathing::uniform(20, Domain::Naval);
        w.walked_out(0);
        assert!(!w.units[0].alive());
    }

    #[test]
    fn a_recruit_failing_its_sixth_check_is_destroyed() {
        let mut w = walled_in([10.0, 20.0]);
        w.units[0].walk_out_checks = 4;
        w.walked_out(0);
        assert!(w.units[0].alive());
        w.units[0].halt();
        w.walked_out(0);
        assert!(!w.units[0].alive());
    }

    /// Walking out to `to` past a strip of water a land unit can't cross.
    fn over_water(to: [f32; 2]) -> crate::World {
        let mut w = walking_out(to);
        for y in 13..17 {
            for x in 0..w.pathing.side as i32 {
                w.pathing.set(tgmap::Tile::new(x, y), Domain::Naval);
            }
        }
        w
    }

    #[test]
    fn a_recruit_walks_out_straight_over_ground_closed_to_it() {
        // `recruiting#walk-out`
        let mut w = over_water([10.0, 20.0]);
        run(&mut w, 10.0);
        let unit = &w.units[0];
        assert!(unit.alive() && !unit.walking_out);
        assert!(crate::distance(unit.position, [10.0, 20.0]) < 0.5);
    }

    #[test]
    fn a_recruit_that_stops_over_water_goes_on_to_the_nearest_land() {
        // `recruiting#walk-out-room`
        let mut w = over_water([10.0, 15.0]);
        run(&mut w, 15.0);
        let unit = &w.units[0];
        assert!(unit.alive() && !unit.walking_out, "{:?}", unit.position);
        let body = Obstacle::new(unit.position, unit.facing, BODY);
        assert!(w.pathing.ground_for(&body, unit.domain));
        assert!(crate::distance(unit.position, [10.0, 15.0]) <= 8.0);
    }

    #[test]
    fn a_recruit_saved_walking_out_carries_on_walking_out_once_loaded() {
        // `saved-games#save-walking-out`, `saved-games#load-walking-out`
        let mut w = walking_out([10.0, 20.0]);
        let house = w.buildings[0].id;
        w.units[0].walk_out_checks = 2;
        run(&mut w, 1.0);
        assert!(w.units[0].walking_out && w.units[0].moving());
        let saved = w.unit_midway(0);
        let deploy = saved.deploy.unwrap();
        assert_eq!(
            (deploy.to, deploy.from, deploy.blocked),
            ([10.0, 20.0], house, 2)
        );

        let mut loaded = walking_out([10.0, 20.0]);
        loaded.units[0].halt();
        (loaded.units[0].position, loaded.units[0].facing) =
            (w.units[0].position, w.units[0].facing);
        let id = loaded.units[0].id;
        loaded.resume_underway(&std::collections::HashMap::from([(id, saved)]));
        // Walking on as any move does, tested and blocking.
        let unit = &loaded.units[0];
        assert!(!unit.walking_out && unit.moving());
        assert_eq!((unit.walked_out_of, unit.walk_out_checks), (Some(house), 2));
        assert!(loaded.walking_out_of(house));
        run(&mut loaded, 10.0);
        let unit = &loaded.units[0];
        assert!(unit.alive() && unit.walked_out_of.is_none());
        assert!(!loaded.walking_out_of(house));
        assert!(crate::distance(unit.position, [10.0, 20.0]) < 0.5);
    }

    #[test]
    fn a_recruit_sent_elsewhere_skips_the_check() {
        let mut w = walking_out([10.0, 20.0]);
        w.units[0].take(vec![[10.0, 11.5]], true);
        assert!(!w.units[0].walking_out);
    }
}
