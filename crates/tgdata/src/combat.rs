//! How objects stand, move and fight: their bodies, blocking shapes,
//! weapons and what those can hit.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::strings::localized;
use crate::{
    Cue, GameData, Id, WeaponEffects, audio::cues, defs, effects::vfx_cues, named, not_null,
};
use crate::{is, listed};

/// How a template's objects take part in movement.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Body {
    /// The ground it keeps movers off; `None` if it doesn't block.
    pub blocking: Option<Shape>,
    /// Its blocking shape, which it takes up the ground with whether or
    /// not it blocks.
    pub shape: Shape,
    /// Its soft shape, which holds its blocking shape.
    pub soft: Shape,
    /// It floats, so it stands on water rather than land.
    pub water_based: bool,
    /// It stands on the half-tile grid.
    pub tile_locked: bool,
    /// Whether it levels the ground under it, where it's static and blocks.
    pub flatten: bool,
    /// Nothing gets in its way, so it can stand anywhere on the map.
    pub ethereal: bool,
    /// It can belong to a side.
    pub ownable: bool,
    /// It never moves: it has no mover with a top speed, and is neither an
    /// organization nor a projectile. Only such things get in the way of
    /// what's placed as a map loads or a building unpacks.
    pub fixed: bool,
    /// Top speed in world units a second; `None` if it can't move.
    pub speed: Option<f32>,
    /// World units a second it gains each second, speeding up; 0 for
    /// reaching top speed at once. It slows down at once.
    pub acceleration: f32,
    /// Radians a second it turns while moving; 0 for facing its way at
    /// once.
    pub turn_rate: f32,
    /// Where it's coupled to what tows it or what it tows: x to its right
    /// and y ahead.
    pub hitch: Option<[f32; 2]>,
    /// The template of the trailer it tows.
    pub trailer: Option<Id>,
}

/// How a template's objects fight: what they can take and what they deal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fighter {
    pub health: f32,
    pub defense: f32,
    /// Whoever brings its health to nothing can take it over.
    pub capturable: bool,
    /// It's destroyed when its health runs out; otherwise it's disabled.
    pub destructible: bool,
    /// Its flags have it `targetable`, which what an area attack hits
    /// must be.
    pub targetable: bool,
    /// The fraction of each damage type's damage its properties turn
    /// aside, by damage type; negative where they add to it.
    pub resists: HashMap<Id, f32>,
    /// The target types its template gives it, e.g. `infantry` from its
    /// properties or `invulnerable` from its flags.
    pub flags: Vec<Id>,
    /// The templates it can build, which aren't `cannot_build` to it.
    pub builds: Vec<Id>,
    pub weapons: Vec<Weapon>,
    /// What it sets off where it dies.
    pub on_death: Option<Weapon>,
    /// The abilities that put health back into what they're used on, such
    /// as an engineer's for raising a building or mending one.
    pub repairs: Vec<Repair>,
    /// Added to each of its weapons' scores, by how the weapon rates.
    pub bonus: Ratings,
    /// Whether it scores weapons by how little the target resists their
    /// main damage, as well as by their own [`Choice`].
    pub check_resistance: bool,
    /// How high above it its attacks start, where they don't say.
    pub attack_height: f32,
    /// For one that defends itself, how near something must come for it to
    /// notice it, and so ever fire on it.
    pub notice: Option<f32>,
    /// The parts that turn to aim its weapons.
    pub turrets: Vec<Turret>,
    /// The mana it starts with and holds at most, which its weapons'
    /// [`Weapon::mana_cost`] is paid from.
    pub mana: f32,
    /// Its soft shape: area shots reach as far as the circle round it.
    pub soft: Shape,
    /// The outline weapons' ranges run to and from.
    pub target: Shape,
    /// Whether that's a square, which gives way to a rectangle where
    /// ranges keep only one of two as it is.
    pub target_square: bool,
    /// Whether it has a `[PerformerComponent]`, which can be told to use
    /// one of its abilities.
    pub performer: bool,
}

/// A part of a fighter that turns to aim its weapons, without turning the
/// fighter. Angles are radians from the fighter's facing, counter-clockwise
/// seen from above.
#[derive(Debug, Clone, PartialEq)]
pub struct Turret {
    /// Radians a second.
    pub turn_rate: f32,
    /// The whole sweep it aims within, centred on `start`; a full turn or
    /// more aims anywhere.
    pub sweep: f32,
    /// Where it points as the fighter appears, and goes back to.
    pub start: f32,
    /// Seconds without turning to anything before it goes back, if it does.
    pub reset: Option<f32>,
    /// Where it stands from its fighter: ahead, then to the left.
    pub offset: [f32; 2],
    /// The model's node it turns, which its `[Turret]` block names.
    pub node: Option<Id>,
}

/// An attack a fighter makes by itself on what comes in range.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Weapon {
    /// The id of its ability definition: the template it's made from, or
    /// else its own id.
    pub definition: Option<Id>,
    /// The id its ability definition is known by, as a saved shell names
    /// it: its own, or for one written inline that fires a projectile, one
    /// made from its thing's ([data#inline-ability-ids]); none for one
    /// nothing can name.
    ///
    /// [data#inline-ability-ids]: ../../../docs/spec/data.toml
    pub id: Option<Id>,
    /// It's one of its fighter's `[PerformerComponent]` abilities, which a
    /// building never chooses to use itself.
    pub performed: bool,
    /// It's one of its fighter's `[DefenderComponent]` abilities, which
    /// fire on their own at what it notices, even on a unit, and which a
    /// unit never chooses to use.
    pub defends: bool,
    pub range: f32,
    pub min_range: f32,
    /// Seconds between shots: its `recharge_time`, or a use's
    /// [`Choice::lasts`] if longer.
    pub recharge: f32,
    /// The mana each shot takes from its fighter's [`Fighter::mana`].
    pub mana_cost: f32,
    /// Radius of the area a shot hits, 0 for only its target.
    pub area: f32,
    /// The most an area shot hits, the nearest where it lands; 0 for all
    /// it reaches.
    pub max_targets: u32,
    /// Within this distance of where a shot lands it does full damage...
    pub full_within: f32,
    /// ...falling to this fraction of it at the area's edge.
    pub edge_damage: f32,
    /// Radius of the area a volley of it spreads over.
    pub volley_area: f32,
    /// It's aimed at a spot on the ground.
    pub target_location: bool,
    pub targets: Targets,
    /// What each use does, in the order its ability lists its effects.
    pub hits: Vec<WeaponHit>,
    /// Its area is round its user where it stands as it fires, whatever
    /// it's aimed at.
    pub centred_on_user: bool,
    /// The ids of the animation its user plays to fire it.
    pub animation: Option<String>,
    /// The ids of the animation its user idles with between its shots.
    pub idle_animation: Option<String>,
    /// The id of the model point of the turret it's on, which aims it
    /// without turning its user.
    pub turret_point: Option<Id>,
    /// The fighter's turret that must point at a target before it fires,
    /// by index into [`Fighter::turrets`].
    pub aimed_by: Option<usize>,
    /// Where its projectiles appear from its user, in the user's model's
    /// axes, forward along -y.
    pub spawn_position: [f32; 3],
    /// The model point its projectiles are drawn leaving from, if its
    /// user's model has it.
    pub spawn_point: Option<Id>,
    /// Played each shot.
    pub sounds: Vec<Cue>,
    pub effects: WeaponEffects,
    /// The template of the projectile a shot fires, if it fires one.
    pub projectile: Option<Id>,
    /// How that projectile flies, if its template says.
    pub flight: Option<Flight>,
    /// An order to bombard can use it, and its hits are bombardment when
    /// it fires other than by its user's own choice of shot.
    pub bombard: bool,
    /// Its main damage ignores defense.
    pub vorpal: bool,
    /// Its main damage ignores its user's attack efficiency.
    pub spell: bool,
    /// It's an enchanting ability: one that waits while its target holds
    /// any property it gives, and is refused on it.
    pub enchanting: bool,
    pub choice: Choice,
    pub shown: WeaponShown,
}

/// What the selected thing's panel shows of a weapon besides its damage.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeaponShown {
    /// Its ability's icon, as an archive path.
    pub icon: Option<String>,
    pub name: Option<String>,
    /// The game's words for how often it fires and how wide it hits.
    pub rate: Option<String>,
    pub area: Option<String>,
    /// The ability's own words, until [`GameData::fighters`] reads them.
    name_key: Option<String>,
    volley_area: f32,
}

/// An ability that adds health to what it's used on each time, up to its
/// most.
#[derive(Debug, Clone, PartialEq)]
pub struct Repair {
    pub range: f32,
    /// Seconds between uses, as for [`Weapon::recharge`].
    pub recharge: f32,
    /// The health each use adds, before its user's properties add to it.
    pub amount: f32,
    pub targets: Targets,
    /// The ids of the animation its user plays to use it.
    pub animation: Option<String>,
    /// Played each use.
    pub sounds: Vec<Cue>,
    /// Seconds a use takes, during which its user does nothing else.
    pub lasts: f32,
}

/// What decides whether a unit picks a weapon over its others.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub priority: f32,
    /// What the priority is multiplied by, by how the weapon rates.
    pub weight: Ratings,
    /// What's added to that.
    pub bonus: Ratings,
    /// The properties its user must all hold to have it.
    pub requires: Vec<Id>,
    /// The lowest and highest level its user's organization may be at to
    /// have it, by index into its levels.
    pub levels: [Option<usize>; 2],
    /// Seconds a use takes, its animation and reloading after, during
    /// which its user does nothing else.
    pub lasts: f32,
}

impl Default for Choice {
    fn default() -> Self {
        Choice {
            priority: 0.0,
            weight: Ratings {
                move_into_range: 1.0,
                use_now: 1.0,
                wait: 1.0,
            },
            bonus: Ratings::default(),
            requires: Vec::new(),
            levels: [None; 2],
            lasts: 0.0,
        }
    }
}

/// An amount for each way a weapon can rate against a target it can be
/// used on.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Ratings {
    pub move_into_range: f32,
    pub use_now: f32,
    pub wait: f32,
}

impl Weapon {
    /// Whether it can be fired at a spot on the ground.
    pub fn aims_at_ground(&self) -> bool {
        self.area > 0.0 || self.volley_area > 0.0 || self.target_location
    }

    /// Whether what's `gap` away is inside its minimum range.
    pub fn too_near(&self, gap: f32) -> bool {
        self.min_range > 0.0 && gap <= self.min_range
    }

    /// Its main damage, as it lands on what it's fired at.
    pub fn main_damage(&self) -> impl Iterator<Item = &Damage> {
        (self.hits.iter())
            .filter(|h| !h.on_user)
            .filter_map(|h| match &h.does {
                Does::Main(d) => Some(d),
                _ => None,
            })
    }
}

/// One of the effects of a weapon's use.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponHit {
    /// Which of the things the use hits it reaches.
    pub targets: Targets,
    /// It goes to the weapon's user instead, once a use, as it's used.
    pub on_user: bool,
    pub does: Does,
}

/// What an effect of a weapon's use does to what it reaches.
#[derive(Debug, Clone, PartialEq)]
pub enum Does {
    /// Damage past defence and attack modifiers.
    Main(Damage),
    /// Damage that only resistance lessens.
    Add(Damage),
    /// Morale taken from the organization of the unit it reaches.
    Morale(f32),
    /// A property given what it reaches for `seconds`, as a saboteur's
    /// sabotage is.
    Give { property: Id, seconds: f32 },
}

impl WeaponHit {
    /// A weapon's main damage, for whatever it's fired at.
    pub fn main(damage: Damage) -> WeaponHit {
        WeaponHit {
            targets: Targets::default(),
            on_user: false,
            does: Does::Main(damage),
        }
    }
}

/// How a projectile flies to what it's fired at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flight {
    pub kind: FlightKind,
    /// World units a second.
    pub speed: f32,
    /// Seconds it flies, whatever the distance, if above 0.
    pub life: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlightKind {
    /// Straight at its target.
    #[default]
    Straight,
    /// In an arc.
    Lob,
    /// Dropped from above.
    Bomb,
}

/// How far up their targets projectiles aim, as shares of the targets'
/// heights.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AimHeights {
    pub straight: f32,
    /// Lobbed and dropped.
    pub arcing: f32,
}

/// The target types a thing must have, and must not, for a filter to
/// match it. What it has besides its own [`Fighter::flags`] depends on the
/// match, as the simulation works it out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Targets {
    pub required: Vec<Id>,
    pub excluded: Vec<Id>,
}

impl Targets {
    /// What a list the data may leave out names, as [`Targets::parse`].
    pub(crate) fn of(text: Option<&str>) -> Targets {
        Targets::parse(text.unwrap_or(""))
    }

    /// What an ability's own list names, as [`Targets::of`]: unless it asks
    /// for `invulnerable` things, it excludes them, and unless it asks for
    /// an `actor` or `organization`, it requires a `body`, which a regiment
    /// has none of ([combat#ability-default-targets]).
    ///
    /// [combat#ability-default-targets]: ../../../docs/spec/combat.toml
    pub(crate) fn of_ability(text: Option<&str>) -> Targets {
        let mut targets = Targets::of(text);
        let invulnerable = Id::from("invulnerable");
        if !targets.required.contains(&invulnerable) && !targets.excluded.contains(&invulnerable) {
            targets.excluded.push(invulnerable);
        }
        let any = |names: &[&str]| (names.iter()).any(|&n| targets.required.contains(&Id::from(n)));
        if !any(&["actor", "organization", "body"]) {
            targets.required.push(Id::from("body"));
        }
        targets
    }

    pub(crate) fn parse(text: &str) -> Targets {
        let mut out = Targets::default();
        for word in text.split(|c: char| c == ',' || c.is_whitespace()) {
            let (list, flag) = match word.strip_prefix(['-', '!']) {
                Some(flag) => (&mut out.excluded, flag),
                None => (&mut out.required, word.strip_prefix('+').unwrap_or(word)),
            };
            // `null` is no restriction, as templates default to.
            if let Some(flag) = crate::named(flag) {
                list.push(Id::from(flag));
            }
        }
        out
    }

    pub fn allow<'a>(&self, mut flags: impl Iterator<Item = &'a Id> + Clone) -> bool {
        self.required.iter().all(|r| flags.clone().any(|f| f == r))
            && !flags.any(|f| self.excluded.contains(f))
    }
}

/// The target types a property gives whatever holds it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropertyTypes {
    pub types: Vec<Id>,
    /// For a technology, the properties a thing of the side needs for it
    /// to be on it.
    pub requires: Vec<Id>,
}

/// [`GameData::ability_definitions`] of `definitions`.
fn ability_definitions(definitions: &crate::Definitions) -> HashSet<Id> {
    let used = (definitions.things.iter())
        .flat_map(|t| t.thing.abilities())
        .filter_map(|a| a.ability_definition.as_ref())
        .filter_map(|d| not_null(d.template.clone().or_else(|| d.ids.clone())));
    let alone = definitions.abilities.iter().map(|(id, _)| id.clone());
    used.chain(alone).collect()
}

fn property_types(p: &defs::Property) -> Option<PropertyTypes> {
    let types = listed(p.enabled_target_flags.as_deref());
    (!types.is_empty()).then(|| PropertyTypes {
        types,
        requires: listed(p.required_properties.as_deref()),
    })
}

/// `ids` by what the game looks each up by, and by every old id renamed
/// to one of them.
fn with_renames(ids: &[Id], renames: &HashMap<Id, Id>) -> Vec<Id> {
    let current: Vec<Id> = ids.iter().map(|i| crate::renamed(renames, i)).collect();
    let old = (renames.iter())
        .filter(|(_, new)| current.contains(new))
        .map(|(old, _)| old.clone());
    let mut out: Vec<Id> = current.iter().cloned().chain(old).collect();
    out.sort();
    out.dedup();
    out
}

/// The target types `files` define, in the order they're read.
fn defined_types(files: &[crate::Scoped]) -> Vec<Id> {
    (files.iter())
        .flat_map(|f| f.read::<defs::TargetType>("TargetType"))
        .filter_map(|t| t.ids)
        .collect()
}

impl Fighter {
    /// The target filters of its abilities and of their effects.
    fn filters(&self) -> impl Iterator<Item = &Targets> {
        let weapons = self.weapons.iter().chain(&self.on_death);
        let weapons = weapons
            .flat_map(|w| std::iter::once(&w.targets).chain(w.hits.iter().map(|h| &h.targets)));
        weapons.chain(self.repairs.iter().map(|r| &r.targets))
    }
}

/// The names in `fighters`' target filters that aren't among `defined`,
/// each with the first template by id that names it.
fn undefined_types<'a>(
    fighters: &'a HashMap<Id, Fighter>,
    defined: &[Id],
) -> BTreeMap<&'a Id, &'a Id> {
    let mut out: BTreeMap<&Id, &Id> = BTreeMap::new();
    for (template, f) in fighters {
        let names = f
            .filters()
            .flat_map(|t| t.required.iter().chain(&t.excluded));
        for name in names.filter(|n| !defined.contains(n)) {
            let first = out.entry(name).or_insert(template);
            *first = (*first).min(template);
        }
    }
    out
}

/// Damage a shot does, of one type.
#[derive(Debug, Clone, PartialEq)]
pub struct Damage {
    /// E.g. `gunfire`.
    pub kind: Id,
    pub amount: f32,
}

impl Damage {
    /// What an effect that names a damage type and amount does.
    pub(crate) fn of(e: &defs::Effect) -> Option<Damage> {
        Some(Damage {
            kind: e.damage_type_ids.clone()?,
            amount: e.amount?,
        })
    }
}

/// An outline centred on an object, in world units: an object's own scale
/// doesn't change it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Shape {
    #[default]
    Point,
    Circle {
        radius: f32,
    },
    /// Width across the object's facing and height along it.
    Rect {
        width: f32,
        height: f32,
    },
}

impl Shape {
    /// The shape grown by `by` on every side; a point grows into a circle.
    pub fn padded(self, by: f32) -> Shape {
        match self {
            Shape::Point => Shape::Circle { radius: by },
            Shape::Circle { radius } => Shape::Circle {
                radius: radius + by,
            },
            Shape::Rect { width, height } => Shape::Rect {
                width: width + 2.0 * by,
                height: height + 2.0 * by,
            },
        }
    }
}

impl GameData {
    /// How the objects of every template block and move, by template id,
    /// including the ids the game has since renamed.
    pub fn bodies(&self) -> HashMap<Id, Body> {
        self.by_template(|t| Some(body(t)))
    }

    /// The target types the data defines, in the order the game loads
    /// them, those defined again included.
    pub fn target_types(&self) -> Vec<Id> {
        defined_types(&crate::scoped(&self.parse_tgis(|_| true)))
    }

    /// The target types each property that gives any gives, by property
    /// id, experience levels' included.
    pub fn property_types(&self) -> HashMap<Id, PropertyTypes> {
        self.effects_with_levels(property_types)
    }

    /// How the objects of every template that can be hurt fight, by
    /// template id, including the ids the game has since renamed.
    pub fn fighters(&self) -> Arc<HashMap<Id, Fighter>> {
        self.kept("fighters", || self.read_fighters())
    }

    /// The ids of every ability definition: those defined on their own and
    /// those things' abilities are made from or name.
    pub fn ability_definitions(&self) -> HashSet<Id> {
        ability_definitions(&self.definitions())
    }

    fn read_fighters(&self) -> HashMap<Id, Fighter> {
        let definitions = self.definitions();
        let flights = self.flights();
        let mut out = self.by_template(|t| fighter(t, &definitions.properties));
        // Maps may place what a builder lists under an id since renamed.
        let renames = crate::renames(&self.translations(), "Thing");
        for f in out.values_mut().filter(|f| !f.builds.is_empty()) {
            f.builds = with_renames(&f.builds, &renames);
        }
        let strings = self.strings();
        let words = |category: &str, amount: f32| {
            crate::special_ops::word_for(&strings, &definitions.descriptions, category, amount)
        };
        for w in out.values_mut().flat_map(|f| &mut f.weapons) {
            w.flight = w.projectile.as_ref().and_then(|p| flights.get(p)).copied();
            let shown = &mut w.shown;
            shown.name = localized(&strings, shown.name_key.as_deref());
            shown.rate = words("RECHARGE_RATE", w.recharge);
            shown.area = crate::special_ops::area_word(
                &strings,
                &definitions.descriptions,
                w.area,
                shown.volley_area,
            );
        }
        for (name, by) in undefined_types(&out, &self.target_types()) {
            log::warn!("{by}: {name} in its targets isn't a target type");
        }
        out
    }

    /// How each projectile template's projectiles fly, by template id.
    pub(crate) fn flights(&self) -> Arc<HashMap<Id, Flight>> {
        self.kept("flights", || {
            self.by_template(|t| flight(t.projectile_component.as_ref()?))
        })
    }

    /// How far each projectile template is drawn landing from where it's
    /// aimed, by template; none for those that set nothing.
    pub fn projectile_spreads(&self) -> HashMap<Id, f32> {
        self.by_template(|t| t.projectile_component.as_ref()?.projectile_spread)
    }

    /// How far up their targets projectiles aim.
    pub fn aim_heights(&self) -> AimHeights {
        AimHeights {
            straight: self.svar_or(|v| v.projectile_target_height_ratio, 0.65),
            arcing: self.svar_or(|v| v.projectile_arcing_target_height_ratio, 0.35),
        }
    }
}

fn body(thing: &defs::Thing) -> Body {
    let shape = blocking_shape(thing);
    let mover = thing.mover_component.as_ref();
    let speed = mover.and_then(|m| m.speed_max).filter(|&s| s > 0.0);
    // Turning takes time only for turn types that name a radius to turn
    // round, at top speed.
    let turns = mover
        .and_then(|m| m.turn_type.as_deref())
        .is_some_and(|t| !t.eq_ignore_ascii_case("INSTANT"));
    let radius = mover.and_then(|m| m.turn_radius).filter(|&r| r > 0.0);
    let turn_rate = match (turns, speed, radius) {
        (true, Some(s), Some(r)) => s / r,
        _ => 0.0,
    };
    let hitch = mover.and_then(|m| m.trailer_hitch.as_ref()?.node_offset);
    Body {
        blocking: thing.has(|f| f.blocking).then_some(shape),
        shape,
        soft: soft_shape(thing),
        water_based: thing.has(|f| f.water_based),
        tile_locked: thing.has(|f| f.tile_locked),
        // The base template's default.
        flatten: thing.flag(|f| f.flatten_terrain) != Some(false),
        ethereal: thing.has(|f| f.ethereal),
        ownable: thing.flag(|f| f.ownable) != Some(false),
        fixed: speed.is_none()
            && thing.organization_component.is_none()
            && thing.projectile_component.is_none(),
        speed,
        acceleration: mover.and_then(|m| m.acceleration).unwrap_or(0.0).max(0.0),
        turn_rate,
        hitch: hitch.map(|[x, y, _]| [x, y]),
        trailer: not_null(mover.and_then(|m| m.trailer_actor.clone())),
    }
}

pub(crate) fn conform(thing: &defs::Thing) -> Option<Shape> {
    let conforms = thing.has(|f| f.conform_to_terrain);
    conforms.then(|| soft_shape(thing))
}

fn blocking_shape(thing: &defs::Thing) -> Shape {
    let kind = thing.sized(|s| s.blocking_shape.as_deref());
    shape(thing, kind, &SHARED_SIZES, |s| s.blocking_radius, 0.2)
}

/// The soft shape, which where the template leaves it `null` takes the
/// blocking shape's kind, but still its own radius as a circle.
pub(crate) fn soft_shape(thing: &defs::Thing) -> Shape {
    let kind = (thing.sized(|s| s.soft_shape.as_deref()).and_then(named))
        .or_else(|| thing.sized(|s| s.blocking_shape.as_deref()));
    shape(thing, kind, &SHARED_SIZES, |s| s.soft_radius, 0.5)
}

/// The target shape, which where the template leaves it `null` is the
/// soft shape.
fn target_shape(thing: &defs::Thing) -> Shape {
    let size = |f: fn(&defs::Size) -> Option<&str>| thing.sized(f);
    match size(|s| s.target_shape.as_deref()).and_then(named) {
        Some(kind) => shape(thing, Some(kind), &TARGET_SIZES, |s| s.target_radius, 0.5),
        None => soft_shape(thing),
    }
}

/// The kind of shape the target shape ends up as.
fn target_kind(thing: &defs::Thing) -> Option<&str> {
    let size = |f: fn(&defs::Size) -> Option<&str>| thing.sized(f);
    (size(|s| s.target_shape.as_deref()).and_then(named))
        .or_else(|| size(|s| s.soft_shape.as_deref()).and_then(named))
        .or_else(|| size(|s| s.blocking_shape.as_deref()))
        .map(str::trim)
}

/// The `[Size]` fields that size a square or a rectangle.
struct SideSizes {
    square: fn(&defs::Size) -> Option<f32>,
    width: fn(&defs::Size) -> Option<f32>,
    height: fn(&defs::Size) -> Option<f32>,
}

/// The sides the blocking and soft shapes share.
const SHARED_SIZES: SideSizes = SideSizes {
    square: |s| s.square_size,
    width: |s| s.rect_width,
    height: |s| s.rect_height,
};

/// The target shape's own sides.
const TARGET_SIZES: SideSizes = SideSizes {
    square: |s| s.target_square_size,
    width: |s| s.target_rect_width,
    height: |s| s.target_rect_height,
};

/// A shape of the template's `[Size]`, a circle `default` in radius where it
/// sets none.
fn shape(
    thing: &defs::Thing,
    kind: Option<&str>,
    sides: &SideSizes,
    radius: fn(&defs::Size) -> Option<f32>,
    default: f32,
) -> Shape {
    let size = |f: fn(&defs::Size) -> Option<f32>| thing.sized(f);
    match kind.unwrap_or("CIRCLE").to_ascii_uppercase().as_str() {
        "POINT" => Shape::Point,
        "SQUARE" => {
            let side = size(sides.square).unwrap_or(4.0);
            Shape::Rect {
                width: side,
                height: side,
            }
        }
        "RECT" => Shape::Rect {
            width: size(sides.width).unwrap_or(4.0),
            height: size(sides.height).unwrap_or(4.0),
        },
        _ => Shape::Circle {
            radius: size(radius).unwrap_or(default),
        },
    }
}

/// How near something must come for a defender to notice it: its
/// `control_range`, which mustn't be negative; one that is counts as 0.
fn notice_range(thing: &defs::Thing, defender: &defs::DefenderComponent) -> f32 {
    let range = defender.control_range.unwrap_or(0.0);
    if range < 0.0 {
        let name = thing.ids.as_ref().map_or("?", Id::as_str);
        log::warn!("{name}: defender control_range {range} is negative");
    }
    range.max(0.0)
}

pub(crate) fn fighter(
    thing: &defs::Thing,
    shared: &HashMap<Id, defs::Property>,
) -> Option<Fighter> {
    let body = thing.body_component.as_ref()?;
    let health = body.health.filter(|&h| h > 0.0)?;
    let mut fighter = Fighter {
        health,
        defense: body.defense.unwrap_or(0.0),
        capturable: body.captureable.unwrap_or(false),
        destructible: body.destructible.unwrap_or(true),
        targetable: thing.has(|f| f.targetable),
        notice: (thing.defender_component.as_ref()).map(|d| notice_range(thing, d)),
        soft: soft_shape(thing),
        target: target_shape(thing),
        target_square: target_kind(thing).is_some_and(|k| k.eq_ignore_ascii_case("SQUARE")),
        ..Fighter::default()
    };
    for p in crate::supply::held(thing, shared) {
        for flag in listed(p.enabled_target_flags.as_deref()) {
            if !fighter.flags.contains(&flag) {
                fighter.flags.push(flag);
            }
        }
        for m in &p.modifier {
            let resist = is(&m.kind, "RESIST_DAMAGE");
            if let (true, Some(kind), Some(amount)) = (resist, &m.damage_type, m.amount) {
                *fighter.resists.entry(kind.clone()).or_default() += amount;
            }
        }
    }
    // What it is, whatever it holds.
    let invulnerable = thing.has(|f| f.invulnerable);
    for (is, flag) in [
        (invulnerable, "invulnerable"),
        (thing.construction_component.is_some(), "constructable"),
    ] {
        if is {
            fighter.flags.push(Id::from(flag));
        }
    }
    fighter.builds = (thing.builder_component.iter())
        .flat_map(|b| &b.build_actor)
        .filter_map(|a| a.actor_ids.clone())
        .collect();
    fighter.attack_height = (thing.performer_component.iter())
        .find_map(|p| p.attack_height)
        .unwrap_or(1.45);
    let turrets = thing.performer_component.iter().flat_map(|p| &p.turret);
    let name = thing.ids.as_ref().map_or("?", Id::as_str);
    let turrets: Vec<Turret> = turrets.map(|t| turret(name, t)).collect();
    if let Some(p) = &thing.performer_component {
        fighter.performer = true;
        fighter.check_resistance = p.check_damage_resistance;
        fighter.mana = p.mana_max.unwrap_or(0.0);
        fighter.bonus = Ratings {
            move_into_range: p.move_bonus.unwrap_or(0.0),
            use_now: p.use_bonus.unwrap_or(0.0),
            wait: p.wait_bonus.unwrap_or(0.0),
        };
    }
    let animations = thing.animations();
    let performs = thing.performer_component.iter().flat_map(|p| &p.ability);
    let defends = thing.defender_component.iter().flat_map(|d| &d.ability);
    let abilities = (performs.map(|a| (a, true))).chain(defends.map(|a| (a, false)));
    let weapon_of = |a: &defs::Ability, d: &defs::AbilityDefinition, range: Option<f32>| {
        weapon(name, a, d, range, animations, &turrets)
    };
    let abilities = abilities.filter_map(|(a, p)| Some((a, a.ability_definition.as_ref()?, p)));
    for (a, d, performed) in abilities {
        let heals = d.effect.iter().filter(|e| is(&e.kind, "HEAL"));
        let heal: Option<f32> = heals.map(|e| e.amount.unwrap_or(0.0)).reduce(|a, b| a + b);
        if let (Some(amount), Some(range)) = (heal, d.range) {
            let lasts = choice(a, animations).lasts;
            fighter.repairs.push(Repair {
                range,
                recharge: d.recharge_time.max(lasts),
                amount,
                targets: Targets::of_ability(d.targets.as_deref()),
                animation: (a.animation1.clone()).filter(|ids| named(ids).is_some()),
                sounds: cues(&d.when_do),
                lasts,
            });
            continue;
        }
        // Whatever kind of ability it is, damaging or not: how it rates
        // against a target decides whether it's used.
        if let Some(weapon) = weapon_of(a, d, d.range) {
            fighter.weapons.push(Weapon {
                performed,
                defends: !performed,
                ..weapon
            });
        }
    }
    let dies_with = body.on_death_ability.as_ref();
    let dies_with = dies_with.and_then(|a| Some((a, a.ability_definition.as_ref()?)));
    // It's set off where its user is, so needs no range.
    fighter.on_death = dies_with.and_then(|(a, d)| weapon_of(a, d, Some(0.0)));
    fighter.turrets = turrets;
    Some(fighter)
}

/// The weapon ability `a`, defined by `d`, is, if it has a range: one of
/// `name`'s, which has `turrets` and plays `animations`.
fn weapon(
    name: &str,
    a: &defs::Ability,
    d: &defs::AbilityDefinition,
    range: Option<f32>,
    animations: &[defs::Animation],
    turrets: &[Turret],
) -> Option<Weapon> {
    let hits = weapon_hits(&d.effect);
    let range = range?;
    let turret_point = not_null(a.turret_ids.as_deref().map(Id::from));
    let choice = choice(a, animations);
    let projectile = not_null(d.projectile_ids.clone());
    let bombard = d.has(|f| f.bombard);
    let made = || {
        let kind = if bombard { "bombard" } else { "ranged" };
        projectile
            .as_ref()
            .map(|_| Id::from(format!("{name}_{kind}").as_str()))
    };
    Some(Weapon {
        definition: not_null(d.template.clone().or_else(|| d.ids.clone())),
        id: not_null(d.ids.clone()).or_else(made),
        performed: false,
        defends: false,
        range,
        min_range: d.min_range,
        recharge: d.recharge_time.max(choice.lasts),
        mana_cost: d.mana_cost,
        area: d.area,
        max_targets: d.max_targets.unwrap_or(0),
        full_within: d.attenuation_range_min.unwrap_or(1.0),
        edge_damage: d.attenuation_factor_max.unwrap_or(1.0),
        volley_area: d.volley_area,
        target_location: d.has(|f| f.target_location),
        targets: Targets::of_ability(d.targets.as_deref()),
        hits,
        centred_on_user: d.has(|f| f.center_on_source),
        animation: a.animation1.clone().filter(|ids| named(ids).is_some()),
        idle_animation: (a.idle_animation.clone()).filter(|ids| named(ids).is_some()),
        aimed_by: turret_point.as_ref().and_then(|ids| {
            let found = turrets.iter().position(|t| t.node.as_ref() == Some(ids));
            if found.is_none() {
                log::warn!("{name}: no turret {ids} to aim its ability");
            }
            found
        }),
        turret_point,
        spawn_position: a.spawn_position.unwrap_or_default(),
        spawn_point: not_null(a.spawn_bone_ids.clone()),
        sounds: cues(&d.when_do),
        effects: WeaponEffects {
            start: vfx_cues(&d.when_start),
            shot: vfx_cues(&d.when_do),
            per_target: vfx_cues(&d.when_do_per_target),
            per_target_sounds: cues(&d.when_do_per_target),
            end: vfx_cues(&d.when_end),
        },
        projectile,
        flight: None,
        bombard,
        vorpal: d.has(|f| f.vorpal),
        spell: d.has(|f| f.spell),
        enchanting: d.has(|f| f.enchantment),
        choice,
        shown: WeaponShown {
            icon: d.icon.as_deref().and_then(crate::ui_path),
            name_key: d.name.clone(),
            volley_area: d.volley_area,
            ..Default::default()
        },
    })
}

/// How long `a`'s animation lasts, found among `animations`, its user's.
pub(crate) fn played(a: &defs::Ability, animations: &[defs::Animation]) -> f32 {
    (a.animation1.as_deref())
        .and_then(|ids| animations.iter().find(|n| is(&n.ids, ids)))
        .and_then(|n| n.length)
        .unwrap_or(0.0)
}

/// How a unit weighs ability `a` against its others, used by something
/// animated by `animations`.
fn choice(a: &defs::Ability, animations: &[defs::Animation]) -> Choice {
    let base = Choice::default();
    let played = played(a, animations);
    let level = |l: Option<i32>| l.and_then(|l| usize::try_from(l).ok());
    Choice {
        priority: a.priority.unwrap_or(base.priority),
        weight: Ratings {
            move_into_range: a.move_weight.unwrap_or(base.weight.move_into_range),
            use_now: a.use_weight.unwrap_or(base.weight.use_now),
            wait: a.wait_weight.unwrap_or(base.weight.wait),
        },
        bonus: Ratings {
            move_into_range: a.move_bonus.unwrap_or(0.0),
            use_now: a.use_bonus.unwrap_or(0.0),
            wait: a.wait_bonus.unwrap_or(0.0),
        },
        requires: listed(a.required_properties.as_deref()),
        levels: [
            level(a.required_experience_min),
            level(a.required_experience_max),
        ],
        lasts: played + a.reload_time.unwrap_or(0.0).max(0.0),
    }
}

/// What an ability's effects do as a weapon fires it, those that damage,
/// take morale or give a property, in the order it lists them.
fn weapon_hits(effects: &[defs::Effect]) -> Vec<WeaponHit> {
    let hit = |e: &defs::Effect| {
        let does = if let Some(p) = &e.enchantment_property {
            Does::Give {
                property: p.ids.clone()?,
                seconds: p.duration.unwrap_or(0.0),
            }
        } else if is(&e.kind, "MAIN_DAMAGE") {
            Does::Main(Damage::of(e)?)
        } else if is(&e.kind, "ADD_DAMAGE") {
            Does::Add(Damage::of(e)?)
        } else if is(&e.kind, "MORALE_LOSS") {
            Does::Morale(e.amount?)
        } else {
            return None;
        };
        let targets = Targets::of(e.targets.as_deref());
        let on_user = targets.required.contains(&Id::from("self"));
        Some(WeaponHit {
            targets,
            on_user,
            does,
        })
    };
    effects.iter().filter_map(hit).collect()
}

/// A turret's yaw fields must each be 0 to 360 degrees; those outside are
/// taken to the nearer end.
fn turret(thing: &str, t: &defs::Turret) -> Turret {
    let degrees = |d: f32| {
        if !(0.0..=360.0).contains(&d) {
            log::warn!("{thing}: turret yaw field {d} isn't within 0 to 360 degrees");
        }
        d.clamp(0.0, 360.0).to_radians()
    };
    Turret {
        turn_rate: degrees(t.yaw_rotation_per_sec_degrees),
        sweep: degrees(t.yaw_rotation_range_degrees),
        start: degrees(t.yaw_start_degrees),
        reset: t.can_reset.then_some(t.reset_time),
        offset: t.offset.unwrap_or_default(),
        node: not_null(t.turret_ids.clone()),
    }
}

fn flight(p: &defs::ProjectileComponent) -> Option<Flight> {
    let kind = match p.projectile_type.as_deref().map(str::to_ascii_uppercase) {
        Some(k) if k == "LOB" => FlightKind::Lob,
        Some(k) if k == "BOMB" => FlightKind::Bomb,
        _ => FlightKind::Straight,
    };
    Some(Flight {
        kind,
        speed: p.projectile_speed.unwrap_or(0.0),
        life: p.projectile_life.unwrap_or(0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_filters_require_and_exclude_flags() {
        let ids = |flags: &[&str]| flags.iter().copied().map(Id::from).collect::<Vec<_>>();
        let t = Targets::parse("+enemy, vehicle -air\t!mine,+ - é");
        assert_eq!(t.required, ids(&["enemy", "vehicle", "é"]));
        assert_eq!(t.excluded, ids(&["air", "mine"]));
        assert_eq!(Targets::parse(""), Targets::default());
    }

    #[test]
    fn abilities_leave_invulnerable_things_alone_unless_they_ask_for_them() {
        let ids = |names: &[&str]| names.iter().map(|&n| Id::from(n)).collect::<Vec<_>>();
        let of = |text| Targets::of_ability(text);
        assert_eq!(of(None).excluded, ids(&["invulnerable"]));
        assert_eq!(of(Some("NULL")).excluded, ids(&["invulnerable"]));
        assert_eq!(
            of(Some("+enemy, -air")).excluded,
            ids(&["air", "invulnerable"])
        );
        assert_eq!(of(Some("NULL")).required, ids(&["body"]));
        assert_eq!(of(Some("+enemy, -air")).required, ids(&["enemy", "body"]));
        assert_eq!(of(Some("+organization")).required, ids(&["organization"]));
        let scan = of(Some("+ACTOR, +SELF, +INVULNERABLE"));
        assert_eq!(scan, Targets::parse("+ACTOR, +SELF, +INVULNERABLE"));
    }

    #[test]
    fn vehicles_conform_by_their_soft_shape() {
        let things: Vec<defs::Thing> = crate::tests::read_all(
            "[Template Vehicle]\n{\n\t[Flags]\n\tconform_to_terrain = true\n\
             \t[Size]\n\t{\n\t\tblocking_shape = CIRCLE\n\t\tblocking_radius = 0.7\n\
             \t\tsoft_shape = RECT\n\t\trect_width = 1.5\n\t\trect_height = 2.5\n\t}\n}\n\
             [Thing Template=Vehicle]\n{\n\tIDS = tank\n}\n\
             [Thing]\n{\n\tIDS = soldier\n\t[Size]\n\tsoft_shape = CIRCLE\n}\n",
            "Thing",
        );
        let conform = |i: usize| conform(&things[i]);
        let footprint = Shape::Rect {
            width: 1.5,
            height: 2.5,
        };
        assert_eq!(conform(0), Some(footprint));
        assert_eq!(conform(1), None);
    }

    #[test]
    fn target_shapes_left_null_are_the_soft_shape() {
        let shapes: Vec<Shape> = crate::tests::read_all::<defs::Thing>(
            "[Thing]\n{\n\tIDS = tank\n\t[Size]\n\tblocking_shape = CIRCLE\n\
             \tsoft_radius = 2\n\ttarget_shape = null\n\ttarget_radius = 3\n}\n\
             [Thing]\n{\n\tIDS = ship\n\t[Size]\n\tblocking_shape = RECT\n\trect_width = 3\n\
             \trect_height = 5\n\ttarget_shape = CIRCLE\n\ttarget_radius = 4\n}\n",
            "Thing",
        )
        .iter()
        .map(target_shape)
        .collect();
        let circle = |radius| Shape::Circle { radius };
        assert_eq!(shapes, [circle(2.0), circle(4.0)]);
        let hut: defs::Thing = crate::tests::read(
            "[Thing]\n{\n\tIDS = hut\n\t[Size]\n\tblocking_shape = SQUARE\n}\n",
            "Thing",
        );
        assert_eq!(target_kind(&hut), Some("SQUARE"));
    }

    #[test]
    fn target_shapes_are_sized_by_their_own_sides() {
        let ship: defs::Thing = crate::tests::read(
            "[Thing]\n{\n\tIDS = battleship\n\t[Size]\n\tblocking_shape = RECT\n\
             \trect_width = 3\n\trect_height = 5\n\ttarget_shape = RECT\n\
             \ttarget_rect_width = 4\n\ttarget_rect_height = 16\n}\n",
            "Thing",
        );
        let rect = |width, height| Shape::Rect { width, height };
        assert_eq!(target_shape(&ship), rect(4.0, 16.0));
        assert_eq!(soft_shape(&ship), rect(3.0, 5.0));
    }

    #[test]
    fn soft_shapes_left_null_take_the_blocking_kind() {
        let bodies: Vec<(Shape, Shape)> = crate::tests::read_all::<defs::Thing>(
            "[Thing]\n{\n\tIDS = hut\n\t[Size]\n\tblocking_shape = RECT\n\trect_width = 3\n\
             \trect_height = 5\n\tsoft_shape = null\n}\n\
             [Thing]\n{\n\tIDS = tree\n\t[Size]\n\tblocking_shape = CIRCLE\n\
             \tblocking_radius = 2\n\tsoft_shape = null\n}\n\
             [Thing]\n{\n\tIDS = rock\n\t[Size]\n\tblocking_shape = CIRCLE\n\
             \tsoft_shape = CIRCLE\n\tsoft_radius = 3\n}\n\
             [Thing]\n{\n\tIDS = flag\n\t[Size]\n\tblocking_shape = POINT\n}\n",
            "Thing",
        )
        .iter()
        .map(body)
        .map(|b| (b.shape, b.soft))
        .collect();
        let rect = Shape::Rect {
            width: 3.0,
            height: 5.0,
        };
        let circle = |radius| Shape::Circle { radius };
        assert_eq!(
            bodies,
            [
                (rect, rect),
                (circle(2.0), circle(0.5)),
                (circle(0.2), circle(3.0)),
                (Shape::Point, Shape::Point)
            ]
        );
    }

    /// The fighter `text`'s one Thing makes.
    fn read_fighter(text: &str) -> Fighter {
        let thing: defs::Thing = crate::tests::read(text, "Thing");
        fighter(&thing, &HashMap::new()).unwrap()
    }

    #[test]
    fn any_ability_that_does_damage_is_a_weapon_its_effects_in_order() {
        let charge = read_fighter(
            "[Thing]
{
    IDS = banzai
    [BodyComponent]
    health = 175
    [PerformerComponent]
    {
        [Ability]
        {
            [AbilityDefinition]
            {
                ability_type = null
                range = 0.5
                area = 1
                [Flags]
                {
                    center_on_source = true
                }
                [Effect]
                {
                    type = MAIN_DAMAGE
                    damage_type_IDS = ap
                    amount = 200
                }
                [Effect]
                {
                    type = ADD_DAMAGE
                    damage_type_IDS = explosive
                    targets = SELF
                    amount = 900
                }
                [Effect]
                {
                    type = MORALE_LOSS
                    targets = infantry
                    amount = 3
                }
            }
        }
    }
}
",
        );
        let weapon = &charge.weapons[0];
        assert!(weapon.centred_on_user);
        let damage = |kind: &str, amount| Damage {
            kind: Id::from(kind),
            amount,
        };
        let on_self = WeaponHit {
            targets: Targets::parse("SELF"),
            on_user: true,
            does: Does::Add(damage("explosive", 900.0)),
        };
        let morale = WeaponHit {
            targets: Targets::parse("infantry"),
            on_user: false,
            does: Does::Morale(3.0),
        };
        assert_eq!(
            weapon.hits,
            [WeaponHit::main(damage("ap", 200.0)), on_self, morale]
        );
        assert_eq!(weapon.main_damage().count(), 1);
    }

    #[test]
    fn a_weapon_gives_the_property_its_enchantment_effect_holds() {
        let saboteur = read_fighter(
            "[Thing]
{
    IDS = saboteur
    [BodyComponent]
    health = 200
    [PerformerComponent]
    {
        [Ability]
        {
            [AbilityDefinition]
            {
                range = 0.25
                [Effect]
                {
                    type = MAIN_DAMAGE
                    damage_type_IDS = fire
                    amount = 1000
                }
                [Effect]
                {
                    [EnchantmentProperty]
                    {
                        IDS = property_sabotage
                        duration = 60
                    }
                }
            }
        }
    }
}
",
        );
        let given = Does::Give {
            property: Id::from("property_sabotage"),
            seconds: 60.0,
        };
        assert_eq!(saboteur.weapons[0].hits[1].does, given);
        // Giving a property alone is as much a weapon: how it rates decides
        // whether it's used.
        let only = read_fighter(
            "[Thing]
{
    IDS = agent
    [BodyComponent]
    health = 200
    [PerformerComponent]
    {
        [Ability]
        {
            [AbilityDefinition]
            {
                range = 0.25
                [Effect]
                {
                    [EnchantmentProperty]
                    {
                        IDS = property_sabotage
                        duration = 60
                    }
                }
            }
        }
    }
}
",
        );
        assert_eq!(only.weapons.len(), 1);
        assert_eq!(only.weapons[0].hits[0].does, given);
    }

    #[test]
    fn fighters_are_invulnerable_and_constructable_as_their_templates_say() {
        let plain = "[Thing]\n{\n\tIDS = a\n\t[BodyComponent]\n\thealth = 1\n}\n";
        assert!(read_fighter(plain).flags.is_empty());
        let both = read_fighter(
            "[Thing]
{
    IDS = a
    [BodyComponent]
    health = 1
    [Flags]
    {
        invulnerable = true
    }
    [ConstructionComponent]
}
",
        );
        assert_eq!(
            both.flags,
            [Id::from("invulnerable"), Id::from("constructable")]
        );
    }

    #[test]
    fn names_no_target_type_defines_are_found_in_targets() {
        let gunner = |targets: &str, effect_targets: &str| {
            read_fighter(&format!(
                "[Thing]\n{{\n\tIDS = a\n\t[BodyComponent]\n\thealth = 1\n\
                 \t[PerformerComponent]\n\t{{\n\t\t[Ability]\n\t\t{{\n\
                 \t\t\t[AbilityDefinition]\n\t\t\t{{\n\t\t\t\trange = 5\n\
                 \t\t\t\ttargets = {targets}\n\t\t\t\t[Effect]\n\t\t\t\t{{\n\
                 \t\t\t\t\ttype = MAIN_DAMAGE\n\t\t\t\t\tdamage_type_IDS = ap\n\
                 \t\t\t\t\tamount = 1\n\t\t\t\t\ttargets = {effect_targets}\n\
                 \t\t\t\t}}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n"
            ))
        };
        let fighters = HashMap::from([
            (Id::from("b"), gunner("+enemy -Air", "infantery")),
            (Id::from("a"), gunner("!flying", "null")),
            (Id::from("c"), gunner("enemy", "flying")),
        ]);
        let defined = ["enemy", "air", "invulnerable", "body"].map(Id::from);
        let found: Vec<(&str, &str)> = undefined_types(&fighters, &defined)
            .into_iter()
            .map(|(name, by)| (name.as_str(), by.as_str()))
            .collect();
        assert_eq!(found, [("flying", "a"), ("infantery", "b")]);
    }

    #[test]
    fn fighters_are_targetable_only_where_their_flags_say() {
        let flagged = |flags: &str| {
            let text =
                format!("[Thing]\n{{\n\tIDS = a\n\t[BodyComponent]\n\thealth = 1\n{flags}}}\n");
            read_fighter(&text).targetable
        };
        assert!(!flagged(""));
        assert!(flagged("\t[Flags]\n\ttargetable = true\n"));
        assert!(!flagged("\t[Flags]\n\ttargetable = false\n"));
    }

    #[test]
    fn fighters_build_what_their_templates_list() {
        let engineer = read_fighter(
            "[Thing]
{
    IDS = a
    [BodyComponent]
    health = 1
    [BuilderComponent]
    {
        [BuildActor]
        actor_ids = bunker

        [BuildActor]
        actor_ids = bunker_aa
    }
}
",
        );
        assert_eq!(engineer.builds, [Id::from("bunker"), Id::from("bunker_aa")]);
    }

    #[test]
    fn abilities_that_heal_are_repairs_not_weapons() {
        let engineer = read_fighter(
            "[Thing]
{
    IDS = a
    [BodyComponent]
    health = 1
    [PerformerComponent]
    {
        [Ability]
        {
            animation1 = build1
            [AbilityDefinition]
            {
                range = 1
                recharge_time = 1.5
                targets = +constructable -under_construction +friend
                [Effect]
                {
                    type = HEAL
                    amount = 5
                }
            }
        }
    }
}
",
        );
        assert!(engineer.weapons.is_empty());
        let [repair] = &engineer.repairs[..] else {
            panic!("{:?}", engineer.repairs);
        };
        assert_eq!(
            (repair.range, repair.recharge, repair.amount),
            (1.0, 1.5, 5.0)
        );
        assert_eq!(repair.animation.as_deref(), Some("build1"));
        let ids = |l: &[&str]| l.iter().map(|&t| Id::from(t)).collect::<Vec<_>>();
        assert_eq!(
            repair.targets.required,
            ids(&["constructable", "friend", "body"])
        );
        assert_eq!(
            repair.targets.excluded,
            ids(&["under_construction", "invulnerable"])
        );
    }

    #[test]
    fn what_a_builder_lists_counts_under_its_old_and_new_ids() {
        let renames = HashMap::from([
            (Id::from("old_bunker"), Id::from("bunker")),
            (Id::from("old_gun"), Id::from("gun")),
        ]);
        let ids = [Id::from("bunker"), Id::from("old_gun")];
        let expected = ["bunker", "gun", "old_bunker", "old_gun"].map(Id::from);
        assert_eq!(with_renames(&ids, &renames), expected);
    }

    #[test]
    fn target_types_are_read_file_by_file_in_order() {
        let file = |text: &str| (String::new(), tgi::parse(text));
        let files = [
            file("[TargetType]\n{\n\tIDS = air\n}\n[TargetType]\n{\n\tIDS = mine\n}\n"),
            file("[TargetType]\n{\n\tIDS = friend\n}\n[TargetType]\n{\n\tIDS = air\n}\n"),
        ];
        let types = defined_types(&crate::scoped(&files));
        assert_eq!(types, ["air", "mine", "friend", "air"].map(Id::from));
    }

    #[test]
    fn fighters_take_weapons_from_defenders() {
        let hq = read_fighter(
            "[Thing]\n{\n\tIDS = hq\n\t[BodyComponent]\n\thealth = 3500\n\
             \t[DefenderComponent]\n\t{\n\t\tcontrol_range = 20\n\t\t[Ability]\n\t\t{\n\
             \t\t\tturret_ids = Turret\n\t\t\t[AbilityDefinition]\n\t\t\t{\n\
             \t\t\t\tability_type = attack\n\t\t\t\trange = 20\n\t\t\t\trecharge_time = 2\n\
             \t\t\t\t[Effect]\n\t\t\t\ttype = MAIN_DAMAGE\n\t\t\t\tdamage_type_IDS = pierce\n\
             \t\t\t\tamount = 20\n\t\t\t}\n\t\t}\n\t}\n             \t[PerformerComponent]\n\t{\n\t\t[Turret]\n\t\t{\n\t\t\tturret_ids = Other\n\t\t}\n             \t\t[Turret]\n\t\t{\n\t\t\tturret_ids = Turret\n\t\t\tyaw_rotation_per_sec_degrees = 60\n             \t\t\tyaw_rotation_range_degrees = 70\n\t\t\tyaw_start_degrees = 400\n             \t\t\tcan_reset = false\n\t\t\toffset = 1, -2\n\t\t}\n\t}\n}\n",
        );
        assert_eq!(hq.notice, Some(20.0));
        let gun = &hq.weapons[0];
        assert_eq!((gun.range, gun.recharge), (20.0, 2.0));
        assert!(gun.turret_point.is_some());
        assert_eq!(gun.aimed_by, Some(1));
        let full = std::f32::consts::TAU;
        let other = Turret {
            turn_rate: full,
            sweep: full,
            start: 0.0,
            reset: Some(10.0),
            offset: [0.0; 2],
            node: Some(Id::from("Other")),
        };
        let turret = Turret {
            turn_rate: 60f32.to_radians(),
            sweep: 70f32.to_radians(),
            start: full,
            reset: None,
            offset: [1.0, -2.0],
            node: Some(Id::from("Turret")),
        };
        assert_eq!(hq.turrets, [other, turret]);
    }

    #[test]
    fn a_defenders_negative_control_range_is_a_data_error() {
        let thing: defs::Thing = crate::tests::read(
            "[Thing]\n{\n\tIDS = bunker\n\t[BodyComponent]\n\thealth = 100\n\
             \t[DefenderComponent]\n\t{\n\t\tcontrol_range = -5\n\t}\n}\n",
            "Thing",
        );
        let mut bunker = None;
        let logged = crate::tests::warnings(|| bunker = fighter(&thing, &HashMap::new()));
        assert_eq!(logged, ["bunker: defender control_range -5 is negative"]);
        assert_eq!(bunker.unwrap().notice, Some(0.0));
    }

    #[test]
    fn ability_definitions_are_those_things_use_and_those_on_their_own() {
        let parsed = tgi::parse(
            "[Template Shell]\n{\n\trange = 40\n}\n\
             [Template Unused]\n{\n\trange = 40\n}\n\
             [Thing]\n{\n\tIDS = bunker\n\t[PerformerComponent]\n\t{\n\t\t[Ability]\n\t\t{\n\
             \t\t\t[AbilityDefinition Template=Shell]\n\t\t\t{\n\t\t\t}\n\t\t}\n\
             \t\t[Ability]\n\t\t{\n\t\t\t[AbilityDefinition]\n\t\t\t{\n\t\t\t\tIDS = heal\n\
             \t\t\t}\n\t\t}\n\t}\n}\n\
             [AbilityDefinition]\n{\n\tIDS = airstrike\n}\n",
        );
        let definitions = crate::Definitions::new(&[("units/test.tgi".to_string(), parsed)]);
        let mut found: Vec<_> = ability_definitions(&definitions).into_iter().collect();
        found.sort_by_key(|a| a.as_str().to_lowercase());
        let found: Vec<_> = found.iter().map(Id::as_str).collect();
        assert_eq!(found, ["airstrike", "heal", "Shell"]);
    }

    #[test]
    fn weapons_are_named_by_their_definitions_and_know_whose_they_are() {
        let bunker = read_fighter(
            "[Template Shell]
{
    range = 40
    [Effect]
    {
        type = MAIN_DAMAGE
        damage_type_IDS = pierce
        amount = 10
    }
}
[Thing]
{
    IDS = bunker
    [BodyComponent]
    health = 100
    [DefenderComponent]
    {
        [Ability]
        {
            [AbilityDefinition]
            {
                IDS = gun
                range = 25
                [Effect]
                {
                    type = MAIN_DAMAGE
                    damage_type_IDS = pierce
                    amount = 5
                }
            }
        }
    }
    [PerformerComponent]
    {
        [Ability]
        {
            [AbilityDefinition Template=Shell]
            {
                range = 50
            }
        }
    }
}
",
        );
        let named: Vec<_> = (bunker.weapons.iter())
            .map(|w| {
                let id = w.definition.as_ref().map(Id::as_str);
                (id, w.performed, w.defends, w.range)
            })
            .collect();
        assert_eq!(
            named,
            [
                (Some("Shell"), true, false, 50.0),
                (Some("gun"), false, true, 25.0)
            ]
        );
    }

    #[test]
    fn inline_weapons_that_fire_projectiles_get_ids_made_from_their_things() {
        let mortar = read_fighter(
            "[Template MortarShot]
{
    range = 30
    projectile_ids = mortar01
    [Flags]
    bombard = true
    [Effect]
    {
        type = MAIN_DAMAGE
        damage_type_IDS = blast
        amount = 10
    }
}
[Template Grenade]
{
    range = 10
    projectile_ids = grenade01
    [Effect]
    {
        type = MAIN_DAMAGE
        damage_type_IDS = blast
        amount = 5
    }
}
[Thing]
{
    IDS = gbr_mortar
    [BodyComponent]
    health = 100
    [PerformerComponent]
    {
        [Ability]
        {
            [AbilityDefinition Template=MortarShot]
            {
            }
        }
        [Ability]
        {
            [AbilityDefinition Template=Grenade]
            {
            }
        }
        [Ability]
        {
            [AbilityDefinition Template=Grenade]
            {
                IDS = thrown
            }
        }
        [Ability]
        {
            [AbilityDefinition]
            {
                range = 1
                [Effect]
                {
                    type = MAIN_DAMAGE
                    damage_type_IDS = pierce
                    amount = 5
                }
            }
        }
    }
}
",
        );
        let ids: Vec<_> = (mortar.weapons.iter())
            .map(|w| w.id.as_ref().map(Id::as_str))
            .collect();
        assert_eq!(
            ids,
            [
                Some("gbr_mortar_bombard"),
                Some("gbr_mortar_ranged"),
                Some("thrown"),
                None
            ]
        );
    }

    #[test]
    fn weapons_take_how_their_user_chooses_them_from_their_abilities() {
        let man = read_fighter(
            "[Template Ability]\n{\n\tpriority = 0\n\tmove_bonus = 0\n\tuse_bonus = 0\n}\n\
             [Template Gun inherit=Ability]\n{\n\tpriority = 1\n\twait_weight = 0\n\
             \tmove_bonus = 3\n\tuse_bonus = 50\n}\n\
             [Thing]\n{\n\tIDS = banzai\n\t[BodyComponent]\n\thealth = 100\n\
             \t[CharacterComponent]\n\t{\n\t\t[Animation]\n\t\t{\n\t\t\tids = charge\n\
             \t\t\tlength = 0.75\n\t\t}\n\t}\n\
             \t[PerformerComponent]\n\t{\n\t\tcheck_damage_resistance = true\n\t\tuse_bonus = 2\n\
             \t\t[Ability Template=Gun]\n\t\t{\n\t\t\tanimation1 = charge\n\t\t\treload_time = 0.5\n\
             \t\t\tidle_animation = idlecharge\n\
             \t\t\tuse_bonus = 110\n\t\t\trequired_properties = tech_napalm, veteran\n\
             \t\t\trequired_experience_min = 1\n\t\t\trequired_experience_max = -1\n\
             \t\t\t[AbilityDefinition]\n\t\t\t{\n\t\t\t\trange = 0.5\n\
             \t\t\t\t[Effect]\n\t\t\t\ttype = MAIN_DAMAGE\n\t\t\t\tdamage_type_IDS = armor_piercing\n\
             \t\t\t\tamount = 200\n\t\t\t}\n\t\t}\n\t}\n}\n",
        );
        assert!(man.check_resistance);
        assert_eq!(man.bonus.use_now, 2.0);
        let choice = &man.weapons[0].choice;
        assert_eq!(choice.priority, 1.0);
        let weight = &choice.weight;
        assert_eq!(
            [weight.move_into_range, weight.use_now, weight.wait],
            [1.0, 1.0, 0.0]
        );
        let bonus = &choice.bonus;
        assert_eq!(
            [bonus.move_into_range, bonus.use_now, bonus.wait],
            [3.0, 110.0, 0.0]
        );
        assert_eq!(
            choice.requires,
            [Id::from("tech_napalm"), Id::from("veteran")]
        );
        assert_eq!(choice.levels, [Some(1), None]);
        assert_eq!(choice.lasts, 1.25);
        let idle = man.weapons[0].idle_animation.as_deref();
        assert_eq!(idle, Some("idlecharge"));
        // It can't recharge before a use is over.
        assert_eq!(man.weapons[0].recharge, 1.25);
    }

    #[test]
    fn fighters_take_resistance_and_flags_from_properties() {
        let text = "[Template Property]\n{\n\t[list Modifier]\n}\n\
             [Template Resist]\n{\n\ttype = RESIST_DAMAGE\n}\n\
             [Template Gunfire]\n{\n\ttype = MAIN_DAMAGE\n\tdamage_type_IDS = gunfire\n}\n\
             [Property Template=Property]\n{\n\tIDS = vehicle\n\tenabled_target_flags = vehicle\n\
             \t[Modifier Template=Resist]\n\tdamage_type = gunfire\n\tamount = 0.4\n}\n\
             [Property Template=Property]\n{\n\tIDS = tank\n\tenabled_target_flags = tank, vehicle\n\
             \t[Modifier Template=Resist]\n\tdamage_type = gunfire\n\tamount = 0.2\n}\n\
             [Thing]\n{\n\tIDS = tank\n\t[BodyComponent]\n\thealth = 400\n\tdefense = 6\n\
             \t[PropertiesComponent]\n\t{\n\t\t[Property]\n\t\tproperty_IDS = vehicle\n\
             \t\t[Property]\n\t\tproperty_IDS = tank\n\t}\n\
             \t[PerformerComponent]\n\t{\n\t\t[Ability]\n\t\t{\n\t\t\tanimation1 = attack1\n\
             \t\t\tturret_ids = turret\n\t\t\t[AbilityDefinition]\n\t\t\t{\n\t\t\t\tability_type = attack\n\t\t\t\trange = 12\n\
             \t\t\t\trecharge_time = 3\n\t\t\t\ttargets = +enemy, -air\n\
             \t\t\t\t[Effect Template=Gunfire]\n\t\t\t\tamount = 12\n\t\t\t}\n\t\t}\n\t}\n}\n";
        let properties = (crate::tests::read_all::<defs::Property>(text, "Property").into_iter())
            .filter_map(|p| Some((p.ids.clone()?, p)))
            .collect();
        let thing: defs::Thing = crate::tests::read(text, "Thing");
        let tank = fighter(&thing, &properties).unwrap();
        assert_eq!((tank.health, tank.defense), (400.0, 6.0));
        assert!((tank.resists[&Id::from("gunfire")] - 0.6).abs() < 1e-6);
        assert_eq!(tank.flags, [Id::from("vehicle"), Id::from("tank")]);
        let gun = &tank.weapons[0];
        assert_eq!((gun.range, gun.recharge), (12.0, 3.0));
        assert_eq!(gun.animation.as_deref(), Some("attack1"));
        assert!(gun.turret_point.is_some());
        assert_eq!(
            gun.hits,
            [WeaponHit::main(Damage {
                kind: Id::from("gunfire"),
                amount: 12.0
            })]
        );
        let (enemy, body) = (Id::from("enemy"), Id::from("body"));
        assert!(gun.targets.allow([&enemy, &body].into_iter()));
        assert!(
            !gun.targets
                .allow([&enemy, &body, &Id::from("AIR")].into_iter())
        );
        assert!(!gun.targets.allow(tank.flags.iter()));
    }
}
