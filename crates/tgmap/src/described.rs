//! Makes a map from scratch, from a [`Description`] of what's on it: its
//! ground, ponds and scenery, the sides and the buildings and regiments each
//! raises, and how long the match lasts.
//!
//! Every section is written here from the description alone, so a map made
//! this way holds nothing of any other map. Its sides' things aren't placed
//! on it: its own triggers raise them as it loads and send each regiment at
//! the one facing it, but for those that stand, with no computer player
//! steering either side, and end the match once the description's time is
//! up.

use serde::Deserialize;
use tgck::map::{
    self, Actor, AiMap, Detail, Element, Favorites, Head, HeightMap, IdManager, Kingdom,
    KingdomSetup, KingdomStats, Kingdoms, MapFile, MapHeader, MiscData, MountainHeightMap,
    Objectives, Parameter, Placement, Relation, RestrictionGroups, ShoreMesh, State, Sun, Terrain,
    Thing, Tile, Totals, Trailer, Trigger, Triggers, Updatable, Updatables, UpdateQueue, Value,
    World, WorldCreator, WorldParameters, WorldRules,
};

/// What a map is made of, in world units: two to a tile.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    /// The name the map is shown by.
    pub title: String,
    pub description: String,
    /// Tiles a side.
    pub tiles: usize,
    /// The biome its terrains are from, e.g. `temperate_grassland`.
    pub biome: String,
    /// The terrain variation of the ground away from the water.
    pub ground: String,
    /// The ground's height, which is level everywhere but under ponds.
    pub height: f32,
    pub view: View,
    /// Seconds of game time before the match ends.
    pub ends_after: f32,
    pub sun: Light,
    #[serde(default)]
    pub ponds: Vec<Pond>,
    #[serde(default)]
    pub scenery: Vec<Placed>,
    pub sides: Vec<Side>,
}

/// The opening view: each side starts looking at the same point, from the
/// game's own angle.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub at: [f32; 2],
    /// How far out, as a multiple of the game's own view's distance; a
    /// match holds it to the zoom a player may have.
    pub zoom: f32,
}

/// The sun's light, as it stays all match.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Light {
    /// The way it shines, z up.
    pub direction: [f32; 3],
    pub diffuse: [f32; 3],
    pub ambient: [f32; 3],
    pub specular: [f32; 3],
}

/// A round pond, ringed by shore.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pond {
    pub centre: [f32; 2],
    /// The tiles whose middles are this close to the centre are water.
    pub radius: f32,
    /// How far its bed lies below the ground away from its edge.
    pub depth: f32,
    /// The terrain variations of the water and of the land around it.
    pub water: String,
    pub shore: String,
}

/// Scenery or buildings of one template, at each of some places.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placed {
    pub template: String,
    pub at: Vec<[f32; 2]>,
}

/// A side and what it raises.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Side {
    /// The kingdom's name, which triggers know it by.
    pub name: String,
    /// The nation it plays as, e.g. `nation_usa`.
    pub nation: String,
    pub color: String,
    /// Whether a person may play it.
    #[serde(default)]
    pub playable: bool,
    /// Its buildings, HQs among them, each raised at the clear spot nearest
    /// its place, or left out if there's none close by.
    #[serde(default)]
    pub buildings: Vec<Placed>,
    #[serde(default)]
    pub rows: Vec<Row>,
}

/// Regiments of one template in a row.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub template: String,
    /// Where the first stands, and how far on from it each next one does.
    pub from: [f32; 2],
    pub step: [f32; 2],
    pub count: usize,
    /// Whether they stand where they're raised, rather than being sent at
    /// the regiments facing them.
    #[serde(default)]
    pub stands: bool,
}

/// A regiment a side raises.
struct Regiment<'a> {
    /// What the triggers know it by.
    name: String,
    template: &'a str,
    at: [f32; 2],
    stands: bool,
}

/// The world version the map is written at, the newest.
const WORLD_VERSION: u32 = World::MAX_VERSION;
/// The versions of the records made here, the newest of each.
const HEADER_VERSION: u32 = 7;
const PARAMETERS_VERSION: u32 = 13;
const KINGDOM_VERSION: u32 = 20;
const ACTOR_VERSION: u32 = 14;
const TRIGGERS_VERSION: u32 = 5;
const ELEMENT_VERSION: u32 = 3;
/// Seconds of game time a tick plays.
const TICK: f32 = 1.0 / 16.0;
/// The template of a side's start location.
const START_LOCATION: &str = "start_loc";
/// Which way the game's own view looks from the point it looks at.
const VIEW_FACING: [f32; 3] = [0.707, -0.707, 0.839];
/// The `mi_compare` of "at least".
const AT_LEAST: u32 = 3;
/// How many slots each queue of updates has: two delayed ones, then those
/// that run every tick, every 16 and every 80.
const QUEUE_SLOTS: [usize; 5] = [1, 1, 1, 16, 80];

impl Description {
    pub fn parse(text: &str) -> Result<Description, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// The map, every section filled in.
    pub fn make(&self) -> Result<MapFile, String> {
        if self.sides.len() < 2 {
            return Err("a map needs two sides to fight".into());
        }
        let parameters = self.parameters();
        let rules = WorldRules {
            map_type: 0,
            game_type: "NORMAL".into(),
            rules: Vec::new(),
        };
        // Kingdoms take the first ids, then what's on the map.
        let kingdoms = self.kingdoms();
        let first = kingdoms.kingdoms.len() as u32 + 1;
        let things = self.things(first);
        let last = things.last().map_or(first, |t| t.head.id);
        let (terrain, heights, mountain) = self.ground()?;
        let size = (self.tiles * 2) as f32;
        let file = MapFile {
            header: MapHeader {
                version: HEADER_VERSION,
                rules: rules.clone(),
                parameters: parameters.clone(),
                header_version: HEADER_VERSION,
                checksum: 0,
                name: "map_name".into(),
                name_text: None,
                description: "map_description".into(),
                description_text: None,
                size: Some([size; 2]),
                build: 0.0,
                version_number: 0,
                app_version: String::new(),
                app_id: "A&A".into(),
                edition: String::new(),
                unused: 0,
                path: String::new(),
                campaign: String::new(),
                campaign_mission: Some(-1),
                saved: 0,
                players: Vec::new(),
                creator: WorldCreator {
                    rules: rules.clone(),
                    parameters,
                    size: [size; 2],
                    biome: self.biome.clone(),
                    weather: String::new(),
                    seed: 0,
                },
            },
            data_version: 0,
            world: World {
                game_time_per_tick: TICK,
                next_player_id: first,
                next_camera_id: Some(0),
                next_area_id: Some(0),
                map_status: Some(2),
                ..World::empty(WORLD_VERSION)
            },
            rules,
            terrain,
            height_map: heights,
            mountain_height_map: MountainHeightMap {
                map: mountain,
                cutscene_mode: Some(false),
            },
            ids: IdManager {
                next_slot: last + 1,
                generations: vec![0; last as usize + 1],
            },
            restriction_groups: RestrictionGroups {
                next_number: 0,
                groups: Vec::new(),
            },
            teams: Vec::new(),
            objectives: Objectives {
                objectives: Vec::new(),
                next_number: 0,
            },
            kingdoms,
            things,
            used_required_objects: Some(Vec::new()),
            triggers: self.triggers(first),
            sun: self.sun(),
            updatables: Updatables {
                count: 0,
                delayed: [queue(QUEUE_SLOTS[0]), queue(QUEUE_SLOTS[1])],
                periodic: Some([
                    queue(QUEUE_SLOTS[2]),
                    queue(QUEUE_SLOTS[3]),
                    queue(QUEUE_SLOTS[4]),
                ]),
            },
            misc_data: MiscData {
                used_names: Vec::new(),
                pre_cutscene_game_speed: 1.0,
                active_weather: String::new(),
                ui_script_listens: Some(Vec::new()),
                game_counter: Some(None),
            },
            sorties: Vec::new(),
            strings: self.strings(),
            sections: MapFile::layout(),
        };
        Ok(file)
    }

    /// The sides as the lobby offers them.
    fn parameters(&self) -> WorldParameters {
        let kingdoms = (self.sides.iter())
            .map(|side| KingdomSetup {
                name: side.name.clone(),
                independent: false,
                nation: side.nation.clone(),
                faction: String::new(),
                color: side.color.clone(),
                handicap: String::new(),
                display_name: side.name.clone(),
                display_text: None,
                color_markup: Some(String::new()),
                ai: String::new(),
                required: true,
                playable: side.playable,
                team: String::new(),
                objectives: Vec::new(),
                technologies: Vec::new(),
                merge_into: String::new(),
                actors: Vec::new(),
                removed: false,
                ai_controlled: false,
                resources: Some(Vec::new()),
            })
            .collect();
        WorldParameters {
            version: PARAMETERS_VERSION,
            teams: Vec::new(),
            kingdoms,
        }
    }

    /// Each side's kingdom, at war with every other, none beaten by
    /// losing everything, so that the match lasts until its time is up.
    fn kingdoms(&self) -> Kingdoms {
        let count = self.sides.len();
        let kingdoms = (self.sides.iter().enumerate())
            .map(|(i, side)| {
                let id = i as u32 + 1;
                let relations = (0..count)
                    .map(|j| match i == j {
                        true => Relation::Itself,
                        false => Relation::Enemy,
                    } as u32)
                    .collect();
                Some(Kingdom {
                    head: head("kingdom", map::KINGDOM, id, [0.0; 2]),
                    placement: placement(),
                    actor: actor(id),
                    updatable: Some(-1),
                    version: KINGDOM_VERSION,
                    major_index: i as i32,
                    independent: 0,
                    name: side.name.clone(),
                    name_text: None,
                    color: side.color.clone(),
                    relations,
                    resources: Vec::new(),
                    team: 0,
                    team_relations: Vec::new(),
                    use_default_stockpile: true,
                    recruits: Vec::new(),
                    current_recruit: -1,
                    faction: None,
                    nation: side.nation.clone(),
                    objectives: Vec::new(),
                    outcome: 0,
                    start_technologies: Some(Vec::new()),
                    properties: Vec::new(),
                    required: true,
                    playable: side.playable,
                    ai_profile: String::new(),
                    restriction_group: String::new(),
                    stats: Some(KingdomStats {
                        favorites: Favorites {
                            version: 2,
                            by_template: vec![Vec::new(); 5],
                            by_id: vec![Vec::new(); 5],
                        },
                        totals: Totals {
                            version: 1,
                            values: vec![0.0; 66],
                        },
                        snapshots: Vec::new(),
                        time_since_snapshot: 0.0,
                    }),
                    saved_groups: Vec::new(),
                    instance_numbers: Some(Vec::new()),
                    used_badges: Some(Vec::new()),
                    default_victory_condition: Some(false),
                    resigned: Some(false),
                    city_ratio_victory: Some(false),
                    bonus_stockpile: Some(Vec::new()),
                })
            })
            .collect();
        Kingdoms {
            majors: count as u32,
            kingdoms,
        }
    }

    /// The opening view's camera, each side's start location, then the
    /// scenery, numbered from `first`.
    fn things(&self, first: u32) -> Vec<Thing> {
        let mut id = first..;
        let mut camera = self.thing(id.next().unwrap(), "camera", self.view.at);
        camera.head.class = map::CAMERA;
        camera.head.facing = VIEW_FACING;
        camera.detail = Detail::Camera(map::Camera {
            version: 2,
            name: "opening".into(),
            name_text: None,
            zoom: self.view.zoom,
        });
        let mut things = vec![camera];
        for owner in 1..=self.sides.len() as u32 {
            let mut start = self.thing(id.next().unwrap(), START_LOCATION, self.view.at);
            start.head.class = map::ACTOR;
            start.detail = Detail::Actor(actor(owner));
            things.push(start);
        }
        for scenery in &self.scenery {
            for &at in &scenery.at {
                things.push(self.thing(id.next().unwrap(), &scenery.template, at));
            }
        }
        things
    }

    /// Scenery of `template` standing at `at`.
    fn thing(&self, id: u32, template: &str, at: [f32; 2]) -> Thing {
        // Nothing stands in a pond, so everything is on the level ground.
        let mut head = head(template, map::SCENERY, id, at);
        head.position[2] = self.height;
        Thing {
            head,
            placement: placement(),
            detail: Detail::None,
        }
    }

    /// The tiles, then the height map and the mountain height map, which
    /// lays the ponds' beds.
    fn ground(&self) -> Result<(Terrain, HeightMap, HeightMap), String> {
        let tiles = self.tiles;
        if tiles == 0 {
            return Err("a map needs tiles".into());
        }
        let mut names = vec![self.ground.clone()];
        let mut index = |name: &str| match names.iter().position(|n| n == name) {
            Some(i) => i as u16,
            None => {
                names.push(name.to_string());
                names.len() as u16 - 1
            }
        };
        // Each tile's pond, by index from 1, 0 for none.
        let pond_of = |x: usize, y: usize| {
            let middle = [x as f32 * 2.0 + 1.0, y as f32 * 2.0 + 1.0];
            (self
                .ponds
                .iter()
                .position(|p| distance(middle, p.centre) <= p.radius))
            .map_or(0, |i| i as u8 + 1)
        };
        let ponds: Vec<u8> = (0..tiles * tiles)
            .map(|k| pond_of(k % tiles, k / tiles))
            .collect();
        let near = |x: usize, y: usize| {
            let (x0, x1) = (x.saturating_sub(1), (x + 1).min(tiles - 1));
            let (y0, y1) = (y.saturating_sub(1), (y + 1).min(tiles - 1));
            (y0..=y1)
                .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
                .map(|(x, y)| ponds[y * tiles + x])
                .find(|&p| p != 0)
        };
        let mut cells = Vec::with_capacity(tiles * tiles);
        for (k, &pond) in ponds.iter().enumerate() {
            let (terrain, water_body) = match (pond, near(k % tiles, k / tiles)) {
                (0, None) => (0, 0),
                (0, Some(p)) => (index(&self.ponds[p as usize - 1].shore), 0),
                (p, _) => (index(&self.ponds[p as usize - 1].water), p),
            };
            cells.push(tile(terrain, water_body));
        }
        // A vertex is the water's where any tile it's a corner of is, and
        // its bed lies below where all of them are.
        let side = tiles + 1;
        let corners = |v: usize| {
            let (x, y) = (v % side, v / side);
            [(x, y), (x.wrapping_sub(1), y), (x, y.wrapping_sub(1))]
                .into_iter()
                .chain([(x.wrapping_sub(1), y.wrapping_sub(1))])
                .filter(|&(x, y)| x < tiles && y < tiles)
                .map(|(x, y)| ponds[y * tiles + x])
                .collect::<Vec<_>>()
        };
        let mut layer = Vec::with_capacity(side * side);
        let mut beds = Vec::with_capacity(side * side);
        for v in 0..side * side {
            let around = corners(v);
            let pond = around.iter().copied().find(|&p| p != 0);
            layer.push(u8::from(pond.is_some()));
            let under = pond.filter(|_| around.iter().all(|&p| p != 0));
            beds.push(under.map_or(0.0, |p| -self.ponds[p as usize - 1].depth));
        }
        let height_map = |heights: Vec<f32>, layer: Vec<u8>| HeightMap {
            version: 1,
            min: heights.iter().copied().fold(f32::INFINITY, f32::min),
            max: heights.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            default: self.height,
            resolution_bits: map::RESOLUTION_BITS,
            side,
            heights,
            layer,
        };
        let terrain = Terrain {
            version: 7,
            resolution_bits: map::RESOLUTION_BITS,
            biome: self.biome.clone(),
            names,
            side: tiles,
            tiles: cells,
            // Both are worked out again as the map loads.
            ai_map: Some(AiMap { data: None }),
            shore_mesh: Some(ShoreMesh::default()),
        };
        Ok((
            terrain,
            height_map(vec![self.height; side * side], layer),
            height_map(beds, vec![0; side * side]),
        ))
    }

    /// The light, which doesn't change.
    fn sun(&self) -> Sun {
        let Light {
            direction,
            diffuse,
            ambient,
            specular,
        } = self.sun;
        Sun {
            version: 2,
            updatable: Updatable { version: 1, id: -1 },
            direction,
            diffuse,
            ambient,
            specular,
            target_diffuse: diffuse,
            target_ambient: ambient,
            target_specular: specular,
            color_fade_time: 0.0,
            dimmer: 1.0,
            target_dimmer: 1.0,
            dimmer_fade_time: 0.0,
            last_update_time: 0.0,
            overlays: Some([off(), off()]),
        }
    }

    /// The map's name and description.
    fn strings(&self) -> String {
        let quoted = |s: &str| s.replace('"', "'");
        format!(
            "[strings]\nmap_name = \"{}\"\nmap_description = \"{}\"\n",
            quoted(&self.title),
            quoted(&self.description),
        )
    }

    /// Each side's regiments, in the order its rows list them.
    fn regiments(&self) -> Vec<Vec<Regiment<'_>>> {
        (self.sides.iter())
            .map(|side| {
                let rows = side.rows.iter().flat_map(|row| {
                    (0..row.count).map(move |i| {
                        let [x, y] = row.from;
                        let [dx, dy] = row.step;
                        (row, [x + dx * i as f32, y + dy * i as f32])
                    })
                });
                (rows.enumerate())
                    .map(|(i, (row, at))| Regiment {
                        name: format!("{}_{i}", side.name),
                        template: &row.template,
                        at,
                        stands: row.stands,
                    })
                    .collect()
            })
            .collect()
    }

    /// One trigger that, as the match starts, puts each side's view at the
    /// opening camera, raises the buildings and regiments and sends each
    /// regiment that doesn't stand at the one in its place among the next
    /// side's, with no computer player to steer them otherwise; and another
    /// that gives the first side the match once its time is up. `camera` is
    /// the opening camera's id.
    fn triggers(&self, camera: u32) -> Triggers {
        let regiments = self.regiments();
        let mut effects = Vec::new();
        for side in &self.sides {
            effects.push(element(
                "camera_pans_to_camera_over_time",
                vec![
                    kingdom(&side.name),
                    parameter("ma_camera", "mi_camera", Value::Int(camera)),
                    parameter("ma_value", "mi_fixed", Value::Float(0.0)),
                    parameter("ma_boolean", "mi_boolean", Value::Int(0)),
                ],
            ));
            effects.push(element(
                "sai_disabled_for_kingdom",
                vec![kingdom(&side.name)],
            ));
        }
        for side in &self.sides {
            for building in &side.buildings {
                for &at in &building.at {
                    effects.push(raise(
                        "actor_create_named",
                        side,
                        &building.template,
                        at,
                        "",
                    ));
                }
            }
        }
        for (side, made) in self.sides.iter().zip(&regiments) {
            for r in made {
                let effect = "organization_create_named";
                effects.push(raise(effect, side, r.template, r.at, &r.name));
            }
        }
        let sent: Vec<Vec<&Regiment>> = (regiments.iter())
            .map(|made| made.iter().filter(|r| !r.stands).collect())
            .collect();
        for (i, made) in sent.iter().enumerate() {
            let facing = &sent[(i + 1) % sent.len()];
            for (regiment, target) in made.iter().zip(facing) {
                effects.push(element(
                    "actor_performs_command_on_actor",
                    vec![
                        actor_named(&regiment.name),
                        parameter("ma_command", "mi_command", Value::String("kill".into())),
                        actor_named(&target.name),
                    ],
                ));
            }
        }
        let begins = trigger(1, "Battle begins", vec![element("true", vec![])], effects);
        let ends = trigger(
            2,
            "Battle ends",
            vec![element(
                "activation_time",
                vec![
                    parameter("ma_compare", "mi_compare", Value::Int(AT_LEAST)),
                    parameter("ma_value", "mi_fixed", Value::Float(self.ends_after)),
                ],
            )],
            vec![element(
                "kingdom_mission_won",
                vec![kingdom(&self.sides[0].name)],
            )],
        );
        Triggers {
            version: TRIGGERS_VERSION,
            next_id: 3,
            triggers: vec![begins, ends],
            variables: Vec::new(),
            legacy: None,
            unused_strings: Some(Vec::new()),
        }
    }
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    (dx * dx + dy * dy).sqrt()
}

fn tile(terrain: u16, water_body: u8) -> Tile {
    Tile {
        terrain,
        water_body,
        flags: 0,
        seen_by: 0,
        padding: 0,
        unused: 0,
    }
}

fn head(template: &str, class: u32, id: u32, at: [f32; 2]) -> Head {
    Head {
        template: template.into(),
        class,
        id,
        name: String::new(),
        created: 0.0,
        position: [at[0], at[1], 0.0],
        facing: [0.0, -1.0, 0.0],
        flags: 0,
    }
}

fn placement() -> Placement {
    Placement {
        scale: 1.0,
        variation: -1,
        seen_by: 0,
        remembered: Vec::new(),
    }
}

/// An actor owned by the kingdom `owner`, with none of its components'
/// state saved.
fn actor(owner: u32) -> Actor {
    Actor {
        version: ACTOR_VERSION,
        kingdom: owner,
        states: 0,
        template_components: 0,
        components: 0,
        state: State::Decoded {
            components: Vec::new(),
            trailer: Box::new(Trailer {
                main_component: -1,
                ..Trailer::empty(ACTOR_VERSION)
            }),
        },
    }
}

fn queue(slots: usize) -> UpdateQueue {
    UpdateQueue {
        current_slot: 0,
        slots: vec![Vec::new(); slots],
    }
}

fn off() -> map::Overlay {
    map::Overlay {
        on: false,
        start: 0.0,
        duration: 0.0,
    }
}

fn trigger(id: u32, name: &str, conditions: Vec<Element>, effects: Vec<Element>) -> Trigger {
    let mut ids = 1..;
    let mut numbered = |elements: Vec<Element>| -> Vec<Element> {
        (elements.into_iter())
            .map(|e| Element {
                id: ids.next().unwrap(),
                ..e
            })
            .collect()
    };
    let conditions = numbered(conditions);
    let effects = numbered(effects);
    let next = ids.next().unwrap();
    Trigger {
        id,
        all_conditions: true,
        active: true,
        repeats: false,
        activation_time: 0.0,
        name: name.into(),
        comment: String::new(),
        next_element: next,
        events: Vec::new(),
        conditions,
        effects,
    }
}

/// Raises one of `side`'s things at the clear spot nearest `at`, by the
/// creating effect for its kind, for other effects to know by `name`.
fn raise(effect: &str, side: &Side, template: &str, at: [f32; 2], name: &str) -> Element {
    element(
        effect,
        vec![
            parameter(
                "ma_actor_data",
                "mi_actor_data_named",
                Value::String(template.into()),
            ),
            kingdom(&side.name),
            parameter(
                "ma_location",
                "mi_location",
                Value::Location([at[0], at[1], 0.0]),
            ),
            parameter("ma_string", "mi_string", Value::String(name.into())),
        ],
    )
}

fn element(name: &str, parameters: Vec<Parameter>) -> Element {
    Element {
        version: ELEMENT_VERSION,
        name: name.into(),
        id: 0,
        parameters,
    }
}

fn parameter(kind: &str, source: &str, value: Value) -> Parameter {
    Parameter {
        kind: kind.into(),
        source: source.into(),
        set: true,
        value,
        text: None,
    }
}

fn kingdom(name: &str) -> Parameter {
    parameter("ma_kingdom", "mi_kingdom_named", Value::String(name.into()))
}

fn actor_named(name: &str) -> Parameter {
    parameter("ma_actor", "mi_actor_named", Value::String(name.into()))
}
