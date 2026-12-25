//! What a match is played by: the game's settings and what each template
//! does, read from its data once and fixed for the match.

use std::collections::{HashMap, HashSet};

use tgdata::{Id, Requires};
use tgmap::Packs;

/// The game's rules for one match. Each table left empty leaves what it
/// covers out of play, so a test sets only those it exercises.
#[derive(Debug, Clone)]
pub struct Rules {
    /// What the match's chances are drawn from: every copy of a match is
    /// given the same one.
    pub seed: u64,
    /// Game seconds each tick lasts, above 0.
    pub tick: f32,
    pub terrain_rules: tgdata::TerrainRules,
    /// What each building template packs into, for those that can.
    pub packing: HashMap<Id, Packs>,
    /// The buildings a player needs to commission an organization with a member
    /// of each template, by template.
    pub requires: HashMap<Id, Requires>,
    /// Each template's own cost, production and upkeep, by template.
    pub economies: HashMap<Id, tgdata::Economy>,
    /// The building templates whose buildings their owner can sell.
    pub sellable: HashSet<Id>,
    /// The templates whose things their owner can give an ally.
    pub tributable: HashSet<Id>,
    /// The templates whose things count among the buildings a side owns.
    pub counted_buildings: HashSet<Id>,
    /// The templates with a construction part: a lone unit of one can't be
    /// disbanded.
    pub constructed: HashSet<Id>,
    /// The templates whose lone movers are selected along with regiments,
    /// such as a depot's truck.
    pub ranked_with_regiments: HashSet<Id>,
    /// The templates of which no player commands a thing standing alone,
    /// such as a supply drop's crate.
    pub uncommanded: HashSet<Id>,
    /// The templates whose things are destroyed without anyone being told,
    /// such as a helper that reveals the map.
    pub untold: HashSet<Id>,
    pub economy: tgdata::EconomyRules,
    /// How each template gives supply, for those that do, by template.
    pub supplies: HashMap<Id, tgdata::Supply>,
    /// The settings supply runs by.
    pub supply_rules: tgdata::SupplyRules,
    pub guard_rules: tgdata::GuardRules,
    /// How exploring regiments choose where to head.
    pub explore_rules: tgdata::ExploreRules,
    /// How far computer players weigh things' strength as felt.
    pub map_analysis_rules: tgdata::MapAnalysisRules,
    /// How each organization template that rampages does it, by template.
    pub rampages: HashMap<Id, tgdata::Rampage>,
    /// How far around them things that send out units of their own keep
    /// their guard zone, by template.
    pub guard_zones: HashMap<Id, f32>,
    /// Each flare template, by template.
    pub flares: HashMap<Id, tgdata::Flare>,
    /// How many flares a side keeps at once.
    pub most_flares: usize,
    /// Seconds the remains of each template's things lie rotting once
    /// dead, then sink, by template; none for one without a body.
    pub remains: HashMap<Id, [f32; 2]>,
    /// The stances each template's things take, in the order listed, by
    /// template.
    pub stances: HashMap<Id, Vec<tgdata::Stance>>,
    /// The animation sets each template's units play, their own first,
    /// by template.
    pub animation_sets: HashMap<Id, Vec<tgdata::AnimationSet>>,
    /// Each kind of damage's number for death animations, by its id.
    pub damage_filters: HashMap<Id, i32>,
    /// The settings morale and routing run by.
    pub morale_rules: tgdata::MoraleRules,
    /// The morale each unit template adds to its organization's maximum,
    /// by template. An organization whose maximum comes to nothing has no
    /// morale: it never loses, regains or routs.
    pub morale_values: HashMap<Id, f32>,
    /// Each organization template's breakpoint, by template.
    pub morale_breakpoints: HashMap<Id, f32>,
    /// What each property does to morale, for those that do anything to
    /// it, by its id.
    pub morale_effects: HashMap<Id, tgdata::MoraleEffect>,
    /// What entrenching takes and gives.
    pub entrenchment: tgdata::Entrenchment,
    /// The settings combat values are worked out by.
    pub combat_value_rules: tgdata::CombatValueRules,
    /// Each template's figures, which its things' combat values are worked
    /// out from, by template. A template without them is worth nothing.
    pub combat_profiles: HashMap<Id, tgdata::CombatProfile>,
    /// What combat values are measured against.
    pub combat_means: crate::CombatMeans,
    /// What each property does to its holder's fighting, for those that do
    /// anything to it, by its id.
    pub combat_effects: HashMap<Id, tgdata::CombatEffect>,
    /// The target types each property gives what holds it.
    pub property_types: HashMap<Id, tgdata::PropertyTypes>,
    /// What each formation's properties give the regiment in it, by
    /// formation id.
    pub formation_effects: HashMap<Id, tgdata::CombatEffect>,
    /// Where the regiments of a group all in one formation stand, from the
    /// group's centre (x to its right, y ahead) in the group's order, by
    /// that formation's id.
    pub group_formations: HashMap<Id, Vec<[f32; 2]>>,
    /// What each organization template's broken formation's property gives
    /// it while it has no formation, by template.
    pub broken_effects: HashMap<Id, tgdata::CombatEffect>,
    /// The target types each formation's properties give the regiment in
    /// it, by formation id.
    pub formation_types: HashMap<Id, Vec<Id>>,
    /// The target types each organization template's broken formation's
    /// property gives it while it has no formation, by template.
    pub broken_types: HashMap<Id, Vec<Id>>,
    /// Which target types share a slot.
    pub type_slots: crate::TypeSlots,
    /// Attack efficiency a second a regiment gains while below its target,
    /// and loses while above it.
    pub efficiency_rates: [f32; 2],
    /// How many times its own top speed a member catching up with its
    /// place in its regiment goes at most.
    pub catchup_speed: f32,
    /// The seconds a regiment's member sent off on a move of its own stays
    /// out of its regiment's zone before it gives up and goes back.
    pub reattach_seconds: f32,
    /// The seconds a regiment's member stays away from it, resting or
    /// going back, before it's set down by its place.
    pub teleport_seconds: f32,
    /// The seconds a unit leaves a thing it found no way to out of what
    /// it picks to go for.
    pub unreachable_seconds: f32,
    /// The least a regiment's banner goes a second catching up with its
    /// leader.
    pub banner_catchup_floor: f32,
    /// The longest a regiment's offset from the middle of several ordered
    /// together is cut to, and the least its group's zone reaches.
    pub group_zone_range_min: f32,
    /// The least speed a group hands a regiment; one it would hand less
    /// stands and waits for the rest.
    pub group_speed_minimum: f32,
    /// How far outside the guard zone of an enemy thing a group's order is
    /// on its regiments time their arrival at.
    pub group_supply_zone_buffer: f32,
    /// The seconds after its order before which a regiment doesn't give up
    /// a move it keeps failing to finish.
    pub move_fail_seconds: f32,
    /// The states a regiment has no formation in, by id.
    pub formationless_states: HashSet<Id>,
    /// How near the end of a leg a unit taking it up has to be to pass it.
    pub leg_reach: f32,
    /// How far from where a lone recruit is looked for room the search's
    /// later rings are centred.
    pub recruit_search_step: f32,
    /// How much experience organizations earn.
    pub experience_gains: tgdata::ExperienceGains,
    /// The levels each template's organizations earn with experience, by
    /// template. Those of templates without them earn none.
    pub experience_levels: HashMap<Id, tgdata::Levels>,
    /// Seconds an enemy's damage keeps what it hurt under siege.
    pub siege_seconds: f32,
    /// Seconds after an enemy's last hit on something that the enemy is
    /// still credited with killing it.
    pub kill_credit_seconds: f32,
    /// Added to a target's score for a unit it's attacking.
    pub attacker_bonus: f32,
    /// The priority a computer player gives a flare a trigger placed for
    /// its side.
    pub trigger_flare_priority: f32,
    /// Whether an organization's attack target comes before all else its
    /// members could fire on.
    pub attack_target_first: bool,
    /// The share of its control range a regiment closes to on a thing it
    /// was moved onto or is pursuing.
    pub pursuit_reach: f32,
    /// Whether a thing is revealed to the sides of what it attacks, as
    /// well as to those attacking it.
    pub reveal_attacker: bool,
    /// The share of its health a building taken over by force is left
    /// with.
    pub capture_health: f32,
    /// The share of its health a disabled building comes back into use at.
    pub restore_health: f32,
    /// The longest a unit waits, having picked a target while not
    /// fighting one, before it decides what to do about it, in seconds.
    pub engage_reaction: f32,
    /// How long an organization that isn't moving keeps its list of what's
    /// near enough for its members to take on, in seconds.
    pub candidates_kept: f32,
    /// What each property does to supply, for those that do anything to
    /// it, by its id.
    pub supply_effects: HashMap<Id, tgdata::SupplyEffect>,
    /// What each property does to the economy, for those that do anything
    /// to it, by its id.
    pub economy_effects: HashMap<Id, tgdata::EconomyEffect>,
    /// Each property's enchantment type, for those that have one.
    pub enchantment_types: HashMap<Id, Id>,
    /// The properties a thing's kind needs for each property to be on it,
    /// for those that need any, by its id.
    pub property_requires: HashMap<Id, Vec<Id>>,
    /// The properties a regiment holding them keeps from its members.
    pub kept_from_members: HashSet<Id>,
    /// The properties that keep what holds them from being sold, packed or
    /// disbanded, each with what a thing needs for it to bear on it.
    pub not_disposable: HashMap<Id, Vec<Id>>,
    /// Every property, by id, with whether it's a technology a side can
    /// hold.
    pub properties: HashMap<Id, bool>,
    /// The sun definitions triggers can turn the sun's colours to, by id.
    pub suns: HashMap<Id, crate::Colours>,
    /// Every ability definition in the data, by id, which the `Ability`
    /// script command names.
    pub ability_definitions: HashSet<Id>,
    /// Every weapon the data's things have, by its ability's id, which a
    /// saved shell names whether or not its shooter is in the save.
    pub weapons: HashMap<Id, tgdata::Weapon>,
    /// What each template stands on and takes up the ground with, for
    /// what triggers make, by template.
    pub bodies: HashMap<Id, Body>,
    /// The sounds and the visual effects triggers can play, by id.
    pub sounds: HashSet<Id>,
    pub vfx: HashSet<Id>,
    /// What each template's things are, by template, for the technologies
    /// and operations that work only on some.
    pub kinds: HashMap<Id, tgdata::Kind>,
    /// Whether sides' objectives are kept in order of their text.
    pub sort_objectives: bool,
    /// The difficulty levels, easiest first, and the match's, which
    /// triggers compare by their place in that order.
    pub difficulties: Vec<Id>,
    pub difficulty: Option<Id>,
    /// The special operations that bear on supply, by id.
    pub operations: HashMap<Id, tgdata::Operation>,
    /// How far each of `operations` reaches from where it's used, by id,
    /// which counts only when a trigger uses one.
    pub operation_ranges: HashMap<Id, f32>,
    /// What a click can give each of `operations` on, by id; one missing
    /// takes anything.
    pub operation_targets: HashMap<Id, tgdata::Targets>,
    /// What those operations summon that can't move, such as a crate, by
    /// template, each standing anywhere and owned by nobody.
    pub drops: HashMap<Id, tgmap::Building>,
    /// What each of `operations` puts down first where it's used, by id,
    /// each standing anywhere and owned by nobody.
    pub markers: HashMap<Id, Vec<tgmap::Building>>,
    /// What each template that can be built puts up, as its site starts.
    pub buildable: HashMap<Id, tgmap::Building>,
    /// The templates whose buildings face the default way when they're
    /// built, however they were aimed.
    pub axis_locked: HashSet<Id>,
    /// The templates whose things keep to the tile grid.
    pub tile_locked: HashSet<Id>,
    /// How far beyond its footprint a building being built needs clear
    /// ground.
    pub building_padding: f32,
    /// What a short-range route round what's near a unit keeps to.
    pub short_routes: crate::short_route::ShortRoutes,
    /// The health each template's buildings lose a second from when
    /// they're put on the map, by template.
    pub decays: HashMap<Id, f32>,
    /// And the health they gain, while not under siege.
    pub regrowths: HashMap<Id, f32>,
    /// How each organization template stands with supply, by template.
    /// Organizations of those without it are never in or out of supply.
    pub logistics: HashMap<Id, tgdata::Logistics>,
    /// The nation each organization template is of, by template.
    pub nations: HashMap<Id, Id>,
    /// How many badges each nation's HQs draw from, by nation.
    pub badges: HashMap<Id, usize>,
    /// The share of its health each template gets back a second in
    /// supply, by template.
    pub resupply_rates: HashMap<Id, f32>,
    /// The share of its health a lone unit of each template loses a second
    /// out of supply while its side can't pay its upkeep, by template.
    pub unit_shortfall_damage: HashMap<Id, f32>,
    /// Whether a regiment may resupply doing each activity, by the
    /// [`World::activity`](crate::World::activity) naming it. One not
    /// listed allows it.
    pub resupplying: HashMap<Id, bool>,
    /// The states whose type is `busy`, which changes what a building in
    /// one offers.
    pub busy_states: HashSet<Id>,
    /// Each state's priority, which of a thing's states shows as what
    /// it's doing; 0 for one not listed.
    pub state_priorities: HashMap<Id, i32>,
    /// What each state has a regiment in it do. One not listed allows
    /// nothing and leaves it as aggressive as its formation.
    pub conducts: HashMap<Id, tgdata::Conduct>,
    /// The organization templates each building template recruits, which are
    /// those that can attach to it as an HQ.
    pub recruit_lists: HashMap<Id, Vec<Id>>,
    /// Every hero a side could hold, in the order they're defined.
    pub heroes: Vec<tgdata::Hero>,
    /// The group of each faction's templates, by faction id, which tells
    /// which heroes are theirs.
    pub faction_groups: HashMap<Id, Id>,
    /// What those organization templates raise, by template, each standing
    /// anywhere and owned by nobody.
    pub raisable: HashMap<Id, tgmap::Organization>,
    /// The aircraft that flies in each organization template that's
    /// delivered, by template.
    pub airlifts: HashMap<Id, tgdata::Airlift>,
    /// The boat that carries each template ashore, for those carried by
    /// one, by template.
    pub sealifts: HashMap<Id, tgdata::Sealift>,
    /// The transport each template that's carried to where it's recruited
    /// names, flown or not, by template.
    pub transports: HashMap<Id, Id>,
    /// What each building with a stock of aircraft keeps and sends out,
    /// by template.
    pub airfields: HashMap<Id, tgdata::Airfield>,
    /// The templates whose things fly.
    pub flying: HashSet<Id>,
    /// How each template that flies flies, by template.
    pub aircraft: HashMap<Id, tgdata::Aircraft>,
    /// What a building's aircraft are rebuilt and repaired at while it's
    /// under siege, as a share of the usual.
    pub denizen_siege_rate: f32,
    /// How many times as fast a scripted scene plays while it's skipped.
    pub film_speed: f32,
    /// The slowest and fastest a trigger can set the game speed to, times
    /// normal, outside a scripted scene; during one the fastest is
    /// `film_speed`.
    pub game_speeds: [f32; 2],
    /// How each template falls when it's dropped, by template.
    pub falls: HashMap<Id, tgdata::Fall>,
    /// World units a second each second that what falls gains.
    pub gravity: f32,
    /// How much of its speed times gravity an aircraft shot down gains in
    /// sinking speed each second.
    pub plane_fall_tweak: f32,
    /// Seconds commissioning an organization of each template takes, by
    /// template.
    pub recruit_times: HashMap<Id, f32>,
    /// What each template that researches lists, in its menu's order, by
    /// template id.
    pub research_lists: HashMap<Id, Vec<tgdata::Research>>,
    /// The technologies each building template gives its side while the
    /// side holds one, for those that give any.
    pub granted: HashMap<Id, Vec<Id>>,
    /// The experience every side with a faction gains a second.
    pub experience_per_second: f32,
    /// How far each template sees, by template.
    pub sights: HashMap<Id, tgdata::Sight>,
    /// The templates whose things are props.
    pub props: HashMap<Id, tgmap::PropTemplate>,
    /// What the map's triggers make that's a building, by template, each
    /// standing anywhere and owned by nobody.
    pub made_buildings: HashMap<Id, tgmap::Building>,
    /// The seconds each animation of each template's character takes, by
    /// template and the animation's ids, for triggers to have its things
    /// play. A look's own animation of the same ids may take another time.
    pub animations: HashMap<Id, HashMap<Id, f32>>,
    /// The blocking shape of each organization template, which it needs
    /// room for where it's made.
    pub organization_shapes: HashMap<Id, tgdata::Shape>,
    /// The templates whose organizations are numbered, as are the buildings
    /// standing in their organizations.
    pub numbered: HashSet<Id>,
    /// The templates whose things keep their side in the match, as every
    /// organization does.
    pub sustaining: HashSet<Id>,
    /// Whether the sides of a team win and lose together.
    pub team_victory: bool,
    /// The percentage of the map's cities a team wins by holding; 0 for
    /// no such win.
    pub city_victory_ratio: u32,
}

/// How AA and K2 both have their regiments' states, for worlds made
/// without the data.
fn stock_conducts() -> HashMap<Id, tgdata::Conduct> {
    let states = [
        // Whether each entrenches, regains morale, leaves its group and is
        // aggressive.
        ("mind_attacking", false, false, false, Some(true)),
        ("mind_bombard", false, false, false, Some(true)),
        ("mind_building", false, false, false, Some(false)),
        ("mind_chasing", false, false, false, Some(true)),
        ("mind_engaged", false, false, false, Some(true)),
        ("mind_guarding", true, true, false, Some(true)),
        ("mind_reforming", false, true, false, Some(true)),
        ("mind_repairing", false, false, false, Some(false)),
        ("mind_resting", true, true, false, None),
        ("mind_retreating", false, false, false, Some(false)),
        ("mind_routing", false, false, true, Some(false)),
    ];
    let conducts = states.map(|(id, entrenchable, morale, leaves, aggressive)| {
        let conduct = tgdata::Conduct {
            entrenchable,
            morale_replenish: morale,
            remove_from_group: leaves,
            aggressive,
        };
        (Id::from(id), conduct)
    });
    conducts.into()
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            seed: 0,
            tick: crate::TICK,
            terrain_rules: Default::default(),
            packing: HashMap::new(),
            requires: HashMap::new(),
            economies: HashMap::new(),
            sellable: HashSet::new(),
            tributable: HashSet::new(),
            counted_buildings: HashSet::new(),
            constructed: HashSet::new(),
            ranked_with_regiments: HashSet::new(),
            uncommanded: HashSet::new(),
            untold: HashSet::new(),
            economy: Default::default(),
            supplies: HashMap::new(),
            supply_rules: Default::default(),
            guard_rules: Default::default(),
            explore_rules: Default::default(),
            map_analysis_rules: Default::default(),
            rampages: Default::default(),
            guard_zones: HashMap::new(),
            flares: HashMap::new(),
            most_flares: 5,
            remains: HashMap::new(),
            stances: HashMap::new(),
            animation_sets: HashMap::new(),
            damage_filters: HashMap::new(),
            morale_rules: Default::default(),
            morale_values: HashMap::new(),
            morale_breakpoints: HashMap::new(),
            morale_effects: HashMap::new(),
            entrenchment: Default::default(),
            combat_value_rules: Default::default(),
            combat_profiles: HashMap::new(),
            combat_means: Default::default(),
            combat_effects: HashMap::new(),
            property_types: HashMap::new(),
            formation_effects: HashMap::new(),
            group_formations: HashMap::new(),
            broken_effects: HashMap::new(),
            formation_types: HashMap::new(),
            broken_types: HashMap::new(),
            type_slots: Default::default(),
            efficiency_rates: [0.01, 0.02],
            catchup_speed: 1.75,
            reattach_seconds: 2.0,
            teleport_seconds: 10.0,
            unreachable_seconds: 5.0,
            banner_catchup_floor: 0.5,
            group_zone_range_min: 18.0,
            group_speed_minimum: 1.0,
            group_supply_zone_buffer: 5.0,
            move_fail_seconds: 5.0,
            formationless_states: HashSet::new(),
            leg_reach: 0.1,
            recruit_search_step: 0.5,
            experience_gains: Default::default(),
            experience_levels: HashMap::new(),
            siege_seconds: 7.0,
            kill_credit_seconds: 2.0,
            attacker_bonus: 0.5,
            trigger_flare_priority: 20000.0,
            attack_target_first: true,
            pursuit_reach: 0.6,
            reveal_attacker: true,
            capture_health: 0.3,
            restore_health: 0.1,
            engage_reaction: 0.3,
            candidates_kept: 1.0,
            supply_effects: HashMap::new(),
            economy_effects: HashMap::new(),
            enchantment_types: HashMap::new(),
            property_requires: HashMap::new(),
            kept_from_members: HashSet::new(),
            not_disposable: HashMap::new(),
            properties: HashMap::new(),
            suns: HashMap::new(),
            ability_definitions: HashSet::new(),
            weapons: HashMap::new(),
            bodies: HashMap::new(),
            sounds: HashSet::new(),
            vfx: HashSet::new(),
            kinds: HashMap::new(),
            sort_objectives: true,
            difficulties: Vec::new(),
            difficulty: None,
            operations: HashMap::new(),
            operation_ranges: HashMap::new(),
            operation_targets: HashMap::new(),
            drops: HashMap::new(),
            markers: HashMap::new(),
            buildable: HashMap::new(),
            axis_locked: HashSet::new(),
            tile_locked: HashSet::new(),
            building_padding: tgmap::BUILDING_PADDING,
            short_routes: crate::short_route::ShortRoutes::default(),
            decays: HashMap::new(),
            regrowths: HashMap::new(),
            logistics: HashMap::new(),
            nations: HashMap::new(),
            badges: HashMap::new(),
            resupply_rates: HashMap::new(),
            unit_shortfall_damage: HashMap::new(),
            resupplying: HashMap::new(),
            busy_states: HashSet::new(),
            state_priorities: HashMap::new(),
            conducts: stock_conducts(),
            recruit_lists: HashMap::new(),
            heroes: Vec::new(),
            faction_groups: HashMap::new(),
            raisable: HashMap::new(),
            airlifts: HashMap::new(),
            sealifts: HashMap::new(),
            transports: HashMap::new(),
            airfields: HashMap::new(),
            flying: HashSet::new(),
            aircraft: HashMap::new(),
            denizen_siege_rate: 0.25,
            film_speed: 16.0,
            game_speeds: [0.25, 4.0],
            falls: HashMap::new(),
            gravity: 49.05,
            plane_fall_tweak: 0.005,
            recruit_times: HashMap::new(),
            research_lists: HashMap::new(),
            granted: HashMap::new(),
            experience_per_second: 0.0,
            sights: HashMap::new(),
            props: HashMap::new(),
            made_buildings: HashMap::new(),
            animations: HashMap::new(),
            organization_shapes: HashMap::new(),
            numbered: HashSet::new(),
            sustaining: HashSet::new(),
            team_victory: true,
            city_victory_ratio: 0,
        }
    }
}

/// What a template's things stand on, and the ground they take up whether
/// or not they block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    pub shape: tgdata::Shape,
    /// It floats, so stands on water rather than land.
    pub water: bool,
    /// Nothing gets in its way where it's put.
    pub ethereal: bool,
}
