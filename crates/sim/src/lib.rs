//! The rules of the game, played out with no rendering so that it can run
//! headless.
//!
//! A *match* is one play of a map: a *match setup* (the map, its players and
//! their nations, teams and rules) once it's running. Each *player* is a side
//! in it, controlled by a person or an AI.

mod abilities;
mod airfields;
mod areas;
mod astray;
mod attach;
mod badges;
mod bombard;
mod bumping;
mod capture;
mod cheats;
mod combat;
mod commands;
mod companies;
mod computer;
mod construction;
mod dealt;
mod deaths;
mod delivery;
mod denizens;
mod designs;
mod disposal;
pub mod economy;
mod efficiency;
mod enchantments;
mod engagement;
mod entrenchment;
mod experience;
mod explore;
mod flares;
mod fog;
mod follow;
mod geometry;
mod giving;
mod groups;
mod guard;
mod hash;
mod heroes;
mod lairs;
mod making;
mod markers;
pub mod metagame;
mod militia;
mod morale;
mod motion;
mod movement;
mod notices;
mod objectives;
mod operations;
mod outcome;
mod packing;
pub mod path;
mod production;
mod properties;
mod props;
mod queue;
mod rampaging;
mod remains;
mod research;
mod resume;
mod rules;
mod schedule;
mod scoring;
mod scripted;
mod sealift;
mod setup;
mod short_route;
mod sieges;
mod stances;
pub mod states;
mod stepping;
mod strikes;
mod summons;
mod sunlight;
mod supply;
mod targets;
mod terrain;
#[cfg(test)]
mod testing;
pub mod timings;
use timings::timed;
mod structures;
mod told;
mod towns;
mod triggers;
mod upgrades;
mod value;
mod views;
mod walk_out;
mod walls;
mod workers;
mod yards;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f32::consts::TAU;

use data::{DeployPoints, Fighter, Id, Shape, Turret, Weapon};
use map::{Domain, Obstacle, Pathing, TerrainIndex, Tile, Unpacks};

pub(crate) use geometry::{
    ahead, at_angle, bearing, bounding_radius, cross, displacement, distance, dot, heading, lerp,
    normalised, onto_map, rotated, squared_distance, turn_between, within, within_strictly, wrap,
};

pub use airfields::{
    AirAim, Airbase, Attitude, Berth, Job, SavedAir, SavedGroup, SavedJob, SavedPhase, SavedSortie,
    SavedStock, Sortie, Stage,
};
pub use attach::Hq;
pub use badges::Badge;
pub use bombard::{Bombardment, Shelled};
pub use bumping::Blocker;
pub use cheats::Cheat;
pub use combat::{ShotAt, Struck, UseKind};
pub use computer::{Batch, ComputerPlayer, Gap, Idle, Pacing, Planner, Turns};
pub use dealt::{Dealing, Dealt};
pub use deaths::Death;
pub use delivery::{Delivery, Descent, SavedRun};
pub use denizens::Housed;
pub use designs::Design;
pub use economy::{Balance, Change, EconomyEffect, Ledger, Limit, Treasury};
pub use experience::{Commander, Operated, SpecialOp};
pub use explore::Explore;
pub use flares::{Flare, FlareAim, TEAM_FLARES};
pub use fog::{Fog, Seen};
pub use giving::Asked;
pub use groups::Group;
use hash::{Digest, Hasher, digest};
pub use heroes::Pooled;
pub use making::made_templates;
pub use map::{Outcome, Player, Relation, Team};
pub use morale::Mind;
pub use motion::{Halted, Motion};
pub use movement::Moved;
pub use notices::{EconomyShown, Notice};
pub use objectives::{Objective, Objectives, Standing};
pub use outcome::Fate;
pub use properties::Held;
pub use props::Prop;
pub use queue::{Aimed, Marked};
pub use rampaging::Rampaging;
pub use remains::Remains;
pub use research::{Granted, Lacking, Researchable, Source};
pub use rules::{Body, Rules};
pub use schedule::{
    Action, CHAT_LONGEST, Channel, Diverged, Given, Pausing, Record, SPEEDS, Schedule, Votes,
};
pub use scoring::{Favored, Tally};
pub use sealift::SavedTrip;
use serde::{Deserialize, Serialize};
pub use short_route::ShortRoutes;
pub use stepping::Stop;
pub use strikes::{Incoming, Watch};
pub use summons::Summoned;
pub use sunlight::Colours;
pub use supply::{Bombarder, Supplying};
pub use targets::TypeSlots;
pub use triggers::{
    BannerText, Counter, DimmerChange, Scripted, Shown, Speech, SunChange, Switch, Triggers,
};
pub use upgrades::Upgrading;
pub use value::CombatMeans;
pub use views::{Pace, Slide, View, ViewMove};
pub use walk_out::Walkers;
pub use yards::Yard;

/// Game seconds a tick lasts where the data doesn't say: a match's own is
/// [`World::step`].
pub const TICK: f32 = 0.0625;

/// Game seconds [`World::landings`] keeps each landing for.
pub const LANDINGS_KEPT: f32 = 5.0;

/// A shot's projectile, flying to where it lands.
#[derive(Debug, Clone)]
pub struct Projectile {
    /// What fired it, if that's known: a saved one's shooter may not be in
    /// the save.
    pub from: Option<Target>,
    /// The player it belongs to, its shooter's as it fired.
    pub by: u32,
    /// The index of its weapon among its shooter's, if it's known.
    pub weapon: Option<usize>,
    /// The weapon, which outlives its firer once fired.
    shot: Weapon,
    /// Its main damage, fixed as it was fired: before attack efficiency,
    /// which is its shooter's as it lands.
    pub damage: f32,
    /// What it was fired at; none for a spot on the ground.
    pub target: Option<Target>,
    /// Where it set off from.
    pub set_off: [f32; 2],
    /// Where it lands.
    pub at: [f32; 2],
    /// The game time it lands on.
    pub lands: f32,
    /// The game time it was fired on.
    pub fired: f32,
    /// Whether it was fired as bombardment.
    bombard: bool,
    /// The thing id of the saved shell it carries on from, if it does: a
    /// save writes it back over that shell's record, under the same id.
    pub saved_as: Option<u32>,
}

impl Projectile {
    /// The weapon that fired it.
    pub fn shot(&self) -> &Weapon {
        &self.shot
    }

    /// Whether it was fired as bombardment.
    pub fn bombard(&self) -> bool {
        self.bombard
    }
}

/// A projectile that has landed.
#[derive(Debug, Clone, PartialEq)]
pub struct Landing {
    /// The game time it landed.
    pub time: f32,
    /// The game time it was due to land, which tells it from the others
    /// that were in flight ([`Projectile::lands`]).
    pub lands: f32,
    pub from: Option<Target>,
    /// The player it belonged to.
    pub by: u32,
    pub weapon: Option<usize>,
    /// The weapon that fired it.
    pub shot: Weapon,
    /// What it landed on: the thing it was fired at, else the spot
    /// it landed on.
    pub target: ShotAt,
    pub at: [f32; 2],
    /// The things its shot was applied to.
    pub applied: Vec<Target>,
}

/// How near a moving unit comes to an enemy to run into it.
pub const CONTACT: f32 = 1.5;

/// How near where it was going a unit has to stop to have arrived, and how
/// near on a move that has to end right there, such as to unpack.
pub const ARRIVAL_REACH: f32 = 0.5;

pub const EXACT_REACH: f32 = 0.1;

/// Game seconds between the once-a-second looks at things.
pub(crate) const BEAT: f32 = 1.0;

/// Whether the step starting at game time `time` and lasting `step` holds a
/// whole number of `every` seconds after `from`, `from` itself aside.
/// Counted at both its ends, so that rounding in a step `f32` can't hold
/// exactly never has one fall in two steps or none.
pub(crate) fn falls_due(time: f32, step: f32, from: f32, every: f32) -> bool {
    let passed = |t: f32| ((t - from) / every).ceil().max(1.0);
    passed(time + step) > passed(time)
}

/// Whether the step starting at game time `time` and lasting `step` holds a
/// turn of the thing at `i` of those looked at every `every` seconds. Each
/// thing's turns are put off by a whole number of ticks of its own,
/// so the looks are spread out. Counted as [`falls_due`] does.
pub(crate) fn staggered(time: f32, step: f32, i: usize, every: f32) -> bool {
    let spread = (every / step).round().max(1.0) as usize;
    let offset = (i % spread) as f32 * step;
    let passed = |t: f32| ((t + offset) / every).ceil();
    passed(time + step) > passed(time)
}

/// The share of the distance left that what's pursued may drift from where
/// its pursuer is headed before the pursuer plans again: the sine of 22.5°
/// ([combat#attack-thing]).
///
/// [combat#attack-thing]: ../../../docs/spec/combat.toml
pub const PURSUIT_DRIFT: f32 = 0.3827;

/// Whether `headed` is more than [`PURSUIT_DRIFT`] off `goal` for something
/// at `from`.
fn drifted(headed: [f32; 2], goal: [f32; 2], from: [f32; 2]) -> bool {
    distance(headed, goal) > PURSUIT_DRIFT * distance(from, goal)
}

/// A match in progress.
#[derive(Clone)]
pub struct World {
    pub sides: Sides,
    pub pathing: Pathing,
    /// The patches of ground computer players plan over, which never
    /// change.
    pub regions: std::sync::Arc<map::Regions>,
    /// What the match is played by: see [`World::rules`].
    pub(crate) rules: Rules,
    /// The terrain under each tile, for what it does to those on it.
    pub tile_terrains: map::TileTerrains,
    pub organizations: Vec<Organization>,
    pub units: Vec<Unit>,
    pub buildings: Vec<Building>,
    /// The aircraft bringing organizations in, and those that have gone.
    pub deliveries: Vec<Delivery>,
    /// The boats bringing organizations ashore, and those that have gone.
    pub boats: Vec<sealift::Boat>,
    /// The queues of lone units that recruit, such as battleships.
    pub yards: Vec<Yard>,
    /// The aircraft airfields have sent out, and those that are back or
    /// gone.
    pub sorties: Vec<Sortie>,
    /// The wave the next planes sent out together share.
    next_wave: u32,
    /// How many times a unit has come onto other tiles than it was on.
    arrivals: u32,
    /// The obstacles that aren't buildings, such as trees and rocks.
    pub scenery: Vec<Obstacle>,
    /// The buildings and scenery that block, as last listed by tile.
    statics: bumping::StaticsKept,
    /// The sight-givers and markers placed and made, those gone included.
    pub props: Vec<Prop>,
    /// The scenery still standing that a building going up clears away,
    /// as [`map::Map::clearable`] has it.
    pub clearable: Vec<(u32, Obstacle)>,
    /// The ids of the scenery buildings have cleared away, in the order
    /// they went.
    pub cleared: Vec<u32>,
    /// Each side's grants of technologies, by player id, oldest first.
    pub technologies: BTreeMap<u32, Vec<Granted>>,
    /// The copies of properties triggers have taken from things.
    pub(crate) lost: Vec<properties::Lost>,
    /// The objectives each side holds, by player id.
    pub objectives: BTreeMap<u32, Objectives>,
    /// The heroes each side holds, by player id.
    pub pools: BTreeMap<u32, Vec<heroes::Pooled>>,
    /// The map's triggers, and where each stands.
    pub triggers: Triggers,
    /// Where the sun started from, which triggers change.
    pub(crate) sunlight: sunlight::Sunlight,
    /// Where each side stands in the match, by player id.
    pub fates: BTreeMap<u32, Fate>,
    /// Whether the match is over: every side's outcome is decided, though
    /// play carries on.
    pub over: bool,
    /// What sides own that's neither an organization nor a building but may
    /// still add to their economy, such as where they start: each owner
    /// and template.
    pub holdings: Vec<(u32, Id)>,
    /// The settlements, which stay for as long as their centres do.
    pub settlements: Vec<map::Settlement>,
    /// The zones the map claims for good, as [`map::Map::claims`].
    pub claims: Vec<map::Claim>,
    /// Each side's money, by player id.
    pub treasuries: BTreeMap<u32, Treasury>,
    /// The experience of each side with a faction, by player id.
    pub commanders: BTreeMap<u32, Commander>,
    /// The special operations carried out in the last [`LANDINGS_KEPT`]
    /// seconds, oldest first, for what shows them to find.
    pub operated: Vec<Operated>,
    /// The statistics kept for each side but the independent ones, by
    /// player id.
    pub tallies: BTreeMap<u32, Tally>,
    /// The game time each side whose minimap has its fog lifted has it until.
    pub reveals: BTreeMap<u32, f32>,
    /// Whether the no-waiting cheat is on, for every side.
    pub no_wait: bool,
    /// Strikes on their way.
    pub incoming: Vec<Incoming>,
    /// Ground sides are shown for a while.
    pub watches: Vec<Watch>,
    /// What special operations have put on the map.
    pub summoned: Vec<Summoned>,
    /// The flares sides have placed and that are still there, oldest
    /// first.
    pub flares: Vec<Flare>,
    /// Which tiles are of the map's main land, once first asked.
    pub(crate) main_land: std::sync::OnceLock<Vec<bool>>,
    /// What sides have been told: see [`World::take_notices`].
    pub(crate) notices: Vec<Notice>,
    /// The deaths of the last few seconds: see [`World::recent_deaths`].
    pub(crate) deaths: Vec<Death>,
    /// How many deaths came before those kept.
    pub(crate) deaths_before: u64,
    /// What hits have taken and heals given lately: see [`World::dealt`].
    pub(crate) dealt: Vec<Dealt>,
    /// How many of those came before those kept.
    pub(crate) dealt_before: u64,
    /// The last request for money each side made of each ally, by the ally
    /// asked and then the side asking: see [`World::requests_of`].
    pub(crate) requests: BTreeMap<(u32, u32), giving::Request>,
    /// The number of the last request each side made for each thing, by
    /// the ally asked and then the side asking: see
    /// [`World::things_asked_of`].
    pub(crate) things_asked: BTreeMap<(u32, u32, Piece), u64>,
    /// What each side sees of the map.
    pub fog: Fog,
    /// How long its ticks have taken, for finding what's slow.
    pub timings: timings::Timings,
    /// Steps played: ticks, paused or not.
    pub steps: u64,
    /// Game seconds since the match began.
    pub time: f32,
    /// Whether defending buildings have had their first look round, which
    /// stands for the map loading.
    loaded: bool,
    /// Projectiles on their way.
    pub flying: Vec<Projectile>,
    /// The uses things have been told to make, waiting on their turrets.
    pub(crate) told: Vec<told::Told>,
    /// Projectiles that landed in the last [`LANDINGS_KEPT`] seconds, oldest
    /// first, for what shows them to find.
    pub landings: Vec<Landing>,
    /// The regiments ordered as one, timed together.
    pub groups: Vec<Group>,
    /// The id the next group is given.
    next_group: u32,
    /// The group last made for each player's selection group, by player
    /// and [`Command::Group`]'s selection.
    last_groups: BTreeMap<(u32, Option<u8>), u32>,
    /// The last number each side has given a numbered template, by side
    /// and template.
    numbers: BTreeMap<(u32, Id), u32>,
    /// An id no object has yet.
    next_id: u32,
    /// When each thing that didn't join its side as it was made did, by id:
    /// see [`World::organization_joined`].
    joins: BTreeMap<u32, u64>,
    /// An id no commission has yet.
    next_commission: u32,
    /// What the next [`World::chance`] is drawn from: 32 bits, so a save
    /// keeps all of it.
    rng: u32,
    /// The badge each HQ holds, by its organization's object id.
    badges: BTreeMap<u32, Badge>,
    /// The work each building has for the workers living in it, by its id.
    jobs: BTreeMap<u32, denizens::Jobs>,
    /// What each lair has been up to, by its id.
    dens: BTreeMap<u32, lairs::Den>,
    /// The tile each thing that sees is on, by its id, of those near a
    /// settlement marker; none until they've first been looked for.
    by_markers: Option<BTreeMap<u32, map::Tile>>,
    /// The ids of the settlements under siege; none until they've first
    /// been looked for.
    sieges: Option<BTreeSet<u32>>,
    /// The way each settlement goes round its walls, by its id, once it has.
    wall_rounds: BTreeMap<u32, walls::Round>,
    /// What stood at each settlement's wall places, by its id, when its
    /// corners were last seen to.
    walls_seen: BTreeMap<u32, Vec<Option<(u32, Id)>>>,
}

#[derive(Clone)]
pub struct Organization {
    /// Its object's id in the map.
    pub id: u32,
    pub template: Id,
    /// What it's been told to do beyond its [`Order`], which a new
    /// order drops.
    pub task: Task,
    /// The number its name is given, for one of a numbered template: see
    /// [`Rules::numbered`].
    pub number: Option<u32>,
    /// The owning [`Player::id`], the only one it takes orders from.
    pub owner: u32,
    /// Whether it was marked, as it was made, as one no player commands,
    /// even its owner ([selection#uncommanded-things]).
    ///
    /// [selection#uncommanded-things]: ../../../docs/spec/selection.toml
    pub uncommanded: bool,
    /// For a company of those who live in a building, what it goes by.
    pub housed: Option<Housed>,
    /// Indices into [`World::units`].
    pub units: Vec<usize>,
    /// Its slowest member's, which they all keep to so as to stay together.
    pub speed: f32,
    /// The group it's in, by [`Group::id`].
    pub group: Option<u32>,
    /// The speed its group hands it to arrive with the rest, while it does.
    group_speed: Option<f32>,
    /// Whether it was inside its group's zone when its group last looked,
    /// and so takes part in its timing.
    taking_part: bool,
    /// Where it stands, or is headed: its members take their places in the
    /// formation around it.
    pub position: [f32; 2],
    /// Its own position, which follows its leader's.
    pub banner: Banner,
    /// The game time at which that last crossed from one tile to
    /// another, or it was made.
    pub crossed: f32,
    /// The way it faces, or will once there.
    pub facing: [f32; 2],
    pub formations: Vec<map::Formation>,
    /// Index into `formations` of the one it's been put in.
    pub formation: usize,
    /// Index into `formations` of the one it fights in once engaged.
    pub combat: Option<usize>,
    /// Index into `formations` of the one it retreats in.
    pub retreat: Option<usize>,
    /// How far from where it stands it takes on enemies that fire on it.
    pub operational_range: f32,
    /// Its zone of control's radius.
    pub control_range: f32,
    pub order: Order,
    /// The enemies it's engaged with. While there are any it holds its
    /// ground against them.
    pub engaged: Vec<Piece>,
    /// The tier each enemy it's engaged with had as it joined the
    /// engagement, which decides what it hands its units.
    joined_tiers: Vec<(Piece, u8)>,
    /// For a packed building, such as a supply truck, what it unpacks into.
    pub unpacks: Option<Unpacks>,
    /// The place in `units` of its layout's primary slot, whose member
    /// unpacks it, for a layout that has one.
    pub primary: Option<usize>,
    /// The property of the slot of each place in `units`, such as
    /// `captain`, which its member holds; none where its layout doesn't
    /// say.
    pub slots: Vec<Id>,
    /// Whether its layout has a locked slot it names a unit type with a
    /// bombarding weapon for, which has it shell what it's told to attack.
    pub locked_bombard: bool,
    /// The unit type that stands for it in a group's order: see
    /// [`map::Organization::foremost`].
    pub foremost: Option<Id>,
    /// The unit in each of its layout's slots: see
    /// [`map::Organization::design`].
    pub design: Option<Vec<Option<Id>>>,
    /// The building it unpacked into, by index into [`World::buildings`].
    pub unpacked_into: Option<usize>,
    /// For a packed building, the share of its full health the building
    /// had as it packed, which it unpacks with whatever befalls the truck:
    /// 1 for one that never was a building.
    pub packed_health: f32,
    /// The HQ it's attached to, by its organization's object id.
    pub hq: Option<u32>,
    /// Whether it was in supply at its last look.
    pub in_supply: bool,
    /// The health built up towards replacing the member in each place,
    /// for those lost or yet to arrive.
    pub replacing: Vec<f32>,
    /// What has bombarded it lately, which keeps it out of supply.
    pub bombarded: Vec<Bombarder>,
    /// The last hit an enemy dealt any of its members.
    pub struck: Option<Struck>,
    /// Where each member stood from its leader when it last broke
    /// formation, on the map's own axes, kept while it has none.
    pub broken_places: Vec<[f32; 2]>,
    /// Each thing of the enemies it left a fight with for an order, with
    /// the tiles under it that its control zone covered at its last look.
    /// Only coming into the zone again, onto another tile or by the zone
    /// newly covering one, has it take that thing on as being within its
    /// control range; standing where it was all along doesn't.
    pub left_behind: Vec<(Target, Vec<Tile>)>,
    /// What stood in its control zone at its last look, by the tiles of
    /// it each was on and whose it was: only what's come in since, onto a
    /// tile new to it, by the zone newly covering one or by changing sides, is taken
    /// on as being within its control range.
    pub zone_inside: BTreeMap<Target, Footing>,
    /// The properties it has for a time, such as an operation's.
    pub properties: Vec<Held>,
    /// Orders queued behind what it's doing, first first: see
    /// [`Command::Queued`].
    pub queue: Vec<Command>,
    /// Whether, rampaging, it's resting while it calls back its members
    /// that are away, which outlasts a break in its rampage.
    pub gathering: bool,
    /// Whether it's still being dropped: some of it yet to be let go, or
    /// to land.
    pub arriving: bool,
    /// The terrain it's on, as [`map::TileTerrains::get`] takes it.
    pub terrain: TerrainIndex,
    /// The properties that terrain gives it.
    pub terrain_properties: Vec<Id>,
    /// The game time it last settled to rest or guard, while it still is.
    pub settled: Option<f32>,
    /// Whether it's set off along a route of its own and isn't there yet.
    pub travelling: bool,
    /// While it isn't moving, what was near enough for its members to
    /// take on when it last looked, and the game time it looked.
    pub candidates: Option<(f32, Vec<Target>)>,
    /// While its leader is on its way along a route, where the route
    /// ends, at which the regiment turns and its members make for their
    /// places.
    pub route_end: Option<[f32; 2]>,
    /// While it's on its way, its own copy of the route its leader was
    /// handed, next point last, which it drops points from as the leader
    /// passes them.
    pub route: Vec<[f32; 2]>,
    /// While it's on its way, the way it faces: along the leg its leader
    /// is on.
    pub heading: Option<[f32; 2]>,
    /// How many times it's planned its move or sent its leader again.
    pub tries: u8,
    /// The game time it was given the move it's on.
    pub sent: f32,
    /// Whether it hands its members fresh routes at its next look, for an
    /// order given while it was on its way.
    pub hand_out: bool,
    /// When it looks at how its move is going.
    looks: Looks,
    /// Whether its leader, there already when handed the route's last leg,
    /// stands on it without using it up.
    leader_there: bool,
    /// The formation it last handed its members routes in; members joining
    /// on the way are handed copies only while it's still in it.
    pub moving_in: usize,
    /// The formation its player had chosen when it was last at rest.
    pub rested_in: usize,
    /// Whether, when it last checked, another regiment was engaging it
    /// without its engaging back.
    pub targeted: bool,
    /// For one on its own, the speed it was last given, which a rise in
    /// its top speed doesn't take it past until its next move.
    pub given_speed: f32,
    /// The speed it handed its members last tick.
    pub handed: f32,
    /// The place in `units` of the member that led it when last kept: see
    /// [`World::leader`], which answers for now.
    pub leader: Option<usize>,
    /// What it was doing when it last checked whether it's targeted.
    pub checked_as: Option<&'static str>,
    /// Whether its leader's route is only the first stage of a way too
    /// long to plan at once.
    pub stage: bool,
    /// On a stage of a move over areas, the area the stage heads for,
    /// which a leader sent again along the route keeps.
    stage_area: Option<u32>,
    /// Whether, come to rest, it's yet to send the members that didn't get
    /// to their places once more.
    pub resend_places: bool,
    /// The way it was sent to face, which it turns to once there, rather
    /// than along its route's last leg.
    pub turn_to: Option<[f32; 2]>,
    /// The properties it holds while it's entrenched, which it is while
    /// it has these.
    pub entrenched: Option<Vec<Id>>,
    /// Its morale, from 0 up to `morale_max`.
    pub morale: f32,
    /// The most morale it can have; 0 for one with no morale.
    pub morale_max: f32,
    /// What its morale has it doing.
    pub mind: Mind,
    /// Whether an enemy organization was engaging it at its last look at
    /// its morale.
    engaged_before: bool,
    /// The experience it's earned, which never goes down.
    pub experience: f32,
    /// The experience level it's reached, by index into its template's
    /// levels.
    pub level: usize,
    /// Whether it was engaging an enemy at its last look at its
    /// experience.
    engaging_before: bool,
    /// How hard it hits now, as a share of full strength, easing towards
    /// what its properties set.
    pub efficiency: f32,
}

/// An organization's own position, its leader's while it's on its way
/// anywhere: [movement](../../../docs/spec/movement.toml#regiment-position).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Banner {
    pub at: [f32; 2],
    /// Where it was a tick ago.
    previous: [f32; 2],
    /// Whether it's caught up with its leader since it set off, and moves
    /// with him from then on.
    with_leader: bool,
}

digest!(Banner { at, with_leader } skip { previous });

/// When an organization looks at how its move is going, and its members
/// at keeping their places: [movement](../../../docs/spec/movement.toml#regiment-look-times).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Looks {
    /// The game time of its next look, which each look sets; until its first,
    /// it looks on a second of its own, so organizations' looks are
    /// spread out.
    next: Option<f32>,
    /// The game time it last looked.
    last: Option<f32>,
}

digest!(Looks { next, last });

impl Looks {
    /// Has the next look come at the first chance.
    pub(crate) fn bring_on(&mut self) {
        self.next = Some(0.0);
    }
}

/// An organization's order to put up a building where it's going.
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub template: Id,
    pub at: [f32; 2],
    /// The way the building will face, a unit vector.
    pub facing: [f32; 2],
}

/// An organization's order to keep a post: it comes back to it after every
/// fight, and beside something goes after whoever is fighting that.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guard {
    /// What it guards, for one that isn't guarding a place.
    pub of: Option<Piece>,
    /// Where it rests: the place, or a point beside what it guards.
    pub post: [f32; 2],
    /// The way it turns to there: away from what it guards, or as
    /// ordered; without one it faces the way it got there, as after a move.
    pub facing: Option<[f32; 2]>,
    /// Where what it guards stood when the post was last worked out.
    from: [f32; 2],
    step: Step,
    /// An intruder it found no way to, and the game time it tries for it again,
    /// standing meanwhile.
    unreachable: Option<(Piece, f32)>,
}

/// How far a guard has got toward its post since it last fought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Unsent,
    Sent,
    /// As near as it can get.
    Arrived,
    /// Standing where it is, as the nearest intruder is one it can't
    /// attack.
    Held,
}

/// What an organization's been told to do beyond its [`Order`], and how
/// that's going: all of it dropped for the next order it takes.
#[derive(Clone, Default)]
pub struct Task {
    /// While it's pursuing a single unit rather than the whole of the
    /// enemy's regiment, that unit, by index into [`World::units`].
    pub quarry: Option<usize>,
    /// Whether its pursuit was a move onto the enemy, which it approaches
    /// as a plain move: in the formation it was put in, only as aggressive
    /// as that is, and showing as moving.
    pub onto_enemy: bool,
    /// The siege its pursuit is, while what it's after belongs to an
    /// enemy's settlement.
    pub(crate) siege: Option<sieges::Siege>,
    /// The speed a trigger's move order set it going at, below its top
    /// speed, until that move's over.
    ordered_speed: Option<f32>,
    /// What it was moved onto, which it keeps near until it's given
    /// another order.
    pub follow: Option<Piece>,
    /// The flare, by its id, it was moved onto or posted beside, whose
    /// going ends that order.
    pub on_flare: Option<u32>,
    /// The guard it's keeping, until it's given another order.
    pub guard: Option<Guard>,
    /// What it's exploring around, until it's given another order.
    pub explore: Option<Explore>,
    /// Its rampage, while it's on one.
    pub rampage: Option<Rampaging>,
    /// The building it's on its way to put up, until it's started it.
    pub build: Option<Build>,
    /// What it's raising or repairing, until that's done or it's given
    /// another order.
    pub mending: Option<Piece>,
    /// Whether its last look found what it's mending within its reach and
    /// in its control zone, which sets its members to work
    /// ([construction#closing-in-reach]).
    ///
    /// [construction#closing-in-reach]: ../../../docs/spec/construction.toml
    pub at_work: bool,
    /// Where it was headed and how it was to face there when it engaged,
    /// to carry on once it's done.
    resume: Option<([f32; 2], [f32; 2])>,
    /// Whether that was a move under way, not somewhere it already stood.
    held_up: bool,
    /// A move it was given while standing, which it plans at its next look
    /// and until then leaves it as it was.
    pub pending: Option<Pending>,
    /// Where it's on its way to unpack, and the way the building will
    /// face there.
    pub unpack_at: Option<([f32; 2], [f32; 2])>,
    /// How many times, once at the spot, it's told its packed building to
    /// unpack there and been refused for want of room; none till it's there.
    unpack_again: Option<u8>,
    /// For one just put out by a building, the building's rally point, to
    /// move on to once it's rolled out.
    pub rally: Option<[f32; 2]>,
    /// The bombard order it's carrying out, while it is.
    pub bombard: Option<Bombardment>,
    /// Whether it's carrying out an order to bombard, which makes its
    /// shots bombardment.
    pub bombarding: bool,
    /// The enemy organization it's broken off a fight to run after, out of
    /// formation, as that pulled back out of its control zone: what its
    /// attack order is on, or what the first order in its queue is
    /// ([combat#chase-attack-target-only]).
    ///
    /// [combat#chase-attack-target-only]: ../../../docs/spec/combat.toml
    pub chased: Option<usize>,
    /// While it chases what a queued order is on, what
    /// [`resume`](Self::resume) held for the order that interrupted, kept
    /// from counting as somewhere it's on its way to until the chase ends.
    put_off: Option<([f32; 2], [f32; 2])>,
}

impl Organization {
    /// The unit in its layout's primary slot, alive or not, for a layout
    /// that has one: for who leads it, see [`World::leader_unit`].
    pub fn primary_unit(&self) -> Option<usize> {
        self.primary.map(|p| self.units[p])
    }

    /// Each member's place in the formation it's in now.
    pub fn offsets(&self) -> &[[f32; 2]] {
        &self.formations[self.current_formation()].offsets
    }

    /// The formation it's in now, if it has any.
    pub(crate) fn formation_now(&self) -> Option<&map::Formation> {
        self.formations.get(self.current_formation())
    }

    /// Where the unit at `u` is among its members, if it's one.
    pub fn slot_of(&self, u: usize) -> Option<usize> {
        self.units.iter().position(|&m| m == u)
    }

    /// The member at `p`'s place in the formation it's in now, from its
    /// position: the formation's offset for it as written, but the
    /// position itself for its leader and for its primary slot's
    /// member, whatever offset those are given; the position too for one the formation has no place for.
    pub fn offset_of(&self, p: usize) -> [f32; 2] {
        let leads = [self.primary, self.leader].contains(&Some(p));
        match leads {
            true => [0.0, 0.0],
            false => self.offsets().get(p).copied().unwrap_or_default(),
        }
    }

    /// Where the member at `p`'s place in its formation is on the map.
    pub fn place_of(&self, p: usize) -> [f32; 2] {
        map::from_local(self.position, self.facing, self.offset_of(p))
    }

    /// Takes up `order` in place of whatever it was told before, which
    /// it forgets, and has it look this step ([movement#order-first-look]).
    /// What it's engaged with it stays engaged with, and an order that waits
    /// for that fight brings on no look.
    ///
    /// [movement#order-first-look]: ../../../docs/spec/movement.toml
    pub(crate) fn take_order(&mut self, order: Order) {
        self.order = order;
        if self.engaged.is_empty() {
            self.looks.bring_on();
        }
        // The chase goes too: a new attack starts in formation, even on
        // the enemy it chased, and a fight it left for the order no longer
        // holds a chase back.
        self.task = Task::default();
    }

    /// Whether it's chasing an enemy, out of formation.
    pub fn chasing(&self) -> bool {
        self.task.chased.is_some()
    }

    /// Whether a fight, or a chase out of one, has it leave its order be
    /// for now.
    pub(crate) fn interrupted(&self) -> bool {
        !self.engaged.is_empty() || self.chasing()
    }

    /// What its attack order is on, with the one unit of it that names if
    /// it does. Going after a guard's intruder is no attack order.
    pub(crate) fn sent_to_attack(&self) -> Option<(Piece, Option<usize>)> {
        match self.order {
            Order::Pursue(e) if self.task.guard.is_none() => Some((e, self.task.quarry)),
            _ => None,
        }
    }

    /// Whether it's chasing what a queued order is on, not its attack
    /// order's own target.
    pub(crate) fn chasing_queued(&self) -> bool {
        let own = |e| self.sent_to_attack() == Some((Piece::Organization(e), None));
        self.task.chased.is_some_and(|e| !own(e))
    }

    /// Whether it's resting at the post it guards, which has it stand in
    /// its combat formation, aggressive, with a longer control range.
    pub fn guarding(&self) -> bool {
        self.engaged.is_empty() && self.task.guard.is_some_and(|g| g.step == Step::Arrived)
    }

    /// Its zone of control's radius now: longer guarding, shorter
    /// Exhausted.
    pub fn control(&self, rules: &data::GuardRules) -> f32 {
        let guarding = if self.guarding() { rules.control } else { 1.0 };
        let exhausted = self.mind == morale::Mind::Exhausted || self.spent();
        let exhausted = if exhausted { rules.exhausted } else { 1.0 };
        self.control_range * guarding * exhausted
    }

    /// Whether it's going after an enemy other than as a plain move goes.
    pub(crate) fn attacking(&self) -> bool {
        matches!(self.order, Order::Pursue(_))
            && !self.task.onto_enemy
            && !self.task.siege.as_ref().is_some_and(sieges::Siege::far)
    }

    /// Index into `formations` of the one it's in: its combat formation
    /// while engaged, attacking or bombarding, and its retreat formation
    /// while retreating.
    pub fn current_formation(&self) -> usize {
        let fighting = !self.engaged.is_empty()
            || self.task.bombard.is_some()
            || self.order == Order::Attack
            || self.attacking();
        match fighting || self.guarding() {
            true => self.combat.unwrap_or(self.formation),
            false if self.order == Order::Run => self.retreat.unwrap_or(self.formation),
            false => self.formation,
        }
    }

    /// The formation it stands in: [`Organization::current_formation`], or
    /// none while it's [`broken`](Organization::broken)
    /// ([saved-state#organization-formations]).
    ///
    /// [saved-state#organization-formations]: ../../../docs/spec/saved-state.toml
    pub fn standing_formation(&self) -> Option<usize> {
        (!self.broken()).then(|| self.current_formation())
    }
}

/// An organization or a building: what a side owns on the map, and so what a
/// organization engages or guards, what holds properties and what's destroyed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Piece {
    /// Index into [`World::organizations`].
    Organization(usize),
    /// Index into [`World::buildings`].
    Building(usize),
}

/// How an organization goes where it's sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    /// Engaging what it meets on the way if it's
    /// [`aggressive`](World::aggressive), and carrying on once that's dealt
    /// with. Standing is moving nowhere.
    #[default]
    Move,
    /// Ignoring enemies all the way there, then back to [`Order::Move`].
    Run,
    /// As [`Order::Move`], but in its combat formation and aggressive
    /// whatever formation it was put in, until it gets there; then back to
    /// [`Order::Move`].
    Attack,
    /// Going after this enemy organization or building wherever it goes,
    /// engaging it once near enough and engaging what it meets on the way
    /// as on [`Order::Move`], its members firing on that enemy first; until
    /// it's gone or can't be reached, then standing as on [`Order::Move`].
    Pursue(Piece),
}

/// A number from 0 up to 1 drawn from `rng`, the same in every copy of a
/// match.
///
/// `rng` counts on by a fixed odd step, so it runs through every value
/// before repeating, and the count is scrambled into the chance.
pub(crate) fn next_chance(rng: &mut u32) -> f32 {
    *rng = rng.wrapping_add(0x9e37_79b9);
    let mut z = *rng;
    z = (z ^ (z >> 16)).wrapping_mul(0x21f0_aaad);
    z = (z ^ (z >> 15)).wrapping_mul(0x735a_2d97);
    ((z ^ (z >> 15)) >> 8) as f32 / (1u32 << 24) as f32
}

/// The index of `n` items that `chance`, from 0 up to 1, falls on, each as
/// likely; none of none.
fn pick_index(chance: f32, n: usize) -> Option<usize> {
    Some(((chance * n as f32) as usize).min(n.checked_sub(1)?))
}

/// The one of `items` that `chance`, from 0 up to 1, falls on, each as
/// likely; none of none.
fn pick<T>(items: &[T], chance: f32) -> Option<&T> {
    pick_index(chance, items.len()).map(|i| &items[i])
}

/// The item of `items` that `chance`, from 0 up to 1, lands on with each
/// given a share by its weight; the last where rounding leaves it short.
fn pick_weighted<T>(items: &[T], weight: impl Fn(&T) -> f32, chance: f32) -> Option<&T> {
    pick_weighted_index(items, weight, chance).map(|i| &items[i])
}

/// The index of the item [`pick_weighted`] picks.
fn pick_weighted_index<T>(items: &[T], weight: impl Fn(&T) -> f32, chance: f32) -> Option<usize> {
    let total: f32 = items.iter().map(|i| weight(i).max(0.0)).sum();
    let mut at = chance * total;
    (items.iter())
        .position(|i| {
            at -= weight(i).max(0.0);
            at < 0.0
        })
        .or(items.len().checked_sub(1))
}

/// A move given to an organization, waiting for the look that plans it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pending {
    pub to: [f32; 2],
    /// The way to face until it has a route to face along, and whether to
    /// turn to it once there.
    pub facing: [f32; 2],
    pub ordered: bool,
    /// The game time its time before it may give up runs from: the order's, or
    /// that of the move it carries on from; with none, when it's planned.
    pub since: Option<f32>,
}

/// The leg of its path a unit is driving, to its next waypoint.
#[derive(Debug, Clone, Copy)]
struct Leg {
    /// The way along it, which the unit turns to and holds.
    heading: [f32; 2],
    /// Where it ends: the waypoint, less the room to turn the corner there.
    aim: [f32; 2],
    /// Whether the unit's given up turning onto it, and faces along it.
    snapped: bool,
    /// Whether it's beside the thing the unit goes along with, rather than
    /// to its next waypoint ([movement#going-along-with-thing]).
    ///
    /// [movement#going-along-with-thing]: ../../../docs/spec/movement.toml
    along: bool,
}

/// A use of an ability a unit has started, its shot yet to go off, which
/// goes ahead whatever becomes of what it's on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Use {
    /// By index into its fighter's weapons.
    weapon: usize,
    on: ShotAt,
    /// Where what it's on stood as the use started, where the shot goes
    /// should that leave the map meanwhile.
    at: [f32; 2],
    /// Whether it was started as a bombardment.
    bombard: bool,
    /// The game time its shot goes off, once its attack has started: until
    /// then its user is still turning.
    due: Option<f32>,
}

/// A use of a repair a unit has started, its heal yet to come.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Mending {
    /// By index into its fighter's repairs.
    repair: usize,
    on: Target,
    /// The game times it started, and its heal comes.
    started: f32,
    due: f32,
}

/// The attack of a use, from its animation's start to its end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attack {
    /// The game time it started.
    pub started: f32,
    /// The game time its animation runs out: the same as it started with
    /// none, and never for one that's cut short.
    pub ends: f32,
    /// By index into its fighter's weapons.
    pub weapon: usize,
    pub on: ShotAt,
}

/// A thing a unit's move at it failed to reach
/// ([combat#unreachable-targets]).
///
/// [combat#unreachable-targets]: ../../../docs/spec/combat.toml
#[derive(Debug, Clone, Copy, PartialEq)]
struct OutOfReach {
    thing: Target,
    /// The game time it was remembered.
    since: f32,
    /// The thing that last blocked the move, and where it stood then.
    blocker: Option<(Target, [f32; 2])>,
}

#[derive(Clone)]
pub struct Unit {
    /// Its object's id in the map.
    pub id: u32,
    pub template: Id,
    /// Index into [`World::organizations`].
    pub organization: usize,
    pub domain: Domain,
    /// In world units.
    pub position: [f32; 2],
    /// Where it was a tick ago; see [`Moved::drawn_at`].
    pub previous: [f32; 2],
    /// The way it faces, a unit vector.
    pub facing: [f32; 2],
    /// The ground it takes up; `None` if it takes up none.
    pub shape: Option<Shape>,
    /// The way to face once it arrives.
    end_facing: [f32; 2],
    /// Where it's driving to and how, which [`Unit::halt`] clears.
    course: Course,
    /// Where the leg to the next waypoint starts.
    from: [f32; 2],
    /// Whether it has to stop within [`EXACT_REACH`] of its course's goal.
    exact: bool,
    /// How many ways there it's taken.
    ways: u8,
    /// Game seconds until it next looks at how its move is going.
    look: f32,
    /// World units a second it's going at.
    pub speed: f32,
    /// Whether nothing gets in its way, so its moves aren't kept to the
    /// map's areas.
    pub ethereal: bool,
    /// Whether it was inside its moving regiment's control zone when the
    /// regiment last looked; `None` for one that's joined since.
    with: Option<bool>,
    /// Whether it was with its organization for supply as of its last
    /// look; `None` until it's had one.
    judged_with: Option<bool>,
    /// Where it stood from its leader when last seen to be with its
    /// organization.
    stood: Option<[f32; 2]>,
    /// Whether it's come to be with its organization after being away,
    /// for the organization to take it up.
    came_back: bool,
    /// The move of its own it's on, out of its regiment's formation.
    pub(crate) astray: Option<crate::astray::Astray>,
    /// The order other than a move it's carrying out on its own, out of
    /// its regiment's formation.
    pub(crate) errand: Option<crate::astray::Errand>,
    /// The game time it was last with its regiment on the move it's on,
    /// from when the move started; `None` for a move yet to be driven.
    kept_up: Option<f32>,
    /// The game time it's set down by its place in its regiment, if it's
    /// still away from it then; `None` while it isn't counted as away.
    jump_due: Option<f32>,
    /// Whether it's done a stage of its move, so plans the next afresh.
    stage_done: bool,
    /// Its template's top speed, before its properties change it.
    pub speed_max: f32,
    /// World units a second it gains each second; 0 for at once.
    acceleration: f32,
    /// The radius of the circle it turns at its own top speed; 0 for one
    /// that turns at once.
    turn_radius: f32,
    pub trailer: Option<Trailer>,
    /// While it's left its place to go after its target, the range it's
    /// going to be within of it.
    closing: Option<f32>,
    /// What it set off for while closing in, until that walk ends, or for
    /// one whose walk to its regiment's work ended short, until it's next
    /// handed the work.
    approaching: Option<Target>,
    /// The things it's found no way to, which it leaves out when it picks
    /// a target; a save keeps none.
    out_of_reach: Vec<OutOfReach>,
    /// For one ordered alone after a thing, how many plans in a row have
    /// left it short of reach, and how far short the best of them did.
    short: Option<(u8, f32)>,
    /// The game time it next decides what to do: once the ability it's using
    /// is over, it's waited a while for one, or it's reacted to its
    /// organization engaging.
    busy: f32,
    /// The game time it last decided what to do.
    decided: f32,
    /// The enemy it last ran into on its way since then.
    met: Option<Target>,
    /// Whether it picks its target afresh when it next decides, having
    /// used or waited on an ability that isn't its best.
    afresh: bool,
    /// The use it's started, until its shot goes off.
    using: Option<Use>,
    /// The attack of the use it last made, whether or not its shot went
    /// off.
    pub attack: Option<Attack>,
    /// The game time the use it last made is over, which it stands still till.
    used_till: f32,
    /// Whether a use it was told to make may still go off: setting off
    /// drops it, as it drops a use of its own.
    told: bool,
    /// Where each of its fighter's turrets points, filled in from their
    /// start as they're first turned.
    pub turrets: Vec<TurretAim>,
    /// What it can take and deal; `None` for what can't be hurt.
    pub fighter: Option<Fighter>,
    pub health: f32,
    /// What its properties multiply its fighter's health by, as its health
    /// was last scaled to.
    pub health_factor: f32,
    /// Seconds since each of its fighter's weapons last fired; infinite
    /// for one that hasn't.
    fired_ago: Vec<f32>,
    /// What it last fired on.
    pub target: Option<Target>,
    /// The target it last shelled for a bombard order or mended, which it
    /// isn't attacking while that's still its `target`.
    pub(crate) working_on: Option<Target>,
    /// What its regiment last handed it of what it's engaged with; `None`
    /// for one yet to be handed anything this fight.
    pub(crate) handed: Option<Piece>,
    /// What its organization last had it bombard, which it goes on
    /// bombarding until it's sent somewhere.
    pub shelling: Option<Bombardment>,
    /// The game time it last fired on, and the index of the weapon it fired.
    pub shot: Option<(f32, usize)>,
    /// What its last shot was aimed at, which its orders and `target` may
    /// have moved on from since.
    pub shot_at: Option<ShotAt>,
    /// The things its last shot was applied to as it went off: none for a
    /// projectile, applied as it lands ([`Landing::applied`]).
    pub applied: Vec<Target>,
    /// Seconds since each of its fighter's repairs last started a use that
    /// healed; infinite for one that hasn't.
    mended_ago: Vec<f32>,
    /// The repair it's using, until its heal comes.
    mending: Option<Mending>,
    /// The game time it last started using a repair on, and the index of
    /// the repair.
    pub mend_started: Option<(f32, usize)>,
    /// The game time it last healed with a repair on, and the index of the
    /// repair.
    pub mended: Option<(f32, usize)>,
    /// The game time it died on.
    pub died: Option<f32>,
    /// While it's under siege, the game time that may end at.
    pub besieged: Option<f32>,
    /// The death it died, by its ids, which plays before its remains start
    /// lying.
    pub death: Option<Id>,
    /// The game seconds its death takes to play.
    dying: f32,
    /// The stance it holds, by its ids, which gives it its look and
    /// property.
    pub stance: Option<Id>,
    /// The stance it's to change to once the animation it's playing ends.
    stance_due: Option<Option<Id>>,
    /// The health and states its stance was last decided by.
    stance_heard: Option<(u32, u8)>,
    /// The game time the animation it plays once, such as an attack's, ends.
    playing: f32,
    /// While it stands idle, the game time it fidgets on.
    idle_until: Option<f32>,
    /// Whether it's fired in the fight it's in, so it idles to attack
    /// rather than fidgeting.
    fired_in_fight: bool,
    /// The fidget it last started, by its ids, and the game time it did.
    pub fidget: Option<(f32, Id)>,
    /// The last hit an enemy dealt it.
    pub struck: Option<Struck>,
    /// How it left the map without dying, if it has.
    pub left: Option<Left>,
    /// Whether it's yet to join its organization, as a recruit's members are
    /// until supply brings them.
    pub awaited: bool,
    /// Whether it's walking out of the building that made it, or the boat
    /// that put it ashore, to its place untested and blocking nothing, as
    /// it does until a save is loaded.
    pub walking_out: bool,
    /// The thing id of the building or boat it's walking out of, until it
    /// gets to its place or is sent elsewhere.
    pub walked_out_of: Option<u32>,
    /// Where it stood and how it faced as its last step of driving began,
    /// or, walking out, as it was made: what it overlapped then is no
    /// obstacle to where it stops.
    pub(crate) stepped_from: Option<([f32; 2], [f32; 2])>,
    /// Whether it's set off along its route, taking its first step, and
    /// not stood still since: what it plays then is its move animation.
    set_off: bool,
    /// How many times it's found no room to stand on its walk out.
    pub(crate) walk_out_checks: u8,
    /// Whether, walking out as its regiment's replacement member, it goes
    /// on to its place in the regiment once its walk is over.
    pub(crate) rejoins: bool,
    /// Whether, its walk out over, it has yet to take up the route its
    /// regiment was handed meanwhile.
    pub(crate) takes_up_route: bool,
    /// The game time it last worked out a short-range route.
    pub(crate) short_route_at: Option<f32>,
    /// The units standing in its way that it drives through, each till
    /// a game time of its own, whatever route it takes meanwhile
    /// ([movement#ignored-units]).
    ///
    /// [movement#ignored-units]: ../../../docs/spec/movement.toml
    pub(crate) ignoring: Vec<(usize, f32)>,
    /// What was in the way of the step it tried last tick, which it didn't
    /// take: told by [`World::motion`], and read by nothing a tick does.
    pub(crate) blocked: Option<Blocker>,
    /// What it met sweeping its shape ahead of it at a look this step
    /// ([movement#look-ahead]).
    ///
    /// [movement#look-ahead]: ../../../docs/spec/movement.toml
    pub(crate) swept: Option<Blocker>,
    /// The tiles it's on, row by row, each with when it came onto it, as
    /// [`World::arrivals`] counts.
    footing: Vec<(Tile, u32)>,
    /// Its fall, for one coming down by parachute.
    pub descent: Option<Descent>,
    /// Whether it's in the air under its own power, as an aircraft
    /// bringing a delivery is until it leaves the map or comes down.
    pub aloft: bool,
    /// The game time it came down on, for one that died in the air.
    pub landed: Option<f32>,
    /// The game time a unit come down by parachute ends playing its landing,
    /// till which a stop doesn't drop its use. Setting off before then
    /// leaves it summoning for good
    /// ([deliveries](../../../docs/spec/deliveries.toml#landing-cut-short)).
    pub summoning_till: f32,
    /// The game time the animation a trigger has it play ends, unlocking
    /// it, unless it sets off first.
    pub(crate) performing: Option<f32>,
    /// The properties it has for a time, such as an operation's.
    pub properties: Vec<Held>,
    /// The terrain it's on, as [`map::TileTerrains::get`] takes it: its
    /// organization's, or its own tile's while it straggles.
    pub terrain: TerrainIndex,
    /// For a carrier, its aircraft.
    pub airbase: Airbase,
    /// For one with a `[DefenderComponent]`, what its defender weapons,
    /// which fire on their own as a building's do, keep.
    pub defender: Option<Defender>,
}

/// Where a unit's driving to and how: what it drops once it stops.
#[derive(Clone)]
struct Course {
    /// Waypoints still ahead, the next last.
    path: Vec<[f32; 2]>,
    /// The leg it's driving, once it's taken it up.
    leg: Option<Leg>,
    /// Where it's to stop, until it has or has given up.
    goal: Option<[f32; 2]>,
    /// What each step it drives is stretched by, as a regiment's member
    /// keeping its place does: 0 while it waits for its place to come.
    pace: f32,
    /// Whether it's dashing straight for its next waypoint to get back
    /// onto its route.
    detour: bool,
    /// Whether it's driving a single leg straight for a destination close
    /// by.
    straight: bool,
    /// Whether its way is only the first stage of one too long to plan at
    /// once.
    stage: bool,
    /// On a copy of its leader's route, the leader's point each of its
    /// waypoints was made from, the next last; empty on a way of its own.
    sources: Vec<[f32; 2]>,
    /// The headings of the legs that end at its route's own waypoints,
    /// from its end on, where they aren't just the way from one to the
    /// next ([movement#route-points]): on a copy of its leader's route,
    /// the leader's. Read through [`Course::heading_to`].
    ///
    /// [movement#route-points]: ../../../docs/spec/movement.toml
    headings: Vec<[f32; 2]>,
    /// The thing it's going to, which it has also got to once its outline
    /// is within [`EXACT_REACH`] of a blocking one's.
    onto: Option<Target>,
    /// On a stage of a move over areas, the area it's heading for: the
    /// stage is done once it's in it or one beside it.
    stage_area: Option<u32>,
    /// How many of its waypoints, the next first, are its own on its way
    /// round something, ahead of its route's.
    detours: u8,
    /// While it's going round something, where the leg to its route's own
    /// next point starts: going round leaves that leg's heading as it was.
    rejoin: Option<[f32; 2]>,
    /// How much longer it stands before it drives on.
    wait: f32,
    /// Whether it stands close enough to what it was moved onto, until a
    /// look finds otherwise, with route left or without.
    beside: bool,
    /// The speed of the thing it went along with, which it keeps to until
    /// it next stops ([movement#going-along-ends]).
    ///
    /// [movement#going-along-ends]: ../../../docs/spec/movement.toml
    matched: Option<f32>,
    /// How many of its next waypoints are its own for getting back to its
    /// route's line, the last of them on it: [`rejoin`](Self::rejoin) is
    /// where the line starts.
    turn_ins: u8,
    /// Whether it's strayed off its straight leg, and drops it once it's
    /// stood its [`wait`](Self::wait).
    missed: bool,
    /// The way along the leg it was driving as it was given this course;
    /// none if it stood.
    kept_heading: Option<[f32; 2]>,
    /// Whether it's stopped because its move failed.
    failed: bool,
}

impl Default for Course {
    fn default() -> Self {
        Course {
            path: Vec::new(),
            leg: None,
            goal: None,
            pace: 1.0,
            detour: false,
            straight: false,
            stage: false,
            sources: Vec::new(),
            headings: Vec::new(),
            onto: None,
            stage_area: None,
            detours: 0,
            rejoin: None,
            wait: 0.0,
            beside: false,
            matched: None,
            turn_ins: 0,
            missed: false,
            kept_heading: None,
            failed: false,
        }
    }
}

/// What a unit's defender weapons keep, as a building that defends itself
/// keeps it in its own fields. They share the unit's recharges and turrets.
#[derive(Clone, Default)]
pub struct Defender {
    /// As [`Building::noticed`].
    pub noticed: Vec<Piece>,
    /// As [`Building::awake`].
    pub awake: bool,
    /// As [`Building::inside`].
    inside: BTreeMap<Target, Footing>,
    /// As [`Building::aimed`], indexed as the unit's weapons are.
    pub aimed: Vec<Option<Target>>,
    /// As [`Unit::shot`], [`Unit::shot_at`] and [`Unit::applied`], for
    /// the last of these weapons to fire, kept apart so that it neither
    /// holds the unit up nor plays its attack.
    pub shot: Option<(f32, usize)>,
    pub shot_at: Option<ShotAt>,
    pub applied: Vec<Target>,
}

impl Unit {
    /// Its fighter, for a test to change.
    #[cfg(test)]
    pub(crate) fn fighter_mut(&mut self) -> &mut Fighter {
        self.fighter.as_mut().expect("a unit that fights")
    }

    /// Has a living one leave the map, disbanded at `time`, and says
    /// whether it did.
    pub(crate) fn disband(&mut self, time: f32) -> bool {
        if !self.alive() {
            return false;
        }
        self.left = Some(Left::Disbanded(time));
        self.besieged = None;
        self.target = None;
        self.halt();
        self.speed = 0.0;
        true
    }

    /// Forgets how it died and the stance it died in, for one that's
    /// replaced: the new one is decided afresh.
    pub(crate) fn forget_dying(&mut self) {
        (self.died, self.death, self.dying, self.landed) = (None, None, 0.0, None);
        (self.idle_until, self.fidget, self.fired_in_fight) = (None, None, false);
        (
            self.stance,
            self.stance_due,
            self.stance_heard,
            self.playing,
            self.performing,
        ) = (None, None, None, 0.0, None);
    }
}

/// How a unit left the map without dying, and the game time it did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Left {
    /// Into the building it unpacked into, which packing brings it back
    /// from.
    Unpacked(f32),
    /// For good.
    Disbanded(f32),
    /// Its place in its organization given to another, such as a hero
    /// joining as captain.
    Replaced(f32),
}

/// What a unit tows, dragged after the point it's coupled to so that it
/// trails round corners.
#[derive(Clone)]
pub struct Trailer {
    pub template: Id,
    pub position: [f32; 2],
    /// Where it was a tick ago, as [`Unit::previous`].
    pub previous: [f32; 2],
    /// The way it faces, a unit vector.
    pub facing: [f32; 2],
    /// Where it's coupled to its unit, from the unit: x to its right and y
    /// ahead.
    hitch: [f32; 2],
    /// The same point from the trailer.
    coupling: [f32; 2],
    /// What it tows in turn.
    pub trailer: Option<Box<Trailer>>,
}

/// An owned object that can be hurt but not move, such as a house, a
/// bunker or a city's centre.
#[derive(Clone)]
pub struct Building {
    /// Its object's id in the map.
    pub id: u32,
    pub template: Id,
    /// The number of the organization it stands in, as
    /// [`Organization::number`], for one of a numbered template.
    pub number: Option<u32>,
    /// The owning [`Player::id`], which changes when it's captured.
    pub owner: u32,
    pub position: [f32; 2],
    /// The way its model's -y axis points, a unit vector.
    pub facing: [f32; 2],
    pub fighter: Fighter,
    pub health: f32,
    /// What its properties multiply its fighter's health by, as its health
    /// was last scaled to.
    pub health_factor: f32,
    /// Seconds since each of its fighter's weapons last fired; infinite
    /// for one that hasn't.
    fired_ago: Vec<f32>,
    /// What it last fired on.
    pub target: Option<Target>,
    /// Each of its weapons' current target, from when the weapon picks it
    /// until it drops it, finds it out of reach or picks another.
    pub aimed: Vec<Option<Target>>,
    /// For one that defends itself, what it's noticed, which is all it
    /// fires on. Never forgotten, so not a sign of a fight.
    pub noticed: Vec<Piece>,
    /// For one that defends itself, whether it's been woken by noticing
    /// something: until then it neither aims nor fires.
    pub awake: bool,
    /// What was in its zone when it last looked, so it can tell what's
    /// come in since.
    inside: BTreeMap<Target, Footing>,
    /// While it's under siege, the game time that may end at.
    pub besieged: Option<f32>,
    /// For a city's centre under siege, whether anyone was in the city when
    /// it last looked.
    occupied: bool,
    /// What has bombarded it lately, which keeps it under siege. What
    /// bombards a regiment's unpacked HQ is its regiment's to remember.
    pub bombarded: Vec<Bombarder>,
    /// The last hit an enemy dealt it.
    pub struck: Option<Struck>,
    /// Where each of its fighter's turrets points.
    pub turrets: Vec<TurretAim>,
    /// The game time it last fired on, and the index of the weapon it fired.
    pub shot: Option<(f32, usize)>,
    /// As [`Unit::shot_at`] and [`Unit::applied`], for that shot.
    pub shot_at: Option<ShotAt>,
    pub applied: Vec<Target>,
    pub state: State,
    /// The game times it began and finishes unpacking on, for one that
    /// unpacked from a truck during the match or was stopped packing.
    pub unpacking: Option<(f32, f32)>,
    /// The game times it began and finishes packing on.
    pub packing: Option<(f32, f32)>,
    /// What it's been asked to commission, the one under way first.
    pub queue: VecDeque<Commission>,
    /// Game seconds spent on the first of the queue.
    pub progress: f32,
    /// Why its queue is held up, once its owner's been told.
    pub paused: Option<Pause>,
    /// Where what it commissions appears, then goes.
    pub deploy: Option<DeployPoints>,
    /// The organization the map has it standing in, without its members:
    /// packing puts its truck in the building's place there.
    pub organization: Option<Box<map::Organization>>,
    /// Where what it commissions moves on to once out, if set.
    pub rally: Option<[f32; 2]>,
    /// The game time it last changed hands on.
    pub captured: Option<f32>,
    /// For one unpacked during the match, the organization it unpacked from,
    /// by index into [`World::organizations`], which packing brings back.
    pub unpacked_from: Option<usize>,
    /// For a city's centre, how far around it the city reaches.
    pub zone: Option<f32>,
    /// For a city's centre, the ids of the buildings that change hands
    /// with it, as the map lists them: looked up as it changes hands, so
    /// one that names nothing then is passed over.
    pub members: Vec<u32>,
    /// The ground it keeps movers off until it's destroyed.
    pub obstacle: Option<Obstacle>,
    pub supply: Supplying,
    /// The properties it has for a time, such as a saboteur's.
    pub properties: Vec<Held>,
    /// The game time it was put on the map.
    pub created: f32,
    /// Whether it's a site still going up, which does nothing a finished
    /// building does until its health is full.
    pub constructing: bool,
    /// What it's being upgraded into, which it does all it did meanwhile.
    pub upgrading: Option<Upgrading>,
    /// The states the map stored it in that it's held ever since, which
    /// start only some of what entering them in play does
    /// ([effects](../../../docs/spec/effects.toml#stored-states-on-load)).
    pub stored: Vec<Id>,
    /// What it put out that's still walking to its place.
    pub walkers: Walkers,
    /// For an airfield, its aircraft.
    pub airbase: Airbase,
    /// Its fall, for one coming down by parachute.
    pub descent: Option<Descent>,
    /// The game time it came down on, for one destroyed on its way down.
    pub landed: Option<f32>,
    /// The pictures sides keep of it as they last saw it standing, by
    /// player id, each kept until that side sees the spot again.
    pub pictured: BTreeMap<u32, Picture>,
    /// Whether it was marked, as it was made, as one no player commands
    /// ([selection#uncommanded-things]); [`World::uncommanded`] says
    /// whether any do.
    ///
    /// [selection#uncommanded-things]: ../../../docs/spec/selection.toml
    pub uncommanded: bool,
}

/// A building as a side last saw it standing ([fog#remembered-things]).
///
/// [fog#remembered-things]: ../../../docs/spec/fog.toml
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// The game time it was taken.
    pub time: f32,
    /// What it was, which an upgrade out of sight changes.
    pub template: Id,
    pub owner: u32,
    pub health: f32,
    pub max_health: f32,
}

/// How a building stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Standing,
    /// Out of health but still there, as buildings that can't be destroyed
    /// are left.
    Disabled,
    /// Out of health and gone, since the game time it fell on.
    Destroyed(f32),
    /// Packed up and gone, since the game time it packed on, into the organization
    /// at this index into [`World::organizations`].
    Packed(f32, usize),
    /// Sold and gone, since the game time it was sold on.
    Sold(f32),
}

/// Something a building has been asked to commission or research.
#[derive(Debug, Clone)]
pub struct Commission {
    pub work: Work,
    /// Game seconds it takes.
    pub seconds: f32,
    /// The money taken for it, given back if it's called off.
    pub paid: f32,
    /// Where it's to be delivered, for one that's flown there rather
    /// than put out by its building.
    pub to: Option<[f32; 2]>,
    /// Whether it's taken its share of its owner's limits, which it does
    /// on reaching the front of the queue once there's room. Research
    /// takes none, so it's held from the start.
    pub held: bool,
    /// Set once a building takes it on, to call it off by: unlike its
    /// place in the queue, it stays the same while orders are on their way.
    pub id: u32,
}

/// What a building's queue works on.
#[derive(Debug, Clone)]
pub enum Work {
    /// An organization, standing anywhere: it's placed and given ids once it's
    /// done.
    Raise(Box<map::Organization>),
    Research(data::Research),
}

impl Commission {
    /// `work` taking `seconds`, or a tick of `step` seconds if that's longer.
    pub(crate) fn of(work: Work, seconds: f32, step: f32) -> Self {
        Commission {
            held: matches!(work, Work::Research(_)),
            work,
            seconds: seconds.max(step),
            paid: 0.0,
            to: None,
            id: 0,
        }
    }

    /// The organization it raises, if it raises one.
    pub fn organization(&self) -> Option<&map::Organization> {
        match &self.work {
            Work::Raise(r) => Some(r),
            Work::Research(_) => None,
        }
    }

    /// What it's for: the template it raises or the technology it
    /// researches.
    pub fn template(&self) -> &Id {
        match &self.work {
            Work::Raise(r) => &r.template,
            Work::Research(r) => &r.technology,
        }
    }
}

/// Why a building's queue is held up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pause {
    /// Its owner hasn't room under a limit, such as `unit_limit_consumed`,
    /// for the first of the queue.
    Limit(Id),
    Disabled,
    /// It passes supply on and has none.
    Supply,
}

/// Why an order wasn't given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// It's someone else's, or gone.
    NotYours,
    /// It can't carry out that order.
    Unable,
    /// What it would put down doesn't fit there.
    NoRoom,
    /// Its owner lacks buildings or technologies that what it would raise
    /// needs.
    Lacking,
    /// Its owner hasn't the money for it, or for a special operation the
    /// experience.
    Unaffordable,
    /// The HQ that would raise it has no place left for it.
    Full,
    /// It's a special operation that hasn't recharged since it was last
    /// used.
    Recharging,
    /// It's a special operation waiting on what it, or the like of it,
    /// put on the map.
    Summoned,
    /// It's a special operation that can't be aimed there.
    Misplaced,
    /// What would recruit it is under siege.
    Besieged,
    /// It would take its owner over a limit, such as
    /// `unit_limit_consumed`.
    OverLimit,
    /// It's a company that can't take or let go of a hero while it's
    /// marked out of supply.
    Unsettled,
    /// It's a company out of supply, which can't take or let go of a hero.
    OutOfSupply,
    /// It's a company too small to take or let go of a hero.
    Understrength,
    /// It's a hero that's dead, until it's healed in its side's pool.
    Dead,
    /// It's an organization routing, which takes no orders until it's
    /// done.
    Routing,
    /// It's an organization out of morale, which takes no orders until
    /// it's regained some.
    Exhausted,
    /// It's a thing that order can't be aimed at, such as a flare's.
    InvalidTarget,
    /// It isn't something the player can give an ally.
    NotTributable,
}

impl From<NotYours> for Refused {
    fn from(_: NotYours) -> Self {
        Refused::NotYours
    }
}

/// An order a player gives, as data, so that every copy of a match can
/// play the same orders out on the same tick. Organizations and buildings are
/// by index into [`World::organizations`] and [`World::buildings`], which only
/// ever grow, so the same in every copy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Sends an organization to `to`, turned to face the way it's going, or
    /// once there `facing`, the way the order was dragged out, each member
    /// making for its place in the formation there. An engaged
    /// organization only sets off once it's done.
    Move {
        organization: usize,
        to: [f32; 2],
        #[serde(default)]
        facing: Option<[f32; 2]>,
    },
    /// As [`Command::Move`], but in its combat formation and taking on
    /// every enemy that comes within its control range on the way.
    Attack {
        organization: usize,
        to: [f32; 2],
        #[serde(default)]
        facing: Option<[f32; 2]>,
    },
    /// As [`Command::Move`], but breaking off any engagement and engaging
    /// nothing on the way.
    Run {
        organization: usize,
        to: [f32; 2],
        #[serde(default)]
        facing: Option<[f32; 2]>,
    },
    /// Sends an organization after the enemy organization or building
    /// `enemy`, breaking off any engagement, to engage it once near enough;
    /// or, given a `unit` of an enemy organization's, after that very unit,
    /// the attack ending once it's gone. Refused for an organization with
    /// nothing to fire, or what isn't an enemy's.
    Pursue {
        organization: usize,
        enemy: Piece,
        #[serde(default)]
        unit: Option<usize>,
    },
    /// Posts an organization at `to`, which it goes to as on [`Command::Move`]
    /// and comes back to after every fight, until it's given another
    /// order, facing `facing` there if the order was dragged out one.
    /// Resting there it's as [`Organization::guarding`] has it.
    Guard {
        organization: usize,
        to: [f32; 2],
        #[serde(default)]
        facing: Option<[f32; 2]>,
    },
    /// As [`Command::Guard`], but posted beside `piece`, following it and
    /// going after the enemy organizations fighting it, until it's gone.
    /// Refused for the organization itself, or what's already gone.
    GuardPiece { organization: usize, piece: Piece },
    /// Sends an organization towards `piece`, as on [`Command::Move`], to
    /// stop once near enough and keep near it while it moves, until it's
    /// given another order or `piece` is gone; a building it stops by and
    /// is done with. Refused for the organization itself, or what's
    /// already gone.
    MoveOnto { organization: usize, piece: Piece },
    /// Has an organization shell `target` with its members' bombarding
    /// weapons, the organization staying put and each member out of reach
    /// driving towards it, until `target` dies, a moving one is lost in
    /// fog, or it's given another order. Refused where none of its members
    /// can shell it.
    Bombard {
        organization: usize,
        target: Shelled,
    },
    /// Has an organization rout at once, as if its morale had broken.
    /// Refused for one with no morale, that isn't fighting or can't move.
    Rout { organization: usize },
    /// Has an organization explore around `to`, going on to ground its side
    /// knows least about until it's given another order. Refused for an
    /// organization that doesn't [explore](World::explores).
    Explore { organization: usize, to: [f32; 2] },
    /// Halts an organization, its members forming up around where they stand on
    /// average, and drops where it was headed, so that once done with any
    /// engagement it stays put.
    Stop { organization: usize },
    /// Sends a packed building to unpack at `at`, the
    /// building facing `facing`. Refused where it can't unpack or the
    /// building wouldn't fit.
    Unpack {
        organization: usize,
        at: [f32; 2],
        facing: [f32; 2],
    },
    /// Switches an organization to another of its formations, its members
    /// taking their new places where it stands, or is headed.
    Formation {
        organization: usize,
        formation: usize,
    },
    /// Starts a building packing into what it packs into, such as a
    /// truck, dropping whatever it was asked to commission. Refused while
    /// it's unpacking or packing, or too hurt to pack.
    Pack { building: usize },
    /// Asks a building to commission an organization of `template` once it's
    /// done with what it was asked for before. Refused for one it doesn't
    /// recruit.
    Commission { building: usize, template: Id },
    /// Recruits a company of `template` at the settlement at this index
    /// into [`World::settlements`], at once and paid for there and then.
    /// Refused for one the settlement doesn't list or lacks what it needs,
    /// while its centre is under siege, and for one its side can't pay for
    /// or hasn't room for under its limits. With a `design`, naming the
    /// unit in each slot of the template's layout, it's made to that in
    /// place of the template's own, and refused unless it's complete and
    /// every unit is one the settlement could have for its slot; the
    /// captain's may be left empty for a hero. With a `hero`, the company
    /// is led by that hero from its side's pool in place of its own
    /// captain, and is refused unless the hero is
    /// [available](World::hero_available).
    Recruit {
        settlement: usize,
        template: Id,
        #[serde(default)]
        design: Option<Vec<Option<Id>>>,
        #[serde(default)]
        hero: Option<Id>,
    },
    /// As [`Command::Commission`], for an organization that's flown in and
    /// dropped at `to`. Refused for one nothing flies, but not where it
    /// hasn't [room to land](World::room_to_land): that's for whoever aims
    /// it to test.
    Deliver {
        building: usize,
        template: Id,
        to: [f32; 2],
    },
    /// As [`Command::Deliver`], for the organization at this index into
    /// [`World::organizations`], a lone unit that recruits such as a
    /// battleship, whose boat brings it ashore by `to`. Refused where it
    /// hasn't [room to land](World::room_to_land), for one it can't raise,
    /// which needn't be on its own list, and for one no boat carries.
    DeliverFrom {
        organization: usize,
        template: Id,
        to: [f32; 2],
    },
    /// As [`Command::CancelCommission`], for the queue of the
    /// organization at this index into [`World::organizations`], a lone
    /// unit that recruits.
    CancelFrom {
        organization: usize,
        commission: u32,
    },
    /// Asks a building to research `technology`, one of those it lists,
    /// once it's done with what it was asked for before. Refused for one
    /// it doesn't offer, as [`World::researchable`] has it.
    Research { building: usize, technology: Id },
    /// Calls off the commission with the [`Commission::id`] `commission`
    /// that a building was asked for, starting the next over if it was
    /// under way. Refused once it's gone.
    CancelCommission { building: usize, commission: u32 },
    /// Sets where what a building commissions moves on to once it's out,
    /// or, given `None`, has it stay where it comes out. Refused for a
    /// building that doesn't commission.
    Rally {
        building: usize,
        at: Option<[f32; 2]>,
    },
    /// Attaches an organization to an HQ with a place for its kind: the nearest
    /// for one that's detached, else the next after its own, round to the
    /// first again. Refused with none to go to.
    Attach { organization: usize },
    /// Attaches an organization to the HQ `hq`, by its organization's object
    /// id, wherever it is. Refused if it's there already, or the HQ has no
    /// place for it.
    AttachTo { organization: usize, hq: u32 },
    /// Detaches an organization from its HQ.
    Detach { organization: usize },
    /// Puts `hero`, from its side's pool, in a company's captain's place,
    /// taking it from any company it leads. Refused while either company
    /// can't [change captains](World::may_change_captain), and for a hero
    /// that's dead.
    AttachHero { organization: usize, hero: Id },
    /// Sends the hero leading a company back to its side's pool. Refused
    /// while the company can't [change captains](World::may_change_captain).
    DetachHero { organization: usize },
    /// Takes an organization, or a lone unit such as a depot's truck, off the
    /// map for good, for nothing. Refused for an organization that's engaged or
    /// attached to an HQ, or anything on its way to unpack.
    Disband { organization: usize },
    /// Gives these orders to the regiments they're to as one group, with
    /// Group Behavior on: a fresh group of them, timed to arrive together.
    /// `selection` is the player's selection group they're given to: a
    /// saved group by number, or none for the one that stands in for any
    /// selection not saved.
    Group {
        orders: Vec<Command>,
        #[serde(default)]
        selection: Option<u8>,
    },
    /// Puts `command` on the end of its regiment's queue, to be carried
    /// out once the regiment has nothing else to do, or at once if it's
    /// idle with nothing queued already. A group's orders to every
    /// regiment of one group go on that group's queue, to be carried out
    /// together once all of them are done; others are each queued for
    /// their own regiment. Only an order with a target is queued: one
    /// without, such as Stop, is carried out at once as if not queued.
    Queued { command: Box<Command> },
    /// Takes a building off the map for its [`World::sale_value`].
    /// Refused for one whose template can't be sold, one unpacking or
    /// packing, and one under siege where the rules say so.
    Sell { building: usize },
    /// Sends an organization to `at`, to put up a building of `template`
    /// there facing `facing` once the place is within its control zone,
    /// and then raise it. Refused for one with no member that builds it.
    Build {
        organization: usize,
        template: Id,
        at: [f32; 2],
        facing: [f32; 2],
    },
    /// Sends an organization to repair `piece`, damaged and its side's or
    /// an ally's, until it's at full health. Refused for one with no member
    /// that can repair it.
    Repair { organization: usize, piece: Piece },
    /// Takes a site still going up off the map, giving its owner back
    /// what it cost.
    CancelConstruction { building: usize },
    /// Upgrades a building, by index into [`World::buildings`], into one
    /// of `template`, paid for at once.
    Upgrade { building: usize, template: Id },
    /// Uses the `operation`th of the player's faction's special
    /// operations, aimed at `at`, or given on `on` there. Refused while
    /// it's recharging, when the side hasn't the experience for it, and for
    /// one the match can't carry out.
    Operate {
        operation: usize,
        at: [f32; 2],
        on: Option<Piece>,
    },
    /// Sends an air attack from a base, an airfield or a carrier, on
    /// `on`, or at `at` for none: its attack group's planes that are
    /// ready, paid for as they go, and an escort with them while that's
    /// on. One its side can't afford sends nothing and tells it so.
    /// Refused for a base with no planes for one, and while too few are
    /// ready.
    AirAttack {
        base: Target,
        at: [f32; 2],
        on: Option<Piece>,
    },
    /// Sends air recon from a base to `at`: its recon group's planes that
    /// are ready, paid for as they go. One its side can't afford sends
    /// nothing and tells it so. Refused for a base with no planes for it,
    /// and while too few are ready.
    AirRecon { base: Target, at: [f32; 2] },
    /// Sets whether a base's air attacks take an escort.
    Escort { base: Target, on: bool },
    /// Sets whether a settlement centre's defensive militia come out to its
    /// enemies though its walls are whole
    /// ([settlements#militia-switch-effect]).
    ///
    /// [settlements#militia-switch-effect]: ../../../docs/spec/settlements.toml
    Sally { building: usize, on: bool },
    /// Has the settlement at this index into [`World::settlements`] put up
    /// a structure of `template` at `at`, or where the game picks, paid for
    /// there and then. Refused for one it doesn't
    /// [offer](World::structures_offered); anything else in the way is told
    /// as a notice ([settlements#structure-order]).
    ///
    /// [settlements#structure-order]: ../../../docs/spec/settlements.toml
    BuildStructure {
        settlement: usize,
        template: Id,
        at: Option<[f32; 2]>,
    },
    /// Has the thing with the map id `thing` stop and use, once, the
    /// ability of its `[PerformerComponent]` whose definition is `ability`
    /// on the thing with the id `target`, as a map's script can, or does
    /// nothing more where it can't now. Any side may give it of anything.
    Ability {
        thing: u32,
        ability: Id,
        target: u32,
    },
    /// Tells the map's triggers the player ran this interface command,
    /// such as `ActorCommand move`, which they're listening for.
    Heard { command: String },
    /// Tells the map's triggers that a video one played has finished
    /// playing for the player, or been stopped.
    CutsceneEnded { video: String },
    /// Tells the map's triggers what the player has selected: organizations,
    /// or a building.
    Select { pieces: Vec<Piece> },
    /// Places the flare the team command `command` places, such as
    /// `team_attack`, on what `aimed` is, for the ally `to` or for all
    /// of them. Refused for a thing that flare can't be on.
    Flare {
        command: data::CommandId,
        to: Option<u32>,
        aimed: FlareAim,
    },
    /// Takes away the flare with this [`Flare::id`]. Refused for one
    /// that isn't its own.
    CancelFlare { flare: u32 },
    /// Gives the ally `to` up to `amount` money, cut to what the side has
    /// when it's carried out. Refused for a side that isn't an ally or
    /// has lost, and for nothing to give.
    GiveResources { to: u32, amount: f32 },
    /// As [`Command::MoveOnto`] on the flare with this id: onto the thing
    /// it's on, or to its spot, until the flare goes. Refused for one the
    /// player doesn't see.
    MoveOntoFlare { organization: usize, flare: u32 },
    /// As [`Command::GuardPiece`] on the flare with this id: beside the
    /// thing it's on, or at its spot, until the flare goes.
    GuardFlare { organization: usize, flare: u32 },
    /// A cheat, on the side giving it.
    Cheat(Cheat),
    /// Asks the ally `to` for `amount` money, which moves nothing.
    /// Refused for a side that isn't an ally, and for nothing asked.
    RequestResources { to: u32, amount: f32 },
    /// Gives the ally `to` a building, by index into [`World::buildings`].
    /// Refused as [`World::may_give_building`] says.
    GiveBuilding { to: u32, building: usize },
    /// Asks the ally `to` for something of theirs, which moves nothing.
    /// Refused as [`World::may_request_building`] says.
    RequestBuilding { to: u32, asked: Asked },
    /// Reports the side's economy to the ally `to`, or to all of them for
    /// none; the player is shown a computer-run ally's instead. Refused
    /// for a side that isn't an ally, and with no allies.
    Report { to: Option<u32> },
}

impl Building {
    /// The radius of the circle round its footprint; none without one.
    pub(crate) fn radius(&self) -> f32 {
        (self.obstacle.as_ref()).map_or(0.0, |o| bounding_radius(o.shape))
    }

    /// The most health it can have: once it's being upgraded, what it's
    /// becoming can.
    pub fn max_health(&self) -> f32 {
        let upgrading = self.upgrading.as_ref();
        upgrading.map_or(self.fighter.health, |u| u.health) * self.health_factor
    }

    /// The most health its own template gives it, whatever it's becoming.
    pub fn own_max_health(&self) -> f32 {
        self.fighter.health * self.health_factor
    }

    /// Drops what it's firing on and what each weapon is aimed at.
    pub(crate) fn drop_aim(&mut self) {
        self.target = None;
        self.aimed.clear();
    }

    /// Whether it still takes part: it can be hit and fire.
    pub fn standing(&self) -> bool {
        self.state == State::Standing
    }

    /// Whether it's left the map, destroyed or packed up.
    pub fn gone(&self) -> bool {
        matches!(
            self.state,
            State::Destroyed(_) | State::Packed(..) | State::Sold(_)
        )
    }

    /// Whether it's unpacking or packing, and so can't take orders.
    pub fn busy(&self) -> bool {
        self.unpacking.is_some() || self.packing.is_some() || self.constructing
    }

    /// Whether it's a site, or being upgraded.
    pub fn going_up(&self) -> bool {
        self.constructing || self.upgrading.is_some()
    }

    /// How far a point is from it, to the edge of the ground it covers.
    fn distance(&self, from: [f32; 2]) -> f32 {
        match &self.obstacle {
            Some(o) => o.distance(from),
            None => distance(from, self.position),
        }
    }

    /// The yaw its turret `turret` would point at `at` with, from where the
    /// turret stands; `None` from right there.
    fn yaw_to(&self, turret: &Turret, at: [f32; 2]) -> Option<f32> {
        yaw_to(self.position, self.facing, turret, at)
    }
}

/// The yaw `turret`, on something at `position` facing `facing`, would
/// point at `at` with, from where the turret stands; `None` from right
/// there.
fn yaw_to(position: [f32; 2], facing: [f32; 2], turret: &Turret, at: [f32; 2]) -> Option<f32> {
    let [ahead, left] = turret.offset;
    let spot = map::from_local(position, facing, [-left, ahead]);
    let [right, ahead] = map::to_local(spot, facing, at);
    (right != 0.0 || ahead != 0.0).then(|| libm::atan2f(-right, ahead))
}

/// Whether `turret`, on something at `position` facing `facing`, can be
/// aimed at `at`.
fn in_arc(position: [f32; 2], facing: [f32; 2], turret: &Turret, at: [f32; 2]) -> bool {
    turret.sweep >= TAU
        || yaw_to(position, facing, turret, at)
            .is_none_or(|yaw| wrap(yaw - turret.start).abs() <= turret.sweep / 2.0)
}

/// Where one of a thing's turrets points, in radians from the thing's
/// facing, counter-clockwise seen from above.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurretAim {
    pub yaw: f32,
    /// Seconds since it last turned toward something to fire on.
    idle: f32,
}

impl TurretAim {
    /// Where each of `fighter`'s turrets points until it's aimed.
    fn at_rest(fighter: &Fighter) -> Vec<TurretAim> {
        (fighter.turrets.iter())
            .map(|t| TurretAim {
                yaw: wrap(t.start),
                idle: 0.0,
            })
            .collect()
    }
}

/// The tiles of a zone something stands on, and whose side it's on.
type Footing = (Vec<Tile>, u32);

/// Something a weapon can fire on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Target {
    /// Index into [`World::units`].
    Unit(usize),
    /// Index into [`World::buildings`].
    Building(usize),
}

impl World {
    /// Where an organization stands, for stopping it there: its own
    /// position, or for a unit on its own, wherever that is.
    pub(crate) fn standing_point(&self, organization: usize) -> [f32; 2] {
        match self.lone(organization) {
            true => self.centre(organization),
            false => self.regiment_position(organization),
        }
    }

    /// Where an organization's surviving members stand on average, or, with
    /// none on the ground yet, where it does.
    pub fn centre(&self, organization: usize) -> [f32; 2] {
        let survivors: Vec<usize> = self.survivors(organization).collect();
        match survivors.is_empty() {
            true => self.organizations[organization].position,
            false => self.average(&survivors),
        }
    }

    /// An organization's members still alive.
    pub fn survivors(&self, organization: usize) -> impl Iterator<Item = usize> + '_ {
        let units = &self.organizations[organization].units;
        units.iter().copied().filter(|&u| self.units[u].alive())
    }

    /// The things that make up `piece`, as targets: a building, or a
    /// regiment's survivors.
    pub(crate) fn targets_of(&self, piece: Piece) -> impl Iterator<Item = Target> + '_ {
        let (building, regiment) = match piece {
            Piece::Building(b) => (Some(Target::Building(b)), None),
            Piece::Organization(r) => (None, Some(r)),
        };
        let units = regiment.into_iter().flat_map(|r| self.survivors(r));
        building.into_iter().chain(units.map(Target::Unit))
    }

    /// Whether `at` is on the map, its edges included.
    pub(crate) fn on_map(&self, at: [f32; 2]) -> bool {
        let size = self.pathing.size();
        at.iter().all(|c| (0.0..=size).contains(c))
    }

    /// Where an organization is headed: where it stands once there, or, while
    /// fighting on the way, where it carries on to after.
    pub fn destination(&self, organization: usize) -> [f32; 2] {
        let r = &self.organizations[organization];
        let sent = r.task.pending.map(|p| p.to).unwrap_or(r.position);
        r.task.resume.map_or(sent, |(to, _)| to)
    }

    /// Whether any unit is walking out of the building or boat whose thing
    /// id is `id`.
    #[cfg(test)]
    pub(crate) fn walking_out_of(&self, id: u32) -> bool {
        self.walkers_out_of(id) > 0
    }

    /// Whether an organization is still on its way somewhere: moving, or
    /// fighting before it carries on.
    pub fn underway(&self, organization: usize) -> bool {
        let r = &self.organizations[organization];
        r.task.resume.is_some()
            || r.hand_out && r.route_end.is_some()
            || r.task.pending.is_some()
            || self.survivors(organization).any(|u| self.units[u].moving())
    }

    /// Whether an organization is on its way somewhere as a whole, or
    /// fighting before it carries on: its members walking to their places
    /// once it's there don't count.
    pub(crate) fn on_its_way(&self, organization: usize) -> bool {
        let r = &self.organizations[organization];
        match self.lone(organization) {
            true => self.underway(organization),
            false => r.task.resume.is_some() || r.task.pending.is_some() || r.route_end.is_some(),
        }
    }

    /// Whether an organization has lost every member, which one with
    /// members still to be let go from its aircraft hasn't.
    pub fn destroyed(&self, organization: usize) -> bool {
        let r = &self.organizations[organization];
        let to_come = r.arriving && r.units.iter().any(|&u| self.units[u].awaited);
        !to_come && self.survivors(organization).next().is_none()
    }

    /// Whether an organization is [destroyed](Self::destroyed) with none
    /// of its members to come back, as those unpacked into a building do
    /// when it packs.
    pub fn gone_for_good(&self, organization: usize) -> bool {
        let units = &self.organizations[organization].units;
        let back = |u: &Unit| u.alive() || u.awaited || matches!(u.left, Some(Left::Unpacked(_)));
        !units.iter().any(|&u| back(&self.units[u]))
    }

    /// The organizations not [destroyed](Self::destroyed), by index.
    pub fn remaining_organizations(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.organizations.len()).filter(|&r| !self.destroyed(r))
    }

    fn average(&self, units: &[usize]) -> [f32; 2] {
        let n = units.len().max(1) as f32;
        let [x, y] = units.iter().fold([0.0, 0.0], |[x, y], &u| {
            let [ux, uy] = self.units[u].position;
            [x + ux, y + uy]
        });
        [x / n, y / n]
    }

    /// Kills an organization's surviving members outright.
    pub fn destroy(&mut self, organization: usize) {
        for u in self.organizations[organization].units.clone() {
            if self.units[u].alive() {
                self.kill(u);
            }
        }
    }

    /// Kills the unit at `u` now, with all that follows from its death.
    pub(crate) fn kill(&mut self, u: usize) {
        let time = self.time;
        self.units[u].die(time);
        self.mourn(u);
        self.lost_member(u);
    }

    /// Tells of the organization of the unit at `u`, just killed, if it has
    /// none left. A packed HQ whose truck is gone loses its organizations.
    fn lost_member(&mut self, u: usize) {
        let r = self.units[u].organization;
        if let Some(hq) = self.truckless_hq(r) {
            self.detach_all(hq);
        }
        if self.destroyed(r) {
            let owner = self.organizations[r].owner;
            self.tell_destroyed(owner, Piece::Organization(r));
        }
    }

    /// Tells of `owner`'s `what` being destroyed, if it's a kind of thing
    /// that's told of ([messages#what-counts]).
    ///
    /// [messages#what-counts]: ../../../docs/spec/messages.toml
    fn tell_destroyed(&mut self, owner: u32, what: Piece) {
        if !(self.rules.untold).contains(self.template_of(what.into())) {
            self.notices.push(Notice::Destroyed { owner, what });
        }
    }

    /// A number from 0 up to 1, the same in every copy of a match.
    pub(crate) fn chance(&mut self) -> f32 {
        next_chance(&mut self.rng)
    }

    /// Game seconds a step moves time on, the same however fast the match
    /// is played ([multiplayer#simulation-ticks]).
    ///
    /// [multiplayer#simulation-ticks]: ../../../docs/spec/multiplayer.toml
    pub fn step(&self) -> f32 {
        self.rules.tick
    }

    /// Whether the step being played holds a once-a-second beat of the
    /// thing at `i`.
    pub(crate) fn on_beat(&self, i: usize) -> bool {
        staggered(self.time, self.step(), i, BEAT)
    }

    /// Plays one step, moving game time on by [`World::step`].
    pub fn tick(&mut self) {
        #[cfg(feature = "trace")]
        let _span = tracing::info_span!("tick").entered();
        let began = std::time::Instant::now();
        timed!(self.start_score());
        timed!(self.forget_deaths());
        timed!(self.forget_dealt());
        timed!(self.forget_out_of_reach());
        timed!(self.keep_leaders());
        timed!(self.keep_targeted());
        timed!(self.travel());
        timed!(self.keep_banners());
        timed!(self.keep_routes());
        timed!(self.keep_astray());
        timed!(self.keep_errands());
        timed!(self.keep_with_regiments());
        timed!(self.stand());
        timed!(self.notice());
        let fired_on = timed!(self.fight());
        timed!(self.engage(&fired_on));
        timed!(self.keep_morale());
        timed!(self.keep_efficiency());
        timed!(self.keep_experience());
        timed!(self.keep_health());
        timed!(self.keep_guard());
        timed!(self.keep_flares());
        timed!(self.keep_bombarding());
        timed!(self.keep_exploring());
        timed!(self.take_queued());
        timed!(self.keep_rampaging());
        timed!(self.end_performances());
        timed!(self.keep_idling());
        timed!(self.keep_stances());
        timed!(self.keep_entrenchment());
        timed!(self.keep_groups());
        timed!(self.keep_company());
        timed!(self.clear_towns());
        timed!(self.clear_markers());
        timed!(self.keep_walls());
        timed!(self.keep_denizens());
        timed!(self.keep_lairs());
        timed!(self.construct());
        timed!(self.close_in());
        timed!(self.occupy());
        timed!(self.decay());
        timed!(self.regrow());
        timed!(self.keep_enchantments());
        timed!(self.end_summons());
        timed!(self.lift_sieges());
        timed!(self.supply());
        timed!(self.keep_stored_states());
        timed!(self.resupply());
        timed!(self.keep_badges());
        timed!(self.tend_heroes());
        timed!(self.produce());
        timed!(self.produce_from_units());
        timed!(self.count_walkers_out());
        timed!(self.set_off_played_deaths());
        timed!(self.deliver());
        timed!(self.sail());
        timed!(self.fly_sorties());
        timed!(self.rebuild_planes());
        timed!(self.rally());
        timed!(self.unpack());
        timed!(self.grant_from_buildings());
        timed!(self.earn());
        timed!(self.lead_sides());
        timed!(self.look());
        self.steps += 1;
        self.time += self.step();
        timed!(self.check_areas());
        timed!(self.run_triggers());
        timed!(self.settle_outcomes());
        timed!(self.clear_out_resigned());
        timed!(self.keep_score());
        self.timings.tick(began, self.steps);
    }
}

/// Where a deployment offset from a building standing at `position`
/// facing `facing` lies.
fn deploy_point(position: [f32; 2], facing: [f32; 2], offset: [f32; 2]) -> [f32; 2] {
    map::from_local(position, facing, offset)
}

/// An order to an organization from a player that doesn't own it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotYours;

/// The players in a match and how they stand toward each other.
#[derive(Debug, Clone, Default)]
pub struct Sides {
    pub players: Vec<Player>,
    pub teams: Vec<Team>,
    /// What each side a person plays goes by, by player id: the person's
    /// own name, where they have one in the match.
    pub names: BTreeMap<u32, String>,
    /// What each side a computer player took over from a person goes by.
    pub computers: BTreeMap<u32, String>,
    /// What the person playing each side goes by, by player id, where
    /// they've renamed themselves since the side took its name.
    pub people: BTreeMap<u32, String>,
}

impl Sides {
    pub fn player(&self, id: u32) -> Option<&Player> {
        self.players.iter().find(|p| p.id == id)
    }

    /// The colour of the player with this id; white for one the match
    /// doesn't have.
    pub fn rgb(&self, id: u32) -> [f32; 3] {
        self.player(id).map_or([1.0; 3], |p| p.rgb)
    }

    /// How the player `from` stands toward the player `to`, by their ids;
    /// neutral toward a player the match doesn't have.
    pub fn relation(&self, from: u32, to: u32) -> Relation {
        map::relation(&self.players, &self.teams, from, to)
    }

    /// Whether `to` is `from` itself or its ally.
    pub fn friendly(&self, from: u32, to: u32) -> bool {
        friendly(self.relation(from, to))
    }

    /// The player a person plays by default: the first a person may.
    pub fn first_playable(&self) -> Option<&Player> {
        self.players.iter().find(|p| p.playable && !p.independent)
    }
}

digest!(World {
    organizations, units, arrivals, buildings, props, deliveries, boats, yards, sorties, next_wave, cleared, technologies, lost, objectives, fates, over,
    groups, next_group, last_groups, holdings, settlements, treasuries, commanders, tallies, pools, triggers, operated, reveals, no_wait, incoming, watches, summoned, flares, fog, steps, time, loaded, flying, told, landings, numbers, next_id, joins,
    next_commission, rng, sides, badges, jobs, dens, by_markers, sieges, wall_rounds, walls_seen,
} skip {
    // Fixed by the map and the game's data.
    rules, tile_terrains, claims, regions, sunlight,
    // Follow from the buildings standing, the markers free and the scenery
    // cleared, or from the terrain alone.
    pathing, scenery, clearable, main_land, statics,
    // Taken by whatever shows them, whenever it does.
    notices,
    // Read by computer players, which only the host runs.
    deaths, deaths_before, requests, things_asked,
    // Only shown, and follows from the health hashed already.
    dealt, dealt_before,
    // How long this copy took to play, which others needn't share.
    timings,
});

digest!(Sides { names, computers, people } skip {
    // Fixed by the map.
    players, teams,
});

digest!(Organization {
    group, group_speed, taking_part,
    id, template, task, number, owner, uncommanded, housed, units, speed, position, banner, facing, formation, combat, retreat,
    operational_range, control_range, order, engaged, joined_tiers, unpacked_into, packed_health, hq, in_supply, replacing, bombarded, properties,
    arriving, terrain_properties, settled, travelling, candidates, route_end, route, heading, tries, sent, hand_out, targeted, given_speed, handed, looks, leader_there, moving_in, rested_in, leader, checked_as, stage, stage_area, resend_places, turn_to, entrenched, morale, morale_max,
    mind, engaged_before, experience, level, engaging_before, efficiency, struck, broken_places,
    left_behind, zone_inside, queue, gathering,
} skip {
    // Its template's.
    formations, unpacks, primary, slots, locked_bombard, foremost,
    // What it's made up of, which is as it was recruited or its map has it.
    design,
    // Follows from where it stands.
    terrain,
    // Read by computer players, which only the host runs.
    crossed,
});

digest!(Task {
    quarry,
    onto_enemy,
    siege,
    ordered_speed,
    follow,
    on_flare,
    guard,
    explore,
    rampage,
    build,
    mending,
    at_work,
    resume,
    held_up,
    pending,
    unpack_at,
    unpack_again,
    rally,
    bombard,
    bombarding,
    chased,
    put_off,
});

digest!(Pending {
    to,
    facing,
    ordered,
    since
});

digest!(Guard {
    of,
    post,
    facing,
    from,
    step,
    unreachable
});

digest!(Build {
    template,
    at,
    facing
});

digest!(OutOfReach {
    thing,
    since,
    blocker
});

digest!(Use {
    weapon,
    on,
    at,
    bombard,
    due
});

digest!(Mending {
    repair,
    on,
    started,
    due
});

digest!(Attack {
    started,
    ends,
    weapon,
    on
});

digest!(Leg {
    heading,
    aim,
    snapped,
    along
});

digest!(Unit {
    id, template, organization, position, previous, facing, end_facing, course, from,
    exact, ways, look, speed, with, judged_with, stood, came_back, astray, errand, kept_up, jump_due, stage_done, acceleration, turn_radius, trailer, closing, approaching, out_of_reach, short, busy, decided, met, afresh, using, attack, used_till, told,
    turrets, health,
    health_factor,
    fired_ago, target, working_on, handed, shelling, shot, shot_at, applied, mended_ago, mending, mend_started, mended, died, death, dying, stance, stance_due,
    stance_heard, playing, idle_until, fired_in_fight, fidget, besieged, struck, left, awaited, walking_out, walked_out_of, stepped_from, set_off, walk_out_checks, rejoins, takes_up_route, short_route_at, ignoring, footing, descent,
    aloft, landed, summoning_till, performing, properties, airbase, defender,
} skip {
    // Its template's.
    speed_max, ethereal,
    domain, shape, fighter,
    // Follows from where it stands.
    terrain,
    // Only told.
    blocked,
    // Set and used up within a step.
    swept,
});

digest!(Course {
    path,
    leg,
    goal,
    pace,
    detour,
    straight,
    stage,
    sources,
    headings,
    onto,
    stage_area,
    detours,
    rejoin,
    wait,
    beside,
    matched,
    turn_ins,
    missed,
    kept_heading,
    failed,
});

digest!(Defender {
    noticed,
    awake,
    inside,
    aimed,
    shot,
    shot_at,
    applied
});

digest!(Trailer {
    template,
    position,
    previous,
    facing,
    hitch,
    coupling,
    trailer
});

digest!(Building {
    id, template, number, owner, position, facing, health, health_factor, fired_ago, target, aimed,
    noticed, awake,
    inside, besieged, occupied, bombarded, struck, turrets, shot, shot_at, applied, state, unpacking, packing, queue, progress, paused, rally,
    captured, unpacked_from, zone, members, supply, properties, created, constructing, upgrading, stored, walkers,
    airbase, descent, landed, pictured, uncommanded,
} skip {
    // Its template's, or as the map has it.
    fighter, deploy, organization, obstacle,
});

digest!(Picture {
    time,
    template,
    owner,
    health,
    max_health
});

digest!(Commission {
    work,
    seconds,
    paid,
    to,
    held,
    id
});

digest!(TurretAim { yaw, idle });

digest!(told::Told {
    by,
    weapon,
    target,
    at
});

digest!(Projectile { from, by, weapon, damage, target, set_off, at, lands, fired, bombard, saved_as } skip {
    // Its firer's template's.
    shot,
});

digest!(Landing { time, lands, from, by, weapon, target, at, applied } skip {
    // Its projectile's, digested with that.
    shot,
});

digest!(map::Settlement {
    id,
    template,
    owner,
    centre,
    structures,
    walls,
    layout
});

digest!(map::Layout { id, next });

crate::hash::digest_fieldless!(Step, Outcome);

digest!(Granted {
    technology,
    source,
    gained_at
});

crate::hash::digest_enum!(Source { Kept, Given, Building(b) });

crate::hash::digest_enum!(Piece { Organization(r), Building(b) });

crate::hash::digest_enum!(crate::targets::Thing { Organization(r), Unit(u), Building(b), Prop(p) });

crate::hash::digest_enum!(ShotAt { Thing(t), Ground(at) });

crate::hash::digest_enum!(Target { Unit(u), Building(b) });

crate::hash::digest_enum!(Order { Move, Run, Attack, Pursue(r) });

crate::hash::digest_enum!(Left { Unpacked(tick), Disbanded(tick), Replaced(tick) });

crate::hash::digest_enum!(State { Standing, Disabled, Destroyed(tick), Packed(tick, r), Sold(tick) });

impl Digest for Work {
    /// By what it's for: the rest is that template's or technology's.
    fn digest(&self, h: &mut Hasher) {
        match self {
            Work::Raise(r) => (0u8, &r.template).digest(h),
            Work::Research(r) => (1u8, &r.technology).digest(h),
        }
    }
}

impl Digest for Pause {
    fn digest(&self, h: &mut Hasher) {
        match self {
            Pause::Limit(limit) => (0u8, limit.as_str()).digest(h),
            Pause::Disabled => 1u8.digest(h),
            Pause::Supply => 2u8.digest(h),
        }
    }
}

/// Whether a side standing so toward another is on its side.
fn friendly(relation: Relation) -> bool {
    matches!(relation, Relation::Itself | Relation::Ally)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    #[test]
    fn only_members_unpacked_or_still_to_come_can_return() {
        let mut w = skirmish();
        let units = w.organizations[0].units.clone();
        for &u in &units {
            w.units[u].left = Some(Left::Unpacked(0.0));
        }
        assert!(
            w.destroyed(0) && !w.gone_for_good(0),
            "packing brings them back"
        );
        for &u in &units {
            w.units[u].left = Some(Left::Disbanded(0.0));
        }
        w.units[units[0]].awaited = true;
        assert!(!w.gone_for_good(0), "one is still to be let go");
        w.units[units[0]].awaited = false;
        w.units[units[0]].left = None;
        w.units[units[0]].died = Some(0.0);
        assert!(w.gone_for_good(0));
    }

    #[test]
    fn picks_fall_evenly_over_the_items() {
        let items = ["a", "b", "c"];
        assert_eq!(pick(&items, 0.0), Some(&"a"));
        assert_eq!(pick(&items, 0.5), Some(&"b"));
        assert_eq!(pick(&items, 0.999), Some(&"c"));
        assert_eq!(pick::<&str>(&[], 0.5), None);
    }

    /// Everything about a match that orders and ticks can change.
    fn snapshot(w: &World) -> String {
        let units: Vec<_> = w
            .units
            .iter()
            .map(|u| (u.position, u.facing, u.health, u.target, u.shot, u.died))
            .collect();
        let organizations: Vec<_> = w
            .organizations
            .iter()
            .map(|r| (r.position, r.facing, r.formation, r.order, &r.engaged))
            .collect();
        let buildings: Vec<_> = w
            .buildings
            .iter()
            .map(|b| (b.owner, b.health, b.target, b.state, b.captured))
            .collect();
        format!("{:?}", (w.time, units, organizations, buildings))
    }

    /// Four organizations of riflemen moving, running and fighting around a
    /// house, played out to the end.
    fn played_battle() -> World {
        let rifles = |n| (0..n).map(|_| soldier(vec![rifle(12.0, 25.0)])).collect();
        let mut w = battle(&[1, 2, 3, 2, 1], rifles(5), at_war());
        // One out of the fight, to be given orders after.
        w.units[4].position = [38.0, 0.0];
        put_organization(&mut w, 4, [38.0, 0.0]);
        let mut w = with_buildings(w, &[building(20, 2, [30.0, 10.0])]);
        let to = [30.0, 30.0];
        move_to(&mut w, 1, 0, to);
        let to = [10.0, 50.0];
        w.apply(
            3,
            Command::Run {
                organization: 2,
                to,
                facing: None,
            },
        )
        .unwrap();
        run(&mut w, 15.0);
        let to = [20.0, 20.0];
        move_to(&mut w, 2, 3, to);
        run(&mut w, 30.0);
        w
    }

    /// A match's numbers hashed with FNV-1a, which unlike std's hashers is
    /// fixed for good, and which unlike hashing its Debug output doesn't
    /// change when something's renamed.
    fn fingerprint(worlds: &[&World]) -> u64 {
        let f = |x: &f32| u64::from(x.to_bits());
        let mut numbers = Vec::new();
        for w in worlds {
            numbers.extend([w.steps, f(&w.time)]);
            for u in &w.units {
                numbers.extend(u.position.iter().chain(&u.facing).map(f));
                numbers.extend([f(&u.health), u.died.as_ref().map_or(u64::MAX, f)]);
                if let Some(t) = &u.trailer {
                    numbers.extend(t.position.iter().chain(&t.facing).map(f));
                }
            }
            for r in &w.organizations {
                numbers.extend(r.position.iter().chain(&r.facing).map(f));
                numbers.push(r.formation as u64);
            }
            for b in &w.buildings {
                numbers.extend([u64::from(b.owner), f(&b.health)]);
                numbers.push(b.captured.as_ref().map_or(u64::MAX, f));
            }
        }
        let mut h = Hasher::new();
        numbers.iter().for_each(|n| n.digest(&mut h));
        h.finish()
    }

    #[test]
    fn teams_decide_relations_for_their_players() {
        let team = |id, relations: [Relation; 4], team_relations| Team {
            id,
            name: String::new(),
            relations: relations.into(),
            team_relations,
        };
        use Relation::{Ally, Enemy, Neutral};
        // Two players a team, at odds with each other as they're stored,
        // and civilians neutral to everyone.
        let sides = Sides {
            names: Default::default(),
            computers: Default::default(),
            people: Default::default(),
            players: vec![
                player(1, Some(0), &[0, 3, 3, 3], &[3, 3]),
                player(2, Some(0), &[3, 0, 3, 3], &[3, 3]),
                player(3, Some(1), &[3, 3, 0, 3], &[3, 3]),
                player(4, None, &[2, 2, 2, 0], &[2, 2]),
            ],
            teams: vec![
                team(10, [Enemy, Enemy, Enemy, Neutral], vec![Ally, Enemy]),
                team(11, [Enemy, Enemy, Enemy, Neutral], vec![Enemy, Ally]),
            ],
        };
        assert_eq!(sides.relation(1, 1), Relation::Itself);
        assert_eq!(sides.relation(1, 2), Ally);
        assert_eq!(sides.relation(2, 3), Enemy);
        assert_eq!(sides.relation(3, 4), Neutral);
        assert_eq!(sides.relation(4, 1), Neutral);
        assert_eq!(sides.relation(1, 99), Neutral);
        assert_eq!(sides.first_playable().map(|p| p.id), Some(1));
    }

    #[test]
    fn players_without_teams_keep_their_own_relations() {
        let sides = Sides {
            names: Default::default(),
            computers: Default::default(),
            people: Default::default(),
            players: vec![
                player(1, None, &[0, 1, 3], &[]),
                player(2, None, &[1, 0, 3], &[]),
                player(3, None, &[2, 3, 0], &[]),
            ],
            teams: Vec::new(),
        };
        assert_eq!(sides.relation(1, 2), Relation::Ally);
        assert_eq!(sides.relation(1, 3), Relation::Enemy);
        assert_eq!(sides.relation(3, 1), Relation::Neutral);
    }

    #[test]
    fn copies_given_the_same_orders_hash_the_same() {
        let (a, b) = (played_battle(), played_battle());
        assert_eq!(a.hash(), b.hash());
        // Hashing changes nothing, and a tick does.
        assert_eq!(a.hash(), a.hash());
        let mut c = played_battle();
        c.tick();
        assert_ne!(a.hash(), c.hash());
    }

    #[test]
    fn an_order_only_one_copy_was_given_shows_in_its_hash() {
        let (a, mut b) = (played_battle(), played_battle());
        let to = [40.0, 40.0];
        let given = (0..b.organizations.len()).any(|organization| {
            let owner = b.organizations[organization].owner;
            b.apply(
                owner,
                Command::Move {
                    organization,
                    to,
                    facing: None,
                },
            )
            .is_ok()
        });
        assert!(given);
        assert_ne!(a.hash(), b.hash());
    }

    #[test]
    fn what_is_drawn_by_chance_shows_in_the_hash() {
        let (a, mut b) = (played_battle(), played_battle());
        b.chance();
        assert_ne!(a.hash(), b.hash());
    }

    #[test]
    fn what_sides_have_and_see_shows_in_the_hash() {
        let a = played_battle().hash();
        let differs = |change: fn(&mut World)| {
            let mut b = played_battle();
            change(&mut b);
            a != b.hash()
        };
        assert!(differs(
            |w| w.treasuries.entry(1).or_default().stockpile += 1.0
        ));
        assert!(differs(|w| w.grant(1, Id::from("radar"))));
        assert!(differs(|w| w.set_fog(data::FogSetting::Full)));
        assert!(differs(
            |w| w.fates.get_mut(&1).unwrap().default_defeat ^= true
        ));
        assert!(differs(|w| w.organizations[0].in_supply ^= true));
        assert!(differs(|w| w.buildings[0].awake ^= true));
        assert!(differs(|w| w.units[0].defender = Some(Defender::default())));
    }

    #[test]
    fn a_number_that_is_none_hashes_the_same_whatever_its_bits() {
        let hash = |x: f32| {
            let mut h = Hasher::new();
            x.digest(&mut h);
            h.finish()
        };
        let other = f32::from_bits(f32::NAN.to_bits() ^ 0x8000_0001);
        assert!(other.is_nan());
        assert_eq!(hash(f32::NAN), hash(other));
        assert_ne!(hash(0.0), hash(-0.0));
    }

    #[test]
    fn the_same_orders_play_out_the_same_way() {
        let (a, b) = (played_battle(), played_battle());
        assert!(a.units.iter().any(|u| u.died.is_some()));
        assert_eq!(snapshot(&a), snapshot(&b));
    }

    /// CI runs this on each platform it tests, so a match that plays out
    /// differently on one, as the platforms' own float functions can make
    /// it, fails there. The fingerprint changes whenever the rules do, and
    /// is then updated to the new one.
    #[test]
    fn matches_play_out_the_same_on_every_platform() {
        let trailer = map::Trailer {
            template: "gun".into(),
            hitch: [0.0, -2.0],
            coupling: [0.0, 1.0],
            placed: None,
            trailer: None,
        };
        // Towing round corners and a rock, which steering and going round
        // obstacles do with trigonometry and distances to their shapes.
        let mut towing = vehicle(2.0, 1.0, Some(trailer));
        let rock = Obstacle {
            position: [13.0, 13.0],
            facing: [0.0, 1.0],
            shape: Shape::Circle { radius: 1.5 },
            soft: Shape::Circle { radius: 2.5 },
        };
        towing.pathing.block(&rock);
        towing.scenery.push(rock);
        for to in [[16.0, 16.0], [4.0, 14.0], [12.0, 4.0]] {
            move_to(&mut towing, 7, 0, to);
            run(&mut towing, 8.0);
        }
        let battle = played_battle();
        let played = format!("{}\n{}", snapshot(&battle), snapshot(&towing));
        assert_eq!(
            fingerprint(&[&battle, &towing]),
            0x53a1_86d1_6965_5236,
            "{played}"
        );
    }

    #[test]
    fn the_sim_and_map_forbid_the_same_float_functions() {
        let map = include_str!("../../map/clippy.toml");
        assert_eq!(include_str!("../clippy.toml"), map);
    }

    /// Game time adds up to a hair off a whole number of ticks at rates
    /// `f32` has no exact step for.
    #[test]
    fn beats_come_once_each_at_any_tick_rate() {
        for rate in [10.0f32, 16.0, 20.0, 30.0, 32.0, 60.0] {
            let step = rate.recip();
            for i in 0..rate as usize {
                let (mut time, mut turns, mut dues) = (0.0f32, Vec::new(), Vec::new());
                let from = i as f32 * step;
                for tick in 0..(rate * 600.0) as usize {
                    if staggered(time, step, i, BEAT) {
                        turns.push(tick);
                    }
                    if time >= from && falls_due(time, step, from, BEAT) {
                        dues.push(tick);
                    }
                    time += step;
                }
                for beats in [turns, dues] {
                    assert!(
                        (598..=601).contains(&beats.len()),
                        "{rate} {i}: {}",
                        beats.len()
                    );
                    let gaps = beats.windows(2).map(|w| w[1] - w[0]);
                    for gap in gaps {
                        assert!(gap.abs_diff(rate as usize) <= 1, "{rate} {i}: {gap}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_match_steps_by_its_rules_tick() {
        let tile = map::Pathing::uniform(4, map::Domain::Land);
        let mut w = World::from_organizations(Default::default(), tile, &[]);
        w.rules.tick = 0.05;
        for _ in 0..20 {
            w.tick();
        }
        assert_eq!((w.steps, w.step()), (20, 0.05));
        assert!((w.time - 1.0).abs() < 1e-5, "{}", w.time);
    }
}
