//! Writing the match being played as a saved game, laid out as a map is
//! ([saved-games](../../../docs/spec/saved-games.toml)), so that it carries
//! on from where it stood.
//!
//! A save starts from the sections of the file the match was loaded from,
//! with what the match has changed written over them: where things stand
//! and who owns them, what each side holds, the clock, the triggers, the
//! sun, and the shells and delivery planes in flight.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::SystemTime;

use tgck::map::{
    Ability, Actor, Aircraft, AircraftMind, Block, Body, COMPONENTS, Component, Damage, DamageTail,
    Detail, DropRun, ElementMind, ElementState, Experience, Faction, Fighting, Flight, FlightPath,
    FlightPiece, FlightStates, Fly, Head, IdManager, Layout, MapFile, Mind, MindBase,
    Organization as Record, OrganizationMind, Placement, Position, Projectile, Property, State,
    Thing, Trailer, TrailerLists, Transport, Updatable, Updatables, Update,
};
use tgdata::{GameData, Id};
use tgmap::{Domain, Map, Recruits};
use tgsim::{Standing, Target, World};

use crate::Setup;

mod airfields;

/// MAP_HEADER's `map_type` of a skirmish's or any single map's save.
const SINGLE_MAP_SAVE: u32 = 2;
/// MAP_HEADER's `map_type` of a scripted-campaign mission's save.
const CAMPAIGN_SAVE: u32 = 6;
/// The `source` of a property granted kingdom-wide.
const GRANTED: u32 = 2;
/// The version records made here are written in, the latest each has.
const ACTOR_VERSION: u32 = 14;
const BODY_VERSION: u32 = 4;
const ORGANIZATION_VERSION: u32 = 10;
const ELEMENT_VERSION: u32 = 3;
const PROPERTY_VERSION: u32 = 3;
const PROJECTILE_VERSION: u32 = 4;
const AIRCRAFT_VERSION: u32 = 3;
const AIRCRAFT_MIND_VERSION: u32 = 3;
const MIND_BASE_VERSION: u32 = 3;
const TRANSPORT_VERSION: u32 = 6;
/// The thing flag every plane out of its stock has, as no player
/// commands it ([saved-games#save-plane]).
///
/// [saved-games#save-plane]: ../../../docs/spec/saved-games.toml
const PLANE_OUT: u32 = Head::UNCOMMANDED;
/// The same flag on a boat on its trip, as every transport has
/// ([saved-games#save-boat]).
///
/// [saved-games#save-boat]: ../../../docs/spec/saved-games.toml
const TRANSPORT: u32 = PLANE_OUT;
/// The thing flags a unit walking out to its place has: passed over by
/// selection cycling and passing through other things, and without
/// [`BLOCKING`], blocking nothing ([saved-games#save-walking-out]).
///
/// [saved-games#save-walking-out]: ../../../docs/spec/saved-games.toml
const WALKING_OUT: u32 = PLANE_OUT | 1 << 18;
const BLOCKING: u32 = 1 << 10;
/// A projectile's reason for an attack and a bombardment
/// ([combat#kinds-of-use]).
///
/// [combat#kinds-of-use]: ../../../docs/spec/combat.toml
const ATTACK: u32 = 1;
const BOMBARDMENT: u32 = 3;
/// The state bit every thing made in play has.
const NEW_THING: u64 = 1 << 27;
/// The most thing ids an id slot holds, as the file's ids are numbered.
const ID_SLOTS: u32 = 0x10000;

/// The match to save, and what it was set up from.
pub struct Saving<'a> {
    pub game: &'a GameData,
    pub setup: &'a Setup,
    /// The map as the match was set up on it.
    pub map: &'a Map,
    pub raising: &'a Recruits,
    pub world: &'a World,
    /// The profile each computer player plays by, by player id.
    pub computers: &'a BTreeMap<u32, Id>,
    /// The side the person saving plays, by player id, and their name.
    pub person: Option<(u32, &'a str)>,
    /// For a scripted campaign's mission, the campaign's id and the
    /// mission's place in its list.
    pub campaign: Option<(String, i32)>,
    /// When it's saved.
    pub at: SystemTime,
    /// The name it's saved under, which becomes its title.
    pub title: &'a str,
}

impl Saving<'_> {
    /// The saved game, as a file.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut file = self.base()?;
        let text = Text::new(self.game, self.map);
        self.header(&mut file, &text);
        self.clock(&mut file);
        self.kingdoms(&mut file, &text);
        shown(&mut file, &text);
        self.triggers(&mut file);
        // The sun as it stands ([lighting#saved-sun]).
        //
        // [lighting#saved-sun]: ../../../docs/spec/lighting.toml
        self.world.light(&mut file.sun, self.world.time);
        let explored = self.explored_by_bit(&file);
        explored_tiles(&mut file, &explored);
        let shells: HashMap<u32, Thing> = (std::mem::take(&mut file.things).into_iter())
            .filter(|t| t.actor().and_then(Actor::projectile).is_some())
            .map(|t| (t.head.id, t))
            .collect();
        file.things = self.things()?;
        self.fog_marks(&mut file, &explored, &text);
        for thing in &mut file.things {
            shown_name(thing, &text);
        }
        let air = self.world.saved_air();
        airfields::put_air(self.world, &air, &mut file.things, &mut file.sorties);
        schedule_minds(&mut file.updatables, &mut file.things);
        fly_planes(&mut file.updatables, &mut file.things);
        self.shells(&mut file, shells);
        let things = (file.things.iter()).flat_map(|t| std::iter::once(t).chain(t.members()));
        let ids: Vec<u32> = things.map(|t| t.head.id).collect();
        cover_ids(&mut file.ids, ids)?;
        // A save keeps its text beside the ids instead.
        file.drop_section("MAPSTRINGS");
        file.to_bytes().map_err(|e| e.to_string())
    }

    /// The file the match was loaded from, whole.
    fn base(&self) -> Result<MapFile, String> {
        if self.setup.random.is_some() {
            return Err("a random map's match can't be saved".into());
        }
        match &self.setup.saved {
            Some(path) => MapFile::open(path).map_err(|e| format!("{}: {e}", path.display())),
            None => (self.game.open_map(&self.setup.map)?.load())
                .map_err(|e| format!("{}: {e}", self.setup.map)),
        }
    }

    /// What MAP_HEADER says of a save ([saved-games#save-header]), and the
    /// match setup it keeps ([saved-games#save-match-setup]).
    ///
    /// [saved-games#save-header]: ../../../docs/spec/saved-games.toml
    /// [saved-games#save-match-setup]: ../../../docs/spec/saved-games.toml
    fn header(&self, file: &mut MapFile, text: &Text) {
        let header = &mut file.header;
        header.rules.map_type = match self.campaign {
            Some(_) => CAMPAIGN_SAVE,
            None => SINGLE_MAP_SAVE,
        };
        header.saved = filetime(self.at);
        let (campaign, mission) = self.campaign.clone().unwrap_or((String::new(), -1));
        header.campaign = campaign;
        if header.campaign_mission.is_some() {
            header.campaign_mission = Some(mission);
        }
        header.checksum = 0;
        // The rules the match was launched with, which loading goes by
        // ([saved-games#saved-world-rules]).
        //
        // [saved-games#saved-world-rules]: ../../../docs/spec/saved-games.toml
        let played = crate::setup::played_with(&self.map.rules.values, self.setup);
        let lobby = self.game.lobby_rules();
        tgmap::store_rules(&lobby, &played, &mut header.rules.rules);
        tgmap::store_rules(&lobby, &played, &mut file.rules.rules);
        let header = &mut file.header;
        header.name_text = Some(self.title.to_string());
        header.description_text = text.of(&header.description);
        let sides = tgmap::sides(&self.map.players).map(|p| (p.id, p.name.as_str()));
        let people = self.people();
        let numbered = crate::Naming::of(&self.game.strings(), &HashMap::new()).numbered;
        let computers = computer_names(
            &self.world.sides.computers,
            self.computers,
            &people,
            &self.game.sais(),
            &numbered,
        );
        let local = self.person.map(|(p, _)| p);
        header.players = listed(sides, local, &people, &computers, header.version);
        let players = &self.map.players;
        let copies = [
            (&mut header.parameters, true),
            (&mut header.creator.parameters, false),
        ];
        for (parameters, launched) in copies {
            for team in &mut parameters.teams {
                team.display_text = text.of(&team.display_name);
            }
            for kingdom in &mut parameters.kingdoms {
                kingdom.display_text = text.of(&kingdom.display_name);
                let Some(player) = players.iter().find(|p| p.name == kingdom.name) else {
                    continue;
                };
                // Only sides taking part get computer players on loading
                // ([saved-games#save-match-setup]).
                kingdom.required = true;
                if let Some(team) = player.team.and_then(|t| self.map.teams.get(t)) {
                    kingdom.team.clone_from(&team.name);
                }
                // Only the setup launched names a computer player's
                // profile; a side a person plays keeps the one it had,
                // which a computer player taking it over on loading plays
                // by ([saved-games#load-who-plays]).
                //
                // [saved-games#load-who-plays]: ../../../docs/spec/saved-games.toml
                let computer = self.computers.get(&player.id);
                if let Some(profile) = computer.filter(|_| launched) {
                    kingdom.ai = profile.to_string();
                }
                if let Some(nation) = &player.nation {
                    kingdom.nation.clone_from(nation);
                }
                if let Some(faction) = &player.faction {
                    kingdom.faction.clone_from(faction);
                }
            }
        }
    }

    /// What each person in the match goes by now, by player id: the
    /// person saving by their own name, the rest as they last renamed
    /// themselves or else as their side took its name.
    fn people(&self) -> BTreeMap<u32, String> {
        let sides = &self.world.sides;
        let mut people: BTreeMap<u32, String> = (sides.names.iter())
            .filter(|(p, _)| !sides.computers.contains_key(p))
            .map(|(&p, name)| (p, sides.people.get(&p).unwrap_or(name).clone()))
            .collect();
        if let Some((p, name)) = self.person {
            people.insert(p, name.to_string());
        }
        people
    }

    /// The match's steps, game time and random state
    /// ([saved-games#load-clock-carries-on]).
    ///
    /// [saved-games#load-clock-carries-on]: ../../../docs/spec/saved-games.toml
    fn clock(&self, file: &mut MapFile) {
        let world = &mut file.world;
        world.game_ticks = self.world.steps as u32;
        world.game_time_end = self.world.time;
        world.game_time_begin = self.world.time - self.world.step();
        world.rng_seed = self.world.random_state();
        // A map's 0 would load as a match not yet begun
        // ([saved-games#save-world-fields]).
        world.mission_state = Some(if self.world.over { 2 } else { 1 });
    }

    /// Each side's money, technologies, general, objectives, outcome and
    /// regiment numbers ([saved-games#load-kingdom-stockpiles]).
    ///
    /// [saved-games#load-kingdom-stockpiles]: ../../../docs/spec/saved-games.toml
    fn kingdoms(&self, file: &mut MapFile, text: &Text) {
        let world = self.world;
        let stockpiled = world.rules().economy.stockpiled().next().cloned();
        for kingdom in file.kingdoms.kingdoms.iter_mut().flatten() {
            kingdom.name_text = text.of(&kingdom.name);
            let id = kingdom.head.id;
            let Some(player) = self.map.players.iter().find(|p| p.id == id) else {
                continue;
            };
            if let (Some(treasury), Some(resource)) = (world.treasuries.get(&id), &stockpiled) {
                let held = (kingdom.resources.iter_mut())
                    .find(|(r, _)| r.eq_ignore_ascii_case(resource.as_str()));
                match held {
                    Some((_, amount)) => *amount = treasury.stockpile,
                    None => (kingdom.resources).push((resource.to_string(), treasury.stockpile)),
                }
            }
            kingdom.properties = (world.technologies.get(&id).into_iter().flatten())
                .filter(|g| matches!(g.source, tgsim::Source::Kept | tgsim::Source::Given))
                .map(|g| Property {
                    class: 0,
                    version: PROPERTY_VERSION,
                    gained_at: g.gained_at,
                    source: Some(GRANTED),
                    id: g.technology.to_string(),
                    duplicate: Some(0),
                    from_actor: Some(0),
                    extra: None,
                })
                .collect();
            if let Some(nation) = &player.nation {
                kingdom.nation.clone_from(nation);
            }
            if let (Some(commander), Some(name)) = (world.commanders.get(&id), &player.faction) {
                let faction = kingdom.faction.get_or_insert_with(|| Faction {
                    name: String::new(),
                    experience: 0.0,
                    abilities: Vec::new(),
                });
                faction.name.clone_from(name);
                faction.experience = commander.experience;
                faction.abilities = (commander.operations.iter())
                    .map(|op| ability(op, world.time))
                    .collect();
            }
            if let Some(held) = world.objectives.get(&id) {
                kingdom.objectives = (held.0.iter())
                    .map(|o| (o.name.clone(), standing(o.standing)))
                    .collect();
            }
            if let Some(fate) = world.fates.get(&id) {
                kingdom.outcome = match fate.outcome {
                    tgmap::Outcome::Playing => 0,
                    tgmap::Outcome::Won => 1,
                    tgmap::Outcome::Lost => 2,
                };
                if kingdom.resigned.is_some() {
                    kingdom.resigned = Some(fate.resigned);
                }
            }
            if kingdom.instance_numbers.is_some() {
                let numbers = (world.numbers().iter()).filter(|((side, _), _)| *side == id);
                kingdom.instance_numbers =
                    Some(numbers.map(|((_, t), &n)| (t.to_string(), n)).collect());
            }
        }
    }

    /// Where each trigger stands, and the trigger variables.
    fn triggers(&self, file: &mut MapFile) {
        let switches = &self.world.triggers.switches;
        for (trigger, switch) in file.triggers.triggers.iter_mut().zip(switches) {
            trigger.active = switch.active;
            trigger.activation_time = switch.activated;
        }
        file.triggers.variables = (self.world.triggers.variables.iter())
            .map(|(k, v)| (k.clone(), *v))
            .collect();
    }

    /// The tiles each major kingdom has explored, under its bit
    /// ([saved-games#seen-masks]).
    ///
    /// [saved-games#seen-masks]: ../../../docs/spec/saved-games.toml
    fn explored_by_bit(&self, file: &MapFile) -> Vec<(u16, Vec<bool>)> {
        (tgmap::fog_slots(&file.kingdoms).into_iter())
            .map(|(slot, id)| (1 << slot, self.world.explored(id)))
            .collect()
    }

    /// Each thing's explored bits, and each building's pictures under the
    /// fog, one slot per major kingdom ([saved-games#seen-masks],
    /// [saved-games#remembered-views]). Other things are left with no
    /// pictures, which loading takes afresh where they keep them.
    ///
    /// [saved-games#seen-masks]: ../../../docs/spec/saved-games.toml
    /// [saved-games#remembered-views]: ../../../docs/spec/saved-games.toml
    fn fog_marks(&self, file: &mut MapFile, explored: &[(u16, Vec<bool>)], text: &Text) {
        let listings = self.game.listings();
        let slots = tgmap::fog_slots(&file.kingdoms);
        let majors = file.kingdoms.majors as usize;
        let side = file.terrain.side;
        let bits_over = |tiles: &mut dyn Iterator<Item = tgmap::Tile>| {
            let tiles: Vec<usize> = tiles.filter_map(|t| t.index(side)).collect();
            (explored.iter())
                .filter(|(_, e)| tiles.iter().any(|&i| e.get(i).copied().unwrap_or(false)))
                .fold(0u16, |bits, (bit, _)| bits | bit)
        };
        let buildings: HashMap<u32, usize> = (self.world.buildings.iter().enumerate())
            .map(|(b, building)| (building.id, b))
            .collect();
        for thing in &mut file.things {
            let at = [thing.head.position[0], thing.head.position[1]];
            let b = buildings.get(&thing.head.id).copied();
            let building = b.map(|b| &self.world.buildings[b]);
            let mut bits = match building.and_then(|b| b.obstacle.as_ref()) {
                Some(o) => bits_over(&mut o.footprint()),
                None => bits_over(&mut std::iter::once(tgmap::Tile::at(at))),
            };
            thing.placement.remembered = Vec::new();
            for member in thing.members_mut().into_iter().flatten() {
                let at = [member.head.position[0], member.head.position[1]];
                member.placement.seen_by = bits_over(&mut std::iter::once(tgmap::Tile::at(at)));
                member.placement.remembered = Vec::new();
            }
            let (Some(b), Some(building)) = (b, building.filter(|b| !b.pictured.is_empty())) else {
                thing.placement.seen_by = bits;
                continue;
            };
            let mut remembered = vec![None; majors];
            for &(slot, player) in &slots {
                let (Some(picture), Some(kept)) =
                    (building.pictured.get(&player), remembered.get_mut(slot))
                else {
                    continue;
                };
                // A side seeing it now keeps no picture of it.
                if self.world.sees_building(player, b) {
                    continue;
                }
                // A picture is shown only where its side has explored the
                // thing.
                bits |= 1 << slot;
                let name = shown_as(thing, text, &listings);
                *kept = Some(remembered_view(thing, name, building.constructing, picture));
            }
            if remembered.iter().any(Option::is_some) {
                thing.placement.remembered = remembered;
            }
            thing.placement.seen_by = bits;
        }
    }

    /// The things as they stand: the map's, less those gone and changed as
    /// the match has changed them, then those made in play.
    fn things(&self) -> Result<Vec<Thing>, String> {
        let world = self.world;
        let units: HashMap<u32, usize> = (world.units.iter().enumerate())
            .map(|(i, u)| (u.id, i))
            .collect();
        let organizations: HashMap<u32, usize> = (world.organizations.iter().enumerate())
            .map(|(i, o)| (o.id, i))
            .collect();
        let buildings: HashMap<u32, usize> = (world.buildings.iter().enumerate())
            .map(|(i, b)| (b.id, i))
            .collect();
        let cleared: HashSet<u32> = world.cleared.iter().copied().collect();
        let ids = Ids {
            units,
            organizations,
            buildings,
        };
        let mut things = Vec::new();
        let mut written = HashSet::new();
        for thing in &self.map.things {
            let id = thing.head.id;
            // What loading left out for want of room was never in the match.
            if cleared.contains(&id) || self.map.crowded.contains(&id) {
                continue;
            }
            let kept = match (ids.organizations.get(&id), ids.buildings.get(&id)) {
                (Some(&r), _) => self.organization(r, Some(thing)),
                (None, Some(&b)) => self.building(b, Some(thing)),
                // A lone unit the match no longer has is gone.
                (None, None) if ids.units.contains_key(&id) => None,
                (None, None) => Some(thing.clone()),
            };
            if let Some(kept) = kept {
                written.extend(ids_in(&kept));
                things.push(kept);
            }
        }
        for (r, o) in world.organizations.iter().enumerate() {
            if written.contains(&o.id) {
                continue;
            }
            if let Some(made) = self.organization(r, None) {
                written.extend(ids_in(&made));
                things.push(made);
            }
        }
        for (b, building) in world.buildings.iter().enumerate() {
            // One an organization stands in went with it.
            if written.contains(&building.id) || building.unpacked_from.is_some() {
                continue;
            }
            if let Some(made) = self.building(b, None) {
                written.extend(ids_in(&made));
                things.push(made);
            }
        }
        Ok(things)
    }

    /// The organization at `r`, written over its record in the map where
    /// it has one; none where it's gone.
    fn organization(&self, r: usize, record: Option<&Thing>) -> Option<Thing> {
        let world = self.world;
        let o = &world.organizations[r];
        let domain = (o.units.first()).map_or(Domain::Land, |&u| world.units[u].domain);
        let at = self.standing_at(world.saved_regiment_position(r), domain);
        let facing = world.regiment_facing(r);
        // A lone unit is its own organization.
        let lone = matches!(&o.units[..], [u] if world.units[*u].id == o.id);
        // A lone truck unpacked is the building it unpacked into.
        if let (true, Some(b)) = (lone, o.unpacked_into) {
            return self.building(b, record);
        }
        if lone {
            let u = o.units[0];
            let record = record.or_else(|| self.member_record(o.id));
            if let Some(d) = (world.deliveries.iter())
                .position(|d| d.plane == Some(u) && d.left.is_none() && d.down.is_none())
            {
                return self.delivery_plane(d, u, record);
            }
            let mut thing = self.unit(u, record)?;
            give_mind(&mut thing, &self.game.template_components());
            let midway = world.unit_midway(u);
            let was = deploying(&thing);
            mark_walking(&mut thing, was, midway.deploy.is_some());
            if o.uncommanded {
                thing.head.flags |= Head::UNCOMMANDED;
            }
            // A plane's mind holds no orders of a unit's.
            let mind = thing.actor_mut().and_then(Actor::mind_mut);
            if let Some(mind) = mind.filter(|m| !matches!(m, Mind::Aircraft(_))) {
                world.orders(r).put(mind);
                put_midway(mind, &midway, world.saved_position(u), world.time);
            }
            put_speed(&mut thing, &midway);
            if let Some(b) = world.boat_of(u) {
                self.boat_trip(&mut thing, &world.saved_trip(b));
            }
            return Some(thing);
        }
        let record = own(record, &o.template);
        let mut thing = match record {
            Some(record) => record.clone(),
            None => self.fresh(o.id, &o.template, o.owner, at, facing, Vec::new()),
        };
        place(&mut thing, at, facing, o.owner);
        if o.uncommanded {
            thing.head.flags |= Head::UNCOMMANDED;
        }
        let actor = thing.actor_mut()?;
        actor.set_experience(o.experience);
        if let State::Decoded { trailer, .. } = &mut actor.state
            && trailer.number.is_some()
        {
            trailer.number = Some(o.number.unwrap_or(0));
        }
        let members = self.members(r, record);
        let stored = actor.organization().cloned();
        let arrangement = self.raising.arrangement(o.template.as_str());
        let mut organization = match stored {
            Some(stored) => stored,
            None => self.fresh_organization(r, arrangement.as_ref())?,
        };
        let layout_places = (arrangement.as_ref()).map(|a| a.filled().collect::<Vec<_>>());
        let old_positions: Vec<Option<&Position>> =
            organization.positions.iter().map(Some).collect();
        let (positions, records, leader) =
            self.positions(r, &old_positions, layout_places.as_deref(), members);
        if records.is_empty() {
            return None;
        }
        organization.members = records;
        organization.positions = positions;
        organization.leader = leader;
        // One with no morale to lose, such as a herd, keeps the record's.
        if o.morale_max > 0.0 {
            organization.morale = (o.morale / o.morale_max).clamp(0.0, 1.0);
        }
        organization.formation = o.formation as i32;
        if organization.desired_formation.is_some() {
            organization.desired_formation = Some(o.formation as i32);
        }
        if let Some(fighting) = &mut organization.fighting {
            fighting.efficiency = o.efficiency;
        }
        if organization.position.is_some() {
            organization.position = Some([at[0], at[1]]);
        }
        if organization.hq.is_some() {
            organization.hq = Some(o.hq.unwrap_or(0));
        }
        let held = thing.actor_mut()?;
        match held.organization_mut() {
            Some(stored) => *stored = organization,
            None => add_component(held, Component::Organization(organization)),
        }
        let templates = self.game.template_components();
        give_experience(held, templates.get(&o.template).copied(), o.experience);
        minds_together(&mut thing, &templates);
        if let Some(mind) = thing.actor_mut().and_then(Actor::mind_mut) {
            world.orders(r).put(mind);
            put_midway(
                mind,
                &world.midway(r),
                world.saved_leader_position(r),
                world.time,
            );
        }
        let units: HashMap<u32, usize> =
            (o.units.iter()).map(|&u| (world.units[u].id, u)).collect();
        for member in thing.members_mut().into_iter().flatten() {
            let Some(&u) = units.get(&member.head.id) else {
                continue;
            };
            let midway = world.unit_midway(u);
            let member_was = deploying(member);
            if let Some(mind) = member.actor_mut().and_then(Actor::mind_mut) {
                put_midway(mind, &midway, world.saved_position(u), world.time);
            }
            put_speed(member, &midway);
            mark_walking(member, member_was, midway.deploy.is_some());
        }
        Some(thing)
    }

    /// The record of the member of an organization of the map's with
    /// thing id `id`.
    fn member_record(&self, id: u32) -> Option<&Thing> {
        (self.map.things.iter())
            .flat_map(Thing::members)
            .find(|m| m.head.id == id)
    }

    /// The records of the organization at `r`'s members as they stand, in
    /// the order of its places: each place's record, or none for one lost
    /// or waiting to arrive. An organization that stands in a building
    /// has the building as its one member.
    fn members(&self, r: usize, record: Option<&Thing>) -> Vec<Result<Thing, usize>> {
        let world = self.world;
        let o = &world.organizations[r];
        let stored = |id: u32| record.and_then(|t| t.members().iter().find(|m| m.head.id == id));
        if let Some(b) = o.unpacked_into {
            let building = &world.buildings[b];
            let kept = self.building(
                b,
                stored(building.id).or_else(|| self.member_record(building.id)),
            );
            return kept.into_iter().map(Ok).collect();
        }
        (o.units.iter().enumerate())
            .map(|(p, &u)| {
                let unit = &world.units[u];
                let base = stored(unit.id).or_else(|| self.member_record(unit.id));
                let mut member = self.unit(u, base).ok_or(p)?;
                keep_no_kingdom(&mut member, own(base, &unit.template));
                Ok(member)
            })
            .collect()
    }

    /// The organization at `r`'s positions, member records and leader's
    /// position, from its `members` in place order: laid out as its
    /// record's `stored` positions were where they account for them, else
    /// as its layout's starting formation's `places` are filled, else one
    /// position each.
    fn positions(
        &self,
        r: usize,
        stored: &[Option<&Position>],
        places: Option<&[bool]>,
        members: Vec<Result<Thing, usize>>,
    ) -> (Vec<Position>, Vec<Thing>, i32) {
        let world = self.world;
        let o = &world.organizations[r];
        // Which positions hold a member, by place, whatever stands there now.
        let held_by_record: Vec<bool> = (stored.iter())
            .map(|p| {
                p.is_some_and(|p| {
                    p.index >= 0 || p.template.as_ref().is_some_and(|t| !t.is_empty())
                })
            })
            .collect();
        let count = |held: &[bool]| held.iter().filter(|&&h| h).count();
        let held = match (count(&held_by_record) == members.len(), places) {
            (true, _) => held_by_record,
            (false, Some(places)) if count(places) == members.len() => places.to_vec(),
            _ => vec![true; members.len()],
        };
        let mut positions = Vec::new();
        let mut records = Vec::new();
        let mut leader = -1;
        let mut members = members.into_iter().enumerate();
        for (i, &holds) in held.iter().enumerate() {
            let base = stored.get(i).copied().flatten();
            let mut position = base.cloned().unwrap_or(Position {
                index: -1,
                old: None,
                template: Some(String::new()),
                offset: [0.0; 2],
                replenished: Some(0.0),
            });
            position.index = -1;
            if holds && let Some((p, member)) = members.next() {
                if o.leader == Some(p) {
                    leader = i as i32;
                }
                match member {
                    Ok(record) => {
                        position.index = i as i32;
                        records.push(record);
                    }
                    // Its place stays empty to be filled again, its
                    // template left unnamed unless the record names it
                    // ([saved-games#save-named-positions]).
                    Err(p) => {
                        position.replenished = Some(o.replacing.get(p).copied().unwrap_or(0.0));
                    }
                }
            }
            positions.push(position);
        }
        (positions, records, leader)
    }

    /// An organization component for the organization at `r`, which the
    /// map has no record of, arranged as `arrangement` says.
    fn fresh_organization(
        &self,
        r: usize,
        arrangement: Option<&tgmap::Arrangement>,
    ) -> Option<Record> {
        let o = &self.world.organizations[r];
        let (layout, slots) = match arrangement {
            Some(a) => (a.layout.to_string(), a.slots.clone()),
            None => (String::new(), Vec::new()),
        };
        Some(Record {
            updatable: idle(),
            version: ORGANIZATION_VERSION,
            layout,
            slots,
            members: Vec::new(),
            positions: Vec::new(),
            leader: -1,
            morale: 1.0,
            formation: o.formation as i32,
            desired_formation: Some(o.formation as i32),
            old: None,
            fighting: Some(Fighting {
                efficiency: o.efficiency,
                formation_aggressive: 0,
                aggressive: 0,
                damage: Damage {
                    attacker: 0,
                    credited: 0,
                    name: String::new(),
                    amount: 0.0,
                    time: 0.0,
                    tail: DamageTail::Words([0, 0]),
                },
            }),
            level: Some(1.0),
            time: Some(0.0),
            position: Some(o.position),
            hq: Some(o.hq.unwrap_or(0)),
            transport: Some(0),
        })
    }

    /// The unit at `u`, written over `record` where it has one; none where
    /// it's gone.
    fn unit(&self, u: usize, record: Option<&Thing>) -> Option<Thing> {
        let world = self.world;
        let unit = &world.units[u];
        if !unit.alive() {
            return None;
        }
        let owner = world.organizations[unit.organization].owner;
        let at = self.standing_at(world.saved_position(u), unit.domain);
        let mut thing = match own(record, &unit.template) {
            Some(record) => record.clone(),
            None => self.fresh(unit.id, &unit.template, owner, at, unit.facing, Vec::new()),
        };
        place(&mut thing, at, unit.facing, owner);
        let most = world.max_health(u);
        let share = if most > 0.0 { unit.health / most } else { 1.0 };
        set_health(&mut thing, share);
        Some(thing)
    }

    /// The plane flying the delivery at `d`, the unit at `u`, written over
    /// `record` where it has one, with the flight, mind and load it goes
    /// on with after loading ([saved-games#save-plane]): on along its run
    /// to where it lets the next go, or back out to where it came in.
    ///
    /// [saved-games#save-plane]: ../../../docs/spec/saved-games.toml
    fn delivery_plane(&self, d: usize, u: usize, record: Option<&Thing>) -> Option<Thing> {
        let world = self.world;
        let delivery = &world.deliveries[d];
        let run = world.saved_run(d);
        let mut thing = self.unit(u, record)?;
        let altitude = delivery.level + delivery.height;
        let [x, y] = world.units[u].position;
        thing.head.position = [x, y, altitude];
        thing.head.flags |= PLANE_OUT;
        let share = if run.top > 0.0 {
            run.path.target_speed / run.top
        } else {
            1.0
        };
        let to = if run.dropping { run.release } else { run.entry };
        let way = match run.dropping {
            true => run.line,
            false => [-run.line[0], -run.line[1]],
        };
        let flight = Flight {
            low: false,
            speed: share,
            height: 1.0,
            unused: [0.0; 3],
            path: run.path,
            circling: run.circling,
            old: None,
            sorties: [0; 3],
            old2: None,
        };
        let aircraft = Aircraft {
            version: AIRCRAFT_VERSION,
            flight: Some(flight),
            updatable: idle(),
        };
        let actor = thing.actor_mut()?;
        let stored = actor.transport().cloned();
        let commands = (actor.aircraft_mind()).map_or_else(Vec::new, |m| m.base.commands.clone());
        let target = delivery.target;
        let started = run.released > 0;
        let mut transport = stored.unwrap_or_else(|| Transport {
            version: TRANSPORT_VERSION,
            template: String::new(),
            layout: None,
            destination: target,
            started: false,
            assigned: true,
            to_deliver: 0,
            delivered: 0,
            old: None,
            last_delivered: Some(0),
            next_slot: 0,
            cargo_cost: Vec::new(),
            cargo_upkeep: Vec::new(),
            summon: Some(None),
            delivered_name: Some(String::new()),
            hq: Some(0),
        });
        if let Some(cargo) = &run.cargo {
            self.put_cargo(&mut transport, cargo, run.released);
        }
        transport.destination = target;
        (transport.started, transport.assigned) = (started, true);
        transport.delivered = run.released as u32;
        transport.to_deliver = run.members as u32;
        self.put_cargo_cost(&mut transport, run.cargo_cost.as_ref());
        if transport.version >= 4 {
            transport.last_delivered = Some(run.regiment.unwrap_or(0));
        }
        if transport.version >= 3 {
            transport.summon = Some(Some(run.entry));
        }
        if transport.version >= 5 {
            transport.delivered_name = Some(delivery.name.clone());
        }
        if transport.version >= 6 {
            // Its regiment takes the place over as it appears.
            transport.hq = Some(delivery.hq.filter(|_| !started).unwrap_or(0));
        }
        let drop = DropRun {
            started,
            scratch: target,
            to: target,
            short: distance(run.release, target),
            run_start: run.release,
            line: run.line,
            release: run.release,
        };
        let fly = Fly {
            start: true,
            thing: 0,
            to: [to[0], to[1], 0.0],
            way: [way[0], way[1], 0.0],
            asks_way: true,
            speed: share,
            with_sortie: false,
            old: None,
        };
        let mind = AircraftMind {
            version: AIRCRAFT_MIND_VERSION,
            base: MindBase {
                updatable: idle(),
                version: MIND_BASE_VERSION,
                denizen_jobs: 0,
                // A delivery from the map's edge has no home.
                target: 0,
                commands,
                attack_target: Some(0),
                states: Some(vec!["aai_transport".into()]),
                command: Some(None),
            },
            states: Some(FlightStates {
                fly: Block {
                    activity: tgck::map::ACTIVE,
                    version: 2,
                    state: fly,
                },
                delivery: Some(Block {
                    activity: tgck::map::ACTIVE,
                    version: 0,
                    state: drop,
                }),
                ..FlightStates::unused()
            }),
        };
        remove_mind(actor);
        remove_components(actor, &["Aircraft", "Transport"]);
        add_component(actor, Component::Aircraft(aircraft));
        add_component(actor, Component::Transport(Box::new(transport)));
        add_component(actor, Component::Mind(Box::new(Mind::Aircraft(mind))));
        // Its mover is what flies it.
        if let State::Decoded { trailer, .. } = &mut actor.state {
            trailer.main_component =
                COMPONENTS.iter().position(|&c| c == "Mover").unwrap_or(3) as i32;
        }
        Some(thing)
    }

    /// Gives `transport` the `cargo` it brings, with its layout where it's
    /// a regiment, and the place of that to look from for the next, `out`
    /// of them put out ([saved-state#last-delivered-next-slot]).
    ///
    /// [saved-state#last-delivered-next-slot]: ../../../docs/spec/saved-state.toml
    fn put_cargo(&self, transport: &mut Transport, cargo: &Id, out: usize) {
        let arrangement = self.raising.arrangement(cargo.as_str());
        transport.template = cargo.to_string();
        transport.next_slot =
            (arrangement.as_ref()).map_or(0, |a| next_place(a.filled(), out) as u32);
        transport.layout = arrangement.map(|a| Layout {
            id: a.layout.to_string(),
            layout: a.layout.to_string(),
            slots: a.slots,
        });
    }

    /// Gives `transport` what its cargo cost and its upkeep, or none of
    /// either once it's started putting it out ([saved-state#cargo-cost-upkeep]).
    ///
    /// [saved-state#cargo-cost-upkeep]: ../../../docs/spec/saved-state.toml
    fn put_cargo_cost(&self, transport: &mut Transport, cost: Option<&(f32, tgdata::Amounts)>) {
        let none = (0.0, tgdata::Amounts::default());
        let (paid, upkeep) = cost.unwrap_or(&none);
        (transport.cargo_cost, transport.cargo_upkeep) =
            cargo_amounts(&self.world.rules().economy, *paid, upkeep);
    }

    /// Writes into `thing`, a boat's unit, the trip it goes on with after
    /// loading ([saved-games#save-boat]): its transport, and its mind
    /// unloading where it's putting out what it brings.
    ///
    /// [saved-games#save-boat]: ../../../docs/spec/saved-games.toml
    fn boat_trip(&self, thing: &mut Thing, trip: &tgsim::SavedTrip) {
        thing.head.flags |= TRANSPORT;
        let Some(actor) = thing.actor_mut() else {
            return;
        };
        mark(actor, Actor::UNLOADING, trip.holding);
        let stored = actor.transport().cloned();
        let mut transport = stored.unwrap_or_else(|| Transport {
            version: TRANSPORT_VERSION,
            template: String::new(),
            layout: None,
            destination: trip.landing,
            started: false,
            assigned: true,
            to_deliver: 0,
            delivered: 0,
            old: None,
            last_delivered: Some(0),
            next_slot: 0,
            cargo_cost: Vec::new(),
            cargo_upkeep: Vec::new(),
            summon: Some(None),
            delivered_name: Some(String::new()),
            hq: Some(0),
        });
        // One stranded has put none out, whatever it counts.
        let out = if trip.started { trip.delivered } else { 0 };
        self.put_cargo(&mut transport, &trip.cargo, out);
        transport.destination = trip.landing;
        (transport.started, transport.assigned) = (trip.started, true);
        transport.to_deliver = trip.members as u32;
        transport.delivered = trip.delivered as u32;
        self.put_cargo_cost(&mut transport, trip.cargo_cost.as_ref());
        if transport.version >= 4 {
            transport.last_delivered = Some(trip.regiment.unwrap_or(0));
        }
        if transport.version >= 3 {
            transport.summon = Some(trip.from);
        }
        if transport.version >= 5 {
            transport.delivered_name = Some(trip.name.clone());
        }
        if transport.version >= 6 {
            transport.hq = Some(0);
        }
        if let (Some(next), Some(mind)) = (trip.unloading, actor.mind_mut()) {
            tgmap::put_unloading(mind, next);
        }
        // A ship's boat's mind names its ship, which it joins on its way
        // back.
        if let (Some(ship), Some(mind)) = (trip.ship, actor.mind_mut()) {
            let home = trip.unloading.is_none() && trip.delivered >= trip.members;
            tgmap::put_joining(mind, ship, home);
        }
        remove_components(actor, &["Transport"]);
        add_component(actor, Component::Transport(Box::new(transport)));
    }

    /// The building at `b`, written over `record` where it has one; none
    /// where it's gone.
    fn building(&self, b: usize, record: Option<&Thing>) -> Option<Thing> {
        let building = &self.world.buildings[b];
        if building.gone() {
            return None;
        }
        let at = self.standing_at(building.position, Domain::Land);
        let mut thing = match own(record, &building.template) {
            Some(record) => record.clone(),
            None => self.fresh(
                building.id,
                &building.template,
                building.owner,
                at,
                building.facing,
                Vec::new(),
            ),
        };
        if let Some(actor) = thing.actor_mut() {
            actor.kingdom = building.owner;
            mark(actor, Actor::UNLOADING, building.walkers.holding());
            let disabled = building.state == tgsim::State::Disabled;
            mark(actor, Actor::DISABLED, disabled);
        }
        if building.uncommanded {
            thing.head.flags |= Head::UNCOMMANDED;
        }
        let most = building.max_health();
        let share = if most > 0.0 {
            building.health / most
        } else {
            1.0
        };
        set_health(&mut thing, share);
        Some(thing)
    }

    /// A record of an actor the map has none of: its head, a body and
    /// `components`.
    fn fresh(
        &self,
        id: u32,
        template: &Id,
        owner: u32,
        at: [f32; 3],
        facing: [f32; 2],
        components: Vec<Component>,
    ) -> Thing {
        new_thing(id, template.as_str(), owner, (at, facing), components)
    }

    /// A thing for each shell, bomb or grenade in flight, each in the
    /// every-tick queue so that it flies on and lands after loading
    /// ([saved-games#save-shell]). One whose weapon has no id or projectile
    /// can't be named again, and one that never lands has no flight to
    /// keep, so neither is written. One that flies on from the `saved`
    /// shells, by thing id, is written over its record there, keeping all
    /// that its flight doesn't change ([saved-games#load-shell-fields]).
    ///
    /// [saved-games#save-shell]: ../../../docs/spec/saved-games.toml
    /// [saved-games#load-shell-fields]: ../../../docs/spec/saved-games.toml
    fn shells(&self, file: &mut MapFile, mut saved: HashMap<u32, Thing>) {
        let world = self.world;
        let now = world.time;
        let scheduled: HashSet<i32> = (file.updatables.periodic.iter().flatten())
            .flat_map(|q| q.slots.iter().flatten())
            .map(|u| u.updatable_id)
            .collect();
        let Some([every_tick, ..]) = file.updatables.periodic.as_mut() else {
            return;
        };
        let Some(slot) = every_tick.slots.first_mut() else {
            return;
        };
        let things = (file.things.iter()).flat_map(|t| std::iter::once(t).chain(t.members()));
        let taken: HashSet<u32> = things.map(|t| t.head.id).collect();
        // A kept shell's id can't go to another thing as well.
        saved.retain(|id, _| !taken.contains(id));
        let kept =
            (world.flying.iter()).filter_map(|p| p.saved_as.filter(|id| saved.contains_key(id)));
        let mut next = (taken.iter().copied().chain(kept))
            .map(|id| id & (ID_SLOTS - 1))
            .max()
            .map_or(1, |s| s + 1);
        let id_of = |t: Target| match t {
            Target::Unit(u) => world.units[u].id,
            Target::Building(b) => world.buildings[b].id,
        };
        for p in &world.flying {
            let shot = p.shot();
            let (Some(template), Some(ability)) = (&shot.projectile, &shot.id) else {
                continue;
            };
            let record = p.saved_as.and_then(|id| saved.remove(&id));
            let was = record
                .as_ref()
                .and_then(|t| t.actor()?.projectile().cloned());
            // Its whole flight never changes once fired.
            let flight = was.as_ref().map_or(p.lands - p.fired, |w| w.flight_time);
            if !(flight > 0.0 && flight.is_finite()) {
                continue;
            }
            let left = (p.lands - now).max(0.0);
            let along = ((flight - left) / flight).clamp(0.0, 1.0);
            let lerp = |a: f32, b: f32| a + (b - a) * along;
            let here = [lerp(p.set_off[0], p.at[0]), lerp(p.set_off[1], p.at[1])];
            // A saved one's shooter or target that isn't in the save stays
            // named as it was.
            let target = (p.target.map(id_of)).or(was.as_ref().map(|w| w.target));
            let target = target.unwrap_or(0);
            let shooter = p.from.map(id_of).or(was.as_ref().map(|w| w.shooter));
            // A point as saved, its height included, while it's where it was.
            let kept_at = |at: [f32; 2], saved: Option<[f32; 3]>| match saved {
                Some(s) if [s[0], s[1]] == at => s,
                _ => self.standing_at(at, Domain::Land),
            };
            let updatable = match was.as_ref().map(|w| w.updatable) {
                Some(u) if u.id >= 0 && scheduled.contains(&u.id) => u,
                _ => {
                    let updatable = Updatable {
                        version: 1,
                        id: file.updatables.count as i32,
                    };
                    file.updatables.count += 1;
                    slot.push(Update {
                        updatable_id: updatable.id,
                        argument: 0,
                    });
                    updatable
                }
            };
            let projectile = Projectile {
                updatable,
                version: PROJECTILE_VERSION,
                // One with no known shooter names none.
                shooter: shooter.unwrap_or(0),
                target,
                start: kept_at(p.set_off, was.as_ref().map(|w| w.start)),
                end: kept_at(p.at, was.as_ref().map(|w| w.end)),
                ability: ability.to_string(),
                damage: Some(p.damage),
                time_left: left,
                flight_time: flight,
                fired_at: p.fired,
                old: None,
                reason: Some(if p.bombard() { BOMBARDMENT } else { ATTACK }),
            };
            let at = (self.standing_at(here, Domain::Land), [0.0, -1.0]);
            let thing = match record {
                Some(record) => over_shell(record, projectile, at.0),
                None => {
                    let generation =
                        (file.ids.generations.get(next as usize)).map_or(0, |&g| u32::from(g));
                    let id = next | generation << 16;
                    next += 1;
                    let mut thing = new_thing(id, template.as_str(), p.by, at, Vec::new());
                    thing.head.created = p.fired;
                    if let Some(actor) = thing.actor_mut() {
                        // Its projectile alone: a shell has no body.
                        actor.states = NEW_THING;
                        (actor.components, actor.template_components) = (0, 0);
                        if let State::Decoded {
                            components,
                            trailer,
                        } = &mut actor.state
                        {
                            components.clear();
                            trailer.main_component = 1;
                        }
                        add_component(actor, Component::Projectile(projectile));
                    }
                    thing
                }
            };
            file.things.push(thing);
        }
    }

    /// Where something in `domain` stands at `at`, with its height.
    fn standing_at(&self, at: [f32; 2], domain: Domain) -> [f32; 3] {
        let ground = &self.map.ground;
        let z = match domain {
            Domain::Land => ground.height_at(at),
            Domain::Naval => ground.float_at(at),
        };
        [at[0], at[1], z]
    }
}

/// A saved shell's `record` with its flight now `projectile`, standing
/// `at`: all else in it, such as its sight, is kept.
fn over_shell(mut record: Thing, projectile: Projectile, at: [f32; 3]) -> Thing {
    record.head.position = at;
    if let Some(actor) = record.actor_mut() {
        remove_components(actor, &["Projectile"]);
        add_component(actor, Component::Projectile(projectile));
    }
    record
}

/// A record of an actor of `template`: its head at `at` and facing its
/// way, a body and `components`. It lists only the components it holds as
/// its template's, so that loading makes the others afresh
/// ([saved-games#load-minds-not-made]).
///
/// [saved-games#load-minds-not-made]: ../../../docs/spec/saved-games.toml
fn new_thing(
    id: u32,
    template: &str,
    owner: u32,
    at: ([f32; 3], [f32; 2]),
    mut components: Vec<Component>,
) -> Thing {
    components.push(Component::Body(Body {
        version: BODY_VERSION,
        updatable: Some(idle()),
        death_time: Some(-1.0),
        health: 1.0,
        sink_time: Some(0.0),
        last_damage_time: Some(-1.0),
    }));
    let mut actor = Actor {
        version: ACTOR_VERSION,
        kingdom: owner,
        states: 0,
        template_components: 0,
        components: 0,
        state: State::Decoded {
            components: Vec::new(),
            trailer: Box::new(Trailer {
                main_component: -1,
                required_object: Some(0),
                old_stance: None,
                saved_group: Some(None),
                group: Some(None),
                map_string: Some(String::new()),
                map_text: None,
                towing: Some([0, 0]),
                number: Some(0),
                lists: Some(TrailerLists {
                    lists: [Vec::new(), Vec::new(), Vec::new()],
                    recent_attacks: Vec::new(),
                }),
                num_deploying: Some(0),
            }),
        },
    };
    for component in components {
        add_component(&mut actor, component);
    }
    Thing {
        head: Head {
            template: template.to_string(),
            class: tgck::map::ACTOR,
            id,
            name: String::new(),
            created: 0.0,
            position: at.0,
            facing: [at.1[0], at.1[1], 0.0],
            flags: 0,
        },
        placement: Placement {
            scale: 1.0,
            variation: -1,
            seen_by: 0,
            remembered: Vec::new(),
        },
        detail: Detail::Actor(actor),
    }
}

/// Gives every mind an updatable id of its own and an entry in the
/// second delayed queue, due at its next slot, so that each thinks again
/// at once after loading, resting ones included
/// ([saved-games#load-updatable-ids]).
///
/// [saved-games#load-updatable-ids]: ../../../docs/spec/saved-games.toml
fn schedule_minds(updatables: &mut Updatables, things: &mut [Thing]) {
    let scheduled: HashSet<i32> = (updatables.delayed.iter())
        .chain(updatables.periodic.iter().flatten())
        .flat_map(|q| q.slots.iter().flatten())
        .map(|u| u.updatable_id)
        .collect();
    let count = &mut updatables.count;
    let queue = &mut updatables.delayed[1];
    if queue.slots.is_empty() {
        return;
    }
    let next = (queue.current_slot as usize + 1) % queue.slots.len();
    let mut minds: Vec<&mut Mind> = Vec::new();
    let mut things: Vec<&mut Thing> = things.iter_mut().collect();
    while let Some(thing) = things.pop() {
        let Some(actor) = thing.actor_mut() else {
            continue;
        };
        // An actor's mind and its organization's members are apart in
        // its record, so take both.
        let State::Decoded { components, .. } = &mut actor.state else {
            continue;
        };
        for component in components {
            match component {
                Component::Mind(mind) => minds.push(mind),
                Component::Organization(o) => things.extend(o.members.iter_mut()),
                _ => {}
            }
        }
    }
    for mind in minds {
        let Some(base) = mind.base_mut() else {
            continue;
        };
        let id = &mut base.updatable.id;
        if *id >= 0 && scheduled.contains(id) {
            continue;
        }
        if *id < 0 {
            *id = *count as i32;
            *count += 1;
        }
        queue.slots[next].push(Update {
            updatable_id: *id,
            argument: 0,
        });
    }
}

/// Gives IDMGR a generation for every slot that `ids` use, counting one
/// past the highest ([saved-games#load-thing-ids]); new things' ids are
/// counted up from the map's highest, with generation 0.
///
/// [saved-games#load-thing-ids]: ../../../docs/spec/saved-games.toml
fn cover_ids(manager: &mut IdManager, ids: impl IntoIterator<Item = u32>) -> Result<(), String> {
    let mut highest = 0;
    for id in ids {
        let (slot, generation) = (id & (ID_SLOTS - 1), id >> 16);
        let kept = manager.generations.get(slot as usize).copied().unwrap_or(0);
        if u32::from(kept) != generation {
            return Err(format!("thing id {id} is past the ids a file can hold"));
        }
        highest = highest.max(slot);
    }
    let slots = highest as usize + 1;
    if manager.generations.len() < slots {
        manager.generations.resize(slots, 0);
    }
    Ok(())
}

/// The world's indices of its units, organizations and buildings, by
/// thing id.
struct Ids {
    units: HashMap<u32, usize>,
    organizations: HashMap<u32, usize>,
    buildings: HashMap<u32, usize>,
}

/// The text string ids stand for, as the map and the game have it.
struct Text {
    map: std::sync::Arc<tgdata::Strings>,
    game: std::sync::Arc<tgdata::Strings>,
}

impl Text {
    fn new(game: &GameData, map: &Map) -> Text {
        Text {
            map: map.strings.clone(),
            game: game.strings(),
        }
    }

    /// The text a save keeps after `id` ([saved-games#display-strings]):
    /// none for an empty id, and the id itself for one with no text.
    ///
    /// [saved-games#display-strings]: ../../../docs/spec/saved-games.toml
    fn of(&self, id: &str) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        let found = self.map.kept(id).or_else(|| self.game.kept(id));
        Some(found.cloned().unwrap_or_else(|| id.to_string()))
    }
}

/// The text kept beside each string id the sections other than the
/// things' show the player.
fn shown(file: &mut MapFile, text: &Text) {
    for team in file.teams.iter_mut().flatten() {
        team.display_text = text.of(&team.display_name);
    }
    for group in &mut file.restriction_groups.groups {
        group.display_text = text.of(&group.display_name);
    }
    for objective in &mut file.objectives.objectives {
        objective.text_shown = text.of(&objective.text);
    }
    let triggers = file.triggers.triggers.iter_mut();
    let elements = triggers.flat_map(|t| {
        (t.events.iter_mut())
            .chain(&mut t.conditions)
            .chain(&mut t.effects)
    });
    for parameter in elements.flat_map(|e| &mut e.parameters) {
        if let tgck::map::Value::String(id) = &parameter.value
            && parameter.source == tgck::map::LOCALIZED_STRING
        {
            parameter.text = text.of(id);
        }
    }
}

/// The text kept beside an actor's map name, and its members'.
fn shown_name(thing: &mut Thing, text: &Text) {
    if let Some(Actor {
        state: State::Decoded { trailer, .. },
        ..
    }) = thing.actor_mut()
    {
        trailer.map_text = text.of(trailer.map_string.as_deref().unwrap_or_default());
    }
    for member in thing.members_mut().into_iter().flatten() {
        shown_name(member, text);
    }
}

/// What each side has explored, a bit per major kingdom on each tile
/// ([saved-games#save-explored-ground]).
///
/// [saved-games#save-explored-ground]: ../../../docs/spec/saved-games.toml
fn explored_tiles(file: &mut MapFile, explored: &[(u16, Vec<bool>)]) {
    for (i, tile) in file.terrain.tiles.iter_mut().enumerate() {
        tile.seen_by = (explored.iter())
            .filter(|(_, tiles)| tiles.get(i).copied().unwrap_or(false))
            .fold(0, |bits, (bit, _)| bits | bit);
    }
}

/// The name `thing` is shown by ([object-display#name-line]): the one its
/// map gives it, else its template's.
///
/// [object-display#name-line]: ../../../docs/spec/object-display.toml
fn shown_as(thing: &Thing, text: &Text, listings: &HashMap<Id, tgdata::Listing>) -> String {
    let map_string = (thing.actor().and_then(Actor::trailer)).and_then(|t| t.map_string.as_deref());
    if let Some(name) = text.of(map_string.unwrap_or_default()) {
        return name;
    }
    let template = &thing.head.template;
    (listings.get(&Id::from(template.as_str())))
        .map_or_else(|| template.clone(), |l| l.name.clone())
}

/// The picture of the building `thing`, shown as `name`, records, as a side
/// took it as `picture` ([saved-games#layout-remembered-view]). Its look and
/// time are never read back, but its name is the thing's own, as AA's saves
/// have it.
///
/// [saved-games#layout-remembered-view]: ../../../docs/spec/saved-games.toml
fn remembered_view(
    thing: &Thing,
    name: String,
    constructing: bool,
    picture: &tgsim::Picture,
) -> tgck::map::Remembered {
    let flags = thing.head.flags;
    let [x, y, _] = thing.head.position;
    tgck::map::Remembered {
        time: picture.time,
        name,
        position: [x, y],
        template: thing.head.template.clone(),
        owner: picture.owner,
        look: 0,
        health: picture.health,
        max_health: picture.max_health,
        running: ((flags >> 30) & 1) as u8,
        // A site's health rises as it's built.
        progress: match constructing {
            true => picture.health,
            false => picture.max_health,
        },
        flags,
    }
}

/// `record`, if it's a record of a `template`: a truck packed from a
/// building, or unpacked into one, keeps the other's id but not its record.
fn own<'a>(record: Option<&'a Thing>, template: &Id) -> Option<&'a Thing> {
    record.filter(|r| r.head.template.eq_ignore_ascii_case(template.as_str()))
}

/// Stands `thing` at `at` facing `facing`, owned by `owner`.
fn place(thing: &mut Thing, at: [f32; 3], facing: [f32; 2], owner: u32) {
    thing.head.position = at;
    thing.head.facing = [facing[0], facing[1], 0.0];
    if let Some(actor) = thing.actor_mut() {
        actor.kingdom = owner;
    }
}

/// Gives an organization's `actor` an experience component holding
/// `experience` where its template's components, `template`, include one
/// and its record has none: a herd's template gives none.
fn give_experience(actor: &mut Actor, template: Option<u32>, experience: f32) {
    let gains = template.is_some_and(|t| t & bit_of("Experience") != 0);
    if gains && actor.experience().is_none() {
        add_component(actor, Component::Experience(Experience { experience }));
    }
}

/// Leaves a `member` whose `record` has no kingdom of its own, as a herd's
/// members have, with none: it goes with its organization's.
fn keep_no_kingdom(member: &mut Thing, record: Option<&Thing>) {
    if record
        .and_then(Thing::actor)
        .is_some_and(|a| a.kingdom == 0)
        && let Some(actor) = member.actor_mut()
    {
        actor.kingdom = 0;
    }
}

/// Sets `thing`'s health, as a share of its most, giving it a body if it
/// has none.
fn set_health(thing: &mut Thing, share: f32) {
    let Some(actor) = thing.actor_mut() else {
        return;
    };
    match actor.body_mut() {
        Some(body) => body.health = share,
        None => add_component(
            actor,
            Component::Body(Body {
                version: BODY_VERSION,
                updatable: Some(idle()),
                death_time: Some(-1.0),
                health: share,
                sink_time: Some(0.0),
                last_damage_time: Some(-1.0),
            }),
        ),
    }
}

/// Whether `thing`'s record has it walking out to its place.
fn deploying(thing: &Thing) -> bool {
    tgmap::Underway::of(thing).is_some_and(|u| u.deploy.is_some())
}

/// Gives `thing` the flags of one walking out while it is, and once it's
/// no longer, takes them off a record that `was` walking, but for the
/// flag a transport has of its own ([saved-games#save-walking-out]).
/// [`BLOCKING`] isn't put back: loading takes it from the template.
///
/// [saved-games#save-walking-out]: ../../../docs/spec/saved-games.toml
fn mark_walking(thing: &mut Thing, was: bool, walking: bool) {
    if walking {
        thing.head.flags = (thing.head.flags | WALKING_OUT) & !BLOCKING;
    } else if was {
        let transport = thing.actor().is_some_and(|a| a.transport().is_some());
        let kept = if transport { TRANSPORT } else { 0 };
        thing.head.flags &= !(WALKING_OUT & !kept);
    }
}

/// One past the place of the last of `out` members put out, in turn, into
/// the `filled` places of a layout; 0 for none out.
fn next_place(filled: impl Iterator<Item = bool>, out: usize) -> usize {
    (filled.enumerate())
        .filter(|&(_, filled)| filled)
        .take(out)
        .last()
        .map_or(0, |(i, _)| i + 1)
}

/// What a transport's cargo cost, `paid` in money, and its `upkeep`, as a
/// transport holds them: one amount for each resource, in the order the
/// data defines them ([saved-state#cargo-cost-upkeep]).
///
/// [saved-state#cargo-cost-upkeep]: ../../../docs/spec/saved-state.toml
fn cargo_amounts(
    economy: &tgdata::EconomyRules,
    paid: f32,
    upkeep: &tgdata::Amounts,
) -> (Vec<f32>, Vec<f32>) {
    let money = economy.stockpiled().next();
    let resources = economy.resources.iter().map(|r| &r.id);
    let cost = resources
        .clone()
        .map(|id| if Some(id) == money { paid } else { 0.0 });
    let upkeep = resources.map(|id| upkeep.get(id.as_str()));
    (cost.collect(), upkeep.collect())
}

/// Sets or clears the state bit `state`, as `actor` is in it or not.
fn mark(actor: &mut Actor, state: u64, on: bool) {
    match on {
        true => actor.states |= state,
        false => actor.states &= !state,
    }
}

/// Adds `component` to `actor`'s record, in record order, as one its
/// template gives it.
fn add_component(actor: &mut Actor, component: Component) {
    let State::Decoded { components, .. } = &mut actor.state else {
        return;
    };
    let bit = component.bit();
    actor.components |= 1 << bit;
    // A mind comes of an actor's class, not its template.
    if !matches!(component, Component::Mind(_)) {
        actor.template_components |= 1 << bit;
    }
    components.push(component);
    components.sort_by_key(|c| record_place(c.bit()));
}

/// The components each template gives its things, a bit each of
/// [`COMPONENTS`], by template.
type TemplateComponents = HashMap<Id, u32>;

/// Writes the speed a unit is going at into its mover, where its record
/// has one ([saved-state#mover-speed]). One without is given a fresh mover
/// on loading, at a standstill.
///
/// [saved-state#mover-speed]: ../../../docs/spec/saved-state.toml
fn put_speed(thing: &mut Thing, midway: &tgmap::Underway) {
    if let Some(mover) = thing.actor_mut().and_then(Actor::mover_mut) {
        mover.speed = midway.speed.unwrap_or(0.0);
    }
}

/// Writes what an organization or unit is in the middle of into its
/// `mind`, standing `at`, over the orders already written there.
fn put_midway(mind: &mut Mind, midway: &tgmap::Underway, at: [f32; 2], now: f32) {
    match mind {
        Mind::Organization(OrganizationMind {
            base: Some(base),
            rest: Some(rest),
            facing,
            ..
        }) => {
            let states = base.states.get_or_insert_with(Vec::new);
            midway.put_organization(rest, states, at);
            // The way it has still to turn to, (0, 0) for none
            // ([saved-state#group-pending-facing]).
            //
            // [saved-state#group-pending-facing]: ../../../docs/spec/saved-state.toml
            if let Some(facing) = facing {
                *facing = midway.facing.unwrap_or([0.0, 0.0]);
            }
        }
        Mind::Element(ElementMind {
            base: Some(base),
            rest: Some(rest),
            ..
        }) => {
            let states = base.states.get_or_insert_with(Vec::new);
            midway.put_unit(rest, states, &base.commands, at, now);
        }
        _ => {}
    }
}

/// Gives `thing` a mind with no orders if it has none and its template has
/// one, and a unit's mind the element and mover it needs
/// ([saved-games#load-minds-not-made]); whether it has a mind now.
///
/// [saved-games#load-minds-not-made]: ../../../docs/spec/saved-games.toml
fn give_mind(thing: &mut Thing, templates: &TemplateComponents) -> bool {
    let template = templates.get(&Id::from(thing.head.template.as_str()));
    let Some(actor) = thing.actor_mut() else {
        return false;
    };
    let has = |bit| (actor.template_components | template.copied().unwrap_or(0)) & bit_of(bit) != 0;
    let unit = !has("Organization") && !has("Aircraft") && has("Element");
    if actor.components & bit_of("Mind") == 0 {
        let mind = match () {
            _ if has("Organization") => Some(Mind::Organization(OrganizationMind::default())),
            _ if unit => Some(Mind::Element(ElementMind::default())),
            _ => None,
        };
        if let Some(mind) = mind {
            add_component(actor, Component::Mind(Box::new(mind)));
        }
    }
    if matches!(actor.mind(), Some(Mind::Element(_))) {
        if actor.components & bit_of("Element") == 0 {
            let element = ElementState {
                version: ELEMENT_VERSION,
                updatable: Some(idle()),
                old: None,
                damages: Some(Vec::new()),
            };
            add_component(actor, Component::Element(element));
        }
        // Loading makes a mover only when the record leaves it out of its
        // template's components too.
        if actor.components & bit_of("Mover") == 0 {
            actor.template_components &= !bit_of("Mover");
        }
    }
    actor.components & bit_of("Mind") != 0
}

/// The component named `name`'s bit in an actor's components.
fn bit_of(name: &str) -> u32 {
    let bit = COMPONENTS.iter().position(|&c| c == name);
    bit.map_or(0, |b| 1 << b)
}

/// Gives a regiment and each of its members a mind, or, where one of them
/// can't have one, takes every mind away: a regiment with a mind whose
/// member has none crashes the game ([saved-games#load-minds-not-made]).
///
/// [saved-games#load-minds-not-made]: ../../../docs/spec/saved-games.toml
fn minds_together(regiment: &mut Thing, templates: &TemplateComponents) {
    let mut all = true;
    for member in regiment.members_mut().into_iter().flatten() {
        all &= give_mind(member, templates);
    }
    if all && give_mind(regiment, templates) {
        return;
    }
    if let Some(actor) = regiment.actor_mut() {
        remove_mind(actor);
    }
    for member in regiment.members_mut().into_iter().flatten() {
        if let Some(actor) = member.actor_mut() {
            remove_mind(actor);
        }
    }
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Takes the components named `names` out of `actor`'s record.
fn remove_components(actor: &mut Actor, names: &[&str]) {
    let bits = names.iter().fold(0, |bits, name| bits | bit_of(name));
    let State::Decoded { components, .. } = &mut actor.state else {
        return;
    };
    components.retain(|c| bits & 1 << c.bit() == 0);
    actor.components &= !bits;
}

/// A flight path of one straight piece from `from` to `to`, flown at
/// `speed`.
fn straight_path(from: [f32; 3], to: [f32; 3], speed: f32) -> FlightPath {
    let length = distance([from[0], from[1]], [to[0], to[1]]);
    let way = match length > 0.0 {
        true => [(to[0] - from[0]) / length, (to[1] - from[1]) / length, 0.0],
        false => [0.0, -1.0, 0.0],
    };
    let third = |k: f32| std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k / 3.0);
    let piece = FlightPiece {
        version: 2,
        points: [from, third(1.0), third(2.0), to],
        length,
        ground_length: Some(length),
        end_way: way,
        end_speed: speed,
        start_speed: speed,
    };
    FlightPath {
        pieces: vec![piece],
        height: from[2],
        target_speed: speed,
        length,
        speed,
        ..FlightPath::empty()
    }
}

/// Puts every plane out of its stock in the every-tick queue by its
/// mover, which is what flies it: without that, it hangs where it is
/// for the rest of the match ([saved-games#save-plane]).
///
/// [saved-games#save-plane]: ../../../docs/spec/saved-games.toml
fn fly_planes(updatables: &mut Updatables, things: &mut [Thing]) {
    let Some([every_tick, ..]) = updatables.periodic.as_mut() else {
        return;
    };
    let queued: HashSet<i32> = (every_tick.slots.iter().flatten())
        .map(|u| u.updatable_id)
        .collect();
    let count = &mut updatables.count;
    for thing in things {
        // A boat has the flag too, but no flight.
        let flies = thing.actor().is_some_and(|a| a.aircraft().is_some());
        if thing.head.flags & PLANE_OUT == 0 || !flies {
            continue;
        }
        let Some(mover) = thing.actor_mut().and_then(Actor::mover_mut) else {
            continue;
        };
        let id = &mut mover.updatable.id;
        if *id >= 0 && queued.contains(id) {
            continue;
        }
        if *id < 0 {
            *id = *count as i32;
            *count += 1;
        }
        if let Some(slot) = every_tick.slots.first_mut() {
            slot.push(Update {
                updatable_id: *id,
                argument: 0,
            });
        }
    }
}

/// Takes `actor`'s mind out of its record.
fn remove_mind(actor: &mut Actor) {
    let State::Decoded { components, .. } = &mut actor.state else {
        return;
    };
    components.retain(|c| !matches!(c, Component::Mind(_)));
    actor.components &= !bit_of("Mind");
}

/// Where a component's state comes in an actor's record: Construction
/// first, Mind last, the others by bit.
fn record_place(bit: u32) -> u32 {
    let named = |name| COMPONENTS.iter().position(|&c| c == name).map(|b| b as u32);
    match bit {
        b if Some(b) == named("Construction") => 0,
        b if Some(b) == named("Mind") => u32::MAX,
        b => b + 1,
    }
}

/// An updatable that isn't scheduled.
fn idle() -> Updatable {
    Updatable { version: 1, id: -1 }
}

/// The ids of `thing` and its members.
fn ids_in(thing: &Thing) -> Vec<u32> {
    std::iter::once(thing.head.id)
        .chain(thing.members().iter().flat_map(ids_in))
        .collect()
}

/// A commander's record of a special operation at game time `now`: when
/// it was last used, where it's still recharging.
fn ability(op: &tgsim::SpecialOp, now: f32) -> Ability {
    let recharging = op.left > 0.0;
    Ability {
        version: 1,
        use_count: u32::from(recharging),
        last_used: match recharging {
            true => now - (op.recharge - op.left),
            false => tgmap::NEVER_USED,
        },
        unused1: 0,
        usable: 1,
        active_targets: Some(Vec::new()),
    }
}

/// The value KINGDOMS keeps for where an objective stands.
fn standing(standing: Standing) -> u32 {
    match standing {
        Standing::Active => 0,
        Standing::Completed => 1,
        Standing::Failed => 2,
    }
}

/// `at` as a Windows file time: 100-nanosecond ticks since 1601.
fn filetime(at: SystemTime) -> u64 {
    const FROM_1601: u64 = 11_644_473_600;
    let since = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    (since.as_secs() + FROM_1601) * 10_000_000 + u64::from(since.subsec_nanos() / 100)
}

/// What each computer player in the match goes by, by player id: one that
/// took a side over by its name in `taken_over`, and the rest, those of
/// `profiles` on no side of the `people`, after their profile among `sais`,
/// each made unlike the people and those before it by `numbered`
/// ([multiplayer#computer-player-names]).
///
/// [multiplayer#computer-player-names]: ../../../docs/spec/multiplayer.toml
fn computer_names(
    taken_over: &BTreeMap<u32, String>,
    profiles: &BTreeMap<u32, Id>,
    people: &BTreeMap<u32, String>,
    sais: &[tgdata::Sai],
    numbered: &str,
) -> BTreeMap<u32, String> {
    let mut names = taken_over.clone();
    for (&player, profile) in profiles {
        if names.contains_key(&player) || people.contains_key(&player) {
            continue;
        }
        let sai = sais.iter().find(|s| s.id == *profile);
        let name = sai.map_or_else(|| profile.to_string(), |s| s.name.clone());
        let taken = |n: &str| people.values().chain(names.values()).any(|m| m == n);
        let name = crate::names::unique(&name, numbered, taken);
        names.insert(player, name);
    }
    names
}

/// The players MAP_HEADER lists, of the `sides` (by player id, with the
/// kingdom each is): the `people`, the one on the `local` side marked as
/// played here so that loading puts them back on it, and the `computers`,
/// each under the name it goes by, which a lobby matches it by
/// ([saved-games#save-players-list]). A header from before version 5
/// marks none.
///
/// [saved-games#save-players-list]: ../../../docs/spec/saved-games.toml
fn listed<'a>(
    sides: impl Iterator<Item = (u32, &'a str)>,
    local: Option<u32>,
    people: &BTreeMap<u32, String>,
    computers: &BTreeMap<u32, String>,
    version: u32,
) -> Vec<tgck::map::Player> {
    let theirs = |id: u32| match (people.get(&id), computers.get(&id)) {
        (Some(name), _) => Some((name.clone(), false)),
        (None, Some(name)) => Some((name.clone(), true)),
        (None, None) => None,
    };
    (sides.filter_map(|(id, kingdom)| {
        let (name, ai) = theirs(id)?;
        Some(tgck::map::Player {
            ai,
            kingdom: kingdom.to_string(),
            name,
            local: (version >= 5).then_some(local == Some(id)),
        })
    }))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tgck::map::UpdateQueue;

    /// The bits of the components named.
    fn bits(names: &[&str]) -> u32 {
        (names.iter())
            .map(|n| 1 << COMPONENTS.iter().position(|c| c == n).unwrap())
            .fold(0, |a, b| a | b)
    }

    /// The components of the templates the tests use.
    fn templates() -> TemplateComponents {
        HashMap::from([
            (Id::from("regiment"), bits(&["Body", "Organization"])),
            (Id::from("man"), bits(&["Body", "Mover", "Element"])),
            (
                Id::from("plane"),
                bits(&["Body", "Mover", "Element", "Aircraft"]),
            ),
        ])
    }

    /// A fresh regiment of fresh members of the templates named.
    fn regiment(members: &[&str]) -> Thing {
        let members = (members.iter().enumerate())
            .map(|(i, &t)| new_thing(2 + i as u32, t, 0, Default::default(), Vec::new()))
            .collect();
        let organization = Record {
            updatable: idle(),
            version: ORGANIZATION_VERSION,
            layout: String::new(),
            slots: Vec::new(),
            members,
            positions: Vec::new(),
            leader: -1,
            morale: 1.0,
            formation: 0,
            desired_formation: None,
            old: None,
            fighting: None,
            level: None,
            time: None,
            position: None,
            hq: None,
            transport: None,
        };
        let components = vec![Component::Organization(organization)];
        new_thing(1, "regiment", 0, Default::default(), components)
    }

    /// Whether the regiment and each member have minds.
    fn minds(regiment: &Thing) -> Vec<bool> {
        (std::iter::once(regiment).chain(regiment.members()))
            .map(|t| t.actor().unwrap().mind().is_some())
            .collect()
    }

    #[test]
    fn the_header_lists_everyone_by_name_and_the_person_as_played_here() {
        let sides = [(1, "kingdom_0"), (2, "kingdom_1"), (3, "kingdom_2")];
        let computers = BTreeMap::from([(1, "Zhukov AI".to_string())]);
        let people = BTreeMap::from([(2, "Ann".to_string()), (3, "Bea".to_string())]);
        let players = listed(sides.into_iter(), Some(2), &people, &computers, 7);
        let read: Vec<_> = (players.iter())
            .map(|p| (p.kingdom.as_str(), p.name.as_str(), p.ai, p.local))
            .collect();
        assert_eq!(
            read,
            [
                ("kingdom_0", "Zhukov AI", true, Some(false)),
                ("kingdom_1", "Ann", false, Some(true)),
                ("kingdom_2", "Bea", false, Some(false)),
            ]
        );
        let old = listed(sides.into_iter(), Some(2), &people, &computers, 4);
        assert!(old.iter().all(|p| p.local.is_none()));
    }

    #[test]
    fn computer_players_go_by_their_profiles_made_unique_or_the_name_they_took_over_by() {
        let sai = |id: &str, name: &str| tgdata::Sai {
            id: Id::from(id),
            name: name.into(),
            nations: Vec::new(),
            factions: Vec::new(),
            public: true,
            easiest: false,
        };
        let sais = [sai("zhukov_sai", "Zhukov AI"), sai("konev_sai", "Konev AI")];
        let profiles = BTreeMap::from([
            (1, Id::from("zhukov_sai")),
            (2, Id::from("konev_sai")),
            (3, Id::from("zhukov_sai")),
            (7, Id::from("konev_sai")),
            (4, Id::from("zhukov_sai")),
            (5, Id::from("unknown_sai")),
        ]);
        let taken_over = BTreeMap::from([(4, "Bob AI".to_string())]);
        let people = BTreeMap::from([(2, "Ann".to_string()), (6, "Konev AI".to_string())]);
        let names = computer_names(&taken_over, &profiles, &people, &sais, "%s (%d)");
        assert_eq!(
            names,
            BTreeMap::from([
                (1, "Zhukov AI".to_string()),
                (3, "Zhukov AI (1)".to_string()),
                (4, "Bob AI".to_string()),
                (5, "unknown_sai".to_string()),
                (7, "Konev AI (1)".to_string()),
            ])
        );
    }

    #[test]
    fn a_regiment_and_its_members_have_minds_together() {
        let mut whole = regiment(&["man", "man"]);
        minds_together(&mut whole, &templates());
        assert_eq!(minds(&whole), [true, true, true]);
        // Each member's mind with the element it needs, and a mover
        // made afresh since its record holds none.
        for member in whole.members() {
            let actor = member.actor().unwrap();
            assert_ne!(actor.components & bit_of("Element"), 0);
            assert_eq!(actor.template_components & bit_of("Mover"), 0);
        }
        // So is a map's record that lists a mover it doesn't hold.
        let mut listed = regiment(&["man"]);
        let member = &mut listed.members_mut().unwrap()[0];
        member.actor_mut().unwrap().template_components = bits(&["Body", "Mover", "Element"]);
        minds_together(&mut listed, &templates());
        let actor = listed.members()[0].actor().unwrap();
        assert_eq!(actor.template_components & bit_of("Mover"), 0);

        let mut mixed = regiment(&["man", "plane"]);
        give_mind(&mut mixed, &templates());
        minds_together(&mut mixed, &templates());
        assert_eq!(minds(&mixed), [false, false, false]);
    }

    #[test]
    fn a_saved_shell_keeps_its_record_as_its_flight_goes_on() {
        // `saved-games#load-shell-fields`, `saved-games#save-shell-sight`
        let flight = |left: f32| Projectile {
            updatable: Updatable { version: 1, id: 5 },
            version: PROJECTILE_VERSION,
            shooter: 2,
            target: 3,
            start: [0.0, 0.0, 1.0],
            end: [10.0, 0.0, 4.0],
            ability: "rocket".into(),
            damage: Some(20.0),
            time_left: left,
            flight_time: 0.6,
            fired_at: 99.4,
            old: None,
            reason: Some(ATTACK),
        };
        let sight = Component::Framed {
            bit: bit_of("Detection").trailing_zeros(),
            data: vec![1, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0],
        };
        let mut record = new_thing(70, "rocket_projectile", 2, Default::default(), Vec::new());
        record.head.flags = 1 << 8;
        let actor = record.actor_mut().unwrap();
        remove_components(actor, &["Body"]);
        add_component(actor, sight.clone());
        add_component(actor, Component::Projectile(flight(0.5)));
        let bits = (actor.components, actor.template_components);

        let written = over_shell(record, flight(0.25), [5.0, 0.0, 3.0]);
        assert_eq!((written.head.id, written.head.flags), (70, 1 << 8));
        assert_eq!(written.head.position, [5.0, 0.0, 3.0]);
        let actor = written.actor().unwrap();
        assert_eq!((actor.components, actor.template_components), bits);
        assert_eq!(actor.projectile(), Some(&flight(0.25)));
        let State::Decoded { components, .. } = &actor.state else {
            panic!("undecoded");
        };
        assert!(components.contains(&sight));
    }

    #[test]
    fn walking_out_flags_go_on_while_walking_and_off_once_there() {
        // `saved-games#save-walking-out`
        let mut unit = new_thing(2, "soldier", 0, Default::default(), Vec::new());
        unit.head.flags = BLOCKING;
        mark_walking(&mut unit, false, true);
        assert_eq!(unit.head.flags, WALKING_OUT);
        mark_walking(&mut unit, true, false);
        assert_eq!(unit.head.flags, 0);
        // Only a record that was walking loses them.
        unit.head.flags = WALKING_OUT;
        mark_walking(&mut unit, false, false);
        assert_eq!(unit.head.flags, WALKING_OUT);
    }

    #[test]
    fn a_transports_cargo_cost_and_upkeep_go_one_for_each_resource_in_order() {
        // `saved-state#cargo-cost-upkeep`
        let economy = tgdata::EconomyRules {
            resources: vec![
                tgdata::ResourceKind::stockpiled("money"),
                tgdata::ResourceKind::upkeep("fuel", Default::default()),
                tgdata::ResourceKind::upkeep("ammo", Default::default()),
            ],
            ..Default::default()
        };
        let mut upkeep = tgdata::Amounts::default();
        upkeep.set("ammo", 10.0);
        let (cost, upkeep) = cargo_amounts(&economy, 100.0, &upkeep);
        assert_eq!(cost, [100.0, 0.0, 0.0]);
        assert_eq!(upkeep, [0.0, 0.0, 10.0]);
    }

    #[test]
    fn the_next_place_counts_every_place_up_to_the_last_filled() {
        // `saved-state#last-delivered-next-slot`
        let next = |filled: &[bool], out| next_place(filled.iter().copied(), out);
        let whole = [true; 9];
        assert_eq!([0, 2, 9].map(|out| next(&whole, out)), [0, 2, 9]);
        let gaps = [false, true, true, false, true, false];
        assert_eq!([0, 1, 2, 3].map(|out| next(&gaps, out)), [0, 2, 3, 5]);
    }

    #[test]
    fn a_boat_is_unloading_only_while_what_it_put_out_walks() {
        let mut boat = new_thing(2, "boat", 0, Default::default(), Vec::new());
        let actor = boat.actor_mut().unwrap();
        let before = actor.states;
        mark(actor, Actor::UNLOADING, true);
        assert_eq!(actor.states, before | Actor::UNLOADING);
        mark(actor, Actor::UNLOADING, false);
        assert_eq!(actor.states, before & !Actor::UNLOADING);
    }

    #[test]
    fn a_disabled_building_healed_in_part_is_stored_as_disabled() {
        let mut house = new_thing(2, "house", 1, Default::default(), Vec::new());
        let actor = house.actor_mut().unwrap();
        mark(actor, Actor::DISABLED, true);
        assert!(actor.state_ids().any(|s| s == "disabled"));
        mark(actor, Actor::DISABLED, false);
        assert!(!actor.state_ids().any(|s| s == "disabled"));
    }

    #[test]
    fn a_herd_gets_no_experience_and_its_members_no_kingdom() {
        let mut herd = regiment(&["camel"]);
        let actor = herd.actor_mut().unwrap();
        give_experience(actor, Some(bits(&["Organization", "Detection"])), 0.0);
        assert!(actor.experience().is_none());
        assert_eq!(actor.components & bit_of("Experience"), 0);
        give_experience(actor, Some(bits(&["Organization", "Experience"])), 3.0);
        assert_eq!(actor.experience(), Some(3.0));

        // A member written over its record takes the herd's owner, then
        // goes back to the record's lack of one.
        let record = herd.members()[0].clone();
        let mut member = record.clone();
        place(&mut member, [0.0; 3], [0.0, 1.0], 10613);
        keep_no_kingdom(&mut member, Some(&record));
        assert_eq!(member.actor().unwrap().kingdom, 0);
        let mut owned = record.clone();
        owned.actor_mut().unwrap().kingdom = 4;
        let mut member = owned.clone();
        place(&mut member, [0.0; 3], [0.0, 1.0], 5);
        keep_no_kingdom(&mut member, Some(&owned));
        assert_eq!(member.actor().unwrap().kingdom, 5);
    }

    #[test]
    fn a_picture_is_of_the_building_as_its_side_last_saw_it() {
        let mut thing = new_thing(5, "hut", 2, ([4.0, 6.0, 1.0], [0.0, 1.0]), Vec::new());
        thing.head.flags = 1 << 30 | 4;
        let picture = tgsim::Picture {
            time: 12.0,
            owner: 3,
            health: 30.0,
            max_health: 40.0,
        };
        let view = remembered_view(&thing, "Hut".into(), false, &picture);
        assert_eq!(view.position, [4.0, 6.0]);
        assert_eq!((view.name.as_str(), view.template.as_str()), ("Hut", "hut"));
        assert_eq!((view.owner, view.health, view.max_health), (3, 30.0, 40.0));
        assert_eq!(
            (view.running, view.flags, view.progress),
            (1, 1 << 30 | 4, 40.0)
        );
        assert_eq!(
            remembered_view(&thing, String::new(), true, &picture).progress,
            30.0
        );
    }

    #[test]
    fn a_fresh_record_lists_only_the_components_it_holds_as_its_templates() {
        let thing = new_thing(1, "man", 0, Default::default(), Vec::new());
        let actor = thing.actor().unwrap();
        assert_eq!(actor.template_components, bits(&["Body"]));
        assert_eq!(actor.components, bits(&["Body"]));
    }

    #[test]
    fn every_mind_is_given_an_id_and_thinks_at_the_next_slot() {
        let queue = |slots| UpdateQueue {
            current_slot: 79,
            slots: vec![Vec::new(); slots],
        };
        let mut updatables = Updatables {
            count: 10,
            delayed: [queue(5), queue(80)],
            periodic: None,
        };
        let mut things = vec![regiment(&["man", "man"])];
        minds_together(&mut things[0], &templates());
        schedule_minds(&mut updatables, &mut things);
        assert_eq!(updatables.count, 13);
        let mut due: Vec<i32> = (updatables.delayed[1].slots[0].iter())
            .map(|u| u.updatable_id)
            .collect();
        due.sort();
        assert_eq!(due, [10, 11, 12]);
        // Once scheduled, a mind isn't scheduled again.
        schedule_minds(&mut updatables, &mut things);
        assert_eq!(updatables.delayed[1].slots[0].len(), 3);
    }

    #[test]
    fn ids_get_generations_up_to_one_past_the_highest_slot() {
        let mut ids = IdManager {
            next_slot: 7,
            generations: vec![0, 0, 3],
        };
        cover_ids(&mut ids, [1, 2 | 3 << 16, 5]).unwrap();
        assert_eq!(ids.generations, [0, 0, 3, 0, 0, 0]);
        assert_eq!(ids.next_slot, 7);
        // A generation the slot doesn't have can't be loaded.
        assert!(cover_ids(&mut ids, [1 | 1 << 16]).is_err());
        assert!(cover_ids(&mut ids, [9 | 2 << 16]).is_err());
    }

    #[test]
    fn a_file_time_counts_tenths_of_microseconds_from_1601() {
        assert_eq!(filetime(SystemTime::UNIX_EPOCH), 116_444_736_000_000_000);
        let later = SystemTime::UNIX_EPOCH + std::time::Duration::from_micros(1_000_001);
        assert_eq!(filetime(later), 116_444_736_010_000_010);
    }
}
