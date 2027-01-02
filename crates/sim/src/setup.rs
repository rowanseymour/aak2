//! Setting a match up from its map, and adding to it as it's played.

use std::collections::{BTreeMap, HashMap, VecDeque};

use data::Id;
use map::{Domain, Map, Obstacle, Pathing, Role, TerrainIndex, Tile};

use crate::{
    Building, Fate, Fog, Mind, Order, Organization, Outcome, Picture, Rules, Sides, State,
    Supplying, Trailer, Treasury, TurretAim, Unit, World, normalised,
};

/// [`World::holdings`] from each placed object's role, owner and template.
/// Organizations and buildings count in their own right, and what the map
/// left out for lack of room counts for nothing.
pub(crate) fn holdings<'a>(
    things: impl IntoIterator<Item = (Role, Option<u32>, &'a str)>,
) -> Vec<(u32, Id)> {
    (things.into_iter())
        .filter(|(role, ..)| !matches!(role, Role::Crowded | Role::Organization | Role::Building))
        .filter_map(|(_, owner, template)| Some((owner?, Id::from(template))))
        .collect()
}

impl World {
    pub fn new(map: &Map, rules: Rules) -> World {
        let sides = Sides {
            names: BTreeMap::new(),
            computers: BTreeMap::new(),
            people: BTreeMap::new(),
            players: map.players.clone(),
            teams: map.teams.clone(),
        };
        let mut world = World::from_organizations_by(sides, map.pathing.clone(), rules, &[]);
        // A saved game carries on from where it was saved, and what's
        // placed is stamped with that time.
        if let Some(clock) = map.clock {
            world.resume(clock);
        }
        world.sunlight = crate::sunlight::Sunlight::new(&map.sun, world.time);
        for organization in &map.organizations {
            world.add_organization(organization);
        }
        world.add_buildings(&map.buildings);
        world.next_id = world.next_id.max(map.next_id());
        let stored = map.stored_numbers();
        world.number_as_stored(|id| stored.get(&id).copied(), &map.numbers);
        world.raise_stored_organizations();
        world.give_for_good(&map.given);
        world.detach_from_missing();
        world.tile_terrains = map.tile_terrains.clone();
        world.regions = std::sync::Arc::new(map.regions.clone());
        world.scenery = map.scenery.clone();
        world.props = map.props.iter().map(crate::Prop::placed).collect();
        world.clearable = map.clearable.clone();
        world.holdings = holdings(
            map.roles()
                .map(|(t, role)| (role, map::owner(t), t.head.template.as_str())),
        );
        world.settlements = map.settlements.clone();
        world.join_as_stored(map);
        for s in 0..world.settlements.len() {
            world.give_layout(s);
        }
        world.claims = map.claims.clone();
        world.badges = (map.things.iter())
            .filter_map(|t| {
                let badge = usize::try_from(t.hq_badge()?).ok()?;
                let stored = crate::Badge {
                    side: None,
                    badge: Some(badge),
                    nation: None,
                };
                Some((t.head.id, stored))
            })
            .collect();
        world.triggers = crate::Triggers::new(map.triggers.as_ref());
        for line in world.triggers.unheard_speech(&world.rules.sounds) {
            log::error!("the map's triggers play speech {line}, which there's no audio for");
        }
        world.triggers.names = map.named().map(|(n, id)| (n.to_string(), id)).collect();
        world.triggers.objectives = map.objectives.clone().into();
        world.triggers.areas = map.areas.clone().into();
        world.triggers.cameras = map.cameras.clone().into();
        world.triggers.inside = vec![Vec::new(); map.areas.len()];
        world.triggers.organization_soft = std::sync::Arc::new(map.organization_soft.clone());
        for p in &map.players {
            for (t, gained_at) in &p.technologies {
                world.grant_as_saved(p.id, t.clone(), *gained_at);
            }
            world.treasuries.insert(
                p.id,
                Treasury {
                    stockpile: p.stockpile,
                    shortage: None,
                },
            );
        }
        world.grant_from_buildings();
        if map.clock.is_some() {
            world.picture_as_saved(&map.remembered, &map.explored_things);
        }
        world.resume_orders(&map.orders);
        world.resume_underway(&map.underway);
        world.resume_flying(&map.flying);
        world.resume_deliveries(&map.aloft);
        world.resume_boats(&map.afloat);
        world.resume_sorties(&map.aloft, &map.sorties, &map.stocks);
        world.resume_lairs(&map.lairs);
        world.resume_settling(&map.settling);
        world.resume_scores(&map.stats);
        world
    }

    /// Gives sides back the pictures they kept of buildings under the fog
    /// when the game was saved ([saved-games#remembered-views]): a side
    /// that, with its allies, hadn't explored a building loses its
    /// picture, and one that had but kept none takes one as the building
    /// stands ([saved-games#seen-masks]). A picture's health is held to its
    /// most.
    ///
    /// [saved-games#remembered-views]: ../../../docs/spec/saved-games.toml
    /// [saved-games#seen-masks]: ../../../docs/spec/saved-games.toml
    pub(crate) fn picture_as_saved(
        &mut self,
        remembered: &HashMap<u32, Vec<(u32, map::Remembered)>>,
        explored_things: &HashMap<u32, Vec<u32>>,
    ) {
        let players: Vec<(u32, Vec<u32>)> = (self.sides.players.iter())
            .map(|p| (p.id, self.sharing_sight(p.id)))
            .collect();
        for b in 0..self.buildings.len() {
            let max_health = self.building_max_health(b);
            let building = &mut self.buildings[b];
            if let Some(saved) = remembered.get(&building.id) {
                for (player, r) in saved {
                    let picture = Picture {
                        time: r.time,
                        template: r.template.as_str().into(),
                        owner: r.owner,
                        health: r.health.min(r.max_health),
                        max_health: r.max_health,
                    };
                    building.pictured.insert(*player, picture);
                }
            }
            let explored = explored_things.get(&building.id);
            let explored = |p: &u32| explored.is_some_and(|e| e.contains(p));
            let standing = !building.gone();
            for (player, allies) in &players {
                if !allies.iter().any(explored) {
                    building.pictured.remove(player);
                } else if standing && !building.pictured.contains_key(player) {
                    let picture = Picture {
                        time: self.time,
                        template: building.template.clone(),
                        owner: building.owner,
                        health: building.health,
                        max_health,
                    };
                    building.pictured.insert(*player, picture);
                }
            }
        }
    }

    /// What the match is played by, fixed once it's begun.
    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// The last number each side has given a numbered template, by side
    /// and template.
    pub fn numbers(&self) -> &BTreeMap<(u32, Id), u32> {
        &self.numbers
    }

    /// What the match's next chance is drawn from.
    pub fn random_state(&self) -> u32 {
        self.rng
    }

    /// Carries on from a saved game's steps, the game time they brought it
    /// to and its random state.
    fn resume(&mut self, (steps, time, rng): (u64, f32, u32)) {
        (self.steps, self.time, self.rng) = (steps, time, rng);
    }

    /// A world of `organizations` played by the default [`Rules`].
    pub fn from_organizations(
        sides: Sides,
        pathing: Pathing,
        organizations: &[map::Organization],
    ) -> World {
        World::from_organizations_by(sides, pathing, Rules::default(), organizations)
    }

    /// As [`World::from_organizations`], played by `rules`.
    pub fn from_organizations_by(
        sides: Sides,
        pathing: Pathing,
        rules: Rules,
        organizations: &[map::Organization],
    ) -> World {
        // Nothing's hidden until the match sets its fog.
        let fog = Fog::new(pathing.side, data::FogSetting::None);
        let fate = |p: &map::Player| Fate {
            outcome: p.outcome,
            default_defeat: p.default_defeat,
            by_cities: p.won_by_cities,
            resigned: p.resigned,
            resigning: false,
        };
        let fates: BTreeMap<u32, Fate> = sides.players.iter().map(|p| (p.id, fate(p))).collect();
        // A match is over once a side has won or every side has lost,
        // independent sides aside.
        let contending: Vec<Outcome> = (map::sides(&sides.players)).map(|p| p.outcome).collect();
        let over = contending.contains(&Outcome::Won)
            || !contending.is_empty() && !contending.contains(&Outcome::Playing);
        // Folded so a seed differing only in its high half still plays
        // another match.
        let rng = (rules.seed ^ rules.seed >> 32) as u32;
        let mut world = World {
            sides,
            regions: Default::default(),
            pathing,
            rules,
            tile_terrains: map::TileTerrains::default(),
            organizations: Vec::new(),
            units: Vec::new(),
            buildings: Vec::new(),
            deliveries: Vec::new(),
            boats: Vec::new(),
            yards: Vec::new(),
            sorties: Vec::new(),
            next_wave: 0,
            scenery: Vec::new(),
            statics: Default::default(),
            arrivals: 0,
            props: Vec::new(),
            clearable: Vec::new(),
            cleared: Vec::new(),
            timings: Default::default(),
            steps: 0,
            time: 0.0,
            loaded: false,
            next_id: 1,
            joins: BTreeMap::new(),
            next_commission: 0,
            badges: BTreeMap::new(),
            jobs: BTreeMap::new(),
            dens: BTreeMap::new(),
            by_markers: None,
            sieges: None,
            wall_rounds: BTreeMap::new(),
            walls_seen: BTreeMap::new(),
            flying: Vec::new(),
            told: Vec::new(),
            landings: Vec::new(),
            groups: Vec::new(),
            next_group: 0,
            last_groups: BTreeMap::new(),
            technologies: BTreeMap::new(),
            lost: Vec::new(),
            objectives: BTreeMap::new(),
            pools: BTreeMap::new(),
            triggers: crate::Triggers::default(),
            sunlight: Default::default(),
            fates,
            over,
            rng,
            holdings: Vec::new(),
            settlements: Vec::new(),
            claims: Vec::new(),
            treasuries: BTreeMap::new(),
            commanders: BTreeMap::new(),
            tallies: BTreeMap::new(),
            operated: Vec::new(),
            reveals: BTreeMap::new(),
            no_wait: false,
            incoming: Vec::new(),
            watches: Vec::new(),
            summoned: Vec::new(),
            flares: Vec::new(),
            main_land: std::sync::OnceLock::new(),
            notices: Vec::new(),
            deaths: Vec::new(),
            deaths_before: 0,
            dealt: Vec::new(),
            dealt_before: 0,
            requests: BTreeMap::new(),
            things_asked: BTreeMap::new(),
            fog,
            numbers: BTreeMap::new(),
        };
        for organization in organizations {
            world.add_organization(organization);
        }
        world
    }

    /// Adds an organization as the map has it, standing where its members do,
    /// returning its index.
    pub fn add_organization(&mut self, organization: &map::Organization) -> usize {
        self.push_organization(organization, true)
    }

    /// Adds an organization raised during the match, giving it and its members
    /// ids no object has, returning its index.
    pub fn add_new_organization(&mut self, mut organization: map::Organization) -> usize {
        // A lone unit is its own organization, so takes one id.
        let ids = organization.members.len() as u32 + u32::from(!organization.lone());
        organization.renumber(self.take_ids(ids));
        let r = self.add_organization(&organization);
        // Its carriers start with their stocks empty, as airfields put
        // up in play do.
        for u in self.organizations[r].units.clone() {
            self.empty_hangar(crate::Target::Unit(u));
        }
        r
    }

    /// Adds an organization of `template`, one of [`Rules::raisable`], owned by
    /// `owner` and standing in its starting formation around `at` facing
    /// `facing`, returning its index. `None`, with nothing added, for a
    /// template that isn't, an owner the match hasn't got, a place off
    /// the map or a facing that's no direction.
    pub fn raise(
        &mut self,
        template: &Id,
        owner: u32,
        at: [f32; 2],
        facing: [f32; 2],
    ) -> Option<usize> {
        let facing = normalised(facing).filter(|f| f.iter().all(|c| c.is_finite()))?;
        self.sides.player(owner).filter(|_| self.on_map(at))?;
        let mut organization = self.rules.raisable.get(template)?.clone();
        organization.owner = owner;
        organization.place(at, facing);
        Some(self.add_new_organization(organization))
    }

    /// Adds an organization, numbering it if `numbered`.
    pub(crate) fn push_organization(
        &mut self,
        organization: &map::Organization,
        numbered: bool,
    ) -> usize {
        let r = self.organizations.len();
        let first = self.units.len();
        for m in &organization.members {
            let unit = self.new_unit(m, r);
            self.units.push(unit);
        }
        let units: Vec<usize> = (first..self.units.len()).collect();
        let position = match (organization.position, organization.primary) {
            (Some(at), _) => at,
            (None, Some(p)) => self.units[first + p].position,
            (None, None) => self.average(&units),
        };
        let template = organization.template.clone();
        let number = match numbered {
            true => self.next_number(organization.owner, &template),
            false => None,
        };
        self.organizations.push(Organization {
            id: organization.id,
            task: crate::Task::default(),
            template,
            number,
            owner: organization.owner,
            units,
            speed: organization
                .members
                .iter()
                .map(|m| m.speed)
                .fold(f32::INFINITY, f32::min),
            position,
            banner: crate::Banner::at(position),
            crossed: self.time,
            facing: normalised(organization.facing).unwrap_or([0.0, -1.0]),
            formations: organization.formations.clone(),
            formation: organization.formation,
            combat: organization.combat,
            retreat: organization.retreat,
            operational_range: organization.operational_range.unwrap_or(0.0),
            control_range: organization.control_range.unwrap_or(0.0),
            order: Order::Move,
            engaged: Vec::new(),
            joined_tiers: Vec::new(),
            unpacks: organization.unpacks.clone(),
            unpacked_into: None,
            packed_health: 1.0,
            primary: organization.primary,
            slots: organization.slots.clone(),
            locked_bombard: organization.locked_bombard,
            foremost: organization.foremost.clone(),
            design: organization.design.clone(),
            uncommanded: organization.uncommanded,
            hq: organization.hq,
            // Until its first look, so it doesn't start out marked.
            in_supply: true,
            replacing: (organization.members.iter())
                .map(|m| m.lost.unwrap_or(0.0))
                .collect(),
            bombarded: Vec::new(),
            properties: Vec::new(),
            queue: Vec::new(),
            gathering: false,
            arriving: false,
            terrain: TerrainIndex::default(),
            terrain_properties: Vec::new(),
            // Counting from when it's made.
            settled: Some(self.time),
            travelling: false,
            candidates: None,
            route_end: None,
            route: Vec::new(),
            heading: None,
            tries: 0,
            sent: 0.0,
            hand_out: false,
            looks: crate::Looks::default(),
            leader_there: false,
            moving_in: organization.formation,
            rested_in: organization.formation,
            targeted: false,
            given_speed: f32::INFINITY,
            handed: 0.0,
            // The leader the map records, else the primary slot's member,
            // else, with no primary slot, the first.
            leader: (organization.leader)
                .or(organization.primary)
                .or((!organization.members.is_empty()).then_some(0)),
            checked_as: None,
            stage: false,
            stage_area: None,
            resend_places: false,
            turn_to: None,
            group: None,
            group_speed: None,
            taking_part: false,
            entrenched: None,
            morale: 0.0,
            morale_max: 0.0,
            mind: Mind::Steady,
            engaged_before: false,
            experience: 0.0,
            level: 0,
            engaging_before: false,
            efficiency: organization.efficiency.unwrap_or(1.0),
            struck: None,
            broken_places: Vec::new(),
            left_behind: Vec::new(),
            housed: None,
            zone_inside: Default::default(),
        });
        self.set_experience(r, organization.experience);
        self.organizations[r].morale_max = self.maximum_morale(r);
        // A map keeps its share; what's raised starts full.
        let share = organization.morale.clamp(0.0, 1.0);
        self.organizations[r].morale = self.organizations[r].morale_max * share;
        let ids = organization.members.iter().map(|m| m.id);
        self.next_id = ids
            .chain([organization.id])
            .fold(self.next_id, |n, id| n.max(id + 1));
        r
    }

    /// Gives the regiments, and the buildings standing in for them, the
    /// numbers `map` gives them, and has each side carry on counting from
    /// where `map` left it ([messages#saved-numbers]).
    ///
    /// [messages#saved-numbers]: ../../../docs/spec/messages.toml
    fn number_as_stored(
        &mut self,
        number: impl Fn(u32) -> Option<u32>,
        counts: &BTreeMap<(u32, Id), u32>,
    ) {
        for o in &mut self.organizations {
            if let Some(n) = number(o.id) {
                o.number = Some(n);
            }
        }
        for b in &mut self.buildings {
            // The organization it stands in has the number they share.
            let within = b.organization.as_ref().and_then(|o| number(o.id));
            if let Some(n) = within.or_else(|| number(b.id)) {
                b.number = Some(n);
            }
        }
        // A count for a template the game no longer has is dropped.
        let counts = (counts.iter()).filter(|((_, t), _)| self.rules.numbered.contains(t));
        for (key, &n) in counts {
            let count = self.numbers.entry(key.clone()).or_insert(0);
            *count = (*count).max(n);
        }
    }

    /// The next number `owner` gives an organization of `template`, if it's
    /// numbered and a side's.
    fn next_number(&mut self, owner: u32, template: &Id) -> Option<u32> {
        if !self.rules.numbered.contains(template) || self.sides.player(owner).is_none() {
            return None;
        }
        let n = self.numbers.entry((owner, template.clone())).or_insert(0);
        *n += 1;
        Some(*n)
    }

    /// The next number for the organization the building at `b` stands in.
    fn building_number(&mut self, b: usize) -> Option<u32> {
        let building = &self.buildings[b];
        let template = building.organization.as_ref()?.template.clone();
        self.next_number(building.owner, &template)
    }

    /// A unit of the organization at `r`, standing as `m` does.
    pub(crate) fn new_unit(&self, m: &map::Member, r: usize) -> Unit {
        let [x, y] = m.position;
        let facing = normalised(m.facing).unwrap_or([0.0, -1.0]);
        let tile = Tile::at([x, y]);
        // Units start on what they travel on.
        let domain = match self.pathing.passable(tile, Domain::Land)
            || !self.pathing.passable(tile, Domain::Naval)
        {
            true => Domain::Land,
            false => Domain::Naval,
        };
        let fighter = m.fighter.clone();
        let defender = (fighter.as_ref())
            .filter(|f| f.notice.is_some())
            .map(|f| crate::Defender {
                awake: m.awake,
                aimed: vec![None; f.weapons.len()],
                ..Default::default()
            });
        Unit {
            defender,
            health: fighter.as_ref().map_or(0.0, |f| f.health * m.health),
            health_factor: 1.0,
            fired_ago: fighter
                .as_ref()
                .map_or(Vec::new(), |f| vec![f32::INFINITY; f.weapons.len()]),
            mended_ago: fighter
                .as_ref()
                .map_or(Vec::new(), |f| vec![f32::INFINITY; f.repairs.len()]),
            fighter,
            target: None,
            shot: None,
            shot_at: None,
            applied: Vec::new(),
            mending: None,
            mend_started: None,
            mended: None,
            died: None,
            death: None,
            dying: 0.0,
            stance: None,
            stance_due: None,
            stance_heard: None,
            playing: 0.0,
            idle_until: None,
            attack: None,
            fired_in_fight: false,
            fidget: None,
            besieged: None,
            struck: None,
            left: None,
            // One its organization has lost comes back as a recruit's do.
            awaited: m.lost.is_some(),
            walking_out: false,
            walked_out_of: None,
            stepped_from: None,
            set_off: false,
            walk_out_checks: 0,
            rejoins: false,
            takes_up_route: false,
            short_route_at: None,
            ignoring: Vec::new(),
            blocked: None,
            swept: None,
            footing: Vec::new(),
            descent: None,
            aloft: false,
            landed: None,
            summoning_till: 0.0,
            performing: None,
            properties: Vec::new(),
            terrain: TerrainIndex::default(),
            airbase: crate::Airbase {
                hangar: self.hangar(&m.template, true),
                ..Default::default()
            },
            id: m.id,
            template: m.template.clone(),
            organization: r,
            domain,
            position: [x, y],
            previous: [x, y],
            facing,
            shape: m.shape,
            end_facing: facing,
            course: crate::Course::default(),
            from: [x, y],
            exact: false,
            ways: 0,
            look: 0.0,
            turn_radius: match m.turn_rate > 0.0 {
                true => m.speed / m.turn_rate,
                false => 0.0,
            },
            speed: 0.0,
            ethereal: m.ethereal,
            with: None,
            judged_with: None,
            stood: None,
            came_back: false,
            astray: None,
            errand: None,
            kept_up: None,
            jump_due: None,
            stage_done: false,
            speed_max: m.speed,
            acceleration: m.acceleration,
            trailer: m.trailer.as_ref().map(|t| Trailer::new(t, [x, y], facing)),
            closing: None,
            approaching: None,
            out_of_reach: Vec::new(),
            short: None,
            working_on: None,
            shelling: None,
            busy: 0.0,
            decided: 0.0,
            met: None,
            afresh: false,
            using: None,
            used_till: 0.0,
            told: false,
            turrets: Vec::new(),
            handed: None,
        }
    }

    /// Takes `n` ids no object has, returning the first.
    pub(crate) fn take_ids(&mut self, n: u32) -> u32 {
        let first = self.next_id;
        self.next_id += n;
        first
    }

    /// Adds buildings as the map has them, those out of health already
    /// disabled. Their ground is taken to be blocked already.
    pub fn add_buildings(&mut self, buildings: &[map::Building]) {
        self.push_buildings(buildings, true);
    }

    /// Has the units `o` has just been put down over count as in it from
    /// here on, wherever they last stepped from
    /// ([movement#things-planning-leaves-out]).
    ///
    /// [movement#things-planning-leaves-out]: ../../../docs/spec/movement.toml
    pub(crate) fn put_over_units(&mut self, o: &Obstacle) {
        for unit in &mut self.units {
            let stands = (unit.position, unit.facing);
            let body = unit.shape.map(|s| Obstacle::new(stands.0, stands.1, s));
            if let Some(from) = &mut unit.stepped_from
                && body.is_some_and(|body| o.blocks(&body))
            {
                *from = stands;
            }
        }
    }

    /// Adds buildings, numbering them if `numbered`.
    pub(crate) fn push_buildings(&mut self, buildings: &[map::Building], numbered: bool) {
        for b in buildings {
            if let Some(o) = &b.obstacle {
                self.put_over_units(o);
            }
            let health = b.fighter.health * b.health;
            let stored = |state: &str| b.states.iter().any(|s| s.as_str() == state);
            let hangar = self.hangar(&b.template, true);
            let supply = self.rules.supplies.get(&b.template);
            let stocks = supply.map_or(0.0, |s| s.stockpile_max);
            self.buildings.push(Building {
                id: b.id,
                template: b.template.clone(),
                number: None,
                owner: b.owner,
                position: b.position,
                facing: b.facing,
                fired_ago: vec![f32::INFINITY; b.fighter.weapons.len()],
                aimed: vec![None; b.fighter.weapons.len()],
                turrets: TurretAim::at_rest(&b.fighter),
                fighter: b.fighter.clone(),
                health,
                health_factor: 1.0,
                target: None,
                noticed: Vec::new(),
                awake: b.awake,
                inside: BTreeMap::new(),
                besieged: None,
                occupied: false,
                bombarded: Vec::new(),
                struck: None,
                shot: None,
                shot_at: None,
                applied: Vec::new(),
                state: match health > 0.0 && !stored(crate::states::DISABLED) {
                    true => State::Standing,
                    false => State::Disabled,
                },
                captured: None,
                unpacked_from: None,
                zone: b.zone,
                members: b.members.clone(),
                obstacle: b.obstacle.clone(),
                unpacking: None,
                packing: None,
                queue: VecDeque::new(),
                progress: 0.0,
                paused: None,
                deploy: b.deploy,
                organization: b.organization.clone(),
                rally: None,
                supply: Supplying {
                    stockpile: b.stockpile * stocks,
                    ..Supplying::default()
                },
                properties: Vec::new(),
                created: self.time,
                constructing: false,
                upgrading: None,
                stored: b.states.clone(),
                walkers: crate::Walkers::saved(stored(crate::states::UNLOADING)),
                airbase: crate::Airbase {
                    hangar,
                    ..Default::default()
                },
                descent: None,
                landed: None,
                pictured: BTreeMap::new(),
                uncommanded: b.uncommanded,
            });
            self.next_id = self.next_id.max(b.id + 1);
            if numbered {
                let at = self.buildings.len() - 1;
                self.buildings[at].number = self.building_number(at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    use std::collections::HashSet;

    #[test]
    fn a_regiment_starts_led_by_the_member_its_map_records() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let mut o = organization(50, "squad", 7, member(51, [5.0, 5.0], 2.0));
        o.members.push(member(52, [6.0, 5.0], 2.0));
        o.formations[0].offsets.push([1.0, 0.0]);
        let r = w.add_organization(&o);
        assert_eq!(w.organizations[r].leader, Some(0));
        o.leader = Some(1);
        let r = w.add_organization(&o);
        assert_eq!(w.organizations[r].leader, Some(1));
        w.keep_leaders();
        assert_eq!(w.organizations[r].leader, Some(1));
    }

    #[test]
    fn a_match_draws_its_chances_from_its_seed() {
        let drawn = |seed| {
            let rules = Rules {
                seed,
                ..Default::default()
            };
            let mut w = World::from_organizations_by(
                Sides::default(),
                Pathing::uniform(4, Domain::Land),
                rules,
                &[],
            );
            [w.chance(), w.chance(), w.chance()]
        };
        assert_eq!(drawn(7), drawn(7));
        assert_ne!(drawn(7), drawn(8));
    }

    #[test]
    fn a_saved_game_gives_back_pictures_only_where_their_side_explored() {
        use crate::testing::*;
        let w = battle(&[1, 2], vec![soldier(vec![])], at_war());
        let mut w = with_buildings(w, &[building(9, 2, [40.0, 10.0])]);
        let saved = |owner| map::Remembered {
            time: 3.0,
            name: String::new(),
            position: [40.0, 10.0],
            template: "house".into(),
            owner,
            look: 0,
            health: 900.0,
            max_health: 50.0,
            running: 0,
            progress: 50.0,
            flags: 0,
        };
        // Player 1's picture, and 2's with no mark of its having explored it.
        let remembered = HashMap::from([(9, vec![(1, saved(3)), (2, saved(2))])]);
        // 3, sharing 1's sight, explored it but kept no picture.
        let explored = HashMap::from([(9, vec![1, 3])]);
        w.picture_as_saved(&remembered, &explored);
        let pictured = &w.buildings[0].pictured;
        let picture = Picture {
            time: 3.0,
            template: "house".into(),
            owner: 3,
            health: 50.0,
            max_health: 50.0,
        };
        assert_eq!(pictured.get(&1), Some(&picture));
        assert!(!pictured.contains_key(&2));
        // One's taken as it stands now.
        let now = &pictured[&3];
        assert_eq!((now.owner, now.health), (2, w.buildings[0].health));
    }

    #[test]
    fn a_saved_clock_carries_the_chances_on() {
        let fresh = || {
            let rules = Rules {
                seed: 0x1234_5678_9abc_def0,
                ..Default::default()
            };
            World::from_organizations_by(
                Sides::default(),
                Pathing::uniform(4, Domain::Land),
                rules,
                &[],
            )
        };
        let play = |w: &mut World| -> Vec<f32> {
            (0..20)
                .flat_map(|_| {
                    w.tick();
                    [w.chance(), w.chance()]
                })
                .collect()
        };
        let mut unbroken = fresh();
        play(&mut unbroken);
        let saved = (unbroken.steps, unbroken.time, unbroken.random_state());
        let after = play(&mut unbroken);

        let mut loaded = fresh();
        loaded.resume(saved);
        assert_eq!(play(&mut loaded), after);
        assert_eq!((loaded.steps, loaded.time), (unbroken.steps, unbroken.time));
    }

    #[test]
    fn what_a_map_leaves_out_for_lack_of_room_adds_nothing() {
        let mut w = economy();
        w.rules.economies.insert(
            Id::from("start_loc"),
            data::Economy {
                production: amounts(&[("building_limit_provided", 20.0)]),
                ..Default::default()
            },
        );
        let before = w.balance(1);
        w.holdings = holdings([
            (Role::Crowded, Some(1), "start_loc"),
            (Role::Other, None, "start_loc"),
        ]);
        assert!(w.holdings.is_empty());
        assert_eq!(w.balance(1), before);
        w.holdings = holdings([(Role::Other, Some(1), "start_loc")]);
        assert_ne!(w.balance(1), before);
    }

    #[test]
    fn numbered_organizations_count_per_side_and_template_never_reusing_one() {
        let mut w = headquarters();
        w.rules.numbered = HashSet::from([Id::from("truck"), Id::from("tank")]);
        let mut t = truck();
        let mut add = |w: &mut World, owner, template: &str| {
            (t.owner, t.template) = (owner, template.into());
            let r = w.add_organization(&t);
            w.organizations[r].number
        };
        assert_eq!(add(&mut w, 1, "truck"), Some(1));
        assert_eq!(add(&mut w, 1, "truck"), Some(2));
        assert_eq!(add(&mut w, 2, "truck"), Some(1));
        assert_eq!(add(&mut w, 1, "tank"), Some(1));
        assert_eq!(add(&mut w, 1, "jeep"), None);
        // Nobody's aren't numbered.
        assert_eq!(add(&mut w, 0, "truck"), None);
        w.destroy(1);
        assert_eq!(add(&mut w, 1, "truck"), Some(3));
    }

    #[test]
    fn a_building_stored_disabled_stays_so_whatever_its_health() {
        let house = |id, health, states: &[&str]| map::Building {
            health,
            states: states.iter().map(|&s| Id::from(s)).collect(),
            ..crate::testing::building(id, 1, [20.0 * id as f32, 20.0])
        };
        let w = crate::testing::siege(&[
            house(1, 0.2, &["disabled"]),
            house(2, 0.2, &[]),
            house(3, 0.0, &[]),
        ]);
        let states: Vec<_> = w.buildings.iter().map(|b| b.state).collect();
        let (out, standing) = (State::Disabled, State::Standing);
        assert_eq!(states, [out, standing, out]);
    }

    #[test]
    fn regiments_keep_the_numbers_stored_and_sides_count_on_from_there() {
        let mut w = headquarters();
        w.rules.numbered = HashSet::from([Id::from("truck")]);
        let mut t = truck();
        let r = w.add_organization(&t);
        let id = w.organizations[r].id;
        let counts = BTreeMap::from([
            ((1, Id::from("truck")), 9),
            // For a template the game no longer has.
            ((1, Id::from("zeppelin")), 4),
        ]);
        w.number_as_stored(|i| (i == id).then_some(7), &counts);
        assert_eq!(w.organizations[r].number, Some(7));
        t.owner = 1;
        let next = w.add_organization(&t);
        assert_eq!(w.organizations[next].number, Some(10));
        assert!(!w.numbers.contains_key(&(1, Id::from("zeppelin"))));
        // A count below those already given out doesn't hand them out again.
        w.number_as_stored(|_| None, &BTreeMap::from([((1, Id::from("truck")), 2)]));
        assert_eq!(w.numbers[&(1, Id::from("truck"))], 10);
    }

    #[test]
    fn a_building_takes_the_number_stored_for_the_organization_it_stands_in() {
        let mut w = headquarters();
        let mut hq = building(41, 1, [40.0, 10.0]);
        hq.organization = Some(Box::new(map::Organization { id: 40, ..truck() }));
        w.add_buildings(&[hq]);
        let b = w.buildings.len() - 1;
        w.number_as_stored(|id| (id == 40).then_some(3), &BTreeMap::new());
        assert_eq!(w.buildings[b].number, Some(3));
    }
}
