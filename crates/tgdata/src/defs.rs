//! Typed forms of the game's `.tgi` blocks, named after the block kinds they
//! read. Each holds only the keys something uses so far.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::Id;

#[derive(Debug, Clone, Deserialize)]
pub struct Terrain {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub terrain_color: Option<[f32; 3]>,
    #[serde(default)]
    pub base_priority: i32,
    /// Land units can cross it.
    #[serde(default = "yes")]
    pub land: bool,
    /// Ships can cross it.
    #[serde(default)]
    pub water: bool,
    /// `LAND`, `MOUNTAIN` or `WATER`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// What effects take it for, e.g. `dirt`, `snow` or `water`.
    pub terrain_group: Option<Id>,
    /// The range a mountain's tiles are raised by, each its own amount.
    pub noise_min: Option<f32>,
    pub noise_max: Option<f32>,
    /// How steep a mountain's or water's sides may be, in metres up per
    /// metre across.
    pub max_slope: Option<f32>,
    /// How deep a water terrain is cut.
    pub max_depth: Option<f32>,
    /// How likely each of its tiles is to get scenery on a random map, and
    /// that scenery to be of the terrain's primary sort.
    pub doodad_frequency: Option<f32>,
    pub primary_doodad_frequency: Option<f32>,
    /// The effect a random map puts along a water terrain's shores, how
    /// far apart, and how far out from the water's edge.
    pub water_doodad_ids: Option<Id>,
    pub water_doodad_offset_parallel: Option<f32>,
    pub water_doodad_offset_perpendicular: Option<f32>,
    /// Path of a water terrain's animation frames, numbered by a `%04d`.
    pub anim_textures_path_prefix: Option<String>,
    /// See [`Terrain::anim_fps`].
    #[serde(rename = "anim_fps")]
    pub given_anim_fps: Option<f32>,
    /// The shared [`Property`]s it gives those standing on it.
    #[serde(default)]
    pub property: Vec<PropertyRef>,
    #[serde(default)]
    pub variation: Vec<Variation>,
}

fn yes() -> bool {
    true
}

// Numbers the schema gives defaults, which its sections don't pass on to
// the blocks that fill them in. They're read as optional, as a line that
// names one with no value leaves it unset.

impl Terrain {
    pub fn anim_fps(&self) -> f32 {
        self.given_anim_fps.unwrap_or(30.0)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Variation {
    pub ids: Option<Id>,
    /// Its share of its terrain where the terrain is painted at random.
    pub weight: Option<f32>,
    pub texture: Option<String>,
    pub texture_width: Option<f32>,
    pub texture_height: Option<f32>,
    /// Negative where it takes its terrain's.
    pub terrain_color: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Biome {
    pub ids: Option<Id>,
    /// The folder, beside a model or texture, that holds this biome's own
    /// version of it.
    pub texture_subfolder_name: Option<String>,
    #[serde(default)]
    pub water_info: Vec<WaterInfo>,
    /// The terrains it has, in the order it lists them.
    #[serde(default)]
    pub terrain: Vec<BiomeTerrain>,
    pub cloud_info: Option<CloudInfo>,
}

/// How a biome's cloud shadows drift, which is the wind weather is
/// blown by.
#[derive(Debug, Clone, Deserialize)]
pub struct CloudInfo {
    pub cloud_scale: Option<[f32; 2]>,
    pub cloud_movement_direction: Option<[f32; 2]>,
    pub cloud_min_velocity: Option<f32>,
    pub cloud_max_velocity: Option<f32>,
    pub cloud_max_delta_velocity_per_sec: Option<f32>,
}

/// A weather a map can have falling, from `Weather/*.tgi`.
#[derive(Debug, Clone, Deserialize)]
pub struct Weather {
    pub ids: Option<Id>,
    /// The model each copy falling is, from the file's folder.
    pub resource: Option<String>,
    /// Copies falling per block in view.
    pub density: Option<f32>,
    pub fall_height: Option<f32>,
    /// The most a copy is tilted from straight down, in degrees.
    pub fall_angle_range: Option<f32>,
    pub fall_speed: Option<f32>,
    pub wind_affect_percentage: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BiomeTerrain {
    pub terrain_ids: Option<Id>,
}

/// How a biome's water terrain is coloured.
#[derive(Debug, Clone, Deserialize)]
pub struct WaterInfo {
    pub terrain_ids: Option<Id>,
    #[serde(default)]
    pub depth_info: Vec<DepthInfo>,
}

/// One stop of a water's colour by depth.
#[derive(Debug, Clone, Deserialize)]
pub struct DepthInfo {
    pub depth: f32,
    pub color: [f32; 3],
    pub alpha: f32,
}

/// An object template: units, buildings, doodads, sound emitters, ...
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Thing {
    pub ids: Option<Id>,
    /// A `#` key into the localized strings.
    pub name: Option<String>,
    /// A `#` key into the localized strings, for what the object display
    /// says of it.
    pub description: Option<String>,
    /// Whether a side numbers those it has, as "1st Infantry Regiment".
    pub numbered: Option<bool>,
    /// Whether the object display shows its owner's faction's portrait
    /// when it's selected, rather than its own.
    pub show_faction_portrait: Option<bool>,
    /// On what's recruited, the transport that carries it to where it's
    /// sent, which puts it in a recruiter's Deploy to Location menu.
    pub transport_actor: Option<Id>,
    /// Whether a recruiter hides it, rather than greys it, while the
    /// properties it needs are missing.
    pub hide_if_missing_properties: Option<bool>,
    /// Whether it can be recruited: `YES`, `NO`, or for an organization
    /// `WITH_PRIMARY`, when its layout has a primary slot. Any case.
    pub recruitable: Option<String>,
    /// How much nearer it lands to where it's dropped from than its fall
    /// alone would carry it.
    pub fall_drag: Option<f32>,
    pub flags: Vec<Flags>,
    /// The random actors and random objects it can be drawn for.
    pub random_actor: Vec<RandomEntry>,
    pub random_object: Vec<RandomEntry>,
    pub view: Option<View>,
    pub size: Vec<Size>,
    pub character_component: Option<CharacterComponent>,
    pub mover_component: Option<MoverComponent>,
    pub aircraft_component: Option<AircraftComponent>,
    pub transport_component: Option<TransportComponent>,
    pub body_component: Option<BodyComponent>,
    pub properties_component: Option<PropertiesComponent>,
    pub performer_component: Option<PerformerComponent>,
    pub defender_component: Option<DefenderComponent>,
    pub city_component: Option<CityComponent>,
    pub organization_component: Option<OrganizationComponent>,
    pub projectile_component: Option<ProjectileComponent>,
    pub recruit_component: Option<RecruitComponent>,
    pub research_component: Option<ResearchComponent>,
    pub mobile_deployment_component: Option<MobileDeploymentComponent>,
    pub economy_component: Option<EconomyComponent>,
    pub supply_component: Option<SupplyComponent>,
    pub hq_component: Option<HqComponent>,
    pub denizen_component: Option<DenizenComponent>,
    pub flare_component: Option<FlareComponent>,
    pub settlement_component: Option<SettlementComponent>,
    pub element_component: Option<ElementComponent>,
    pub detection_component: Option<DetectionComponent>,
    pub construction_component: Option<ConstructionComponent>,
    pub structure_component: Option<StructureComponent>,
    /// The list a city centre draws its name from.
    pub name_list_ids: Option<Id>,
    pub base_terrain: Option<BaseTerrain>,
    pub builder_component: Option<BuilderComponent>,
    pub experience_component: Option<ExperienceComponent>,
    /// What makes it an army on the World War II map.
    pub meta_game_component: Option<MetaGameComponent>,
    /// How strongly a side's start location is drawn to it, where 0 is
    /// not at all.
    pub starting_location_priority: Option<i32>,
    pub placement: Option<Placement>,
    /// On entering and leaving the states named by each command's
    /// `actor_state`.
    pub when_enter: Vec<Fxc>,
    pub when_leave: Vec<Fxc>,
    pub component: Vec<Component>,
    /// The stances it takes, in the order listed.
    pub stance: Vec<StanceDef>,
}

impl Thing {
    /// A flag as the last of its `[Flags]` to set it has it, a template's
    /// own coming after those it inherits.
    pub fn flag(&self, of: impl Fn(&Flags) -> Option<bool>) -> Option<bool> {
        self.flags.iter().rev().find_map(of)
    }

    /// Whether a flag is set, as [`Thing::flag`] has it.
    pub fn has(&self, of: impl Fn(&Flags) -> Option<bool>) -> bool {
        self.flag(of) == Some(true)
    }

    /// The abilities it uses, those it performs and then those it defends
    /// with.
    pub fn abilities(&self) -> impl Iterator<Item = &Ability> {
        let performs = self.performer_component.iter().flat_map(|p| &p.ability);
        let defends = self.defender_component.iter().flat_map(|d| &d.ability);
        performs.chain(defends)
    }

    /// The animations its character plays, none for one without a
    /// character.
    pub fn animations(&self) -> &[Animation] {
        (self.character_component.as_ref()).map_or(&[], |c| &c.animation)
    }

    /// A field of its `[Size]` as the last to set it has it.
    pub fn sized<'a, T>(&'a self, of: impl Fn(&'a Size) -> Option<T>) -> Option<T> {
        self.size.iter().rev().find_map(of)
    }
}

/// A `[Stance]` block, as `Templates/template_stance.tgi` declares it.
#[derive(Debug, Clone, Deserialize)]
pub struct StanceDef {
    pub ids: Option<Id>,
    pub property_ids: Option<Id>,
    pub health: Option<f32>,
    /// The states it needs, comma-separated.
    pub actor_state: Option<String>,
    /// The `[Aspect]` a thing in it is drawn with.
    pub aspect_ids: Option<Id>,
}

/// A random actor or random object a template can be drawn for, with how
/// likely it is to be.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct RandomEntry {
    pub random_actor_ids: Option<Id>,
    pub random_object_ids: Option<Id>,
    pub weight: Option<f32>,
}

/// A component named by its template, e.g. a doodad's
/// `DisturbableDynamicDoodadComponent`.
#[derive(Debug, Clone, Deserialize)]
pub struct Component {
    /// What it does when set off.
    #[serde(default)]
    pub action: Vec<Fxc>,
}

/// An effects command, run when the event its block is named after happens;
/// its template sets its `type`. Declared in `Templates/template_fx.tgi`,
/// which documents the fields.
#[derive(Debug, Clone, Deserialize)]
pub struct Fxc {
    /// E.g. `PLAY_SFX` or `CREATE_VFX`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// The [`Audio`] a `PLAY_SFX` plays.
    pub audio_ids: Option<Id>,
    /// The [`Vfx`] a `CREATE_VFX` creates or a `STOP_VFX` stops.
    pub vfx_ids: Option<Id>,
    /// Where it happens, e.g. `SELF` or `TARGET_GROUND`.
    pub at: Option<String>,
    /// The point of the model it happens at, e.g. `cannon_ae_01`.
    pub location: Option<String>,
    pub attached: Option<bool>,
    pub translation: Option<[f32; 3]>,
    pub orientation: Option<[f32; 3]>,
    /// Seconds the effect lasts, 0 for the effect's own.
    pub duration: Option<f32>,
    pub looping: Option<bool>,
    /// Seconds after the event.
    pub delay: Option<f32>,
    /// It runs on one in this many of the events, never for 0.
    pub frequency: Option<u32>,
    pub actor_state: Option<String>,
    /// The terrain group it's limited to.
    pub terrain_group_filter: Option<String>,
    /// Flags the event's target must have or lack, written like an
    /// ability's `targets`.
    pub target_flags: Option<String>,
    /// For `WhenHealth`, the share of its health whose crossing runs it,
    /// and which way.
    pub health: Option<f32>,
    pub health_trigger_type: Option<String>,
    pub stop_on_destructed: Option<bool>,
    /// For `CREATE_RFX`, the picture blinked on the minimap, the colours it
    /// blinks between and how many times.
    pub radar_icon: Option<String>,
    pub src_color: Option<[f32; 3]>,
    pub dst_color: Option<[f32; 3]>,
    pub blink_count: Option<u32>,
    /// Run when this one's effect ends, and alongside it.
    #[serde(default)]
    pub chain: Vec<Fxc>,
    #[serde(default)]
    pub chain_immediate: Vec<Fxc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Placement {
    /// The group of templates a [`Nation`] fields, e.g. `group_nation_rus`.
    pub placement_group_ids: Option<Id>,
    /// How likely it is to be scattered on any terrain, and on those of
    /// each biome; negative or 0 for never.
    pub weight: Option<f32>,
    #[serde(default)]
    pub biome: Vec<PlacementBiome>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlacementBiome {
    pub ids: Option<Id>,
    pub weight: Option<f32>,
    #[serde(default)]
    pub terrain: Vec<PlacementTerrain>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlacementTerrain {
    pub ids: Option<Id>,
    pub weight: Option<f32>,
    /// Whether it's of the terrain's primary scenery.
    pub primary_doodad: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BodyComponent {
    pub health: Option<f32>,
    /// The [`Vfx`] its health bar is, in place of the usual one.
    pub health_bar_vfx_ids: Option<Id>,
    /// Run as its health crosses each command's `health`.
    #[serde(default)]
    pub when_health: Vec<Fxc>,
    pub defense: Option<f32>,
    /// The icon its defence shows by, from the archive root.
    pub defense_icon: Option<String>,
    pub captureable: Option<bool>,
    pub destructible: Option<bool>,
    /// Seconds its remains lie after it dies, then sink for `sink_time`.
    pub rot_time: Option<f32>,
    pub sink_time: Option<f32>,
    /// The share of its health it loses a second, outside any regiment and
    /// out of supply, while its side can't pay its upkeep.
    pub unit_shortfall_damage_rate: Option<f32>,
    pub on_death_ability: Option<Ability>,
}

/// What lets a thing earn experience and the levels it gains with it.
#[derive(Debug, Clone, Deserialize)]
pub struct ExperienceComponent {
    /// What it counts as for those it falls to, if it has no combat value
    /// of its own; negative for nothing set.
    pub fake_cv_value: Option<f32>,
    /// The first is what it starts at.
    #[serde(default)]
    pub experience_level: Vec<ExperienceLevel>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExperienceLevel {
    pub experience_required: Option<f32>,
    /// What it gives at that level.
    pub property: Option<Property>,
}

/// What makes a building a city centre, claiming a zone of the map. A city
/// isn't a settlement: see [`SettlementComponent`].
#[derive(Debug, Clone, Deserialize)]
pub struct CityComponent {
    pub zone_radius: Option<f32>,
    /// The towns it can bring with it as it arrives, one built at random.
    #[serde(default)]
    pub layout: Vec<CityLayout>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CityLayout {
    pub object: Vec<CityObject>,
}

/// One thing of a [`CityLayout`], placed relative to what builds it.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CityObject {
    pub object_ids: Option<Id>,
    pub offset: Option<[f32; 2]>,
    pub orientation: Option<[f32; 2]>,
}

/// The terrain a building paints under itself before play, by biome.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct BaseTerrain {
    pub padding: Option<f32>,
    pub biome_base_terrain: Vec<BiomeBaseTerrain>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct BiomeBaseTerrain {
    pub biome_ids: Option<Id>,
    pub variation_ids: Option<Id>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectileComponent {
    pub projectile_speed: Option<f32>,
    /// `ANTIGRAV`, `LOB` or `BOMB`.
    pub projectile_type: Option<String>,
    /// Seconds it flies, if above 0.
    pub projectile_life: Option<f32>,
    /// How far from where it's aimed it's drawn landing.
    pub projectile_spread: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrganizationComponent {
    pub operational_range: Option<f32>,
    pub control_range: Option<f32>,
    /// Seconds recruiting one takes.
    pub recruit_time: Option<f32>,
    /// The [`OrganizationLayout`] its members are arranged by.
    pub layout_ids: Option<Id>,
    /// What fills each of the layout's slots, in the layout's order.
    #[serde(default)]
    pub slot: Vec<OrganizationSlot>,
    /// Whether it's in or out of supply at all.
    pub supply_used: Option<bool>,
    /// Whether it's recruited with every member, rather than its leader
    /// alone.
    pub recruit_full: Option<bool>,
    /// Whether it can be in supply without an HQ.
    pub in_supply_detached: Option<bool>,
    /// The share of their health its members lose a second out of supply
    /// while their side can't pay its upkeep.
    pub shortfall_damage_rate: Option<f32>,
    /// The morale at or below which it routs.
    pub morale_breakpoint: Option<f32>,
    /// Seconds it rests or guards before it entrenches.
    pub entrenchment_time: Option<f32>,
    /// Whether it wanders on its own when it has nothing else to do, and
    /// how: [`crate::Rampage`].
    pub rampages: Option<bool>,
    pub rampage_wait_chance: Option<f32>,
    pub rampage_points_to_try: Option<u32>,
    pub rampage_direction: Option<[f32; 2]>,
    pub rampage_distance: Option<[f32; 2]>,
    pub rampage_max_detached_ratio: Option<f32>,
    pub rampage_aggressive: Option<bool>,
}

/// What a building does for its side.
#[derive(Debug, Clone, Deserialize)]
pub struct StructureComponent {
    /// The technologies its side has while it holds the building.
    #[serde(default)]
    pub technology_property: Vec<PropertyRef>,
    /// What the building gives others.
    #[serde(default)]
    pub support_property: Vec<PropertyRef>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConstructionComponent {
    /// Whether its owner can sell it.
    pub can_sell: Option<bool>,
    /// What it can be upgraded into.
    #[serde(default)]
    pub upgrade: Vec<Named>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BuilderComponent {
    #[serde(default)]
    pub build_actor: Vec<ActorRef>,
}

/// A block that names something by its `ids`, such as an upgrade.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Named {
    pub ids: Option<Id>,
}

/// A block that names a template by its `actor_ids`, such as one a
/// builder builds.
#[derive(Debug, Clone, Deserialize)]
pub struct ActorRef {
    pub actor_ids: Option<Id>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HqComponent {
    /// How many regiments it takes.
    pub max_attachments: Option<u32>,
}

/// What an object can recruit, which for a Corps HQ is what it commissions.
#[derive(Debug, Clone, Deserialize)]
pub struct RecruitComponent {
    #[serde(default)]
    pub recruit_actor: Vec<ActorRef>,
}

/// The technologies an object can research.
#[derive(Debug, Clone, Deserialize)]
pub struct ResearchComponent {
    #[serde(default)]
    pub research_item: Vec<ResearchItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResearchItem {
    pub property_ids: Option<Id>,
    /// Who gets the property: `GLOBAL`, `LOCAL` or `SUPPORT`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub research_time: Option<f32>,
    pub research_cost: Option<Resources>,
    /// Comma separated templates of the buildings its owner needs.
    pub required_structures: Option<String>,
    #[serde(default)]
    pub required_structures_any: bool,
    /// Comma separated properties the researcher or its side needs.
    pub required_properties: Option<String>,
    #[serde(default)]
    pub required_properties_any: bool,
}

/// Packing a building into a vehicle and unpacking it again.
#[derive(Debug, Clone, Deserialize)]
pub struct MobileDeploymentComponent {
    /// On a packed building, the template it unpacks into.
    pub unpack_to_actor_ids: Option<Id>,
    /// Where the vehicle stands from the building it packs from, and the
    /// way it faces there.
    pub packed_position_offset: Option<[f32; 2]>,
    pub packed_orientation: Option<[f32; 2]>,
    /// On a building, the share of its health at or below which it can't
    /// pack, and the seconds packing and unpacking take.
    pub pack_health_min: Option<f32>,
    pub packing_length: Option<f32>,
    pub unpacking_length: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EconomyComponent {
    pub cost: Option<Resources>,
    /// What it takes to keep, for as long as it's kept.
    pub upkeep: Option<Resources>,
    /// What it earns its owner, per minute.
    pub production: Option<Resources>,
    /// Whether it earns nothing while out of supply.
    pub supply_required: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SupplyComponent {
    pub supply_range: Option<f32>,
    /// Whether it has to be supplied itself to supply others.
    pub is_relay: Option<bool>,
    /// Seconds a relay keeps going once cut off.
    pub stockpile_max: Option<f32>,
}

/// Amounts of resources, as costs, upkeeps and production give them: one
/// field per resource, named by its id.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct Resources(BTreeMap<Id, Amount>);

impl Resources {
    /// Each resource given, by id.
    pub fn amounts(&self) -> impl Iterator<Item = (&Id, f32)> {
        (self.0.iter()).filter_map(|(k, v)| Some((k, v.0?)))
    }
}

/// A field of [`Resources`]: none where it isn't a number, which is passed
/// over as any field nothing reads is, rather than failing the block.
#[derive(Debug, Clone, Copy, Default)]
struct Amount(Option<f32>);

impl<'de> Deserialize<'de> for Amount {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Amount(f32::deserialize(d).ok()))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ElementComponent {
    /// What it adds to its organization's maximum morale.
    pub morale_value: Option<f32>,
    /// Health it gets back a second in supply, as a share of its own;
    /// recruiting one alone takes its inverse in seconds.
    pub resupply_rate: Option<f32>,
    /// Comma separated templates of the buildings its owner needs to
    /// recruit it, read into a [`Requires`](crate::Requires).
    pub required_structures: Option<String>,
    /// Comma separated properties the recruiter, or for a technology its
    /// side, needs to recruit it.
    pub required_properties: Option<String>,
    /// For a hero, whether a side may be given it at random.
    pub random_hero: Option<bool>,
    /// What it gives its organization as it joins.
    #[serde(default)]
    pub support_property: Vec<PropertyRef>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DenizenComponent {
    pub deployment_info: Option<DeploymentInfo>,
    #[serde(rename = "guard_range")]
    pub given_guard_range: Option<f32>,
    #[serde(rename = "guard_operational_range")]
    pub given_guard_operational_range: Option<f32>,
    /// The places in its stock, a block for each kind.
    #[serde(default)]
    pub inventory: Vec<Inventory>,
    /// Which of its stock go out together, for which jobs.
    #[serde(default)]
    pub denizen_group: Vec<DenizenGroup>,
    /// Where its aircraft take off and land.
    pub runway: Option<Runway>,
    /// What sending out an air attack costs.
    pub air_attack_cost: Option<Resources>,
    /// What sending out air recon costs.
    pub air_recon_cost: Option<Resources>,
}

/// What makes a thing a team command's flare.
#[derive(Debug, Clone, Deserialize)]
pub struct FlareComponent {
    /// The order it asks for, e.g. `kill`.
    pub command: Option<Id>,
    pub default_duration: Option<f32>,
    /// Where it's drawn from the thing it's on.
    pub actor_offset: Option<[f32; 3]>,
    /// Its colour when it's for all allies.
    pub all_ally_color: Option<[f32; 3]>,
    pub target_actor: Option<bool>,
    pub target_location: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Inventory {
    pub actor_ids: Option<Id>,
    #[serde(default)]
    pub count: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DenizenGroup {
    /// Comma separated templates of its members.
    pub actor_ids: Option<String>,
    /// The fewest and most that go out.
    pub size: Option<[f32; 2]>,
    /// `+` separated jobs, such as `AIR_OFFENSIVE`.
    pub behavior: Option<String>,
    /// Where each member flies from the first.
    #[serde(default)]
    pub formation_positions: Vec<GroupPosition>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GroupPosition {
    pub offset: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Runway {
    /// Where it starts from its building's root node, in the building's
    /// axes, and the way it runs.
    pub offset: Option<[f32; 3]>,
    pub orientation: Option<[f32; 2]>,
    #[serde(rename = "length")]
    pub given_length: Option<f32>,
    /// Where its aircraft wait, the way they face there, and how far they
    /// taxi straight out from there.
    pub hangar_offset: Option<[f32; 3]>,
    pub hangar_orientation: Option<[f32; 2]>,
    #[serde(rename = "hangar_length")]
    pub given_hangar_length: Option<f32>,
    /// Seconds between aircraft taking off.
    #[serde(rename = "delay")]
    pub given_delay: Option<f32>,
    /// Whether its aircraft land along a way of their own, as on a
    /// carrier, given by the `landing_` fields as the take-off's are.
    pub has_landing_runway: Option<bool>,
    pub landing_offset: Option<[f32; 3]>,
    pub landing_orientation: Option<[f32; 2]>,
    #[serde(rename = "landing_length")]
    pub given_landing_length: Option<f32>,
    pub landing_hangar_offset: Option<[f32; 3]>,
    pub landing_hangar_orientation: Option<[f32; 2]>,
    #[serde(rename = "landing_hangar_length")]
    pub given_landing_hangar_length: Option<f32>,
}

// The denizen schema's defaults, as [`Terrain::anim_fps`] says.

impl DenizenComponent {
    pub fn guard_range(&self) -> f32 {
        self.given_guard_range.unwrap_or(10.0)
    }

    pub fn guard_operational_range(&self) -> f32 {
        self.given_guard_operational_range.unwrap_or(0.0)
    }
}

impl Runway {
    pub fn length(&self) -> f32 {
        self.given_length.unwrap_or(4.0)
    }

    pub fn hangar_length(&self) -> f32 {
        self.given_hangar_length.unwrap_or(0.0)
    }

    pub fn delay(&self) -> f32 {
        self.given_delay.unwrap_or(0.5)
    }

    pub fn landing_length(&self) -> f32 {
        self.given_landing_length.unwrap_or(0.0)
    }

    pub fn landing_hangar_length(&self) -> f32 {
        self.given_landing_hangar_length.unwrap_or(0.0)
    }
}

/// What makes a thing a settlement: the invisible thing that groups a
/// Kohan II centre building with the rest of its town.
#[derive(Debug, Clone, Deserialize)]
pub struct SettlementComponent {
    pub levels: Option<SettlementLevels>,
    /// The structures it can build besides its centres.
    pub available_structures: Option<AvailableStructures>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AvailableStructures {
    #[serde(default)]
    pub structure: Vec<AvailableStructure>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AvailableStructure {
    pub structure_ids: Option<Id>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SettlementLevels {
    /// From the first, a village, up.
    #[serde(default)]
    pub level: Vec<SettlementLevel>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SettlementLevel {
    /// The centre building of a settlement at this level.
    pub settlement_center_ids: Option<Id>,
}

/// How far a thing sees, in world units.
#[derive(Debug, Clone, Deserialize)]
pub struct DetectionComponent {
    pub detection_range: Option<f32>,
    /// How far round it its enemies see while they fight it.
    pub remote_detection_range: Option<f32>,
}

/// Where what an object recruits appears, from its root node: x across its
/// facing and y along it. Declared in `Templates/template_deployment.tgi`.
#[derive(Debug, Clone, Deserialize)]
pub struct DeploymentInfo {
    pub creation_offset: Option<[f32; 2]>,
    /// Where it then moves to, in a straight line.
    pub deployment_offset: Option<[f32; 2]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrganizationSlot {
    /// The template of the slot's members; none for a slot left empty.
    pub element_ids: Option<Id>,
}

/// The properties an object has.
#[derive(Debug, Clone, Deserialize)]
pub struct PropertiesComponent {
    /// References to shared [`Property`]s.
    #[serde(default)]
    pub property: Vec<PropertyRef>,
    /// Properties of this template's own.
    #[serde(default)]
    pub intrinsic_property: Vec<Property>,
}

/// A state a thing can be in, such as resting or entrenched.
#[derive(Debug, Clone, Deserialize)]
pub struct ActorState {
    pub ids: Option<Id>,
    /// A `#` key into the localized strings.
    pub name: Option<String>,
    /// Whether a regiment doing this for long enough entrenches.
    pub entrenchable: Option<bool>,
    /// Whether a regiment doing this regains morale.
    pub morale_replenish: Option<bool>,
    /// Whether a regiment leaves its group to do this.
    pub remove_from_group: Option<bool>,
    /// Whether a regiment doing this takes on enemies that come near:
    /// `AGGRESSIVE`, `PASSIVE`, or as its formation has it.
    pub behavior_required: Option<String>,
    /// Whether a regiment doing this may resupply.
    pub resupply: Option<bool>,
    /// What sort of state it is, such as `busy`, for what a building in it
    /// offers.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// The formation a regiment doing this is in, such as `BROKEN` for
    /// none.
    pub formation_required: Option<String>,
    /// How much it weighs against the others a thing is in, for which
    /// one shows as what the thing is doing.
    pub priority: Option<i32>,
    /// The shared [`Property`]s it gives what's in it.
    #[serde(default)]
    pub property: Vec<PropertyRef>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PropertyRef {
    pub property_ids: Option<Id>,
}

/// The game's word for a range of some figure, such as a speed.
#[derive(Debug, Clone, Deserialize)]
pub struct Description {
    /// What the figure is, e.g. `SPEED`.
    pub category: Option<String>,
    /// A `#` key into the localized strings.
    pub description: Option<String>,
    /// The least it's the word for, and the least it isn't.
    pub range: Option<[f32; 2]>,
}

/// A property objects can have, shared at the top level or an object's own.
#[derive(Debug, Clone, Deserialize)]
pub struct Property {
    pub ids: Option<Id>,
    /// A `#` key into the localized strings.
    pub name: Option<String>,
    pub description: Option<String>,
    /// Whether a side can hold it, rather than only the objects that carry
    /// it.
    #[serde(default)]
    pub is_technology: bool,
    /// The icon it shows by beside what holds it, relative to the defining
    /// file; `%s` stands for the folder for the screen's size.
    pub icon: Option<String>,
    /// Its research button's icon, relative to the defining file.
    pub action_button_icon: Option<String>,
    /// Comma separated, the flags it gives its objects for abilities'
    /// `targets` to match.
    pub enabled_target_flags: Option<String>,
    /// Comma separated, the properties an object needs for a technology
    /// to be on it.
    pub required_properties: Option<String>,
    /// Whether a regiment holding it hands it to its members.
    #[serde(default = "yes")]
    pub pass_down_members: bool,
    /// Seconds it lasts, for one an ability gives.
    pub duration: Option<f32>,
    /// What immunities to an enchantment name it by.
    pub enchantment_type: Option<Id>,
    /// Added to each ability's combat value of the thing holding it.
    #[serde(default)]
    pub performer_cv_bias: f32,
    #[serde(default)]
    pub modifier: Vec<Modifier>,
    /// Run on each thing as it gains it.
    #[serde(default)]
    pub when_added: Vec<Fxc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Modifier {
    /// What it modifies, e.g. `RESIST_DAMAGE`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub damage_type: Option<Id>,
    /// What an `ADD` or `MULTIPLY` one changes, e.g. `SUPPLY_RANGE`.
    pub attribute: Option<String>,
    /// What a `FLAG` one sets, e.g. `SUPPLIED`.
    pub modifier_flag: Option<String>,
    pub amount: Option<f32>,
    /// For an `ENCHANTMENT_IMMUNITY` one, the type it keeps off; none for
    /// every type.
    pub enchantment_type: Option<Id>,
    /// For an `ABILITY_EFFECT` one, the kind of ability it adds to.
    pub ability_type: Option<String>,
    /// For an `ABILITY_EFFECT` one, what it adds.
    #[serde(default)]
    pub effect: Vec<Effect>,
    /// For a `RESOURCE_PRODUCTION` one, what it adds to the production of
    /// each thing it's on.
    pub production: Option<Resources>,
}

/// What an object can do to others.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct PerformerComponent {
    pub check_damage_resistance: bool,
    /// Added to the score of each of its abilities by how it rates.
    pub move_bonus: Option<f32>,
    pub use_bonus: Option<f32>,
    pub wait_bonus: Option<f32>,
    pub ability: Vec<Ability>,
    /// How high above its user an attack starts, unless it says.
    pub attack_height: Option<f32>,
    pub turret: Vec<Turret>,
    /// The most mana it holds, which its abilities' `mana_cost` is paid
    /// from.
    pub mana_max: Option<f32>,
    /// Added to each of its abilities' combat value.
    pub cv_bias: f32,
}

/// A part of an object that turns to aim its abilities. Left-out fields
/// take the `Turret` template's values.
#[derive(Debug, Clone, Deserialize)]
pub struct Turret {
    pub turret_ids: Option<Id>,
    /// Degrees a second.
    #[serde(default = "full_turn")]
    pub yaw_rotation_per_sec_degrees: f32,
    /// The whole sweep it turns within, centred on where it starts.
    #[serde(default = "full_turn")]
    pub yaw_rotation_range_degrees: f32,
    /// Where it points from its object's facing, counter-clockwise.
    #[serde(default)]
    pub yaw_start_degrees: f32,
    /// Seconds without turning to anything before it turns back.
    #[serde(default = "reset_time")]
    pub reset_time: f32,
    #[serde(default = "yes")]
    pub can_reset: bool,
    /// Where it stands on its object, as [`crate::Turret::offset`] reads it.
    pub offset: Option<[f32; 2]>,
}

fn full_turn() -> f32 {
    360.0
}

fn reset_time() -> f32 {
    10.0
}

/// What a building fires on its own, at whatever comes near.
#[derive(Debug, Clone, Deserialize)]
pub struct DefenderComponent {
    /// How near something must come for it to notice it.
    pub control_range: Option<f32>,
    #[serde(default)]
    pub ability: Vec<Ability>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Ability {
    /// The ids of the animation its user plays to use it.
    pub animation1: Option<String>,
    /// The ids of the animation its user idles with once it's used it.
    pub idle_animation: Option<String>,
    /// The bone of the turret that aims it, if it has one.
    pub turret_ids: Option<String>,
    /// Where its projectiles appear, from its user, forward along -y.
    pub spawn_position: Option<[f32; 3]>,
    /// The model point its projectiles are drawn leaving from.
    pub spawn_bone_ids: Option<Id>,
    /// Seconds after its animation before its user can act again.
    pub reload_time: Option<f32>,
    /// How its user scores it against others: `priority` times the
    /// weight for how it rates, plus the bonus for that.
    pub priority: Option<f32>,
    pub move_weight: Option<f32>,
    pub use_weight: Option<f32>,
    pub wait_weight: Option<f32>,
    pub move_bonus: Option<f32>,
    pub use_bonus: Option<f32>,
    pub wait_bonus: Option<f32>,
    /// Comma-separated properties its user must hold to have it.
    pub required_properties: Option<String>,
    /// The levels its user's organization must be within to have it; -1
    /// for no limit.
    pub required_experience_min: Option<i32>,
    pub required_experience_max: Option<i32>,
    pub ability_definition: Option<AbilityDefinition>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct AbilityDefinition {
    pub ids: Option<Id>,
    /// The definition template it's made from, which names it.
    #[serde(rename = "@template")]
    pub template: Option<Id>,
    /// `#` keys into the localized strings.
    pub name: Option<String>,
    pub description: Option<String>,
    /// From the archive root, `%s` standing for the screen width's folder.
    pub icon: Option<String>,
    pub flags: Vec<AbilityFlags>,
    /// E.g. `attack`.
    pub ability_type: Option<String>,
    pub range: Option<f32>,
    pub min_range: f32,
    /// The mana each use takes from its user.
    pub mana_cost: f32,
    /// Seconds between uses.
    pub recharge_time: f32,
    /// Radius of the area it hits, 0 for only its target.
    pub area: f32,
    /// Radius of the area a volley of it spreads over.
    pub volley_area: f32,
    /// The most an area hit lands on, 0 for all it reaches.
    pub max_targets: Option<u32>,
    /// Within this distance of the centre an area hit does full damage.
    pub attenuation_range_min: Option<f32>,
    /// The fraction of damage an area hit does at its edge.
    pub attenuation_factor_max: Option<f32>,
    /// Comma separated flags, each `+` to require it or `-` to rule it out.
    pub targets: Option<String>,
    /// The VFX that marks where it's aimed while it's being aimed.
    pub target_location_vfx: Option<Id>,
    pub effect: Vec<Effect>,
    /// The projectile template a shot fires.
    pub projectile_ids: Option<Id>,
    /// Run as a use starts, each time it's used, once for each target a use
    /// lands on, and as a use ends.
    pub when_start: Vec<Fxc>,
    pub when_do: Vec<Fxc>,
    pub when_do_per_target: Vec<Fxc>,
    pub when_end: Vec<Fxc>,
}

impl AbilityDefinition {
    /// Whether any of its `[Flags]` sets a flag.
    pub fn has(&self, of: impl Fn(&AbilityFlags) -> bool) -> bool {
        self.flags.iter().any(of)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Effect {
    /// What it does, e.g. `MAIN_DAMAGE`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub damage_type_ids: Option<Id>,
    pub amount: Option<f32>,
    /// The property it gives what it lands on, for a time.
    pub enchantment_property: Option<Property>,
    /// What it takes from its target's side.
    pub resources_amount: Option<Resources>,
    /// The template of what it puts on the map.
    pub object_ids: Option<Id>,
    /// `HEAL` or `REPAIR`, for a heal.
    pub heal_type: Option<String>,
    /// What it lands on, past the ability's own `targets`.
    pub targets: Option<String>,
    #[serde(default)]
    pub hide_from_tooltip: bool,
    /// Whether players command what a summon puts down.
    #[serde(default)]
    pub controllable: bool,
    /// For a summon held to one at a time, the flag whatever its side owns
    /// mustn't have.
    pub unique_target_flags: Option<Id>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct AbilityFlags {
    /// An order to bombard can use it.
    pub bombard: bool,
    /// It needn't wait for what it summoned to go before summoning again.
    pub summon_multiple: bool,
    pub summon_unique: bool,
    /// It's aimed only on the map's main land.
    pub primary_island_only: bool,
    /// It's left out of its user's combat value.
    pub ignore_for_cv: bool,
    pub vorpal: bool,
    pub spell: bool,
    /// Its area is round its user rather than where it lands.
    pub center_on_source: bool,
    /// It's aimed at a spot on the ground.
    pub target_location: bool,
    /// It enchants: it waits rather than give what its target holds.
    pub enchantment: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AircraftComponent {
    /// How far above the ground it flies.
    pub operational_height: Option<f32>,
    /// How far above the ground it sits when down.
    pub taxi_height: Option<f32>,
    /// How fast it moves on the ground.
    pub taxi_speed: Option<f32>,
    /// What it's drawn at, of its size, on the ground.
    pub taxi_scale: Option<f32>,
    /// How far it banks into its turns.
    pub bank_factor: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransportComponent {
    /// Seconds between the things it puts down.
    pub deployment_delay: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MoverComponent {
    /// World units a second.
    pub speed_max: Option<f32>,
    /// World units a second gained each second; 0 to reach top speed at
    /// once.
    pub acceleration: Option<f32>,
    /// The radius of the circle it drives round when turning, for turn
    /// types other than `INSTANT`.
    pub turn_radius: Option<f32>,
    /// `INSTANT`, `IN_PLACE` or `WHILE_MOVING`, in any case.
    pub turn_type: Option<String>,
    /// The template of the trailer it tows.
    pub trailer_actor: Option<Id>,
    /// Where it's coupled to what tows it or what it tows.
    pub trailer_hitch: Option<TrailerHitch>,
    #[serde(default)]
    pub when_start_moving: Vec<Fxc>,
    #[serde(default)]
    pub when_stop_moving: Vec<Fxc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TrailerHitch {
    /// From the object's middle: x to its right, y ahead and z up.
    pub node_offset: Option<[f32; 3]>,
}

/// How a unit's model is animated.
#[derive(Debug, Clone, Deserialize)]
pub struct CharacterComponent {
    #[serde(default)]
    pub animation: Vec<Animation>,
    /// The animations it plays in each of its looks that has its own.
    #[serde(default)]
    pub aspect_animation_set: Vec<AspectAnimationSet>,
}

/// The animations a character plays in one of its looks.
#[derive(Debug, Clone, Deserialize)]
pub struct AspectAnimationSet {
    /// The `[Aspect]` they're for.
    pub aspect_ids: Option<String>,
    #[serde(default)]
    pub animation: Vec<Animation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Animation {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub ids: Option<String>,
    /// The `.kf` file, with `%s`s for the view's resource prefix and the ids.
    pub kf: Option<String>,
    pub length: Option<f32>,
    /// The share of its length its key point is at.
    pub key_ratio: Option<f32>,
    /// For moving animations, how far one play carries the unit.
    pub walk_distance: Option<f32>,
    /// For deaths, the [`DamageType::damage_filter`] of the last hit it
    /// plays after, -1 for any, and the least damage that hit did.
    pub damage_filter: Option<i32>,
    pub damage_threshold: Option<f32>,
    /// For deaths, how likely it is beside others that fit as well.
    pub weight: Option<f32>,
}

/// A type target filters name, from `Game/target_types*.tgi`.
#[derive(Debug, Clone, Deserialize)]
pub struct TargetType {
    pub ids: Option<Id>,
    pub name: Option<String>,
}

/// A kind of damage, from `Game/damage_types.tgi`.
#[derive(Debug, Clone, Deserialize)]
pub struct DamageType {
    pub ids: Option<Id>,
    /// The number death animations pick it out by.
    pub damage_filter: Option<i32>,
    /// What its damage numbers are drawn in.
    pub color: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Flags {
    #[serde(default)]
    pub invisible: bool,
    /// It counts as `invulnerable` to target filters.
    pub invulnerable: Option<bool>,
    /// An area attack can hit it.
    pub targetable: Option<bool>,
    pub tributable: Option<bool>,
    /// It can belong to a side; one that can't belongs to nobody, whoever
    /// placed or made it.
    pub ownable: Option<bool>,
    pub blocking: Option<bool>,
    /// Its model tilts to follow the ground under its soft shape.
    pub conform_to_terrain: Option<bool>,
    /// It floats on water rather than standing on the bed under it.
    pub water_based: Option<bool>,
    /// It keeps its own height rather than standing on the ground.
    pub flying: Option<bool>,
    /// It stands on the half-tile grid.
    pub tile_locked: Option<bool>,
    /// A static blocking thing levels the ground under it as it arrives.
    pub flatten_terrain: Option<bool>,
    /// It faces the default way when it's built, however it was aimed.
    pub axis_locked: Option<bool>,
    /// A random map turns it a random way.
    pub random_orientation: Option<bool>,
    /// Nothing gets in its way.
    pub ethereal: Option<bool>,
    /// Every side has it explored from the start, when the match's fog
    /// starts explored.
    pub revealed: Option<bool>,
    /// The minimap can mark it.
    pub radar: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Size {
    pub scale_min: Option<f32>,
    pub scale_max: Option<f32>,
    /// `CIRCLE`, `SQUARE`, `RECT` or `POINT`, sized by the fields below.
    pub blocking_shape: Option<String>,
    pub blocking_radius: Option<f32>,
    /// The outline it occupies the ground with, sized by the fields of the
    /// blocking shape but for a circle's `soft_radius`; `null` for the
    /// blocking shape's kind.
    pub soft_shape: Option<String>,
    pub soft_radius: Option<f32>,
    /// The outline weapons' ranges run to, sized by the `target_` fields;
    /// `null` for the soft shape itself.
    pub target_shape: Option<String>,
    pub target_radius: Option<f32>,
    pub target_square_size: Option<f32>,
    pub target_rect_width: Option<f32>,
    pub target_rect_height: Option<f32>,
    pub square_size: Option<f32>,
    pub rect_width: Option<f32>,
    pub rect_height: Option<f32>,
    /// How tall it stands.
    pub height: Option<f32>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct View {
    /// Substituted for `%s` in model paths.
    pub resource_prefix: Option<String>,
    pub aspect: Vec<Aspect>,
    pub aspect_normal: Vec<Aspect>,
    pub aspects_as_variations: bool,
    pub texture_search_path: Vec<TextureSearchPath>,
    /// The image on the button that commissions or recruits it.
    pub icon: Option<String>,
    /// The image on an organization's banner.
    pub banner_icon: Option<String>,
    /// The [`Banner`] its organizations fly.
    pub banner_ids: Option<Id>,
    /// Whether they fly their side's faction's banner instead, where the
    /// faction names one.
    pub use_faction_banner: Option<bool>,
    /// The image marking it on the minimap, white to take its owner's
    /// colour, drawn square to the map's sides.
    pub minimap_icon: Option<String>,
    /// What its mark's rank on the minimap starts from, where it has no
    /// `minimap_icon`.
    pub radar_factor: Option<u32>,
    /// The [`Vfx`] marking it while it's selected, and while the pointer's
    /// on it.
    pub selected_vfx: Option<Id>,
    pub focused_vfx: Option<Id>,
    /// The portrait template the object display shows for it.
    pub portrait_ids: Option<Id>,
    /// How many times its idle animation plays between fidgets, at least
    /// and at most.
    pub idle_loops_min: Option<u32>,
    pub idle_loops_max: Option<u32>,
    pub when_selected: Vec<Fxc>,
    /// Given an order, or an order to attack.
    pub when_commanded: Vec<Fxc>,
    pub when_commanded_aggressive: Vec<Fxc>,
    pub when_created: Vec<Fxc>,
    pub when_destroyed: Vec<Fxc>,
    /// When a building is finished.
    pub when_constructed: Vec<Fxc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Aspect {
    /// E.g. `aspect_unpacking`, for the state it's shown in.
    pub ids: Option<Id>,
    pub model: Option<String>,
    /// How far across and along the ground it reaches; zeros to have that
    /// measured from the model.
    pub ground_size: Option<[f32; 2]>,
    /// How likely it is to be the one shown, among an object's aspects
    /// that are its variations.
    pub weight: Option<f32>,
    #[serde(default)]
    pub texture_rename: Vec<TextureRename>,
    #[serde(default)]
    pub animation: Vec<ObjectAnimation>,
}

/// An animation of an aspect's model, as opposed to a unit's
/// [`Animation`]s. Declared in `Templates/template_animation.tgi`.
#[derive(Debug, Clone, Deserialize)]
pub struct ObjectAnimation {
    pub ids: Option<String>,
    /// E.g. `RANDOM`, which plays every `start_min` to `start_max`
    /// seconds, or `SELECTED`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// Its `.kf` file, with `%s` for the view's resource prefix and then
    /// its ids.
    pub kf: Option<String>,
    /// Seconds one play takes.
    pub length: Option<f32>,
    pub start_min: Option<f32>,
    pub start_max: Option<f32>,
    /// Played as it starts.
    #[serde(default)]
    pub play_sfx: Vec<PlaySfx>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaySfx {
    pub sfx_ids: Option<Id>,
    #[serde(default)]
    pub looping: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TextureSearchPath {
    pub path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TextureRename {
    pub substring_from: Option<String>,
    pub substring_to: Option<String>,
}

/// How an organization's members are arranged.
#[derive(Debug, Clone, Deserialize)]
pub struct OrganizationLayout {
    pub ids: Option<Id>,
    /// The first formation's when not set.
    pub default_formation_ids: Option<Id>,
    /// The one it fights in once engaged.
    pub combat_formation_ids: Option<Id>,
    /// The one it retreats in; the last organized one when not set.
    pub retreat_formation_ids: Option<Id>,
    /// Held while it has no formation.
    pub broken_property: Option<Property>,
    #[serde(default)]
    pub slot: Vec<LayoutSlot>,
    #[serde(default)]
    pub formation: Vec<LayoutFormation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayoutSlot {
    /// The property a member needs to fill it.
    pub property_ids: Option<String>,
    #[serde(default)]
    pub primary: bool,
    /// Whether its members stand for the organization, as in the picture
    /// of a control group holding it.
    #[serde(default)]
    pub locked: bool,
    /// How many times the slot repeats.
    pub number: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayoutFormation {
    pub formation_ids: Option<Id>,
    #[serde(default)]
    pub position: Vec<FormationPosition>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FormationPosition {
    /// The property of the slots that take it.
    pub property_ids: Option<String>,
    /// From the primary slot's position, with 0,1 straight ahead.
    pub offset: Option<[f32; 2]>,
}

/// A renamed id, which maps made before the rename still use.
#[derive(Debug, Clone, Deserialize)]
pub struct Translate {
    /// The kind of block renamed, e.g. `Thing`.
    pub node: Option<String>,
    pub ids_old: Option<Id>,
    pub ids_new: Option<Id>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransitionSet {
    /// Start of the mask file names, relative to the transition set's file.
    pub path_prefix: Option<String>,
}

/// A lighting preset the player can pick, with the colours a map's sun takes.
#[derive(Debug, Clone, Deserialize)]
pub struct Sun {
    pub ids: Option<Id>,
    pub diffuse: [f32; 3],
    pub ambient: [f32; 3],
    pub specular: [f32; 3],
}

/// A banner an organization flies.
#[derive(Debug, Clone, Deserialize)]
pub struct Banner {
    pub ids: Option<Id>,
    /// Substituted for `%s` in its images' paths, which are under the
    /// banners' folder.
    pub resource_prefix: Option<String>,
    /// Its model, the same way, by default `%sBanner.nif`.
    pub model: Option<String>,
    #[serde(default)]
    pub plane: Vec<BannerPlane>,
}

/// One of a banner's planes, drawn with decals.
#[derive(Debug, Clone, Deserialize)]
pub struct BannerPlane {
    /// When it shows, as a decal's `function`.
    pub function: Option<String>,
    /// The model's shape it is.
    pub name: Option<String>,
    #[serde(default)]
    pub decal: Vec<BannerDecal>,
}

/// An image a banner's plane shows.
#[derive(Debug, Clone, Deserialize)]
pub struct BannerDecal {
    /// When it shows: `NONE` for always, otherwise by the organization's
    /// state.
    pub function: Option<String>,
    #[serde(default)]
    pub texture: Vec<BannerTexture>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BannerTexture {
    pub texture: Option<String>,
}

/// A nation players can play.
#[derive(Debug, Clone, Deserialize)]
pub struct Nation {
    pub ids: Option<Id>,
    pub name: Option<String>,
    /// The group of the templates it fields.
    pub placement_group_ids: Option<Id>,
    /// What its divisions wear on their banners, each division one.
    #[serde(default)]
    pub badge: Vec<Badge>,
    #[serde(default)]
    pub placeholder: Vec<Placeholder>,
    /// The ids of the factions that lead it, comma-separated.
    pub factions: Option<String>,
    /// The lobby's image of its flag.
    pub flag_icon: Option<String>,
    /// The music its player hears in a match.
    pub game_music: Option<Id>,
    /// Where its interface's skin is, comma-separated.
    pub depot_name: Option<String>,
    /// False for one the lobby doesn't offer.
    pub selectable: Option<bool>,
    /// The pictures its player's loading screen shows, beside the nations.
    pub loading_texture_left: Option<String>,
    pub loading_texture_right: Option<String>,
}

/// A nation's emblem, as this project's own interface draws it.
#[derive(Debug, Clone, Deserialize)]
pub struct Emblem {
    pub nation_ids: Option<Id>,
    /// Its image, beside the file unless it starts with `/`.
    pub texture: Option<String>,
}

/// A resource's icon, as this project's own interface draws the resource
/// in place of its glyph.
#[derive(Debug, Clone, Deserialize)]
pub struct ResourceIcon {
    pub resource_ids: Option<Id>,
    /// Its image, beside the file unless it starts with `/`.
    pub texture: Option<String>,
}

/// The icon this project's own interface draws in front of a kind of
/// message's lines, in place of the kind's own.
#[derive(Debug, Clone, Deserialize)]
pub struct MessageTypeIcon {
    pub message_type_ids: Option<Id>,
    /// Its image, beside the file unless it starts with `/`.
    pub texture: Option<String>,
}

/// A kind of message whose lines never show in the log on screen.
#[derive(Debug, Clone, Deserialize)]
pub struct MessageTypeOffScreen {
    pub message_type_ids: Option<Id>,
}

/// An image this project's own interface draws in place of one the game's
/// data names, such as a weapon's icon, or in place of one property's icon
/// where its image can't say which, such as one several properties share.
#[derive(Debug, Clone, Deserialize)]
pub struct IconStandIn {
    /// The game's image, from the archive root.
    pub image: Option<String>,
    /// The property whose icon it stands in for, whatever its image.
    pub property: Option<String>,
    /// Its image, beside the file unless it starts with `/`.
    pub texture: Option<String>,
}

/// How this project's own interface looks for a game. Colours are sRGB,
/// each part from 0 to 1.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ModernInterface {
    /// What the game is called on its window, and on the main menu
    /// without a logo.
    pub title: Option<String>,
    /// The image crowning the main menu, beside the file unless it starts
    /// with `/`.
    pub logo: Option<String>,
    /// What every surface is shaded from.
    pub tint: Option<[f32; 3]>,
    /// What surfaces are lit toward, and the colour of plain text.
    pub light: Option<[f32; 3]>,
    /// What stands out from the surfaces.
    pub accent: Option<[f32; 3]>,
    /// The map the main menu stands over.
    pub backdrop_map: Option<String>,
    /// Where on it the menu's camera looks, in map units.
    pub backdrop_focus: Option<[f32; 2]>,
    /// The template of the troops that march across it, over and over.
    pub backdrop_troops: Option<String>,
    /// The template of the plane that now and then flies over it.
    pub backdrop_plane: Option<String>,
    /// The template of a regiment that marches across it, further off, in
    /// formation.
    pub backdrop_regiment: Option<String>,
}

/// A bonus or penalty the lobby can give a side the computer plays.
#[derive(Debug, Clone, Deserialize)]
pub struct Handicap {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub description: Option<String>,
    /// The technology the side starts with, or `null`.
    pub property_ids: Option<Id>,
    /// Added to what the side starts with.
    pub extra_resources: Option<Resources>,
}

/// A faction a side can be led by.
#[derive(Debug, Clone, Deserialize)]
pub struct Faction {
    pub ids: Option<Id>,
    pub name: Option<String>,
    /// What the lobby calls them.
    pub staging_name: Option<String>,
    /// False for factions only scenarios use.
    pub public: Option<bool>,
    /// The portrait template the object display shows for their side's
    /// HQs.
    pub portrait_ids: Option<Id>,
    #[serde(default)]
    pub ability: Vec<FactionAbility>,
    /// The most experience their side can hold; negative for no ceiling.
    pub experience_max: Option<f32>,
    /// The [`Banner`] their side's organizations fly, where their
    /// templates say to.
    pub banner_ids: Option<Id>,
    /// The group of the templates that are theirs, e.g.
    /// `group_faction_ceyah`.
    pub placement_group_ids: Option<Id>,
}

/// A computer player's profile: how it plays, and whose side.
#[derive(Debug, Clone, Deserialize)]
pub struct Sai {
    pub ids: Option<Id>,
    /// What the computer player is called, or the key of the string that
    /// says.
    pub name: Option<String>,
    /// False for profiles only scenarios use.
    pub public: Option<bool>,
    /// How hard it plays, e.g. `sai_difficulty_level_HARD`.
    pub difficulty_level: Option<Id>,
    /// The nations it plays as, by id.
    #[serde(default)]
    pub nation: Vec<Named>,
    /// The factions it plays as, by id.
    #[serde(default)]
    pub faction: Vec<Named>,
}

/// A special operation a faction gives their side.
#[derive(Debug, Clone, Deserialize)]
pub struct FactionAbility {
    pub ability_ids: Option<Id>,
    /// The side's experience using it takes.
    pub cost_faction_experience: Option<f32>,
}

/// A kind of thing an effect's `targets` can name, e.g. `building`.
#[derive(Debug, Clone, Deserialize)]
pub struct ThingCategory {
    pub ids: Option<Id>,
    /// A `#` key into the localized strings.
    pub name: Option<String>,
}

/// A template of the nation's that a map's placeholder stands for, such as
/// its Corps HQ.
#[derive(Debug, Clone, Deserialize)]
pub struct Placeholder {
    pub placeholder_ids: Option<Id>,
    pub thing_ids: Option<Id>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Badge {
    /// Its image, relative to `Nations/`.
    pub badge_texture: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KingdomColor {
    pub ids: Option<Id>,
    pub color: [f32; 3],
}

/// How the minimap marks things: colours, static for buildings and mobile
/// for units, by how their owner stands toward the player; sizes; and what
/// each kind of thing multiplies its mark's rank by.
#[derive(Debug, Clone, Deserialize)]
pub struct Minimap {
    /// The pictures marking where the selected unit is headed and the
    /// selected building's rally point, relative to the file's folder.
    pub waypoint_icon: Option<String>,
    pub rallypoint_icon: Option<String>,
    pub min_icon_radius: Option<f32>,
    pub object_point_size: Option<u32>,
    pub priority_multiplier_selected: Option<u32>,
    pub priority_multiplier_icon: Option<u32>,
    pub priority_multiplier_enemy: Option<u32>,
    pub priority_multiplier_owned: Option<u32>,
    pub priority_multiplier_friendly: Option<u32>,
    pub priority_multiplier_static: Option<u32>,
    pub color_object_border: [f32; 3],
    pub color_owned_static: [f32; 3],
    pub color_owned_mobile: [f32; 3],
    pub color_allied_static: [f32; 3],
    pub color_allied_mobile: [f32; 3],
    pub color_enemy_static: [f32; 3],
    pub color_enemy_mobile: [f32; 3],
    pub color_neutral_static: [f32; 3],
    pub color_neutral_mobile: [f32; 3],
    /// What the player's own things blink in while they're being fought,
    /// and while they're out of the supply they need.
    pub color_under_siege: Option<[f32; 3]>,
    pub color_requires_supply: Option<[f32; 3]>,
    /// What the player's own selected things are marked in.
    pub color_owned_selected: Option<[f32; 3]>,
}

/// An order the player can give what they've selected, shown as a button.
#[derive(Debug, Clone, Deserialize)]
pub struct ActorCommand {
    pub ids: Option<Id>,
    /// A `#` key into the localized strings.
    pub name: Option<String>,
    /// `#` keys into the localized strings: what it does, and why it
    /// can't be given when it can't.
    pub tooltip: Option<String>,
    pub description_disabled: Option<String>,
    pub icon: Option<String>,
    /// Which of the action buttons it takes, numbered across then down;
    /// negative for none.
    pub preferred_position: Option<i32>,
    /// Whether, its button taken, it takes the last free one rather than
    /// the first.
    #[serde(default)]
    pub high_importance: bool,
    /// The cursor shown while the order waits for a place or target.
    pub cursor_ids: Option<Id>,
    /// The cursor shown instead over a place or target it can't be given.
    pub cursor_invalid_ids: Option<Id>,
    /// The [`Vfx`] marking where the order was given.
    pub command_vfx_ids_location: Option<Id>,
    /// The effect marking the target of an order it gives, while the
    /// regiment ordered is selected.
    pub command_vfx_ids_actor: Option<Id>,
    /// Whether each of a group keeps its place relative to the rest, rather
    /// than all going to the one place; true unless set.
    pub apply_group_offset: Option<bool>,
    /// Whether it's offered only with one thing selected.
    #[serde(default)]
    pub non_group_command: bool,
    /// Whether a right click on a thing, or on a place, may give it.
    #[serde(default)]
    pub can_hot_command_actor: bool,
    #[serde(default)]
    pub can_hot_command_location: bool,
}

/// A mouse cursor, drawn from numbered frames that loop.
#[derive(Debug, Clone, Deserialize)]
pub struct Cursor {
    pub ids: Option<Id>,
    pub loop_length_ms: Option<f32>,
    /// The pixel that points, from the top left.
    pub hotspot_offset: Option<[f32; 2]>,
    /// Relative to its file's folder, with `%d` for the frame number.
    pub frame_filename: Option<String>,
}

/// A character quoted text names by id.
#[derive(Debug, Clone, Deserialize)]
pub struct Glyph {
    pub ids: Option<Id>,
    /// The character's code.
    pub index: Option<u32>,
    /// What the font's image of it is called, e.g. `Rank1`.
    pub display_name: Option<String>,
}

/// The game's tuning settings.
#[derive(Debug, Clone, Deserialize)]
pub struct SVars {
    /// The lowest and highest the ground can be.
    pub elevation_min: Option<f32>,
    pub elevation_max: Option<f32>,
    /// The height flat ground starts at.
    pub elevation_default: Option<f32>,
    /// A map tile's side as a power of two of a metre.
    pub map_g_tile_resolution_bits: Option<u32>,
    /// What random maps fall back on: how often to try again, the most of
    /// a map water and mountains may cover, and how markers are spread.
    pub rmg_num_retries: Option<u32>,
    /// A new map's sun, before anything lights it otherwise.
    pub sun_direction: Option<[f32; 3]>,
    pub sun_dimmer: Option<f32>,
    pub sun_diffuse: Option<[f32; 3]>,
    pub sun_ambient: Option<[f32; 3]>,
    pub sun_specular: Option<[f32; 3]>,
    pub rmg_num_placement_retries: Option<u32>,
    pub rmc_max_percent_water: Option<f32>,
    pub rmc_max_percent_mountain: Option<f32>,
    pub rmg_balance_max_num_iterations: Option<u32>,
    pub rmg_balance_max_num_worse_scores: Option<u32>,
    pub rmg_balance_marker_nudge_step: Option<f32>,
    pub rmg_balance_marker_nudge_step_delta: Option<f32>,
    pub rmg_balance_num_objects_in_small_group: Option<f32>,
    #[serde(rename = "RMGBalanceSerachMapPercent")]
    pub rmg_balance_search_map_percent: Option<f32>,
    #[serde(rename = "TAIUseRegionPathPlanner")]
    pub use_region_path_planner: Option<bool>,
    /// How the map is cut into areas: see [`AreaRules`](crate::AreaRules).
    pub static_map_starting_square_size: Option<u32>,
    pub static_map_fast_square_reduction_mult: Option<u32>,
    pub static_map_fast_square_reduction_div: Option<u32>,
    pub static_map_use_fast_square_reduction: Option<bool>,
    pub static_map_max_rectangle_width: Option<f32>,
    pub static_map_base_map_width: Option<f32>,
    pub static_map_max_rectangle_width_exp: Option<f32>,
    pub static_map_min_region_size: Option<u32>,
    pub static_map_min_region_width: Option<u32>,
    pub static_map_max_region_size_for_expansion: Option<u32>,
    pub static_map_bottleneck_detection_depth: Option<u32>,
    /// How near the end of a leg a unit taking it up has to be to pass it.
    #[serde(rename = "TAIReachedDestinationThreshold")]
    pub reached_destination_threshold: Option<f32>,
    /// The experience a side with a faction gains each second.
    pub experience_faction_gain_periodic: Option<f32>,
    pub building_padding_meters: Option<f32>,
    /// What a short-range route round what's near a unit keeps to: the
    /// fewest seconds between a unit's, the most cells looked at, and how
    /// many steps out moving units count and steps are swept.
    pub low_pathing_wait_minimum: Option<f32>,
    pub low_pathing_examined_max: Option<u32>,
    pub low_pathing_ignore_moving_depth: Option<u32>,
    pub low_pathing_accuracy_depth: Option<u32>,
    /// The steepest ground is eased to round what levels it, in metres up
    /// per metre across.
    pub elevation_slope_max: Option<f32>,
    /// Seconds a site or upgrade's health changing keeps it at work.
    pub active_construction_timeout: Option<f32>,
    /// Whether a side's objectives are kept in order of their text.
    pub sort_objectives: Option<bool>,
    /// The fastest a scripted scene plays, as a power of two of normal.
    pub game_speed_film_max: Option<f32>,
    /// The share of a region a side has to see for computer players to
    /// count it as just explored.
    #[serde(rename = "ResetWhiteFogTimerPecent")]
    pub reset_white_fog_timer_percent: Option<f32>,
    /// Whether computer players send air attacks.
    pub use_air_attacks: Option<bool>,
    /// Whether a computer player stops once its side has lost.
    pub disable_sai_when_game_lost: Option<bool>,
    /// Whether the sides of a team win and lose together.
    pub team_victory: Option<bool>,
    /// Whether a single-player match takes cheats.
    pub allow_cheats: Option<bool>,
    /// How far up its target a projectile flying straight aims.
    pub projectile_target_height_ratio: Option<f32>,
    /// Metres between the centres of characters in a row of damage
    /// numbers.
    pub simultaneous_damage_number_offset: Option<f32>,
    /// How far up its target a lobbed or dropped projectile aims.
    pub projectile_arcing_target_height_ratio: Option<f32>,
    /// The most a resource that limits another provides, in total.
    pub economy_limited_resource_max: Option<f32>,
    /// The most a stockpile holds.
    pub economy_stockpile_resource_max: Option<f32>,
    /// How fast what falls gains speed; negative, for downwards.
    pub gravity: Option<f32>,
    /// How much of its speed times gravity an aircraft shot down gains in
    /// sinking speed each second.
    pub plane_fall_gravity_tweak: Option<f32>,
    /// The share of its cost a building sells for.
    pub sell_factor: Option<f32>,
    /// Whether a building under siege can be sold.
    pub allow_sell_under_siege: Option<bool>,
    /// Whether things outside regiments wear away out of supply: see
    /// [`BodyComponent::unit_shortfall_damage_rate`].
    pub unit_supply_enabled: Option<bool>,
    /// Whether a provider under siege goes on giving supply.
    pub supply_provide_under_siege: Option<bool>,
    /// What attaching a regiment to an HQ costs, as a share of its
    /// recruit cost.
    #[serde(rename = "HQAttachCostPercentage")]
    pub hq_attach_cost_percentage: Option<f32>,
    /// What stockpiles start at on new and random maps.
    pub resource_stockpile_default: Option<f32>,
    /// Seconds a connected relay's stockpile gains each second.
    pub supply_stockpile_recharge_rate: Option<f32>,
    /// How much nearer the intruder a guard is already after counts.
    pub guard_old_target_bias: Option<f32>,
    pub max_flares_per_kingdom: Option<u32>,
    /// What the Give and Request Resources box's buttons step its amount by.
    pub team_command_transfer_resource_increment_value: Option<u32>,
    /// What [`crate::ExploreRules`] are read from.
    pub explore_num_actor_locations: Option<u32>,
    pub explore_num_waypoint_locations: Option<u32>,
    pub explore_actor_radius_min: Option<f32>,
    pub explore_actor_radius_max: Option<f32>,
    pub explore_waypoint_tiles_into_fog: Option<u32>,
    pub explore_actor_base_value: Option<f32>,
    pub explore_waypoint_base_value: Option<f32>,
    pub explore_distance_multiplier: Option<f32>,
    pub explore_dot_product_multiplier: Option<f32>,
    pub explore_finish_area_bonus: Option<f32>,
    pub explore_fuzzy_factor: Option<f32>,
    pub explore_inertia_close_enough: Option<f32>,
    pub game_ticks_per_game_second: Option<f32>,
    /// The slowest and fastest a match is played, as powers of two.
    pub game_speed_min: Option<f32>,
    pub game_speed_max: Option<f32>,
    /// The lowest a terrain's speed limit comes to.
    pub terrain_minimum_move_speed: Option<f32>,
    /// What stepping onto slower ground adds to a route's cost: see
    /// [`TerrainRules`](crate::TerrainRules).
    pub pathing_terrain_change_penalty: Option<f32>,
    /// Seconds a bombardment's hit keeps a regiment out of supply.
    pub bombard_target_timeout: Option<f32>,
    /// It's night while the sun's diffuse red, green and blue sum to less
    /// than this.
    pub sun_night_threshold: Option<f32>,
    /// Seconds an enemy's damage keeps what it hurt under siege.
    pub under_siege_recently_damaged_seconds: Option<f32>,
    /// What a building's denizens are resupplied at while it's under
    /// siege, as a share of their usual rate.
    pub denizen_resupply_rate_under_siege: Option<f32>,
    pub kill_credit_timeout: Option<f32>,
    /// Added to a target's score for a unit it's attacking.
    pub ability_score_attacker_bonus: Option<f32>,
    /// What a computer player makes of a team command a trigger gave.
    #[serde(rename = "SAITriggerTeamCommandPriority")]
    pub trigger_team_command_priority: Option<f32>,
    /// Whether a regiment's attack target comes before all else its
    /// members could fire on.
    pub kill_target_is_highest_priority: Option<bool>,
    /// The share of its control range a regiment closes to on a thing it's
    /// moving onto.
    #[serde(rename = "CAITargetInRangeZOCMultiplier")]
    pub target_in_range_zoc_multiplier: Option<f32>,
    /// Whether a thing is revealed to the sides of what it attacks.
    #[serde(rename = "EngagementShowReverseRZOD")]
    pub engagement_show_reverse_rzod: Option<bool>,
    /// The share of its health a building taken over by force is left with.
    pub capture_health_factor: Option<f32>,
    /// The share of its health a disabled building comes back into use at.
    pub body_restore_disabled_health_ratio: Option<f32>,
    /// The least an added amount that lowers a figure takes it to.
    pub modifier_attribute_clamp_add: Option<f32>,
    /// The longest a unit waits, having picked a target while not
    /// fighting one, before it decides what to do about it.
    pub engage_reaction_time_range: Option<f32>,
    /// The least game time, in seconds, between two plans, and two
    /// reactions, of the computer players one machine runs.
    pub goal_engine_think_frequency_min_offset: Option<f32>,
    #[serde(rename = "RAIThinkFrequencyMinOffset")]
    pub rai_think_frequency_min_offset: Option<f32>,
    /// How long a regiment that isn't moving keeps its list of what's
    /// near enough for its members to take on before looking again.
    #[serde(rename = "UAICachedORActorListTimeout")]
    pub cached_actor_list_timeout: Option<f32>,
    /// Attack efficiency a second a regiment's gains while below its
    /// target.
    #[serde(rename = "AttackEfficiencyPointsPerSecondClimbing")]
    pub attack_efficiency_climbing: Option<f32>,
    /// And loses while above it.
    #[serde(rename = "AttackEfficiencyPointsPerSecondFalling")]
    pub attack_efficiency_falling: Option<f32>,
    /// How many times its own top speed a regiment's member catching up
    /// with its place goes at most.
    pub mover_catchup_speed: Option<f32>,
    /// The seconds a regiment's member sent off on a move of its own stays
    /// out of its regiment's zone before it gives up and goes back.
    pub mover_detached_seconds_until_reattach: Option<f32>,
    /// The seconds a unit leaves a thing it found no way to out of what
    /// it picks to go for.
    #[serde(rename = "UAIBadTargetExpirationSeconds")]
    pub bad_target_expiration_seconds: Option<f32>,
    /// The seconds a regiment's member stays away from it, resting or
    /// going back, before it's set down by its place.
    pub mover_detached_seconds_until_teleport: Option<f32>,
    /// The least a regiment's banner goes a second catching up with its
    /// leader.
    pub banner_min_catchup_speed: Option<f32>,
    /// The longest a regiment's offset from the middle of several sent
    /// together is cut to, and the least its group's zone reaches.
    pub group_zone_range_min: Option<f32>,
    /// The least speed a group hands a regiment; one it would hand less
    /// stands and waits for the rest.
    pub group_speed_minimum: Option<f32>,
    /// How far outside an enemy thing's guard zone a group times its
    /// regiments' arrival.
    pub group_supply_zone_buffer: Option<f32>,
    /// The seconds after its order before which a regiment doesn't give up
    /// a move it keeps failing to finish.
    #[serde(rename = "CAIMoveMinSecondsBeforeFail")]
    pub move_fail_seconds: Option<f32>,
    /// How far from where a lone recruit is looked for room the search's
    /// later rings are centred.
    pub recruit_search_radius_small: Option<f32>,
    /// The least a multiplier that modifiers add up to comes to.
    pub modifier_attribute_clamp_multiply: Option<f32>,
    /// Morale a second a regiment regaining it gains more in supply.
    pub morale_supply_bonus: Option<f32>,
    /// How regiments lose and regain morale, and rout: see
    /// [`CombatValueRules`](crate::CombatValueRules).
    pub combat_damage_minimum: Option<f32>,
    pub combat_value_range_power: Option<f32>,
    pub combat_value_area_power: Option<f32>,
    pub combat_value_offense_weight: Option<f32>,
    pub combat_value_defense_weight: Option<f32>,
    pub combat_value_defense_weight_ranged: Option<f32>,
    pub combat_value_ranged_minimum: Option<f32>,
    pub combat_value_movement_weight: Option<f32>,
    pub combat_value_movement_default: Option<f32>,
    pub combat_value_mean_values_discard_percent: Option<f32>,
    /// [`ExperienceGains`](crate::ExperienceGains).
    pub experience_gain_minimum: Option<f32>,
    pub experience_gain_maximum: Option<f32>,
    pub experience_kill_multiplier: Option<f32>,
    pub experience_capture_multiplier: Option<f32>,
    pub experience_rout_multiplier: Option<f32>,
    pub experience_engage_multiplier: Option<f32>,
    pub experience_default_value: Option<f32>,
    pub experience_faction_gain_multiplier: Option<f32>,
    /// [`MoraleRules`](crate::MoraleRules).
    pub morale_engagement_loss: Option<f32>,
    pub morale_engagement_loss_factor_max: Option<f32>,
    pub morale_death_factor: Option<f32>,
    pub morale_retreat_penalty: Option<f32>,
    pub morale_slayer_base: Option<f32>,
    pub morale_slayer_factor_min: Option<f32>,
    pub morale_slayer_factor_max: Option<f32>,
    pub morale_breaker_base: Option<f32>,
    pub morale_breaker_factor_min: Option<f32>,
    pub morale_breaker_factor_max: Option<f32>,
    pub morale_replenish: Option<f32>,
    pub routing_time: Option<f32>,
    pub reform_time: Option<f32>,
    pub rout_random_candidates: Option<u32>,
    pub rout_max_distance_delta: Option<f32>,
    pub rout_supply_zone_candidates: Option<u32>,
    pub rout_supply_zone_max_angle_delta: Option<f32>,
    pub rout_base_value: Option<f32>,
    pub rout_factor_enemy_dist: Option<f32>,
    pub rout_factor_enemy_dist_cap: Option<f32>,
    pub rout_factor_enemy_angle: Option<f32>,
    pub rout_factor_moved_dist: Option<f32>,
    pub rout_factor_moved_dist_cap: Option<f32>,
    pub rout_factor_supply_dist: Option<f32>,
    pub rout_factor_supply_dist_cap: Option<f32>,
    pub rout_penalty_enemy_zoc: Option<f32>,
    pub rout_penalty_enemy_zog: Option<f32>,
    pub rout_bonus_friendly_zos: Option<f32>,
    pub rout_bonus_supply_in_range: Option<f32>,
    pub rout_fuzziness: Option<f32>,
    /// What [`crate::RecoverRules`] are read from.
    pub recover_supply_zone_candidates: Option<u32>,
    pub recover_base_value: Option<f32>,
    pub recover_factor_enemy_dist: Option<f32>,
    pub recover_factor_enemy_dist_cap: Option<f32>,
    pub recover_factor_enemy_angle: Option<f32>,
    pub recover_factor_moved_dist: Option<f32>,
    pub recover_factor_moved_dist_cap: Option<f32>,
    pub recover_factor_supply_dist: Option<f32>,
    pub recover_factor_supply_dist_cap: Option<f32>,
    pub recover_penalty_enemy_zoc: Option<f32>,
    pub recover_penalty_enemy_zog: Option<f32>,
    pub recover_bonus_friendly_zos: Option<f32>,
    pub recover_bonus_supply_in_range: Option<f32>,
    pub recover_fuzziness: Option<f32>,
    /// What [`crate::MapAnalysisRules`] are read from.
    pub dynamic_map_analysis_speed_cap: Option<f32>,
    /// Seconds between refreshes of computer players' picture of strength.
    pub dynamic_map_analysis_think_frequency: Option<f32>,
    pub settlement_cv_range_fudge_factor: Option<f32>,
    /// The share of a thing's strength left at the edge of its reach.
    pub min_cv_propogation_factor: Option<f32>,
    /// 0, 1 or 2 for no fog, explored or full; the world rule overrides it.
    pub fog_of_war: Option<u8>,
}

/// The interface's settings.
#[derive(Debug, Clone, Deserialize)]
pub struct UVars {
    /// What marks a figure or option that's no good, such as a shortfall.
    pub ui_color_option_invalid: Option<[f32; 3]>,
    /// What marks the key for something in its name.
    pub ui_color_highlight: Option<[f32; 3]>,
    /// What tints the icon of a property a side holds, such as a
    /// technology.
    pub ui_color_property_technology: Option<[f32; 3]>,
    /// What tints the icon of a property a building hands its side.
    pub ui_color_property_support: Option<[f32; 3]>,
    /// What tint the icon of a property an ability gave, by whether the
    /// side that used it is a friend or an enemy of the holder's.
    pub ui_color_property_temporary_friendly: Option<[f32; 3]>,
    pub ui_color_property_temporary_enemy: Option<[f32; 3]>,
    /// What colours a figure in a tooltip, by whether it's above, below
    /// or at its plain value.
    pub ui_color_modifier_positive: Option<[f32; 3]>,
    pub ui_color_modifier_negative: Option<[f32; 3]>,
    pub ui_color_modifier_neutral: Option<[f32; 3]>,
    /// The id of the [`HotkeyConfiguration`] in use.
    pub hotkey_configuration: Option<Id>,
    /// The command Alt + right click narrows a right click to, and whether
    /// a plain right click does that instead.
    pub hotkey_alt_right_click_command: Option<Id>,
    pub swap_right_click_with_alt_right_click: Option<bool>,
    /// The options' volumes, as they start.
    pub audio_main_volume: Option<f32>,
    pub audio_speech_volume: Option<f32>,
    pub audio_music_volume: Option<f32>,
    /// How far above the ground the camera looks at sounds are heard.
    pub audio_microphone_height: Option<f32>,
    /// Whether the options' Unit Acknowledgement and Chat Notification
    /// start on.
    pub unit_acknowledgement: Option<bool>,
    #[serde(rename = "UIEventFilterChatSound")]
    pub chat_sound: Option<bool>,
    /// Whether the options' Elapsed Game Time starts on.
    pub view_show_elapsed_game_time: Option<bool>,
    /// Whether the options' Names, for the names effects put over things,
    /// starts on.
    pub view_show_vfx_object_name: Option<bool>,
    /// Whether damage and heal numbers start on.
    pub view_show_damage: Option<bool>,
    /// Whether the strip of control groups starts open.
    pub ui_group_floater_is_open: Option<bool>,
    /// Whether the options' Tooltips and Confirmation Dialogs start on.
    #[serde(rename = "UIToolTipsShow")]
    pub tooltips_show: Option<bool>,
    #[serde(rename = "UIMessageBoxConfirmation")]
    pub message_box_confirmation: Option<bool>,
    /// How fast the view scrolls: see [`CameraScroll`](crate::CameraScroll).
    pub camera_scroll_speed: Option<f32>,
    pub camera_scroll_acceleration: Option<f32>,
    pub camera_scroll_speed_max: Option<f32>,
    pub camera_scale_pan: Option<f32>,
    /// How fast the view turns: see [`CameraTurn`](crate::CameraTurn).
    pub camera_scale_yaw: Option<f32>,
    pub camera_rotate_speed: Option<f32>,
    /// Whether the options' Camera Rotation starts on.
    pub camera_rotate: Option<bool>,
    /// The zoom the view starts at, as the options' Camera Zoom has it.
    pub camera_scale_zoom: Option<f32>,
    /// How far in from the map's edges the view's focus stays: see
    /// [`GameData::camera_edge_padding`](crate::GameData::camera_edge_padding).
    pub camera_scroll_edge_padding: Option<f32>,
}

/// A set of hotkeys players can choose.
#[derive(Debug, Clone, Deserialize)]
pub struct HotkeyConfiguration {
    pub ids: Option<Id>,
    /// What the options call it, or the key of the string that does.
    pub name: Option<String>,
    /// The archive path of the file binding its keys.
    pub hotkey_file_location: Option<String>,
}

/// The settings for how the game looks.
#[derive(Debug, Clone, Deserialize)]
pub struct AVars {
    /// Whether the options offer to show or hide names over things.
    pub options_dialog_show_vfx_names_toggle: Option<bool>,
    /// Which of the in-match interface's optional parts it has.
    pub ui_use_side_panel: Option<bool>,
    pub ui_use_economic_impact: Option<bool>,
    pub ui_use_recruit_item_floater: Option<bool>,
    pub ui_use_pause_button: Option<bool>,
    pub ui_show_faction_experience: Option<bool>,
    pub ui_floaters_display_end_cap: Option<bool>,
    /// The supply border's width in world units, its colour, and the image
    /// drawn along it, by its archive path.
    pub view_zone_friendly_supply_width: Option<f32>,
    pub view_zone_friendly_supply_color: Option<[f32; 3]>,
    pub view_zone_friendly_supply_texture: Option<String>,
    /// Seconds between redraws of each of the minimap's layers.
    pub minimap_period_update_fog: Option<f32>,
    pub minimap_period_update_supply: Option<f32>,
    pub minimap_period_update_objects: Option<f32>,
    /// How a thing flashes as a target: seconds each half-period and how
    /// many half-periods.
    pub ui_v_obj_flash_toggle_seconds: Option<f32>,
    pub ui_v_obj_flash_toggles_when_targeted: Option<u32>,
    /// The same for an interface button.
    pub ui_flash_toggle_seconds: Option<f32>,
    pub ui_flash_toggles_when_targeted: Option<u32>,
    /// The font, by its `ids`, that a tooltip's title is in.
    pub text_font_ids_tool_tip_name: Option<String>,
    /// The side, in world units, of the squares the terrain is drawn in.
    pub terrain_block_size: Option<f32>,
    /// The least a mark sized to its thing takes either way, and its side's
    /// share of its texture's size when it takes neither.
    pub vfx_projected_texture_size_min: Option<f32>,
    pub vfx_projected_texture_size_default: Option<f32>,
    /// The colour a thing with no owner is drawn in, where a side's colour
    /// would show.
    pub replacement_color_default: Option<[f32; 3]>,
    /// How near and far the game's camera sees.
    pub camera_near_plane: Option<f32>,
    pub camera_far_plane: Option<f32>,
    /// How much of the sun's ambient and diffuse light the ground reflects.
    pub terrain_ambient: Option<f32>,
    pub terrain_diffuse: Option<f32>,
    /// What the sun's dimmer is multiplied by while the game is paused.
    pub sun_dimmer_multiplier_when_paused: Option<f32>,
    /// How dark a shadow is, as the share of the sun it takes away.
    pub dynamic_shadow_sun_modulate: Option<f32>,
    /// Each letterbox bar's share of the screen's height.
    pub letterbox_height_ratio: Option<f32>,
    /// Milliseconds banner text takes to fade out.
    pub banner_fade_duration_ms: Option<f32>,
    /// What streamed audio plays in place of a file the archives don't have.
    pub default_audio_streaming_resource: Option<String>,
    /// The music that plays nothing, for stopping music.
    pub audio_music_silent: Option<Id>,
    /// What other audio falls to while audio that fades it plays, over how
    /// many seconds, and how long after the last such it starts to recover.
    pub audio_fade_volume: Option<f32>,
    pub audio_fade_time: Option<f32>,
    pub audio_recover_from_fade_time: Option<f32>,
    /// Seconds audio asked for has to start in, or it's dropped.
    pub audio_drop_timeout: Option<f32>,
    /// The match music of someone watching rather than playing.
    pub observer_game_music: Option<Id>,
    /// The glyph that marks a side, drawn in its colour, by [`Glyph`] id.
    pub kingdom_glyph_info: Option<Id>,
    /// The glyph that marks a player with no side, by [`Glyph`] id.
    pub observer_glyph_info: Option<Id>,
    /// The glyph drawn before a side's experience, by [`Glyph`] index.
    pub font_faction_experience_glyph_index: Option<u32>,
    /// The glyphs drawn before a ping, by how good it is, by [`Glyph`] id;
    /// a ping is good below the low cutoff and middling below the medium,
    /// in milliseconds.
    pub ping_icon_green_glyph_info: Option<Id>,
    pub ping_icon_yellow_glyph_info: Option<Id>,
    pub ping_icon_red_glyph_info: Option<Id>,
    pub server_browser_low_ping_cutoff: Option<u32>,
    pub server_browser_medium_ping_cutoff: Option<u32>,
    /// The characters that stand in text for `<`, `>`, `"`, `\` and `&`.
    pub text_markup_character_start_remap: Option<u32>,
    pub text_markup_character_end_remap: Option<u32>,
    pub text_quote_remap: Option<u32>,
    pub text_backslash_remap: Option<u32>,
    pub text_ampersand_remap: Option<u32>,
    /// The release, and which game it is, that machines must share to
    /// play together.
    pub version: Option<String>,
    pub application_ids: Option<String>,
    /// The language the install is in, as its data names it.
    pub language_ids: Option<String>,
    /// The random map a lobby the player hosts falls back to, for
    /// single-player and multiplayer: its setup, size and team setup.
    pub staging_single_player_default_rmc_ids: Option<Id>,
    pub staging_single_player_default_rmc_width: Option<f32>,
    pub staging_single_player_default_rmc_height: Option<f32>,
    pub staging_single_player_default_rmc_team_config: Option<String>,
    pub staging_multi_player_default_rmc_ids: Option<Id>,
    pub staging_multi_player_default_rmc_width: Option<f32>,
    pub staging_multi_player_default_rmc_height: Option<f32>,
    pub staging_multi_player_default_rmc_team_config: Option<String>,
    /// The most team setups the lobby works out for a map.
    pub multiplayer_team_configuration_visible_history: Option<usize>,
    /// The effects damage and heal numbers are, by id.
    pub vfx_damage_numbers: Option<Id>,
    pub vfx_heal_numbers: Option<Id>,
    /// The bars showing health, for a thing that names none of its own,
    /// and a relay's supply stockpile.
    pub vfx_health_bar: Option<Id>,
    pub vfx_supply_stockpile_bar: Option<Id>,
    /// The folder in the user folder that campaign progress and saves go
    /// in, and the extension of a campaign save.
    pub campaign_save_directory: Option<String>,
    pub campaign_saved_mission_extension: Option<String>,
    /// The folder in the user folder that saved games outside a campaign
    /// go in, such as `Save/`.
    pub path_saved_games: Option<String>,
}

/// A screen of the interface.
#[derive(Debug, Clone, Deserialize)]
pub struct Interface {
    /// The music it asks for when shown; none leaves what's playing.
    pub interface_music: Option<Id>,
}

/// One of the resources sides earn and spend.
#[derive(Debug, Clone, Deserialize)]
pub struct Resource {
    pub ids: Option<Id>,
    #[serde(rename = "type")]
    pub kind: Option<ResourceRole>,
    /// The resource that caps how much of it can be used.
    pub limited_by: Option<Id>,
    /// What a unit of it costs, for those that can be bought.
    pub purchase_cost: Option<Resources>,
    pub name: Option<String>,
    pub description: Option<String>,
    /// The glyph it's drawn with.
    pub icon: Option<String>,
}

/// What a resource is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum ResourceRole {
    /// Kept from one minute to the next, and spent on what's bought.
    Stockpiled,
    /// Produced and used up as it goes, never kept.
    Upkeep,
    /// Used up against what's produced of the resource it's `limited_by`.
    LimitedConsumed,
}

/// A setting a match is played under, which the lobby can change.
#[derive(Debug, Clone, Deserialize)]
pub struct WorldRule {
    pub ids: Option<Id>,
    /// A `#` key for what it's called, or the words themselves.
    pub name: Option<String>,
    /// What it's set to unless changed, a number or a choice's id.
    pub default: Option<String>,
    /// `enum` or `enumeration` for a choice of its `enum_value`s,
    /// `enum_specified` for one of the blocks named as its id, `fixed` or
    /// `int` for a number, or `bool`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// What it can be set to, where it's a choice.
    #[serde(default)]
    pub enum_value: Vec<WorldRuleChoice>,
    /// The most a number typed in for it may be.
    pub editbox_max_value: Option<f32>,
    /// Whether a number is set with a slider rather than typed in, and
    /// the slider's range and step.
    pub use_slider: Option<bool>,
    /// Numbers written as text, `NULL` where not given.
    pub slider_min: Option<String>,
    pub slider_max: Option<String>,
    pub step_size: Option<f32>,
    /// Whether the lobby never offers to change it.
    pub never_editable: Option<bool>,
}

impl WorldRule {
    /// Why the game refuses it though each of its values reads: only the
    /// difficulty's choices can be blocks named as its id, and its name
    /// matches only as written (data#words-ignore-case).
    pub(crate) fn refused(&self) -> Option<String> {
        let ids = self.ids.as_ref().map_or("", Id::as_str);
        (crate::is(&self.kind, "enum_specified") && ids != crate::DIFFICULTY_LEVEL)
            .then(|| format!("only {} can be enum_specified", crate::DIFFICULTY_LEVEL))
    }
}

/// A campaign: missions played one after another from the campaign screen.
#[derive(Debug, Clone, Deserialize)]
pub struct Campaign {
    pub ids: Option<Id>,
    pub name: Option<String>,
    /// The campaign the screen suggests finishing first.
    pub dependent_campaign_ids: Option<Id>,
    /// Its button's picture once every mission is complete, and until then.
    pub complete_texture: Option<String>,
    pub incomplete_texture: Option<String>,
    /// What a complete mission's name is drawn in, and any other's.
    pub complete_color: Option<[f32; 3]>,
    pub incomplete_color: Option<[f32; 3]>,
    /// In the order they're played.
    #[serde(default)]
    pub mission: Vec<CampaignMission>,
}

/// One of a [`Campaign`]'s missions.
#[derive(Debug, Clone, Deserialize)]
pub struct CampaignMission {
    pub map: Option<String>,
    /// The video a `CINEMATIC` one plays.
    pub cinematic: Option<String>,
    pub name: Option<String>,
    /// `PLAYABLE`, `CUTSCENE` or `CINEMATIC`.
    pub mission_type: Option<String>,
    /// The pictures either side of its loading screen, a `%s` in the path
    /// standing for a folder named after the screen's width.
    pub loading_texture_left: Option<String>,
    pub loading_texture_right: Option<String>,
    pub debriefing_success: Option<String>,
    pub debriefing_failure: Option<String>,
    /// Whether winning it goes to the credits rather than the debriefing.
    pub is_final_mission: Option<bool>,
}

/// One of the choices a [`WorldRule`] offers.
#[derive(Debug, Clone, Deserialize)]
pub struct WorldRuleChoice {
    pub ids: Option<Id>,
    /// A `#` key for what it's called, or the words themselves.
    pub name: Option<String>,
}

/// A visual effect. Its base templates are declared in
/// `Templates/template_vfx.tgi`, which documents the fields.
#[derive(Debug, Clone, Deserialize)]
pub struct Vfx {
    pub ids: Option<Id>,
    /// What kind it is, e.g. `VFXMODEL` or `VFXTRACER`.
    pub category: Option<String>,
    /// Relative to its file's folder.
    pub model: Option<String>,
    #[serde(default)]
    pub texture_search_path: Vec<TextureSearchPath>,
    pub permanent: Option<bool>,
    pub critical: Option<bool>,
    /// Seconds, 0 for its model's own length.
    pub duration: Option<f32>,
    pub attached_scale: Option<f32>,
    pub never_discard_temporary: Option<bool>,
    pub nightonly: Option<bool>,
    pub show_in_cutscene: Option<bool>,
    pub constant_screen_size: Option<bool>,
    pub force_real_time: Option<bool>,
    pub gyroscope: Option<bool>,
    /// What a tint multiplies its object's colours by.
    pub color: Option<[f32; 3]>,
    pub tint_max: Option<f32>,
    /// Seconds a tint takes to rise from none to full.
    pub enhance_duration: Option<f32>,
    /// Seconds a tint takes to fall from full to none.
    pub fade_duration: Option<f32>,
    pub repeating: Option<bool>,
    /// Of the tints on one thing, the highest shows.
    pub priority: Option<i32>,
    #[serde(default)]
    pub flags: Vec<VfxFlags>,
    /// The picture one laid on the ground shows, relative to its file's
    /// folder.
    pub texture: Option<String>,
    /// World units across that picture is.
    pub texture_size: Option<f32>,
    /// One laid on the ground is lit as the ground is.
    pub respect_lighting: Option<bool>,
    /// It's added to what's under it rather than laid over it.
    pub additive: Option<bool>,
    /// Which others laid on the ground it's drawn over, e.g. `scorch`.
    pub decal_type: Option<String>,
    /// Seconds one laid on the ground takes to show, and to go.
    pub decal_fade_time: Option<[f32; 2]>,
    /// One laid on the ground is turned a random way.
    pub random_orientation: Option<bool>,
    /// How fast one laid on the ground spins.
    pub rotate_degrees_per_sec: Option<f32>,
    /// One laid on the ground is stretched to an oval round what it's
    /// attached to.
    pub oval_shape: Option<bool>,
    /// One laid on the ground takes the shape of what it's attached to.
    pub attached_shape: Option<bool>,
    /// What a text effect says.
    pub text: Option<String>,
    /// How a name effect puts its thing's name, at `%s`.
    pub format: Option<String>,
    /// The font a text effect is drawn in.
    pub font_ids: Option<String>,
    /// Metres a text effect rises above where it's made.
    pub rise_to_height: Option<f32>,
    /// World units a second a tracer flies.
    pub speed: Option<f32>,
    /// World units a tracer is long.
    pub length: Option<f32>,
    /// How far along each axis from where it's aimed a tracer may end.
    pub spread: Option<[f32; 3]>,
    /// A tracer flies the way its source faces.
    pub match_orientation: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VfxFlags {
    pub random_orientation: Option<bool>,
}

/// A well-known point of models, which effects name by id.
#[derive(Debug, Clone, Deserialize)]
pub struct Bone {
    pub ids: Option<Id>,
    /// The node it is in a model.
    pub bone_name: Option<String>,
}

/// A way of arranging an organization, which its layout places its slots
/// in.
#[derive(Debug, Clone, Deserialize)]
pub struct Formation {
    pub ids: Option<Id>,
    /// A `#` key into the localized strings.
    pub name: Option<String>,
    /// Relative to its file's folder unless it starts with `/`.
    pub icon: Option<String>,
    /// Whether a regiment standing or moving in it takes on enemies that
    /// come within its operational range, or runs into.
    #[serde(default)]
    pub aggressive: bool,
    /// Whether its members keep their places in it.
    #[serde(default)]
    pub organized: bool,
    /// Whether its members mill about as they set off on each leg.
    #[serde(default)]
    pub herding: bool,
    /// The [`GroupFormation`] a group of regiments all in it takes.
    pub group_formation_ids: Option<Id>,
}

/// Where each regiment of a group stands, regiment by regiment in the
/// group's order.
#[derive(Debug, Clone, Deserialize)]
pub struct GroupFormation {
    pub ids: Option<Id>,
    #[serde(default)]
    pub position: Vec<GroupFormationPosition>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GroupFormationPosition {
    /// From the group's centre, with 0,1 straight ahead.
    pub offset: Option<[f32; 2]>,
}

/// What an organization in a formation holds. Read apart from the
/// [`Formation`], so that one that doesn't read costs only how it shows.
#[derive(Debug, Clone, Deserialize)]
pub struct FormationProperties {
    #[serde(default)]
    pub property: Vec<Property>,
}

/// A sound, speech or music the game plays by id. Its base templates are
/// declared in `Templates/template_audio.tgi`, which documents the fields.
/// Percentages and `NULL`s are left as written for [`crate::Audio`] to
/// read.
#[derive(Debug, Clone, Deserialize)]
pub struct Audio {
    pub ids: Option<Id>,
    /// `SOUND`, `SPEECH` or `MUSIC`.
    pub category: Option<String>,
    /// Comma separated file lists: one of the lead-ins plays first, then the
    /// main files, then one of the fall-outs.
    pub leadin: Option<String>,
    pub files: Option<String>,
    pub fallout: Option<String>,
    pub priority: Option<String>,
    pub control_flags: Option<String>,
    pub world_flags: Option<String>,
    pub who_flags: Option<String>,
    /// How steeply it falls off, and the distance it is silent beyond.
    pub range: Option<[f32; 2]>,
    pub simultaneous_limit: Option<u32>,
    pub volume: Option<f32>,
    pub volume_adjust: Option<f32>,
    pub pitch_adjust: Option<[f32; 2]>,
    pub delay_ms: Option<[f32; 2]>,
    /// Seconds to fade in and out.
    pub fade_time_s: Option<[f32; 2]>,
    /// Seconds it plays for, as noted for the editor.
    pub ldf_length: Option<f32>,
    pub subtitle: Option<Subtitle>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Subtitle {
    /// Seconds, 0 for the length of the audio.
    pub duration: Option<f32>,
    /// A localisation key, e.g. `#sounds_speech_tutorial_Subtitle_text`.
    pub text: Option<String>,
    /// The portrait shown beside it, if any.
    pub portrait_ids: Option<Id>,
}

/// A random map setup, from which a map is generated.
#[derive(Debug, Clone, Deserialize)]
pub struct Rmc {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub description: Option<String>,
    /// Whether the Random Map dialog offers it.
    pub list_in_staging: Option<bool>,
    /// The side, in metres, of the square map its numbers are for.
    pub reference_size: Option<f32>,
    pub biome: Option<Id>,
    /// Comma lists to pick the sun and the weather from.
    pub sun: Option<String>,
    pub weather: Option<String>,
    /// The most of the map water and mountains may cover, 0 to 1; negative
    /// for the game's own limits.
    pub max_percent_water: Option<f32>,
    pub max_percent_mountain: Option<f32>,
    /// Whether the sides' start locations are spread out rather than put
    /// at their `starting_pos`.
    pub balanced_kingdoms: Option<bool>,
    /// How far apart the sides of a team want to start.
    pub team_desired_distance: Option<f32>,
    #[serde(default)]
    pub terrainnoise: Vec<NoiseData>,
    #[serde(default)]
    pub mapsize: Vec<RmcMapSize>,
    #[serde(default)]
    pub actorgroup: Vec<RmcGroup>,
    #[serde(default)]
    pub doodadgroup: Vec<RmcGroup>,
    pub rules: Option<RmcRules>,
    #[serde(default)]
    pub terrainblob: Vec<RmcTerrain>,
    #[serde(default)]
    pub terrainstreak: Vec<RmcTerrain>,
    #[serde(default)]
    pub kingdom: Vec<RmcKingdom>,
    #[serde(default)]
    pub team: Vec<RmcTeam>,
    pub heroes: Option<RmcHeroes>,
}

/// One of the sizes an [`Rmc`] can be generated at.
#[derive(Debug, Clone, Deserialize)]
pub struct RmcMapSize {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub recommended_kingdoms_min: Option<u32>,
    pub recommended_kingdoms_max: Option<u32>,
}

/// The world rules an [`Rmc`] sets.
#[derive(Debug, Clone, Deserialize)]
pub struct RmcRules {
    #[serde(default)]
    pub rule: Vec<RmcRule>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RmcRule {
    pub ids: Option<Id>,
    pub default: Option<String>,
    /// Whether the dialog offers it; one it doesn't is fixed.
    pub show_ui: Option<bool>,
}

/// One of an [`Rmc`]'s terrain brushes, a blob or a streak.
#[derive(Debug, Clone, Deserialize)]
pub struct RmcTerrain {
    pub terrain_ids: Option<Id>,
    /// The values its slider can take.
    pub range: Option<[f32; 2]>,
    /// Whether it has a slider, rather than a value picked at random.
    pub show_ui: Option<bool>,
    /// Whether its slider can't be moved.
    pub locked: Option<bool>,
    /// Whether its value sets the other brushes of its terrain.
    pub override_same: Option<bool>,
    /// Whether it paints only its terrain's first variation.
    pub paint_first_variation_only: Option<bool>,
    /// Where on the map its brushes start: a comma list of directions.
    pub attachto: Option<String>,
    /// How far from that edge or the centre, negative for the brush's size.
    pub attach_range: Option<f32>,
    /// A blob's radius range, how it grows, and its micro-blobs.
    pub blob_size: Option<[f32; 2]>,
    pub consistency: Option<f32>,
    pub proximity: Option<f32>,
    pub fuzzy_factor: Option<f32>,
    pub dir_bias: Option<[f32; 2]>,
    pub dir_bias_factor: Option<f32>,
    pub microblobs: Option<RmcMicroBlobs>,
    /// How many streaks a stroke has, and the length, width and turn of
    /// each.
    pub streaks_min: Option<i32>,
    pub streaks_max: Option<i32>,
    pub length_range: Option<[f32; 2]>,
    pub width_range: Option<[f32; 2]>,
    pub angle_range: Option<[f32; 2]>,
}

/// The smaller blobs of a terrain's other variations a blob is sprinkled
/// with.
#[derive(Debug, Clone, Deserialize)]
pub struct RmcMicroBlobs {
    /// How much of the blob they cover.
    pub ratio_range: Option<[f32; 2]>,
    pub blob_size: Option<[f32; 2]>,
    /// Whether they shape the ground as their blob does.
    pub affect_height: Option<bool>,
}

/// Bumps and hollows scattered over a map's heights.
#[derive(Debug, Clone, Deserialize)]
pub struct NoiseData {
    pub terrain_noise_num_blobs_min: Option<f32>,
    pub terrain_noise_num_blobs_max: Option<f32>,
    pub terrain_noise_blob_size_min: Option<f32>,
    pub terrain_noise_blob_size_max: Option<f32>,
    pub terrain_noise_offset_magnitude_min: Option<f32>,
    pub terrain_noise_offset_magnitude_max: Option<f32>,
    pub terrain_noise_up_frequency: Option<f32>,
    pub terrain_noise_reference_size: Option<f32>,
    pub terrain_noise_area_factor: Option<f32>,
}

/// One of the sides or independents an [`Rmc`] makes.
#[derive(Debug, Clone, Deserialize)]
pub struct RmcKingdom {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub independent: Option<bool>,
    pub team: Option<Id>,
    pub nation: Option<Id>,
    pub faction: Option<Id>,
    pub color: Option<Id>,
    /// Whether a person can play it.
    pub playable: Option<bool>,
    /// Whether it's made even with nobody playing it.
    pub required: Option<bool>,
    /// Where it starts when start locations aren't spread out, on the
    /// setup's reference map.
    pub starting_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub relation: Vec<RmcRelation>,
}

/// How an [`RmcKingdom`] stands toward the sides it names.
#[derive(Debug, Clone, Deserialize)]
pub struct RmcRelation {
    /// The sides, a trailing `*` naming every side whose id starts so.
    pub kingdom_ids: Option<String>,
    /// E.g. `NEUTRAL`.
    pub relation: Option<Id>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RmcTeam {
    pub ids: Option<Id>,
    pub name: Option<String>,
}

/// How many heroes an [`Rmc`] gives every side.
#[derive(Debug, Clone, Deserialize)]
pub struct RmcHeroes {
    pub random_heroes_min: Option<u32>,
    pub random_heroes_max: Option<u32>,
    pub show_ui: Option<bool>,
}

/// A group of objects a random map places: required ones, and others drawn
/// by weight.
#[derive(Debug, Clone, Deserialize)]
pub struct RmcGroup {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub range: Option<[f32; 2]>,
    pub area_factor: Option<f32>,
    pub show_ui: Option<bool>,
    pub locked: Option<bool>,
    pub objects_min: Option<f32>,
    #[serde(default)]
    pub requiredobject: Vec<RmcRequiredObject>,
    #[serde(default)]
    pub object: Vec<RmcObject>,
    pub balanced_placement: Option<bool>,
    pub search_radius: Option<f32>,
    pub search_relative_group_ids: Option<Id>,
    pub search_relative_kingdom_ids: Option<Id>,
    pub intraproximity_min: Option<f32>,
    pub intraproximity_desired: Option<f32>,
    pub starting_location_weight: Option<f32>,
    #[serde(default)]
    pub grouprestriction: Vec<RmcGroupRestriction>,
    /// An actor group's side, or every major side.
    pub kingdom_ids: Option<Id>,
    pub apply_to_all_major_kingdoms: Option<bool>,
    pub difficulty_level: Option<Id>,
    /// Comma list of properties its objects are given.
    pub properties: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RmcRequiredObject {
    pub object_ids: Option<Id>,
    pub position: Option<[f32; 2]>,
    pub distance_max: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RmcObject {
    pub object_ids: Option<Id>,
    pub weight: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RmcGroupRestriction {
    pub group_ids: Option<String>,
    pub proximity_min: Option<f32>,
    pub proximity_desired: Option<f32>,
}

/// A campaign of the World War II mode: a map of territories, the sides that
/// hold them and the turns they take.
#[derive(Debug, Clone, Deserialize)]
pub struct DynamicCampaign {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub description: Option<String>,
    /// The side the player plays.
    pub default_kingdom: Option<Id>,
    /// When the first round falls, the month from 1.
    pub initial_month: Option<u32>,
    pub initial_year: Option<i32>,
    /// Which of a losing attack's, and a losing defence's, armies are
    /// destroyed.
    pub attacking_destroy_behavior: Option<String>,
    pub defending_destroy_behavior: Option<String>,
    pub map_ids: Option<Id>,
    pub map_table_ids: Option<Id>,
    /// The video played before it starts.
    pub cinematic_intro: Option<String>,
    /// The choose screen's picture behind it, and its button's.
    pub choose_background_texture: Option<String>,
    #[serde(default)]
    pub choose_button_ve: Vec<WhenTexture>,
    /// Its sides, in the order they take their turns.
    #[serde(default)]
    pub kingdom: Vec<CampaignKingdom>,
    #[serde(default)]
    pub team: Vec<CampaignTeam>,
}

/// A picture for a button in the states its `when` names.
#[derive(Debug, Clone, Deserialize)]
pub struct WhenTexture {
    pub when: Option<String>,
    pub texture: Option<String>,
}

/// One of a [`DynamicCampaign`]'s sides.
#[derive(Debug, Clone, Deserialize)]
pub struct CampaignKingdom {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub nation_ids: Option<Id>,
    /// The territory that's its capital.
    pub capital_ids: Option<Id>,
    pub color_ids: Option<Id>,
    /// The computer player it uses in battles, and on the map.
    pub sai_ids: Option<Id>,
    pub mgai_ids: Option<Id>,
    pub cinematic_win: Option<String>,
    pub nation_selection_screen_background_video: Option<String>,
    pub icon: Option<String>,
    pub starting_resources: Option<i64>,
    pub stockpile_bonus: Option<Resources>,
    pub water_stockpile_bonus: Option<Resources>,
    #[serde(default)]
    pub objective: Vec<CampaignObjective>,
    /// What it starts with.
    #[serde(default)]
    pub territory: Vec<StartingTerritory>,
    pub shop: Option<Shop>,
}

/// What a side has to do to win.
#[derive(Debug, Clone, Deserialize)]
pub struct CampaignObjective {
    /// How many enemies have to have lost their capitals.
    pub capital_captures: Option<u32>,
}

/// A territory a side starts with, and the armies there.
#[derive(Debug, Clone, Deserialize)]
pub struct StartingTerritory {
    pub ids: Option<Id>,
    /// The side it goes back to when taken by that side or its allies.
    pub liberates_to: Option<Id>,
    #[serde(default)]
    pub actor: Vec<Listed>,
}

/// An entry in a list naming something by id.
#[derive(Debug, Clone, Deserialize)]
pub struct Listed {
    pub ids: Option<Id>,
}

/// An entry in a [`Shop`]: what's sold and what it costs.
#[derive(Debug, Clone, Deserialize)]
pub struct Priced {
    pub ids: Option<Id>,
    pub cost: Option<i64>,
}

/// What a side can buy on the World War II map.
#[derive(Debug, Clone, Deserialize)]
pub struct Shop {
    #[serde(default)]
    pub technology: Vec<Priced>,
    #[serde(default)]
    pub actor: Vec<Priced>,
    #[serde(default)]
    pub division: Vec<Priced>,
}

/// Sides that fight together.
#[derive(Debug, Clone, Deserialize)]
pub struct CampaignTeam {
    pub ids: Option<Id>,
    pub name: Option<String>,
    #[serde(default)]
    pub kingdom: Vec<Listed>,
}

/// The World War II map: its territories.
#[derive(Debug, Clone, Deserialize)]
pub struct MgMap {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub minimap_texture: Option<String>,
    pub minimap_blend_amount: Option<f32>,
    #[serde(default)]
    pub territory: Vec<MgTerritory>,
}

/// One of an [`MgMap`]'s territories.
#[derive(Debug, Clone, Deserialize)]
pub struct MgTerritory {
    pub ids: Option<Id>,
    pub name: Option<String>,
    /// The template of the thing it's drawn as.
    pub object_ids: Option<Id>,
    pub location: Option<[f32; 2]>,
    pub bounds_min: Option<[f32; 2]>,
    pub bounds_max: Option<[f32; 2]>,
    pub actor_spacing_distance: Option<f32>,
    /// `NORMAL`, `ALIAS`, `NEUTRAL` or `BACKGROUND`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub production: Option<i64>,
    /// The battle map, and its defending side.
    pub rmc_ids: Option<Id>,
    pub rmc_defender_ids: Option<Id>,
    pub minimap_alpha: Option<u8>,
    #[serde(default)]
    pub link: Vec<MgLink>,
    #[serde(default)]
    pub actor_slot: Vec<Located>,
}

/// A link from one territory to another.
#[derive(Debug, Clone, Deserialize)]
pub struct MgLink {
    pub territory_ids: Option<Id>,
    /// The battle map's side an attack across it takes.
    pub rmc_attacker_ids: Option<Id>,
    #[serde(default)]
    pub intermediate_point: Vec<Located>,
}

/// A block giving a place.
#[derive(Debug, Clone, Deserialize)]
pub struct Located {
    pub location: Option<[f32; 2]>,
}

/// A division an army on the World War II map can have.
#[derive(Debug, Clone, Deserialize)]
pub struct MgDivision {
    pub ids: Option<Id>,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub tooltip: Option<String>,
    pub upgrade_tooltip: Option<String>,
    pub damage: Option<f32>,
    pub rts_actor_ids: Option<Id>,
    pub rts_water_actor_ids: Option<Id>,
    pub icon_location: Option<u32>,
    #[serde(default)]
    pub technology: Vec<Listed>,
    #[serde(default)]
    pub division_pre_req: Vec<Listed>,
}

/// What makes a thing an army on the World War II map.
#[derive(Debug, Clone, Deserialize)]
pub struct MetaGameComponent {
    /// Links it can cross in a turn.
    pub movement: Option<u32>,
    pub damage: Option<f32>,
    /// Lower for the army type a set of divisions looks most like.
    pub division_matching_preference: Option<i32>,
    /// Whether it changes hands with its territory rather than being
    /// destroyed.
    pub capturable: Option<bool>,
    pub upgradable: Option<bool>,
    pub tooltip: Option<String>,
    #[serde(default)]
    pub division: Vec<Listed>,
    pub rts_actor_ids: Option<Id>,
    pub rts_water_actor_ids: Option<Id>,
    pub stockpile_bonus: Option<Resources>,
    pub water_stockpile_bonus: Option<Resources>,
}
