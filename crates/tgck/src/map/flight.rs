//! Planes in flight and what they carry, laid out as `aircraft`,
//! `flight_path`, `aircraft_mind` and `transport` in [`rmp.ksy`], and the
//! sorties of DENIZEN_GROUPS.
//!
//! [`rmp.ksy`]: ../../../../docs/formats/rmp.ksy

use super::actor::Updatable;
use super::mind::MindBase;
use super::{SectionCodec, SectionName};
use crate::{Context, Cursor, Field, Result, Writer, record};

/// The Aircraft component: a plane.
#[derive(Debug, Clone, PartialEq)]
pub struct Aircraft {
    pub version: u32,
    /// All but its updatable, which a version 0 record lacks.
    pub flight: Option<Flight>,
    pub updatable: Updatable,
}

/// How a plane is flying.
#[derive(Debug, Clone, PartialEq)]
pub struct Flight {
    /// Whether it's flying low: taking off, landing or on a run in.
    pub low: bool,
    /// Its speed and height, as shares of its template's top speed and
    /// `operational_height`.
    pub speed: f32,
    pub height: f32,
    /// Never set.
    pub unused: [f32; 3],
    pub path: FlightPath,
    pub circling: bool,
    pub old: Option<u32>,
    /// Its own sortie, the one it flies with and the one it escorts.
    pub sorties: [u32; 3],
    pub old2: Option<[u8; 2]>,
}

impl Aircraft {
    pub(super) fn parse(cur: &mut Cursor) -> Result<Self> {
        let version = cur.version("aircraft", 0..=3)?;
        let flight = cur.optional(version >= 1, |cur| {
            Ok(Flight {
                low: cur.bool("aircraft's low flag")?,
                speed: cur.f32()?,
                height: cur.f32()?,
                unused: cur.f32s()?,
                path: FlightPath::parse(cur)?,
                circling: cur.bool("aircraft's circling flag")?,
                old: cur.optional(version < 2, Cursor::u32)?,
                sorties: [cur.u32()?, cur.u32()?, cur.u32()?],
                old2: cur.optional(version < 3, |cur| Ok([cur.u8()?, cur.u8()?]))?,
            })
        })?;
        Ok(Aircraft {
            version,
            flight,
            updatable: Updatable::parse(cur)?,
        })
    }

    pub(super) fn write(&self, w: &mut Writer) -> Result<()> {
        let v = self.version;
        w.u32(v);
        w.optional(v >= 1, "aircraft's flight", self.flight.as_ref(), |w, f| {
            w.bool(f.low);
            w.f32(f.speed);
            w.f32(f.height);
            w.f32s(&f.unused);
            f.path.write(w)?;
            w.bool(f.circling);
            w.optional(v < 2, "aircraft's old u4", f.old, Writer::u32)?;
            f.sorties.iter().for_each(|&s| w.u32(s));
            w.optional(v < 3, "aircraft's old bytes", f.old2, |w, b| w.bytes(&b))
        })?;
        self.updatable.write(w)?;
        Ok(())
    }
}

/// A plane's flight path: the pieces it's flying.
#[derive(Debug, Clone, PartialEq)]
pub struct FlightPath {
    pub version: u32,
    pub pieces: Vec<FlightPiece>,
    /// How far along the current piece it is, 0 to 1.
    pub along: f32,
    /// The height it flies the path at, a target speed, the path's whole
    /// length and its speed along it.
    pub height: f32,
    pub target_speed: f32,
    pub length: f32,
    pub speed: f32,
}

/// A piece of a flight path, a cubic curve.
#[derive(Debug, Clone, PartialEq)]
pub struct FlightPiece {
    pub version: u32,
    /// Its start, two control points and its end.
    pub points: [[f32; 3]; 4],
    pub length: f32,
    pub ground_length: Option<f32>,
    /// The direction at its end.
    pub end_way: [f32; 3],
    pub end_speed: f32,
    pub start_speed: f32,
}

impl FlightPath {
    /// None to fly, in the newest version.
    pub fn empty() -> Self {
        FlightPath {
            version: 1,
            pieces: Vec::new(),
            along: 0.0,
            height: 0.0,
            target_speed: 0.0,
            length: 0.0,
            speed: 0.0,
        }
    }

    fn parse(cur: &mut Cursor) -> Result<Self> {
        let version = cur.version("flight path", 0..=1)?;
        if version == 0 {
            return Ok(FlightPath {
                version,
                ..FlightPath::empty()
            });
        }
        Ok(FlightPath {
            version,
            pieces: cur.list(FlightPiece::parse)?,
            along: cur.f32()?,
            height: cur.f32()?,
            target_speed: cur.f32()?,
            length: cur.f32()?,
            speed: cur.f32()?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(self.version);
        if self.version >= 1 {
            w.list("flight path pieces", &self.pieces, |w, p| p.write(w))?;
            w.f32s(&[
                self.along,
                self.height,
                self.target_speed,
                self.length,
                self.speed,
            ]);
        }
        Ok(())
    }
}

impl FlightPiece {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        let version = cur.version("flight path piece", 0..=2)?;
        if version == 0 {
            return Ok(FlightPiece {
                version,
                points: [[0.0; 3]; 4],
                length: 0.0,
                ground_length: None,
                end_way: [0.0; 3],
                end_speed: 0.0,
                start_speed: 0.0,
            });
        }
        Ok(FlightPiece {
            version,
            points: [cur.f32s()?, cur.f32s()?, cur.f32s()?, cur.f32s()?],
            length: cur.f32()?,
            ground_length: cur.optional(version >= 2, Cursor::f32)?,
            end_way: cur.f32s()?,
            end_speed: cur.f32()?,
            start_speed: cur.f32()?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        let v = self.version;
        w.u32(v);
        if v == 0 {
            return Ok(());
        }
        self.points.iter().for_each(|p| w.f32s(p));
        w.f32(self.length);
        w.optional(
            v >= 2,
            "piece's ground length",
            self.ground_length,
            Writer::f32,
        )?;
        w.f32s(&self.end_way);
        w.f32(self.end_speed);
        w.f32(self.start_speed);
        Ok(())
    }
}

/// A plane's mind: the states it's in, and a block for each of its
/// flight states whether in use or not.
#[derive(Debug, Clone, PartialEq)]
pub struct AircraftMind {
    pub version: u32,
    pub base: MindBase,
    /// Everything after its base, which a version 0 record lacks.
    pub states: Option<FlightStates>,
}

/// A plane mind's blocks, one for each flight state.
#[derive(Debug, Clone, PartialEq)]
pub struct FlightStates {
    /// Its sortie's id, always 0 in AA.
    pub sortie: u32,
    pub fly: Block<Fly>,
    pub guard: Block<Guard>,
    pub recon: Block<Recon>,
    pub escort: Block<Escort>,
    pub attack: Block<Attack>,
    pub home: Block<Home>,
    pub take_off: Block<TakeOff>,
    pub landing: Block<Landing>,
    pub waiting: Block<()>,
    pub delivery: Option<Block<DropRun>>,
}

/// One of a plane mind's states: whether it's in use, and its own fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Block<T> {
    /// 0 not in use, 1 just started, 2 running.
    pub activity: u32,
    pub version: u32,
    pub state: T,
}

/// A leg to fly (`aai_move`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fly {
    /// Whether it has a leg to start.
    pub start: bool,
    /// The thing it's flying to, 0 for a place.
    pub thing: u32,
    pub to: [f32; 3],
    /// The way it's to arrive pointed, and whether it asks one.
    pub way: [f32; 3],
    pub asks_way: bool,
    /// The speed to fly at, as a share of top speed.
    pub speed: f32,
    /// Whether it flies with its sortie, always 0 in AA.
    pub with_sortie: bool,
    pub old: Option<[u8; 5]>,
}

/// Defending its home (`aai_guard`): the airfield and the intruder.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Guard {
    pub airfield: u32,
    pub intruder: u32,
}

/// Scouting (`aai_recon`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Recon {
    pub arrived: bool,
    pub spot: [f32; 2],
}

/// Escorting (`aai_escort`): the escorted sortie and the enemy it's
/// fighting.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Escort {
    pub sortie: u32,
    pub enemy: u32,
}

/// An attack (`aai_attack`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attack {
    pub target: u32,
    /// Whether it has reached the end of its leg, and its weapon range.
    pub arrived: Option<(bool, f32)>,
    /// The unit of a regiment it's going for, whether its target is a
    /// thing rather than a place, and the point it's aiming at.
    pub aim: Option<(u32, bool, [f32; 3])>,
    pub old: Option<u8>,
    /// The part of its pass it's in: 0 the approach, 1 the run in, 2 and 3
    /// the climb out, 4 the turn away.
    pub part: Option<u32>,
    /// Which way the next turn away goes.
    pub side: Option<u32>,
}

/// Flying home (`aai_join`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Home {
    pub home: u32,
    /// Where the home stood when the approach point was last worked out,
    /// the approach point, and whether it's near enough to re-aim at any
    /// move.
    pub approach: Option<([f32; 3], [f32; 3], bool)>,
}

/// Taking off (`aai_takeoff`): whether it has flown all its legs, and
/// its home.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TakeOff {
    pub done: bool,
    pub home: u32,
}

/// Landing (`aai_landing`) at its home.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Landing {
    pub home: u32,
}

/// A delivery's drop (`aai_transport`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DropRun {
    pub started: bool,
    /// Overwritten before it's read.
    pub scratch: [f32; 2],
    /// Where the load is going, and how far short of it the drop starts.
    pub to: [f32; 2],
    pub short: f32,
    /// Where its run starts, its direction, and where it lets the next
    /// unit go.
    pub run_start: [f32; 2],
    pub line: [f32; 2],
    pub release: [f32; 2],
}

impl<T> Block<T> {
    fn parse(
        cur: &mut Cursor,
        what: &str,
        max: u32,
        state: impl FnOnce(&mut Cursor, u32) -> Result<T>,
    ) -> Result<Self> {
        cur.expect("flight state's base version", 0)?;
        let activity = cur.u32()?;
        let version = cur.version(what, 0..=max)?;
        Ok(Block {
            activity,
            version,
            state: state(cur, version)?,
        })
    }

    fn write(
        &self,
        w: &mut Writer,
        state: impl FnOnce(&mut Writer, &T, u32) -> Result<()>,
    ) -> Result<()> {
        w.u32(0);
        w.u32(self.activity);
        w.u32(self.version);
        state(w, &self.state, self.version)
    }
}

impl<T: Default> Block<T> {
    /// Not in use, at `version`.
    pub fn unused(version: u32) -> Self {
        Block {
            activity: 0,
            version,
            state: T::default(),
        }
    }
}

impl FlightStates {
    /// None in use, each block in its newest version, holding what one
    /// not yet used does.
    pub fn unused() -> Self {
        FlightStates {
            sortie: 0,
            fly: Block::unused(2),
            guard: Block::unused(0),
            recon: Block::unused(0),
            escort: Block::unused(0),
            attack: Block {
                activity: 0,
                version: 4,
                state: Attack {
                    target: 0,
                    arrived: Some((false, 0.0)),
                    aim: Some((0, false, [0.0; 3])),
                    old: None,
                    part: Some(0),
                    side: Some(1),
                },
            },
            home: Block {
                activity: 0,
                version: 1,
                state: Home {
                    home: 0,
                    approach: Some(([0.0; 3], [0.0; 3], false)),
                },
            },
            take_off: Block::unused(0),
            landing: Block::unused(0),
            waiting: Block::unused(0),
            delivery: Some(Block::unused(0)),
        }
    }
}

impl AircraftMind {
    pub(super) fn parse(cur: &mut Cursor) -> Result<Self> {
        let version = cur.version("aircraft mind", 0..=3)?;
        let base = MindBase::parse(cur)?;
        let states = cur.optional(version >= 1, |cur| FlightStates::parse(cur, version))?;
        Ok(AircraftMind {
            version,
            base,
            states,
        })
    }

    pub(super) fn write(&self, w: &mut Writer) -> Result<()> {
        let v = self.version;
        w.u32(v);
        self.base.write(w)?;
        w.optional(
            v >= 1,
            "aircraft mind's states",
            self.states.as_ref(),
            |w, s| s.write(w, v),
        )
    }
}

impl FlightStates {
    fn parse(cur: &mut Cursor, version: u32) -> Result<Self> {
        let sortie = cur.u32()?;
        let fly = Block::parse(cur, "move state", 2, |cur, v| {
            Ok(Fly {
                start: cur.bool("move's start flag")?,
                thing: cur.u32()?,
                to: cur.f32s()?,
                way: cur.f32s()?,
                asks_way: cur.bool("move's way flag")?,
                speed: cur.f32()?,
                with_sortie: cur.bool("move's sortie flag")?,
                old: cur.optional(v == 1, |cur| Ok(cur.bytes(5)?.try_into().unwrap()))?,
            })
        })?;
        let guard = Block::parse(cur, "guard state", 0, |cur, _| {
            Ok(Guard {
                airfield: cur.u32()?,
                intruder: cur.u32()?,
            })
        })?;
        let recon = Block::parse(cur, "recon state", 0, |cur, _| {
            Ok(Recon {
                arrived: cur.bool("recon's arrived flag")?,
                spot: cur.f32s()?,
            })
        })?;
        let escort = Block::parse(cur, "escort state", 0, |cur, _| {
            Ok(Escort {
                sortie: cur.u32()?,
                enemy: cur.u32()?,
            })
        })?;
        let attack = Block::parse(cur, "attack state", 4, |cur, v| {
            Ok(Attack {
                target: cur.u32()?,
                arrived: cur.optional(v >= 1, |cur| {
                    Ok((cur.bool("attack's arrived flag")?, cur.f32()?))
                })?,
                aim: cur.optional(v >= 2, |cur| {
                    Ok((cur.u32()?, cur.bool("attack's thing flag")?, cur.f32s()?))
                })?,
                old: cur.optional(v == 2, Cursor::u8)?,
                part: cur.optional(v >= 3, Cursor::u32)?,
                side: cur.optional(v >= 4, Cursor::u32)?,
            })
        })?;
        let home = Block::parse(cur, "home state", 1, |cur, v| {
            Ok(Home {
                home: cur.u32()?,
                approach: cur.optional(v >= 1, |cur| {
                    Ok((cur.f32s()?, cur.f32s()?, cur.bool("home's near flag")?))
                })?,
            })
        })?;
        let take_off = Block::parse(cur, "take-off state", 0, |cur, _| {
            Ok(TakeOff {
                done: cur.bool("take-off's done flag")?,
                home: cur.u32()?,
            })
        })?;
        let landing = Block::parse(cur, "landing state", 0, |cur, _| {
            Ok(Landing { home: cur.u32()? })
        })?;
        let waiting = Block::parse(cur, "waiting state", 0, |_, _| Ok(()))?;
        let delivery = cur.optional(version >= 3, |cur| {
            Block::parse(cur, "delivery state", 0, |cur, _| {
                Ok(DropRun {
                    started: cur.bool("delivery's started flag")?,
                    scratch: cur.f32s()?,
                    to: cur.f32s()?,
                    short: cur.f32()?,
                    run_start: cur.f32s()?,
                    line: cur.f32s()?,
                    release: cur.f32s()?,
                })
            })
        })?;
        Ok(FlightStates {
            sortie,
            fly,
            guard,
            recon,
            escort,
            attack,
            home,
            take_off,
            landing,
            waiting,
            delivery,
        })
    }

    fn write(&self, w: &mut Writer, version: u32) -> Result<()> {
        w.u32(self.sortie);
        self.fly.write(w, |w, f, v| {
            w.bool(f.start);
            w.u32(f.thing);
            w.f32s(&f.to);
            w.f32s(&f.way);
            w.bool(f.asks_way);
            w.f32(f.speed);
            w.bool(f.with_sortie);
            w.optional(v == 1, "move's old bytes", f.old, |w, b| w.bytes(&b))
        })?;
        self.guard.write(w, |w, g, _| {
            w.u32(g.airfield);
            w.u32(g.intruder);
            Ok(())
        })?;
        self.recon.write(w, |w, r, _| {
            w.bool(r.arrived);
            w.f32s(&r.spot);
            Ok(())
        })?;
        self.escort.write(w, |w, e, _| {
            w.u32(e.sortie);
            w.u32(e.enemy);
            Ok(())
        })?;
        self.attack.write(w, |w, a, v| {
            w.u32(a.target);
            w.optional(
                v >= 1,
                "attack's arrival",
                a.arrived,
                |w, (arrived, range)| {
                    w.bool(arrived);
                    w.f32(range);
                },
            )?;
            w.optional(v >= 2, "attack's aim", a.aim, |w, (unit, thing, at)| {
                w.u32(unit);
                w.bool(thing);
                w.f32s(&at);
            })?;
            w.optional(v == 2, "attack's old byte", a.old, Writer::u8)?;
            w.optional(v >= 3, "attack's part", a.part, Writer::u32)?;
            w.optional(v >= 4, "attack's side", a.side, Writer::u32)
        })?;
        self.home.write(w, |w, h, v| {
            w.u32(h.home);
            w.optional(
                v >= 1,
                "home's approach",
                h.approach,
                |w, (was, at, near)| {
                    w.f32s(&was);
                    w.f32s(&at);
                    w.bool(near);
                },
            )
        })?;
        self.take_off.write(w, |w, t, _| {
            w.bool(t.done);
            w.u32(t.home);
            Ok(())
        })?;
        self.landing.write(w, |w, l, _| {
            w.u32(l.home);
            Ok(())
        })?;
        self.waiting.write(w, |_, _, _| Ok(()))?;
        let d = self.delivery.as_ref();
        w.optional(version >= 3, "aircraft mind's delivery", d, |w, d| {
            d.write(w, |w, d, _| {
                w.bool(d.started);
                for v in [d.scratch, d.to] {
                    w.f32s(&v);
                }
                w.f32(d.short);
                for v in [d.run_start, d.line, d.release] {
                    w.f32s(&v);
                }
                Ok(())
            })
        })
    }
}

/// A layout: the element template in each of an organization's slots.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub id: String,
    /// The layout's id again.
    pub layout: String,
    /// Empty for an empty slot.
    pub slots: Vec<String>,
}

impl Field for Layout {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        let id = cur.string()?;
        cur.expect("layout version", 0)?;
        Ok(Layout {
            id,
            layout: cur.string()?,
            slots: cur.strings()?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        w.string(&self.id)?;
        w.u32(0);
        w.string(&self.layout)?;
        w.strings("layout slots", &self.slots)
    }
}

/// One amount for each resource, after a version that's always 0.
pub(super) fn resource_amounts(cur: &mut Cursor) -> Result<Vec<f32>> {
    cur.expect("resource amounts version", 0)?;
    cur.list(Cursor::f32)
}

pub(super) fn write_resource_amounts(w: &mut Writer, amounts: &[f32]) -> Result<()> {
    w.u32(0);
    w.f32_list("resource amounts", amounts)
}

record! {
    /// The Transport component: a unit bringing others onto the map.
    Transport(v) {
        @version("transport", 0..=6),
        /// The actor template it delivers, and the layout of an organization.
        template: String,
        layout: Option<Layout>,
        /// Where to put them.
        destination: [f32; 2],
        /// Whether it has put down its first unit, and been given a delivery.
        started: bool,
        assigned: bool,
        to_deliver: u32,
        delivered: u32,
        old: Vec<u32> where v == 0,
        /// The thing id of the regiment it's delivering, 0 for a single thing.
        last_delivered: u32 where v >= 4,
        /// The place in the layout to look from for the next to deliver.
        next_slot: u32,
        /// What the cargo cost, and its upkeep: one amount for each resource.
        cargo_cost: Vec<f32> = (resource_amounts, |w, a| write_resource_amounts(w, a)),
        cargo_upkeep: Vec<f32> = (resource_amounts, |w, a| write_resource_amounts(w, a)),
        /// The point on the map's edge it came in from; the outer `None`
        /// where the version lacks it.
        summon: Option<[f32; 2]> where v >= 3,
        /// The name triggers know what it delivers by.
        delivered_name: String where v >= 5,
        /// The thing id of the HQ what it delivers attaches to.
        hq: u32 where v >= 6,
    }
}

/// A sortie under way, from DENIZEN_GROUPS: planes sent out together from
/// a building.
#[derive(Debug, Clone, PartialEq)]
pub struct Sortie {
    /// Its id, which plane minds and buildings name it by.
    pub id: u32,
    pub version: u32,
    /// Its planes' thing ids.
    pub planes: Vec<u32>,
    /// The middle of its group's formation places, unused once it's out.
    pub middle: [f32; 3],
    pub old: Option<u32>,
    /// What it was sent to do: a bit each.
    pub jobs: u32,
    /// The thing id of its home building.
    pub home: u32,
    /// The id of the escort sent with it, 0 for none.
    pub escort: u32,
    /// A sally's target and what sort of thing that is.
    pub target: Option<(u32, i32)>,
}

impl Sortie {
    pub const ATTACK: u32 = 0x10;
    pub const DEFEND: u32 = 0x20;
    pub const RECON: u32 = 0x40;
    pub const ESCORT: u32 = 0x80;
    pub const DELIVERY: u32 = 0x100;

    fn parse(cur: &mut Cursor) -> Result<Self> {
        let id = cur.u32()?;
        let version = cur.version("sortie", 0..=2)?;
        Ok(Sortie {
            id,
            version,
            planes: cur.u32s()?,
            middle: cur.f32s()?,
            old: cur.optional(version == 0, Cursor::u32)?,
            jobs: cur.u32()?,
            home: cur.u32()?,
            escort: cur.u32()?,
            target: cur.optional(version >= 2, |cur| Ok((cur.u32()?, cur.i32()?)))?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        let v = self.version;
        w.u32(self.id);
        w.u32(v);
        w.u32s("sortie's planes", &self.planes)?;
        w.f32s(&self.middle);
        w.optional(v == 0, "sortie's old u4", self.old, Writer::u32)?;
        w.u32(self.jobs);
        w.u32(self.home);
        w.u32(self.escort);
        w.optional(v >= 2, "sortie's target", self.target, |w, (id, kind)| {
            w.u32(id);
            w.i32(kind);
        })
    }
}

/// The DENIZEN_GROUPS section: the sorties under way.
impl SectionCodec for Vec<Sortie> {
    const SECTION: SectionName = SectionName::DenizenGroups;

    fn parse(data: &[u8], ctx: Context) -> Result<Self> {
        Cursor::whole_in(data, "DENIZEN_GROUPS", ctx, |cur| cur.list(Sortie::parse))
    }

    fn to_bytes(&self, ctx: Context) -> Result<Vec<u8>> {
        let mut w = Writer::new_in(ctx);
        w.list("sorties", self, |w, s| s.write(w))?;
        Ok(w.buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Command;

    fn round_trip<T: PartialEq + std::fmt::Debug>(
        value: &T,
        write: impl Fn(&T, &mut Writer) -> Result<()>,
        parse: impl Fn(&mut Cursor) -> Result<T>,
    ) {
        let mut w = Writer::default();
        write(value, &mut w).unwrap();
        let mut cur = Cursor::new(&w.buf);
        assert_eq!(&parse(&mut cur).unwrap(), value);
        assert!(cur.at_end());
    }

    fn piece(version: u32) -> FlightPiece {
        FlightPiece {
            version,
            points: [[1.0, 2.0, 3.0], [4.0; 3], [5.0; 3], [6.0, 7.0, 8.0]],
            length: 9.0,
            ground_length: (version >= 2).then_some(8.5),
            end_way: [0.0, 1.0, 0.0],
            end_speed: 6.0,
            start_speed: 5.0,
        }
    }

    #[test]
    fn planes_of_every_version_read_back_as_written() {
        for v in 0..=3 {
            let flight = (v >= 1).then(|| Flight {
                low: true,
                speed: 0.5,
                height: 1.0,
                unused: [0.0; 3],
                path: FlightPath {
                    pieces: vec![piece(1), piece(2)],
                    along: 0.25,
                    height: 15.0,
                    target_speed: 7.0,
                    length: 18.0,
                    speed: 6.5,
                    ..FlightPath::empty()
                },
                circling: false,
                old: (v < 2).then_some(3),
                sorties: [0, 0, 0],
                old2: (v < 3).then_some([1, 0]),
            });
            let aircraft = Aircraft {
                version: v,
                flight,
                updatable: Updatable { version: 1, id: 12 },
            };
            round_trip(&aircraft, Aircraft::write, Aircraft::parse);
        }
    }

    fn base() -> MindBase {
        MindBase {
            updatable: Updatable { version: 1, id: 4 },
            version: 3,
            denizen_jobs: 0,
            target: 77,
            commands: vec![Command::new("air_attack")],
            attack_target: Some(0),
            states: Some(vec!["aai_transport".into()]),
            command: Some(None),
        }
    }

    #[test]
    fn plane_minds_of_every_version_read_back_as_written() {
        for v in 0..=3 {
            let states = (v >= 1).then(|| FlightStates {
                sortie: 0,
                fly: Block {
                    activity: 2,
                    version: 1,
                    state: Fly {
                        start: true,
                        to: [1.0, 2.0, 3.0],
                        speed: 1.0,
                        old: Some([0; 5]),
                        ..Fly::default()
                    },
                },
                guard: Block::unused(0),
                recon: Block::unused(0),
                escort: Block::unused(0),
                attack: Block {
                    activity: 0,
                    version: 4,
                    state: Attack {
                        target: 9,
                        arrived: Some((false, 12.0)),
                        aim: Some((10, true, [1.0; 3])),
                        old: None,
                        part: Some(1),
                        side: Some(1),
                    },
                },
                home: Block {
                    activity: 0,
                    version: 1,
                    state: Home {
                        home: 77,
                        approach: Some(([1.0; 3], [2.0; 3], false)),
                    },
                },
                take_off: Block::unused(0),
                landing: Block::unused(0),
                waiting: Block::unused(0),
                delivery: (v >= 3).then(|| Block {
                    activity: 2,
                    version: 0,
                    state: DropRun {
                        started: true,
                        to: [5.0, 6.0],
                        short: 3.0,
                        ..DropRun::default()
                    },
                }),
            });
            let mind = AircraftMind {
                version: v,
                base: base(),
                states,
            };
            round_trip(&mind, AircraftMind::write, AircraftMind::parse);
        }
    }

    #[test]
    fn transports_of_every_version_read_back_as_written() {
        for v in 0..=6 {
            let transport = Transport {
                template: "gbr_infantry".into(),
                layout: Some(Layout {
                    id: "l".into(),
                    layout: "l".into(),
                    slots: vec!["a".into(), String::new()],
                }),
                destination: [1.0, 2.0],
                started: true,
                assigned: true,
                to_deliver: 2,
                delivered: 1,
                next_slot: 1,
                cargo_upkeep: vec![1.0, 0.0],
                summon: (v >= 3).then_some(Some([0.0, 30.0])),
                ..Transport::empty(v)
            };
            round_trip(&transport, Transport::write, Transport::parse);
        }
    }

    #[test]
    fn sorties_read_back_as_written() {
        let sorties = vec![
            Sortie {
                id: 3,
                version: 2,
                planes: vec![10, 11],
                middle: [0.0; 3],
                old: None,
                jobs: Sortie::ATTACK,
                home: 40,
                escort: 4,
                target: Some((0, -1)),
            },
            Sortie {
                id: 4,
                version: 0,
                planes: vec![12],
                middle: [1.0; 3],
                old: Some(0),
                jobs: Sortie::ESCORT,
                home: 40,
                escort: 0,
                target: None,
            },
        ];
        let data = sorties.to_bytes(Context::default()).unwrap();
        assert_eq!(
            Vec::<Sortie>::parse(&data, Context::default()).unwrap(),
            sorties
        );
        assert_eq!(
            Vec::<Sortie>::parse(&0u32.to_le_bytes(), Context::default()).unwrap(),
            vec![]
        );
    }
}
