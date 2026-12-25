//! A game's data as a whole: access to the installed archives, and the
//! definitions built from their files (terrain, object views, ...).
//!
//! Parsing is pure: [`tgi`] turns a file's bytes into blocks, and [`defs`]
//! reads blocks as types. [`GameData`] is the layer above that reads the
//! archives and keeps what it parses, and the tables much of the game asks
//! for, so that each is made once. It can be shared between threads, which
//! share what it keeps: a table read on one is there for the others.

mod actor_states;
mod airfields;
mod audio;
mod campaigns;

mod combat;
mod combat_value;
mod companies;
pub mod defs;
mod economy;
mod effects;
mod entrenchment;
mod experience;
mod explore;
mod field_order;
mod flares;
mod fog;
mod guard;
mod heroes;
mod hotkeys;
mod id;
mod install;
mod interface;
mod map_analysis;
mod messages;
mod metagame;
mod morale;
mod nations;
mod objectives;
mod organizations;
mod outcome;
mod properties;
mod rampaging;
mod random_maps;
mod reads;
mod recruiting;
mod remains;
mod research;
pub mod sai;
mod scoring;
mod settlements;
mod special_ops;
mod speed;
mod stances;
mod strikes;
mod strings;
mod supply;
mod terrain;
mod towns;
mod views;
mod weather;
pub mod widgets;
mod world_rules;

pub use actor_states::Conduct;
pub use airfields::{AirGroup, AirJob, Aircraft, Airfield, Landing, Runway};
pub use audio::{
    AnimationAudio, Audio, AudioCategory, AudioControl, AudioPriority, AudioSubtitle, AudioWho,
    AudioWorld, Cue, MusicSettings, ObjectAudio, SoundSwitches, Volumes,
};
pub use campaigns::{Campaign, CampaignFolder, Mission, MissionKind};
pub use combat::{
    AimHeights, Body, Choice, Damage, Does, Fighter, Flight, FlightKind, PropertyTypes, Ratings,
    Repair, Shape, Targets, Turret, Weapon, WeaponHit, WeaponShown,
};
pub use combat_value::{CombatAbility, CombatProfile, CombatValueRules};
pub use economy::{
    Amounts, Economy, EconomyEffect, EconomyRules, Logistics, ResourceKind, ResourceRole, Supply,
};
pub use effects::{
    DECAL_LAYERS, DamageNumbers, Decal, Fitted, HealthCue, HealthTrigger, ObjectEffects,
    ThingMarks, Vfx, VfxCue, VfxText, VfxTint, VfxTracer, WeaponEffects,
};
pub use entrenchment::{ENTRENCHED, Entrenchment, EntrenchmentRate};
pub use experience::{CombatEffect, Efficiency, ExperienceGains, Level, Levels, level_property};
pub use explore::ExploreRules;
pub use flares::Flare;
pub use fog::{FogSetting, Sight};
pub use guard::{GUARDING, GuardRules};
pub use heroes::Hero;
pub use hotkeys::{Hotkey, HotkeyConfiguration};
pub use id::Id;
pub use install::Install;
pub use interface::{
    ActionButton, Backup, Blip, CameraScroll, CameraTurn, Command, CommandId, ConnectionLook,
    CursorLook, FontLook, FormationLook, Hot, MinimapPeriods, OvalMarks, SupplyBorder, TargetFlash,
    Typeface,
};
pub use map_analysis::MapAnalysisRules;
pub use messages::{GameEvent, InterfaceVars, MessageKind};
pub use metagame::{
    CampaignKingdom, CampaignTeam, Destroy, DynamicCampaign, Link, MetaGameArmy, MetaGameMap,
    MgDivision, Shop, StartingTerritory, Territory, TerritoryKind,
};
pub use morale::{
    CHASING, ENGAGED, EXHAUSTED, MoraleEffect, MoraleRules, PlaceScoring, REFORMING, RESTING,
    ROUTING, RecoverRules, RoutRules, TARGETED,
};
pub use nations::{BannerDecal, Banners, Faction, FactionOperation, Handicap, Nation, Sai};
pub use objectives::{ObjectiveLook, ObjectiveLooks};
pub use organizations::{Formation, Layout, OrganizationComponent, Ranges};
pub use properties::PropertyLook;
pub use rampaging::Rampage;
pub use random_maps::{
    Around, Attach, BalanceRules, BlobShape, BrushKind, HeightNoise, LobbyRandomMap, MicroBlobs,
    ObjectGroup, PaintedTerrain, Placing, PlacingBiome, RandomMapHeroes, RandomMapKingdom,
    RandomMapRule, RandomMapRules, RandomMapSetup, RandomMapSize, RequiredObject, Restriction,
    Search, StreakShape, TerrainBrush,
};
pub use reads::BY_HAND as READ_BY_HAND;
pub use recruiting::{
    Airlift, Amount, DeployPoints, Deployment, Fall, Listing, Requires, Sealift, Technology,
};
pub use remains::{ANY_DAMAGE, AnimationSet, BLEEDING, Death};
pub use research::{Grant, Research};
pub use scoring::Statistic;
pub use special_ops::{EffectLine, ExperienceRules, Marker, OperationCues, SpecialOperation};
pub use stances::Stance;
pub use strikes::{Affliction, Lookout, Strike, StrikeHit};
pub use strings::{PingLook, Strings};
pub use supply::{Enchantment, Kind, Operation, Summon, SupplyEffect, SupplyRules, Theft};
pub use terrain::{
    AreaRules, DepthColor, TerrainEffect, TerrainKind, TerrainRules, TextureAnimation, Variation,
};
pub use towns::{BaseTerrain, Town, TownObject};
pub use views::{Animation, AnimationKind, Footing, Portrait, View};
pub use weather::{Weather, Wind};
pub use world_rules::{
    CITY_VICTORY_RATIO, DIFFICULTY_LEVEL, FOG_OF_WAR, LobbyRule, RuleChoice, RuleKind, RuleValues,
    STARTING_EXPERIENCE, STOCKPILE, SUN, number,
};

use std::any::Any;
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use tgck::{Archive, Map};

pub struct GameData {
    /// The install's folder.
    dir: PathBuf,
    /// Where the files are, in the order they were added: the game's
    /// sources, then those [`GameData::add_depot`] adds.
    depots: Vec<Depot>,
    /// Each depot's priority, or none for one [`GameData::add_depot`] adds.
    priorities: Vec<Option<i32>>,
    /// The game's sources, in the order they were added.
    sources: Vec<Source>,
    /// Each depot's paths, as it spells them, to look them up without a
    /// lock.
    entries: Vec<Vec<String>>,
    /// Lower-case path to entry; where depots share a path, the one
    /// [`GameData::push`] chose.
    paths: HashMap<String, EntryRef>,
    /// The archive paths of the `.tgi` files the game loads, in the order
    /// it loads them.
    tgis: Vec<String>,
    /// What the game's own versions of the files every game has are named
    /// with, as [`game_tag`] finds it.
    tag: Option<String>,
    /// Each `.tgi` file read, parsed, by lower-case path, kept as long as
    /// this is: tables are often built from the same files.
    parsed: Mutex<HashMap<String, Arc<tgi::Parsed>>>,
    /// What [`GameData::kept`] has built, by name.
    tables: Mutex<HashMap<&'static str, Arc<dyn Any + Send + Sync>>>,
    /// The user settings given on the command line, by name.
    given: Vec<(String, String)>,
    /// The folders and archives [`GameData::add_depot`] added, in order.
    added: Vec<PathBuf>,
    /// Where files this machine is given go, as [`GameData::work_folder`]
    /// finds it.
    work: Option<PathBuf>,
}

/// A lock that a thread panicking while holding it leaves usable: the maps
/// these locks guard are only ever added to whole, and an archive's reader
/// seeks to each entry it reads, wherever a read before it stopped.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The object templates and shared properties the `.tgi` files define,
/// deserialized.
struct Definitions {
    /// In the order the game loads them. Defining an id twice is an error
    /// in the data, and only the first definition is kept.
    things: Vec<Template>,
    properties: HashMap<Id, defs::Property>,
    /// The archive path of the file defining each of `properties`.
    property_files: HashMap<Id, String>,
    /// The abilities defined on their own, such as special operations,
    /// in the order they load, the first kept of those defined twice.
    abilities: Vec<(Id, defs::AbilityDefinition)>,
    /// The factions, in the order they load, the first kept of those
    /// defined twice.
    factions: Vec<defs::Faction>,
    /// The game's words for ranges of figures, in the order they load.
    descriptions: Vec<defs::Description>,
}

/// An object template as some `.tgi` file defines it.
pub(crate) struct Template {
    /// The defining file's archive path.
    file: String,
    id: Id,
    thing: defs::Thing,
    /// The lower-case names of the templates it inherits from, nearest
    /// first.
    lineage: Vec<String>,
}

/// Whether a block of `kind` defines a thing: `Unit` and `Projectile` are
/// other names for `Thing`, sharing its ids and fields.
pub(crate) fn is_thing(kind: &str) -> bool {
    ["Thing", "Unit", "Projectile"]
        .iter()
        .any(|k| k.eq_ignore_ascii_case(kind))
}

impl Definitions {
    /// Each template by id, and by the old ids `translations` renames.
    pub(crate) fn by_id(&self, translations: &[defs::Translate]) -> HashMap<Id, &defs::Thing> {
        let mut out = (self.things.iter())
            .map(|t| (t.id.clone(), &t.thing))
            .collect();
        add_renames(&mut out, translations, "Thing");
        out
    }

    /// The properties abilities and special operations give what they land
    /// on, in the order they load, with the archive path of the file each
    /// is defined in, or none for an operation's.
    fn given_properties(&self) -> impl Iterator<Item = (&str, &defs::Property)> {
        let given = (self.things.iter())
            .flat_map(|t| supply::enchantments(&t.thing).map(|p| (t.file.as_str(), p)));
        let operations = (self.abilities.iter())
            .flat_map(|(_, a)| &a.effect)
            .filter_map(|e| e.enchantment_property.as_ref())
            .map(|p| ("", p));
        given.chain(operations)
    }

    /// From files already cut short where they repeat an id
    /// ([`cut_short`]).
    ///
    /// Each file is read on its own, many at once, and what they define is
    /// then gathered, and their warnings given, in the order they load.
    fn new<P: Borrow<tgi::Parsed> + Sync>(files: &[(String, P)]) -> Self {
        let mut things = Vec::new();
        let mut properties = HashMap::new();
        let mut property_files = HashMap::new();
        let mut abilities: Vec<(Id, defs::AbilityDefinition)> = Vec::new();
        let mut factions: Vec<defs::Faction> = Vec::new();
        let mut descriptions: Vec<defs::Description> = Vec::new();
        let scopes = scoped(files);
        let read = in_parallel(&scopes, Self::read);
        for (scope, (defined, warnings)) in scopes.iter().zip(read) {
            for w in warnings {
                log::warn!("{w}");
            }
            for d in defined {
                match d {
                    Defined::Thing(t) => things.push(*t),
                    Defined::Property(id, p) => {
                        property_files.insert(id.clone(), scope.file.to_string());
                        properties.insert(id, p);
                    }
                    Defined::Ability(id, a) => abilities.push((id, a)),
                    Defined::Faction(g) => factions.push(g),
                    Defined::Description(d) => descriptions.push(d),
                }
            }
        }
        Definitions {
            things,
            properties,
            property_files,
            abilities,
            factions,
            descriptions,
        }
    }
}

impl Definitions {
    /// What one file defines, in its order, and the warnings for the
    /// blocks of it that don't read.
    fn read(scope: &Scoped) -> (Vec<Defined>, Vec<String>) {
        let mut warnings = Vec::new();
        let mut defined = Vec::new();
        for block in scope.root.blocks() {
            let kind = block.kind().unwrap_or("");
            if is_thing(kind) {
                let Some(id) = block.value("ids").map(Id::from) else {
                    continue;
                };
                if let Some(thing) = scope.noted(block, &mut warnings) {
                    defined.push(Defined::Thing(Box::new(Template {
                        file: scope.file.to_string(),
                        id,
                        thing,
                        lineage: scope.templates.lineage(block),
                    })));
                }
            } else if kind.eq_ignore_ascii_case("Property")
                && let Some(p) = scope
                    .noted(block, &mut warnings)
                    .and_then(|p: defs::Property| Some((p.ids.clone()?, p)))
            {
                defined.push(Defined::Property(p.0, p.1));
            } else if kind.eq_ignore_ascii_case("AbilityDefinition")
                && let Some(a) = scope
                    .noted(block, &mut warnings)
                    .and_then(|a: defs::AbilityDefinition| Some((a.ids.clone()?, a)))
            {
                defined.push(Defined::Ability(a.0, a.1));
            } else if kind.eq_ignore_ascii_case("Faction")
                && let Some(g) = scope
                    .noted(block, &mut warnings)
                    .filter(|g: &defs::Faction| g.ids.is_some())
            {
                defined.push(Defined::Faction(g));
            } else if kind.eq_ignore_ascii_case("Description")
                && let Some(d) = scope.noted(block, &mut warnings)
            {
                defined.push(Defined::Description(d));
            }
        }
        (defined, warnings)
    }
}

/// One of the [`Definitions`] a file defines.
enum Defined {
    Thing(Box<Template>),
    Property(Id, defs::Property),
    Ability(Id, defs::AbilityDefinition),
    Faction(defs::Faction),
    Description(defs::Description),
}

/// A `.tgi` file that loads, with the templates its blocks see.
pub(crate) struct Scoped<'a> {
    file: &'a str,
    root: &'a tgi::Block,
    templates: tgi::Templates<'a>,
}

impl Scoped<'_> {
    /// Its blocks of `kind` that read as `T`.
    fn read<'s, T: serde::de::DeserializeOwned + 'static>(
        &'s self,
        kind: &'s str,
    ) -> impl Iterator<Item = T> + 's {
        (self.root.blocks_of(kind)).filter_map(|b| self.deserialize(b))
    }

    /// As [`Scoped::deserialize`], noting in `warnings` why the block
    /// doesn't read in place of logging it.
    fn noted<T: serde::de::DeserializeOwned + 'static>(
        &self,
        block: &tgi::Block,
        warnings: &mut Vec<String>,
    ) -> Option<T> {
        let read = reads::decode(block, Some(&self.templates));
        read.map_err(|e| warnings.push(warning(self.file, block, &e)))
            .ok()
    }

    /// One of its blocks as `T`, resolved against its templates.
    fn deserialize<T: serde::de::DeserializeOwned + 'static>(
        &self,
        block: &tgi::Block,
    ) -> Option<T> {
        logged(
            self.file,
            block,
            reads::decode(block, Some(&self.templates)),
        )
    }
}

/// Defining an id again is an error that ends the reading of its file
/// there, the definitions before it kept, and so is a block that doesn't
/// read, though that one keeps its id and stays: the files that do, by
/// lower-case path, each as far as it's read. Templates aren't
/// definitions, so a file keeps all of its own while it keeps any
/// definitions. A block refused before its id is read claims none: a
/// thing of no category the data defines, or a kind told apart by `name`
/// without one. A file a template's values [reject](rejected) is read as
/// empty.
fn cut_short<P: Borrow<tgi::Parsed> + Sync>(
    files: &[(String, P)],
) -> HashMap<String, Arc<tgi::Parsed>> {
    let rejected = rejected(files);
    let empty = Arc::new(tgi::parse(""));
    let mut out = HashMap::new();
    let files: Vec<(String, &tgi::Parsed)> = (files.iter().zip(&rejected))
        .map(|((name, parsed), &rejected)| match rejected {
            true => {
                out.insert(name.to_ascii_lowercase(), empty.clone());
                (name.clone(), &*empty)
            }
            false => (name.clone(), parsed.borrow()),
        })
        .collect();
    let scopes = scoped(&files);
    // Why the game refuses each definition, worked out for them all at once
    // as each depends only on its own file's templates.
    let refusals = in_parallel(&scopes, |scope| {
        (scope.root.items.iter())
            .map(|item| match item {
                tgi::Item::Block(b) if defines(b) => reads::refusal(b, &scope.templates),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    let categories: HashSet<Id> = (scopes.iter())
        .flat_map(|s| s.root.blocks_of("ThingCategory"))
        .filter_map(|b| b.value("ids").map(Id::from))
        .collect();
    // Whether each id's definition so far has an empty `name`.
    let mut defined: HashMap<(String, Id), bool> = HashMap::new();
    for (scope, refusals) in scopes.iter().zip(refusals) {
        for (i, item) in scope.root.items.iter().enumerate() {
            let tgi::Item::Block(block) = item else {
                continue;
            };
            let (Some(kind), Some(id)) = (block.kind(), block.value("ids")) else {
                continue;
            };
            if kind.eq_ignore_ascii_case("Template") {
                continue;
            }
            let set = if is_thing(kind) || kind.eq_ignore_ascii_case("VFX") {
                let category = category(&scope.templates, block).map(Id::from);
                if !category.is_some_and(|c| categories.contains(&c)) {
                    continue;
                }
                "thing".to_string()
            } else {
                kind.to_ascii_lowercase()
            };
            let by_name = ["KingdomColor", "Cursor"]
                .iter()
                .any(|k| k.eq_ignore_ascii_case(kind));
            if by_name && block.value("name").is_none() {
                continue;
            }
            let nameless = block.value("name") == Some("");
            match defined.entry((set, Id::from(id))) {
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(nameless);
                }
                // These are told apart by the first one's name, so one
                // without is read into again.
                std::collections::hash_map::Entry::Occupied(mut e) if *e.get() && by_name => {
                    e.insert(nameless);
                }
                std::collections::hash_map::Entry::Occupied(_) => {
                    log::warn!(
                        "{}:{}: {kind} {id} defined again, the rest of the file skipped",
                        scope.file,
                        block.line
                    );
                    out.insert(
                        scope.file.to_ascii_lowercase(),
                        Arc::new(cut(scope.root, i)),
                    );
                    break;
                }
            }
            // Its id is taken either way, and the block stays, holding what
            // was read of it before the error.
            if let Some(e) = &refusals[i] {
                log::warn!(
                    "{}, the rest of the file skipped",
                    warning(scope.file, block, e)
                );
                let mut parsed = cut(scope.root, i + 1);
                if let Some(kept) = kept(block, &scope.templates, e) {
                    parsed.root.items[i] = tgi::Item::Block(kept);
                }
                out.insert(scope.file.to_ascii_lowercase(), Arc::new(parsed));
                break;
            }
        }
    }
    out
}

/// Whether `block` defines something: it has a kind and an id, and isn't a
/// template.
fn defines(block: &tgi::Block) -> bool {
    let kind = block.kind().filter(|k| !k.eq_ignore_ascii_case("Template"));
    kind.is_some() && block.value("ids").is_some()
}

/// Which of `files`, in the order they load, the game rejects whole for a
/// value a block gives a field its template holds. A rejected file's
/// templates serve no later file, so each is found with those of the files
/// before it that aren't.
///
/// Files are checked many at once, in batches that grow while none is
/// rejected, as most are kept. A file left out changes what the files after
/// it see only where it lent them templates or held the only declaration of
/// a list, and only then is what was checked after it checked again.
fn rejected<P: Borrow<tgi::Parsed> + Sync>(files: &[(String, P)]) -> Vec<bool> {
    let empty = tgi::Block::default();
    let mut rejected = vec![false; files.len()];
    let scopes_with = |rejected: &[bool]| {
        let roots = (files.iter().zip(rejected))
            .map(|((_, p), &r)| if r { &empty } else { &p.borrow().root });
        tgi::Templates::scoped(roots)
    };
    // Why each of the files `at` is rejected, seen with `scopes`.
    let check = |scopes: &[Option<tgi::Templates>], at: std::ops::Range<usize>| {
        let at: Vec<usize> = at.collect();
        in_parallel(&at, |&i| {
            let templates = scopes[i].as_ref()?;
            (files[i].1.borrow().root.blocks()).find_map(|b| templates.rejection(b))
        })
    };
    let first_batch = 4 * std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut scopes = scopes_with(&rejected);
    // Why each file from `from` on is rejected, as far as it's checked, and
    // how many to check next.
    let (mut from, mut why, mut batch) = (0, Vec::new(), first_batch);
    for i in 0..files.len() {
        if i == from + why.len() {
            let to = (i + batch).min(files.len());
            why.extend(check(&scopes, i..to));
            batch *= 2;
        }
        let Some(reason) = why[i - from].clone() else {
            continue;
        };
        log::warn!("{}: {reason}, so the file is left out", files[i].0);
        rejected[i] = true;
        let after = scopes_with(&rejected);
        let same_lists = match (
            scopes.iter().flatten().next(),
            after.iter().flatten().next(),
        ) {
            (Some(a), Some(b)) => a.same_lists(b),
            _ => false,
        };
        scopes = after;
        if !same_lists || tgi::Templates::shared_by(&files[i].1.borrow().root) {
            (from, why, batch) = (i + 1, Vec::new(), first_batch);
        }
    }
    rejected
}

/// `f` of each of `items`, in their order, worked out across the
/// machine's cores.
fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads.min(items.len()))
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(i) else {
                            return done;
                        };
                        done.push((i, f(item)));
                    }
                })
            })
            .collect();
        (workers.into_iter())
            .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// A file's `root` read as far as its item `at`, the templates after it
/// kept.
fn cut(root: &tgi::Block, at: usize) -> tgi::Parsed {
    let mut root = root.clone();
    let rest = root.items.split_off(at);
    let templates = rest.into_iter().filter(|item| {
        matches!(item, tgi::Item::Block(b)
            if b.kind().is_some_and(|k| k.eq_ignore_ascii_case("Template")))
    });
    root.items.extend(templates);
    // With no definitions kept, its templates serve none, and kept alone
    // they'd pass for a templates-only file whose templates every later
    // file sees.
    if tgi::Templates::shared_by(&root) {
        root.items.clear();
    }
    tgi::Parsed {
        root,
        warnings: Vec::new(),
    }
}

/// What a refused `block` keeps, resolved against `templates`, for the
/// error `e`: as far as the game read it ([`field_order`]), with what it
/// inherits merged in, so it inherits nothing more. None for a kind or
/// category whose order isn't covered.
fn kept(block: &tgi::Block, templates: &tgi::Templates, e: &tgi::Error) -> Option<tgi::Block> {
    if !block.kind().is_some_and(is_thing) {
        return None;
    }
    let resolved = templates.resolve_deep(block).ok()?;
    let none = tgi::Templates::new(std::iter::empty());
    field_order::kept(&resolved, e.line, |b| reads::refusal(b, &none))
}

/// A thing's `category`, its own or the nearest template's.
pub(crate) fn category<'a>(
    templates: &tgi::Templates<'a>,
    block: &'a tgi::Block,
) -> Option<&'a str> {
    let lineage = templates.lineage(block);
    let ancestors = lineage.iter().filter_map(|name| templates.get(name));
    std::iter::once(block)
        .chain(ancestors)
        .find_map(|b| b.value("category"))
}

/// What a block read as, or `None` with a warning: a block that doesn't
/// read is left out, though the game keeps what it read of it before the
/// error, and is most likely a type here that doesn't match the data.
pub(crate) fn logged<T>(file: &str, block: &tgi::Block, read: Result<T, tgi::Error>) -> Option<T> {
    read.map_err(|e| log::warn!("{}", warning(file, block, &e)))
        .ok()
}

/// Where a block that doesn't read is, at the line it failed on if known,
/// and why.
fn warning(file: &str, block: &tgi::Block, e: &tgi::Error) -> String {
    let kind = block.kind().unwrap_or("");
    let line = e.line.unwrap_or(block.line);
    format!("{file}:{line}: {kind} block doesn't read: {}", e.message)
}

/// The files, in the order they load, that don't fail to, with the
/// templates each sees.
pub(crate) fn scoped<P: Borrow<tgi::Parsed>>(files: &[(String, P)]) -> Vec<Scoped<'_>> {
    let scopes = tgi::Templates::scoped(files.iter().map(|(_, p)| &p.borrow().root));
    (files.iter().zip(scopes))
        .filter_map(|((file, parsed), templates)| {
            Some(Scoped {
                file,
                root: &parsed.borrow().root,
                templates: templates?,
            })
        })
        .collect()
}

/// An entry of one of [`GameData`]'s depots: `(depot, entry)` indices.
type EntryRef = (usize, usize);

/// A nation's skin, from [`GameData::skin`]: its depots, in the order
/// given.
pub struct Skin(Vec<Depot>);

/// Where files are: an archive, or a folder of loose files laid out as an
/// archive's paths are.
enum Depot {
    /// Behind a lock of its own, as reading one moves its place in the
    /// file.
    Archive(Mutex<Archive<BufReader<File>>>),
    Folder(PathBuf),
}

impl Depot {
    /// The folder or archive at `path`.
    fn open(path: &Path) -> Result<Depot, String> {
        if path.is_dir() {
            return Ok(Depot::Folder(path.to_path_buf()));
        }
        let archive = Archive::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Depot::Archive(Mutex::new(archive)))
    }

    /// Every file's path, `/` between its parts: an archive's in its
    /// order, a folder's sorted, leaving out those whose names start with
    /// a `.` and the archives it holds, which are sources of their own.
    fn names(&self) -> Vec<String> {
        match self {
            Depot::Archive(archive) => (locked(archive).entries.iter())
                .map(|e| e.name.clone())
                .collect(),
            Depot::Folder(dir) => {
                let mut names = folder_files(dir);
                names.retain(|n| !is_archive(n));
                names
            }
        }
    }

    /// The file at `name`, the `i`th of [`Depot::names`].
    fn read_at(&self, i: usize, name: &str) -> Option<Vec<u8>> {
        match self {
            Depot::Archive(archive) => {
                let mut archive = locked(archive);
                let entry = archive.entries.get(i)?.clone();
                archive.read(&entry).ok()
            }
            Depot::Folder(dir) => std::fs::read(dir.join(name)).ok(),
        }
    }
}

/// Whether the file at `path` is an archive.
fn is_archive(path: &str) -> bool {
    ends_with_ignore_case(path, ".rwd")
}

/// The paths of the files under `dir`, sorted.
fn folder_files(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    walk(dir, "", &mut names);
    names.sort_unstable();
    names
}

/// Adds the paths of the files under `dir` to `out`, each after `prefix`.
fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.filter_map(Result::ok) {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            log::warn!("{}: not a name paths can give", entry.path().display());
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = format!("{prefix}{name}");
        // Links to folders aren't followed, so that one can't loop.
        match entry.file_type() {
            Ok(t) if t.is_dir() => walk(&entry.path(), &format!("{path}/"), out),
            Ok(t) if t.is_file() || entry.path().is_file() => out.push(path),
            _ => {}
        }
    }
}

impl Skin {
    /// The skin's own version of a file, if it has one: the first depot's
    /// that has it.
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        self.0.iter().find_map(|depot| match depot {
            Depot::Archive(archive) => {
                let mut archive = locked(archive);
                let entry = archive.find(name)?.clone();
                archive.read(&entry).ok()
            }
            Depot::Folder(dir) => std::fs::read(find_path(dir, name)?).ok(),
        })
    }
}

/// A path under `dir`, each of its parts matched without regard to case.
fn find_path(dir: &Path, path: &str) -> Option<PathBuf> {
    (path.split(['/', '\\']))
        .filter(|part| !part.is_empty() && *part != ".")
        .try_fold(dir.to_path_buf(), |at, part| match part {
            ".." => at.parent().map(Path::to_path_buf),
            _ => find_case_insensitive(&at, part),
        })
}

/// The sources an install without `startup/autoexec.txt` is read from.
const DEFAULT_SOURCES: &str = "adddepot Data.rwd\nadddepot Music.rwd\nadddepot Speech.rwd\n";

/// How `startup/autoexec.txt` added a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Added {
    Depot,
    /// A localised one.
    Local,
    Mod,
}

/// One of the game's sources, as it was added.
struct Source {
    added: Added,
    /// Its path as written.
    written: String,
    priority: i32,
    /// An archive's release number and mod name, from its header; 0 and
    /// empty for a folder.
    release: u32,
    mod_name: String,
}

/// Each of `autoexec`'s lines that names a path: its command, the path and
/// its priority.
fn commands(autoexec: &str) -> impl Iterator<Item = (&str, &str, i32)> {
    autoexec.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let (command, path) = (words.next()?, words.next()?);
        // The user's documents folder is the Windows one, which this
        // project has no counterpart to.
        if path.contains('%') {
            return None;
        }
        let priority = words.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Some((command, path, priority))
    })
}

/// The sources `autoexec` adds that are there under `dir`, in the order it
/// adds them: where each is, how and as what path it was added, and its
/// priority.
fn sources(dir: &Path, autoexec: &str) -> Vec<(PathBuf, Added, String, i32)> {
    let mut out = Vec::new();
    for (command, path, priority) in commands(autoexec) {
        let added = [
            ("adddepot", Added::Depot),
            ("addlocaledepot", Added::Local),
            ("addmod", Added::Mod),
        ];
        let Some(&(_, added)) = added.iter().find(|(c, _)| c.eq_ignore_ascii_case(command)) else {
            continue;
        };
        if let Some(found) = find_path(dir, path) {
            out.push((found, added, path.to_string(), priority));
        }
    }
    out
}

/// The folder under `dir` that `autoexec` adds last at the highest
/// priority, there or not; none if it adds only archives.
fn work_folder(dir: &Path, autoexec: &str) -> Option<PathBuf> {
    let mut found: Option<(i32, &str)> = None;
    for (command, path, priority) in commands(autoexec) {
        if !command.eq_ignore_ascii_case("adddepot") || is_archive(path) {
            continue;
        }
        if found.is_none_or(|(p, _)| priority >= p) {
            found = Some((priority, path));
        }
    }
    let (_, path) = found?;
    Some(find_path(dir, path).unwrap_or_else(|| dir.join(path)))
}

impl GameData {
    /// Opens the sources in the game's install directory that its
    /// `startup/autoexec.txt` adds, `Data.rwd` among them, which must be
    /// there.
    pub fn open(dir: &Path) -> Result<Self, String> {
        find_case_insensitive(dir, "Data.rwd")
            .ok_or_else(|| format!("no Data.rwd in {}", dir.display()))?;
        let autoexec = (find_path(dir, "startup/autoexec.txt"))
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| tgi::decode(&b));
        let autoexec = autoexec.as_deref().unwrap_or(DEFAULT_SOURCES);
        let mut game = GameData::without_depots(dir);
        game.work = work_folder(dir, autoexec);
        for (path, added, written, priority) in sources(dir, autoexec) {
            game.add_source(&path, added, written, priority);
        }
        let names: Vec<String> = game.entries().map(str::to_string).collect();
        game.tag = game_tag(&names);
        game.list_tgis();
        Ok(game)
    }

    /// Adds the folder or archive at `path` as one of the game's sources,
    /// and each archive in a folder as one of its own, after it.
    fn add_source(&mut self, path: &Path, added: Added, written: String, priority: i32) {
        let depot = match Depot::open(path) {
            Ok(depot) => depot,
            Err(e) => return log::warn!("{e}"),
        };
        let (release, mod_name, archives) = match &depot {
            Depot::Archive(archive) => match locked(archive).header() {
                Ok(header) => (
                    header.source_check.unwrap_or(0),
                    header.mod_name,
                    Vec::new(),
                ),
                Err(e) => {
                    log::warn!("{}: {e}", path.display());
                    (0, String::new(), Vec::new())
                }
            },
            Depot::Folder(dir) => {
                let mut names = folder_files(dir);
                names.retain(|n| is_archive(n));
                (0, String::new(), names)
            }
        };
        self.push(depot, Some(priority));
        self.sources.push(Source {
            added,
            written: written.clone(),
            priority,
            release,
            mod_name,
        });
        for name in archives {
            let within = match written.ends_with(['/', '\\']) {
                true => format!("{written}{name}"),
                false => format!("{written}/{name}"),
            };
            self.add_source(&path.join(&name), added, within, 0);
        }
    }

    fn without_depots(dir: &Path) -> Self {
        GameData {
            dir: dir.to_path_buf(),
            depots: Vec::new(),
            priorities: Vec::new(),
            sources: Vec::new(),
            entries: Vec::new(),
            paths: HashMap::new(),
            tgis: Vec::new(),
            tag: None,
            parsed: Mutex::default(),
            tables: Mutex::default(),
            given: Vec::new(),
            added: Vec::new(),
            work: None,
        }
    }

    /// The same data opened afresh from the install, the user settings
    /// and depots it was given given again, to take in files written to
    /// its folders since.
    pub fn reopen(&self) -> Result<GameData, String> {
        let mut game = GameData::open(&self.dir)?;
        game.give_user_settings(&self.given);
        for depot in &self.added {
            game.add_depot(depot)?;
        }
        Ok(game)
    }

    /// The folder files this machine is given are written to, such as a
    /// map sent it in a game being set up, laid out as an archive's paths
    /// are: the folder `startup/autoexec.txt` adds last at the highest
    /// priority, which a [reopened](GameData::reopen) copy reads even if
    /// it doesn't yet exist.
    pub fn work_folder(&self) -> Option<&Path> {
        self.work.as_deref()
    }

    /// Where the file at `name`, an archive path, goes in the
    /// [work folder](GameData::work_folder): the one there already, its
    /// path matched without regard to case, else `name`'s own path under
    /// it. None for a name that climbs out of it.
    pub fn work_path(&self, name: &str) -> Option<PathBuf> {
        let work = self.work.as_deref()?;
        if name.split(['/', '\\']).any(|part| part == "..") {
            return None;
        }
        if let Some(found) = find_path(work, name) {
            return Some(found);
        }
        // Into a folder that's there already however it's spelled, rather
        // than a second one beside it.
        let (folder, file) = name.rsplit_once(['/', '\\']).unwrap_or(("", name));
        Some(
            find_path(work, folder)
                .unwrap_or_else(|| work.join(folder))
                .join(file),
        )
    }

    /// Adds the folder or archive at `path` after the depots there are, so
    /// that its files are found where theirs aren't, and the `.tgi` files
    /// its load lists name are loaded after theirs. The game stays the one
    /// [`GameData::tag`] said it was.
    pub fn add_depot(&mut self, path: &Path) -> Result<(), String> {
        if !path.exists() {
            return Err(format!("no {}", path.display()));
        }
        self.push(Depot::open(path)?, None);
        self.added.push(path.to_path_buf());
        self.list_tgis();
        // What was read before may have been read without it.
        self.parsed
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.tables
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        Ok(())
    }

    /// A path more than one of the game's sources has is read from the one
    /// of highest `priority`, of those the last added. One added with no
    /// priority is looked in only for the paths no other has.
    fn push(&mut self, depot: Depot, priority: Option<i32>) {
        let d = self.depots.len();
        let names = depot.names();
        for (i, name) in names.iter().enumerate() {
            let key = name.to_ascii_lowercase();
            let replaces = match self.paths.get(&key) {
                None => true,
                Some(&(had, _)) => priority.is_some() && priority >= self.priorities[had],
            };
            if replaces {
                self.paths.insert(key, (d, i));
            }
        }
        self.depots.push(depot);
        self.priorities.push(priority);
        self.entries.push(names);
    }

    fn list_tgis(&mut self) {
        let names: Vec<String> = self.entries().map(str::to_string).collect();
        self.tgis = listed_tgis(&names, |name| self.text(name));
    }

    /// A nation's skin, from its depots ([`Nation::skin`]), paths in the
    /// install of archives (`.rwd`) or folders: the interface's images as
    /// that nation's player sees them, in place of those of the same paths
    /// in the game's own archives. `None` if none of them are there.
    pub fn skin(&self, depots: &[String]) -> Option<Skin> {
        let depots: Vec<Depot> = (depots.iter())
            .filter_map(|d| {
                let path = find_path(&self.dir, d)?;
                Depot::open(&path).map_err(|e| log::warn!("{e}")).ok()
            })
            .collect();
        (!depots.is_empty()).then_some(Skin(depots))
    }

    /// A file's text, decoded.
    pub(crate) fn text(&self, name: &str) -> Option<String> {
        Some(tgi::decode(&self.read(name)?))
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let (d, i) = *self.paths.get(&name.to_ascii_lowercase())?;
        self.depots[d].read_at(i, &self.entries[d][i])
    }

    /// Every path, in depot order, as the depot it's found in spells it:
    /// those another depot has first are left out.
    fn entries(&self) -> impl Iterator<Item = &str> {
        (self.entries.iter().enumerate())
            .flat_map(|(d, names)| names.iter().enumerate().map(move |(i, n)| (d, i, n)))
            .filter(|(d, i, n)| self.paths.get(&n.to_ascii_lowercase()) == Some(&(*d, *i)))
            .map(|(_, _, n)| n.as_str())
    }

    pub(crate) fn entry_name(&self, (d, i): EntryRef) -> &str {
        &self.entries[d][i]
    }

    /// A `.tgi` file, parsed the first time it's asked for and kept, or
    /// `None` if it isn't there or the game rejects it whole.
    pub(crate) fn parsed(&self, name: &str) -> Option<Arc<tgi::Parsed>> {
        let key = name.to_ascii_lowercase();
        let cached = locked(&self.parsed).get(&key).cloned();
        let parsed = match cached {
            Some(parsed) => parsed,
            None => {
                // Parsed without the lock, so other threads can read other files.
                let parsed = Arc::new(tgi::parse_bytes(&self.read(name)?));
                for w in parsed.warnings.iter().filter(|w| w.rejects) {
                    log::warn!("{name}:{}: {}, so the file is left out", w.line, w.message);
                }
                locked(&self.parsed).entry(key).or_insert(parsed).clone()
            }
        };
        (!parsed.rejected()).then_some(parsed)
    }

    /// The `.tgi` files named, parsed, in the order given, leaving out any
    /// that aren't there.
    pub(crate) fn parse_named<'n>(
        &self,
        names: impl IntoIterator<Item = &'n str>,
    ) -> Vec<(String, Arc<tgi::Parsed>)> {
        (names.into_iter())
            .filter_map(|n| Some((n.to_string(), self.parsed(n)?)))
            .collect()
    }

    /// Has the user settings `given`, by name, such as on the command line,
    /// stand over those the user's settings file and the data set: before
    /// anything has read them.
    pub fn give_user_settings(&mut self, given: &[(String, String)]) {
        self.given = given.to_vec();
    }

    /// The user's own settings, parsed, the one that wins first: those
    /// [given](GameData::give_user_settings), then those of `User/UVars.tgi`
    /// in the install's folder. Both stand over the data's `UVars` files.
    pub(crate) fn user_settings(&self) -> Vec<(String, Arc<tgi::Parsed>)> {
        let lines: String = (self.given.iter())
            .map(|(name, value)| format!("\t{name} = {value}\n"))
            .collect();
        let given = tgi::parse(&format!("[Vars]\n{{\n{lines}}}\n"));
        let file = find_path(&self.dir, "User/UVars.tgi")
            .and_then(|path| std::fs::read(path).ok())
            .map(|bytes| tgi::parse(&tgi::decode(&bytes)));
        let given = ("given".to_string(), Arc::new(given));
        let file = file.map(|f| ("user/uvars.tgi".to_string(), Arc::new(f)));
        [given].into_iter().chain(file).collect()
    }

    /// Every `<stem>*.tgi` at the root, parsed, in the order the game reads
    /// them: by name rather than from the load lists, a later one's
    /// settings replacing an earlier's.
    pub(crate) fn settings_files(&self, stem: &str) -> Vec<(String, Arc<tgi::Parsed>)> {
        let stem = stem.to_ascii_lowercase();
        let mut names =
            self.entry_names(|n| !n.contains('/') && n.starts_with(&stem) && n.ends_with(".tgi"));
        names.sort_by_key(|n| n.to_ascii_lowercase());
        self.parse_named(names.iter().map(String::as_str))
    }

    /// The `Vars` blocks of the [settings files](GameData::settings_files)
    /// of `stem`, the last read first.
    pub(crate) fn settings<T: serde::de::DeserializeOwned + 'static>(&self, stem: &str) -> Vec<T> {
        let files = self.settings_files(stem);
        let mut vars: Vec<T> = scoped(&files).iter().flat_map(|f| f.read("Vars")).collect();
        vars.reverse();
        vars
    }

    /// A file every game has, lower-case, after the game's own version of
    /// it, which takes precedence: `Game/SVars.tgi` gives
    /// `game/svars_aa.tgi` then `game/svars.tgi` for AA.
    pub(crate) fn versions(&self, file: &str) -> Vec<String> {
        let file = file.to_ascii_lowercase();
        let own = self.tag.as_ref().and_then(|tag| {
            let (stem, ext) = file.rsplit_once('.')?;
            Some(format!("{stem}_{tag}.{ext}"))
        });
        own.into_iter().chain([file]).collect()
    }

    /// The blocks of `kind` that read as `T` in each of `file`'s
    /// [versions](GameData::versions) the game loads, the game's own first;
    /// the files `also` passes, by lower-case path, are read with them for
    /// their templates.
    pub(crate) fn read_versions<T: serde::de::DeserializeOwned + 'static>(
        &self,
        file: &str,
        kind: &str,
        also: impl Fn(&str) -> bool,
    ) -> Vec<Vec<T>> {
        let versions = self.versions(file);
        let files = self.parse_tgis(|n| versions.iter().any(|v| v == n) || also(n));
        let files = scoped(&files);
        (versions.iter())
            .map(|v| {
                let file = files.iter().find(|f| f.file.eq_ignore_ascii_case(v));
                file.into_iter().flat_map(|f| f.read(kind)).collect()
            })
            .collect()
    }

    /// The world rule `ids`, the game's own where it has one in place of
    /// the one every game has.
    pub(crate) fn world_rule(&self, ids: &str) -> Option<defs::WorldRule> {
        let ids = Some(Id::from(ids));
        (self.world_rules().iter()).find(|r| r.ids == ids).cloned()
    }

    /// Every world rule, those every game has first, each replaced by the
    /// game's own of the same id where it has one, then the game's others.
    pub(crate) fn world_rules(&self) -> Arc<Vec<defs::WorldRule>> {
        self.kept("world_rules", || self.read_world_rules())
    }

    fn read_world_rules(&self) -> Vec<defs::WorldRule> {
        // The templates are there for the rules to inherit from.
        let versions: Vec<Vec<defs::WorldRule>> =
            self.read_versions("Game/world_rules.tgi", "WorldRule", |n| {
                n.starts_with("templates/")
            });
        let mut rules: Vec<defs::WorldRule> = Vec::new();
        // Every game's file first, for the game's own to replace.
        for rule in versions.into_iter().rev().flatten() {
            // A refused one stays in its file, which ends with it.
            if rule.refused().is_some() {
                continue;
            }
            match rules
                .iter_mut()
                .find(|r| r.ids.is_some() && r.ids == rule.ids)
            {
                Some(had) => *had = rule,
                None => rules.push(rule),
            }
        }
        rules
    }

    /// What `build` makes, made the first time `key` is asked for and kept.
    /// Each key is always built as the same type. Built without holding
    /// any lock, as building one table often asks for others; two threads
    /// asking at once may both build it, and the first one kept wins.
    pub(crate) fn kept<T: Send + Sync + 'static>(
        &self,
        key: &'static str,
        build: impl FnOnce() -> T,
    ) -> Arc<T> {
        let found = locked(&self.tables).get(key).cloned();
        let kept = found.unwrap_or_else(|| {
            let built: Arc<dyn Any + Send + Sync> = Arc::new(build());
            locked(&self.tables).entry(key).or_insert(built).clone()
        });
        kept.downcast()
            .unwrap_or_else(|_| panic!("{key} kept as another type"))
    }

    pub fn exists(&self, name: &str) -> bool {
        self.paths.contains_key(&name.to_ascii_lowercase())
    }

    /// Archive paths whose lower-case form passes `filter`.
    pub(crate) fn entry_names(&self, filter: impl Fn(&str) -> bool) -> Vec<String> {
        self.entries()
            .filter(|n| filter(&n.to_ascii_lowercase()))
            .map(str::to_string)
            .collect()
    }

    /// This project's own `.tgi` files, those under `Modern/`, parsed, in
    /// the order their depots are looked in.
    pub(crate) fn modern_files(&self) -> Vec<(String, Arc<tgi::Parsed>)> {
        let names = self.entry_names(|n| n.starts_with("modern/") && n.ends_with(".tgi"));
        self.parse_named(names.iter().map(String::as_str))
    }

    /// The textures this project's own `kind` blocks give, by the key
    /// `pick` finds in each with its texture, the first of each key kept and
    /// each texture named from its file.
    pub(crate) fn modern_textures<T, K>(
        &self,
        kind: &str,
        pick: impl Fn(T) -> Option<(K, String)>,
    ) -> HashMap<K, String>
    where
        T: serde::de::DeserializeOwned + 'static,
        K: Eq + std::hash::Hash,
    {
        let files = self.modern_files();
        let mut out = HashMap::new();
        for file in scoped(&files) {
            for (key, texture) in file.read::<T>(kind).filter_map(&pick) {
                (out.entry(key)).or_insert_with(|| beside(file.file, texture.trim()));
            }
        }
        out
    }

    /// Every `.tgi` file the game loads whose lower-case path passes
    /// `filter`, parsed, in the order the game loads them, each as far as
    /// it's read ([`cut_short`]); with them the files whose templates every
    /// later file sees, so that [`scoped`] finds those.
    pub(crate) fn parse_tgis(
        &self,
        filter: impl Fn(&str) -> bool,
    ) -> Vec<(String, Arc<tgi::Parsed>)> {
        let cut = self.kept("cut_short", || {
            cut_short(&self.parse_named(self.tgis.iter().map(String::as_str)))
        });
        (self.tgis.iter())
            .filter_map(|n| {
                let lower = n.to_ascii_lowercase();
                let parsed = cut.get(&lower).cloned().or_else(|| self.parsed(n))?;
                let wanted = filter(&lower) || tgi::Templates::shared_by(&parsed.root);
                wanted.then(|| (n.clone(), parsed))
            })
            .collect()
    }

    /// The blocks of `kind` that read as `T` in every `.tgi` file the game
    /// loads whose lower-case path passes `filter`, in the order it loads
    /// them.
    pub(crate) fn read_all<T: serde::de::DeserializeOwned + 'static>(
        &self,
        filter: impl Fn(&str) -> bool,
        kind: &str,
    ) -> Vec<T> {
        let files = self.parse_tgis(filter);
        let files = scoped(&files);
        files.iter().flat_map(|f| f.read(kind)).collect()
    }

    /// Archive paths of all maps, sorted.
    pub fn map_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .entries()
            .filter(|n| ends_with_ignore_case(n, ".rmp"))
            .collect();
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names
    }

    /// Finds a map by archive path or by file name without extension.
    pub fn find_map(&self, name: &str) -> Option<String> {
        self.map_names()
            .into_iter()
            .find(|n| n.eq_ignore_ascii_case(name) || map_title(n).eq_ignore_ascii_case(name))
            .map(str::to_string)
    }

    /// Which game the data is of, by its own name for itself, as
    /// [`game_tag`] finds it, such as `aa`.
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }

    /// Whether this is the data of the game tagged `tag`: whether it has
    /// that game's load list, whatever else, such as a mod's, it has too.
    pub fn is_of(&self, tag: &str) -> bool {
        let list = format!("index_{}.lst", tag.to_ascii_lowercase());
        self.paths.contains_key(&list)
    }

    pub fn open_map(&self, name: &str) -> Result<Map<Cursor<Vec<u8>>>, String> {
        let bytes = self
            .read(name)
            .ok_or_else(|| format!("{name}: not found"))?;
        Map::new(Cursor::new(bytes)).map_err(|e| format!("{name}: {e}"))
    }

    /// Whether it's night under a sun of this diffuse colour; never, if the
    /// settings don't say how dark night is.
    pub fn night(&self, [r, g, b]: [f32; 3]) -> bool {
        let threshold = self.svar(|v| v.sun_night_threshold);
        threshold.is_some_and(|t| r + g + b < t)
    }

    /// Attack efficiency a second a regiment gains while below its
    /// target, and loses while above it, for those the data sets.
    pub fn efficiency_rates(&self) -> [Option<f32>; 2] {
        [
            self.svar(|v| v.attack_efficiency_climbing),
            self.svar(|v| v.attack_efficiency_falling),
        ]
    }

    /// How many times its own top speed a regiment's member catching up
    /// with its place goes at most, if the data says.
    pub fn catchup_speed(&self) -> Option<f32> {
        self.svar(|v| v.mover_catchup_speed)
    }

    /// The seconds a regiment's member sent off on a move of its own stays
    /// out of its regiment's zone before it gives up and goes back, if the
    /// data says.
    pub fn reattach_seconds(&self) -> Option<f32> {
        self.svar(|v| v.mover_detached_seconds_until_reattach)
    }

    /// The seconds a unit leaves a thing it found no way to out of what
    /// it picks to go for, if the data says.
    pub fn unreachable_seconds(&self) -> Option<f32> {
        self.svar(|v| v.bad_target_expiration_seconds)
    }

    /// The seconds a regiment's member stays away from it, resting or
    /// going back, before it's set down by its place, if the data says.
    pub fn teleport_seconds(&self) -> Option<f32> {
        self.svar(|v| v.mover_detached_seconds_until_teleport)
    }

    /// How near the end of a leg a unit taking it up has to be to pass
    /// it, if the data says.
    pub fn leg_reach(&self) -> Option<f32> {
        self.svar(|v| v.reached_destination_threshold)
    }

    /// The least a regiment's banner goes a second catching up with its
    /// leader, if the data says.
    pub fn banner_catchup_floor(&self) -> Option<f32> {
        self.svar(|v| v.banner_min_catchup_speed)
    }

    /// The longest a regiment's offset from the middle of several sent
    /// together is cut to, if the data says.
    pub fn group_zone_range_min(&self) -> Option<f32> {
        self.svar(|v| v.group_zone_range_min)
    }

    /// The least speed a group hands a regiment, if the data says.
    pub fn group_speed_minimum(&self) -> Option<f32> {
        self.svar(|v| v.group_speed_minimum)
    }

    /// How far outside an enemy thing's guard zone a group times its
    /// regiments' arrival, if the data says.
    pub fn group_supply_zone_buffer(&self) -> Option<f32> {
        self.svar(|v| v.group_supply_zone_buffer)
    }

    /// The seconds after its order before which a regiment doesn't give up
    /// a move, if the data says.
    pub fn move_fail_seconds(&self) -> Option<f32> {
        self.svar(|v| v.move_fail_seconds)
    }

    /// How far from where a lone recruit is looked for room the search's
    /// later rings are centred.
    pub fn recruit_search_step(&self) -> Option<f32> {
        self.svar(|v| v.recruit_search_radius_small)
    }

    /// Seconds since a site's health last changed that it counts as being
    /// worked on.
    pub fn active_construction_seconds(&self) -> Option<f32> {
        self.svar(|v| v.active_construction_timeout)
    }

    /// Seconds an enemy's damage keeps what it hurt under siege.
    pub fn siege_seconds(&self) -> Option<f32> {
        self.svar(|v| v.under_siege_recently_damaged_seconds)
    }

    /// What a building's aircraft are rebuilt and repaired at while it's
    /// under siege, as a share of their usual rate.
    pub fn denizen_siege_rate(&self) -> Option<f32> {
        self.svar(|v| v.denizen_resupply_rate_under_siege)
    }

    /// `KillCreditTimeout`, in seconds.
    pub fn kill_credit_seconds(&self) -> Option<f32> {
        self.svar(|v| v.kill_credit_timeout)
    }

    /// `AbilityScoreAttackerBonus`.
    pub fn attacker_bonus(&self) -> Option<f32> {
        self.svar(|v| v.ability_score_attacker_bonus)
    }

    /// `SAITriggerTeamCommandPriority`.
    pub fn trigger_flare_priority(&self) -> Option<f32> {
        self.svar(|v| v.trigger_team_command_priority)
    }

    /// `KillTargetIsHighestPriority`.
    pub fn attack_target_first(&self) -> Option<bool> {
        self.svar(|v| v.kill_target_is_highest_priority)
    }

    /// `CAITargetInRangeZOCMultiplier`.
    pub fn pursuit_reach(&self) -> Option<f32> {
        self.svar(|v| v.target_in_range_zoc_multiplier)
    }

    /// `EngagementShowReverseRZOD`.
    pub fn reveal_attacker(&self) -> Option<bool> {
        self.svar(|v| v.engagement_show_reverse_rzod)
    }

    /// `CaptureHealthFactor`.
    pub fn capture_health(&self) -> Option<f32> {
        self.svar(|v| v.capture_health_factor)
    }

    /// `BodyRestoreDisabledHealthRatio`.
    pub fn restore_health(&self) -> Option<f32> {
        self.svar(|v| v.body_restore_disabled_health_ratio)
    }

    /// `EngageReactionTimeRange`, in seconds.
    pub fn engage_reaction(&self) -> Option<f32> {
        self.svar(|v| v.engage_reaction_time_range)
    }

    /// `UAICachedORActorListTimeout`, in seconds.
    pub fn candidates_kept(&self) -> Option<f32> {
        self.svar(|v| v.cached_actor_list_timeout)
    }

    /// How far around them city centres hold sway, by template id, including
    /// the ids the game has since renamed.
    pub fn city_zones(&self) -> HashMap<Id, f32> {
        // A city's other buildings have the component with no zone.
        self.by_template(|t| {
            let zone = t.city_component.as_ref()?.zone_radius;
            zone.filter(|&r| r > 0.0)
        })
    }

    /// The organization templates that fly no banner, such as animal herds:
    /// part of the scenery, which players can't pick.
    pub fn scenery(&self) -> HashSet<Id> {
        self.templates_where(|t| {
            let icon = t.view.as_ref().and_then(|v| v.banner_icon.as_deref());
            t.organization_component.is_some() && icon.and_then(ui_path).is_none()
        })
    }

    /// How fast each template that moves moves at most, in world units a
    /// second, by template id.
    pub fn speeds(&self) -> HashMap<Id, f32> {
        self.by_template(|t| t.mover_component.as_ref()?.speed_max.filter(|&s| s > 0.0))
    }

    /// The components each template gives its things, a bit each of
    /// [`tgck::map::COMPONENTS`], by template; read once.
    pub fn template_components(&self) -> Arc<HashMap<Id, u32>> {
        self.kept("template components", || {
            self.by_template(|t| Some(component_bits(t)))
        })
    }

    /// The templates `has` holds of, including the ids the game has since
    /// renamed.
    pub(crate) fn templates_where(&self, has: impl Fn(&defs::Thing) -> bool) -> HashSet<Id> {
        self.by_template(|t| has(t).then_some(()))
            .into_keys()
            .collect()
    }

    /// What `of` finds in each template that has it, by template id,
    /// including the ids the game has since renamed.
    pub(crate) fn by_template<T: Clone>(
        &self,
        of: impl Fn(&defs::Thing) -> Option<T>,
    ) -> HashMap<Id, T> {
        let mut out = HashMap::new();
        for t in &self.definitions().things {
            if let Some(v) = of(&t.thing) {
                out.insert(t.id.clone(), v);
            }
        }
        add_renames(&mut out, &self.translations(), "Thing");
        out
    }

    /// The renames `translate.tgi` lists, read once.
    pub(crate) fn translations(&self) -> Arc<Vec<defs::Translate>> {
        self.kept("translations", || {
            let text = self.text("translate.tgi");
            translations(text.as_deref().unwrap_or(""))
        })
    }

    /// Every `.tgi` file's [`Definitions`]: there are thousands of
    /// templates and much of the game asks after them.
    pub(crate) fn definitions(&self) -> Arc<Definitions> {
        self.kept("definitions", || {
            Definitions::new(&self.parse_tgis(|_| true))
        })
    }

    /// How much of the `.tgi` data the definitions read: each top-level
    /// block is read as every type its kind is read as, or counted as unread
    /// where there is none. Templates count through the blocks that inherit
    /// from them.
    pub fn coverage(&self) -> tgi::Coverage {
        let files = self.parse_tgis(|_| true);
        let files = scoped(&files);
        let mut coverage = tgi::Coverage::default();
        for (block, t) in
            (files.iter()).flat_map(|f| f.root.blocks().map(|b| (b, Some(&f.templates))))
        {
            if !block.kind().unwrap_or("").eq_ignore_ascii_case("template") {
                reads::count(&mut coverage, block, t);
            }
        }
        coverage
    }

    /// How much of the sun's ambient and diffuse light the ground
    /// reflects, all of each where the settings don't say.
    pub fn terrain_light(&self) -> [f32; 2] {
        [
            self.avar(|v| v.terrain_ambient).unwrap_or(1.0),
            self.avar(|v| v.terrain_diffuse).unwrap_or(1.0),
        ]
    }

    /// What the sun's light is multiplied by while the game is paused,
    /// none of it taken away where the settings don't say.
    pub fn paused_dimmer(&self) -> f32 {
        let dimmer = self.avar(|v| v.sun_dimmer_multiplier_when_paused);
        dimmer.unwrap_or(1.0).max(0.0)
    }

    /// The share of the sun's light a shadow takes away, all of it where
    /// the settings don't say.
    pub fn shadow_shade(&self) -> f32 {
        let shade = self.avar(|v| v.dynamic_shadow_sun_modulate);
        shade.unwrap_or(1.0).clamp(0.0, 1.0)
    }

    /// The lighting presets the player can pick from, by id.
    pub fn sun_presets(&self) -> Vec<defs::Sun> {
        let mut out: Vec<defs::Sun> = self.read_all(|n| n.starts_with("sun/"), "Sun");
        out.sort_by(|a, b| a.ids.cmp(&b.ids));
        out
    }

    /// The sun a new map starts with, its direction unit length.
    pub fn new_map_sun(&self) -> NewSun {
        let [x, y, z] = self.svar_or(|v| v.sun_direction, [1.0, 1.0, -2.0]);
        let length = (x * x + y * y + z * z).sqrt();
        NewSun {
            direction: match length > 0.0 {
                true => [x / length, y / length, z / length],
                false => [x, y, z],
            },
            dimmer: self.svar_or(|v| v.sun_dimmer, 1.0),
            diffuse: self.svar_or(|v| v.sun_diffuse, [1.0; 3]),
            ambient: self.svar_or(|v| v.sun_ambient, [0.8; 3]),
            specular: self.svar_or(|v| v.sun_specular, [0.0; 3]),
        }
    }

    /// How far beyond a blocking building's footprint the ground must be
    /// clear for it to be put there, in world units.
    pub fn building_padding(&self) -> Option<f32> {
        self.svar(|v| v.building_padding_meters)
    }

    /// What a short-range route keeps to, as [`defs::SVars`] has it:
    /// the wait, examined, moving and accuracy limits.
    pub fn low_pathing(&self) -> (Option<f32>, Option<u32>, Option<u32>, Option<u32>) {
        (
            self.svar(|v| v.low_pathing_wait_minimum),
            self.svar(|v| v.low_pathing_examined_max),
            self.svar(|v| v.low_pathing_ignore_moving_depth),
            self.svar(|v| v.low_pathing_accuracy_depth),
        )
    }

    /// The steepest the ground round a levelled building is left, in
    /// metres up per metre across.
    pub fn elevation_slope_max(&self) -> f32 {
        self.svar_or(|v| v.elevation_slope_max, 0.5)
    }

    /// The templates whose things each side numbers.
    pub fn numbered(&self) -> HashSet<Id> {
        self.templates_where(|t| t.numbered == Some(true))
    }

    /// The templates whose things fly.
    pub fn flying(&self) -> HashSet<Id> {
        self.templates_where(|t| t.has(|f| f.flying))
    }
}

/// A new map's sun, from [`GameData::new_map_sun`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NewSun {
    pub direction: [f32; 3],
    pub dimmer: f32,
    pub diffuse: [f32; 3],
    pub ambient: [f32; 3],
    pub specular: [f32; 3],
}

/// Gives the old ids that maps may still use the entries of their
/// replacements, as `translate.tgi` lists them for `node`, e.g. `Thing`:
/// one step on, so an id renamed to one that's itself only a rename has
/// none, and in place of any entry still made under the old id.
pub(crate) fn add_renames<T: Clone>(
    entries: &mut HashMap<Id, T>,
    translations: &[defs::Translate],
    node: &str,
) {
    let renamed: Vec<(Id, Option<T>)> = renames(translations, node)
        .into_iter()
        .map(|(old, new)| {
            let entry = entries.get(&new).cloned();
            (old, entry)
        })
        .collect();
    for (old, entry) in renamed {
        match entry {
            Some(e) => entries.insert(old, e),
            None => entries.remove(&old),
        };
    }
}

/// The renames a `translate.tgi` text lists.
fn translations(text: &str) -> Vec<defs::Translate> {
    (tgi::parse(text).root.blocks_of("Translate"))
        .filter_map(|t| logged("translate.tgi", t, reads::decode(t, None)))
        .collect()
}

/// Old ids of `node`s that maps may still use, to their replacements, from
/// `translate.tgi`. Where an id is renamed more than once the first counts.
pub(crate) fn renames(translations: &[defs::Translate], node: &str) -> HashMap<Id, Id> {
    let mut out = HashMap::new();
    for t in translations {
        if !t
            .node
            .as_deref()
            .is_some_and(|n| n.trim().eq_ignore_ascii_case(node))
        {
            continue;
        }
        if let (Some(old), Some(new)) = (&t.ids_old, &t.ids_new) {
            out.entry(old.clone()).or_insert(new.clone());
        }
    }
    out
}

/// The id the game looks `id` up by.
pub(crate) fn renamed(renames: &HashMap<Id, Id>, id: &Id) -> Id {
    renames.get(id).unwrap_or(id).clone()
}

/// What a game names its own versions of the files every game has with:
/// the part after `index_` of a load list at the top of its archives, such
/// as `aa` for `index_aa.lst`. Where there are several such lists, the one
/// whose tag the game's own tuning file carries. None where there's no such
/// list.
fn game_tag(entries: &[String]) -> Option<String> {
    let mut tags: Vec<String> = (entries.iter())
        .filter(|n| !n.contains('/'))
        .filter_map(|n| {
            let lower = n.to_ascii_lowercase();
            let tag = lower.strip_prefix("index_")?.strip_suffix(".lst")?;
            (!tag.is_empty()).then(|| tag.to_string())
        })
        .collect();
    tags.sort_unstable();
    tags.dedup();
    if tags.len() > 1 {
        let own = |tag: &String| {
            let svars = format!("game/svars_{tag}.tgi");
            entries.iter().any(|n| n.eq_ignore_ascii_case(&svars))
        };
        let owned: Vec<String> = tags.iter().filter(|t| own(t)).cloned().collect();
        if !owned.is_empty() {
            tags = owned;
        }
        if tags.len() > 1 {
            log::warn!("load lists for more than one game: {}", tags.join(", "));
        }
    }
    tags.into_iter().next()
}

/// The `.tgi` files the game loads, by archive path, in its order: those
/// the `index*.lst` lists at the archive's root name, in turn, where a line
/// naming another list takes in its files there and then. `entries` are the
/// archive paths, `read` gives a list's text.
fn listed_tgis(entries: &[String], mut read: impl FnMut(&str) -> Option<String>) -> Vec<String> {
    let mut roots: Vec<&str> = entries
        .iter()
        .map(String::as_str)
        .filter(|n| {
            !n.contains('/')
                && starts_with_ignore_case(n, "index")
                && ends_with_ignore_case(n, ".lst")
        })
        .collect();
    roots.sort_unstable();
    roots.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let names = |_: &str, line: &str| {
        let spec = line.replace('\\', "/");
        matching(&spec, entries)
            .into_iter()
            .map(str::to_string)
            .collect()
    };
    for root in roots {
        walk_list(root, &mut read, &names, &mut |path| {
            if ends_with_ignore_case(&path, ".tgi") && seen.insert(path.to_ascii_lowercase()) {
                out.push(path);
            }
        });
    }
    out
}

/// Gives `take` the paths a load list names, in order: `names` turns each
/// of its lines, past any `;` comment, into paths, given the list's own,
/// and a path that's another list is read there and then in its place. A
/// list naming itself, directly or not, stops there.
pub(crate) fn walk_list(
    list: &str,
    read: &mut impl FnMut(&str) -> Option<String>,
    names: &impl Fn(&str, &str) -> Vec<String>,
    take: &mut impl FnMut(String),
) {
    walk_open(list, read, names, take, &mut Vec::new());
}

/// [`walk_list`], `open` holding the lists being read.
fn walk_open(
    list: &str,
    read: &mut impl FnMut(&str) -> Option<String>,
    names: &impl Fn(&str, &str) -> Vec<String>,
    take: &mut impl FnMut(String),
    open: &mut Vec<String>,
) {
    let lower = list.to_ascii_lowercase();
    if open.contains(&lower) {
        return;
    }
    let Some(text) = read(list) else {
        return;
    };
    open.push(lower);
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        for path in names(list, line) {
            match ends_with_ignore_case(&path, ".lst") {
                true => walk_open(&path, read, names, take, open),
                false => take(path),
            }
        }
    }
    open.pop();
}

/// The archive paths a list's line names: the one path, or where its file
/// name has a `*`, the files in that one folder it matches, in plain
/// character order.
fn matching<'a>(spec: &str, entries: &'a [String]) -> Vec<&'a str> {
    let (dir, file) = spec.rsplit_once('/').unwrap_or(("", spec));
    let pattern = file.to_ascii_lowercase();
    let mut out: Vec<&str> = entries
        .iter()
        .map(String::as_str)
        .filter(|n| {
            let (d, f) = n.rsplit_once('/').unwrap_or(("", n));
            d.eq_ignore_ascii_case(dir) && wildcard(&pattern, &f.to_ascii_lowercase())
        })
        .collect();
    out.sort_unstable_by_key(|n| n.rsplit('/').next().unwrap_or(n));
    out
}

/// Whether `name` matches `pattern`, where each `*` stands for any run of
/// characters.
fn wildcard(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// A map's file name without its `.rmp` extension.
pub fn map_title(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    match ends_with_ignore_case(file, ".rmp") {
        true => &file[..file.len() - 4],
        false => file,
    }
}

/// Whether `s` starts with `prefix`, ignoring ASCII case.
pub(crate) fn starts_with_ignore_case(s: &str, prefix: &str) -> bool {
    (s.as_bytes().get(..prefix.len())).is_some_and(|b| b.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// Whether `s` ends with `suffix`, ignoring ASCII case.
pub(crate) fn ends_with_ignore_case(s: &str, suffix: &str) -> bool {
    let at = s.len().checked_sub(suffix.len());
    at.is_some_and(|i| s.as_bytes()[i..].eq_ignore_ascii_case(suffix.as_bytes()))
}

fn find_case_insensitive(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

/// `value` trimmed, unless that leaves nothing or `null`, which is how the
/// files say there's none.
pub(crate) fn named(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty() && !value.eq_ignore_ascii_case("null")).then_some(value)
}

pub(crate) fn not_null(id: Option<Id>) -> Option<Id> {
    id.filter(|id| named(id.as_str()).is_some())
}

/// The ids a comma separated list names.
pub(crate) fn listed(list: Option<&str>) -> Vec<Id> {
    let ids = list.unwrap_or("").split(',').filter_map(named);
    ids.map(Id::from).collect()
}

/// Whether a field names `what`, ignoring case.
pub(crate) fn is(name: &Option<String>, what: &str) -> bool {
    name.as_deref()
        .is_some_and(|n| n.eq_ignore_ascii_case(what))
}

/// The archive path of an icon a block in `file` names, if it names one.
pub(crate) fn icon_beside(file: &str, icon: Option<&str>) -> Option<String> {
    let icon = named(icon?.split_whitespace().next()?)?;
    Some(beside(file, icon))
}

/// A path a file gives relative to its own folder, unless it starts with `/`.
/// The data separates folders with either slash.
pub(crate) fn beside(file: &str, path: &str) -> String {
    let path = path.replace('\\', "/");
    match path.strip_prefix('/') {
        Some(abs) => abs.to_string(),
        None => match file.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{path}"),
            None => path,
        },
    }
}

/// The numbered files a `%d` pattern names, counting up from 0 or 1 for as
/// long as they're there; a pattern without one names a single file.
pub(crate) fn frames(pattern: &str, exists: impl Fn(&str) -> bool) -> Vec<String> {
    if !pattern.contains("%d") {
        return exists(pattern)
            .then(|| pattern.to_string())
            .into_iter()
            .collect();
    }
    let frame = |n: usize| pattern.replace("%d", &n.to_string());
    let first = usize::from(!exists(&frame(0)));
    (first..).map(frame).take_while(|f| exists(f)).collect()
}

/// The archive path a field names, if it names one.
pub(crate) fn archive_path(value: &str) -> Option<String> {
    named(value.trim().trim_start_matches('/')).map(str::to_string)
}

/// The archive path of an interface image, whose `%s` folder, for a
/// screen size, is empty for the default images.
pub(crate) fn ui_path(path: &str) -> Option<String> {
    let path = named(path.split_whitespace().next()?)?;
    Some(path.replace("%s/", "").trim_start_matches('/').to_string())
}

/// The components `t` has, a bit each of [`tgck::map::COMPONENTS`].
fn component_bits(t: &defs::Thing) -> u32 {
    let has = [
        ("Body", t.body_component.is_some()),
        ("Projectile", t.projectile_component.is_some()),
        ("Character", t.character_component.is_some()),
        ("Mover", t.mover_component.is_some()),
        ("Performer", t.performer_component.is_some()),
        ("Properties", t.properties_component.is_some()),
        ("Organization", t.organization_component.is_some()),
        ("Element", t.element_component.is_some()),
        ("Economy", t.economy_component.is_some()),
        ("Denizen", t.denizen_component.is_some()),
        ("Supply", t.supply_component.is_some()),
        ("Structure", t.structure_component.is_some()),
        ("Settlement", t.settlement_component.is_some()),
        ("Construction", t.construction_component.is_some()),
        ("Recruit", t.recruit_component.is_some()),
        ("Experience", t.experience_component.is_some()),
        ("Builder", t.builder_component.is_some()),
        ("MobileDeployment", t.mobile_deployment_component.is_some()),
        ("Defender", t.defender_component.is_some()),
        ("Research", t.research_component.is_some()),
        ("Detection", t.detection_component.is_some()),
        ("Aircraft", t.aircraft_component.is_some()),
        ("Transport", t.transport_component.is_some()),
        ("Flare", t.flare_component.is_some()),
        ("MetaGame", t.meta_game_component.is_some()),
        ("City", t.city_component.is_some()),
        ("HQ", t.hq_component.is_some()),
    ];
    let names = &tgck::map::COMPONENTS;
    (has.iter().filter(|(_, has)| *has))
        .filter_map(|(name, _)| names.iter().position(|n| n == name))
        .fold(0, |bits, bit| bits | 1 << bit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_that_dont_read_are_left_out_with_a_warning() {
        let files = [(
            "terrain/t.tgi".to_string(),
            tgi::parse(
                "[Terrain]\n{\n\tbase_priority = high\n}\n[Terrain]\n{\n\tbase_priority = 2\n}\n",
            ),
        )];
        let files = scoped(&files);
        let mut read: Vec<defs::Terrain> = Vec::new();
        let logged = warnings(|| read = files[0].read("Terrain").collect());
        assert_eq!(
            read.iter().map(|t| t.base_priority).collect::<Vec<_>>(),
            [2]
        );
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert!(
            logged[0].starts_with("terrain/t.tgi:3: Terrain block doesn't read: "),
            "{}",
            logged[0]
        );
    }

    /// The first block of `kind` in `text`, read as `T`.
    pub(crate) fn read<T: serde::de::DeserializeOwned>(text: &str, kind: &str) -> T {
        let parsed = tgi::parse(text);
        let templates = tgi::Templates::new([&parsed.root]);
        let block = parsed.root.blocks_of(kind).next().unwrap();
        templates.deserialize(block).unwrap()
    }

    /// Every block of `kind` in `text`, read as `T`.
    pub(crate) fn read_all<T: serde::de::DeserializeOwned>(text: &str, kind: &str) -> Vec<T> {
        let parsed = tgi::parse(text);
        let templates = tgi::Templates::new([&parsed.root]);
        let blocks = parsed.root.blocks_of(kind);
        blocks.map(|b| templates.deserialize(b).unwrap()).collect()
    }

    /// The warnings `f` logs on this thread, which is its own for each test.
    pub(crate) fn warnings(f: impl FnOnce()) -> Vec<String> {
        use std::cell::RefCell;

        thread_local! {
            static LOGGED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        }
        struct Capture;
        impl log::Log for Capture {
            fn enabled(&self, metadata: &log::Metadata) -> bool {
                metadata.level() <= log::Level::Warn
            }
            fn log(&self, record: &log::Record) {
                LOGGED.with(|l| l.borrow_mut().push(record.args().to_string()));
            }
            fn flush(&self) {}
        }
        static INSTALL: std::sync::Once = std::sync::Once::new();
        INSTALL.call_once(|| {
            log::set_logger(&Capture).unwrap();
            log::set_max_level(log::LevelFilter::Warn);
        });
        LOGGED.with(|l| l.borrow_mut().clear());
        f();
        LOGGED.with(|l| l.take())
    }

    /// Game data with no archives, for what doesn't read any.
    pub(crate) fn empty() -> GameData {
        GameData::without_depots(Path::new(""))
    }

    /// A folder of `files`, by path, for a test called `name`.
    pub(crate) fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tgdata-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn subsets_of_the_files_see_the_shared_templates() {
        let dir = folder(
            "shared-templates",
            &[
                ("index.lst", "Templates/sun.tgi\nSun/dusk.tgi\n"),
                (
                    "Templates/sun.tgi",
                    "[template Sun]\n{\n\tpoint3 diffuse = 1,1,1\n\
                     \tpoint3 ambient = 0.8,0.8,0.8\n\tpoint3 specular = 0.5,0.5,0.5\n}\n",
                ),
                (
                    "Sun/dusk.tgi",
                    "[Sun Template=Sun]\n{\n\tIDS = dusk\n\tdiffuse = 1,0,0\n}\n",
                ),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let suns = game.sun_presets();
        assert_eq!(suns.len(), 1);
        assert_eq!(suns[0].diffuse, [1.0, 0.0, 0.0]);
        assert_eq!(suns[0].ambient, [0.8, 0.8, 0.8]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_things_flagged_radar_are_on_it_as_their_templates_last_set_it() {
        let dir = folder(
            "radar",
            &[
                ("index.lst", "Templates/actor.tgi\nThings/things.tgi\n"),
                (
                    "Templates/actor.tgi",
                    "[template Actor]\n{\n\t[Flags]\n\t{\n\t\tbool radar = true\n\t}\n}\n",
                ),
                (
                    "Things/things.tgi",
                    "[Thing Template=Actor]\n{\n\tIDS = house\n}\n\
                     [Thing Template=Actor]\n{\n\tIDS = block\n\t[Flags]\n\t{\n\t\tradar = false\n\t}\n}\n\
                     [Thing Template=Actor]\n{\n\tIDS = money\n\t[Flags]\n\t{\n\t\tinvisible = true\n\t}\n}\n\
                     [Thing]\n{\n\tIDS = tree\n}\n",
                ),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        assert_eq!(game.on_radar(), HashSet::from([Id::from("house")]));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_renamed_template_has_a_profile_under_both_ids_but_is_one_template() {
        let thing = |id: &str| {
            format!(
                "[Thing]\n{{\n\tIDS = {id}\n\t[BodyComponent]\n\t{{\n\t\thealth = 10\n\t}}\n}}\n"
            )
        };
        let dir = folder(
            "renamed-profiles",
            &[
                ("index.lst", "things.tgi\ntranslate.tgi\n"),
                ("things.tgi", &(thing("tank") + &thing("jeep"))),
                (
                    "translate.tgi",
                    "[Translate]\nnode = Thing\nids_old = old_tank\nids_new = tank\n",
                ),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let mut by_id: Vec<_> = game.combat_profiles().into_keys().collect();
        by_id.sort();
        assert_eq!(
            by_id,
            [Id::from("jeep"), Id::from("old_tank"), Id::from("tank")]
        );
        let mut templates: Vec<_> = game.template_combat_profiles().into_keys().collect();
        templates.sort();
        assert_eq!(templates, [Id::from("jeep"), Id::from("tank")]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_value_missing_its_closing_quote_rejects_its_file() {
        let dir = folder(
            "missing-quote",
            &[
                ("index.lst", "Templates/sun.tgi\nSun/a.tgi\nSun/b.tgi\n"),
                (
                    "Templates/sun.tgi",
                    "[template Sun]\n{\n\tpoint3 diffuse = 1,1,1\n\
                     \tpoint3 ambient = 0,0,0\n\tpoint3 specular = 0,0,0\n}\n",
                ),
                (
                    "Sun/a.tgi",
                    "[Sun Template=Sun]\n{\n\tIDS = dusk\n\tdiffuse = 1,0,0\n}\n\
                     [Sun Template=Sun]\n{\n\tIDS = noon\n\tname = \"noon\n}\n",
                ),
                (
                    "Sun/b.tgi",
                    "[Sun Template=Sun]\n{\n\tIDS = dusk\n\tdiffuse = 0,1,0\n}\n",
                ),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let suns = game.sun_presets();
        assert_eq!(suns.len(), 1);
        assert_eq!(suns[0].diffuse, [0.0, 1.0, 0.0]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sources_are_those_autoexec_adds_that_are_there() {
        let dir = folder(
            "sources",
            &[("Data/x", ""), ("Userdata/y", ""), ("Video/z", "")],
        );
        let autoexec = "# adddepot commented/\n\
                        adddepot ../Elsewhere/\n\
                        adddepot ./data/../data/ \n\
                        addlocaledepot video/\n\
                        adddepot missing.rwd\n\
                        adddepot %USERDATA%/data/ 1\n\
                        ADDDEPOT Userdata/ 1\n";
        let found: Vec<_> = (sources(&dir, autoexec).into_iter())
            .map(|(p, added, written, priority)| {
                let p = p.strip_prefix(&dir).unwrap().to_path_buf();
                (p, added, written, priority)
            })
            .collect();
        assert_eq!(
            found,
            [
                (
                    PathBuf::from("Data"),
                    Added::Depot,
                    "./data/../data/".into(),
                    0
                ),
                (PathBuf::from("Video"), Added::Local, "video/".into(), 0),
                (
                    PathBuf::from("Userdata"),
                    Added::Depot,
                    "Userdata/".into(),
                    1
                ),
            ]
        );
    }

    #[test]
    fn files_given_go_in_the_last_folder_of_the_highest_priority_and_reopening_reads_them() {
        let autoexec = "adddepot Data.rwd\nadddepot data/\nadddepot %USERDATA%/data/ 1\n\
                        adddepot Userdata/ 1\nadddepot Late.rwd 1\n";
        let dir = folder(
            "work-folder",
            &[
                ("Data.rwd", ""),
                ("startup/autoexec.txt", autoexec),
                ("data/Maps/A.rmp", "a"),
            ],
        );
        let extra = folder("work-folder-extra", &[("Maps/B.rmp", "b")]);
        let mut game = GameData::open(&dir).unwrap();
        game.add_depot(&extra).unwrap();
        // Not yet there.
        assert_eq!(game.work_folder(), Some(dir.join("Userdata").as_path()));
        assert_eq!(game.map_names(), ["Maps/A.rmp", "Maps/B.rmp"]);
        let written = dir.join("Userdata/Maps/C.rmp");
        std::fs::create_dir_all(written.parent().unwrap()).unwrap();
        std::fs::write(&written, "c").unwrap();
        std::fs::write(dir.join("Userdata/Maps/A.rmp"), "mine").unwrap();
        let game = game.reopen().unwrap();
        assert_eq!(game.map_names(), ["Maps/A.rmp", "Maps/B.rmp", "Maps/C.rmp"]);
        assert_eq!(game.read("maps/a.rmp").as_deref(), Some(&b"mine"[..]));
        assert_eq!(game.work_path("MAPS/c.RMP"), Some(written.clone()));
        assert_eq!(
            game.work_path("Maps/D.rmp"),
            Some(dir.join("Userdata/Maps/D.rmp"))
        );
        assert_eq!(game.work_path("Maps/../../D.rmp"), None);
        assert_eq!(
            game.work_path("MAPS/E.rmp"),
            Some(dir.join("Userdata/Maps/E.rmp"))
        );
        let only_archives = folder("work-folder-none", &[("Data.rwd", "")]);
        assert_eq!(GameData::open(&only_archives).unwrap().work_folder(), None);
        for dir in [dir, extra, only_archives] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn an_install_is_compared_on_its_version_counted_sources_mods_and_definitions() {
        let dir = folder(
            "install",
            &[
                ("Data.rwd", ""),
                (
                    "startup/autoexec.txt",
                    "adddepot Data/\naddlocaledepot Video/\naddmod Mods/My\nadddepot User/ 1\n",
                ),
                (
                    "Data/AVars_version.tgi",
                    "[Vars]\n{\nstring Version = 1.0.5.0\n}\n",
                ),
                (
                    "Data/AVars_AA.tgi",
                    "[Vars]\n{\nstring ApplicationIDS = A&A\n}\n",
                ),
                ("Data/index.lst", "units.tgi\ntext.tgi\n"),
                ("Data/units.tgi", "[Unit]\n{\n\tIDS = Tank  \n}\n"),
                ("Data/text.tgi", "[Text]\n{\n}\n"),
                ("Video/v", ""),
                ("Mods/My/m", ""),
                ("User/units.tgi", "[Unit]\n{\n\tIDS = Tonk\n}\n"),
            ],
        );
        let install = GameData::open(&dir).unwrap().install();
        assert_eq!(install.version, "1.0.5.0");
        assert_eq!(install.game, "A&A");
        assert_eq!(
            install.sources,
            [("data/".into(), 0), ("mods/my".into(), 0)]
        );
        assert_eq!(install.mods, [""]);
        // The higher priority copy is the one read, its sum the one taken.
        let read = "[Unit]{\tIDS = Tonk}";
        assert_eq!(install.data, read.chars().map(u64::from).sum::<u64>());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn game_info_shows_the_world_rules_set_otherwise_than_their_defaults() {
        let rules = "[WorldRule]\n{\nids = Multiplayer\ntype = bool\ndefault = false\n}\n\
                     [WorldRule]\n{\nids = Money\nname = \"Money\"\ntype = fixed\nstring default = 500\n}\n\
                     [WorldRule]\n{\nids = Fog\nname = \"Fog\"\ntype = enum\ndefault = EXPLORED\n\
                     [enum_value]\n{\nids = NONE\nname = \"Clear\"\n}\n}\n\
                     [WorldRule]\n{\nids = Night\nname = \"Night\"\ntype = bool\ndefault = false\n}\n\
                     [WorldRule]\n{\nids = Age\nname = \"Age\"\ntype = int\nstring default = 3\n}\n";
        let dir = folder(
            "rules-shown",
            &[
                ("index.lst", "Game/world_rules.tgi\n"),
                ("Game/world_rules.tgi", rules),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let values: RuleValues = [
            ("Age", "3"),
            ("Night", "1"),
            ("Fog", "none"),
            ("Money", "1000.0"),
            ("Multiplayer", "true"),
        ]
        .map(|(id, v)| (Id::from(id), v.to_string()))
        .into();
        let shown = game.rules_shown(&values);
        let shown: Vec<(&str, &str)> = shown
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            shown,
            [("Money", "1000"), ("Fog", "Clear"), ("Night", "True")]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_world_rules_type_matches_in_any_case_but_difficultys_name_only_as_written() {
        let kept = |difficulty: &str| {
            let rules = format!(
                "[WorldRule]\n{{\nids = Money\ntype = Fixed\n}}\n\
                 [WorldRule]\n{{\nids = {difficulty}\ntype = Enum_Specified\n}}\n\
                 [WorldRule]\n{{\nids = Night\ntype = BOOL\n}}\n"
            );
            let dir = folder(
                &format!("rule-words-{difficulty}"),
                &[
                    ("index.lst", "Game/world_rules.tgi\n"),
                    ("Game/world_rules.tgi", &rules),
                ],
            );
            let mut game = empty();
            game.add_depot(&dir).unwrap();
            let read = game.world_rules();
            let _ = std::fs::remove_dir_all(dir);
            (read.iter())
                .filter_map(|r| Some(r.ids.as_ref()?.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kept("DifficultyLevel"),
            ["Money", "DifficultyLevel", "Night"]
        );
        // Refused, it ends its file.
        assert_eq!(kept("DIFFICULTYLevel"), ["Money"]);
        assert_eq!(kept("Weather"), ["Money"]);
    }

    #[test]
    fn a_world_rule_is_a_choice_as_an_enum_or_an_enumeration_in_any_case() {
        for kind in ["enum", "enumeration", "Enumeration"] {
            let rules = format!(
                "[WorldRule]\n{{\nids = Fog\nname = \"Fog\"\ntype = {kind}\ndefault = EXPLORED\n\
                 [EnumValue]\n{{\nids = EXPLORED\nname = \"Explored\"\n}}\n\
                 [EnumValue]\n{{\nids = NONE\nname = \"Clear\"\n}}\n}}\n"
            );
            let dir = folder(
                &format!("rule-choices-{kind}"),
                &[
                    ("index.lst", "Game/world_rules.tgi\n"),
                    ("Game/world_rules.tgi", &rules),
                ],
            );
            let mut game = empty();
            game.add_depot(&dir).unwrap();
            let offered = game.lobby_rules();
            let values: RuleValues = [(Id::from("Fog"), "none".into())].into();
            let shown = game.rules_shown(&values);
            let _ = std::fs::remove_dir_all(dir);

            let choices =
                [("EXPLORED", "Explored"), ("NONE", "Clear")].map(|(id, name)| RuleChoice {
                    id: Id::from(id),
                    name: name.into(),
                });
            assert_eq!(offered.len(), 1, "{kind}");
            assert_eq!(offered[0].kind, RuleKind::Choice(choices.into()), "{kind}");
            assert_eq!(shown, [("Fog".into(), "Clear".into())], "{kind}");
        }
    }

    #[test]
    fn a_saves_preview_shows_every_rule_set_otherwise_in_the_saves_order() {
        let rules = "[WorldRule]\n{\nids = Multiplayer\nname = \"Multiplayer\"\ntype = bool\ndefault = false\n}\n\
                     [WorldRule]\n{\nids = Money\nname = \"Money\"\ntype = fixed\nstring default = 500\n}\n\
                     [WorldRule]\n{\nids = Fog\nname = \"Fog\"\ntype = enum\ndefault = EXPLORED\n\
                     [enum_value]\n{\nids = EXPLORED\nname = \"Explored\"\n}\n\
                     [enum_value]\n{\nname = \"Unnamed\"\n}\n\
                     [enum_value]\n{\nids = NONE\nname = \"Clear\"\n}\n}\n\
                     [WorldRule]\n{\nids = Night\nname = \"Night\"\ntype = bool\ndefault = false\n}\n\
                     [WorldRule]\n{\nids = Age\nname = \"Age\"\ntype = int\nstring default = 3\n}\n";
        let dir = folder(
            "saved-rules-shown",
            &[
                ("index.lst", "Game/world_rules.tgi\n"),
                ("Game/world_rules.tgi", rules),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let rule = |name: &str, locked, value| tgck::map::Rule {
            name: name.into(),
            locked,
            value,
        };
        use tgck::map::RuleValue::*;
        let stored = [
            rule("Night", false, Bool(true)),
            rule("Age", false, Int(3)),
            rule("Fog", true, Choice(1)),
            rule("Money", false, Float(999.6)),
            rule("Multiplayer", false, Bool(true)),
            rule("Gone", false, Int(1)),
        ];
        let shown = game.saved_rules_shown(&stored);
        let shown: Vec<(&str, &str)> = shown
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Night", "True"),
                ("Fog", "Clear"),
                ("Money", "1000"),
                ("Multiplayer", "True")
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_path_is_read_from_the_highest_priority_source_added_last() {
        let first = folder("priority-first", &[("x.tgi", "one"), ("y.tgi", "three")]);
        let second = folder("priority-second", &[("X.tgi", "two")]);
        let user = folder("priority-user", &[("y.tgi", "four")]);
        let after = folder("priority-after", &[("Y.TGI", "five")]);
        let own = folder("priority-own", &[("x.tgi", "six"), ("z.tgi", "seven")]);
        let mut game = empty();
        game.push(Depot::open(&first).unwrap(), Some(0));
        game.push(Depot::open(&user).unwrap(), Some(1));
        game.push(Depot::open(&second).unwrap(), Some(0));
        game.push(Depot::open(&after).unwrap(), Some(0));
        game.add_depot(&own).unwrap();
        let read = |name| String::from_utf8(game.read(name).unwrap()).unwrap();
        assert_eq!(read("x.tgi"), "two");
        assert_eq!(read("y.tgi"), "four");
        assert_eq!(read("z.tgi"), "seven");
    }

    #[test]
    fn added_depots_are_looked_in_after_those_there() {
        let first = folder(
            "first",
            &[
                ("index_x.lst", "Things/*.tgi"),
                ("Things/a.tgi", "[Thing]\nids = first"),
            ],
        );
        let second = folder(
            "second",
            &[
                ("index_y.lst", "Extra/b.tgi"),
                ("Things/A.tgi", "[Thing]\nids = second"),
                ("Extra/b.tgi", "[Thing]\nids = extra"),
                (".hidden", ""),
            ],
        );
        // A link back up, which mustn't be followed round and round.
        #[cfg(unix)]
        std::os::unix::fs::symlink(&second, second.join("Extra/loop")).unwrap();
        let mut game = empty();
        game.add_depot(&first).unwrap();
        // Read before the second is there, which mustn't be kept.
        assert_eq!(game.parse_tgis(|_| true).len(), 1);
        game.add_depot(&second).unwrap();

        assert_eq!(game.read("things/a.tgi").unwrap(), b"[Thing]\nids = first");
        assert_eq!(game.read("EXTRA/B.TGI").unwrap(), b"[Thing]\nids = extra");
        assert!(!game.exists(".hidden"));
        assert_eq!(game.tgis, ["Things/a.tgi", "Extra/b.tgi"]);
        assert_eq!(game.entry_names(|n| n == "things/a.tgi"), ["Things/a.tgi"]);
        assert_eq!(game.parse_tgis(|_| true).len(), 2);
        assert!(game.add_depot(&first.join("missing")).is_err());

        for dir in [first, second] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn the_experience_glyph_is_the_one_at_the_index_the_settings_give() {
        let dir = folder(
            "experience-glyph",
            &[
                ("index_x.lst", "Fonts/*.tgi"),
                (
                    "AVars.tgi",
                    "[Vars]\n{\nint FontFactionExperienceGlyphIndex = 133\n}",
                ),
                (
                    "Fonts/special_glyphs.tgi",
                    "[Glyph]\n{\nids = ch_rank1\ndisplay_name = Rank1\nindex = 132\n}\n\
                     [Glyph]\n{\nids = ch_xp\ndisplay_name = Faction Experience\nindex = 133\n}",
                ),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        assert_eq!(
            game.experience_glyph().as_deref(),
            Some("FactionExperience")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_handicap_named_by_a_glyph_shows_the_glyphs_image() {
        let dir = folder(
            "handicap-glyph",
            &[
                ("index_x.lst", "Fonts/*.tgi\nGame/*.tgi"),
                (
                    "Fonts/special_glyphs.tgi",
                    "[Glyph]\n{\nids = ch_a\ndisplay_name = Skill Easy\nindex = 65\n}",
                ),
                (
                    "Game/handicaps.tgi",
                    "[Handicap]\n{\nids = easy\nname = \"A\"\n}",
                ),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let handicaps = game.handicaps();
        assert_eq!(handicaps[0].glyph.as_deref(), Some("SkillEasy"));
        assert_eq!(handicaps[0].name, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// This project's own data, every game's and each game's.
    fn own_data() -> GameData {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let mut game = empty();
        for entry in std::fs::read_dir(&data).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                game.add_depot(&path).unwrap();
            }
        }
        game
    }

    #[test]
    fn this_projects_own_data_adds_nothing_to_the_data_sum() {
        // The standalone server doesn't read it, so its sum would differ.
        assert_eq!(own_data().install().data, 0);
    }

    #[test]
    fn each_field_of_the_modern_interface_is_the_first_given() {
        let own = folder(
            "look-own",
            &[(
                "Modern/Look/look.tgi",
                "[ModernInterface]\ntitle = Own\nlogo = logo.png\ntint = 0.1, 0.2, 0.3",
            )],
        );
        let shared = folder(
            "look-shared",
            &[(
                "Modern/look.tgi",
                "[ModernInterface]\ntitle = Shared\nlogo = /Other/logo.png\nbackdrop_map = m\nbackdrop_focus = 1, 2\nbackdrop_troops = t\nbackdrop_plane = p\nbackdrop_regiment = r",
            )],
        );
        let mut game = empty();
        game.add_depot(&own).unwrap();
        game.add_depot(&shared).unwrap();

        let look = game.modern_interface();
        assert_eq!(look.title.as_deref(), Some("Own"));
        assert_eq!(look.logo.as_deref(), Some("Modern/Look/logo.png"));
        assert_eq!(look.tint, Some([0.1, 0.2, 0.3]));
        assert_eq!(look.light, None);
        assert_eq!(look.backdrop_map.as_deref(), Some("m"));
        assert_eq!(look.backdrop_focus, Some([1.0, 2.0]));
        assert_eq!(look.backdrop_troops.as_deref(), Some("t"));
        assert_eq!(look.backdrop_plane.as_deref(), Some("p"));
        assert_eq!(look.backdrop_regiment.as_deref(), Some("r"));

        // `null` says there's none, and a map brings only its own focus.
        let unset = folder(
            "look-unset",
            &[(
                "Modern/Unset/look.tgi",
                "[ModernInterface]\nlogo = NULL\nbackdrop_map = own",
            )],
        );
        let mut game = empty();
        game.add_depot(&unset).unwrap();
        game.add_depot(&shared).unwrap();
        let look = game.modern_interface();
        assert_eq!(look.title.as_deref(), Some("Shared"));
        assert_eq!(look.logo, None);
        assert_eq!(look.backdrop_map.as_deref(), Some("own"));
        assert_eq!(look.backdrop_focus, None);
        assert_eq!((look.backdrop_troops, look.backdrop_plane), (None, None));
        assert_eq!(look.backdrop_regiment, None);

        for dir in [own, shared, unset] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn each_games_own_look_is_there() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let games = (std::fs::read_dir(&data).unwrap())
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir() && !p.ends_with("common"));
        let mut seen = 0;
        for own in games {
            let mut game = empty();
            game.add_depot(&own).unwrap();
            game.add_depot(&data.join("common")).unwrap();
            let look = game.modern_interface();
            let name = own.display();
            assert!(look.title.is_some(), "{name}: no title");
            assert!(
                look.tint.and(look.light).and(look.accent).is_some(),
                "{name}: no palette"
            );
            assert!(
                look.backdrop_map.is_some() && look.backdrop_focus.is_some(),
                "{name}"
            );
            if let Some(logo) = look.logo {
                assert!(game.exists(&logo), "{name}: no {logo}");
            }
            // A game's own file of fonts hides the shared one of its path, so
            // has to give every face the interface sets its text in.
            for ids in ["modern_stencil", "modern_plain", "modern_hud"] {
                let file = game.font(ids).and_then(|f| f.face?.file);
                assert!(file.is_some(), "{name}: no face for {ids}");
            }
            seen += 1;
        }
        assert!(seen > 0);
    }

    #[test]
    fn this_projects_own_emblems_are_there() {
        let emblems = own_data().emblems();
        assert!(!emblems.is_empty());
        let game = own_data();
        for (nation, texture) in emblems {
            assert!(game.exists(&texture), "{nation}: no {texture}");
        }
    }

    #[test]
    fn this_projects_own_resource_icons_are_there() {
        let game = own_data();
        let icons = game.resource_icons();
        assert!(!icons.is_empty());
        for (resource, texture) in icons {
            assert!(game.exists(&texture), "{resource}: no {texture}");
        }
    }

    #[test]
    fn this_projects_own_message_kind_icons_are_there() {
        let game = own_data();
        let icons = game.message_kind_icons();
        assert!(icons.contains_key(&Id::from("GENERIC_EVENT")));
        for (kind, texture) in icons {
            assert!(game.exists(&texture), "{kind}: no {texture}");
        }
    }

    #[test]
    fn this_projects_own_data_keeps_tutorial_lines_off_screen() {
        let off = own_data().off_screen_message_kinds();
        assert_eq!(off, HashSet::from([Id::from("TUTORIAL")]));
    }

    #[test]
    fn this_projects_own_icon_stand_ins_are_there() {
        let game = own_data();
        let stand_ins = game.icon_stand_ins();
        assert!(!stand_ins.is_empty());
        for (image, texture) in stand_ins.iter() {
            assert!(game.exists(texture), "{image}: no {texture}");
        }
        // As the data spells it, whatever its case.
        let gun = "/properties/abilityicons/IconAbilityDamageGun.PNG";
        assert!(game.modern_icon(gun).ends_with(".svg"));
        assert_eq!(game.modern_icon("Art/none.png"), "Art/none.png");
    }

    #[test]
    fn this_projects_own_property_icon_stand_ins_are_there() {
        let game = own_data();
        let stand_ins = game.property_icon_stand_ins();
        assert!(stand_ins.contains_key("building"));
        for (property, texture) in stand_ins.iter() {
            assert!(game.exists(texture), "{property}: no {texture}");
        }
        // Two kinds sharing an image each get their own.
        let shared = "/Properties/PropertyIcons/IconPropertyNational.png";
        let building = game.modern_property_icon("Building", shared);
        assert!(building.ends_with("kind_building.svg"), "{building}");
        assert_ne!(building, game.modern_property_icon("bunker", shared));
        assert_eq!(game.modern_property_icon("aircraft", shared), shared);
    }

    #[test]
    fn a_system_face_is_stood_in_for_by_the_file_named_for_it() {
        let dir = folder(
            "system-face",
            &[
                ("index_x.lst", "Fonts/*.tgi"),
                (
                    "AVars.tgi",
                    "[Vars]\n{\nstring TextFontIDSToolTipName = heavy\n}",
                ),
                (
                    "Fonts/fonts.tgi",
                    "[Font]\n{\nids = plain\nsize = 12\n[CharacterSet]\n{\n\
                     font = /Fonts/TrueType/Own.ttf\nbackup_font = Sans\n\
                     backup_font_size = 11\nuse_backup_font_when_smaller_than = 12\n}\n}\n\
                     [Font]\n{\nids = heavy\nsize = 14\n[CharacterSet]\n{\n\
                     font = Sans ;; a system face\nbold = true\n}\n}\n\
                     [Font]\n{\nids = missing\n[CharacterSet]\n{\nfont = Serif\n}\n}\n\
                     [SystemFont]\n{\nname = Sans\nfont = /Fonts/TrueType/Sans.ttf\n\
                     bold_font = /Fonts/TrueType/SansBold.ttf\n}",
                ),
                ("Fonts/TrueType/Own.ttf", ""),
                ("Fonts/TrueType/Sans.ttf", ""),
                ("Fonts/TrueType/SansBold.ttf", ""),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let face = |file: &str, system| {
            Some(Typeface {
                file: Some(file.into()),
                system,
            })
        };
        let plain = game.font("plain").unwrap();
        assert_eq!(plain.face, face("Fonts/TrueType/Own.ttf", false));
        let backup = Backup {
            face: face("Fonts/TrueType/Sans.ttf", true),
            size: 11.0,
            below: 12.0,
        };
        assert_eq!(plain.backup, Some(backup));
        assert_eq!(game.tooltip_title_font().as_deref(), Some("heavy"));
        let heavy = game.font("heavy").unwrap();
        assert_eq!(heavy.face, face("Fonts/TrueType/SansBold.ttf", true));
        assert_eq!((heavy.size, heavy.backup), (14.0, None));
        // A system face with no stand-in is still the system's.
        let missing = Typeface {
            file: None,
            system: true,
        };
        assert_eq!(game.font("missing").unwrap().face, Some(missing));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn this_projects_own_fonts_are_there() {
        let game = own_data();
        let fonts = game.parse_named(
            (game
                .entry_names(|n| n.starts_with("fonts/") && n.ends_with(".tgi"))
                .iter())
            .map(String::as_str),
        );
        let ids: Vec<String> = (fonts.iter())
            .flat_map(|(_, f)| f.root.blocks_of("Font"))
            .filter_map(|f| f.field("ids")?.value.clone())
            .collect();
        assert!(!ids.is_empty());
        for ids in ids {
            let file = game.font(&ids).and_then(|f| f.face?.file);
            assert!(file.is_some(), "{ids} has no face");
        }
    }

    #[test]
    fn a_games_own_files_are_named_by_its_load_list() {
        let names = |of: &[&str]| of.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let tag = game_tag(&names(&[
            "Game/index_x.lst",
            "templates.lst",
            "INDEX_K2.lst",
        ]));
        assert_eq!(tag.as_deref(), Some("k2"));
        assert_eq!(game_tag(&names(&["index.lst"])), None);
        // Another list beside the game's own doesn't take its place.
        let beside = names(&["index_addon.lst", "index_zz.lst", "Game/SVars_ZZ.tgi"]);
        assert_eq!(game_tag(&beside).as_deref(), Some("zz"));
        let mut game = empty();
        assert_eq!(game.versions("Game/SVars.tgi"), ["game/svars.tgi"]);
        game.tag = tag;
        assert_eq!(
            game.versions("Game/SVars.tgi"),
            ["game/svars_k2.tgi", "game/svars.tgi"]
        );
    }

    #[test]
    fn data_is_of_each_game_whose_load_list_it_has() {
        let mut game = empty();
        for list in ["index_aa.lst", "index_addon.lst", "game/index_k2.lst"] {
            game.paths.insert(list.into(), (0, 0));
        }
        assert!(game.is_of("aa") && game.is_of("AA") && game.is_of("addon"));
        // Only a list at the top of the archives counts.
        assert!(!game.is_of("k2"));
    }

    #[test]
    fn tables_are_built_once_and_shared() {
        let game = empty();
        let builds = std::cell::Cell::new(0);
        let build = || {
            builds.set(builds.get() + 1);
            vec![1, 2]
        };
        let first = game.kept("numbers", build);
        let again = game.kept("numbers", build);
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(builds.get(), 1);
        // Another key is another table.
        assert_eq!(*game.kept("other", || vec![3]), [3]);
        assert_eq!(game.parsed("absent.tgi"), None);
    }

    #[test]
    #[should_panic(expected = "numbers kept as another type")]
    fn a_key_kept_as_another_type_panics() {
        let game = empty();
        game.kept("numbers", || vec![1]);
        game.kept("numbers", || "one");
    }

    #[test]
    fn cursor_frames_count_up_beside_their_file() {
        let pattern = beside("cursors/cursors_aa.tgi", "Cursors/movement_%d.tga");
        assert_eq!(pattern, "cursors/Cursors/movement_%d.tga");
        assert_eq!(beside("effects/w.tgi", "/UI/x.png"), "UI/x.png");
        assert_eq!(beside("effects/w.tgi", "Move\\M.nif"), "effects/Move/M.nif");
        let there = |n: &str| ["a_1.tga", "a_2.tga", "a_4.tga"].contains(&n);
        assert_eq!(frames("a_%d.tga", there), ["a_1.tga", "a_2.tga"]);
        let from_zero = |n: &str| ["b_0.tga", "b_1.tga"].contains(&n);
        assert_eq!(frames("b_%d.tga", from_zero), ["b_0.tga", "b_1.tga"]);
        assert!(frames("c_%d.tga", |_| false).is_empty());
        // A cursor of one frame names its file whole.
        assert_eq!(frames("d.tga", |n| n == "d.tga"), ["d.tga"]);
        assert!(frames("e.tga", |_| false).is_empty());
    }

    #[test]
    fn map_titles_drop_only_the_extension() {
        assert_eq!(map_title("Maps/Campaign/axis01_crete.RMP"), "axis01_crete");
        assert_eq!(map_title("(2v2)Berlin.rmp"), "(2v2)Berlin");
        assert_eq!(map_title("a"), "a");
        assert_eq!(map_title("notes.txt"), "notes.txt");
        assert_eq!(map_title("écu"), "écu");
    }

    #[test]
    fn empty_and_null_values_are_none() {
        assert_eq!(named("  Tank "), Some("Tank"));
        assert_eq!(named(" NULL "), None);
        assert_eq!(named("   "), None);
    }

    #[test]
    fn null_ids_are_none() {
        assert_eq!(not_null(Some(Id::from("NULL"))), None);
        assert_eq!(not_null(Some(Id::from("move"))), Some(Id::from("move")));
    }

    #[test]
    fn settings_read_the_building_padding() {
        let svars: defs::SVars = crate::tests::read(
            "[SVars]\n{\n\tBuildingPaddingMeters = 3\n\tOther = 1\n}\n",
            "SVars",
        );
        assert_eq!(svars.building_padding_meters, Some(3.0));
    }

    #[test]
    fn settings_read_where_computer_players_recover_and_weigh_strength() {
        let svars: defs::SVars = crate::tests::read(
            "[SVars]\n{\n\tint RecoverSupplyZoneCandidates = 3\n\tfixed RecoverBaseValue = 150\n\tfixed RecoverFactorMovedDist = 2\n\tfixed RecoverFactorMovedDistCap = 90\n\tfixed RecoverFuzziness = 7\n\tfixed DynamicMapAnalysisSpeedCap = 12\n\tfixed dynamic_map_analysis_think_frequency = 10\n\tfixed settlement_cv_range_fudge_factor = 1.5\n}\n",
            "SVars",
        );
        assert_eq!(svars.recover_supply_zone_candidates, Some(3));
        assert_eq!(svars.recover_base_value, Some(150.0));
        assert_eq!(svars.recover_factor_moved_dist, Some(2.0));
        assert_eq!(svars.recover_factor_moved_dist_cap, Some(90.0));
        assert_eq!(svars.recover_fuzziness, Some(7.0));
        assert_eq!(svars.dynamic_map_analysis_speed_cap, Some(12.0));
        assert_eq!(svars.dynamic_map_analysis_think_frequency, Some(10.0));
        assert_eq!(svars.settlement_cv_range_fudge_factor, Some(1.5));
    }

    #[test]
    fn settings_read_what_engagement_and_capture_go_by() {
        let svars: defs::SVars = crate::tests::read(
            "[SVars]\n{\n\tfixed CAITargetInRangeZOCMultiplier = 0.6\n\tbool EngagementShowReverseRZOD = true\n\tfixed CaptureHealthFactor = 0.3\n\tfixed BodyRestoreDisabledHealthRatio = 0.51\n\tfixed ModifierAttributeClampAdd = 1\n\tfixed min_cv_propogation_factor = 0.2\n\tflag StaticMapUseFastSquareReduction = false\n}\n",
            "SVars",
        );
        assert_eq!(svars.target_in_range_zoc_multiplier, Some(0.6));
        assert_eq!(svars.engagement_show_reverse_rzod, Some(true));
        assert_eq!(svars.capture_health_factor, Some(0.3));
        assert_eq!(svars.body_restore_disabled_health_ratio, Some(0.51));
        assert_eq!(svars.modifier_attribute_clamp_add, Some(1.0));
        assert_eq!(svars.min_cv_propogation_factor, Some(0.2));
        assert_eq!(svars.static_map_use_fast_square_reduction, Some(false));
    }

    #[test]
    fn settings_read_the_short_range_route_limits() {
        let svars: defs::SVars = crate::tests::read(
            "[SVars]\n{\n\tfixed LowPathingWaitMinimum = 2\n\tint LowPathingExaminedMax = 512\n\tint LowPathingIgnoreMovingDepth = 3\n\tint LowPathingAccuracyDepth = 5\n}\n",
            "SVars",
        );
        assert_eq!(svars.low_pathing_wait_minimum, Some(2.0));
        assert_eq!(svars.low_pathing_examined_max, Some(512));
        assert_eq!(svars.low_pathing_ignore_moving_depth, Some(3));
        assert_eq!(svars.low_pathing_accuracy_depth, Some(5));
    }

    #[test]
    fn settings_read_whether_objectives_sort_teams_win_together_and_cheats_run() {
        let svars: defs::SVars = crate::tests::read(
            "[SVars]\n{\n\tbool SortObjectives = false\n\tflag TeamVictory = false\n\tflag AllowCheats = true\n}\n",
            "SVars",
        );
        assert_eq!(svars.sort_objectives, Some(false));
        assert_eq!(svars.team_victory, Some(false));
        assert_eq!(svars.allow_cheats, Some(true));
    }

    #[test]
    fn settings_read_what_alt_right_click_gives() {
        let uvars: defs::UVars = crate::tests::read(
            "[UVars]\n{\n\tstring HotkeyAltRightClickCommand = retreat\n\tbool SwapRightClickWithAltRightClick = true\n}\n",
            "UVars",
        );
        assert_eq!(
            uvars.hotkey_alt_right_click_command,
            Some(Id::from("retreat"))
        );
        assert_eq!(uvars.swap_right_click_with_alt_right_click, Some(true));
    }

    #[test]
    fn settings_read_how_high_sounds_are_heard_from() {
        let uvars: defs::UVars = crate::tests::read(
            "[UVars]\n{\n\tfloat AudioMicrophoneHeight = 5\n}\n",
            "UVars",
        );
        assert_eq!(uvars.audio_microphone_height, Some(5.0));
    }

    #[test]
    fn settings_read_how_dark_night_is() {
        let svars: defs::SVars =
            crate::tests::read("[SVars]\n{\n\tSunNightThreshold = 1.6\n}\n", "SVars");
        assert_eq!(svars.sun_night_threshold, Some(1.6));
    }

    #[test]
    fn renames_go_one_step_and_win_over_the_old_ids() {
        let mut entries: HashMap<Id, &str> = ["b", "c", "old", "gone", "kept"]
            .into_iter()
            .map(|id| (Id::from(id), id))
            .collect();
        let rename = |node, old, new| {
            format!("[Translate]\nnode = {node}\nids_old = {old}\nids_new = {new}\n")
        };
        let translate = [
            rename("Thing", "A", "b"),
            rename("Thing", "b", "C"),
            // The first rename of an id counts.
            rename("Thing", "a", "c"),
            // Even where the old id is still defined.
            rename("Thing", "old", "b"),
            // To an id that's only a rename, or nothing, finds nothing.
            rename("Thing", "gone", "a"),
            rename("Thing", "lost", "nowhere"),
            rename("Variation", "kept", "c"),
            format!("/*\n{}*/\n", rename("Thing", "hidden", "c")),
        ]
        .concat();
        add_renames(&mut entries, &translations(&translate), "Thing");
        let get = |id: &str| entries.get(&Id::from(id)).copied();
        assert_eq!(get("a"), Some("b"));
        assert_eq!(get("b"), Some("c"));
        assert_eq!(get("old"), Some("b"));
        assert_eq!(get("gone"), None);
        assert_eq!(get("lost"), None);
        assert_eq!(get("kept"), Some("kept"));
        assert_eq!(get("hidden"), None);
    }

    #[test]
    fn only_listed_tgis_load_in_list_order() {
        let entries: Vec<String> = [
            "index_b.lst",
            "Index_A.lst",
            "Units/b.tgi",
            "Units/A.tgi",
            "Units/x.TGI",
            "Units/Vulture.tgi",
            "Units/Old/c.tgi",
            "units/notes.txt",
            "more.lst",
            "first.tgi",
            "translate.tgi",
            "Sub/index_c.lst",
        ]
        .map(String::from)
        .into();
        let lists = HashMap::from([
            (
                "Index_A.lst",
                "first.tgi ; comment\n;; units/a.tgi\nmore.lst\n",
            ),
            ("more.lst", "units/*.tgi\n\tunits\\b.tgi\n"),
            ("index_b.lst", "translate.tgi\nindex_b.lst\n"),
            ("Sub/index_c.lst", "first.tgi"),
        ]);
        let tgis = listed_tgis(&entries, |n| lists.get(n).map(|t| t.to_string()));
        assert_eq!(
            tgis,
            [
                "first.tgi",
                "Units/A.tgi",
                "Units/Vulture.tgi",
                "Units/b.tgi",
                "Units/x.TGI",
                "translate.tgi"
            ]
        );
        assert!(wildcard("special_glyphs*.tgi", "special_glyphs_x.tgi"));
        assert!(wildcard("a*b*c", "abc") && !wildcard("a*b*c", "acb"));
        assert!(!wildcard("*.tgi", "x.tgi.bak"));
    }

    #[test]
    fn definitions_keep_file_order_and_skip_blocks_without_ids_or_after_a_repeat() {
        let a = tgi::parse(
            "[Property]\n{\n\tIDS = vehicle\n}\n\
             [Thing]\n{\n\tIDS = jeep\n\tcategory = unit\n\t[BodyComponent]\n\thealth = 50\n}\n\
             [Thing]\n{\n\t[BodyComponent]\n\thealth = 60\n}\n",
        );
        let b = tgi::parse(
            "[Thing]\n{\n\tIDS = tank\n\tcategory = unit\n}\n[Thing]\n{\n\tIDS = jeep\n\tcategory = unit\n\t[BodyComponent]\n\thealth = 70\n}\n\
             [Thing]\n{\n\tIDS = car\n\tcategory = unit\n}\n[Property]\n{\n\tIDS = wheels\n}\n",
        );
        let files = as_read(&[("a/a.tgi".to_string(), a), ("b/b.tgi".to_string(), b)]);
        let definitions = Definitions::new(&files);
        let found: Vec<_> = definitions
            .things
            .iter()
            .map(|t| {
                let health = t.thing.body_component.as_ref().and_then(|b| b.health);
                (t.file.as_str(), t.id.as_str(), health)
            })
            .collect();
        assert_eq!(
            found,
            [("a/a.tgi", "jeep", Some(50.0)), ("b/b.tgi", "tank", None),]
        );
        assert!(definitions.properties.contains_key(&Id::from("vehicle")));
        assert!(!definitions.properties.contains_key(&Id::from("wheels")));
    }

    /// `files` as the game reads them ([`cut_short`]), after a file that
    /// defines the category `unit`.
    fn as_read(files: &[(String, tgi::Parsed)]) -> Vec<(String, tgi::Parsed)> {
        let categories = tgi::parse("[ThingCategory]\nids = unit\n");
        let all: Vec<_> = std::iter::once(("categories.tgi".to_string(), categories))
            .chain(files.iter().cloned())
            .collect();
        let cut = cut_short(&all);
        (files.iter())
            .map(|(n, p)| {
                (
                    n.clone(),
                    cut.get(n).map_or_else(|| p.clone(), |c| (**c).clone()),
                )
            })
            .collect()
    }

    /// The ids of the blocks each file is read as far as, by kind.
    fn read_ids(files: &[(&str, &str)]) -> Vec<Vec<String>> {
        let files: Vec<_> = (files.iter())
            .map(|(n, t)| (n.to_string(), tgi::parse(t)))
            .collect();
        (as_read(&files).iter())
            .map(|(_, p)| {
                (p.root.blocks())
                    .map(|b| {
                        format!(
                            "{} {}",
                            b.kind().unwrap_or(""),
                            b.value("ids").unwrap_or("")
                        )
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_file_cut_short_before_its_first_definition_shares_no_templates() {
        let files: Vec<_> = [
            ("a.tgi", "[Thing]\nids = tank\ncategory = unit\n"),
            (
                "b.tgi",
                "[Template Base]\nx = 1\n[Thing]\nids = tank\ncategory = unit\n\
                 [Thing]\nids = jeep\ncategory = unit\n",
            ),
            (
                "c.tgi",
                "[Template Base]\nx = 2\n[Thing]\nids = truck\ncategory = unit\n",
            ),
        ]
        .iter()
        .map(|(n, t)| (n.to_string(), tgi::parse(t)))
        .collect();
        let files = as_read(&files);
        let found: Vec<_> = (Definitions::new(&files).things.iter())
            .map(|t| t.id.to_string())
            .collect();
        assert_eq!(found, ["tank", "truck"]);
    }

    #[test]
    fn a_repeated_id_ends_its_file_for_every_kind() {
        let logged = warnings(|| {
            let read = read_ids(&[
                (
                    "a.tgi",
                    "[Bone]\nids = gun\n[Thing]\nids = smoke\ncategory = unit\n",
                ),
                (
                    "b.tgi",
                    "[Audio]\nids = smoke\n[Bone]\nids = GUN\n[Template t]\nx = 1\n[Audio]\nids = bang\n",
                ),
                (
                    "c.tgi",
                    "[Audio]\nids = bang\n[VFX]\nids = smoke\ncategory = unit\n[Bone]\nids = sight\n",
                ),
            ]);
            assert_eq!(
                read,
                [
                    vec!["Bone gun", "Thing smoke"],
                    // An audio id is its own, but the bone is a repeat; the
                    // template after it stays.
                    vec!["Audio smoke", "Template "],
                    // Effects share ids with things.
                    vec!["Audio bang"],
                ]
            );
        });
        assert_eq!(
            logged,
            [
                "b.tgi:3: Bone GUN defined again, the rest of the file skipped",
                "c.tgi:3: VFX smoke defined again, the rest of the file skipped",
            ]
        );
    }

    #[test]
    fn a_block_refused_before_its_id_claims_none() {
        let read = read_ids(&[
            (
                "a.tgi",
                "[Template t]\ncategory = unit\n[Thing]\nids = a\n[Thing]\nids = b\ncategory = ship\n\
                 [Thing template=t]\nids = c\n[KingdomColor]\nids = blue\n",
            ),
            (
                "b.tgi",
                "[Thing]\nids = a\ncategory = unit\n[Thing]\nids = b\ncategory = unit\n\
                 [KingdomColor]\nids = blue\nname = Blue\n[Thing]\nids = c\ncategory = unit\n[Bone]\nids = x\n",
            ),
        ]);
        assert_eq!(
            read,
            [
                vec![
                    "Template ",
                    "Thing a",
                    "Thing b",
                    "Thing c",
                    "KingdomColor blue"
                ],
                // Only `c`, its category from its template, was claimed.
                vec!["Thing a", "Thing b", "KingdomColor blue"],
            ]
        );
    }

    #[test]
    fn a_block_that_doesnt_read_ends_its_file_but_keeps_its_id() {
        let logged = warnings(|| {
            let read = read_ids(&[
                (
                    "a.tgi",
                    "[Terrain]\nids = grass\nbase_priority = high\n[Terrain]\nids = sand\n",
                ),
                (
                    "b.tgi",
                    "[Terrain]\nids = mud\n[Terrain]\nids = GRASS\nbase_priority = 2\n[Terrain]\nids = rock\n",
                ),
            ]);
            // The refused block stays where it is, and its id is taken.
            assert_eq!(read, [vec!["Terrain grass"], vec!["Terrain mud"]]);
        });
        assert_eq!(logged.len(), 2, "{logged:?}");
        assert!(
            logged[0].starts_with("a.tgi:3: Terrain block doesn't read: ")
                && logged[0].ends_with(", the rest of the file skipped"),
            "{}",
            logged[0]
        );
        assert_eq!(
            logged[1],
            "b.tgi:3: Terrain GRASS defined again, the rest of the file skipped"
        );
    }

    #[test]
    fn text_where_a_number_is_expected_refuses_its_block() {
        for field in [
            // Not the number the text starts with.
            "base_priority = 200 }",
            "noise_min = 0.5 }",
            "land = true }",
            "terrain_color = 0.4, 0.6, dark",
            "noise_min = 1e5",
            // Quoted text is never a number.
            "base_priority = \"200\"",
        ] {
            let text = format!("[Terrain]\nids = grass\n{field}\n[Terrain]\nids = sand\n");
            warnings(|| {
                assert_eq!(
                    read_ids(&[("a.tgi", &text)]),
                    [vec!["Terrain grass"]],
                    "{field}"
                );
            });
        }
    }

    #[test]
    fn a_bad_value_in_a_templated_block_refuses_it() {
        let read = read_ids(&[(
            "a.tgi",
            "[Template base]\nbase_priority = 1\n[Terrain template=base]\nids = grass\n\
             [Terrain template=base]\nids = sand\nbase_priority = high\n[Terrain]\nids = mud\n",
        )]);
        assert_eq!(read, [vec!["Template ", "Terrain grass", "Terrain sand"]]);
    }

    /// The ids each of a file `a.tgi` holding `template`, then a terrain
    /// `grass` using it with `field`, then a file `b.tgi` defining `grass`
    /// and `sand`, is read as far as.
    fn over_template(template: &str, field: &str) -> Vec<Vec<String>> {
        let a =
            format!("[Template base]\n{template}\n[Terrain template=base]\nids = grass\n{field}\n");
        let b = "[Terrain template=base]\nids = grass\n[Terrain]\nids = sand\n";
        read_ids(&[("a.tgi", &a), ("b.tgi", b)])
    }

    #[test]
    fn text_where_a_template_has_a_fraction_or_true_false_rejects_the_file() {
        let rejected = [
            ("noise_min = 0.5", "noise_min = abc"),
            ("noise_min = 2k", "noise_min = 200 }"),
            ("land = true", "land = abc"),
            ("land = true", "land = 2"),
            ("name = \"Grass\"", "name = Meadow"),
            // A line naming another type than the template value's.
            ("base_priority = 1", "float base_priority = 2"),
        ];
        for (template, field) in rejected {
            // Its templates go with it, so `b.tgi`'s grass uses none and
            // is the first.
            assert_eq!(
                over_template(template, field),
                [vec![], vec!["Terrain grass", "Terrain sand"]],
                "{template} then {field}"
            );
        }
    }

    #[test]
    fn values_a_template_takes_leave_the_file_whole() {
        let taken = [
            ("noise_min = 0.5", "noise_min = 7"),
            ("land = true", "land = 0"),
            ("name = \"Grass\"", "name = NULL"),
            ("noise_min = 0.5", "noise_min = true"),
            ("base_priority = 1", "int base_priority = 2"),
        ];
        for (template, field) in taken {
            assert_eq!(
                over_template(template, field),
                [vec!["Template ", "Terrain grass"], vec![]],
                "{template} then {field}"
            );
        }
    }

    #[test]
    fn text_where_a_template_has_a_whole_number_refuses_only_the_block() {
        let read = over_template("base_priority = 1", "base_priority = abc");
        assert_eq!(read, [vec!["Template ", "Terrain grass"], vec![]]);
    }

    #[test]
    fn a_number_where_a_template_has_text_is_text() {
        // So reading it as a number refuses the block, ending its file.
        let read = read_ids(&[(
            "a.tgi",
            "[Template base]\nbase_priority = high\n[Terrain template=base]\nids = grass\n\
             base_priority = 2\n[Terrain]\nids = sand\n",
        )]);
        assert_eq!(read, [vec!["Template ", "Terrain grass"]]);
    }

    #[test]
    fn a_rejecting_value_counts_from_any_template_up_the_chain_and_nested() {
        let read = read_ids(&[
            (
                "templates.tgi",
                "[Template a]\n{\n\tnoise_min = 0.5\n\t[Variation]\n\t{\n\t\tweight = 0.5\n\t}\n}\n\
                 [Template b template=a]\n{\n}\n",
            ),
            (
                "a.tgi",
                "[Terrain template=b]\n{\n\tids = grass\n\tnoise_min = abc\n}\n",
            ),
            (
                "b.tgi",
                "[Terrain template=b]\n{\n\tids = sand\n\t[Variation]\n\t{\n\t\tweight = heavy\n\t}\n}\n",
            ),
            ("c.tgi", "[Terrain]\nids = grass\n[Terrain]\nids = sand\n"),
        ]);
        assert_eq!(
            read,
            [
                vec!["Template ", "Template "],
                vec![],
                vec![],
                vec!["Terrain grass", "Terrain sand"]
            ]
        );
    }

    /// Each key a block holds, at any depth, as a lower-case path.
    fn keys(block: &tgi::Block) -> Vec<String> {
        let mut out = Vec::new();
        for item in &block.items {
            match item {
                tgi::Item::Field(f) => out.push(f.key.to_ascii_lowercase()),
                tgi::Item::Block(b) => {
                    let kind = b.kind().unwrap_or("").to_ascii_lowercase();
                    out.extend(keys(b).into_iter().map(|k| format!("{kind}/{k}")));
                }
            }
        }
        out
    }

    /// `text` as the game reads it, after `categories.tgi`.
    fn read_one(text: &str) -> Vec<(String, tgi::Parsed)> {
        as_read(&[("a.tgi".to_string(), tgi::parse(text))])
    }

    #[test]
    fn a_refused_thing_keeps_what_was_read_before_the_error() {
        let files = read_one(
            "[Template base]\n{\n\tcategory = unit\n\
             \t[BodyComponent]\n\t{\n\t\tdefense = 5\n\t\thealth = 100\n\t}\n}\n\
             [Thing template=base]\n{\n\tids = tank\n\
             \t[ElementComponent]\n\t{\n\t\tmorale_value = 2\n\t}\n\
             \t[BodyComponent]\n\t{\n\t\thealth = lots\n\t}\n\
             \t[MoverComponent]\n\t{\n\t\tspeed_max = 3\n\t}\n\
             \t[View]\n\t{\n\t\tminimap_icon = tank\n\t\tmodel = tank.nif\n\
             \t\t[WhenSelected]\n\t\t{\n\t\t\tsound = vroom\n\t\t}\n\t}\n\
             \teditor_name = Tank\n\tplaces_tracks = true\n}\n\
             [Thing]\n{\n\tids = jeep\n\tcategory = unit\n}\n",
        );
        let block = files[0].1.root.blocks_of("Thing").next().unwrap();
        // The body reads its defense, from the template, before its health;
        // the element component comes after the body. Fields the game
        // doesn't read at all go too.
        assert_eq!(
            keys(block),
            [
                "category",
                "bodycomponent/defense",
                "ids",
                "movercomponent/speed_max",
                "view/minimap_icon",
                "view/whenselected/sound",
                "editor_name"
            ]
        );
        // It's a definition like any other, built from its template.
        let definitions = Definitions::new(&files);
        let things: Vec<_> = (definitions.things.iter())
            .map(|t| (t.id.as_str(), t.lineage.clone()))
            .collect();
        assert_eq!(things, [("tank", vec!["base".to_string()])]);
    }

    #[test]
    fn a_refused_thing_keeps_what_comes_before_its_first_error_as_read() {
        // The element's error comes first in the file, but the mover's
        // turn radius is read first, after its top speed.
        let files = read_one(
            "[Thing]\n{\n\tids = tank\n\tcategory = unit\n\
             \t[ElementComponent]\n\t{\n\t\tmorale_value = high\n\t}\n\
             \t[MoverComponent]\n\t{\n\t\tturn_radius = wide\n\t\tspeed_max = 3\n\t}\n\
             \t[DetectionComponent]\n\t{\n\t\tdetection_range = 10\n\t}\n}\n",
        );
        let block = files[0].1.root.blocks_of("Thing").next().unwrap();
        assert_eq!(
            keys(block),
            [
                "ids",
                "category",
                "movercomponent/speed_max",
                "detectioncomponent/detection_range"
            ]
        );
    }

    #[test]
    fn a_bad_value_in_a_section_read_whole_drops_the_section() {
        let files = read_one(
            "[Thing]\n{\n\tids = tank\n\tcategory = unit\n\
             \t[EconomyComponent]\n\t{\n\t\tsupply_required = 1\n\t}\n\
             \t[ResearchComponent]\n\t{\n\
             \t\t[ResearchItem]\n\t\t{\n\t\t\tresearch_time = ages\n\t\t}\n\t}\n}\n",
        );
        let block = files[0].1.root.blocks_of("Thing").next().unwrap();
        assert_eq!(
            keys(block),
            ["ids", "category", "economycomponent/supply_required"]
        );
    }

    #[test]
    fn a_refused_thing_of_a_category_not_covered_stays_as_written() {
        let text = "[ThingCategory]\nids = truck\n[Thing]\n{\n\tids = tank\n\tcategory = truck\n\
                    \t[BodyComponent]\n\t{\n\t\thealth = lots\n\t}\n}\n[Thing]\nids = jeep\ncategory = truck\n";
        let files = read_one(text);
        let block = files[0].1.root.blocks_of("Thing").next().unwrap();
        assert_eq!(keys(block), ["ids", "category", "bodycomponent/health"]);
        assert_eq!(files[0].1.root.blocks_of("Thing").count(), 1);
    }

    #[test]
    fn a_colour_without_a_name_is_read_into_again() {
        let read = read_ids(&[(
            "a.tgi",
            "[KingdomColor]\nids = blue\nname = \"\"\n[KingdomColor]\nids = blue\nname = Blue\n\
             [KingdomColor]\nids = blue\nname = Navy\n",
        )]);
        assert_eq!(read, [vec!["KingdomColor blue", "KingdomColor blue"]]);
    }

    #[test]
    fn files_are_read_as_far_as_their_first_repeat() {
        let dir = folder(
            "repeat",
            &[
                ("index_x.lst", "Game/bones*.tgi"),
                ("Game/bones_a.tgi", "[Bone]\nids = gun\nbone_name = a\n"),
                (
                    "Game/bones_b.tgi",
                    "[Bone]\nids = sight\nbone_name = s\n[Bone]\nids = gun\nbone_name = b\n[Bone]\nids = hull\nbone_name = h\n",
                ),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let bones = game.bones();
        assert_eq!(bones.get(&Id::from("gun")).map(String::as_str), Some("a"));
        assert!(bones.contains_key(&Id::from("sight")));
        assert!(!bones.contains_key(&Id::from("hull")));
    }

    #[test]
    fn settings_files_load_in_name_order_the_last_winning() {
        let vars = |width: u8| format!("[Vars]\nview_zone_friendly_supply_width = {width}\n");
        let dir = folder(
            "settings",
            &[
                ("AVars.tgi", &vars(1)),
                ("avars_zz.tgi", &vars(3)),
                ("AVars_AA.tgi", &vars(2)),
                ("Game/AVars_zzz.tgi", &vars(4)),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        assert_eq!(game.avar(|v| v.view_zone_friendly_supply_width), Some(3.0));
    }

    #[test]
    fn interface_settings_load_in_name_order_the_last_winning() {
        let vars = |width: u8| format!("[Vars]\nBorderWidth = {width}\n");
        let dir = folder(
            "interface-settings",
            &[
                ("UVars.tgi", &vars(1)),
                ("uvars_zz.tgi", &vars(3)),
                ("UVars_AA.tgi", &vars(2)),
                ("Game/UVars_zzz.tgi", &vars(4)),
            ],
        );
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        assert_eq!(game.interface_vars().get::<u8>("borderwidth"), Some(3));
    }

    #[test]
    fn user_settings_given_then_the_users_file_stand_over_the_datas() {
        let dir = folder(
            "user-settings",
            &[
                (
                    "UVars.tgi",
                    "[Vars]\n{\n\tint BorderWidth = 1\n\tint BorderHeight = 1\n\
                     \tflag ViewShowVFXObjectName = true\n\tint Depth = 1\n}\n",
                ),
                (
                    "User/UVars.tgi",
                    "[Vars]\n{\n\tint BorderWidth = 2\n\tint BorderHeight = 2\n}\n",
                ),
            ],
        );
        let mut game = GameData::without_depots(&dir);
        game.add_depot(&dir).unwrap();
        let given = [
            ("BorderWidth".to_string(), "3".to_string()),
            ("ViewShowVFXObjectName".to_string(), "false".to_string()),
        ];
        game.give_user_settings(&given);
        let vars = game.interface_vars();
        assert_eq!(vars.get::<u8>("borderwidth"), Some(3), "given");
        assert_eq!(vars.get::<u8>("borderheight"), Some(2), "the user's file");
        assert_eq!(vars.get::<u8>("depth"), Some(1), "the data's");
        assert!(!game.shows_object_names(), "given, read as its type");
    }

    #[test]
    fn a_templates_components_are_a_bit_each() {
        let text = "[Thing]\n{\n\tIDS = man\n\t[BodyComponent]\n\t[MoverComponent]\n\
             \t[ElementComponent]\n\t[HqComponent]\n}\n";
        let things: Vec<defs::Thing> = read_all(text, "Thing");
        let bit = |name| {
            1 << tgck::map::COMPONENTS
                .iter()
                .position(|&c| c == name)
                .unwrap()
        };
        assert_eq!(
            component_bits(&things[0]),
            bit("Body") | bit("Mover") | bit("Element") | bit("HQ")
        );
    }

    #[test]
    fn scroll_speeds_are_held_to_their_ranges() {
        let vars = "[Vars]\n{\n\tfloat CameraScrollSpeed = 0.5\n\tfloat CameraScrollAcceleration = 4\n\tfloat CameraScrollSpeedMax = 40\n\tfloat CameraScalePan = 10\n}\n";
        let dir = folder("scroll-speeds", &[("UVars.tgi", vars)]);
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        let scroll = game.camera_scroll();
        assert_eq!((scroll.speed, scroll.acceleration), (1.0, 4.0));
        assert_eq!((scroll.top, scroll.scale), (30.0, 10.0));
        assert_eq!(game.camera_edge_padding(), 10.0);
    }

    #[test]
    fn a_top_speed_scales_the_start_and_acceleration_with_it() {
        let stock = CameraScroll {
            speed: 2.0,
            acceleration: 4.0,
            top: 10.0,
            scale: 10.0,
        };
        let fast = stock.topping_at(20.0);
        assert_eq!((fast.speed, fast.acceleration, fast.top), (4.0, 8.0, 20.0));
        let slowest = stock.topping_at(1.0);
        assert_eq!(
            (slowest.speed, slowest.acceleration),
            (1.0, 0.4),
            "held to 1"
        );
        assert_eq!(
            slowest.rate(0.0),
            slowest.rate(5.0),
            "steady from the start"
        );
        assert_eq!(stock.topping_at(50.0).top, 30.0);
        assert_eq!(stock.topping_at(10.0), stock);
    }

    #[test]
    fn the_starting_zoom_comes_from_the_vars() {
        assert_eq!(empty().camera_zoom(), 1.0);
        let vars = "[Vars]\n{\n\tfloat CameraScaleZoom = 0.5\n}\n";
        let dir = folder("camera-zoom", &[("UVars.tgi", vars)]);
        let mut game = empty();
        game.add_depot(&dir).unwrap();
        assert_eq!(game.camera_zoom(), 0.5);
    }

    #[test]
    fn turning_the_view_comes_from_the_vars() {
        let vars = "[Vars]\n{\n\tfloat CameraScaleYaw = 5\n\tfloat CameraRotateSpeed = 0.25\n\tflag CameraRotate = true\n}\n";
        let mut game = empty();
        assert!(!game.turns_camera());
        game.add_depot(&folder("turning", &[("UVars.tgi", vars)]))
            .unwrap();
        let turn = game.camera_turn();
        assert_eq!((turn.per_pixel, turn.scale), (0.25, 5.0));
        assert!(game.turns_camera());
    }

    #[test]
    fn damage_numbers_come_from_the_vars() {
        let avars = "[Vars]\n{\n\tstring VFXDamageNumbers = floater_text\n\tstring VFXHealNumbers = heal_floater_text\n}\n";
        let uvars = "[Vars]\n{\n\tflag ViewShowDamage = true\n}\n";
        let mut game = empty();
        assert!(!game.shows_damage());
        let files = [("AVars.tgi", avars), ("UVars.tgi", uvars)];
        game.add_depot(&folder("damage-numbers", &files)).unwrap();
        let numbers = game.damage_numbers();
        assert_eq!(numbers.damage, Some(Id::from("floater_text")));
        assert_eq!(numbers.heal, Some(Id::from("heal_floater_text")));
        assert_eq!(numbers.spacing, 0.8);
        let svars: defs::SVars = crate::tests::read(
            "[SVars]\n{\n\tfixed SimultaneousDamageNumberOffset = 0.5\n}\n",
            "SVars",
        );
        assert_eq!(svars.simultaneous_damage_number_offset, Some(0.5));
        let flame: defs::DamageType = crate::tests::read(
            "[DamageType]\n{\n\tIDS = flame\n\tcolor = 1,0.5,0\n}\n",
            "DamageType",
        );
        assert_eq!(flame.color, Some([1.0, 0.5, 0.0]));
        assert!(game.shows_damage());
    }

    #[test]
    fn the_save_folders_come_from_the_vars() {
        let vars = "[Vars]\n{\n\tstring CampaignSaveDirectory = CampaignSave\n\tstring CampaignSavedMissionExtension = RCG\n\tstring PathSavedGames = Save/\n}\n";
        let mut game = empty();
        assert_eq!(game.campaign_folder(), None);
        assert_eq!(game.saved_games_folder(), None);
        game.add_depot(&folder("campaign-folder", &[("AVars.tgi", vars)]))
            .unwrap();
        let found = game.campaign_folder().unwrap();
        assert_eq!(
            (found.folder.as_str(), found.extension.as_str()),
            ("CampaignSave", "RCG")
        );
        assert_eq!(game.saved_games_folder().as_deref(), Some("Save"));
    }

    #[test]
    fn the_views_edge_padding_comes_from_the_vars() {
        let vars = "[Vars]\n{\n\tfloat CameraScrollEdgePadding = 6\n}\n";
        let mut game = empty();
        game.add_depot(&folder("edge-padding", &[("UVars.tgi", vars)]))
            .unwrap();
        assert_eq!(game.camera_edge_padding(), 6.0);
    }

    #[test]
    fn a_things_later_flags_and_sizes_win() {
        let parsed = tgi::parse(
            "[Thing]\n{\n\tIDS = plane\n\t[Flags]\n\t{\n\t\tflying = true\n\t\tblocking = true\n\t}\n\
             \t[Flags]\n\t{\n\t\tflying = false\n\t}\n\t[Size]\n\t{\n\t\tsoft_radius = 1\n\t}\n\
             \t[Size]\n\t{\n\t\tsoft_radius = 2\n\t}\n}\n",
        );
        let block = parsed.root.blocks_of("Thing").next().unwrap();
        let thing: defs::Thing = tgi::from_block(block).unwrap();
        assert_eq!(thing.flag(|f| f.flying), Some(false));
        assert_eq!(thing.flag(|f| f.blocking), Some(true));
        assert_eq!(thing.sized(|s| s.soft_radius), Some(2.0));
        assert_eq!(thing.flag(|f| f.revealed), None);
    }

    #[test]
    fn units_and_projectiles_are_things() {
        let a = tgi::parse(
            "[Unit]\n{\n\tIDS = bowman\n\tcategory = unit\n}\n[Projectile]\n{\n\tIDS = arrow\n\tcategory = unit\n}\n\
             [Unit]\n{\n\tIDS = bowman\n\tcategory = unit\n}\n",
        );
        let files = as_read(&[("a/a.tgi".to_string(), a)]);
        let definitions = Definitions::new(&files);
        let found: Vec<_> = definitions.things.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(found, ["bowman", "arrow"]);
    }
}
