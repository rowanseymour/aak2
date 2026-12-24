//! What the terrain things stand on does to them: the properties it gives
//! them and the speed it holds them to.

use tgdata::{Id, TerrainEffect};
use tgmap::{TerrainIndex, Tile, TileTerrain};

use crate::{Target, World};

/// The property everything that can move has, whatever its template says.
const MOBILE: &str = "mobile";

/// The speed limit a mountain gives, before [`slowest`] raises it.
///
/// [`slowest`]: tgdata::TerrainRules::slowest
const MOUNTAIN_LIMIT: f32 = 0.0001;

impl World {
    /// Looks at the terrain under every organization that can move and under
    /// its members. A regiment's is that under its own position, which
    /// trails its leader on the march, and a member with it, as supply
    /// judges that, shares it: only a straggler has that of its own tile.
    /// What an organization can't move for, such as being unpacked, keeps
    /// what it had.
    pub(crate) fn stand(&mut self) {
        for r in 0..self.organizations.len() {
            let organization = &self.organizations[r];
            if organization.unpacked_into.is_some()
                || organization.speed <= 0.0
                || self.destroyed(r)
            {
                continue;
            }
            let at = match self.lone(r) {
                true => self.leader_position(r),
                false => organization.banner.at,
            };
            let under = self.tile_terrains.at(at);
            // Again every time: who's left to qualify changes too.
            let gained = self.gained(r, under);
            let organization = &mut self.organizations[r];
            organization.terrain = under;
            organization.terrain_properties = gained;
            for p in 0..self.organizations[r].units.len() {
                let organization = &self.organizations[r];
                let u = organization.units[p];
                if !self.units[u].alive() {
                    continue;
                }
                let own = self.tile_terrains.at(self.units[u].position);
                let leads = Some(p) == organization.pacer;
                let with = own == under || leads || self.judged_with(u);
                self.units[u].terrain = if with { under } else { own };
            }
        }
    }

    /// The properties an organization gains from terrain: those any member
    /// left, or the organization itself, has what they need.
    fn gained(&self, r: usize, terrain: TerrainIndex) -> Vec<Id> {
        let listed = &self.tile_terrains.get(terrain).properties;
        if listed.is_empty() {
            return Vec::new();
        }
        let members = self.survivors(r).map(|u| &self.units[u].template);
        let templates: Vec<&Id> = (members.chain([&self.organizations[r].template])).collect();
        let gained = listed
            .iter()
            .filter(|p| templates.iter().any(|t| self.gains(t, p)));
        gained.cloned().collect()
    }

    /// Whether things of a template that can move have what a terrain's
    /// property needs.
    fn gains(&self, template: &Id, property: &Id) -> bool {
        let Some(effect) = self.rules.terrain_rules.effects.get(property) else {
            return false;
        };
        let kind = self.rules.kinds.get(template);
        let has = |p: &Id| {
            p.as_str().eq_ignore_ascii_case(MOBILE)
                || kind.is_some_and(|k| k.properties.contains(p))
        };
        effect.requires.iter().all(has)
    }

    /// What shields `t` from harm: its terrain properties' effects, and
    /// `shelter`, what else it holds (from [`World::shelter`]).
    pub(crate) fn protection<'a>(
        &'a self,
        t: Target,
        shelter: &'a TerrainEffect,
    ) -> Vec<&'a TerrainEffect> {
        let mut out = self.terrain_effects(t);
        out.push(shelter);
        out
    }

    /// What the properties `t` holds for a time, by its stance, from its
    /// organization's level and entrenchment or its own as a hero, and its
    /// side's technologies on its kind, add to its resistance, past its
    /// template's own, which its fighter has already. A property held
    /// more than one way counts once.
    pub(crate) fn shelter(&self, t: Target) -> TerrainEffect {
        let effects = &self.rules.combat_effects;
        let (owner, template) = self.owner_and_template(t.into()).expect("not a prop");
        let (held, on) = (self.timed_on(t), self.weighed(t));
        let mut ids = self.bearing_ids(effects, |e| &e.requires, owner, template, held, &on, false);
        let more: Vec<&Id> = match t {
            Target::Unit(u) => {
                let r = self.units[u].organization;
                let one = [
                    self.level_property(r),
                    self.hero_level_property(u),
                    self.stance_property(u),
                ];
                (one.into_iter().flatten())
                    .chain(self.entrenched_on(u))
                    .collect()
            }
            Target::Building(b) => (self.buildings[b].unpacked_from)
                .and_then(|r| self.level_property(r))
                .into_iter()
                .collect(),
        };
        for p in more {
            if !ids.contains(&p) {
                ids.push(p);
            }
        }
        let own = self
            .rules
            .kinds
            .get(template)
            .map_or(&[][..], |k| &k.properties);
        let borne = (ids.into_iter())
            .filter(|p| !own.contains(p))
            .filter_map(|p| effects.get(p));
        TerrainEffect {
            resists: borne.flat_map(|e| e.resists.iter().cloned()).collect(),
            ..TerrainEffect::default()
        }
    }

    /// What the terrain properties a target holds do: for a unit, those it
    /// has what they need of its organization's terrain and its own.
    pub(crate) fn terrain_effects(&self, t: Target) -> Vec<&TerrainEffect> {
        let Target::Unit(u) = t else {
            return Vec::new();
        };
        let unit = &self.units[u];
        let mut held: Vec<&Id> = Vec::new();
        for terrain in [self.organizations[unit.organization].terrain, unit.terrain] {
            for p in &self.tile_terrains.get(terrain).properties {
                if !held.contains(&p) && self.gains(&unit.template, p) {
                    held.push(p);
                }
            }
        }
        let effects = &self.rules.terrain_rules.effects;
        held.into_iter().filter_map(|p| effects.get(p)).collect()
    }

    /// The fastest the terrain a unit is on lets it go, where it holds it
    /// back at all.
    pub(crate) fn speed_limit(&self, u: usize) -> Option<f32> {
        let limit = self.own_limit(self.tile_terrains.get(self.units[u].terrain))?;
        (!self.unlimited(u)).then_some(limit.max(self.rules.terrain_rules.slowest))
    }

    /// The speed limit `terrain` itself gives, however low: that of the last
    /// of its properties to have one, whoever that property is for.
    fn own_limit(&self, terrain: &TileTerrain) -> Option<f32> {
        let effects = &self.rules.terrain_rules.effects;
        let limits = terrain.properties.iter().rev();
        match terrain.mountain {
            true => Some(MOUNTAIN_LIMIT),
            false => limits.filter_map(|p| effects.get(p)?.speed_limit).next(),
        }
    }

    /// What a step from one tile to the next costs the unit at `u`'s route
    /// beyond its length ([movement#route-step-cost]).
    ///
    /// [movement#route-step-cost]: ../../../docs/spec/movement.toml
    pub(crate) fn slowing_costs(&self, u: usize) -> impl Fn(Tile, Tile) -> f32 + '_ {
        let top = self.unit_speed(u);
        let free = self.unlimited(u);
        let terrains = self.tile_terrains.all().iter();
        let limits: Vec<f32> = terrains
            .map(|t| self.own_limit(t).filter(|_| !free))
            .map(|limit| limit.unwrap_or(f32::INFINITY))
            .collect();
        let limit = move |tile| limits[self.tile_terrains.of(tile).index()];
        let penalty = self.rules.terrain_rules.slowing_cost;
        move |from, to| {
            let (speed, next) = (top.min(limit(from)), limit(to));
            match next < speed {
                true => penalty * speed / next,
                false => 0.0,
            }
        }
    }

    /// Whether no terrain holds back the unit at `u`: its template or its
    /// organization's is free of speed limits, or its organization has, for a
    /// time or by a technology on it, a property that frees it.
    fn unlimited(&self, u: usize) -> bool {
        let unit = &self.units[u];
        let rules = &self.rules.terrain_rules;
        let organization = &self.organizations[unit.organization];
        let timed = (self.handed_down(unit.organization))
            .chain(&unit.properties)
            .map(|h| &h.property);
        let technologies = self.technologies_of(organization.owner);
        let things = self.weighed(Target::Unit(u));
        let on = |p: &&Id| {
            (self.gains(&organization.template, p) || self.gains(&unit.template, p))
                && self.keeps_side_copy(organization.owner, &things, p)
        };
        rules.free.contains(&unit.template)
            || rules.free.contains(&organization.template)
            || (timed.chain(technologies.filter(on))).any(|p| rules.unlimited.contains(p))
    }
}

#[cfg(test)]
mod tests {

    use crate::combat::damage;
    use crate::testing::*;
    use std::collections::HashMap;

    use tgdata::{Id, TerrainEffect};
    use tgmap::{Domain, Pathing, Tile};

    use crate::{Held, Target, World};

    /// Forest, whose first property is for infantry and whose second for
    /// vehicles, and the rules those properties work by.
    fn forest() -> (tgmap::TileTerrain, tgdata::TerrainRules) {
        let forest = tgmap::TileTerrain {
            properties: vec![Id::from("forest_infantry"), Id::from("forest_vehicles")],
            mountain: false,
            water: false,
        };
        let infantry = TerrainEffect {
            requires: vec![Id::from("infantry")],
            defense: 4.0,
            resists: vec![(Id::from("gunfire"), 0.5)],
            speed_limit: Some(1.5),
        };
        let vehicles = TerrainEffect {
            requires: vec![Id::from("mobile"), Id::from("vehicle")],
            defense: 0.0,
            resists: vec![(Id::from("gunfire"), -0.2)],
            speed_limit: Some(1.0),
        };
        let rules = tgdata::TerrainRules {
            effects: HashMap::from([
                (Id::from("forest_infantry"), infantry),
                (Id::from("forest_vehicles"), vehicles),
            ]),
            unlimited: vec![Id::from("trailblazing")],
            ..tgdata::TerrainRules::default()
        };
        (forest, rules)
    }

    #[test]
    fn terrain_holds_everyone_on_it_to_its_last_propertys_speed_limit() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let (forest, rules) = forest();
        (w.tile_terrains, w.rules.terrain_rules) =
            (tgmap::TileTerrains::uniform(20, forest), rules);
        w.rules
            .kinds
            .insert(Id::from("soldier"), kind(&["infantry"]));
        let to = [10.0, 30.0];
        move_to(&mut w, 7, 0, to);
        run(&mut w, 1.0);
        // The vehicles' limit, though they're infantry.
        assert!(w.units.iter().all(|u| u.speed == 1.0));
        // Never below the lowest there is.
        w.rules.terrain_rules.slowest = 1.25;
        w.tick();
        assert!(w.units.iter().all(|u| u.speed == 1.25));
        // A mountain's is the lowest there is.
        let mountain = tgmap::TileTerrain {
            properties: Vec::new(),
            mountain: true,
            water: false,
        };
        (w.tile_terrains, w.rules.terrain_rules.slowest) =
            (tgmap::TileTerrains::uniform(20, mountain), 0.5);
        run(&mut w, 0.2);
        assert!(w.units.iter().all(|u| u.speed == 0.5));
        // Unless its organization has, for a time, a property free of limits,
        w.organizations[0].properties.push(Held {
            property: Id::from("trailblazing"),
            until: f32::INFINITY,
            by: None,
        });
        w.tick();
        assert!(w.units.iter().all(|u| u.speed == 2.0));
        // but not one it keeps from its members,
        w.rules.kept_from_members.insert(Id::from("trailblazing"));
        w.tick();
        assert!(w.units.iter().all(|u| u.speed == 0.5));
        w.rules.kept_from_members.clear();
        w.organizations[0].properties.clear();
        w.tick();
        assert!(w.units.iter().all(|u| u.speed == 0.5));
        // its side a technology that is, on those it's for,
        w.grant(7, Id::from("trailblazing"));
        w.tick();
        assert!(w.units.iter().all(|u| u.speed == 0.5));
        let anyone = TerrainEffect::default();
        (w.rules.terrain_rules.effects).insert(Id::from("trailblazing"), anyone);
        w.tick();
        assert!(w.units.iter().all(|u| u.speed == 2.0));
        w.technologies.clear();
        // or its template is.
        w.rules.terrain_rules.free.insert(Id::from("squad"));
        w.tick();
        assert!(w.units.iter().all(|u| u.speed == 2.0));
    }

    #[test]
    fn a_routes_step_onto_slower_ground_costs_more() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let (forest, rules) = forest();
        w.rules.terrain_rules = rules;
        w.tile_terrains = tgmap::TileTerrains::uniform(20, tgmap::TileTerrain::default());
        let mountain = tgmap::TileTerrain {
            mountain: true,
            ..tgmap::TileTerrain::default()
        };
        let [open, wood, deeper, rock] = [0, 1, 2, 3].map(|x| Tile::new(x, 0));
        w.tile_terrains.set(wood, forest.clone());
        w.tile_terrains.set(deeper, forest);
        w.tile_terrains.set(rock, mountain);
        let top = w.unit_speed(0);
        let cost = w.slowing_costs(0);
        assert_eq!(cost(open, wood), 0.71 * top);
        // Once for each step into it, not for going on through or out of it.
        assert_eq!((cost(wood, deeper), cost(wood, open)), (0.0, 0.0));
        // From the slower ground's own limit, and without the floor.
        assert_eq!(cost(deeper, rock), 0.71 / 0.0001);
        drop(cost);
        w.rules.terrain_rules.free.insert(Id::from("squad"));
        assert_eq!(w.slowing_costs(0)(open, wood), 0.0);
    }

    #[test]
    fn a_route_keeps_to_faster_ground_unless_thats_the_longer_way() {
        // A wall across the map with a gap either side of where the unit
        // stands, the nearer one wooded.
        let mut pathing = Pathing::uniform(20, Domain::Land);
        for x in (0..20).filter(|x| ![6, 10].contains(x)) {
            pathing.set_blocked(Tile::new(x, 8));
        }
        let mut w = world(pathing);
        let (forest, rules) = forest();
        w.rules.terrain_rules = rules;
        w.tile_terrains = tgmap::TileTerrains::uniform(20, tgmap::TileTerrain::default());
        w.tile_terrains.set(Tile::new(6, 8), forest);
        w.units[0].position = Tile::new(7, 4).centre();
        let to = Tile::new(7, 12).centre();
        let through = |w: &World, x| {
            let gap = Tile::new(x, 8).centre();
            let points = w.way(0, to);
            let from = w.units[0].position;
            let mut legs = vec![from];
            legs.extend(points.iter().rev());
            legs.windows(2).any(|l| {
                let t = (gap[1] - l[0][1]) / (l[1][1] - l[0][1]);
                (0.0..=1.0).contains(&t) && Tile::at(crate::lerp(l[0], l[1], t)) == Tile::new(x, 8)
            })
        };
        assert!(through(&w, 10));
        w.rules.terrain_rules.slowing_cost = 0.1;
        assert!(through(&w, 6));
    }

    #[test]
    fn a_regiments_terrain_is_under_its_own_position_not_its_leader() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let (forest, rules) = forest();
        w.rules.terrain_rules = rules;
        w.tile_terrains = tgmap::TileTerrains::uniform(20, tgmap::TileTerrain::default());
        w.organizations[0].control_range = 10.0;
        w.tile_terrains.set(Tile::at(w.units[0].position), forest);
        // Trailing its leader, the regiment's position is off the forest.
        w.organizations[0].banner.at = [10.0, 6.0];
        w.stand();
        assert_eq!((w.speed_limit(0), w.speed_limit(1)), (None, None));
    }

    #[test]
    fn members_share_their_organizations_terrain_unless_they_straggle() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let (forest, rules) = forest();
        w.rules.terrain_rules = rules;
        w.tile_terrains = tgmap::TileTerrains::uniform(20, tgmap::TileTerrain::default());
        w.rules
            .kinds
            .insert(Id::from("soldier"), kind(&["infantry"]));
        // Under the second only, who with no control range is on his own:
        // the leader always counts as with it.
        w.units[1].position = [13.0, 10.0];
        w.tile_terrains
            .set(Tile::at(w.units[1].position), forest.clone());
        w.stand();
        let held = |w: &World, u| w.terrain_effects(Target::Unit(u)).len();
        assert_eq!((held(&w, 0), held(&w, 1)), (0, 1));
        // What it holds adds to its defence.
        for unit in &mut w.units {
            unit.fighter = Some(soldier(vec![]));
        }
        let raised = |u| (w.defense(Target::Unit(u))).map(|(now, plain)| now - plain);
        assert_eq!((raised(0), raised(1)), (Some(0.0), Some(4.0)));
        assert!(w.organizations[0].terrain_properties.is_empty());
        assert_eq!((w.speed_limit(0), w.speed_limit(1)), (None, Some(1.0)));
        w.organizations[0].control_range = 10.0;
        w.stand();
        assert_eq!((held(&w, 1), w.speed_limit(1)), (0, None));
        // Under the organization's own position, which gains only what a
        // member can.
        let at = w.organizations[0].banner.at;
        w.tile_terrains.set(Tile::at(at), forest);
        w.stand();
        assert_eq!((held(&w, 0), held(&w, 1)), (1, 1));
        assert_eq!(
            w.organizations[0].terrain_properties,
            [Id::from("forest_infantry")]
        );
        // Which follows who's left in it.
        w.rules
            .kinds
            .insert(Id::from("soldier"), kind(&["vehicle"]));
        w.stand();
        assert_eq!(
            w.organizations[0].terrain_properties,
            [Id::from("forest_vehicles")]
        );
        w.rules
            .kinds
            .insert(Id::from("soldier"), kind(&["infantry"]));
        w.stand();
        // Unpacked, it keeps what it had wherever that leaves it.
        w.organizations[0].unpacked_into = Some(0);
        w.tile_terrains = tgmap::TileTerrains::uniform(20, tgmap::TileTerrain::default());
        w.stand();
        assert_eq!(
            w.organizations[0].terrain_properties,
            [Id::from("forest_infantry")]
        );
    }

    #[test]
    fn terrain_properties_add_to_defence_and_resistance() {
        let (_, rules) = forest();
        let effect = |id: &str| &rules.effects[&Id::from(id)];
        let hit = |ground: &[&TerrainEffect]| {
            damage(
                &main_damage(&rifle(12.0, 12.0)),
                &soldier(vec![]),
                ground,
                1.0,
                Default::default(),
            )
        };
        assert_eq!(hit(&[]), 12.0);
        assert!((hit(&[effect("forest_infantry")]) - 4.0).abs() < 1e-5);
        assert!((hit(&[effect("forest_vehicles")]) - 14.4).abs() < 1e-5);
        let both = [effect("forest_infantry"), effect("forest_vehicles")];
        assert!((hit(&both) - 5.6).abs() < 1e-5);
    }
}
