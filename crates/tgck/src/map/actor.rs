//! Actors: the things made of components, such as units, buildings, herds and
//! kingdoms. Their layout is the `actor` type in [`rmp.ksy`].
//!
//! Components with a [`Component`] variant of their own decode into types;
//! the others are read to their end and kept as bytes ([`Component::Framed`]).
//!
//! [`rmp.ksy`]: ../../../../docs/formats/rmp.ksy

use super::flight::{Aircraft, AircraftMind, Transport};
use super::mind::Mind;
use super::organization::{ElementState, Organization};
use super::players::Ability;
use crate::{Cursor, Error, Field, Result, Writer, record};

/// The `actor` of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Actor {
    pub version: u32,
    /// The owning [`Kingdom`](super::Kingdom)'s [`Head::id`](super::Head::id).
    pub kingdom: u32,
    pub states: u64,
    /// A bit per entry of [`COMPONENTS`].
    pub template_components: u32,
    pub components: u32,
    pub state: State,
}

impl Actor {
    /// The [`Actor::states`] bit of `unloading`, held by a building or
    /// boat while what it put out is still walking to its place.
    pub const UNLOADING: u64 = 1 << 38;
    /// The [`Actor::states`] bit of `disabled`.
    pub const DISABLED: u64 = 1 << 39;
}

/// An actor's components' state and its trailer.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Decoded {
        /// In record order.
        components: Vec<Component>,
        trailer: Box<Trailer>,
    },
    /// The state and trailer as bytes, where `Actor::parse_whole` can't
    /// decode them.
    Raw(Vec<u8>),
}

/// One component's state.
#[derive(Debug, Clone, PartialEq)]
pub enum Component {
    Construction(Construction),
    Body(Body),
    Projectile(Projectile),
    Mover(Mover),
    Properties(Properties),
    Organization(Organization),
    Element(ElementState),
    City(City),
    Supply(Supply),
    Experience(Experience),
    Hq(Hq),
    Aircraft(Aircraft),
    Transport(Box<Transport>),
    Denizen(Denizen),
    Mind(Box<Mind>),
    /// Not decoded, but read to its exact end.
    Framed {
        /// Its bit in [`COMPONENTS`].
        bit: u32,
        data: Vec<u8>,
    },
}

/// Declares [`COMPONENTS`] and a constant for each component's bit, so
/// that a bit is never written by hand.
macro_rules! components {
    ($($bit:ident = $name:literal,)*) => {
        /// Actor component names by their bit in [`Actor::components`], as
        /// the templates' `[...Component]` sections name them less the
        /// suffix.
        pub const COMPONENTS: [&str; Bit::COUNT] = [$($name,)*];

        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Bit {
            $($bit,)*
        }

        impl Bit {
            const COUNT: usize = [$(Bit::$bit,)*].len();
        }

        $(
            // Every component has a bit, whether or not this crate reads it.
            #[allow(dead_code)]
            const $bit: u32 = Bit::$bit as u32;
        )*
    };
}

components! {
    BODY = "Body",
    PROJECTILE = "Projectile",
    CHARACTER = "Character",
    MOVER = "Mover",
    MIND = "Mind",
    PERFORMER = "Performer",
    PROPERTIES = "Properties",
    ORGANIZATION = "Organization",
    ELEMENT = "Element",
    ECONOMY = "Economy",
    DENIZEN = "Denizen",
    SUPPLY = "Supply",
    WALL = "Wall",
    STRUCTURE = "Structure",
    SETTLEMENT = "Settlement",
    CONSTRUCTION = "Construction",
    RECRUIT = "Recruit",
    EXPERIENCE = "Experience",
    BUILDER = "Builder",
    MOBILE_DEPLOYMENT = "MobileDeployment",
    DEFENDER = "Defender",
    RESEARCH = "Research",
    DETECTION = "Detection",
    AIRCRAFT = "Aircraft",
    TRANSPORT = "Transport",
    LAIR = "Lair",
    FLARE = "Flare",
    META_GAME = "MetaGame",
    PORTAL = "Portal",
    CITY = "City",
    HQ = "HQ",
}

/// Declares the components whose state decodes, by bit and [`Component`]
/// variant, so that reading, writing and [`DECODED`] can't disagree.
macro_rules! decoded {
    ($($bit:ident => $variant:ident,)*) => {
        /// The components whose state is decoded, not kept as its bytes.
        const DECODED: [u32; [$($bit,)*].len()] = [$($bit,)*];

        impl Component {
            /// Reads the state of the component with bit `bit`; None if it
            /// isn't decoded.
            fn decode(
                cur: &mut Cursor,
                bit: u32,
                depth: u32,
            ) -> Option<Result<Component>> {
                Some(match bit {
                    $($bit => Decode::decode(cur, depth).map(Component::$variant),)*
                    _ => return None,
                })
            }

            /// Its bit in [`COMPONENTS`].
            pub fn bit(&self) -> u32 {
                match self {
                    $(Component::$variant(_) => $bit,)*
                    Component::Mind(_) => MIND,
                    Component::Framed { bit, .. } => *bit,
                }
            }

            fn write(&self, w: &mut Writer) -> Result<()> {
                match self {
                    $(Component::$variant(c) => c.encode(w),)*
                    Component::Mind(m) => m.write(w),
                    Component::Framed { data, .. } => {
                        w.bytes(data);
                        Ok(())
                    }
                }
            }

            /// Its place among the world's updatable objects, if it has one.
            fn updatable(&self) -> Option<Updatable> {
                match self {
                    $(Component::$variant(c) => Decode::updatable(c),)*
                    Component::Mind(m) => m.updatable(),
                    Component::Framed { bit, data } => framed_updatable(*bit, data),
                }
            }
        }
    };
}

decoded! {
    CONSTRUCTION => Construction,
    BODY => Body,
    PROJECTILE => Projectile,
    MOVER => Mover,
    PROPERTIES => Properties,
    ORGANIZATION => Organization,
    ELEMENT => Element,
    CITY => City,
    SUPPLY => Supply,
    EXPERIENCE => Experience,
    HQ => Hq,
    AIRCRAFT => Aircraft,
    TRANSPORT => Transport,
    DENIZEN => Denizen,
}

/// A component's state that decodes into a type of its own.
trait Decode: Sized {
    fn decode(cur: &mut Cursor, depth: u32) -> Result<Self>;
    fn encode(&self, w: &mut Writer) -> Result<()>;
    fn updatable(&self) -> Option<Updatable>;
}

/// Implements [`Decode`] for states read without the world version or
/// depth, given how to find each one's updatable.
macro_rules! decode_plain {
    ($($ty:ty: |$s:ident| $updatable:expr;)*) => {$(
        impl Decode for $ty {
            fn decode(cur: &mut Cursor, _: u32) -> Result<Self> {
                <$ty>::parse(cur)
            }
            fn encode(&self, w: &mut Writer) -> Result<()> {
                self.write(w)
            }
            fn updatable(&self) -> Option<Updatable> {
                let $s = self;
                $updatable
            }
        }
    )*};
}

decode_plain! {
    Construction: |c| Some(c.updatable);
    Body: |b| b.updatable;
    Mover: |m| Some(m.updatable);
    Properties: |p| Some(p.updatable);
    City: |c| Some(c.updatable);
    Supply: |s| s.updatable;
    Experience: |_e| None;
    Hq: |h| Some(h.updatable);
    Projectile: |p| Some(p.updatable);
    Aircraft: |a| Some(a.updatable);
    Denizen: |d| Some(d.updatable);
}

impl Decode for Box<Transport> {
    fn decode(cur: &mut Cursor, _: u32) -> Result<Self> {
        Transport::parse(cur).map(Box::new)
    }
    fn encode(&self, w: &mut Writer) -> Result<()> {
        self.write(w)
    }
    fn updatable(&self) -> Option<Updatable> {
        None
    }
}

impl Decode for Organization {
    fn decode(cur: &mut Cursor, depth: u32) -> Result<Self> {
        Organization::parse_nested(cur, depth)
    }
    fn encode(&self, w: &mut Writer) -> Result<()> {
        self.write(w)
    }
    fn updatable(&self) -> Option<Updatable> {
        Some(self.updatable)
    }
}

impl Decode for ElementState {
    fn decode(cur: &mut Cursor, _: u32) -> Result<Self> {
        ElementState::parse(cur)
    }
    fn encode(&self, w: &mut Writer) -> Result<()> {
        self.write(w)
    }
    fn updatable(&self) -> Option<Updatable> {
        self.updatable
    }
}

record! {
    /// An `updatable` of `rmp.ksy`.
    #[derive(Copy, Default)]
    Updatable(v) {
        @version("updatable", 0..=1),
        id: i32,
    }
}

/// The Construction component, the `construction` of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Construction {
    pub updatable: Updatable,
    pub version: u32,
    pub progress: Vec<f32>,
    pub upgrade: Option<Upgrade>,
    pub old_upgrade: Option<[u32; 2]>,
}

/// A [`Construction`]'s `upgrade_progress` and `upgrade_template`.
#[derive(Debug, Clone, PartialEq)]
pub struct Upgrade {
    pub progress: Vec<f32>,
    pub template: String,
}

record! {
    /// The Body component, the `body` of `rmp.ksy`.
    Body(v) {
        @version("body", 0..=4),
        updatable: Updatable where v >= 2,
        death_time: f32 where v >= 1,
        health: f32,
        sink_time: f32 where v >= 3,
        last_damage_time: f32 where v >= 4,
    }
}

record! {
    /// The Mover component, the `mover` of `rmp.ksy`.
    Mover(v) {
        updatable: Updatable,
        @version("mover", 0..=8),
        destination: [f32; 3],
        speed: f32,
        target_speed: f32,
        max_speed: f32 where v >= 8,
        old: [f32; 3] where v < 4,
        follow: u32,
        follow_distance: f32,
        old_flag: u8 where (1..7).contains(&v),
        turn_instantly: u8 where v >= 2,
        target_facing: [f32; 3] where v >= 3,
        speed_scale: f32 where v >= 3,
        /// `falling`, then `fall_drag`.
        falling: (u8, f32) where v >= 5,
        fall: MoverFall where v >= 6,
    }
}

record! {
    /// A [`Mover`]'s fields from `fall_turns` to `landing_offset`.
    #[derive(Default)]
    MoverFall {
        turns: u8,
        direction: [f32; 3],
        has_landing: u8,
        landing: [f32; 3],
        landing_offset: [f32; 3],
    }
}

/// The City component, the `city` of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct City {
    pub updatable: Updatable,
    pub version: u32,
    pub buildings: Option<Vec<u32>>,
}

record! {
    /// The Supply component, the `supply` of `rmp.ksy`.
    Supply(v) {
        @version("supply", 0..=2),
        updatable: Updatable where v >= 1,
        stockpile: f32 where v >= 2,
        organization: u32 where v >= 2,
    }
}

record! {
    /// The Denizen component, the `denizen` of `rmp.ksy`: what a building or
    /// carrier keeps for the things it houses, such as its planes.
    Denizen(v) {
        updatable: Updatable,
        @version("denizen", 0..=4),
        sallied: bool where v >= 1,
        escort: bool where v >= 2,
        /// From version 3, a place for each thing it houses.
        inventory: Vec<DenizenItem> where v >= 3,
        /// The game time its runway last launched a plane.
        last_takeoff: f32 where v >= 4,
        /// From version 3, the thing ids of the planes waiting for its runway,
        /// in turn, and the ids of its sorties under way.
        waiting: Vec<u32> where v >= 3,
        sorties: Vec<u32> where v >= 3,
    }
}

record! {
    /// A place in a [`Denizen`]'s inventory.
    #[derive(Copy, Default)]
    DenizenItem {
        /// Its thing's id while it's out; 0 while it's in.
        outside: u32,
        /// Its health as a share of its most.
        health: f32,
    }
}

/// The Experience component, the `experience` of `rmp.ksy`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Experience {
    pub experience: f32,
}

record! {
    /// The Projectile component, the `projectile` of `rmp.ksy`: a shell, bomb
    /// or grenade in flight.
    Projectile(v) {
        updatable: Updatable,
        @version("projectile", 1..=4),
        /// The thing ids of what fired it and what it's aimed at, 0 for a
        /// spot on the ground.
        shooter: u32,
        target: u32,
        /// Where it left the weapon and where it will come down.
        start: [f32; 3],
        end: [f32; 3],
        /// The id of the ability that fired it.
        ability: String,
        damage: f32 where v >= 2,
        /// Seconds of its flight left, and its whole flight's.
        time_left: f32,
        flight_time: f32,
        /// The game time it was fired.
        fired_at: f32,
        old: u8 where v == 3,
        reason: u32 where v >= 4,
    }
}

/// The HQ component, the `hq` of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Hq {
    pub updatable: Updatable,
    pub version: u32,
    pub badge: i32,
    pub old: Option<Vec<u32>>,
    pub attachments: Option<Vec<Option<HqAttachment>>>,
}

/// An `hq_attachment` of `rmp.ksy` that's present.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HqAttachment {
    /// A version 2 record's, which says nothing of what's attached.
    Old([u8; 5]),
    Attached {
        kind: u32,
        organization: u32,
        queue_entry: i32,
    },
}

/// The Properties component, the `properties` of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Properties {
    pub updatable: Updatable,
    pub version: u32,
    /// `None` where the record holds a class of -1.
    pub properties: Vec<Option<Property>>,
}

/// A `property` of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    pub class: u32,
    pub version: u32,
    pub gained_at: f32,
    pub source: Option<u32>,
    pub id: String,
    pub duplicate: Option<u8>,
    pub from_actor: Option<u32>,
    /// Also `None` unless `class` is 1.
    pub extra: Option<u32>,
}

record! {
    /// An `actor_trailer` of `rmp.ksy`. `saved_group` and `group` are
    /// `Some(None)` where the version has them but their flag is clear.
    Trailer(v) {
        main_component: i32,
        required_object: u32 where v >= 2,
        old_stance: u32 where (3..12).contains(&v),
        saved_group: Option<String> where v >= 4,
        group: Option<u32> where v >= 5,
        map_string: String where v >= 6,
        /// In a saved game, the text `map_string` stood for.
        map_text: Option<String> = (
            |cur| cur.shown(map_string.as_deref().unwrap_or_default()),
            |w, text| w.shown(map_string.as_deref().unwrap_or_default(), text.as_deref()),
        ),
        /// `towing`, then `towed_by`.
        towing: [u32; 2] where v >= 8,
        number: u32 where v >= 10,
        lists: TrailerLists where v >= 11,
        num_deploying: u32 where v >= 13,
    }
}

record! {
    /// A [`Trailer`]'s fields from `engaged_by` to `recent_attacks`.
    #[derive(Default)]
    TrailerLists {
        /// `engaged_by`, `approached_by` and `attacked_by`.
        lists: [Vec<u32>; 3],
        /// Each `recent_attack`, its times as `f32` bits.
        recent_attacks: Vec<[u32; 3]>,
    }
}

impl Actor {
    /// The first version that writes the states in 64 bits; earlier ones
    /// aren't decoded.
    const MIN_VERSION: u32 = 9;
    /// The newest version the game reads.
    const MAX_VERSION: u32 = 14;

    /// Reads an actor whose end is known: its state is kept raw when it
    /// doesn't decode to exactly that end.
    pub(super) fn parse_whole(cur: &mut Cursor) -> Result<Self> {
        let mut actor = Actor::parse_header(cur)?;
        let start = cur.pos();
        let decoded = actor.parse_state(cur, 0);
        actor.state = match decoded {
            Ok(state) if cur.at_end() => state,
            _ => {
                cur.seek(start);
                State::Raw(cur.rest().to_vec())
            }
        };
        Ok(actor)
    }

    /// Reads an actor in a stream, which only a fully decoded state allows.
    pub(super) fn parse(cur: &mut Cursor) -> Result<Self> {
        Actor::parse_nested(cur, 0)
    }

    /// As [`Actor::parse`], for an actor `depth` organizations down.
    pub(super) fn parse_nested(cur: &mut Cursor, depth: u32) -> Result<Self> {
        let mut actor = Actor::parse_header(cur)?;
        actor.state = actor.parse_state(cur, depth)?;
        Ok(actor)
    }

    fn parse_header(cur: &mut Cursor) -> Result<Self> {
        let versions = Actor::MIN_VERSION..=Actor::MAX_VERSION;
        let version = cur.version("actor", versions)?;
        Ok(Actor {
            version,
            kingdom: cur.u32()?,
            states: cur.u64()?,
            template_components: cur.u32()?,
            components: cur.u32()?,
            state: State::Raw(Vec::new()),
        })
    }

    fn parse_state(&self, cur: &mut Cursor, depth: u32) -> Result<State> {
        // A component bit no class has would leave its record unread.
        if (self.components | self.template_components) >> COMPONENTS.len() != 0 {
            return Err(Error::Corrupt(format!(
                "actor components {:#x} of {:#x}",
                self.components, self.template_components
            )));
        }
        let components = record_order(self.components)
            .map(|bit| self.parse_component(cur, bit, depth))
            .collect::<Result<_>>()?;
        Ok(State::Decoded {
            components,
            trailer: Box::new(Trailer::parse(cur, self.version)?),
        })
    }

    /// Its Mind, read as whose its template's components say it is; none
    /// for one of no known class.
    fn parse_mind(&self, cur: &mut Cursor) -> Option<Result<Mind>> {
        let has = |bit: u32| self.template_components >> bit & 1 != 0;
        Some(match () {
            _ if has(ORGANIZATION) => Mind::parse(cur, true),
            _ if has(AIRCRAFT) => AircraftMind::parse(cur).map(Mind::Aircraft),
            _ if has(ELEMENT) => Mind::parse(cur, false),
            _ => return None,
        })
    }

    fn parse_component(&self, cur: &mut Cursor, bit: u32, depth: u32) -> Result<Component> {
        if let Some(component) = Component::decode(cur, bit, depth) {
            return component;
        }
        if bit == MIND
            && let Some(mind) = self.parse_mind(cur)
        {
            return mind.map(|m| Component::Mind(Box::new(m)));
        }
        let start = cur.pos();
        skip_component(cur, bit)?;
        Ok(Component::Framed {
            bit,
            data: cur.since(start).to_vec(),
        })
    }

    pub(super) fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(self.version);
        w.u32(self.kingdom);
        w.u64(self.states);
        w.u32(self.template_components);
        w.u32(self.components);
        match &self.state {
            State::Decoded {
                components,
                trailer,
            } => {
                // What reading refuses or would read as something else.
                let unknown = (self.components | self.template_components) >> COMPONENTS.len();
                let miscast = components
                    .iter()
                    .any(|c| matches!(c, Component::Framed { bit, .. } if DECODED.contains(bit)));
                let bits = components.iter().map(Component::bit);
                if unknown != 0 || miscast || !bits.eq(record_order(self.components)) {
                    return Err(Error::Unwritable(format!(
                        "actor's components aren't those of its bits {:#x}, in record order",
                        self.components
                    )));
                }
                for component in components {
                    component.write(w)?;
                }
                trailer.write(w, self.version)
            }
            State::Raw(raw) => {
                w.bytes(raw);
                Ok(())
            }
        }
    }

    /// The names of the components the record holds.
    pub fn component_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        COMPONENTS
            .iter()
            .enumerate()
            .filter(|&(bit, _)| self.components >> bit & 1 != 0)
            .map(|(_, &name)| name)
    }

    pub fn has(&self, component: &str) -> bool {
        COMPONENTS
            .iter()
            .position(|&c| c == component)
            .is_some_and(|bit| self.components >> bit & 1 != 0)
    }

    /// The decoded components, if the state is.
    pub fn decoded(&self) -> Option<&[Component]> {
        match &self.state {
            State::Decoded { components, .. } => Some(components),
            State::Raw(_) => None,
        }
    }
}

/// The components' bits in the order their state is recorded.
fn record_order(components: u32) -> impl Iterator<Item = u32> {
    let has = move |bit: u32| components >> bit & 1 != 0;
    let middle = (0..COMPONENTS.len() as u32).filter(|&b| b != CONSTRUCTION && b != MIND);
    [CONSTRUCTION]
        .into_iter()
        .chain(middle)
        .chain([MIND])
        .filter(move |&b| has(b))
}

/// A `u32` count, then that many items of `size` bytes.
fn skip_items(cur: &mut Cursor, size: usize) -> Result<()> {
    let n = cur.u32()?;
    let len = (n as usize)
        .checked_mul(size)
        .ok_or_else(|| Error::Corrupt(format!("{n} items")))?;
    cur.bytes(len).map(drop)
}

impl Experience {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        cur.expect("experience version", 0)?;
        Ok(Experience {
            experience: cur.f32()?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(0);
        w.f32(self.experience);
        Ok(())
    }
}

impl Hq {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        let updatable = Updatable::parse(cur)?;
        let version = cur.version("hq", 0..=3)?;
        Ok(Hq {
            updatable,
            version,
            badge: cur.i32()?,
            old: cur.optional(version == 1, Cursor::u32s)?,
            // Version 0 records end here in every map, though the game's
            // loader reads on as for version 2.
            attachments: cur.optional(version >= 2, |cur| {
                cur.slots("hq attachment", |cur, _| HqAttachment::parse(cur, version))
            })?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        let v = self.version;
        self.updatable.write(w)?;
        w.u32(v);
        w.i32(self.badge);
        w.optional(v == 1, "hq's old list", self.old.as_deref(), |w, old| {
            w.u32s("hq's old list", old)
        })?;
        let attachments = self.attachments.as_deref();
        w.optional(v >= 2, "hq's attachments", attachments, |w, slots| {
            w.slots("hq attachments", slots, |w, a, _| a.write(w, v))
        })
    }
}

impl HqAttachment {
    fn parse(cur: &mut Cursor, version: u32) -> Result<Self> {
        Ok(if version < 3 {
            HqAttachment::Old(cur.bytes(5)?.try_into().unwrap())
        } else {
            HqAttachment::Attached {
                kind: cur.u32()?,
                organization: cur.u32()?,
                queue_entry: cur.i32()?,
            }
        })
    }

    fn write(&self, w: &mut Writer, version: u32) -> Result<()> {
        match (self, version < 3) {
            (HqAttachment::Old(old), true) => w.bytes(old),
            (
                &HqAttachment::Attached {
                    kind,
                    organization,
                    queue_entry,
                },
                false,
            ) => {
                w.u32(kind);
                w.u32(organization);
                w.i32(queue_entry);
            }
            _ => {
                return Err(Error::Unwritable(format!(
                    "hq attachment {self:?} in a version {version} record"
                )));
            }
        }
        Ok(())
    }
}

impl Construction {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        let updatable = Updatable::parse(cur)?;
        let version = cur.version("construction", 0..=1)?;
        let progress = cur.list(Cursor::f32)?;
        let (upgrade, old_upgrade) = if version >= 1 {
            let progress = cur.list(Cursor::f32)?;
            let template = cur.string()?;
            (Some(Upgrade { progress, template }), None)
        } else {
            (None, Some([cur.u32()?, cur.u32()?]))
        };
        Ok(Construction {
            updatable,
            version,
            progress,
            upgrade,
            old_upgrade,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        self.updatable.write(w)?;
        w.u32(self.version);
        w.f32_list("construction progress", &self.progress)?;
        let new = self.version >= 1;
        w.optional(
            new,
            "construction's upgrade",
            self.upgrade.as_ref(),
            |w, u| {
                w.f32_list("upgrade progress", &u.progress)?;
                w.string(&u.template)
            },
        )?;
        w.optional(
            !new,
            "construction's old upgrade",
            self.old_upgrade,
            |w, old| old.iter().for_each(|&v| w.u32(v)),
        )
    }
}

impl City {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        let updatable = Updatable::parse(cur)?;
        let version = cur.version("city", 0..=1)?;
        Ok(City {
            updatable,
            version,
            buildings: cur.optional(version >= 1, Cursor::u32s)?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        self.updatable.write(w)?;
        w.u32(self.version);
        let buildings = self.buildings.as_deref();
        w.optional(self.version >= 1, "city's buildings", buildings, |w, v| {
            w.u32s("buildings", v)
        })
    }
}

impl Properties {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        let updatable = Updatable::parse(cur)?;
        let version = cur.version("properties", 0..=1)?;
        let properties = cur.list(|cur| match cur.u32()? {
            u32::MAX => Ok(None),
            class => Property::parse(cur, class).map(Some),
        })?;
        Ok(Properties {
            updatable,
            version,
            properties,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        self.updatable.write(w)?;
        w.u32(self.version);
        w.list("properties", &self.properties, |w, property| {
            match property {
                Some(p) => p.write(w)?,
                None => w.u32(u32::MAX),
            }
            Ok(())
        })?;
        Ok(())
    }
}

impl Property {
    /// Reads a property after its class.
    pub(super) fn parse(cur: &mut Cursor, class: u32) -> Result<Self> {
        if class > 1 {
            return Err(Error::Corrupt(format!("property class {class}")));
        }
        let version = cur.version("property", 0..=3)?;
        Ok(Property {
            class,
            version,
            gained_at: cur.f32()?,
            source: cur.optional(version >= 1, Cursor::u32)?,
            id: cur.string()?,
            duplicate: cur.optional(version >= 2, Cursor::u8)?,
            from_actor: cur.optional(version >= 2, Cursor::u32)?,
            extra: cur.optional(class == 1 && version >= 3, |cur| {
                cur.expect("property extra version", 0)?;
                cur.u32()
            })?,
        })
    }

    /// Writes the property, class first.
    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(self.class);
        self.write_body(w)
    }

    /// Writes the property after its class.
    pub(super) fn write_body(&self, w: &mut Writer) -> Result<()> {
        if self.class > 1 {
            return Err(Error::Unwritable(format!("property class {}", self.class)));
        }
        let v = self.version;
        w.u32(v);
        w.f32(self.gained_at);
        w.optional(v >= 1, "property's source", self.source, Writer::u32)?;
        w.string(&self.id)?;
        w.optional(
            v >= 2,
            "property's duplicate flag",
            self.duplicate,
            Writer::u8,
        )?;
        w.optional(v >= 2, "property's actor", self.from_actor, Writer::u32)?;
        let extra = self.class == 1 && v >= 3;
        w.optional(extra, "property's extra value", self.extra, |w, e| {
            w.u32(0);
            w.u32(e);
        })
    }
}

/// Reads past the state of a component not decoded into a type, to find
/// where it ends.
fn skip_component(cur: &mut Cursor, bit: u32) -> Result<()> {
    match bit {
        CHARACTER => skip_character(cur),
        MIND => Err(Error::Corrupt("mind of no known class".into())),
        PERFORMER => skip_performer(cur),
        ECONOMY | BUILDER | DETECTION | PORTAL => {
            Updatable::parse(cur)?;
            cur.expect("component version", 0).map(drop)
        }
        STRUCTURE => skip_structure(cur),
        RECRUIT => skip_recruit(cur),
        MOBILE_DEPLOYMENT => skip_mobile_deployment(cur),
        DEFENDER => skip_defender(cur),
        RESEARCH => {
            Updatable::parse(cur)?;
            cur.expect("research version", 0)?;
            skip_strings(cur)
        }
        LAIR => {
            Updatable::parse(cur)?;
            cur.expect("lair version", 0)?;
            cur.u32s()?;
            cur.bytes(8).map(drop)
        }
        _ => Err(Error::Corrupt(format!(
            "{} component isn't decoded",
            COMPONENTS[bit as usize]
        ))),
    }
}

/// The updatable a component kept as bytes holds, as [`skip_component`] reads it.
fn framed_updatable(bit: u32, data: &[u8]) -> Option<Updatable> {
    let mut cur = Cursor::new(data);
    let versioned = |cur: &mut Cursor, from: u32| {
        let v = cur.u32().ok()?;
        (v >= from).then(|| Updatable::parse(cur).ok()).flatten()
    };
    match bit {
        STRUCTURE => versioned(&mut cur, 6),
        _ => Updatable::parse(&mut cur).ok(),
    }
}

fn skip_strings(cur: &mut Cursor) -> Result<()> {
    cur.strings().map(drop)
}

fn skip_layout(cur: &mut Cursor) -> Result<()> {
    super::flight::Layout::parse(cur).map(drop)
}

fn skip_character(cur: &mut Cursor) -> Result<()> {
    Updatable::parse(cur)?;
    let v = cur.version("character", 0..=2)?;
    cur.u32()?;
    if v < 1 {
        cur.u32()?;
    }
    // The animation type and index, then its player's state.
    cur.bytes(8)?;
    cur.expect("animation version", 0)?;
    cur.bytes(13)?;
    if v >= 2 {
        cur.u32()?;
    }
    Ok(())
}

fn skip_performer(cur: &mut Cursor) -> Result<()> {
    Updatable::parse(cur)?;
    let v = cur.version("performer", 4..=9)?;
    cur.bytes(24)?;
    if v < 5 {
        cur.u32s()?;
    }
    if v >= 3 {
        cur.bytes(8)?;
    }
    if v >= 1 {
        for _ in 0..cur.u32()? {
            cur.bytes(8)?;
            let more = [(7, 4), (8, 9), (9, 4)];
            for (from, size) in more {
                if v >= from {
                    cur.bytes(size)?;
                }
            }
        }
        cur.u32()?;
    }
    if v >= 6 {
        cur.u32()?;
    }
    if v >= 5 {
        cur.list(Ability::parse)?;
    }
    if v >= 7 {
        cur.u8()?;
    }
    Ok(())
}

fn skip_structure(cur: &mut Cursor) -> Result<()> {
    let v = cur.version("structure", 0..=13)?;
    if v >= 6 {
        Updatable::parse(cur)?;
    }
    cur.u32()?;
    if v < 1 {
        skip_strings(cur)?;
    }
    if v >= 2 {
        for _ in 0..cur.u32()? {
            skip_queued(cur, v)?;
        }
        cur.bytes(8)?;
        for from in [11, 12, 7] {
            if v >= from {
                cur.u32()?;
            }
        }
    }
    Ok(())
}

/// An item in a building's queue, laid out by the building's version `v`.
fn skip_queued(cur: &mut Cursor, v: u32) -> Result<()> {
    if v >= 13 {
        cur.u32()?;
    }
    match cur.u32()? {
        kind @ (0 | 2) => {
            skip_recruit_entry(cur)?;
            if kind == 2 {
                cur.bytes(8)?;
            }
        }
        1 => drop(cur.string()?),
        kind => return Err(Error::Corrupt(format!("queued item of kind {kind}"))),
    }
    if v >= 4 {
        // What it cost and the upkeep it will cost.
        skip_resource_amounts(cur)?;
        skip_resource_amounts(cur)?;
    }
    if v >= 8 {
        skip_resource_amounts(cur)?;
    }
    if v == 9 {
        cur.u32()?;
    }
    Ok(())
}

fn skip_recruit_entry(cur: &mut Cursor) -> Result<()> {
    cur.string()?;
    if cur.u8()? != 0 {
        skip_layout(cur)?;
    }
    Ok(())
}

fn skip_recruit(cur: &mut Cursor) -> Result<()> {
    Updatable::parse(cur)?;
    let v = cur.version("recruit", 0..=3)?;
    if v == 0 {
        return Ok(());
    }
    if cur.u8()? != 0 {
        cur.bytes(8)?;
    }
    if v <= 2 {
        cur.list(skip_recruit_entry)?;
        cur.u32()?;
        if v >= 2 {
            cur.u8()?;
        }
    }
    Ok(())
}

fn skip_mobile_deployment(cur: &mut Cursor) -> Result<()> {
    Updatable::parse(cur)?;
    let v = cur.version("mobile deployment", 0..=3)?;
    cur.u32()?;
    if v >= 1 {
        cur.u32()?;
    }
    if v == 2 {
        skip_id_list(cur)?;
    }
    Ok(())
}

fn skip_id_list(cur: &mut Cursor) -> Result<()> {
    cur.expect("id list version", 0)?;
    cur.u32s().map(drop)
}

fn skip_resource_amounts(cur: &mut Cursor) -> Result<()> {
    super::flight::resource_amounts(cur).map(drop)
}

fn skip_defender(cur: &mut Cursor) -> Result<()> {
    Updatable::parse(cur)?;
    let v = cur.version("defender", 0..=2)?;
    if v >= 1 {
        cur.list(Ability::parse)?;
    }
    if v >= 2 {
        skip_items(cur, 8)?;
    }
    Ok(())
}

/// Actor state ids by their bit in [`Actor::states`], the `actor_state`
/// enum of [`rmp.ksy`].
///
/// [`rmp.ksy`]: ../../../../docs/formats/rmp.ksy
pub const STATES: [&str; 42] = [
    "mind_attacking",
    "mind_bombard",
    "mind_building",
    "mind_chasing",
    "mind_engaged",
    "mind_exhausted",
    "mind_guarding",
    "mind_joining",
    "mind_moving",
    "mind_reattaching",
    "mind_regrouping",
    "mind_repairing",
    "mind_resting",
    "mind_retreating",
    "mind_routing",
    "mind_reforming",
    "mind_exploring",
    "mind_rampaging",
    "mind_razing",
    "out_of_supply",
    "under_siege",
    "construction",
    "organization_entrenched",
    "dead",
    "falling",
    "structure_packing",
    "structure_unpacking",
    "structure_normal",
    "structure_researching",
    "structure_upgrading",
    "structure_razing",
    "structure_recruiting",
    "active_construction",
    "summoning",
    "unpacked",
    "mind_packing",
    "mind_unpacking",
    "missing_primary",
    "unloading",
    "disabled",
    "targeted",
    "hq_attached",
];

impl Actor {
    /// The ids of the states it's in, as [`STATES`] names them.
    pub fn state_ids(&self) -> impl Iterator<Item = &'static str> + use<> {
        let states = self.states;
        (STATES.iter().enumerate())
            .filter(move |&(bit, _)| states & (1 << bit) != 0)
            .map(|(_, &id)| id)
    }

    /// Its trailer, where its state could be decoded.
    pub fn trailer(&self) -> Option<&Trailer> {
        match &self.state {
            State::Decoded { trailer, .. } => Some(trailer),
            State::Raw(_) => None,
        }
    }

    /// The [`Head::id`](super::Head::id) of the trailer it tows, if it
    /// tows one.
    pub fn towed(&self) -> Option<u32> {
        self.trailer()?.towing.map(|[t, _]| t).filter(|&t| t != 0)
    }

    /// The first decoded component `pick` matches.
    fn component<'a, T>(&'a self, pick: impl FnMut(&'a Component) -> Option<T>) -> Option<T> {
        self.decoded()?.iter().find_map(pick)
    }

    /// [`Actor::component`], mutably.
    fn component_mut<'a, T>(
        &'a mut self,
        pick: impl FnMut(&'a mut Component) -> Option<T>,
    ) -> Option<T> {
        let State::Decoded { components, .. } = &mut self.state else {
            return None;
        };
        components.iter_mut().find_map(pick)
    }

    /// A component kept as bytes, by its bit in [`COMPONENTS`], to read.
    fn framed(&self, bit: u32) -> Option<Cursor<'_>> {
        self.component(|c| match c {
            Component::Framed { bit: b, data } if *b == bit => Some(Cursor::new(data)),
            _ => None,
        })
    }

    /// The herd or regiment this actor is, if its record holds one.
    pub fn organization(&self) -> Option<&Organization> {
        self.component(|c| match c {
            Component::Organization(o) => Some(o),
            _ => None,
        })
    }

    /// [`Actor::organization`], mutably.
    pub fn organization_mut(&mut self) -> Option<&mut Organization> {
        self.component_mut(|c| match c {
            Component::Organization(o) => Some(o),
            _ => None,
        })
    }

    /// Its mind, if its record holds one that decodes: an organization's
    /// or a unit's.
    pub fn mind(&self) -> Option<&Mind> {
        self.component(|c| match c {
            Component::Mind(m) => Some(&**m),
            _ => None,
        })
    }

    /// [`Actor::mind`], mutably.
    pub fn mind_mut(&mut self) -> Option<&mut Mind> {
        self.component_mut(|c| match c {
            Component::Mind(m) => Some(&mut **m),
            _ => None,
        })
    }

    /// Its mover, if its record holds one.
    pub fn mover(&self) -> Option<&Mover> {
        self.component(|c| match c {
            Component::Mover(m) => Some(m),
            _ => None,
        })
    }

    /// [`Actor::mover`], mutably.
    pub fn mover_mut(&mut self) -> Option<&mut Mover> {
        self.component_mut(|c| match c {
            Component::Mover(m) => Some(m),
            _ => None,
        })
    }

    /// What it is as a shell, bomb or grenade in flight, if it's one.
    pub fn aircraft(&self) -> Option<&Aircraft> {
        self.component(|c| match c {
            Component::Aircraft(a) => Some(a),
            _ => None,
        })
    }

    pub fn aircraft_mut(&mut self) -> Option<&mut Aircraft> {
        self.component_mut(|c| match c {
            Component::Aircraft(a) => Some(a),
            _ => None,
        })
    }

    /// What it keeps for the things it houses, if it houses any.
    pub fn denizen(&self) -> Option<&Denizen> {
        self.component(|c| match c {
            Component::Denizen(d) => Some(d),
            _ => None,
        })
    }

    pub fn denizen_mut(&mut self) -> Option<&mut Denizen> {
        self.component_mut(|c| match c {
            Component::Denizen(d) => Some(d),
            _ => None,
        })
    }

    pub fn transport(&self) -> Option<&Transport> {
        self.component(|c| match c {
            Component::Transport(t) => Some(&**t),
            _ => None,
        })
    }

    /// Its mind, if it's a plane's.
    pub fn aircraft_mind(&self) -> Option<&AircraftMind> {
        match self.mind()? {
            Mind::Aircraft(m) => Some(m),
            _ => None,
        }
    }

    pub fn projectile(&self) -> Option<&Projectile> {
        self.component(|c| match c {
            Component::Projectile(p) => Some(p),
            _ => None,
        })
    }

    /// Its HQ component, if its record holds one.
    pub fn hq(&self) -> Option<&Hq> {
        self.component(|c| match c {
            Component::Hq(h) => Some(h),
            _ => None,
        })
    }

    /// Which of its nation's division badges this HQ's regiments wear, if
    /// it's an HQ; -1 for none.
    pub fn hq_badge(&self) -> Option<i32> {
        self.hq().map(|h| h.badge)
    }

    /// Its supply component, if its record holds one.
    pub fn supply(&self) -> Option<&Supply> {
        self.component(|c| match c {
            Component::Supply(s) => Some(s),
            _ => None,
        })
    }

    /// A relay's stockpile as a share of its template's most, if its record
    /// holds one.
    pub fn supply_stockpile(&self) -> Option<f32> {
        self.supply()?.stockpile
    }

    /// The ids of the organizations in this HQ's places, if it's an HQ, in
    /// place order. Places a transport or the recruit queue holds, and
    /// empty ones, aren't among them; earlier versions say nothing of what
    /// a place holds.
    pub fn hq_organizations(&self) -> Option<Vec<u32>> {
        let attachments = self.hq()?.attachments.iter().flatten().flatten();
        let organizations = attachments.filter_map(|a| match *a {
            HqAttachment::Attached {
                kind: 0,
                organization,
                ..
            } => Some(organization),
            _ => None,
        });
        Some(organizations.collect())
    }

    /// The experience it's earned, if its record holds an experience
    /// component.
    pub fn experience(&self) -> Option<f32> {
        self.component(|c| match c {
            Component::Experience(e) => Some(e.experience),
            _ => None,
        })
    }

    /// Sets the experience it's earned, if its record holds an experience
    /// component; whether it does.
    pub fn set_experience(&mut self, experience: f32) -> bool {
        let held = self.component_mut(|c| match c {
            Component::Experience(e) => Some(e),
            _ => None,
        });
        held.map(|e| e.experience = experience).is_some()
    }

    /// [`Actor::body`], mutably.
    pub fn body_mut(&mut self) -> Option<&mut Body> {
        self.component_mut(|c| match c {
            Component::Body(b) => Some(b),
            _ => None,
        })
    }

    pub fn body(&self) -> Option<&Body> {
        self.component(|c| match c {
            Component::Body(b) => Some(b),
            _ => None,
        })
    }

    /// The city this actor is the centre of, if its record holds one.
    pub fn city(&self) -> Option<&City> {
        self.component(|c| match c {
            Component::City(c) => Some(c),
            _ => None,
        })
    }

    /// Each of its components' places among the world's updatable objects,
    /// with the component's bit in [`COMPONENTS`]; one with none is left
    /// out.
    pub fn updatables(&self) -> Vec<(u32, i32)> {
        let Some(components) = self.decoded() else {
            return Vec::new();
        };
        let held = components
            .iter()
            .filter_map(|c| Some((c.bit(), c.updatable()?.id)));
        held.collect()
    }

    /// Its defender's place among the world's updatable objects, if its
    /// record holds a defender: -1 while it's idle.
    pub fn defender(&self) -> Option<Updatable> {
        Updatable::parse(&mut self.framed(DEFENDER)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Context;
    use crate::map::{DamageTail, Detail, Thing};

    const WORLD: u32 = 28;

    fn trailer() -> Trailer {
        Trailer {
            main_component: 3,
            required_object: Some(1),
            old_stance: None,
            saved_group: Some(Some("order".into())),
            group: Some(None),
            map_string: Some(String::new()),
            map_text: None,
            towing: Some([2, 3]),
            number: Some(4),
            lists: Some(TrailerLists {
                lists: [vec![5], vec![], vec![6, 7]],
                recent_attacks: vec![[8, 9, 10]],
            }),
            num_deploying: Some(11),
        }
    }

    fn actor(components: u32, state: Vec<Component>) -> Actor {
        Actor {
            version: 14,
            kingdom: 2,
            states: 0x0800_0000,
            template_components: components,
            components,
            state: State::Decoded {
                components: state,
                trailer: Box::new(trailer()),
            },
        }
    }

    /// An actor's record with `components` set but their state left out,
    /// for a test to splice in after the 24-byte header.
    fn hollow(components: u32) -> Writer {
        let mut w = Writer::default();
        actor(0, vec![]).write(&mut w).unwrap();
        for at in [16, 20] {
            w.buf[at..at + 4].copy_from_slice(&components.to_le_bytes());
        }
        w
    }

    fn body() -> Component {
        Component::Body(Body {
            version: 4,
            updatable: Some(Updatable { version: 1, id: 12 }),
            death_time: Some(-1.0),
            health: 0.5,
            sink_time: Some(0.0),
            last_damage_time: Some(-999.0),
        })
    }

    fn mover() -> Component {
        Component::Mover(Mover {
            updatable: Updatable { version: 1, id: 13 },
            version: 8,
            destination: [1.0, 2.0, 3.0],
            speed: 0.0,
            target_speed: 1.0,
            max_speed: Some(0.25),
            old: None,
            follow: 4,
            follow_distance: 5.0,
            old_flag: None,
            turn_instantly: Some(1),
            target_facing: Some([6.0, 7.0, 8.0]),
            speed_scale: Some(9.0),
            falling: Some((0, 2.0)),
            fall: Some(MoverFall {
                turns: 1,
                direction: [1.0; 3],
                has_landing: 0,
                landing: [2.0; 3],
                landing_offset: [3.0; 3],
            }),
        })
    }

    /// `component` written and read back.
    fn reread<T: Decode>(component: &T) -> Result<T> {
        let mut w = Writer::default();
        component.encode(&mut w)?;
        let ctx = Context::world(WORLD, false);
        Cursor::whole_in(&w.buf, "component", ctx, |cur| T::decode(cur, 0))
    }

    #[test]
    fn supply_hq_and_experience_round_trip_in_every_version() {
        let updatable = Updatable { version: 1, id: 7 };
        for version in 0..=2 {
            let supply = Supply {
                version,
                updatable: (version >= 1).then_some(updatable),
                stockpile: (version >= 2).then_some(0.5),
                organization: (version >= 2).then_some(9),
            };
            assert_eq!(reread(&supply).unwrap(), supply);
        }
        let attached = HqAttachment::Attached {
            kind: 0,
            organization: 10,
            queue_entry: -1,
        };
        for version in 0..=3 {
            let attachment = match version {
                2 => HqAttachment::Old([1, 2, 3, 4, 5]),
                _ => attached,
            };
            let hq = Hq {
                updatable,
                version,
                badge: 2,
                old: (version == 1).then(|| vec![3, 4]),
                attachments: (version >= 2).then(|| vec![Some(attachment), None]),
            };
            assert_eq!(reread(&hq).unwrap(), hq);
        }
        let experience = Experience { experience: 12.5 };
        assert_eq!(reread(&experience).unwrap(), experience);
    }

    #[test]
    fn an_hq_attachment_of_another_version_is_unwritable() {
        let hq = Hq {
            updatable: Updatable { version: 1, id: 7 },
            version: 2,
            badge: -1,
            old: None,
            attachments: Some(vec![Some(HqAttachment::Attached {
                kind: 0,
                organization: 10,
                queue_entry: -1,
            })]),
        };
        assert!(matches!(reread(&hq), Err(Error::Unwritable(_))));
    }

    fn round_trip(actor: &Actor) -> Actor {
        let mut w = Writer::default();
        actor.write(&mut w).unwrap();
        let mut cur = Cursor::in_world(&w.buf, WORLD);
        let parsed = Actor::parse(&mut cur).unwrap();
        assert!(cur.at_end());
        parsed
    }

    #[test]
    fn round_trips_typed_components() {
        let construction = Component::Construction(Construction {
            updatable: Updatable { version: 1, id: 11 },
            version: 1,
            progress: vec![1.0, 0.5],
            upgrade: Some(Upgrade {
                progress: vec![],
                template: "ger_factory_2".into(),
            }),
            old_upgrade: None,
        });
        let property = |class, extra| Property {
            class,
            version: 3,
            gained_at: 1.0,
            source: Some(2),
            id: "tech_armor".into(),
            duplicate: Some(1),
            from_actor: Some(3),
            extra,
        };
        let properties = Component::Properties(Properties {
            updatable: Updatable { version: 1, id: 14 },
            version: 1,
            properties: vec![Some(property(0, None)), None, Some(property(1, Some(4)))],
        });
        // Economy: an updatable and a version.
        let economy = Component::Framed {
            bit: 9,
            data: [1u32, 15, 0].map(u32::to_le_bytes).concat(),
        };
        let city = Component::City(City {
            updatable: Updatable { version: 1, id: 16 },
            version: 1,
            buildings: Some(vec![30, 31]),
        });
        let components = 1 << 15 | 1 | 1 << 3 | 1 << 6 | 1 << 9 | 1 << 29;
        let a = actor(
            components,
            vec![construction, body(), mover(), properties, economy, city],
        );
        assert_eq!(round_trip(&a), a);
    }

    #[test]
    fn refuses_components_that_dont_suit() {
        let write = |a: Actor| a.write(&mut Writer::default());
        assert!(write(actor(1, vec![body()])).is_ok());
        assert!(write(actor(1, vec![])).is_err(), "one missing");
        let both = 1 | 1 << MOVER;
        assert!(write(actor(both, vec![mover(), body()])).is_err(), "order");

        let Component::Body(mut old) = body() else {
            unreachable!()
        };
        old.version = 3;
        let old = Component::Body(old);
        assert!(write(actor(1, vec![old])).is_err(), "a later field");
    }

    #[test]
    fn refuses_components_reading_wouldnt_take() {
        let write = |a: Actor| a.write(&mut Writer::default());
        let mut unknown = actor(1, vec![body()]);
        unknown.components |= 1 << 31;
        assert!(write(unknown).is_err(), "a bit no component has");
        let framed = Component::Framed {
            bit: BODY,
            data: Vec::new(),
        };
        assert!(
            write(actor(1, vec![framed])).is_err(),
            "a decoded one's bytes"
        );
    }

    #[test]
    fn writes_old_versions_as_they_are_read() {
        let updatable = Updatable { version: 1, id: 1 };
        let construction = Construction {
            updatable,
            version: 0,
            progress: vec![0.5],
            upgrade: None,
            old_upgrade: Some([1, 2]),
        };
        let mut w = Writer::default();
        construction.write(&mut w).unwrap();
        let read = Construction::parse(&mut Cursor::new(&w.buf)).unwrap();
        assert_eq!(read, construction);
        let newer = Construction {
            version: 1,
            ..construction
        };
        assert!(newer.write(&mut Writer::default()).is_err());

        let city = City {
            updatable,
            version: 0,
            buildings: None,
        };
        let mut w = Writer::default();
        city.write(&mut w).unwrap();
        assert_eq!(City::parse(&mut Cursor::new(&w.buf)).unwrap(), city);
        let newer = City { version: 1, ..city };
        assert!(newer.write(&mut Writer::default()).is_err());

        let Component::Mover(newest) = mover() else {
            unreachable!()
        };
        let olds = [
            Mover {
                version: 3,
                max_speed: None,
                old: Some([1.0; 3]),
                old_flag: Some(1),
                falling: None,
                fall: None,
                ..newest.clone()
            },
            Mover {
                version: 6,
                max_speed: None,
                old_flag: Some(1),
                ..newest.clone()
            },
            Mover {
                version: 0,
                max_speed: None,
                old: Some([1.0; 3]),
                turn_instantly: None,
                target_facing: None,
                speed_scale: None,
                falling: None,
                fall: None,
                ..newest.clone()
            },
        ];
        for old in olds {
            let mut w = Writer::default();
            old.write(&mut w).unwrap();
            assert_eq!(Mover::parse(&mut Cursor::new(&w.buf)).unwrap(), old);
            let newer = Mover {
                version: 8,
                ..old.clone()
            };
            assert!(newer.write(&mut Writer::default()).is_err());
        }

        let property = Property {
            class: 1,
            version: 2,
            gained_at: 1.0,
            source: Some(2),
            id: "tech_armor".into(),
            duplicate: Some(1),
            from_actor: Some(3),
            extra: None,
        };
        let mut w = Writer::default();
        property.write_body(&mut w).unwrap();
        assert_eq!(
            Property::parse(&mut Cursor::new(&w.buf), 1).unwrap(),
            property
        );
        for (class, version) in [(1, 3), (1, 0), (2, 2)] {
            let other = Property {
                class,
                version,
                ..property.clone()
            };
            assert!(other.write_body(&mut Writer::default()).is_err());
        }
    }

    #[test]
    fn keeps_undecoded_state_whole() {
        // A wall's layout isn't decoded.
        let mut w = hollow(1 << WALL);
        w.bytes(&[0xAA; 5]);
        let parsed = Actor::parse_whole(&mut Cursor::in_world(&w.buf, WORLD)).unwrap();
        assert!(matches!(&parsed.state, State::Raw(raw) if raw.len() == w.buf.len() - 24));
        assert!(Actor::parse(&mut Cursor::in_world(&w.buf, WORLD)).is_err());
    }

    /// Whether `skip` reads exactly what `w` holds.
    fn skips_whole(w: &Writer, skip: impl Fn(&mut Cursor) -> Result<()>) -> bool {
        let mut cur = Cursor::new(&w.buf);
        skip(&mut cur).is_ok() && cur.at_end()
    }

    #[test]
    fn projectiles_of_every_version_read_back_as_written() {
        for v in 1..=4 {
            let p = Projectile {
                updatable: Updatable { version: 1, id: 7 },
                shooter: 10886,
                target: 10925,
                start: [297.7, 315.9, 4.5],
                end: [290.1, 320.2, 4.0],
                ability: "gbr_paratrooper_co_ranged".into(),
                time_left: 0.44,
                flight_time: 0.88,
                fired_at: 139.6,
                ..Projectile::empty(v)
            };
            let mut w = Writer::default();
            p.write(&mut w).unwrap();
            let mut cur = Cursor::new(&w.buf);
            assert_eq!(Projectile::parse(&mut cur).unwrap(), p, "version {v}");
            assert!(cur.at_end());
        }
    }

    #[test]
    fn skips_queued_items() {
        let amounts = |w: &mut Writer| {
            w.u32(0);
            w.u32(1);
            w.f32(150.0);
        };
        // A unit delivered to a place, with its layout, at version 13.
        let mut w = Writer::default();
        w.u32(4);
        w.u32(2);
        w.string("regiment_rus_hq_infantry").unwrap();
        w.u8(1);
        w.string("layout").unwrap();
        w.u32(0);
        w.string("layout").unwrap();
        w.strings("slots", &["rus_rifle".into(), String::new()])
            .unwrap();
        w.f32s(&[1.0, 2.0]);
        (0..3).for_each(|_| amounts(&mut w));
        assert!(skips_whole(&w, |cur| skip_queued(cur, 13)));
        // A technology at version 9.
        let mut w = Writer::default();
        w.u32(1);
        w.string("tech_military_surplus").unwrap();
        (0..3).for_each(|_| amounts(&mut w));
        w.u32(0);
        assert!(skips_whole(&w, |cur| skip_queued(cur, 9)));
        let mut w = Writer::default();
        w.u32(3);
        assert!(skip_queued(&mut Cursor::new(&w.buf), 3).is_err(), "kind 3");
    }

    #[test]
    fn reads_a_saved_games_map_name() {
        let mut t = trailer();
        t.map_string = Some("name_11542".into());
        t.map_text = Some("Tobruk".into());
        let mut w = Writer::default();
        t.write(&mut w, 14).unwrap();
        let mut cur = Cursor::new_in(&w.buf, Context::saved(true));
        assert_eq!(Trailer::parse(&mut cur, 14).unwrap(), t);
        assert!(cur.at_end());
        assert_ne!(
            Trailer::parse(&mut Cursor::new(&w.buf), 14).ok(),
            Some(t),
            "as a map's"
        );
    }

    /// A sheep: body and mover only.
    fn member(id: u32) -> Vec<u8> {
        let mut w = Writer::default();
        Thing {
            head: super::super::Head {
                template: "sheep_ewe".into(),
                class: super::super::ACTOR,
                id,
                name: String::new(),
                created: 0.0,
                position: [1.0, 2.0, 3.0],
                facing: [0.0, -1.0, 0.0],
                flags: 0,
            },
            placement: super::super::Placement {
                scale: 1.0,
                variation: -1,
                seen_by: 0,
                remembered: Vec::new(),
            },
            detail: Detail::Actor(actor(1 | 1 << 3, vec![body(), mover()])),
        }
        .write(&mut w, super::super::ReadAs::Member)
        .unwrap();
        w.buf
    }

    #[test]
    fn reads_an_hq_badge() {
        let mut hq = Writer::default();
        Updatable { version: 1, id: 20 }.write(&mut hq).unwrap();
        hq.u32(3);
        hq.i32(7);
        // No attachments.
        hq.u32(0);
        let w = hollow(1 << HQ);
        let trailer_at = 24;
        let bytes = [&w.buf[..trailer_at], &hq.buf, &w.buf[trailer_at..]].concat();
        let parsed = Actor::parse(&mut Cursor::in_world(&bytes, WORLD)).unwrap();
        assert_eq!(parsed.hq_badge(), Some(7));
        assert_eq!(actor(0, vec![]).hq_badge(), None);
    }

    #[test]
    fn reads_a_relays_stockpile() {
        let mut supply = Writer::default();
        supply.u32(2);
        Updatable { version: 1, id: 20 }.write(&mut supply).unwrap();
        supply.f32(0.5);
        supply.u32(0);
        let w = hollow(1 << SUPPLY);
        let bytes = [&w.buf[..24], &supply.buf, &w.buf[24..]].concat();
        let parsed = Actor::parse(&mut Cursor::in_world(&bytes, WORLD)).unwrap();
        assert_eq!(parsed.supply_stockpile(), Some(0.5));
        assert_eq!(actor(0, vec![]).supply_stockpile(), None);
    }

    #[test]
    fn reads_the_organizations_in_an_hqs_places() {
        let mut hq = Writer::default();
        Updatable { version: 1, id: 20 }.write(&mut hq).unwrap();
        hq.u32(3);
        hq.i32(-1);
        // An organization, an empty place, a transport and another.
        hq.u32(4);
        for (kind, id) in [(0, 31), (3, 0), (1, 40), (0, 32)] {
            hq.u8(1);
            hq.u32(kind);
            hq.u32(id);
            hq.i32(-1);
        }
        let w = hollow(1 << HQ);
        let bytes = [&w.buf[..24], &hq.buf, &w.buf[24..]].concat();
        let parsed = Actor::parse(&mut Cursor::in_world(&bytes, WORLD)).unwrap();
        assert_eq!(parsed.hq_organizations(), Some(vec![31, 32]));
        assert_eq!(actor(0, vec![]).hq_organizations(), None);
    }

    #[test]
    fn reads_a_defender() {
        let mut defender = Writer::default();
        Updatable { version: 1, id: 20 }
            .write(&mut defender)
            .unwrap();
        defender.u32(0);
        let w = hollow(1 << DEFENDER);
        let trailer_at = 24;
        let bytes = [&w.buf[..trailer_at], &defender.buf, &w.buf[trailer_at..]].concat();
        let parsed = Actor::parse(&mut Cursor::in_world(&bytes, WORLD)).unwrap();
        assert_eq!(parsed.defender(), Some(Updatable { version: 1, id: 20 }));
        assert_eq!(actor(0, vec![]).defender(), None);
    }

    #[test]
    fn reads_organization_members() {
        let mut org = Writer::default();
        Updatable { version: 1, id: 20 }.write(&mut org).unwrap();
        org.u32(10);
        org.u32(0);
        org.string("herd_ambient_large").unwrap();
        org.u32(2);
        org.string("sheep_ewe").unwrap();
        org.string("").unwrap();
        // Three positions, the middle one empty.
        org.u32(3);
        for (index, id) in [(0, Some(11)), (-1, None), (2, Some(12))] {
            org.i32(index);
            if let Some(id) = id {
                org.bytes(&member(id));
            }
        }
        (0..3).for_each(|_| org.string("sheep_ewe").unwrap());
        org.bytes(&[0; 16]);
        org.bytes(&[0; 3 * 12]);
        org.bytes(&[0; 6]);
        org.u32(0);
        org.u32(0);
        org.string("dmg_bullet").unwrap();
        org.bytes(&[0; 16]);
        org.bytes(&[0; 24]);
        let w = hollow(1 << 7);
        // The organization goes between the header and the trailer.
        let trailer_at = 24;
        let bytes = [&w.buf[..trailer_at], &org.buf, &w.buf[trailer_at..]].concat();
        let parsed = Actor::parse(&mut Cursor::in_world(&bytes, WORLD)).unwrap();
        let mut again = Writer::in_world(WORLD);
        parsed.write(&mut again).unwrap();
        assert_eq!(again.buf, bytes, "writes back what it read");
        let org = parsed.organization().unwrap();
        assert_eq!(org.layout, "herd_ambient_large");
        assert_eq!(org.slots, ["sheep_ewe", ""]);
        let ids: Vec<_> = org.members.iter().map(|m| m.head.id).collect();
        assert_eq!(ids, [11, 12]);
        let Detail::Actor(sheep) = &org.members[0].detail else {
            panic!("{:?}", org.members[0].detail)
        };
        assert_eq!(sheep.decoded().map(<[Component]>::len), Some(2));
        let filled: Vec<_> = org.positions.iter().map(|p| p.index).collect();
        assert_eq!(filled, [0, -1, 2]);
        assert_eq!(
            org.fighting.as_ref().map(|f| f.damage.tail),
            Some(DamageTail::Words([0, 0]))
        );

        let mut missing = org.clone();
        missing.members.pop();
        assert!(missing.write(&mut Writer::default()).is_err());

        // Members read back only as actors of the actor class.
        let area = Detail::Area(super::super::Area {
            version: 2,
            id: None,
            name: String::new(),
            shape: 1,
            radius: 1.0,
            bounds: [0.0; 4],
            inside: Vec::new(),
        });
        for (class, detail) in [(super::super::AREA, area), (99, Detail::Raw(Vec::new()))] {
            let mut wrong = org.clone();
            (wrong.members[0].head.class, wrong.members[0].detail) = (class, detail);
            let err = wrong.write(&mut Writer::default());
            assert!(matches!(err, Err(Error::Unwritable(_))), "{err:?}");
        }
    }
}
