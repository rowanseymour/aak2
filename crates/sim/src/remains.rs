//! What's still on the map: the dead and destroyed until their remains are
//! taken off.

use data::{ANY_DAMAGE, BLEEDING, Death, Id};

use crate::{Left, State, World};

/// When a dead thing's remains start to sink and are taken off the map,
/// in game time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Remains {
    pub sinking: f32,
    pub gone: f32,
}

impl World {
    /// The seconds the remains of a thing made from `template` lie rotting,
    /// then sink.
    fn remains_seconds(&self, template: &Id) -> [f32; 2] {
        let seconds = self
            .rules
            .remains
            .get(template)
            .copied()
            .unwrap_or([0.0; 2]);
        seconds.map(|s| s.max(0.0))
    }

    /// The remains `template`'s thing leaves from `from`.
    fn remains_from(&self, template: &Id, from: f32) -> Remains {
        let [rot, sink] = self.remains_seconds(template);
        Remains {
            sinking: from + rot,
            gone: from + rot + sink,
        }
    }

    /// The remains of the unit at `u`, once it's died and its death has
    /// played.
    pub fn unit_remains(&self, u: usize) -> Option<Remains> {
        let unit = &self.units[u];
        let died = unit
            .died
            .filter(|_| unit.left.is_none() && !unit.in_air())?;
        // One killed in the air starts again as it comes down.
        let start = (died + unit.dying).max(unit.landed.unwrap_or(0.0));
        Some(self.remains_from(&unit.template, start))
    }

    /// The remains of the building at `b`, once it's destroyed and, if
    /// that was on its way down, it's landed.
    pub fn building_remains(&self, b: usize) -> Option<Remains> {
        let building = &self.buildings[b];
        match building.state {
            State::Destroyed(_) if building.descent.is_some() => None,
            State::Destroyed(fell) => {
                let start = fell.max(building.landed.unwrap_or(0.0));
                Some(self.remains_from(&building.template, start))
            }
            _ => None,
        }
    }

    /// The game time the unit at `u` is taken off the map, if it's to be.
    fn unit_gone_at(&self, u: usize) -> Option<f32> {
        match self.units[u].left {
            Some(Left::Unpacked(t) | Left::Disbanded(t) | Left::Replaced(t)) => Some(t),
            None => self.unit_remains(u).map(|r| r.gone),
        }
    }

    /// The game time the building at `b`'s remains are taken off the map,
    /// for one destroyed.
    pub(crate) fn remains_gone_at(&self, b: usize) -> Option<f32> {
        self.building_remains(b).map(|r| r.gone)
    }

    /// Whether the unit at `u` is on the map, dying or not: it's come into
    /// being, falling under its parachute or down, and hasn't been taken
    /// off.
    pub fn unit_on_map(&self, u: usize) -> bool {
        let unit = &self.units[u];
        let made = !unit.awaited || unit.descent.is_some();
        made && self.unit_gone_at(u).is_none_or(|t| self.time < t)
    }

    /// Picks the death the unit at `u` plays as it dies, by the last hit
    /// an enemy dealt it, and how long it takes, from the animations of
    /// the stance it's drawn in. If that's one it's leaving, it takes the
    /// stance it dies into as the death starts, playing that stance's
    /// namesake of it, or failing one its first; with no death to start,
    /// it never does. An aircraft plays none, whatever its data gives it.
    pub(crate) fn pick_death(&mut self, u: usize) {
        (self.units[u].death, self.units[u].dying) = (None, 0.0);
        if self.rules.aircraft.contains_key(&self.units[u].template) {
            return;
        }
        let (filter, damage) =
            (self.units[u].struck).map_or((BLEEDING, 0.0), |s| (s.filter, s.damage));
        let (into, now) = self.dying_stance(u);
        let unit = &self.units[u];
        let drawn = match now {
            true => into.as_ref(),
            false => unit.stance.as_ref(),
        };
        let set = self.animations_in(u, drawn);
        let deaths = set.map_or(&[][..], |s| s.deaths.as_slice());
        let fits = |d: &&Death| d.filter == ANY_DAMAGE || d.filter == filter;
        let kept: Vec<Death> = match deaths {
            [only] => [only].into_iter().filter(fits).cloned().collect(),
            _ => {
                let met = || deaths.iter().filter(fits).filter(|d| d.threshold <= damage);
                let top = met().map(|d| d.threshold).fold(f32::NEG_INFINITY, f32::max);
                met().filter(|d| d.threshold == top).cloned().collect()
            }
        };
        let death = match kept.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            _ => crate::pick_weighted(&kept, |d| d.weight, self.chance()).cloned(),
        };
        let Some(death) = death else {
            if now {
                self.units[u].stance = into;
            }
            return;
        };
        let played = match !now {
            true => {
                let theirs = self
                    .animations_in(u, into.as_ref())
                    .map(|s| s.deaths.as_slice());
                let theirs = theirs.unwrap_or_default();
                (theirs.iter().find(|d| d.ids == death.ids))
                    .or(theirs.first())
                    .map_or(death.ids.clone(), |d| d.ids.clone())
            }
            false => death.ids.clone(),
        };
        let unit = &mut self.units[u];
        unit.stance = into;
        unit.death = Some(played);
        unit.dying = death.length.max(0.0);
    }

    /// Whether the organization at `r` is on the map: one with no body of
    /// its own leaves as its last member dies, but not as it unpacks.
    pub(crate) fn organization_on_map(&self, r: usize) -> bool {
        self.organizations[r].unpacked_into.is_some() || !self.destroyed(r)
    }

    /// Whether the building at `b` still counts as there: on the map, or
    /// taken off while a side still has a picture of it standing.
    pub(crate) fn building_exists(&self, b: usize) -> bool {
        self.building_on_map(b) || !self.buildings[b].pictured.is_empty()
    }

    /// Whether the building at `b` is still there, remains and all.
    pub fn building_on_map(&self, b: usize) -> bool {
        match self.buildings[b].state {
            State::Standing | State::Disabled => true,
            State::Packed(..) | State::Sold(_) => false,
            State::Destroyed(_) => {
                let falling = self.buildings[b].descent.is_some();
                falling || self.remains_gone_at(b).is_some_and(|t| self.time < t)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::*;
    use crate::{Left, State};
    use data::{ANY_DAMAGE, Death, Id};

    fn death(filter: i32, threshold: f32, length: f32) -> Death {
        Death {
            ids: Id::from(format!("die{length}")),
            filter,
            threshold,
            weight: 1.0,
            length,
        }
    }

    /// What the unit at 0 dies playing, as the last hit it took was.
    fn dies(deaths: Vec<Death>, struck: Option<(i32, f32)>) -> f32 {
        let mut w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
        w.rules
            .animation_sets
            .insert("soldier".into(), plays(deaths));
        if let Some((filter, damage)) = struck {
            hit_by(&mut w, 0, 1);
            let s = w.units[0].struck.as_mut().unwrap();
            (s.filter, s.damage) = (filter, damage);
        }
        w.pick_death(0);
        w.units[0].dying
    }

    #[test]
    fn a_death_is_picked_by_the_last_hit() {
        // One alone plays whatever the damage, if its kind fits.
        assert_eq!(dies(vec![death(0, 25.0, 1.0)], Some((0, 1.0))), 1.0);
        assert_eq!(dies(vec![death(0, 0.0, 1.0)], Some((2, 50.0))), 0.0);
        // Of several, the one for the most damage the hit reaches.
        let several = || vec![death(2, 0.0, 1.0), death(2, 25.0, 2.0), death(0, 0.0, 3.0)];
        assert_eq!(dies(several(), Some((2, 30.0))), 2.0);
        assert_eq!(dies(several(), Some((2, 10.0))), 1.0);
        assert_eq!(dies(several(), Some((1, 10.0))), 0.0);
        // Never hit, it bleeds to death, which only one for any fits.
        assert_eq!(dies(several(), None), 0.0);
        assert_eq!(dies(vec![death(ANY_DAMAGE, 0.0, 4.0)], None), 4.0);
        // Those as good as each other are picked between.
        let even = vec![death(2, 0.0, 1.0), death(2, 0.0, 2.0)];
        assert!([1.0, 2.0].contains(&dies(even, Some((2, 5.0)))));
    }

    #[test]
    fn an_aircraft_plays_no_death_whatever_its_data_gives_it() {
        let mut w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
        w.rules
            .animation_sets
            .insert("soldier".into(), plays(vec![death(ANY_DAMAGE, 0.0, 4.0)]));
        let plane = data::Aircraft {
            height: 15.0,
            taxi_height: 1.0,
            taxi_speed: 3.0,
            taxi_scale: 0.4,
            turn_radius: 8.0,
            bank_factor: 0.0,
        };
        w.rules.aircraft.insert("soldier".into(), plane);
        w.pick_death(0);
        assert_eq!((w.units[0].death.clone(), w.units[0].dying), (None, 0.0));
    }

    #[test]
    fn remains_start_lying_once_the_death_has_played() {
        let mut w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
        w.rules.remains.insert("soldier".into(), [1.0, 1.0]);
        w.units[0].died = Some(0.0);
        w.units[0].death = Some(Id::from("die1"));
        w.units[0].dying = 1.0;
        w.time = 3.0 - crate::TICK;
        assert!(w.unit_on_map(0));
        w.time = 3.0;
        assert!(!w.unit_on_map(0));
    }

    #[test]
    fn one_killed_in_the_air_lies_from_the_later_of_his_landing_and_his_deaths_end() {
        // `combat#paratrooper-death-animation`
        let gone = |killed: f32, length: f32, lands: f32| {
            let mut w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
            w.rules.remains.insert("soldier".into(), [5.0, 3.0]);
            (w.units[0].died, w.units[0].landed) = (Some(killed), Some(lands));
            w.units[0].dying = length;
            w.unit_remains(0).expect("down").gone
        };
        assert!((gone(1.0, 3.0, 4.9) - 12.9).abs() < 1e-4);
        assert!((gone(3.0, 3.0, 4.9) - 14.0).abs() < 1e-4);
    }

    #[test]
    fn the_dead_lie_until_their_remains_are_taken_off() {
        let mut w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
        w.rules.remains.insert("soldier".into(), [1.0, 1.0]);
        w.units[0].died = Some(0.0);
        assert!(w.unit_on_map(0) && !w.organization_on_map(0));
        w.time = 2.0 - crate::TICK;
        assert!(w.unit_on_map(0));
        w.time = 2.0;
        assert!(!w.unit_on_map(0));
        // What leaves without dying goes at once.
        w.units[1].left = Some(Left::Disbanded(w.time));
        assert!(!w.unit_on_map(1));
        w.units[1].left = None;
        w.units[1].awaited = true;
        assert!(!w.unit_on_map(1));
    }

    #[test]
    fn a_building_destroyed_out_of_sight_lasts_while_a_side_remembers_it() {
        let house = building(9, 2, [40.0, 10.0]);
        let mut w = with_buildings(battle(&[1, 2], vec![soldier(vec![])], at_war()), &[house]);
        w.rules.remains.insert("house".into(), [0.5, 0.5]);
        let sight = |w: &mut crate::World, range| {
            let sight = data::Sight { range, remote: 0.0 };
            w.rules.sights.insert(Id::from("squad"), sight);
        };
        sight(&mut w, 40.0);
        w.set_fog(data::FogSetting::Full);
        w.tick();
        sight(&mut w, 5.0);
        w.tick();
        w.buildings[0].state = State::Destroyed(w.time);
        run(&mut w, 2.0);
        assert!(!w.building_on_map(0));
        assert_eq!(w.by_id(9), Some(crate::targets::Thing::Building(0)));
        // Its name stays taken while it's remembered.
        w.triggers.names.push(("Barn".into(), 9));
        assert!(w.name_taken("barn"));
        // Its owner saw it go; the side that didn't, and its ally sharing
        // its sight, remember it.
        assert_eq!(
            w.buildings[0].pictured.keys().copied().collect::<Vec<_>>(),
            [1, 3]
        );
        sight(&mut w, 40.0);
        w.tick();
        assert_eq!(w.by_id(9), None);
        assert!(!w.name_taken("barn"));
    }

    #[test]
    fn a_building_sold_out_of_sight_is_remembered_as_dead() {
        let house = building(9, 2, [40.0, 10.0]);
        let mut w = with_buildings(battle(&[1, 2], vec![soldier(vec![])], at_war()), &[house]);
        let sight = |w: &mut crate::World, range| {
            let sight = data::Sight { range, remote: 0.0 };
            w.rules.sights.insert(Id::from("squad"), sight);
        };
        sight(&mut w, 40.0);
        w.set_fog(data::FogSetting::Full);
        w.tick();
        sight(&mut w, 5.0);
        w.tick();
        w.buildings[0].state = State::Sold(w.time);
        w.tick();
        assert!(!w.building_on_map(0));
        let found = w.by_id(9);
        assert_eq!(found, Some(crate::targets::Thing::Building(0)));
        assert!(w.dying(found.unwrap()));
    }

    #[test]
    fn a_destroyed_building_is_on_the_map_until_its_remains_sink_away() {
        let house = building(9, 2, [40.0, 10.0]);
        let mut w = with_buildings(battle(&[1, 2], vec![soldier(vec![])], at_war()), &[house]);
        w.rules.remains.insert("house".into(), [0.5, 0.5]);
        w.buildings[0].state = State::Destroyed(w.time);
        // Gone whether or not anyone saw it go.
        w.time = 1.0 - crate::TICK;
        assert!(w.building_on_map(0));
        w.time = 1.0;
        assert!(!w.building_on_map(0));
    }
}
