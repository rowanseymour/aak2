//! A map as the editor and the game work with it, built from the stored form
//! that [`tgck::Map`] reads and the definitions in [`tgdata`].

mod areas;
mod buildings;
mod cameras;
mod cutting;
pub mod described;
#[cfg(test)]
mod fixtures;
pub mod generator;
mod ground;
mod levelling;
mod nearest;
mod obstacle;
mod orders;
mod outline;
mod path_areas;
pub mod pathing;
mod props;
mod random;
mod regions;
mod tile;
mod tile_terrains;
mod towns;
mod underway;
mod units;

pub use areas::{Area, AreaShape};
pub use buildings::Building;
pub use cameras::Camera;
pub use ground::{Ground, Tilt};
pub use obstacle::Obstacle;
pub use orders::{Carried, Orders, put_joining, put_unloading};
pub use outline::Outline;
pub use path_areas::{Chain, MOST_AREAS, PathArea, PathAreas};
pub use pathing::{Domain, Pathing, Zone};
pub use props::{Prop, PropTemplate};
pub use random::{Chosen, RandomMap, Sliders, group_scale, slider_step};
pub use regions::{Region, RegionKind, Regions};
pub use tgck::map::Relation;
pub use tgck::map::Remembered;
pub use tgck::map::Sun;
pub use tgck::map::{Denizen, Sortie as SortieRecord};
pub use tgck::map::{FlightPath, FlightPiece};
pub use underway::{Deploy, Route as SavedRoute, Spirit, Underway};

/// A map's triggers, as its file holds them.
pub mod triggers {
    pub use tgck::map::{Element, Parameter, Trigger, Triggers, Value};
}
pub use tile::Tile;
pub use tile_terrains::{TerrainIndex, TileTerrain, TileTerrains};
pub use triggers::Triggers;
pub use units::{
    Arrangement, BUILDING_PADDING, Division, Formation, Member, Organization, Outcome, Packs,
    Player, Recruits, START_LOCATION, Team, Trailer, UNPACKED_FACING, Unpacks, owner, relation,
};

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tgck::map::{Rule, RuleValue, Terrain, Thing, Value};
use tgdata::{GameData, Id, Nation, RuleKind, RuleValues, Shape};

pub struct Map {
    /// The file name without its extension, e.g. `(2v2)Berlin`.
    pub title: String,
    /// The map's own text, such as the names it gives its cities and sides.
    pub strings: Arc<tgdata::Strings>,
    pub ground: Ground,
    pub terrain: Terrain,
    pub things: Vec<Thing>,
    /// Which organization members' records depend on.
    pub world_version: u32,
    pub sun: Sun,
    /// The weather falling as the match starts, by id: the map's own, or
    /// a random map's pick.
    pub weather: Option<Id>,
    pub players: Vec<Player>,
    pub teams: Vec<Team>,
    pub organizations: Vec<Organization>,
    pub buildings: Vec<Building>,
    /// The settlements that came with the centres put in place of
    /// placeholders. Being invisible, they aren't among [`Map::things`].
    pub settlements: Vec<Settlement>,
    /// The obstacles that aren't buildings, such as trees and rocks.
    pub scenery: Vec<Obstacle>,
    /// The scenery a building going up in play clears from under it, by
    /// id, each with its blocking shape though it blocks nothing.
    pub clearable: Vec<(u32, Obstacle)>,
    pub pathing: Pathing,
    /// The terrain under each tile, for what it does to those on it.
    pub tile_terrains: TileTerrains,
    /// The patches of ground computer players and long moves plan over.
    pub regions: Regions,
    /// The ids of the things among [`Map::things`] with no room where the
    /// map has them, for the ground under them or something stored before
    /// them, which the game leaves out and the editor keeps. An
    /// organization with a member like that is here whole, members and all.
    pub crowded: HashSet<u32>,
    /// What the map holds that the game can't place, as it loads.
    pub warnings: Vec<String>,
    /// The map's scripting, where it could be read.
    pub triggers: Option<Triggers>,
    /// The objectives its triggers can give the sides.
    pub objectives: Vec<Objective>,
    /// The regions its triggers test things against.
    pub areas: Vec<Area>,
    /// The views its triggers move the camera to.
    pub cameras: Vec<Camera>,
    /// The sight-givers and markers placed in it.
    pub props: Vec<Prop>,
    /// The soft shape of each organization template, which places a
    /// regiment of it in an area.
    pub organization_soft: HashMap<Id, Shape>,
    /// The world rules the map stores, which those chosen for the match
    /// replace.
    pub rules: StoredRules,
    /// The properties things are given for good as the map is made, by
    /// thing id, such as a random map's groups give what they place.
    pub given: HashMap<u32, Vec<Id>>,
    /// The number each side last gave a regiment of each template, by
    /// player id and template, where the map keeps them
    /// ([messages#saved-numbers]).
    ///
    /// [messages#saved-numbers]: ../../../docs/spec/messages.toml
    pub numbers: std::collections::BTreeMap<(u32, Id), u32>,
    /// For a saved game, the steps the match had run, the game time they
    /// had brought it to and the state its random numbers were drawn from.
    pub clock: Option<(u64, f32, u32)>,
    /// For a saved game, each side's general as saved, by player id.
    pub generals: HashMap<u32, General>,
    /// For a saved game, what each organization and lone unit was ordered
    /// to do, by thing id.
    pub orders: HashMap<u32, Orders>,
    /// For a saved game, what each organization and unit was in the
    /// middle of beyond its orders, by thing id.
    pub underway: HashMap<u32, Underway>,
    /// For a saved game, the tiles each side had explored, by player id,
    /// row-major from the south-west corner ([saved-games#seen-masks]).
    ///
    /// [saved-games#seen-masks]: ../../../docs/spec/saved-games.toml
    pub explored: std::collections::BTreeMap<u32, Vec<bool>>,
    /// For a saved game, the pictures sides kept of things under the fog,
    /// by thing id, each with the player id keeping it
    /// ([saved-games#remembered-views]).
    ///
    /// [saved-games#remembered-views]: ../../../docs/spec/saved-games.toml
    pub remembered: HashMap<u32, Vec<(u32, tgck::map::Remembered)>>,
    /// For a saved game, the player ids that had explored each thing, by
    /// thing id ([saved-games#seen-masks]).
    ///
    /// [saved-games#seen-masks]: ../../../docs/spec/saved-games.toml
    pub explored_things: HashMap<u32, Vec<u32>>,
    /// For a saved game, the shells, bombs and grenades it had in flight,
    /// which aren't among its things.
    pub flying: Vec<Flying>,
    /// For a saved game, the planes it had out: their flight, mind and
    /// what they carry. Each is among its things too, as a unit.
    pub aloft: Vec<Aloft>,
    /// For a saved game, the boats it had on a trip. Each is among its
    /// things too, as a unit.
    pub afloat: Vec<Afloat>,
    /// For a saved game, its sorties under way.
    pub sorties: Vec<SortieRecord>,
    /// For a saved game, what each building or unit that houses planes
    /// keeps for them, by its thing id.
    pub stocks: HashMap<u32, Denizen>,
    /// Past every id the map has given out, including those of things it
    /// left out, since triggers name things by id.
    first_free: u32,
}

/// A shell, bomb or grenade a saved game had in flight
/// ([saved-games#layout-projectile]).
///
/// [saved-games#layout-projectile]: ../../../docs/spec/saved-games.toml
#[derive(Debug, Clone, PartialEq)]
pub struct Flying {
    pub id: u32,
    pub template: Id,
    /// The player id of the kingdom it's stored under.
    pub kingdom: u32,
    /// Where it was.
    pub at: [f32; 3],
    pub projectile: tgck::map::Projectile,
}

/// A plane a saved game had out ([saved-games#load-plane-carries-on]).
///
/// [saved-games#load-plane-carries-on]: ../../../docs/spec/saved-games.toml
#[derive(Debug, Clone, PartialEq)]
pub struct Aloft {
    pub id: u32,
    pub template: Id,
    pub kingdom: u32,
    /// Where it was, its height included, and the way it was heading.
    pub at: [f32; 3],
    pub facing: [f32; 2],
    pub aircraft: tgck::map::Aircraft,
    pub mind: tgck::map::AircraftMind,
    pub transport: Option<tgck::map::Transport>,
}

impl Aloft {
    /// What `thing` has out, if it's a plane with a mind.
    fn of(thing: &Thing) -> Option<Aloft> {
        let actor = thing.actor()?;
        let [x, y, _] = thing.head.facing;
        Some(Aloft {
            id: thing.head.id,
            template: Id::from(thing.head.template.as_str()),
            kingdom: actor.kingdom,
            at: thing.head.position,
            facing: [x, y],
            aircraft: actor.aircraft()?.clone(),
            mind: actor.aircraft_mind()?.clone(),
            transport: actor.transport().cloned(),
        })
    }
}

/// A boat a saved game had on a trip ([saved-games#load-boat-carries-on]).
///
/// [saved-games#load-boat-carries-on]: ../../../docs/spec/saved-games.toml
#[derive(Debug, Clone, PartialEq)]
pub struct Afloat {
    pub id: u32,
    pub transport: tgck::map::Transport,
    /// When it puts its next passenger out, if it's unloading.
    pub unloading: Option<f32>,
    /// Whether it holds the state `unloading`, what it put out still
    /// walking to its place.
    pub holding: bool,
    /// The thing id its mind names, which for a ship's boat is its ship
    /// ([saved-games#save-boat]).
    ///
    /// [saved-games#save-boat]: ../../../docs/spec/saved-games.toml
    pub target: Option<u32>,
}

impl Afloat {
    /// What `thing` is bringing, if it's a transport given a delivery
    /// that doesn't fly.
    fn of(thing: &Thing) -> Option<Afloat> {
        let actor = thing.actor()?;
        if actor.aircraft().is_some() {
            return None;
        }
        let transport = actor.transport().filter(|t| t.assigned)?.clone();
        Some(Afloat {
            id: thing.head.id,
            transport,
            unloading: actor.mind().and_then(orders::unloading),
            holding: actor.states & tgck::map::Actor::UNLOADING != 0,
            target: (actor.mind()).and_then(orders::target),
        })
    }
}

impl Flying {
    /// What `thing` is in flight, if it's a shell, bomb or grenade.
    fn of(thing: &Thing) -> Option<Flying> {
        let actor = thing.actor()?;
        Some(Flying {
            id: thing.head.id,
            template: Id::from(thing.head.template.as_str()),
            kingdom: actor.kingdom,
            at: thing.head.position,
            projectile: actor.projectile()?.clone(),
        })
    }
}

/// An objective a map's triggers can give a side.
#[derive(Debug, Clone, PartialEq)]
pub struct Objective {
    /// What triggers call it by.
    pub name: String,
    /// What it says, from the map's strings.
    pub text: String,
    pub primary: bool,
}

/// The world rules a map stores: each one's value as the data writes it,
/// for those a lobby offers, and those the map fixes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoredRules {
    pub values: RuleValues,
    pub fixed: Vec<Id>,
}

/// Sets each of `stored` that a lobby offers to its value in `values`,
/// written as the data has it: a choice by its place in the rule's list,
/// a number as the rule stores it. Those with no value, or one the rule
/// can't take, are left as they are.
pub fn store_rules(rules: &[tgdata::LobbyRule], values: &RuleValues, stored: &mut [Rule]) {
    for rule in rules {
        let Some(value) = values.get(&rule.id) else {
            continue;
        };
        let Some(found) = stored.iter_mut().find(|r| rule.id == r.name.as_str()) else {
            continue;
        };
        let written = match (&rule.kind, found.value) {
            (RuleKind::Choice(choices), _) => (choices.iter())
                .position(|c| c.id.as_str().eq_ignore_ascii_case(value))
                .map(|i| RuleValue::Choice(i as u32)),
            (_, RuleValue::Int(_)) => value
                .parse::<f32>()
                .ok()
                .map(|n| RuleValue::Int(n.round() as i32)),
            (_, RuleValue::Float(_)) => value.parse().ok().map(RuleValue::Float),
            _ => None,
        };
        if let Some(written) = written {
            found.value = written;
        }
    }
}

impl StoredRules {
    /// The rules a map stores, as `game`'s world rules read them.
    fn new(game: &GameData, stored: &[Rule]) -> StoredRules {
        let mut out = StoredRules::default();
        for rule in game.lobby_rules() {
            let Some(found) = stored.iter().find(|r| rule.id == r.name.as_str()) else {
                continue;
            };
            let value = match (found.value, &rule.kind) {
                (RuleValue::Choice(i), RuleKind::Choice(choices)) => {
                    choices.get(i as usize).map(|c| c.id.to_string())
                }
                (RuleValue::Int(n), _) => Some(n.max(0).to_string()),
                (RuleValue::Float(n), _) => Some((n.max(0.0).round() as u32).to_string()),
                _ => None,
            };
            if let Some(value) = value {
                out.values.insert(rule.id.clone(), value);
            }
            if found.locked {
                out.fixed.push(rule.id.clone());
            }
        }
        out
    }
}

/// A side's general as a saved game holds it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct General {
    /// The experience it had ([special-ops#saved-experience]).
    ///
    /// [special-ops#saved-experience]: ../../../docs/spec/special-ops.toml
    pub experience: f32,
    /// The game time each of its special operations was last used, in the
    /// order its faction lists them, or `None` for one never used.
    pub last_used: Vec<Option<f32>>,
}

impl General {
    /// The general a saved faction record holds.
    fn of(faction: &tgck::map::Faction) -> Self {
        General {
            experience: faction.experience,
            last_used: (faction.abilities.iter())
                .map(|a| (a.last_used > NEVER_USED).then_some(a.last_used))
                .collect(),
        }
    }
}

/// A saved ability's `last_used` when it never has been, and the most
/// read as never.
pub const NEVER_USED: f32 = -1000.0;

impl Map {
    /// Loads the map at an archive path, as [`GameData::find_map`] gives it,
    /// with `recruits` from the same game data.
    pub fn load(game: &GameData, recruits: &Recruits, name: &str) -> Result<Map, String> {
        Map::open(game, recruits, name, None)
    }

    /// [`Map::load`]s a map for a match from `seed`, with sides playing as
    /// `nations`, by player id: each puts its own templates in place of the
    /// placeholders it starts with, such as its Corps HQ, and each random
    /// thing becomes one drawn from its list.
    pub fn load_as(
        game: &GameData,
        recruits: &Recruits,
        name: &str,
        nations: &HashMap<u32, Nation>,
        seed: u32,
    ) -> Result<Map, String> {
        let numbers = generator::Numbers::seeded(seed);
        Map::open(game, recruits, name, Some(Starting { nations, numbers }))
    }

    /// Loads the saved game in the file at `path` as it stood when saved:
    /// sides, money and things as they were, with nothing set up as a new
    /// match is ([saved-games#load-not-redone]).
    ///
    /// [saved-games#load-not-redone]: ../../../docs/spec/saved-games.toml
    pub fn load_saved(
        game: &GameData,
        recruits: &Recruits,
        path: &std::path::Path,
    ) -> Result<Map, String> {
        let shown = path.display().to_string();
        let opened = Opened::saved(game, path)?;
        Map::from_opened(game, recruits, &shown, opened, None)
    }

    fn open(
        game: &GameData,
        recruits: &Recruits,
        name: &str,
        starting: Option<Starting>,
    ) -> Result<Map, String> {
        let opened = Opened::new(game, name)?;
        Map::from_opened(game, recruits, name, opened, starting)
    }

    fn from_opened(
        game: &GameData,
        recruits: &Recruits,
        name: &str,
        opened: Opened,
        starting: Option<Starting>,
    ) -> Result<Map, String> {
        let Opened {
            mut map,
            header,
            stored_rules,
            players,
            teams,
        } = opened;
        let err = in_map(name);
        let saved = map.saved_game().map_err(err)?;
        let mut warnings = Vec::new();
        // Without the triggers there's no telling what they need kept, so
        // nothing is cleared.
        let triggers = or_warn(map.triggers().map(Some), "triggers", &mut warnings);
        // A map with no string table names nothing of its own, and a saved
        // game keeps the text beside each id instead.
        let strings = match saved {
            true => or_warn(saved_strings(game, &mut map), "strings", &mut warnings),
            false => or_warn(
                map.string_table().map(|t| game.map_strings(&t)),
                "strings",
                &mut warnings,
            ),
        };
        let objectives = or_warn(
            map.objectives().map(|o| o.objectives),
            "objectives",
            &mut warnings,
        );
        let objectives = (objectives.into_iter())
            .map(|o| Objective {
                text: strings.get(&o.text).cloned().unwrap_or(o.text),
                name: o.name,
                primary: o.primary,
            })
            .collect();
        // A map too old to keep its own has none.
        let weather = (map.misc_data().ok())
            .map(|m| m.active_weather)
            .filter(|w| !w.is_empty())
            .map(Id::from);
        // What's in flight carries on in the match rather than standing on
        // the map.
        let mut things = map.things().map_err(err)?;
        let flying: Vec<Flying> = things.iter().filter_map(Flying::of).collect();
        things.retain(|t| !flying.iter().any(|f| f.id == t.head.id));
        let aloft: Vec<Aloft> = (things.iter())
            .flat_map(|t| std::iter::once(t).chain(t.members()))
            .filter_map(Aloft::of)
            .collect();
        let afloat: Vec<Afloat> = (things.iter())
            .flat_map(|t| std::iter::once(t).chain(t.members()))
            .filter_map(Afloat::of)
            .collect();
        let sorties = map.sorties().map_err(err)?;
        let stocks: HashMap<u32, tgck::map::Denizen> = (things.iter())
            .flat_map(|t| std::iter::once(t).chain(t.members()))
            .filter_map(|t| Some((t.head.id, t.actor()?.denizen()?.clone())))
            .collect();
        let parts = Parts {
            title: title(&mut map, &header, name),
            heights: map.height_map().map_err(err)?,
            mountain: map.mountain_height_map().map_err(err)?.map,
            terrain: map.terrain().map_err(err)?,
            things,
            defenders: map.updatables().ok().map(|u| u.count),
            world_version: map.world_version().map_err(err)?,
            sun: map.sun().map_err(err)?,
            weather,
            players,
            teams,
            rules: StoredRules::new(game, &stored_rules),
            triggers,
            strings,
            objectives,
            given: HashMap::new(),
            warnings,
        };
        let kingdoms = map.kingdoms().map_err(err)?;
        let numbers = numbers(&kingdoms);
        let generals = match saved {
            true => (kingdoms.kingdoms.iter().flatten())
                .filter_map(|k| Some((k.head.id, General::of(k.faction.as_ref()?))))
                .collect(),
            false => HashMap::new(),
        };
        let clock = match saved {
            true => {
                let world = map.world().map_err(err)?;
                Some((
                    u64::from(world.game_ticks),
                    world.game_time_end,
                    world.rng_seed,
                ))
            }
            false => None,
        };
        let slots = fog_slots(&kingdoms);
        let explored = match saved {
            true => saved_explored(&parts.terrain, &slots),
            false => Default::default(),
        };
        let mut made = Map::assemble(game, recruits, parts, starting).map_err(in_map(name))?;
        made.numbers = numbers;
        made.clock = clock;
        made.generals = generals;
        if saved {
            made.flying = flying;
            made.aloft = aloft;
            made.afloat = afloat;
            made.sorties = sorties;
            made.stocks = stocks;
            made.explored = explored;
            made.remembered = saved_remembered(&made.things, &slots);
            made.explored_things = saved_explored_things(&made.things, &slots);
            // A regiment's own position trails its leader's
            // ([saved-state#members-with-regiment-on-load]).
            //
            // [saved-state#members-with-regiment-on-load]: ../../../docs/spec/saved-state.toml
            let regiments: HashMap<u32, [f32; 2]> = (made.things.iter())
                .filter(|t| t.organization().is_some())
                .map(|t| (t.head.id, units::ground_position(t)))
                .collect();
            for o in &mut made.organizations {
                o.position = regiments.get(&o.id).copied();
            }
            made.orders = (made.things.iter())
                .filter_map(|t| Some((t.head.id, Orders::of(t)?)))
                .collect();
            made.underway = (made.things.iter())
                .flat_map(|t| std::iter::once(t).chain(t.members()))
                .filter_map(|t| Some((t.head.id, Underway::of(t)?)))
                .collect();
        }
        Ok(made)
    }

    /// The map `parts` make, made ready for a match as [`Map::load_as`]
    /// says where `starting` one.
    fn assemble(
        game: &GameData,
        recruits: &Recruits,
        parts: Parts,
        starting: Option<Starting>,
    ) -> Result<Map, String> {
        let Parts {
            title,
            heights: mut hm,
            mountain,
            terrain,
            mut things,
            defenders,
            world_version,
            sun,
            weather,
            mut players,
            teams,
            rules,
            triggers,
            mut strings,
            objectives,
            given,
            mut warnings,
        } = parts;
        let mut terrain = terrain;
        let variations = game.terrain_variations();
        let mut ground = Ground::new(&hm, &mountain, &terrain, &variations)?;
        let areas = things.iter().filter_map(Area::of).collect();
        let cameras = things.iter().filter_map(Camera::of).collect();
        // Past every id the map has, kept or not, since triggers name things
        // by id.
        let mut next = next_id(&things);
        let none = HashMap::new();
        let nations = starting.as_ref().map_or(&none, |s| s.nations);
        let (mut centres, mut replaced) = play_as(&mut things, &mut players, nations, recruits);
        let mut numbers = starting.as_ref().map(|s| s.numbers);
        if let Some(numbers) = &mut numbers {
            let lists = game.random_things();
            for (id, template) in drawn(&mut things, &lists, numbers)? {
                if let Some(settlement) = recruits.settlements.get(&template) {
                    centres.push((id, settlement.clone()));
                }
                replaced.push(id);
            }
        }
        if let Some(count) = defenders {
            buildings::check_defenders(&things, count)?;
        }
        let named = triggers.as_ref().map(Named::new);
        let bodies = &recruits.bodies;
        retain(&mut things, |t| {
            let keep = body_of(bodies, t).is_some();
            if !keep {
                warnings.push(format!(
                    "{} {}: no such template",
                    t.head.id, t.head.template
                ));
            }
            keep
        });
        for thing in &mut things {
            snap(thing, bodies);
            for member in thing.members_mut().into_iter().flatten() {
                snap(member, bodies);
            }
        }
        let pathing_of = |terrain: &Terrain, ground: &Ground| {
            let mut pathing = Pathing::new(terrain, &variations, game.area_rules());
            pathing.set_heights(|at| ground.height_at(at));
            pathing.set_float_heights(|at| ground.float_at(at));
            let tile_terrains = TileTerrains::new(terrain, &variations);
            let regions = Regions::new(terrain, &pathing, &tile_terrains);
            pathing.set_regions(&regions);
            (pathing, tile_terrains, regions)
        };
        let (mut pathing, mut tile_terrains, mut regions) = pathing_of(&terrain, &ground);
        let Placed {
            off_map,
            crowded,
            warnings: unplaced,
        } = placed(&things, bodies, &pathing);
        retain(&mut things, |t| !off_map.contains(&t.head.id));
        warnings.extend(unplaced);
        let mut town_members = HashMap::new();
        if let Some(numbers) = numbers.as_mut().filter(|_| !replaced.is_empty()) {
            let kept = (buildings::standing(&things))
                .filter(|(t, _)| named.as_ref().is_some_and(|n| n.has(t)))
                .map(|(t, _)| t.head.id)
                .collect();
            let towns = towns::Towns::new(game, &terrain.biome);
            let blockers = towns::Arrivals::blockers(&without(&things, &crowded), bodies);
            let mut arrivals = towns::Arrivals {
                towns: &towns,
                bodies,
                variations: &variations,
                ground: &mut ground,
                heights: &mut hm,
                easing: levelling::Easing {
                    slope: game.elevation_slope_max(),
                    elevations: game.elevations(),
                },
                pathing: &mut pathing,
                terrain: &mut terrain,
                things: &mut things,
                next: &mut next,
                blockers,
                kept,
                taken: HashMap::new(),
                names: HashMap::new(),
                members: HashMap::new(),
                changed: false,
                level: 0.0,
            };
            for id in created(arrivals.things, &replaced) {
                let standing = !crowded.contains(&id) && !off_map.contains(&id);
                arrivals.arrive(id, standing, numbers);
            }
            town_members = arrivals.members;
            // The name a centre draws is the one it goes by, whatever the
            // map gave what it replaced.
            for (id, name) in arrivals.names {
                strings.insert(&format!("name_{id}"), name);
            }
            if arrivals.changed {
                ground = Ground::new(&hm, &mountain, &terrain, &variations)?;
                (pathing, tile_terrains, regions) = pathing_of(&terrain, &ground);
            }
        }
        let standing = without(&things, &crowded);
        let obstacles = obstacles(&standing, bodies);
        let clearable = named
            .map(|named| clearable(&standing, bodies, &named))
            .unwrap_or_default();
        for (_, o) in &obstacles {
            pathing.block(o);
        }
        let fighters = &recruits.fighters;
        let mut buildings = buildings::buildings(
            &standing,
            bodies,
            fighters,
            &game.city_zones(),
            &obstacles.iter().cloned().collect(),
            &recruits.deploy_points,
            &recruits.ranges,
        );
        for b in &mut buildings {
            if let Some(members) = town_members.get(&b.id) {
                b.members.extend(members);
            }
        }
        let settlements = founded(&centres, &buildings, next);
        let mut spare = next + settlements.len() as u32..;
        let ids: HashSet<u32> = buildings.iter().map(|b| b.id).collect();
        let props = props::props(
            buildings::standing(&standing),
            &recruits.prop_templates(),
            &game.sights(),
            &ids,
        );
        let scenery = obstacles
            .into_iter()
            .filter(|(id, _)| !ids.contains(id))
            .map(|(_, o)| o)
            .collect();
        let mut organizations = units::organizations(
            &standing,
            bodies,
            fighters,
            &recruits.layouts,
            &recruits.ranges,
            &mut spare,
        );
        for r in &mut organizations {
            recruits.give_unpacks(r);
        }
        Ok(Map {
            first_free: spare.start,
            title,
            strings: Arc::new(strings),
            ground,
            organizations,
            buildings,
            settlements,
            scenery,
            clearable,
            players,
            teams,
            pathing,
            tile_terrains,
            regions,
            terrain,
            things,
            world_version,
            sun,
            weather,
            crowded,
            warnings,
            triggers,
            objectives,
            areas,
            cameras,
            props,
            organization_soft: recruits.organization_soft(),
            rules,
            given,
            numbers: Default::default(),
            clock: None,
            explored: Default::default(),
            remembered: HashMap::new(),
            explored_things: HashMap::new(),
            flying: Vec::new(),
            aloft: Vec::new(),
            afloat: Vec::new(),
            sorties: Vec::new(),
            stocks: HashMap::new(),
            generals: HashMap::new(),
            orders: HashMap::new(),
            underway: HashMap::new(),
        })
    }

    /// The numbers the map gives its regiments, and the buildings standing
    /// in for them, by thing id.
    pub fn stored_numbers(&self) -> HashMap<u32, u32> {
        (self.things.iter())
            .filter_map(|t| {
                let number = t.actor()?.trailer()?.number?;
                (number > 0).then_some((t.head.id, number))
            })
            .collect()
    }
}

/// What a map is made from: the sections of its file, or what a random
/// map's generator made.
struct Parts {
    title: String,
    heights: tgck::map::HeightMap,
    mountain: tgck::map::HeightMap,
    terrain: Terrain,
    things: Vec<Thing>,
    /// How many updatables the map stores, which its defenders are
    /// checked against.
    defenders: Option<u32>,
    world_version: u32,
    sun: Sun,
    /// The weather it starts with, by id.
    weather: Option<Id>,
    players: Vec<Player>,
    teams: Vec<Team>,
    rules: StoredRules,
    triggers: Option<Triggers>,
    strings: tgdata::Strings,
    objectives: Vec<Objective>,
    /// The properties things are given, by thing id.
    given: HashMap<u32, Vec<Id>>,
    warnings: Vec<String>,
}

/// What both a map and its brief read first: its file, open, and the
/// header, world rules and sides it stores.
struct Opened {
    map: tgck::Map<std::io::Cursor<Vec<u8>>>,
    header: tgck::map::MapHeader,
    stored_rules: Vec<Rule>,
    players: Vec<Player>,
    teams: Vec<Team>,
}

impl Opened {
    /// Opens the map at an archive path, as [`GameData::find_map`] gives it.
    fn new(game: &GameData, name: &str) -> Result<Opened, String> {
        Opened::read(game, name, game.open_map(name)?)
    }

    /// Opens the saved game in the file at `path`, refusing a map.
    fn saved(game: &GameData, path: &std::path::Path) -> Result<Opened, String> {
        let shown = path.display().to_string();
        let bytes = std::fs::read(path).map_err(in_map(&shown))?;
        let err = in_map(&shown);
        let mut map = tgck::Map::new(std::io::Cursor::new(bytes)).map_err(err)?;
        if !map.saved_game().map_err(err)? {
            return Err(format!("{shown}: a map, not a saved game"));
        }
        Opened::read(game, &shown, map)
    }

    fn read(
        game: &GameData,
        name: &str,
        mut map: tgck::Map<std::io::Cursor<Vec<u8>>>,
    ) -> Result<Opened, String> {
        let err = in_map(name);
        let saved = map.saved_game().map_err(err)?;
        let header = map.header().map_err(err)?;
        // A save plays by the rules its match was launched with, which its
        // header keeps ([saved-games#saved-world-rules]).
        //
        // [saved-games#saved-world-rules]: ../../../docs/spec/saved-games.toml
        let stored_rules = match saved {
            true => header.rules.rules.clone(),
            false => map.rules().map_err(err)?.rules,
        };
        let rules = game.economy_rules();
        let default = (stored_rules.iter())
            .find(|r| r.name == "ResourceStockpileDefault")
            .and_then(|r| match r.value {
                RuleValue::Float(v) => Some(v),
                RuleValue::Int(v) => Some(v as f32),
                _ => None,
            })
            .unwrap_or(rules.stockpile_default)
            .clamp(0.0, rules.stockpile_max);
        let (mut players, teams) = units::players_and_teams(
            &map.kingdoms().map_err(err)?,
            &map.teams().map_err(err)?,
            &map.restriction_groups().map_err(err)?,
            &game.kingdom_colors(),
            // A saved game's sides have what they held.
            (!saved).then_some(default),
            rules.stockpiled().next().map_or("", Id::as_str),
            &handicaps(&header.parameters.kingdoms),
        );
        // A saved game's computer players come back with the profiles its
        // setup gave them, whatever the sides' own say
        // ([saved-games#load-who-plays]).
        //
        // [saved-games#load-who-plays]: ../../../docs/spec/saved-games.toml
        if saved {
            for p in &mut players {
                let setup = (header.parameters.kingdoms.iter()).find(|k| k.name == p.name);
                p.ai_profile = (setup.map(|k| k.ai.trim()))
                    .filter(|ai| !ai.is_empty())
                    .map(Id::from);
            }
        }
        Ok(Opened {
            map,
            header,
            stored_rules,
            players,
            teams,
        })
    }
}

/// The slot each major kingdom has in a save's explored bits and
/// pictures, with its player id ([saved-games#seen-masks]); independents
/// have none.
///
/// [saved-games#seen-masks]: ../../../docs/spec/saved-games.toml
pub fn fog_slots(kingdoms: &tgck::map::Kingdoms) -> Vec<(usize, u32)> {
    (kingdoms.kingdoms.iter().flatten())
        .filter_map(|k| Some((usize::try_from(k.major_index).ok()?, k.head.id)))
        .filter(|&(slot, _)| slot < 16)
        .collect()
}

/// What each kingdom in `slots` had explored, from TERRAIN's per-tile
/// bits.
fn saved_explored(
    terrain: &Terrain,
    slots: &[(usize, u32)],
) -> std::collections::BTreeMap<u32, Vec<bool>> {
    (slots.iter())
        .map(|&(slot, player)| {
            let tiles = terrain.tiles.iter().map(|t| t.seen_by & (1 << slot) != 0);
            (player, tiles.collect())
        })
        .collect()
}

/// The kingdoms in `slots` that had explored each of `things`, by thing
/// id.
fn saved_explored_things(things: &[Thing], slots: &[(usize, u32)]) -> HashMap<u32, Vec<u32>> {
    (things.iter())
        .map(|t| {
            let bits = t.placement.seen_by;
            let players = slots.iter().filter(|&&(slot, _)| bits & (1 << slot) != 0);
            (t.head.id, players.map(|&(_, p)| p).collect())
        })
        .collect()
}

/// The pictures each kingdom in `slots` kept of `things`, by thing id.
fn saved_remembered(
    things: &[Thing],
    slots: &[(usize, u32)],
) -> HashMap<u32, Vec<(u32, tgck::map::Remembered)>> {
    (things.iter())
        .filter_map(|t| {
            let pictures: Vec<_> = (slots.iter())
                .filter_map(|&(slot, player)| {
                    let picture = t.placement.remembered.get(slot)?.as_ref()?;
                    Some((player, picture.clone()))
                })
                .collect();
            (!pictures.is_empty()).then_some((t.head.id, pictures))
        })
        .collect()
}

/// The number each kingdom last gave a regiment of each template, by
/// player id and template.
fn numbers(kingdoms: &tgck::map::Kingdoms) -> std::collections::BTreeMap<(u32, Id), u32> {
    (kingdoms.kingdoms.iter().flatten())
        .flat_map(|k| {
            let counts = k.instance_numbers.iter().flatten();
            counts.map(|(template, n)| ((k.head.id, Id::from(template.as_str())), *n))
        })
        .collect()
}

/// The title of the map at `name`, or of the one a saved game there was
/// saved from.
fn title<R: std::io::Read + std::io::Seek>(
    map: &mut tgck::Map<R>,
    header: &tgck::map::MapHeader,
    name: &str,
) -> String {
    let saved = map.saved_game().unwrap_or(false);
    tgdata::map_title(if saved { &header.path } else { name }).to_string()
}

/// The text a saved game keeps beside each id it shows the player, under
/// those ids, as a map's string table would have it
/// ([saved-games#display-strings]).
///
/// [saved-games#display-strings]: ../../../docs/spec/saved-games.toml
fn saved_strings<R: std::io::Read + std::io::Seek>(
    game: &GameData,
    map: &mut tgck::Map<R>,
) -> tgck::Result<tgdata::Strings> {
    let mut texts = Vec::new();
    let mut put = |id: &str, text: Option<&String>| {
        if let Some(text) = text.filter(|_| !id.is_empty()) {
            texts.push((id.to_string(), text.clone()));
        }
    };
    let header = map.header()?;
    put(&header.name, header.name_text.as_ref());
    put(&header.description, header.description_text.as_ref());
    for team in map.teams()?.iter().flatten() {
        put(&team.display_name, team.display_text.as_ref());
    }
    for kingdom in map.kingdoms()?.kingdoms.iter().flatten() {
        put(&kingdom.name, kingdom.name_text.as_ref());
    }
    for group in map.restriction_groups()?.groups {
        put(&group.display_name, group.display_text.as_ref());
    }
    for objective in map.objectives()?.objectives {
        put(&objective.text, objective.text_shown.as_ref());
    }
    let triggers = map.triggers()?.triggers;
    let elements =
        (triggers.iter()).flat_map(|t| t.events.iter().chain(&t.conditions).chain(&t.effects));
    for parameter in elements.flat_map(|e| &e.parameters) {
        if let Value::String(id) = &parameter.value {
            put(id, parameter.text.as_ref());
        }
    }
    for thing in map.things()? {
        for t in std::iter::once(&thing).chain(thing.members()) {
            if let Some(trailer) = t.actor().and_then(tgck::map::Actor::trailer) {
                put(
                    trailer.map_string.as_deref().unwrap_or_default(),
                    trailer.map_text.as_ref(),
                );
            }
        }
    }
    Ok(game.saved_strings(texts))
}

/// An error from reading the map `name`, saying which map.
fn in_map<E: std::fmt::Display>(name: &str) -> impl Fn(E) -> String + Copy + '_ {
    move |e| format!("{name}: {e}")
}

/// Has the sides of `nations`, by player id, play as them: each one's
/// things of the nation's placeholder templates, such as its Corps HQ,
/// become its own. Independent players keep theirs. Gives back the
/// centres that bring a settlement, by id, with the settlement's template,
/// and the ids of the things replaced.
fn play_as(
    things: &mut [Thing],
    players: &mut [Player],
    nations: &HashMap<u32, Nation>,
    recruits: &Recruits,
) -> (Vec<(u32, Id)>, Vec<u32>) {
    let independent: HashSet<u32> = (players.iter())
        .filter(|p| p.independent)
        .map(|p| p.id)
        .collect();
    let mut centres = Vec::new();
    let mut replaced = Vec::new();
    for thing in things {
        let owner = owner(thing).filter(|o| !independent.contains(o));
        let nation = owner.and_then(|o| nations.get(&o));
        if let Some(t) = nation.and_then(|n| n.placeholders.get(&template_id(thing))) {
            thing.head.template = t.to_string();
            replaced.push(thing.head.id);
            if let Some(settlement) = recruits.settlements.get(t) {
                centres.push((thing.head.id, settlement.clone()));
            }
        }
    }
    for player in players {
        if let Some(n) = nations.get(&player.id) {
            player.nation = Some(n.id.to_string());
        }
    }
    (centres, replaced)
}

/// What a map is made ready for a match with.
struct Starting<'a> {
    /// The nation each side plays as, by player id.
    nations: &'a HashMap<u32, Nation>,
    /// The match's random numbers, as they stand when it starts.
    numbers: generator::Numbers,
}

/// Puts in place of each random thing among `things`, organizations'
/// members among them, one drawn from its list in `lists`, in the order
/// of their ids. Gives back each replaced thing's id with what it became.
fn drawn(
    things: &mut [Thing],
    lists: &HashMap<Id, Vec<(Id, f32)>>,
    numbers: &mut generator::Numbers,
) -> Result<Vec<(u32, Id)>, String> {
    // Each random thing by where it stands: its index, and its member's.
    let mut random: Vec<(u32, usize, Option<usize>)> = Vec::new();
    for (i, thing) in things.iter().enumerate() {
        if lists.contains_key(&template_id(thing)) {
            random.push((thing.head.id & 0xFFFF, i, None));
        }
        for (j, m) in thing.members().iter().enumerate() {
            if lists.contains_key(&template_id(m)) {
                random.push((m.head.id & 0xFFFF, i, Some(j)));
            }
        }
    }
    random.sort_by_key(|&(key, ..)| key);
    let mut out = Vec::new();
    for (_, i, j) in random {
        let thing = match j {
            None => &mut things[i],
            Some(j) => &mut things[i].members_mut().expect("has members")[j],
        };
        let list = &lists[&template_id(thing)];
        if list.is_empty() {
            return Err(format!(
                "{} {}: nothing to draw",
                thing.head.id, thing.head.template
            ));
        }
        // Rounding can leave a walk past the end; the first is as good.
        let template = generator::pick(list, numbers).unwrap_or(&list[0].0);
        thing.head.template = template.to_string();
        out.push((thing.head.id, template.clone()));
    }
    Ok(out)
}

/// The order things put in place of others at match start, `replaced`,
/// are created in: by id, what isn't an actor before what is.
fn created(things: &[Thing], replaced: &[u32]) -> Vec<u32> {
    let replaced: HashSet<u32> = replaced.iter().copied().collect();
    let mut order: Vec<(bool, u32, u32)> = (buildings::standing(things))
        .filter(|(t, _)| replaced.contains(&t.head.id))
        .map(|(t, _)| {
            (
                t.head.class == tgck::map::ACTOR,
                t.head.id & 0xFFFF,
                t.head.id,
            )
        })
        .collect();
    order.sort();
    order.into_iter().map(|(_, _, id)| id).collect()
}

/// `result`'s value, or the default with why it's missing among `warnings`.
fn or_warn<T: Default>(result: tgck::Result<T>, what: &str, warnings: &mut Vec<String>) -> T {
    result.unwrap_or_else(|e| {
        warnings.push(format!("{what}: {e}"));
        T::default()
    })
}

/// The body of each template, by template.
pub(crate) type Bodies = HashMap<Id, tgdata::Body>;

/// The template a thing is of.
pub(crate) fn template_id(thing: &Thing) -> Id {
    Id::from(thing.head.template.as_str())
}

/// The body of a thing's template, where the data has one.
pub(crate) fn body_of<'a>(bodies: &'a Bodies, thing: &Thing) -> Option<&'a tgdata::Body> {
    bodies.get(&template_id(thing))
}

impl Map {
    /// The id after every one the map has given out, for what's added to
    /// it.
    pub fn next_id(&self) -> u32 {
        self.first_free.max(next_id(&self.things))
    }

    /// The objects standing on the map, organizations' members among them:
    /// those of [`Map::things`] that aren't [`Map::crowded`], whose ids
    /// those of organizations' lost members may repeat.
    pub fn standing(&self) -> impl Iterator<Item = &Thing> {
        buildings::standing(&self.things)
            .map(|(t, _)| t)
            .filter(|t| !self.crowded.contains(&t.head.id))
    }

    /// The actors the map gives a name, with their ids, in its order.
    pub fn named(&self) -> impl Iterator<Item = (&str, u32)> {
        (self.things.iter())
            .filter(|t| t.head.class == tgck::map::ACTOR && !t.head.name.is_empty())
            .map(|t| (t.head.name.as_str(), t.head.id))
    }

    /// Each of [`Map::things`] with what it is in a match.
    pub fn roles(&self) -> impl Iterator<Item = (&Thing, Role)> {
        roles(
            &self.things,
            &self.organizations,
            &self.buildings,
            &self.crowded,
        )
    }

    /// Starts the sides that start with the match's default money with
    /// `amount` instead, plus any bonus of their own.
    pub fn set_default_stockpile(&mut self, amount: f32) {
        default_stockpile(&mut self.players, amount);
    }

    /// Lights the map with `preset`'s colours at once, keeping its sun's
    /// direction and dimmer: any change of colour it was part-way through
    /// is dropped.
    pub fn light(&mut self, preset: &tgdata::defs::Sun) {
        let sun = &mut self.sun;
        (sun.diffuse, sun.ambient, sun.specular) =
            (preset.diffuse, preset.ambient, preset.specular);
        (sun.target_diffuse, sun.target_ambient, sun.target_specular) =
            (preset.diffuse, preset.ambient, preset.specular);
        sun.color_fade_time = 0.0;
    }

    /// Regroups the map's sides into `teams`, each a list of player ids, for
    /// a match: sides on a team are allies, at war with the other teams, and
    /// sides on none leave the match with everything they own. Independent
    /// players keep the stance they had toward each side.
    pub fn arrange(&mut self, teams: &[Vec<u32>]) {
        let kept = |id: u32| teams.iter().any(|t| t.contains(&id));
        let leaving: HashSet<u32> = sides(&self.players)
            .map(|p| p.id)
            .filter(|&id| !kept(id))
            .collect();
        let (players, teams) = arranged(&self.players, &self.teams, teams);
        self.players = players;
        self.teams = teams;
        self.take_away(&leaving);
    }

    /// Takes the sides of `leaving`, by player id, out of the match with
    /// everything they own, the rest standing as they did.
    pub fn leave(&mut self, leaving: &HashSet<u32>) {
        let (players, teams) = left(&self.players, &self.teams, leaving);
        self.players = players;
        self.teams = teams;
        self.take_away(leaving);
    }

    /// Takes away everything the sides of `leaving` own.
    fn take_away(&mut self, leaving: &HashSet<u32>) {
        let owned_by_leaver = |t: &Thing| owner(t).is_some_and(|o| leaving.contains(&o));
        self.things.retain(|t| !owned_by_leaver(t));
        self.organizations.retain(|r| !leaving.contains(&r.owner));
        self.settlements.retain(|s| !leaving.contains(&s.owner));
        (self.props).retain(|p| !p.owner.is_some_and(|o| leaving.contains(&o)));
        // A building whose own owner stays still goes with an organization
        // it stands in that leaves.
        let standing: HashSet<u32> = buildings::standing(&self.things)
            .map(|(t, _)| t.head.id)
            .collect();
        take_buildings(&mut self.buildings, &mut self.pathing, |b| {
            leaving.contains(&b.owner) || !standing.contains(&b.id)
        });
    }
}

/// A settlement, grouping its centre building with the rest of its town.
#[derive(Debug, Clone, PartialEq)]
pub struct Settlement {
    pub id: u32,
    pub template: Id,
    pub owner: u32,
    /// Its centre's id, among [`Map::buildings`].
    pub centre: u32,
}

/// The settlements of `centres`, each a centre's id with its settlement's
/// template, numbered from `next`. A centre that wasn't placed brings none.
fn founded(centres: &[(u32, Id)], buildings: &[Building], next: u32) -> Vec<Settlement> {
    let placed: HashMap<u32, u32> = buildings.iter().map(|b| (b.id, b.owner)).collect();
    (centres.iter())
        .filter_map(|(centre, template)| Some((*centre, template, *placed.get(centre)?)))
        .zip(next..)
        .map(|((centre, template, owner), id)| Settlement {
            id,
            template: template.clone(),
            owner,
            centre,
        })
        .collect()
}

/// The id after the highest of `things` and their organizations' members.
fn next_id(things: &[Thing]) -> u32 {
    let members = things.iter().flat_map(Thing::members);
    let ids = things.iter().chain(members).map(|t| t.head.id);
    ids.max().map_or(1, |id| id + 1)
}

/// [`Map::roles`] of `things`, from what the map made of them.
fn roles<'a>(
    things: &'a [Thing],
    organizations: &[Organization],
    buildings: &[Building],
    crowded: &'a HashSet<u32>,
) -> impl Iterator<Item = (&'a Thing, Role)> {
    let organization_ids: HashSet<u32> = organizations.iter().map(|r| r.id).collect();
    let building_ids: HashSet<u32> = buildings.iter().map(|b| b.id).collect();
    let trailers: HashSet<u32> = (organizations.iter().flat_map(|r| &r.members))
        .flat_map(|m| std::iter::successors(m.trailer.as_ref(), |t| t.trailer.as_deref()))
        .filter_map(|t| Some(t.placed?.0))
        .collect();
    things.iter().map(move |t| {
        let held = t.members();
        let role = match t.head.id {
            id if crowded.contains(&id) => Role::Crowded,
            id if organization_ids.contains(&id) => Role::Organization,
            id if building_ids.contains(&id) => Role::Building,
            id if trailers.contains(&id) => Role::Trailer,
            _ if held.iter().any(|m| building_ids.contains(&m.head.id)) => Role::HoldsBuilding,
            _ => Role::Other,
        };
        (t, role)
    })
}

/// What one of [`Map::things`] is in a match, as [`Map::roles`] finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Without room where the map has it: see [`Map::crowded`].
    Crowded,
    /// One of [`Map::organizations`].
    Organization,
    /// One of [`Map::buildings`].
    Building,
    /// What an organization's member tows, which goes with it.
    Trailer,
    /// An organization that one of [`Map::buildings`] stands in, as an
    /// unpacked Division HQ's does.
    HoldsBuilding,
    /// Anything else, such as scenery and where sides start.
    Other,
}

/// Takes the buildings that `gone` picks off the map, giving back the
/// ground they kept movers off.
fn take_buildings(
    buildings: &mut Vec<Building>,
    pathing: &mut Pathing,
    gone: impl Fn(&Building) -> bool,
) {
    buildings.retain(|b| {
        if !gone(b) {
            return true;
        }
        if let Some(o) = &b.obstacle {
            pathing.unblock(o);
        }
        false
    });
}

/// Moves a thing whose template keeps it to the half-tile grid onto it.
fn snap(thing: &mut Thing, bodies: &Bodies) {
    if body_of(bodies, thing).is_some_and(|b| b.tile_locked) {
        let [x, y, _] = thing.head.position;
        [thing.head.position[0], thing.head.position[1]] = snap_to_half_tiles([x, y]);
    }
}

/// Where something tile-locked asked for at `at` stands: at the nearest
/// half tile, the higher of two as near.
pub fn snap_to_half_tiles(at: [f32; 2]) -> [f32; 2] {
    let step = pathing::CELL_SIZE / 2.0;
    at.map(|c| (c / step + 0.5).floor() * step)
}

/// Where a placement preview of something tile-locked with blocking
/// shape `shape` stands for a pointer at `at`: so that the shape, unturned,
/// covers whole tiles, on a tile line along an axis it spans an even
/// number of tiles of, else on a tile centre.
pub fn snap_to_tiles(shape: Option<Shape>, at: [f32; 2]) -> [f32; 2] {
    let tile = pathing::CELL_SIZE;
    let [width, depth] = match shape {
        None | Some(Shape::Point) => [0.0; 2],
        Some(Shape::Circle { radius }) => [radius * 2.0; 2],
        Some(Shape::Rect { width, height }) => [width, height],
    };
    let snap = |c: f32, span: f32| match (span / tile).round() as i64 % 2 {
        0 => (c / tile).round() * tile,
        _ => ((c / tile - 0.5).round() + 0.5) * tile,
    };
    [snap(at[0], width), snap(at[1], depth)]
}

/// Keeps the things, organizations' members among them, that `keep` picks.
fn retain(things: &mut Vec<Thing>, mut keep: impl FnMut(&Thing) -> bool) {
    things.retain(|t| keep(t));
    for t in things {
        if let Some(members) = t.members_mut() {
            members.retain(|m| keep(m));
        }
    }
}

/// The things, organizations' members among them, without those `gone`.
fn without(things: &[Thing], gone: &HashSet<u32>) -> Vec<Thing> {
    let mut out = things.to_vec();
    retain(&mut out, |t| !gone.contains(&t.head.id));
    out
}

/// What [`placed`] found.
#[derive(Debug, Default)]
struct Placed {
    /// The ids of the things off the map.
    off_map: HashSet<u32>,
    /// The ids of the things without room otherwise.
    crowded: HashSet<u32>,
    /// Why each of those went, in the order stored.
    warnings: Vec<String>,
}

/// Places the things in the order stored, each with its plain blocking
/// shape, to find those off the map and those without room otherwise: on
/// ground they can't stand on, or, for a static thing, overlapping a
/// static blocking thing placed before it. Nothing else keeps a unit out
/// ([objects#units-load-past-things]). Things that don't block, and
/// ethereal ones, need only be on the map. An organization's members are
/// placed with it, and one without room takes the organization and all its
/// members with it.
///
/// [objects#units-load-past-things]: ../../../docs/spec/objects.toml
fn placed(things: &[Thing], bodies: &Bodies, pathing: &Pathing) -> Placed {
    enum Fit {
        Room,
        OffMap,
        Crowded,
    }
    let mut out = Placed::default();
    type Near = HashMap<Tile, Vec<usize>>;
    let mut fixed: Vec<Obstacle> = Vec::new();
    // The static blocking things by the tiles their soft shapes' boxes
    // span: only those sharing a tile get in the way.
    let mut near: Near = HashMap::new();
    // The tiles the group being placed has added to `near`, to take back
    // if the group goes.
    let mut added: Vec<Tile> = Vec::new();
    let place = |t: &Thing, fixed: &mut Vec<Obstacle>, near: &mut Near, added: &mut Vec<_>| {
        let Some(body) = body_of(bodies, t) else {
            return Fit::Room;
        };
        let o = obstacle_of(t, body.shape, body.soft);
        if !pathing.on_map(&o) {
            return Fit::OffMap;
        }
        if body.blocking.is_none() || body.ethereal {
            return Fit::Room;
        }
        let domain = if body.water_based {
            Domain::Naval
        } else {
            Domain::Land
        };
        let tiles: Vec<Tile> = pathing::spanned(o.bounds(o.shape)).collect();
        let mut others: Vec<usize> = (tiles.iter())
            .flat_map(|tile| near.get(tile).into_iter().flatten().copied())
            .collect();
        others.sort_unstable();
        others.dedup();
        let in_the_way = body.fixed && others.iter().any(|&i| fixed[i].overlaps(&o));
        if !pathing.ground_for(&o, domain) || in_the_way {
            return Fit::Crowded;
        }
        if body.fixed {
            for tile in pathing::spanned(o.bounds(o.soft)) {
                near.entry(tile).or_default().push(fixed.len());
                added.push(tile);
            }
            fixed.push(o);
        }
        Fit::Room
    };
    for t in things {
        let members = t.members();
        let group = std::iter::once(t).chain(members);
        let before = fixed.len();
        added.clear();
        // The editor keeps a member that only lacks room and goes on, so
        // one further on off the map still drops the lot.
        let mut first_crowded = None;
        let mut off_map = None;
        for m in group.clone() {
            match place(m, &mut fixed, &mut near, &mut added) {
                Fit::Room => {}
                Fit::Crowded => {
                    first_crowded.get_or_insert(m);
                }
                Fit::OffMap => {
                    off_map = Some(m);
                    break;
                }
            }
        }
        let Some(cause) = off_map.or(first_crowded) else {
            continue;
        };
        // Nothing of a group that's gone stands in the way of what follows.
        fixed.truncate(before);
        for tile in added.drain(..).rev() {
            near.get_mut(&tile).and_then(Vec::pop);
        }
        let (why, set) = match off_map.is_some() {
            true => ("off the map", &mut out.off_map),
            false => ("no room", &mut out.crowded),
        };
        out.warnings.push(match cause.head.id == t.head.id {
            true => format!("{} {}: {why}", t.head.id, t.head.template),
            false => format!(
                "{} {}: {why} for member {} {}",
                t.head.id, t.head.template, cause.head.id, cause.head.template
            ),
        });
        set.extend(group.map(|m| m.head.id));
    }
    out
}

/// What blocks the ground, by id, of the objects standing on the map:
/// those that never move.
fn obstacles(things: &[Thing], bodies: &Bodies) -> Vec<(u32, Obstacle)> {
    buildings::standing(things)
        .filter_map(|(t, _)| {
            let body = body_of(bodies, t)?;
            let shape = body.blocking.filter(|_| body.fixed)?;
            Some((t.head.id, obstacle_of(t, shape, body.soft)))
        })
        .collect()
}

/// The things a map's triggers name, as they test or act on them.
#[derive(Debug, Default)]
struct Named {
    ids: HashSet<u32>,
    names: HashSet<String>,
}

impl Named {
    fn new(triggers: &Triggers) -> Named {
        let mut named = Named::default();
        let elements = triggers
            .triggers
            .iter()
            .flat_map(|t| t.events.iter().chain(&t.conditions).chain(&t.effects));
        for p in elements.flat_map(|e| &e.parameters) {
            // Any source about actors may point at one, by id or by name;
            // keeping too much costs only scenery left standing.
            if !p.source.contains("actor") {
                continue;
            }
            match &p.value {
                Value::Int(id) => {
                    named.ids.insert(*id);
                }
                Value::String(name) if !name.is_empty() => {
                    named.names.insert(name.clone());
                }
                _ => {}
            }
        }
        named
    }

    fn has(&self, thing: &Thing) -> bool {
        self.ids.contains(&thing.head.id)
            || (!thing.head.name.is_empty() && self.names.contains(&thing.head.name))
    }
}

/// The [`Map::clearable`] scenery among the objects standing on the map.
fn clearable(things: &[Thing], bodies: &Bodies, named: &Named) -> Vec<(u32, Obstacle)> {
    let scenery = [tgck::map::SCENERY, tgck::map::REACTIVE_SCENERY];
    buildings::standing(things)
        .filter(|(t, _)| scenery.contains(&t.head.class) && !named.has(t))
        .filter_map(|(t, _)| {
            let body = body_of(bodies, t)?;
            if body.blocking.is_some() {
                return None;
            }
            Some((t.head.id, obstacle_of(t, body.shape, body.soft)))
        })
        .collect()
}

/// `thing` as an obstacle of `shape`, where it stands and facing its way.
fn obstacle_of(thing: &Thing, shape: Shape, soft: Shape) -> Obstacle {
    Obstacle {
        position: units::ground_position(thing),
        facing: units::facing(thing),
        shape,
        soft,
    }
}

/// The players and teams of [`Map::leave`]: those not `leaving`, with
/// their stances toward each other as they were.
fn left(players: &[Player], teams: &[Team], leaving: &HashSet<u32>) -> (Vec<Player>, Vec<Team>) {
    let stays: Vec<bool> = players.iter().map(|p| !leaving.contains(&p.id)).collect();
    let kept = |relations: &[Relation]| -> Vec<Relation> {
        (relations.iter().zip(&stays))
            .filter(|(_, stays)| **stays)
            .map(|(r, _)| *r)
            .collect()
    };
    let new_players = (players.iter().zip(&stays))
        .filter(|(_, stays)| **stays)
        .map(|(p, _)| Player {
            relations: kept(&p.relations),
            ..p.clone()
        })
        .collect();
    let new_teams = (teams.iter())
        .map(|t| Team {
            relations: kept(&t.relations),
            ..t.clone()
        })
        .collect();
    (new_players, new_teams)
}

/// The players and teams of [`Map::arrange`].
fn arranged(
    players: &[Player],
    old_teams: &[Team],
    teams: &[Vec<u32>],
) -> (Vec<Player>, Vec<Team>) {
    let team_of = |id: u32| teams.iter().position(|t| t.contains(&id));
    let before = |from: u32, to: u32| relation(players, old_teams, from, to);
    let kept: Vec<&Player> = players
        .iter()
        .filter(|p| p.independent || team_of(p.id).is_some())
        .collect();
    let between = |a: Option<usize>, b: Option<usize>| match a == b {
        true => Relation::Ally,
        false => Relation::Enemy,
    };
    // How a side or a team stands toward a player, the independent keeping
    // the stance taken toward the first of a team's sides.
    let toward = |from: u32, side: Option<usize>, to: &Player| match (side, team_of(to.id)) {
        (Some(_), Some(_)) if from == to.id => Relation::Itself,
        (Some(a), Some(b)) => between(Some(a), Some(b)),
        _ => before(from, to.id),
    };
    let new_players = kept
        .iter()
        .map(|p| {
            let team = team_of(p.id);
            let team_relations = teams
                .iter()
                .enumerate()
                .map(|(t, members)| match team {
                    Some(own) => between(Some(own), Some(t)),
                    None => members
                        .first()
                        .map_or(Relation::Neutral, |&m| before(p.id, m)),
                })
                .collect();
            Player {
                team,
                relations: kept.iter().map(|q| toward(p.id, team, q)).collect(),
                team_relations,
                ..(*p).clone()
            }
        })
        .collect();
    let new_teams = teams
        .iter()
        .enumerate()
        .map(|(t, members)| Team {
            id: t as u32,
            name: format!("team_{t}"),
            relations: kept
                .iter()
                .map(|q| match members.first() {
                    Some(&m) => toward(m, Some(t), q),
                    None => Relation::Neutral,
                })
                .map(|r| match r {
                    Relation::Itself => Relation::Ally,
                    r => r,
                })
                .collect(),
            team_relations: (0..teams.len())
                .map(|u| between(Some(t), Some(u)))
                .collect(),
        })
        .collect();
    (new_players, new_teams)
}

/// What a map's lobby shows of it, read without loading the rest.
pub struct Brief {
    /// Its name as the game shows it, e.g. `Fall of Berlin`; the file's
    /// where the map has none.
    pub name: String,
    pub description: String,
    /// Width and height in world units, where the map records them.
    pub size: Option<[f32; 2]>,
    pub players: Vec<Player>,
    pub teams: Vec<Team>,
    /// The world rules it stores, which a lobby starts from.
    pub rules: StoredRules,
    /// The player the header names as the one played here, by id: the
    /// side a campaign mission is played as, or that a saved game was
    /// played as here.
    pub local: Option<u32>,
    /// The player names the header lists, each with the side it plays,
    /// by player id: none for one listed with no side, watching. One
    /// listed with a side the map hasn't is left out.
    pub named: Vec<(String, Option<u32>)>,
}

impl Brief {
    /// Reads the brief of the map at an archive path, as
    /// [`GameData::find_map`] gives it.
    pub fn load(game: &GameData, name: &str) -> Result<Brief, String> {
        Brief::from_opened(game, Opened::new(game, name)?, name)
    }

    fn from_opened(game: &GameData, opened: Opened, name: &str) -> Result<Brief, String> {
        let Opened {
            mut map,
            header,
            stored_rules,
            players,
            teams,
        } = opened;
        let err = in_map(name);
        let side = |kingdom: &str| players.iter().find(|p| p.name == kingdom).map(|p| p.id);
        let local = (header.players.iter())
            .find(|p| p.local == Some(true))
            .and_then(|l| side(&l.kingdom));
        let named = (header.players.iter())
            .filter_map(|l| match l.kingdom.is_empty() {
                true => Some((l.name.clone(), None)),
                false => Some((l.name.clone(), Some(side(&l.kingdom)?))),
            })
            .collect();
        Ok(Brief {
            local,
            named,
            // A saved game keeps the text with the id rather than in a table.
            name: match header.name_text.clone() {
                Some(text) => text,
                None => (map.string(&header.name).map_err(err)?)
                    .unwrap_or_else(|| title(&mut map, &header, name)),
            },
            description: match &header.description_text {
                Some(text) => game.shown(text),
                None => (map.string(&header.description).map_err(err)?).unwrap_or_default(),
            },
            size: header.size,
            players,
            teams,
            rules: StoredRules::new(game, &stored_rules),
        })
    }

    /// Reads the brief of the saved game in the file at `path`.
    pub fn load_saved(game: &GameData, path: &std::path::Path) -> Result<Brief, String> {
        Brief::from_opened(
            game,
            Opened::saved(game, path)?,
            &path.display().to_string(),
        )
    }

    /// The players that play to win, as the lobby numbers its sides from 1;
    /// the rest are independent.
    pub fn sides(&self) -> impl Iterator<Item = &Player> {
        sides(&self.players)
    }
}

/// What a saved game's MAP_HEADER says of it, read without the rest of
/// the file, as a list of saves shows it ([saved-games#save-header]).
///
/// [saved-games#save-header]: ../../../docs/spec/saved-games.toml
#[derive(Debug, Clone, PartialEq)]
pub struct SaveHeader {
    /// The name it was saved under.
    pub title: String,
    /// The path of the map it was saved from.
    pub map: String,
    /// MAP_HEADER's `map_type`.
    pub kind: u32,
    /// The scripted campaign it belongs to, by id, and the mission's place
    /// in that campaign's list.
    pub campaign: Option<String>,
    pub mission: Option<usize>,
    /// When it was saved.
    pub saved: Option<std::time::SystemTime>,
    /// The world rules it's played with, in the order it lists them.
    pub rules: Vec<Rule>,
    /// The sides its preview lists ([saved-games#save-preview-players]).
    ///
    /// [saved-games#save-preview-players]: ../../../docs/spec/saved-games.toml
    pub sides: Vec<SavedSide>,
}

/// A side a save's preview lists.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedSide {
    /// The name it had when saved, as the save keeps it
    /// ([`GameData::shown`] has it as shown).
    pub name: String,
    /// The colour markup written before its name, where it has one.
    pub markup: Option<String>,
    /// Its colour's id, e.g. `blue`.
    pub color: String,
}

impl SavedSide {
    /// The sides of `kingdoms` a save's preview lists, in their order.
    fn listed(kingdoms: &[tgck::map::KingdomSetup]) -> Vec<SavedSide> {
        (kingdoms.iter())
            .filter(|k| !k.independent && k.playable && (k.required || !k.color.is_empty()))
            .map(|k| SavedSide {
                name: k.display_text.clone().unwrap_or(k.display_name.clone()),
                markup: k.color_markup.clone().filter(|m| !m.is_empty()),
                color: k.color.clone(),
            })
            .collect()
    }
}

impl SaveHeader {
    pub fn read(path: &std::path::Path) -> Result<SaveHeader, String> {
        let shown = path.display().to_string();
        let header = tgck::Map::open(path)
            .and_then(|mut map| map.header())
            .map_err(in_map(&shown))?;
        let title = header.name_text.clone().unwrap_or(header.name.clone());
        Ok(SaveHeader {
            title,
            map: header.path,
            kind: header.rules.map_type,
            campaign: (!header.campaign.is_empty()).then_some(header.campaign),
            mission: header
                .campaign_mission
                .and_then(|m| usize::try_from(m).ok()),
            saved: from_filetime(header.saved),
            sides: SavedSide::listed(&header.parameters.kingdoms),
            rules: header.rules.rules,
        })
    }

    /// Whether it's of the World War II campaign, its map or one of its
    /// battles, which only that campaign loads.
    pub fn world_war(&self) -> bool {
        matches!(self.kind, 4 | 5)
    }
}

/// The time a Windows FILETIME, in 100 ns steps since 1601, stands for.
fn from_filetime(filetime: u64) -> Option<std::time::SystemTime> {
    const TO_UNIX_EPOCH: u64 = 11_644_473_600;
    let since = std::time::Duration::from_nanos(filetime.checked_mul(100)?);
    let unix = since.checked_sub(std::time::Duration::from_secs(TO_UNIX_EPOCH))?;
    std::time::UNIX_EPOCH.checked_add(unix)
}

/// The players that play to win, in the order the lobby numbers its sides.
pub fn sides(players: &[Player]) -> impl Iterator<Item = &Player> {
    players.iter().filter(|p| !p.independent)
}

/// The handicap the map gives each player that has one, by its kingdom's
/// name.
fn handicaps(setups: &[tgck::map::KingdomSetup]) -> HashMap<String, Id> {
    (setups.iter())
        .filter_map(|k| {
            let h = k.handicap.trim();
            (!h.is_empty() && !h.eq_ignore_ascii_case("null"))
                .then(|| (k.name.clone(), Id::from(h)))
        })
        .collect()
}

/// The point `right` and `ahead` of `origin` when facing `facing`, a unit
/// vector.
pub fn from_local(origin: [f32; 2], [fx, fy]: [f32; 2], [right, ahead]: [f32; 2]) -> [f32; 2] {
    let [x, y] = origin;
    [x + right * fy + ahead * fx, y - right * fx + ahead * fy]
}

/// How far `point` is to the right of `origin` and ahead of it when facing
/// `facing`, a unit vector; the inverse of [`from_local`].
pub fn to_local(origin: [f32; 2], [fx, fy]: [f32; 2], point: [f32; 2]) -> [f32; 2] {
    let (dx, dy) = (point[0] - origin[0], point[1] - origin[1]);
    [dx * fy - dy * fx, dx * fx + dy * fy]
}

/// Starts the `players` that start with the match's default money with
/// `amount`, plus any bonus of their own.
fn default_stockpile(players: &mut [Player], amount: f32) {
    for p in players.iter_mut().filter(|p| p.default_stockpile) {
        p.stockpile = amount + p.stockpile_bonus;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saves_preview_lists_the_playable_sides_that_take_part() {
        let side =
            |name: &str, color: &str, required, playable, independent| tgck::map::KingdomSetup {
                name: name.into(),
                independent,
                nation: String::new(),
                faction: String::new(),
                color: color.into(),
                handicap: String::new(),
                display_name: name.into(),
                display_text: Some(format!("{name} AI")),
                color_markup: Some(String::new()),
                ai: String::new(),
                required,
                playable,
                team: String::new(),
                objectives: Vec::new(),
                technologies: Vec::new(),
                merge_into: String::new(),
                actors: Vec::new(),
                removed: false,
                ai_controlled: false,
                resources: None,
            };
        let mut played = side("Zhukov", "red", true, true, false);
        played.color_markup = Some("<color=1,0,0>".into());
        let kingdoms = [
            played,
            side("Konev", "blue", false, true, false),
            side("Empty", "", false, true, false),
            side("Unplayable", "green", true, false, false),
            side("Civilians", "grey", true, true, true),
        ];
        let listed = SavedSide::listed(&kingdoms);
        assert_eq!(
            listed,
            [
                SavedSide {
                    name: "Zhukov AI".into(),
                    markup: Some("<color=1,0,0>".into()),
                    color: "red".into(),
                },
                SavedSide {
                    name: "Konev AI".into(),
                    markup: None,
                    color: "blue".into(),
                },
            ]
        );
    }
    use crate::fixtures::{placed, stored_organization};
    use tgdata::Fighter;

    #[test]
    fn a_saved_general_keeps_when_each_operation_was_last_used() {
        let ability = |last_used| tgck::map::Ability {
            version: 1,
            use_count: 1,
            last_used,
            unused1: 0,
            usable: 1,
            active_targets: Some(Vec::new()),
        };
        let faction = tgck::map::Faction {
            name: "chuikov".into(),
            experience: 450.0,
            abilities: vec![ability(120.5), ability(-1000.0), ability(f32::MIN)],
        };
        assert_eq!(
            General::of(&faction),
            General {
                experience: 450.0,
                last_used: vec![Some(120.5), None, None],
            }
        );
    }

    #[test]
    fn a_save_gives_each_major_kingdom_its_explored_tiles_things_and_pictures() {
        // Kingdoms 20 and 30 are the second and first majors.
        let slots = [(1, 20), (0, 30)];
        let mut terrain = Terrain {
            version: 0,
            resolution_bits: 0,
            biome: String::new(),
            names: Vec::new(),
            side: 2,
            tiles: vec![crate::fixtures::tile(0, 0); 4],
            ai_map: None,
            shore_mesh: None,
        };
        terrain.tiles[1].seen_by = 0b10;
        terrain.tiles[2].seen_by = 0b11;
        let explored = saved_explored(&terrain, &slots);
        assert_eq!(explored[&20], [false, true, true, false]);
        assert_eq!(explored[&30], [false, false, true, false]);

        let picture = |owner| tgck::map::Remembered {
            time: 5.0,
            name: String::new(),
            position: [1.0, 2.0],
            template: "hut".into(),
            owner,
            look: 0,
            health: 10.0,
            max_health: 20.0,
            running: 0,
            progress: 20.0,
            flags: 0,
        };
        let mut hut = placed(7, "hut", 30, None, None);
        hut.placement.seen_by = 0b10;
        hut.placement.remembered = vec![None, Some(picture(30))];
        let things = [hut, placed(8, "tank", 30, None, None)];
        assert_eq!(saved_explored_things(&things, &slots)[&7], [20]);
        assert!(saved_explored_things(&things, &slots)[&8].is_empty());
        let remembered = saved_remembered(&things, &slots);
        assert_eq!(remembered[&7], [(20, picture(30))]);
        assert!(!remembered.contains_key(&8));
    }

    #[test]
    fn rules_are_stored_as_the_data_writes_them() {
        let choice = |id: &str| tgdata::RuleChoice {
            id: Id::from(id),
            name: String::new(),
        };
        let rule = |id: &str, kind| tgdata::LobbyRule {
            id: Id::from(id),
            name: String::new(),
            default: String::new(),
            kind,
        };
        let rules = [
            rule(
                "FogOfWar",
                RuleKind::Choice(vec![choice("NONE"), choice("EXPLORED"), choice("FULL")]),
            ),
            rule("Money", RuleKind::Typed { max: 9999 }),
            rule("Sun", RuleKind::Choice(vec![choice("noon")])),
        ];
        let stored = |name: &str, value| Rule {
            name: name.into(),
            locked: false,
            value,
        };
        let mut file = [
            stored("FogOfWar", RuleValue::Choice(1)),
            stored("Money", RuleValue::Float(500.0)),
            stored("Sun", RuleValue::Choice(0)),
        ];
        let values: RuleValues = [
            (Id::from("FogOfWar"), "full".to_string()),
            (Id::from("Money"), "750".to_string()),
            (Id::from("Sun"), "dusk".to_string()),
        ]
        .into();
        store_rules(&rules, &values, &mut file);
        assert_eq!(file[0].value, RuleValue::Choice(2));
        assert_eq!(file[1].value, RuleValue::Float(750.0));
        // Not one of its choices.
        assert_eq!(file[2].value, RuleValue::Choice(0));
    }

    #[test]
    fn a_saves_time_is_counted_from_1601() {
        let epoch = 116_444_736_000_000_000;
        assert_eq!(from_filetime(epoch), Some(std::time::UNIX_EPOCH));
        let later = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
        assert_eq!(from_filetime(epoch + 10_000_000), Some(later));
        assert_eq!(from_filetime(0), None);
    }

    #[test]
    fn random_things_become_one_of_their_list_whoever_owns_them() {
        let mut things = vec![
            placed(1, "random_village", 7, None, None),
            placed(2, "tank", 1, None, None),
            placed(3, "random_village", 0, None, None),
        ];
        let lists = HashMap::from([
            (
                Id::from("random_village"),
                vec![(Id::from("village_a"), 1.0), (Id::from("village_b"), 3.0)],
            ),
            (Id::from("random_lair"), Vec::new()),
        ]);
        let mut numbers = generator::Numbers::seeded(1);
        let out = drawn(&mut things, &lists, &mut numbers).unwrap();
        assert_eq!(out.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [1, 3]);
        for thing in [&things[0], &things[2]] {
            assert!(thing.head.template.starts_with("village_"));
        }
        assert_eq!(owner(&things[0]), Some(7));
        assert_eq!(things[1].head.template, "tank");
        // Nothing to draw from doesn't load.
        let mut lair = vec![placed(4, "random_lair", 0, None, None)];
        assert!(drawn(&mut lair, &lists, &mut numbers).is_err());
    }

    #[test]
    fn random_things_draw_in_order_of_their_ids_low_half() {
        let mut things = vec![
            placed(0x1_0005, "random_village", 7, None, None),
            placed(9, "tank", 1, None, None),
            placed(3, "random_village", 7, None, None),
        ];
        let lists = HashMap::from([(Id::from("random_village"), vec![(Id::from("v"), 1.0)])]);
        let mut numbers = generator::Numbers::seeded(1);
        let out = drawn(&mut things, &lists, &mut numbers).unwrap();
        assert_eq!(
            out.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [3, 0x1_0005]
        );
        assert_eq!(created(&things, &[9, 0x1_0005, 3]), [3, 0x1_0005, 9]);
    }

    #[test]
    fn scenery_is_clearable_unless_it_blocks_is_an_actor_or_a_trigger_names_it() {
        use tgck::map::{Detail, Element, Parameter, Trigger};
        let scenery = |id: u32, template: &str, name: &str| {
            let mut thing = placed(id, template, 0, None, None);
            thing.head.class = tgck::map::SCENERY;
            thing.head.name = name.into();
            thing.detail = Detail::None;
            thing
        };
        let things = vec![
            scenery(1, "tree", ""),
            scenery(2, "rock", ""),
            placed(3, "tree", 0, None, None),
            scenery(4, "tree", ""),
            scenery(5, "tree", "old_oak"),
            {
                let mut thing = scenery(6, "tree", "");
                thing.head.class = tgck::map::REACTIVE_SCENERY;
                thing
            },
        ];
        let trunk = Shape::Circle { radius: 0.2 };
        let bodies = HashMap::from([
            (
                Id::from("tree"),
                tgdata::Body {
                    shape: trunk,
                    ..Default::default()
                },
            ),
            (
                Id::from("rock"),
                tgdata::Body {
                    blocking: Some(trunk),
                    fixed: true,
                    ..Default::default()
                },
            ),
        ]);
        let parameter = |source: &str, value| Parameter {
            kind: "ma_actor".into(),
            source: source.into(),
            set: true,
            value,
            text: None,
        };
        let trigger = Trigger {
            id: 1,
            all_conditions: true,
            active: true,
            repeats: false,
            activation_time: 0.0,
            name: String::new(),
            comment: String::new(),
            next_element: 1,
            events: Vec::new(),
            conditions: vec![Element {
                version: 1,
                name: "actor_alive".into(),
                id: 0,
                parameters: vec![
                    parameter("mi_actor_id", Value::Int(4)),
                    parameter("mi_actor_named", Value::String("old_oak".into())),
                ],
            }],
            effects: Vec::new(),
        };
        let triggers = Triggers {
            version: 5,
            next_id: 2,
            triggers: vec![trigger],
            variables: Vec::new(),
            legacy: None,
            unused_strings: None,
        };
        let cleared = clearable(&things, &bodies, &Named::new(&triggers));
        let ids: Vec<u32> = cleared.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [1, 6]);
        assert_eq!(cleared[0].1.shape, trunk);
    }

    /// Sides 1 and 2 on the map's first team, 3 and 4 on its second, and an
    /// independent 9 at war with 1 and neutral to the rest.
    fn sides() -> (Vec<Player>, Vec<Team>) {
        use Relation::*;
        let side = |id, team| Player {
            id,
            name: format!("kingdom_{id}"),
            color: "blue".into(),
            rgb: [1.0; 3],
            team: Some(team),
            independent: false,
            playable: true,
            required: false,
            ai_profile: None,
            default_defeat: true,
            outcome: Default::default(),
            won_by_cities: false,
            resigned: false,
            nation: None,
            faction: None,
            relations: vec![Enemy; 5],
            team_relations: vec![Enemy; 2],
            stockpile: 0.0,
            default_stockpile: false,
            stockpile_bonus: 0.0,
            technologies: Vec::new(),
            handicap: None,
            barred: Vec::new(),
        };
        let mut players = vec![side(1, 0), side(2, 0), side(3, 1), side(4, 1)];
        players.push(Player {
            id: 9,
            team: None,
            independent: true,
            relations: vec![Enemy, Neutral, Neutral, Neutral, Itself],
            team_relations: vec![Enemy, Neutral],
            ..players[0].clone()
        });
        let team = |id, own: usize| Team {
            id,
            name: format!("team_{id}"),
            relations: vec![Neutral; 5],
            team_relations: (0..2)
                .map(|t| if t == own { Ally } else { Enemy })
                .collect(),
        };
        let mut teams = vec![team(0, 0), team(1, 1)];
        teams[0].relations[4] = Enemy;
        (players, teams)
    }

    #[test]
    fn only_sides_on_the_default_money_get_the_matchs_with_their_bonus() {
        let (mut players, _) = sides();
        players[0].stockpile = 300.0;
        players[1].default_stockpile = true;
        players[1].stockpile_bonus = 50.0;
        default_stockpile(&mut players, 800.0);
        assert_eq!(players[0].stockpile, 300.0);
        assert_eq!(players[1].stockpile, 850.0);
    }

    fn moves(trailer: Option<&str>) -> tgdata::Body {
        tgdata::Body {
            speed: Some(3.0),
            trailer: trailer.map(Id::from),
            ..tgdata::Body::default()
        }
    }

    #[test]
    fn things_without_room_are_crowded_out_as_the_map_loads() {
        let circle = |radius| Shape::Circle { radius };
        let body = |blocking: bool, fixed: bool| tgdata::Body {
            blocking: blocking.then_some(circle(1.0)),
            shape: circle(1.0),
            soft: circle(1.0),
            fixed,
            ..tgdata::Body::default()
        };
        let bodies = HashMap::from([
            (Id::from("hut"), body(true, true)),
            (Id::from("tank"), body(true, false)),
            (Id::from("ripple"), body(false, true)),
        ]);
        let at = |id, template, [x, y]: [f32; 2]| {
            let mut t = placed(id, template, 0, None, None);
            t.head.position = [x, y, 0.0];
            t
        };
        let things = [
            // A unit stands in a hut whether stored before or after it, and
            // the hut stands too, as units are in nothing's way.
            at(1, "tank", [5.0, 5.0]),
            at(2, "hut", [5.5, 5.0]),
            at(3, "tank", [6.0, 5.0]),
            at(4, "hut", [6.5, 5.5]),
            // Blocking things need land, the others only the map.
            at(5, "hut", [13.0, 3.0]),
            at(6, "ripple", [13.0, 3.0]),
            at(7, "ripple", [0.5, 3.0]),
            // Members are placed like any other thing, and one without room
            // takes its organization and the other members with it.
            placed(
                8,
                "squad",
                0,
                None,
                Some(stored_organization(
                    "line",
                    vec![at(9, "tank", [9.0, 9.0]), at(10, "hut", [5.0, 6.0])],
                )),
            ),
            // One off the map drops the lot even after one without room.
            placed(
                11,
                "squad",
                0,
                None,
                Some(stored_organization(
                    "line",
                    vec![at(12, "tank", [5.0, 5.0]), at(13, "tank", [-1.0, 5.0])],
                )),
            ),
        ];
        let mut pathing = Pathing::uniform(8, Domain::Land);
        pathing.tiles[6 + 8] = 2;
        let placed = super::placed(&things, &bodies, &pathing);
        assert_eq!(placed.off_map, HashSet::from([7, 11, 12, 13]));
        assert_eq!(placed.crowded, HashSet::from([4, 5, 8, 9, 10]));
        assert_eq!(
            placed.warnings,
            [
                "4 hut: no room",
                "5 hut: no room",
                "7 ripple: off the map",
                "8 squad: no room for member 10 hut",
                "11 squad: off the map for member 13 tank",
            ]
        );
    }

    #[test]
    fn members_are_placed_when_their_organization_is() {
        let circle = Shape::Circle { radius: 1.0 };
        let body = |fixed| tgdata::Body {
            blocking: Some(circle),
            shape: circle,
            soft: circle,
            fixed,
            ..tgdata::Body::default()
        };
        let bodies = HashMap::from([
            (Id::from("hut"), body(true)),
            (Id::from("tank"), body(false)),
        ]);
        let at = |id, template, [x, y]: [f32; 2]| {
            let mut t = placed(id, template, 0, None, None);
            t.head.position = [x, y, 0.0];
            t
        };
        let squad = |id, member| {
            let hut = at(member, "hut", [5.0, 5.0]);
            placed(
                id,
                "squad",
                0,
                None,
                Some(stored_organization("line", vec![hut])),
            )
        };
        // The member's id is higher than the hut's, but its squad comes
        // first, so it stands and the hut doesn't; the squad stored after
        // doesn't either. A hut in an organization that goes is no
        // obstacle to a hut stored after it.
        let camp = stored_organization(
            "line",
            vec![at(5, "hut", [12.0, 12.0]), at(6, "hut", [5.0, 5.0])],
        );
        let things = [
            squad(1, 10),
            at(2, "hut", [5.0, 5.0]),
            squad(3, 11),
            placed(4, "squad", 0, None, Some(camp)),
            at(7, "hut", [12.0, 12.0]),
        ];
        let pathing = Pathing::uniform(8, Domain::Land);
        let placed = super::placed(&things, &bodies, &pathing);
        assert!(placed.off_map.is_empty());
        assert_eq!(placed.crowded, HashSet::from([2, 3, 11, 4, 5, 6]));
    }

    #[test]
    fn a_unit_inside_a_building_loads_where_it_stands() {
        let circle = |radius| Shape::Circle { radius };
        let body = |fixed: bool| tgdata::Body {
            blocking: Some(circle(1.0)),
            shape: circle(1.0),
            soft: circle(1.0),
            fixed,
            ..tgdata::Body::default()
        };
        let bodies = HashMap::from([
            (Id::from("hut"), body(true)),
            (Id::from("tank"), body(false)),
        ]);
        let at = |id, template, [x, y]: [f32; 2]| {
            let mut t = placed(id, template, 0, None, None);
            t.head.position = [x, y, 0.0];
            t
        };
        let squad = stored_organization("line", vec![at(3, "tank", [5.5, 5.0])]);
        let things = [
            at(1, "hut", [5.0, 5.0]),
            placed(2, "squad", 0, None, Some(squad)),
            at(4, "hut", [5.5, 5.5]),
        ];
        let pathing = Pathing::uniform(8, Domain::Land);
        // A building is still refused in a building's way.
        let placed = super::placed(&things, &bodies, &pathing);
        assert_eq!(placed.crowded, HashSet::from([4]));
    }

    #[test]
    fn only_the_tiles_a_thing_overlaps_need_to_be_its_ground() {
        let rect = Shape::Rect {
            width: 4.0,
            height: 2.0,
        };
        let bunker = tgdata::Body {
            blocking: Some(rect),
            shape: rect,
            soft: rect,
            fixed: true,
            ..tgdata::Body::default()
        };
        let bodies = HashMap::from([(Id::from("bunker"), bunker)]);
        // Turned 45°, each spans two tiles below its centre tile and one
        // above, on x and y.
        let at = |id, [x, y]: [f32; 2]| {
            let mut t = placed(id, "bunker", 0, None, None);
            t.head.position = [x, y, 0.0];
            t.head.facing = [0.70710677, 0.70710677, 0.0];
            t
        };
        let things = [at(1, [10.0, 10.0]), at(2, [30.0, 10.0])];
        let mut pathing = Pathing::uniform(20, Domain::Land);
        // Water only in the first's box corners, and where the second's
        // corner reaches into (15, 3).
        for (x, y) in [(3, 3), (6, 3), (3, 6), (6, 6), (15, 3)] {
            pathing.tiles[y * 20 + x] = 2;
        }
        let placed = super::placed(&things, &bodies, &pathing);
        assert!(placed.off_map.is_empty());
        assert_eq!(placed.crowded, HashSet::from([2]));
    }

    #[test]
    fn previews_cover_whole_tiles() {
        // `construction#preview-snap`, with 2-unit tiles.
        assert_eq!(pathing::CELL_SIZE, 2.0);
        let square = |size| {
            Some(Shape::Rect {
                width: size,
                height: size,
            })
        };
        // A Corps HQ, five tiles across, on a tile centre.
        assert_eq!(snap_to_tiles(square(10.0), [10.4, 11.9]), [11.0, 11.0]);
        // An artillery brigade, four, and a bunker, two, on tile corners.
        assert_eq!(snap_to_tiles(square(8.0), [10.4, 11.9]), [10.0, 12.0]);
        let bunker = Some(Shape::Circle { radius: 2.0 });
        assert_eq!(snap_to_tiles(bunker, [10.4, 11.9]), [10.0, 12.0]);
        // Each axis by its own span.
        let rect = Some(Shape::Rect {
            width: 6.0,
            height: 4.0,
        });
        assert_eq!(snap_to_tiles(rect, [10.4, 11.9]), [11.0, 12.0]);
        assert_eq!(snap_to_tiles(None, [10.9, 11.1]), [10.0, 12.0]);
    }

    #[test]
    fn tile_locked_things_snap_to_the_half_tile_grid() {
        let locked = tgdata::Body {
            tile_locked: true,
            ..tgdata::Body::default()
        };
        let bodies = HashMap::from([(Id::from("wall"), locked)]);
        let at = |template, [x, y]: [f32; 2]| {
            let mut t = placed(1, template, 0, None, None);
            t.head.position = [x, y, 3.0];
            snap(&mut t, &bodies);
            t.head.position
        };
        assert_eq!(at("wall", [10.4, 7.6]), [10.0, 8.0, 3.0]);
        assert_eq!(at("wall", [10.6, -0.4]), [11.0, 0.0, 3.0]);
        assert_eq!(at("tree", [10.4, 7.6]), [10.4, 7.6, 3.0]);
    }

    #[test]
    fn owned_units_outside_organizations_stand_as_organizations_of_one() {
        let things = [
            placed(1, "truck", 2, Some(2), None),
            placed(2, "gun", 2, None, None),
            placed(3, "cow", 0, None, None),
            placed(4, "rock", 2, None, None),
        ];
        let bodies = HashMap::from([
            (Id::from("truck"), moves(Some("gun"))),
            (Id::from("gun"), moves(None)),
            (Id::from("cow"), moves(None)),
        ]);
        let none = HashMap::new();
        let organizations = units::organizations(
            &things,
            &bodies,
            &HashMap::new(),
            &none,
            &HashMap::new(),
            &mut (1000..),
        );
        // The gun goes with the truck, and the cow is nobody's.
        let [truck] = &organizations[..] else {
            panic!("{organizations:?}");
        };
        assert!(truck.lone());
        assert_eq!((truck.id, truck.owner, truck.primary), (1, 2, Some(0)));
        assert_eq!(truck.members[0].health, 1.0);
        let trailer = truck.members[0].trailer.as_ref().unwrap();
        assert_eq!(trailer.placed.map(|p| p.0), Some(2));
    }

    #[test]
    fn members_keep_the_health_the_map_has_them_at() {
        let things = [crate::fixtures::hurt(placed(1, "gun", 2, None, None), 0.4)];
        let bodies = HashMap::from([(Id::from("gun"), moves(None))]);
        let none = HashMap::new();
        let organizations = units::organizations(
            &things,
            &bodies,
            &HashMap::new(),
            &none,
            &HashMap::new(),
            &mut (1000..),
        );
        assert_eq!(organizations[0].members[0].health, 0.4);
    }

    #[test]
    fn things_are_told_apart_by_what_they_are_in_a_match() {
        let hq = stored_organization("regiment_hq", vec![placed(11, "hq", 0, None, None)]);
        let things = [
            placed(1, "truck", 2, Some(2), None),
            placed(2, "gun", 2, None, None),
            placed(10, "hq_unpacked", 2, None, Some(hq)),
            placed(20, "hut", 2, None, None),
            placed(30, "rock", 0, None, None),
            placed(40, "truck", 2, None, None),
        ];
        let bodies = HashMap::from([
            (Id::from("truck"), moves(Some("gun"))),
            (Id::from("gun"), moves(None)),
        ]);
        let fighters = HashMap::from(["hq", "hut"].map(|t| (Id::from(t), Fighter::default())));
        // The last truck had no room, so it's no organization or anything else.
        let crowded = HashSet::from([40]);
        let standing = without(&things, &crowded);
        let organizations = units::organizations(
            &standing,
            &bodies,
            &fighters,
            &HashMap::new(),
            &HashMap::new(),
            &mut (1000..),
        );
        let buildings = buildings::buildings(
            &standing,
            &bodies,
            &fighters,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
        );
        let found: Vec<(u32, Role)> = roles(&things, &organizations, &buildings, &crowded)
            .map(|(t, role)| (t.head.id, role))
            .collect();
        assert_eq!(
            found,
            [
                (1, Role::Organization),
                (2, Role::Trailer),
                (10, Role::HoldsBuilding),
                (20, Role::Building),
                (30, Role::Other),
                (40, Role::Crowded),
            ]
        );
    }

    #[test]
    fn buildings_standing_in_organizations_are_buildings() {
        // A Division HQ standing unpacked: its building and a bunker that
        // can't be hurt, both owned through the HQ.
        let hq = placed(
            10,
            "hq_unpacked",
            2,
            None,
            Some(stored_organization(
                "regiment_hq",
                vec![
                    placed(11, "hq", 0, None, None),
                    placed(12, "bunker", 0, None, None),
                ],
            )),
        );
        let things = [hq];
        let bodies = HashMap::from([(
            Id::from("hq"),
            tgdata::Body {
                blocking: Some(Shape::Rect {
                    width: 8.0,
                    height: 8.0,
                }),
                fixed: true,
                ..tgdata::Body::default()
            },
        )]);
        let obstacles = obstacles(&things, &bodies);
        assert_eq!(
            obstacles.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [11]
        );
        let fighters = HashMap::from([(
            Id::from("hq"),
            Fighter {
                health: 2000.0,
                ..Fighter::default()
            },
        )]);
        let buildings = buildings::buildings(
            &things,
            &bodies,
            &fighters,
            &HashMap::new(),
            &obstacles.into_iter().collect(),
            &HashMap::new(),
            &HashMap::new(),
        );
        let [b] = &buildings[..] else {
            panic!("{buildings:?}");
        };
        assert_eq!((b.id, b.owner, b.position), (11, 2, [11.0, 0.0]));
        // It packs into its place in the organization, which keeps its id.
        let o = b.organization.as_ref().unwrap();
        assert_eq!((o.id, o.template.as_str(), o.owner), (10, "hq_unpacked", 2));
        assert_eq!(o.position, Some([10.0, 0.0]));
        assert!(o.members.is_empty());
        assert!(b.obstacle.is_some());
        assert!(
            units::organizations(
                &things,
                &bodies,
                &fighters,
                &HashMap::new(),
                &HashMap::new(),
                &mut (1000..),
            )
            .is_empty()
        );
    }

    #[test]
    fn placed_centres_bring_their_settlements_numbered_after_the_map() {
        let centre = |id, owner| {
            crate::fixtures::building(id, "human_center_village", owner, [0.0; 2], None)
        };
        let settlement = Id::from("human_settlement");
        // The centre at 9 had no room, so wasn't placed.
        let centres = [
            (4, settlement.clone()),
            (9, settlement.clone()),
            (6, settlement.clone()),
        ];
        let found = founded(&centres, &[centre(4, 1), centre(6, 2)], 20);
        let found: Vec<_> = found.iter().map(|s| (s.id, s.owner, s.centre)).collect();
        assert_eq!(found, [(20, 1, 4), (21, 2, 6)]);
    }

    #[test]
    fn buildings_taken_off_the_map_stop_blocking() {
        let wall = |id, owner, x| {
            let o = Obstacle::new([x, 8.0], [0.0, -1.0], Shape::Circle { radius: 1.0 });
            crate::fixtures::building(id, "wall", owner, [x, 8.0], Some(o))
        };
        let mut buildings = vec![wall(1, 2, 4.0), wall(2, 3, 12.0)];
        let mut pathing = Pathing::uniform(8, Domain::Land);
        for b in &buildings {
            pathing.block(b.obstacle.as_ref().unwrap());
        }
        take_buildings(&mut buildings, &mut pathing, |b| b.owner == 3);
        assert_eq!(buildings.iter().map(|b| b.id).collect::<Vec<_>>(), [1]);
        assert!(!pathing.passable(Tile::new(2, 4), Domain::Land));
        assert!(pathing.passable(Tile::new(6, 4), Domain::Land));
    }

    #[test]
    fn arranging_makes_teammates_allies_and_the_rest_enemies() {
        let (players, teams) = sides();
        // A free-for-all of 1 and 3, who were on different teams, and 2,
        // who was 1's ally.
        let (players, teams) = arranged(&players, &teams, &[vec![1], vec![2], vec![3, 4]]);
        let ids: Vec<u32> = players.iter().map(|p| p.id).collect();
        assert_eq!(ids, [1, 2, 3, 4, 9]);
        let r = |a, b| relation(&players, &teams, a, b);
        assert_eq!(r(1, 2), Relation::Enemy);
        assert_eq!(r(3, 4), Relation::Ally);
        assert_eq!(r(1, 3), Relation::Enemy);
        assert_eq!(r(1, 1), Relation::Itself);
        // The independent keeps its stances, either way round.
        assert_eq!(r(9, 1), Relation::Enemy);
        assert_eq!(r(1, 9), Relation::Enemy);
        assert_eq!(r(9, 3), Relation::Neutral);
        assert_eq!(r(3, 9), Relation::Neutral);
    }

    #[test]
    fn sides_that_leave_take_their_stances_with_them() {
        let (players, teams) = sides();
        let r = |players: &[Player], teams: &[Team], a, b| relation(players, teams, a, b);
        let before: Vec<Relation> = [(1, 3), (3, 1), (9, 3), (1, 2)]
            .iter()
            .map(|&(a, b)| r(&players, &teams, a, b))
            .collect();
        let (players, teams) = left(&players, &teams, &HashSet::from([2, 4]));
        let ids: Vec<u32> = players.iter().map(|p| p.id).collect();
        assert_eq!(ids, [1, 3, 9]);
        let after: Vec<Relation> = [(1, 3), (3, 1), (9, 3)]
            .iter()
            .map(|&(a, b)| r(&players, &teams, a, b))
            .collect();
        assert_eq!(after, before[..3]);
        assert_eq!(r(&players, &teams, 1, 2), Relation::Neutral);
    }

    #[test]
    fn arranging_leaves_out_sides_on_no_team() {
        let (players, teams) = sides();
        let (players, teams) = arranged(&players, &teams, &[vec![1], vec![4]]);
        let ids: Vec<u32> = players.iter().map(|p| p.id).collect();
        assert_eq!(ids, [1, 4, 9]);
        assert_eq!(teams.len(), 2);
        assert_eq!(relation(&players, &teams, 1, 4), Relation::Enemy);
        assert_eq!(relation(&players, &teams, 1, 2), Relation::Neutral);
    }
}
