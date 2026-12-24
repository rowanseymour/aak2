//! Telling how a unit's move stands, for working out why one isn't
//! getting anywhere.

use crate::{Blocker, World};

/// How a unit's move stands as of the last tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    /// The waypoints still ahead of it, the next first; none with nowhere
    /// to go.
    pub route: Vec<[f32; 2]>,
    /// Where it's to stop, until it has or has given up.
    pub goal: Option<[f32; 2]>,
    /// World units a second it's travelling at.
    pub speed: f32,
    /// What was in the way of the step it tried last tick, which it didn't
    /// take.
    pub blocked: Option<Blocker>,
    /// The units standing in its way that it's driving through, by their
    /// ids, each with the game time it does till.
    pub through: Vec<(u32, f32)>,
    /// Why it's standing rather than driving its route, if it's kept from it.
    pub halted: Option<Halted>,
}

/// Why a unit stands rather than driving its route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Halted {
    /// It's using an ability.
    Using,
    /// Its organization is waiting for the rest of its group.
    Group,
    /// It's waiting behind a slower unit going its way, for this many
    /// seconds more.
    Behind(f32),
    /// It's ahead of its place in its regiment's formation, waiting for
    /// the place to come.
    Place,
}

impl World {
    /// How the move of the unit at `u` stands.
    pub fn motion(&self, u: usize) -> Motion {
        let unit = &self.units[u];
        let through = unit.ignoring.iter();
        Motion {
            route: unit.course.path.iter().rev().copied().collect(),
            goal: unit.course.goal,
            speed: unit.travel_speed(),
            blocked: unit.blocked,
            through: through.map(|&(v, till)| (self.units[v].id, till)).collect(),
            halted: self.halted(u),
        }
    }

    /// Why the unit at `u` stands rather than driving its route, if it's
    /// kept from it.
    pub fn halted(&self, u: usize) -> Option<Halted> {
        let unit = &self.units[u];
        let course = &unit.course;
        let own = unit.astray.is_some() || unit.errand.is_some();
        // In the order a tick has each keep it standing.
        if unit.in_air() {
            None
        } else if unit.in_use(self.time) {
            Some(Halted::Using)
        } else if self.waiting_for_group(unit.organization) && !own {
            Some(Halted::Group)
        } else if course.path.is_empty() {
            None
        } else if course.wait > 0.0 {
            Some(Halted::Behind(course.wait))
        } else if course.pace <= 0.0 {
            Some(Halted::Place)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use tgdata::Shape;
    use tgmap::{Domain, Pathing, Tile};

    use super::*;
    use crate::testing::*;

    /// Lone tanks of player 7's at each of `at`, facing +y, in a corridor
    /// of land up x = 8 to 12 with water either side.
    fn tanks(at: &[[f32; 2]]) -> World {
        let orgs: Vec<_> = (at.iter().enumerate())
            .map(|(i, &p)| {
                let mut m = member(10 + i as u32, p, 2.0);
                (m.template, m.shape) = ("tank".into(), Some(Shape::Circle { radius: 1.0 }));
                organization(1 + i as u32, "tank", 7, m)
            })
            .collect();
        let mut pathing = Pathing::uniform(20, Domain::Naval);
        for y in 0..20 {
            for x in 4..6 {
                pathing.set(Tile::new(x, y), Domain::Land);
            }
        }
        World::from_organizations(crate::Sides::default(), pathing, &orgs)
    }

    #[test]
    fn a_unit_with_nowhere_to_go_has_no_route() {
        let w = tanks(&[[10.0, 10.0]]);
        let motion = w.motion(0);
        assert!(motion.route.is_empty());
        assert_eq!((motion.goal, motion.blocked), (None, None));
        assert_eq!((motion.speed, motion.halted), (0.0, None));
    }

    #[test]
    fn a_driving_unit_tells_its_route_next_point_first() {
        let mut w = tanks(&[[10.0, 10.0]]);
        move_to(&mut w, 7, 0, [10.0, 22.0]);
        run(&mut w, 2.0);
        let motion = w.motion(0);
        assert_eq!(motion.goal, Some([10.0, 22.0]));
        assert_eq!(motion.route.last(), Some(&[10.0, 22.0]));
        assert!(motion.speed > 0.0);
        assert_eq!((motion.blocked, motion.halted), (None, None));
    }

    #[test]
    fn a_blocked_unit_tells_what_blocked_it_and_what_it_then_drives_through() {
        let mut w = tanks(&[[10.0, 10.0], [10.0, 14.0]]);
        move_to(&mut w, 7, 0, [10.0, 22.0]);
        run_until(&mut w, 10.0, |w| w.motion(0).blocked.is_some());
        assert_eq!(w.motion(0).blocked, Some(Blocker::Unit(1)));
        run_until(&mut w, 10.0, |w| !w.motion(0).through.is_empty());
        let through = w.motion(0).through;
        assert_eq!(through.len(), 1);
        assert_eq!(through[0].0, w.units[1].id);
        assert!(through[0].1 > w.time);
        // Driving on through it, nothing blocks its step.
        run_until(&mut w, 10.0, |w| w.motion(0).blocked.is_none());
    }

    #[test]
    fn a_unit_using_an_ability_stands_for_it() {
        let mut w = tanks(&[[10.0, 10.0]]);
        w.units[0].used_till = w.time + 1.0;
        assert_eq!(w.motion(0).halted, Some(Halted::Using));
    }
}
