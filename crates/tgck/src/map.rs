//! Maps (`.rmp`), laid out as [`rmp.ksy`] specifies.
//!
//! [`Map`] reads each section into a type that writes itself back, and
//! [`MapFile`] holds them all and saves the whole map.
//!
//! A type that mirrors a type of the spec names it, and its fields mean what
//! the spec says. An `Option` field is `None` exactly when the record's
//! version, or the world version, lacks it, unless its doc says otherwise.
//!
//! [`rmp.ksy`]: ../../../docs/formats/rmp.ksy

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

mod actor;
mod ai;
mod bookkeeping;
mod file;
mod flight;
mod header;
mod mind;
mod misc;
mod objectives;
mod organization;
mod players;
mod scenery;
mod triggers;

pub use actor::{
    Actor, Body, COMPONENTS, City, Component, Construction, Denizen, DenizenItem, Experience, Hq,
    HqAttachment, Mover, MoverFall, Projectile, Properties, Property, STATES, State, Supply,
    Trailer, TrailerLists, Updatable, Upgrade,
};
pub use ai::{AiBlock, AiBlockLink, AiBlockSide, AiData, AiMap, AiRegion, ShoreMesh, ShoreTile};
pub use bookkeeping::{IdManager, Updatables, Update, UpdateQueue};
pub use file::MapFile;
use file::SectionName;
pub use flight::{
    Aircraft, AircraftMind, Attack, Block, DropRun, Escort, Flight, FlightPath, FlightPiece,
    FlightStates, Fly, Guard, Home, Landing, Layout, Recon, Sortie, TakeOff, Transport,
};
pub use header::{
    KingdomSetup, MapHeader, Player, Rule, RuleValue, TeamSetup, WorldCreator, WorldParameters,
    WorldRules,
};
pub use mind::{
    ACTIVE, Blocked, Command, ElementMind, ElementMindRest, Mind, MindBase, MovePath, NO_FACING,
    OrganizationMind, OrganizationMindRest, PathPoint,
};
pub use misc::{GameCounter, MiscData, UsedName};
pub use objectives::{Objective, Objectives};
pub use organization::{Damage, DamageTail, ElementState, Fighting, Organization, Position};
pub use players::{
    Ability, Faction, Favorites, Kingdom, KingdomStats, Kingdoms, Relation, RestrictionGroup,
    RestrictionGroups, SavedGroup, Snapshot, Team, Totals, World,
};
pub use scenery::{ReactiveScenery, Topple, ToppleState};
pub use triggers::{Element, LOCALIZED_STRING, Parameter, Trigger, Triggers, Value};

use crate::container::{Container, Section};
use crate::{Context, Cursor, Error, Field, Result, Writer};

/// World units between adjacent height-map vertices.
pub const CELL_SIZE: f32 = (1 << RESOLUTION_BITS) as f32;

/// The `resolution_bits` of maps whose grid is [`CELL_SIZE`] apart.
pub const RESOLUTION_BITS: u32 = 1;

/// A section's decoded contents, which read and write themselves in the
/// [`Context`] of their map.
trait SectionCodec: Sized {
    /// The section it's decoded from.
    const SECTION: SectionName;
    /// Whether its layout follows the world version, so that [`Map`] reads
    /// GWORLD for it only if it does.
    const IN_WORLD: bool = false;
    /// Whether it's laid out differently in a saved game, so that [`Map`]
    /// reads MAP_HEADER for it only if it is.
    const IN_SAVE: bool = false;

    fn parse(data: &[u8], ctx: Context) -> Result<Self>;
    fn to_bytes(&self, ctx: Context) -> Result<Vec<u8>>;
}

pub struct Map<R> {
    container: Container<R>,
    /// [`Map::world_version`] once read, so the accessors that need it
    /// don't each inflate GWORLD.
    world_version: Option<u32>,
    /// [`Map::saved_game`] once read.
    saved: Option<bool>,
    /// [`Map::strings`] once read, so that looking up several ids inflates
    /// MAPSTRINGS once.
    strings: Option<String>,
}

impl Map<BufReader<File>> {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::new(BufReader::new(File::open(path)?))
    }
}

impl<R: Read + Seek> Map<R> {
    pub fn new(reader: R) -> Result<Self> {
        let container = Container::new(reader)?;
        container.require(SectionName::MapHeader.name())?;
        Ok(Map {
            container,
            world_version: None,
            saved: None,
            strings: None,
        })
    }

    pub fn sections(&self) -> &[Section] {
        &self.container.sections
    }

    pub fn read_section(&mut self, section: &Section) -> Result<Vec<u8>> {
        self.container.read_section(section)
    }

    fn read(&mut self, section: SectionName) -> Result<Vec<u8>> {
        self.container.read_named(section.name())
    }

    /// The section `T` is decoded from, read in as much of the map's
    /// [`Context`] as `T` needs.
    fn section<T: SectionCodec>(&mut self) -> Result<T> {
        let world_version = T::IN_WORLD.then(|| self.world_version()).transpose()?;
        let saved = T::IN_SAVE && self.saved_game()?;
        T::parse(
            &self.read(T::SECTION)?,
            Context {
                saved,
                world_version,
            },
        )
    }

    pub fn height_map(&mut self) -> Result<HeightMap> {
        self.section()
    }

    pub fn mountain_height_map(&mut self) -> Result<MountainHeightMap> {
        self.section()
    }

    pub fn terrain(&mut self) -> Result<Terrain> {
        self.section()
    }

    pub fn things(&mut self) -> Result<Vec<Thing>> {
        self.thing_list(SectionName::Things, SectionName::ThingsIndex)
    }

    /// None if the map is older than the sections.
    pub fn used_required_objects(&mut self) -> Result<Option<Vec<Thing>>> {
        // Either without the other is an error, which reading both reports.
        let pair = [
            SectionName::UsedRequiredObjects,
            SectionName::UsedRequiredObjectsIndex,
        ];
        if pair
            .iter()
            .all(|s| self.container.section(s.name()).is_none())
        {
            return Ok(None);
        }
        let [data, index] = pair;
        self.thing_list(data, index).map(Some)
    }

    /// The things in the `data` section, sized by the `index` section.
    fn thing_list(&mut self, data: SectionName, index: SectionName) -> Result<Vec<Thing>> {
        let ctx = Context::world(self.world_version()?, self.saved_game()?);
        let index = self.read(index)?;
        let bytes = self.read(data)?;
        parse_things(data.name(), &index, &bytes, ctx)
    }

    /// The world version, which decides the layout of some sections;
    /// range-checked as [`World::parse`] does.
    pub fn world_version(&mut self) -> Result<u32> {
        if let Some(version) = self.world_version {
            return Ok(version);
        }
        let version = Cursor::new(&self.read(SectionName::World)?)
            .version("world", 0..=World::MAX_VERSION)?;
        self.world_version = Some(version);
        Ok(version)
    }

    /// Whether this is a saved game rather than a map, as MAP_HEADER's
    /// rules say.
    pub fn saved_game(&mut self) -> Result<bool> {
        if let Some(saved) = self.saved {
            return Ok(saved);
        }
        let header = self.read(SectionName::MapHeader)?;
        let saved = MapHeader::read_start(&mut Cursor::new(&header))?
            .1
            .saved_game();
        self.saved = Some(saved);
        Ok(saved)
    }

    pub fn world(&mut self) -> Result<World> {
        let world: World = self.section()?;
        self.world_version = Some(world.version);
        Ok(world)
    }

    pub fn ids(&mut self) -> Result<IdManager> {
        self.section()
    }

    pub fn updatables(&mut self) -> Result<Updatables> {
        self.section()
    }

    pub fn restriction_groups(&mut self) -> Result<RestrictionGroups> {
        self.section()
    }

    pub fn rules(&mut self) -> Result<WorldRules> {
        self.section()
    }

    pub fn misc_data(&mut self) -> Result<MiscData> {
        self.section()
    }

    /// The map resource's data version (MAP).
    pub fn data_version(&mut self) -> Result<u32> {
        self.section()
    }

    /// The sorties under way (DENIZEN_GROUPS).
    pub fn sorties(&mut self) -> Result<Vec<Sortie>> {
        self.section()
    }

    pub fn teams(&mut self) -> Result<Vec<Option<Team>>> {
        self.section()
    }

    pub fn kingdoms(&mut self) -> Result<Kingdoms> {
        self.section()
    }

    pub fn header(&mut self) -> Result<MapHeader> {
        let header: MapHeader = self.section()?;
        self.saved = Some(header.rules.saved_game());
        Ok(header)
    }

    pub fn objectives(&mut self) -> Result<Objectives> {
        self.section()
    }

    pub fn triggers(&mut self) -> Result<Triggers> {
        self.section()
    }

    pub fn sun(&mut self) -> Result<Sun> {
        self.section()
    }

    /// The MAPSTRINGS section's bytes.
    pub fn string_table(&mut self) -> Result<Vec<u8>> {
        // A saved game keeps its text beside each id instead.
        if self
            .container
            .section(SectionName::Strings.name())
            .is_none()
            && self.saved_game()?
        {
            return Ok(Vec::new());
        }
        self.read(SectionName::Strings)
    }

    /// The map's string table as text.
    pub fn strings(&mut self) -> Result<String> {
        self.read_strings().map(str::to_owned)
    }

    fn read_strings(&mut self) -> Result<&str> {
        if self.strings.is_none() {
            let bytes = self.string_table()?;
            self.strings = Some(<String as SectionCodec>::parse(&bytes, Context::default())?);
        }
        Ok(self.strings.as_deref().unwrap_or_default())
    }

    /// The text a string id stands for in [`Map::strings`]; `None` where the
    /// map doesn't define it.
    pub fn string(&mut self, id: &str) -> Result<Option<String>> {
        let text = self
            .read_strings()?
            .lines()
            .filter_map(|l| l.trim().split_once('='))
            .find(|(key, _)| key.trim() == id)
            .map(|(_, text)| {
                let text = text.trim();
                let text = text.strip_prefix('"').unwrap_or(text);
                text.strip_suffix('"').unwrap_or(text).to_string()
            });
        Ok(text)
    }
}

/// A `height_map` of `rmp.ksy`.
#[derive(Debug, Clone)]
pub struct HeightMap {
    pub version: u32,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub resolution_bits: u32,
    /// Vertices per side.
    pub side: usize,
    pub heights: Vec<f32>,
    pub layer: Vec<u8>,
}

impl SectionCodec for HeightMap {
    const SECTION: SectionName = SectionName::HeightMap;

    fn parse(data: &[u8], ctx: Context) -> Result<Self> {
        Cursor::whole_in(data, "height map", ctx, HeightMap::read)
    }

    fn to_bytes(&self, ctx: Context) -> Result<Vec<u8>> {
        let count = self.heights.len();
        if self.side * self.side != count || self.layer.len() != count {
            return Err(Error::Unwritable(format!(
                "height map of side {} with {count} heights and {} layer bytes",
                self.side,
                self.layer.len()
            )));
        }
        let mut w = Writer::new_in(ctx);
        self.write(&mut w)?;
        Ok(w.buf)
    }
}

impl HeightMap {
    fn read(cur: &mut Cursor) -> Result<Self> {
        let version = cur.u32()?;
        let min = cur.f32()?;
        let max = cur.f32()?;
        let default = cur.f32()?;
        let resolution_bits = cur.u32()?;
        let heights = cur.list(Cursor::f32)?;
        let count = heights.len();
        let side = square_side("height map", "vertices", count)?;
        let layer = cur.bytes(count)?.to_vec();
        Ok(HeightMap {
            version,
            min,
            max,
            default,
            resolution_bits,
            side,
            heights,
            layer,
        })
    }

    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.heights[y * self.side + x]
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(self.version);
        w.f32(self.min);
        w.f32(self.max);
        w.f32(self.default);
        w.u32(self.resolution_bits);
        w.f32_list("heights", &self.heights)?;
        w.bytes(&self.layer);
        Ok(())
    }
}

/// The MOUNTAIN_HEIGHT_MAP section.
#[derive(Debug, Clone)]
pub struct MountainHeightMap {
    pub map: HeightMap,
    /// Whether the world was saved mid-cutscene; None before world version
    /// 10.
    pub cutscene_mode: Option<bool>,
}

impl MountainHeightMap {
    /// The world version from which the section ends with the
    /// cutscene-mode flag.
    const CUTSCENE_WORLD_VERSION: u32 = 10;
}

impl SectionCodec for MountainHeightMap {
    const SECTION: SectionName = SectionName::MountainHeightMap;
    const IN_WORLD: bool = true;

    fn parse(data: &[u8], ctx: Context) -> Result<Self> {
        let has_flag = ctx.world_version() >= Self::CUTSCENE_WORLD_VERSION;
        Cursor::whole_in(data, "MOUNTAIN_HEIGHT_MAP", ctx, |cur| {
            Ok(MountainHeightMap {
                map: HeightMap::read(cur)?,
                cutscene_mode: cur.optional(has_flag, |cur| cur.bool("cutscene mode"))?,
            })
        })
    }

    fn to_bytes(&self, ctx: Context) -> Result<Vec<u8>> {
        let mut w = Writer::new_in(ctx);
        let has_flag = w.world_version() >= Self::CUTSCENE_WORLD_VERSION;
        self.map.write(&mut w)?;
        w.optional(has_flag, "cutscene mode", self.cutscene_mode, Writer::bool)?;
        Ok(w.buf)
    }
}

/// The MAPSTRINGS section's text, one character per byte.
impl SectionCodec for String {
    const SECTION: SectionName = SectionName::Strings;

    fn parse(data: &[u8], _: Context) -> Result<Self> {
        // Windows-1252 in practice; Latin-1 is identical for everything but 0x80..0x9F.
        Ok(data.iter().map(|&b| b as char).collect())
    }

    fn to_bytes(&self, _: Context) -> Result<Vec<u8>> {
        self.chars()
            .map(|c| u8::try_from(c).map_err(|_| Error::Unwritable(format!("{c:?} in MAPSTRINGS"))))
            .collect()
    }
}

/// The TERRAIN section, the `terrain` of `rmp.ksy`.
#[derive(Debug, Clone)]
pub struct Terrain {
    pub version: u32,
    pub resolution_bits: u32,
    pub biome: String,
    pub names: Vec<String>,
    /// Tiles per side.
    pub side: usize,
    pub tiles: Vec<Tile>,
    pub ai_map: Option<AiMap>,
    pub shore_mesh: Option<ShoreMesh>,
}

/// A `tile` of `rmp.ksy`, whatever its version; a field the version lacks
/// is 0. `padding` and `unused` are kept only so the tile saves unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    /// Index into [`Terrain::names`].
    pub terrain: u16,
    pub water_body: u8,
    pub flags: u8,
    pub seen_by: u16,
    pub padding: u8,
    pub unused: u8,
}

impl Terrain {
    /// The newest version the game reads.
    const MAX_VERSION: u32 = 7;
    /// The first version whose tiles take 8 bytes.
    const WIDE_TILE_VERSION: u32 = 7;

    pub fn at(&self, x: usize, y: usize) -> &Tile {
        &self.tiles[y * self.side + x]
    }

    pub fn name_of(&self, tile: &Tile) -> &str {
        &self.names[tile.terrain as usize]
    }
}

impl SectionCodec for Terrain {
    const SECTION: SectionName = SectionName::Terrain;

    fn parse(data: &[u8], ctx: Context) -> Result<Self> {
        Cursor::whole_in(data, "TERRAIN", ctx, |cur| {
            let version = cur.version("TERRAIN", 0..=Self::MAX_VERSION)?;
            let resolution_bits = cur.u32()?;
            let biome = cur.string()?;
            let names = cur.strings()?;
            let count = cur.u32()? as usize;
            let side = square_side("TERRAIN", "tiles", count)?;
            let size = cur.u32()? as usize;
            let expected = tile_size(version);
            if size != expected {
                return Err(Error::Corrupt(format!(
                    "TERRAIN v{version} tile size {size}, expected {expected}"
                )));
            }
            let raw = cur.bytes(count * size)?;
            let tiles: Vec<Tile> = raw
                .chunks_exact(size)
                .map(|t| {
                    let u16_at = |o: usize| {
                        t.get(o..o + 2)
                            .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
                    };
                    if version >= Self::WIDE_TILE_VERSION {
                        Tile {
                            terrain: u16_at(0),
                            seen_by: u16_at(2),
                            water_body: t[4],
                            padding: t[5],
                            flags: t[6],
                            unused: t[7],
                        }
                    } else {
                        // Older tiles hold the same fields in a different order.
                        Tile {
                            terrain: t[0] as u16,
                            flags: t[1],
                            seen_by: u16_at(2),
                            water_body: t.get(4).copied().unwrap_or(0),
                            padding: t.get(5).copied().unwrap_or(0),
                            unused: 0,
                        }
                    }
                })
                .collect();
            if let Some(i) = tiles.iter().position(|t| t.terrain as usize >= names.len()) {
                return Err(Error::Corrupt(format!(
                    "tile {i} uses terrain {} of {}",
                    tiles[i].terrain,
                    names.len()
                )));
            }
            let ai_map = cur.optional(version >= 2, AiMap::parse)?;
            let shore_mesh = cur.optional(version >= 6, ShoreMesh::parse)?;
            Ok(Terrain {
                version,
                resolution_bits,
                biome,
                names,
                side,
                tiles,
                ai_map,
                shore_mesh,
            })
        })
    }

    fn to_bytes(&self, ctx: Context) -> Result<Vec<u8>> {
        let mut w = Writer::new_in(ctx);
        w.u32(self.version);
        w.u32(self.resolution_bits);
        w.string(&self.biome)?;
        w.strings("names", &self.names)?;
        let size = tile_size(self.version);
        w.count("tiles", self.tiles.len())?;
        w.u32(size as u32);
        for t in &self.tiles {
            if self.version >= Self::WIDE_TILE_VERSION {
                w.u16(t.terrain);
                w.u16(t.seen_by);
                w.bytes(&[t.water_body, t.padding, t.flags, t.unused]);
                continue;
            }
            let terrain = u8::try_from(t.terrain).map_err(|_| {
                Error::Unwritable(format!("terrain {} in a v{} tile", t.terrain, self.version))
            })?;
            let mut tile = [terrain, t.flags, 0, 0, t.water_body, t.padding];
            tile[2..4].copy_from_slice(&t.seen_by.to_le_bytes());
            w.bytes(&tile[..size]);
        }
        w.optional(self.version >= 2, "AI map", self.ai_map.as_ref(), |w, m| {
            m.write(w)
        })?;
        w.optional(
            self.version >= 6,
            "shore mesh",
            self.shore_mesh.as_ref(),
            |w, m| m.write(w),
        )?;
        Ok(w.buf)
    }
}

/// Bytes per TERRAIN tile in a version.
/// The side of a square grid of `count` cells.
fn square_side(what: &str, cells: &str, count: usize) -> Result<usize> {
    let side = count.isqrt();
    if side * side != count {
        return Err(Error::Corrupt(format!(
            "{what} has {count} {cells}, not a square"
        )));
    }
    Ok(side)
}

fn tile_size(version: u32) -> usize {
    match version {
        Terrain::WIDE_TILE_VERSION.. => 8,
        5..=6 => 6,
        4 => 4,
        _ => 2,
    }
}

/// The SUN section, the `sun` of `rmp.ksy`.
#[derive(Debug, Clone)]
pub struct Sun {
    pub version: u32,
    pub updatable: Updatable,
    /// In map coordinates, z up.
    pub direction: [f32; 3],
    pub diffuse: [f32; 3],
    pub ambient: [f32; 3],
    pub specular: [f32; 3],
    pub target_diffuse: [f32; 3],
    pub target_ambient: [f32; 3],
    pub target_specular: [f32; 3],
    pub color_fade_time: f32,
    pub dimmer: f32,
    pub target_dimmer: f32,
    pub dimmer_fade_time: f32,
    pub last_update_time: f32,
    /// The letterbox, then the screen fade.
    pub overlays: Option<[Overlay; 2]>,
}

/// An `overlay` of `rmp.ksy`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Overlay {
    pub on: bool,
    pub start: f32,
    pub duration: f32,
}

impl Sun {
    const MAX_VERSION: u32 = 2;
}

impl SectionCodec for Sun {
    const SECTION: SectionName = SectionName::Sun;

    fn parse(data: &[u8], ctx: Context) -> Result<Self> {
        Cursor::whole_in(data, "SUN", ctx, |cur| {
            let version = cur.version("sun", 0..=Self::MAX_VERSION)?;
            Ok(Sun {
                version,
                updatable: Updatable::parse(cur)?,
                direction: cur.f32s()?,
                diffuse: cur.f32s()?,
                ambient: cur.f32s()?,
                specular: cur.f32s()?,
                target_diffuse: cur.f32s()?,
                target_ambient: cur.f32s()?,
                target_specular: cur.f32s()?,
                color_fade_time: cur.f32()?,
                dimmer: cur.f32()?,
                target_dimmer: cur.f32()?,
                dimmer_fade_time: cur.f32()?,
                last_update_time: cur.f32()?,
                overlays: cur.optional(version >= 1, |cur| {
                    Ok([Overlay::parse(cur)?, Overlay::parse(cur)?])
                })?,
            })
        })
    }

    fn to_bytes(&self, ctx: Context) -> Result<Vec<u8>> {
        let mut w = Writer::new_in(ctx);
        w.u32(self.version);
        self.updatable.write(&mut w)?;
        for v in [
            self.direction,
            self.diffuse,
            self.ambient,
            self.specular,
            self.target_diffuse,
            self.target_ambient,
            self.target_specular,
        ] {
            w.f32s(&v);
        }
        w.f32s(&[
            self.color_fade_time,
            self.dimmer,
            self.target_dimmer,
            self.dimmer_fade_time,
            self.last_update_time,
        ]);
        w.optional(
            self.version >= 1,
            "sun overlays",
            self.overlays,
            |w, overlays| {
                for o in overlays {
                    w.bool(o.on);
                    w.f32(o.start);
                    w.f32(o.duration);
                }
            },
        )?;
        Ok(w.buf)
    }
}

impl Overlay {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        Ok(Overlay {
            on: cur.bool("overlay flag")?,
            start: cur.f32()?,
            duration: cur.f32()?,
        })
    }
}

/// A `thing` record of `rmp.ksy`: its head, placement and detail.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    pub head: Head,
    pub placement: Placement,
    pub detail: Detail,
}

/// A `placement` of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub scale: f32,
    pub variation: i32,
    pub seen_by: u16,
    /// What each kingdom slot remembers of it under the fog, if anything;
    /// empty in a map.
    pub remembered: Vec<Option<Remembered>>,
}

/// A `remembered_view` of `rmp.ksy`: the picture of a thing a kingdom keeps
/// once it has lost sight of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Remembered {
    /// The game time it was taken.
    pub time: f32,
    pub name: String,
    pub position: [f32; 2],
    pub template: String,
    /// The thing id of the kingdom that owned it.
    pub owner: u32,
    pub look: i32,
    pub health: f32,
    pub max_health: f32,
    pub running: u8,
    pub progress: f32,
    pub flags: u32,
}

const REMEMBERED_VERSION: u32 = 4;

impl Remembered {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        cur.expect("remembered view version", REMEMBERED_VERSION)?;
        Ok(Remembered {
            time: cur.f32()?,
            name: cur.string()?,
            position: cur.f32s()?,
            template: cur.string()?,
            owner: cur.u32()?,
            look: cur.i32()?,
            health: cur.f32()?,
            max_health: cur.f32()?,
            running: cur.u8()?,
            progress: cur.f32()?,
            flags: cur.u32()?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(REMEMBERED_VERSION);
        w.f32(self.time);
        w.string(&self.name)?;
        w.f32s(&self.position);
        w.string(&self.template)?;
        w.u32(self.owner);
        w.i32(self.look);
        w.f32(self.health);
        w.f32(self.max_health);
        w.u8(self.running);
        w.f32(self.progress);
        w.u32(self.flags);
        Ok(())
    }
}

/// The [`Head::class`] of plain scenery, such as rocks and street lights,
/// whose record has no detail.
pub const SCENERY: u32 = 2;
/// The [`Head::class`] of actors: units, buildings, herds, roads and other
/// things made of components.
pub const ACTOR: u32 = 3;
/// The [`Head::class`] of kingdoms.
pub const KINGDOM: u32 = 4;
/// The [`Head::class`] of teams.
pub const TEAM: u32 = 5;
/// The [`Head::class`] of areas.
pub const AREA: u32 = 6;
/// The [`Head::class`] of cameras.
pub const CAMERA: u32 = 7;
/// The [`Head::class`] of scenery that stirs or topples as units pass.
pub const REACTIVE_SCENERY: u32 = 9;

/// The class-specific rest of a [`Thing`]'s record.
#[derive(Debug, Clone, PartialEq)]
pub enum Detail {
    /// The detail of a class that adds nothing, such as [`SCENERY`].
    None,
    Actor(Actor),
    Area(Area),
    Camera(Camera),
    ReactiveScenery(ReactiveScenery),
    /// Not decoded.
    Raw(Vec<u8>),
}

/// The `area` detail of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub version: u32,
    /// `None` where the record leaves the id out, whatever its version.
    pub id: Option<u32>,
    pub name: String,
    pub shape: u32,
    pub radius: f32,
    pub bounds: [f32; 4],
    /// Each `area_occupant`'s thing id and scratch byte.
    pub inside: Vec<(u32, u8)>,
}

/// The `camera` detail of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Camera {
    pub version: u32,
    pub name: String,
    /// In a saved game, the text a version 1 camera's `name` stood for;
    /// later versions' names are plain.
    pub name_text: Option<String>,
    pub zoom: f32,
}

/// The version DYNAMIC_THINGS records are written in.
const THINGS_VERSION: u32 = 11;
/// The version a thing record's head holds, unlike [`THINGS_VERSION`] for
/// the whole list.
const THING_RECORD_VERSION: u32 = 2;
/// The version of a thing record's placement fields.
const PLACEMENT_VERSION: u32 = 5;
/// The version that follows an area's id.
const AREA_ID_VERSION: u32 = 2;
/// The bytes of an area's `shape`, `radius` and `bounds`.
const AREA_OUTLINE_LEN: usize = 24;
/// The bytes of an `area_occupant`.
const AREA_OCCUPANT_LEN: usize = 5;

/// Reads a thing list from its `{name}_INDEX` and `{name}` sections.
fn parse_things(name: &str, index: &[u8], data: &[u8], ctx: Context) -> Result<Vec<Thing>> {
    let index_name = format!("{name}_INDEX");
    // Each thing has its size in the index.
    let sizes = Cursor::whole(index, &index_name, |idx| {
        idx.expect(&format!("{index_name} data version"), 0)?;
        idx.u32s()
    })?;
    Cursor::whole(data, name, |cur| {
        cur.expect(&format!("{name} data version"), 0)?;
        cur.expect(&format!("{name} version"), THINGS_VERSION)?;
        sizes
            .iter()
            .enumerate()
            .map(|(i, &size)| {
                Thing::parse(cur.bytes(size as usize)?, ctx).map_err(|e| match e {
                    Error::Corrupt(m) => Error::Corrupt(format!("thing {i}: {m}")),
                    e => e,
                })
            })
            .collect()
    })
}

/// The DYNAMIC_THINGS_INDEX and DYNAMIC_THINGS sections holding `things`, or
/// the like pair of USED_REQUIRED_OBJECTS sections.
fn write_things(things: &[Thing], ctx: Context) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut data = Writer::new_in(ctx);
    data.u32(0);
    data.u32(THINGS_VERSION);
    let mut sizes = Vec::with_capacity(things.len());
    for thing in things {
        let start = data.buf.len();
        thing.write(&mut data, ReadAs::Listed)?;
        let size = data.buf.len() - start;
        sizes.push(
            u32::try_from(size).map_err(|_| {
                Error::Unwritable(format!("thing {} of {size} bytes", thing.head.id))
            })?,
        );
    }
    let mut index = Writer::new_in(ctx);
    index.u32(0);
    index.u32s("things", &sizes)?;
    Ok((index.buf, data.buf))
}

/// A `thing_head` of `rmp.ksy`.
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    pub template: String,
    /// Decides a [`Thing`]'s [`Detail`].
    pub class: u32,
    pub id: u32,
    pub name: String,
    /// The game time it was made in play; 0 for one the map placed.
    pub created: f32,
    pub position: [f32; 3],
    pub facing: [f32; 3],
    pub flags: u32,
}

impl Head {
    /// The one of `flags` that marks a thing no player commands.
    pub const UNCOMMANDED: u32 = 1 << 2;
}

impl Placement {
    pub(super) fn parse(rec: &mut Cursor) -> Result<Self> {
        rec.expect("placement version", PLACEMENT_VERSION)?;
        let scale = rec.f32()?;
        let variation = rec.i32()?;
        rec.expect("placement's actor", 0)?;
        let seen_by = rec.u16()?;
        let remembered = rec.slots("remembered view", |cur, _| Remembered::parse(cur))?;
        Ok(Placement {
            scale,
            variation,
            seen_by,
            remembered,
        })
    }

    pub(super) fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(PLACEMENT_VERSION);
        w.f32(self.scale);
        w.i32(self.variation);
        w.u32(0);
        w.u16(self.seen_by);
        w.slots("remembered views", &self.remembered, |w, view, _| {
            view.write(w)
        })
    }
}

impl Head {
    fn parse(rec: &mut Cursor) -> Result<Self> {
        let template = rec.string()?;
        let class = rec.u32()?;
        let id = rec.u32()?;
        rec.expect("thing version", THING_RECORD_VERSION)?;
        let name = rec.string()?;
        Ok(Head {
            template,
            class,
            id,
            name,
            created: rec.f32()?,
            position: rec.f32s()?,
            facing: rec.f32s()?,
            flags: rec.u32()?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        w.string(&self.template)?;
        w.u32(self.class);
        w.u32(self.id);
        w.u32(THING_RECORD_VERSION);
        w.string(&self.name)?;
        w.f32(self.created);
        w.f32s(&self.position);
        w.f32s(&self.facing);
        w.u32(self.flags);
        Ok(())
    }
}

impl Thing {
    fn parse(record: &[u8], ctx: Context) -> Result<Self> {
        let mut rec = Cursor::new_in(record, ctx);
        let mut thing = Thing::parse_shared(&mut rec)?;
        thing.detail = Detail::parse(thing.head.class, rec.rest(), ctx)?;
        Ok(thing)
    }

    /// An organization's member, whose record has no length: only actors'
    /// can be told where they end.
    fn parse_member(rec: &mut Cursor, depth: u32) -> Result<Self> {
        let mut thing = Thing::parse_shared(rec)?;
        if thing.head.class != ACTOR {
            return Err(Error::Corrupt(format!(
                "member of class {}",
                thing.head.class
            )));
        }
        thing.detail = Detail::Actor(Actor::parse_nested(rec, depth)?);
        Ok(thing)
    }

    /// The fields every class has, leaving the detail empty.
    fn parse_shared(rec: &mut Cursor) -> Result<Self> {
        Ok(Thing {
            head: Head::parse(rec)?,
            placement: Placement::parse(rec)?,
            detail: Detail::Raw(Vec::new()),
        })
    }

    /// Writes the record, refusing one that wouldn't read back as it is:
    /// whatever reads it decides from the class what the detail is.
    fn write(&self, w: &mut Writer, read_as: ReadAs) -> Result<()> {
        let fits = match read_as {
            ReadAs::Listed => self.detail.fits(self.head.class),
            ReadAs::Member => self.head.class == ACTOR && self.actor().is_some(),
        };
        if !fits {
            return Err(Error::Unwritable(format!(
                "thing {} of class {} with a detail it isn't read with",
                self.head.id, self.head.class
            )));
        }
        self.head.write(w)?;
        self.placement.write(w)?;
        self.detail.write(w)
    }

    /// The actor this thing is, if it's one.
    pub fn actor(&self) -> Option<&Actor> {
        match &self.detail {
            Detail::Actor(actor) => Some(actor),
            _ => None,
        }
    }

    /// [`Thing::actor`], mutably.
    pub fn actor_mut(&mut self) -> Option<&mut Actor> {
        match &mut self.detail {
            Detail::Actor(actor) => Some(actor),
            _ => None,
        }
    }

    /// The organization this thing is, if its record holds one.
    pub fn organization(&self) -> Option<&Organization> {
        self.actor()?.organization()
    }

    /// The members of the organization this thing is; none if it isn't one.
    pub fn members(&self) -> &[Thing] {
        self.organization().map_or(&[], |o| &o.members)
    }

    /// The members of the organization this thing is, if it's one.
    pub fn members_mut(&mut self) -> Option<&mut Vec<Thing>> {
        Some(&mut self.actor_mut()?.organization_mut()?.members)
    }

    /// The id of the trailer this thing tows, if it tows one.
    pub fn towed(&self) -> Option<u32> {
        self.actor()?.towed()
    }

    /// The experience this thing has earned, if its record holds any.
    pub fn experience(&self) -> Option<f32> {
        self.actor()?.experience()
    }

    /// Which of its nation's division badges this thing wears as an HQ.
    pub fn hq_badge(&self) -> Option<i32> {
        self.actor()?.hq_badge()
    }

    /// The ids of the organizations in this thing's places as an HQ.
    pub fn hq_organizations(&self) -> Option<Vec<u32>> {
        self.actor()?.hq_organizations()
    }
}

/// Declares the classes whose detail decodes, by class and [`Detail`]
/// variant, so that reading, writing and [`DECODED_CLASSES`] can't
/// disagree. The first adds nothing to a thing's record.
macro_rules! details {
    ($empty:ident => $none:ident, $($class:ident => $variant:ident,)*) => {
        /// The classes [`Detail::parse`] decodes a detail for.
        const DECODED_CLASSES: [u32; [$empty, $($class,)*].len()] = [$empty, $($class,)*];

        impl Detail {
            fn parse(class: u32, data: &[u8], ctx: Context) -> Result<Self> {
                Cursor::whole_in(data, "thing record", ctx, |cur| {
                    Ok(match class {
                        $empty => Detail::$none,
                        $($class => Detail::$variant(DecodeDetail::decode(cur)?),)*
                        _ => Detail::Raw(cur.rest().to_vec()),
                    })
                })
            }

            fn write(&self, w: &mut Writer) -> Result<()> {
                match self {
                    Detail::$none => Ok(()),
                    $(Detail::$variant(d) => d.encode(w),)*
                    Detail::Raw(raw) => {
                        w.bytes(raw);
                        Ok(())
                    }
                }
            }

            /// The class a decoded detail is read for; `None` for [`Detail::Raw`].
            fn class(&self) -> Option<u32> {
                match self {
                    Detail::$none => Some($empty),
                    $(Detail::$variant(_) => Some($class),)*
                    Detail::Raw(_) => None,
                }
            }
        }
    };
}

details! {
    SCENERY => None,
    ACTOR => Actor,
    AREA => Area,
    CAMERA => Camera,
    REACTIVE_SCENERY => ReactiveScenery,
}

/// A thing's detail that decodes into a type of its own.
trait DecodeDetail: Sized {
    fn decode(cur: &mut Cursor) -> Result<Self>;
    fn encode(&self, w: &mut Writer) -> Result<()>;
}

impl DecodeDetail for Actor {
    fn decode(cur: &mut Cursor) -> Result<Self> {
        Actor::parse_whole(cur)
    }
    fn encode(&self, w: &mut Writer) -> Result<()> {
        self.write(w)
    }
}

/// Implements [`DecodeDetail`] for details read without the world version.
macro_rules! decode_detail_plain {
    ($($ty:ty),*) => {$(
        impl DecodeDetail for $ty {
            fn decode(cur: &mut Cursor) -> Result<Self> {
                <$ty>::parse(cur)
            }
            fn encode(&self, w: &mut Writer) -> Result<()> {
                self.write(w)
            }
        }
    )*};
}

decode_detail_plain!(Area, Camera, ReactiveScenery);

impl Detail {
    /// Whether it's the detail a listed thing of `class` is read with, so
    /// what's written reads back the same.
    fn fits(&self, class: u32) -> bool {
        self.class()
            .map_or(!DECODED_CLASSES.contains(&class), |c| c == class)
    }
}

impl Area {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        let has_id = Self::has_id(cur.clone());
        let version = cur.u32()?;
        let id = if has_id {
            let id = cur.u32()?;
            cur.expect("area id version", AREA_ID_VERSION)?;
            Some(id)
        } else {
            None
        };
        Ok(Area {
            version,
            id,
            name: cur.string()?,
            shape: cur.u32()?,
            radius: cur.f32()?,
            bounds: cur.f32s()?,
            inside: cur.list(|c| Ok((c.u32()?, c.u8()?)))?,
        })
    }

    /// Whether the record at `cur` holds an id. Tests for the id's layout
    /// rather than its absence, as an id's low half can pass for the name's
    /// length without it.
    fn has_id(mut cur: Cursor) -> bool {
        let mut fits = || -> Result<bool> {
            let _version = cur.u32()?;
            let _id = cur.u32()?;
            if cur.u32()? != AREA_ID_VERSION {
                return Ok(false);
            }
            // Skipped rather than decoded, so that a name that isn't valid
            // UTF-16 still tells the layouts apart.
            let name_len = cur.u16()?;
            cur.bytes(usize::from(name_len) * 2)?;
            cur.bytes(AREA_OUTLINE_LEN)?;
            let inside = cur.u32()? as usize;
            Ok(inside.checked_mul(AREA_OCCUPANT_LEN) == Some(cur.remaining()))
        };
        fits().unwrap_or(false)
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(self.version);
        if let Some(id) = self.id {
            w.u32(id);
            w.u32(AREA_ID_VERSION);
        }
        w.string(&self.name)?;
        w.u32(self.shape);
        w.f32(self.radius);
        w.f32s(&self.bounds);
        w.list("inside", &self.inside, |w, &(thing, scratch)| {
            w.u32(thing);
            w.u8(scratch);
            Ok(())
        })
    }
}

impl Camera {
    fn parse(cur: &mut Cursor) -> Result<Self> {
        // Version 0 holds other fields; no shipped map has one.
        let version = cur.version("camera", 1..=2)?;
        let name = cur.string()?;
        let name_text = match version {
            1 => cur.shown(&name)?,
            _ => None,
        };
        Ok(Camera {
            version,
            name,
            name_text,
            zoom: cur.f32()?,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(self.version);
        w.string(&self.name)?;
        w.shown(&self.name, self.name_text.as_deref())?;
        w.f32(self.zoom);
        Ok(())
    }
}

/// What reads a thing's record back, which decides what its detail must be.
#[derive(Debug, Clone, Copy)]
pub(super) enum ReadAs {
    /// A thing list's record, whose class picks its detail.
    Listed,
    /// An organization's member, which must be an actor.
    Member,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{build_container, string};
    use std::io;

    #[test]
    fn round_trips_remembered_views() {
        let placement = Placement {
            scale: 1.0,
            variation: -1,
            seen_by: 0b101,
            remembered: vec![
                None,
                Some(Remembered {
                    time: 61.5,
                    name: "Tree (Pine)".into(),
                    position: [10.0, 20.0],
                    template: "desert_trees".into(),
                    owner: 0,
                    look: 2,
                    health: 100.0,
                    max_health: 100.0,
                    running: 0,
                    progress: 1.0,
                    flags: 0,
                }),
            ],
        };
        let mut w = Writer::default();
        placement.write(&mut w).unwrap();
        let mut cur = Cursor::new(&w.buf);
        assert_eq!(Placement::parse(&mut cur).unwrap(), placement);
        assert!(cur.at_end());
    }

    /// A map's MAP_HEADER, which says the file isn't a saved game.
    fn map_header() -> Vec<u8> {
        header::tests::header(7, 13)
            .to_bytes(Context::default())
            .unwrap()
    }

    pub(super) fn height_section(side: u32, water_at: usize) -> Vec<u8> {
        let n = (side * side) as usize;
        let mut b = Vec::new();
        b.extend(1u32.to_le_bytes());
        b.extend((-10f32).to_le_bytes());
        b.extend(10f32.to_le_bytes());
        b.extend(2f32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend((n as u32).to_le_bytes());
        for i in 0..n {
            b.extend((i as f32).to_le_bytes());
        }
        b.extend((0..n).map(|i| u8::from(i == water_at)));
        b
    }

    pub(super) fn thing_record(
        class: u32,
        template: &str,
        id: u32,
        pos: [f32; 3],
        detail: &[u8],
    ) -> Vec<u8> {
        let mut r = string(template);
        r.extend([class, id, 2].map(u32::to_le_bytes).concat());
        r.extend(string(""));
        r.extend(0u32.to_le_bytes());
        for v in pos.into_iter().chain([0.0, -1.0, 0.0]) {
            r.extend(v.to_le_bytes());
        }
        r.extend(
            [0x2400a800, 5, 1f32.to_bits(), u32::MAX, 0, 4]
                .map(u32::to_le_bytes)
                .concat(),
        );
        r.extend([0, 0]);
        r.extend(detail);
        r
    }

    /// An actor's detail: version 14, owned by kingdom 2.
    fn actor_detail(components: u32, state: &[u8]) -> Vec<u8> {
        let mut d = [14u32, 2].map(u32::to_le_bytes).concat();
        d.extend(0x0800_0000u64.to_le_bytes());
        d.extend(
            [components, components | 0x10]
                .map(u32::to_le_bytes)
                .concat(),
        );
        d.extend(state);
        d
    }

    /// A version 14 actor's trailer with nothing set.
    fn empty_trailer() -> Vec<u8> {
        let mut trailer = (-1i32).to_le_bytes().to_vec();
        trailer.extend(0u32.to_le_bytes());
        trailer.extend([0u8, 0]);
        trailer.extend(string(""));
        trailer.extend([0u32; 8].map(u32::to_le_bytes).concat());
        trailer
    }

    pub(super) fn things_sections(records: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>) {
        let mut data = [0u32, 11].map(u32::to_le_bytes).concat();
        let mut index = [0u32, records.len() as u32].map(u32::to_le_bytes).concat();
        for r in records {
            data.extend(r);
            index.extend((r.len() as u32).to_le_bytes());
        }
        (index, data)
    }

    pub(super) fn terrain_section(version: u32, tiles: &[&[u8]]) -> Vec<u8> {
        let mut b = version.to_le_bytes().to_vec();
        b.extend(1u32.to_le_bytes());
        b.extend(string("desert"));
        b.extend(2u32.to_le_bytes());
        b.extend(string("sand"));
        b.extend(string("ocean"));
        b.extend((tiles.len() as u32).to_le_bytes());
        b.extend((tiles[0].len() as u32).to_le_bytes());
        tiles.iter().for_each(|t| b.extend(*t));
        // No AI map, and from version 6 an empty shore mesh.
        b.extend([0, 0, 0, 0, 0]);
        if version >= 6 {
            b.extend([0u32; 4].map(u32::to_le_bytes).concat());
        }
        b
    }

    #[test]
    fn parses_terrain_v7_and_v6() {
        let v7 = Terrain::parse(
            &terrain_section(
                7,
                &[&[1, 0, 0, 0, 3, 0, 0x21, 0], &[0; 8], &[0; 8], &[0; 8]],
            ),
            Context::default(),
        )
        .unwrap();
        assert_eq!(
            (v7.biome.as_str(), v7.side, v7.names.len()),
            ("desert", 2, 2)
        );
        assert_eq!(
            *v7.at(0, 0),
            Tile {
                terrain: 1,
                water_body: 3,
                flags: 0x21,
                seen_by: 0,
                padding: 0,
                unused: 0,
            }
        );
        assert_eq!(v7.name_of(v7.at(0, 0)), "ocean");
        assert_eq!(v7.ai_map, Some(AiMap { data: None }));
        assert_eq!(v7.shore_mesh, Some(ShoreMesh::default()));
        assert_eq!(
            v7.to_bytes(Context::default()).unwrap(),
            terrain_section(
                7,
                &[&[1, 0, 0, 0, 3, 0, 0x21, 0], &[0; 8], &[0; 8], &[0; 8]]
            )
        );

        let v6 = Terrain::parse(
            &terrain_section(6, &[&[1, 0x21, 0, 0, 3, 0], &[0; 6], &[0; 6], &[0; 6]]),
            Context::default(),
        )
        .unwrap();
        assert_eq!(v6.at(0, 0), v7.at(0, 0));

        assert!(
            Terrain::parse(
                &terrain_section(7, &[&[9, 0, 0, 0, 0, 0, 0, 0]]),
                Context::default()
            )
            .is_err(),
            "bad terrain index"
        );
        assert!(
            Terrain::parse(&terrain_section(6, &[&[0; 8]]), Context::default()).is_err(),
            "wrong tile size"
        );
    }

    pub(super) fn sun_section(version: u32) -> Vec<u8> {
        let mut b = [version, 1, u32::MAX].map(u32::to_le_bytes).concat();
        for v in [
            0.6, 0.0, -0.8, 1.0, 1.0, 1.0, 0.8, 0.8, 0.8, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.8, 0.8,
            0.8, 0.0, 0.0, 0.0, 0.0, 1.0, 0.5, 2.0, -1.0f32,
        ] {
            b.extend(v.to_le_bytes());
        }
        if version >= 1 {
            for (on, start, duration) in [(1u8, 3.0f32, 1.5f32), (0, 0.0, 0.0)] {
                b.push(on);
                b.extend(start.to_le_bytes());
                b.extend(duration.to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn parses_sun() {
        let b = sun_section(2);
        assert_eq!(b.len(), 134);
        let sun = Sun::parse(&b, Context::default()).unwrap();
        assert_eq!((sun.version, sun.direction), (2, [0.6, 0.0, -0.8]));
        assert_eq!((sun.updatable.version, sun.updatable.id), (1, -1));
        assert_eq!((sun.diffuse, sun.ambient), ([1.0; 3], [0.8; 3]));
        assert_eq!(sun.target_diffuse, sun.diffuse);
        assert_eq!((sun.target_dimmer, sun.dimmer_fade_time), (0.5, 2.0));
        let [letterbox, fade] = sun.overlays.unwrap();
        assert_eq!(
            (letterbox.on, letterbox.duration, fade.on),
            (true, 1.5, false)
        );
        assert!(
            Sun::parse(&b[..40], Context::default()).is_err(),
            "truncated"
        );
        assert!(
            Sun::parse(&[&b[..], &[0]].concat(), Context::default()).is_err(),
            "trailing byte"
        );
        let v0 = Sun::parse(&sun_section(0), Context::default()).unwrap();
        assert!(v0.overlays.is_none());
    }

    #[test]
    fn parses_height_map_and_things() {
        let (index, things) = things_sections(&[
            thing_record(
                ACTOR,
                "start_loc",
                7,
                [10.0, 20.0, 2.0],
                &actor_detail(0x200, &[1, 2, 3]),
            ),
            thing_record(2, "tree", 8, [0.0; 3], &[]),
        ]);
        let bytes = build_container(&[
            ("MAP", &[0; 4], false),
            ("MAP_HEADER", &map_header(), true),
            ("GWORLD", &28u32.to_le_bytes(), true),
            ("HEIGHT_MAP", &height_section(3, 4), true),
            ("DYNAMIC_THINGS", &things, true),
            ("DYNAMIC_THINGS_INDEX", &index, true),
        ]);
        let mut map = Map::new(io::Cursor::new(bytes)).unwrap();
        assert_eq!(map.data_version().unwrap(), 0);
        assert!(map.used_required_objects().unwrap().is_none(), "too old");
        let hm = map.height_map().unwrap();
        assert_eq!((hm.side, hm.default), (3, 2.0));
        assert_eq!(hm.at(2, 1), 5.0);
        assert_eq!(hm.layer[4], 1);
        let t = map.things().unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(
            (
                t[0].head.template.as_str(),
                t[0].head.id,
                t[0].head.position
            ),
            ("start_loc", 7, [10.0, 20.0, 2.0])
        );
        assert_eq!((t[0].placement.scale, t[0].placement.variation), (1.0, -1));
        let Detail::Actor(actor) = &t[0].detail else {
            panic!("{:?}", t[0].detail)
        };
        assert_eq!((actor.kingdom, actor.states), (2, 0x0800_0000));
        assert_eq!(actor.state_ids().collect::<Vec<_>>(), ["structure_normal"]);
        assert_eq!(
            actor.component_names().collect::<Vec<_>>(),
            ["Mind", "Economy"]
        );
        assert_eq!(actor.template_components, 0x200);
        assert_eq!(actor.state, State::Raw(vec![1, 2, 3]), "Mind has no class");
        assert_eq!(t[1].detail, Detail::None);
        assert_eq!(t[0].actor(), Some(actor));
        assert!(t[1].actor().is_none());
        let mut owned = t[0].clone();
        owned.actor_mut().unwrap().kingdom = 3;
        assert_eq!(owned.actor().map(|a| a.kingdom), Some(3));
        assert!(t[1].clone().actor_mut().is_none());
        assert_eq!(
            write_things(&t, Context::default()).unwrap(),
            (index, things)
        );

        // Saved as they are, they'd read back as something else.
        for (i, class) in [(0, SCENERY), (1, ACTOR), (1, 99)] {
            let mut t = t.clone();
            t[i].head.class = class;
            assert!(matches!(
                write_things(&t, Context::default()),
                Err(Error::Unwritable(_))
            ));
        }
    }

    #[test]
    fn decoded_classes_are_those_parse_decodes() {
        for class in 0..32 {
            let raw = matches!(
                Detail::parse(class, &[], Context::world(28, false)),
                Ok(Detail::Raw(_))
            );
            assert_eq!(DECODED_CLASSES.contains(&class), !raw, "class {class}");
        }
        assert!(Detail::None.fits(SCENERY) && !Detail::Raw(Vec::new()).fits(SCENERY));
    }

    /// An actor that is an organization of one member, `depth` deep.
    fn nested_organizations(depth: usize) -> Vec<u8> {
        let actor = |components: u32| {
            let mut a = [14u32, 0].map(u32::to_le_bytes).concat();
            a.extend(0u64.to_le_bytes());
            a.extend([components, components].map(u32::to_le_bytes).concat());
            a
        };
        let trailer = empty_trailer();
        // A version 0 organization up to its one position's index, then
        // what follows its member.
        let mut head = [1u32, 5, 0, 0].map(u32::to_le_bytes).concat();
        head.extend(string(""));
        head.extend([0u32, 1, 0].map(u32::to_le_bytes).concat());
        let mut tail = [0i32, 0, -1, 0].map(i32::to_le_bytes).concat();
        tail.extend([0f32; 2].map(f32::to_le_bytes).concat());
        tail.extend(&trailer);
        let member = thing_record(ACTOR, "x", 1, [0.0; 3], &[]);

        let mut detail = actor(1 << 7);
        detail.extend(&head);
        for _ in 0..depth {
            detail.extend(&member);
            detail.extend(actor(1 << 7));
            detail.extend(&head);
        }
        detail.extend(&member);
        detail.extend(actor(0));
        detail.extend(&trailer);
        for _ in 0..=depth {
            detail.extend(&tail);
        }
        detail
    }

    #[test]
    fn limits_how_deep_organizations_nest() {
        for (depth, decoded) in [(2, true), (100_000, false)] {
            let record = thing_record(ACTOR, "x", 1, [0.0; 3], &nested_organizations(depth));
            let (index, data) = things_sections(&[record]);
            let things =
                parse_things("DYNAMIC_THINGS", &index, &data, Context::world(28, false)).unwrap();
            let Detail::Actor(actor) = &things[0].detail else {
                panic!("{:?}", things[0].detail)
            };
            assert_eq!(matches!(actor.state, State::Decoded { .. }), decoded);
        }
    }

    #[test]
    fn parses_areas_and_cameras() {
        let mut circle = 1u32.to_le_bytes().to_vec();
        circle.extend([0x74u32, 2].map(u32::to_le_bytes).concat());
        circle.extend(string("Ambush"));
        circle.extend(1u32.to_le_bytes());
        circle.extend(
            [30.5f32, -5.0, -50.0, 5.0, 50.0]
                .map(f32::to_le_bytes)
                .concat(),
        );
        circle.extend(0u32.to_le_bytes());
        // As in the cutscene maps, which leave out the area's id.
        let mut no_id = 1u32.to_le_bytes().to_vec();
        no_id.extend(string("area_0"));
        no_id.extend(circle[circle.len() - 28..].iter());
        let mut camera = 2u32.to_le_bytes().to_vec();
        camera.extend(string("Intro"));
        camera.extend(1.3f32.to_le_bytes());

        // An id whose low half equals the length the id-less layout would
        // take for the name.
        let mut small_id = circle.clone();
        small_id[4..8].copy_from_slice(&10u32.to_le_bytes());

        // Areas in a saved game list what's inside them.
        let occupied = |mut record: Vec<u8>| {
            let at = record.len() - 4;
            record[at..].copy_from_slice(&2u32.to_le_bytes());
            record.extend(7u32.to_le_bytes());
            record.push(0);
            record.extend(9u32.to_le_bytes());
            record.push(1);
            record
        };
        let occupied_circle = occupied(circle.clone());
        let occupied_no_id = occupied(no_id.clone());

        let (index, data) = things_sections(&[
            thing_record(AREA, "circle_area", 1, [0.0; 3], &circle),
            thing_record(AREA, "circle_area", 2, [0.0; 3], &no_id),
            thing_record(AREA, "circle_area", 4, [0.0; 3], &small_id),
            thing_record(CAMERA, "camera", 3, [0.0; 3], &camera),
            thing_record(AREA, "circle_area", 5, [0.0; 3], &occupied_circle),
            thing_record(AREA, "circle_area", 6, [0.0; 3], &occupied_no_id),
        ]);
        let things =
            parse_things("DYNAMIC_THINGS", &index, &data, Context::world(28, false)).unwrap();
        let Detail::Area(area) = &things[0].detail else {
            panic!("{:?}", things[0].detail)
        };
        assert_eq!((area.id, area.name.as_str()), (Some(0x74), "Ambush"));
        assert_eq!((area.shape, area.radius), (1, 30.5));
        assert_eq!(area.bounds, [-5.0, -50.0, 5.0, 50.0]);
        let Detail::Area(area) = &things[1].detail else {
            panic!("{:?}", things[1].detail)
        };
        assert_eq!((area.id, area.name.as_str()), (None, "area_0"));
        let Detail::Area(area) = &things[2].detail else {
            panic!("{:?}", things[2].detail)
        };
        assert_eq!((area.id, area.name.as_str()), (Some(10), "Ambush"));
        assert_eq!(
            things[3].detail,
            Detail::Camera(Camera {
                version: 2,
                name: "Intro".into(),
                name_text: None,
                zoom: 1.3
            })
        );
        for (i, id) in [(4, Some(0x74)), (5, None)] {
            let Detail::Area(area) = &things[i].detail else {
                panic!("{:?}", things[i].detail)
            };
            assert_eq!(area.id, id);
            assert_eq!(area.bounds, [-5.0, -50.0, 5.0, 50.0]);
            assert_eq!(area.inside, [(7, 0), (9, 1)]);
        }
        assert_eq!(
            write_things(&things, Context::default()).unwrap(),
            (index, data)
        );
    }

    #[test]
    fn rejects_versions_and_components_the_game_does_not_know() {
        let bytes = build_container(&[
            ("MAP_HEADER", &map_header(), true),
            ("GWORLD", &29u32.to_le_bytes(), true),
        ]);
        let mut map = Map::new(io::Cursor::new(bytes)).unwrap();
        assert!(map.world_version().is_err());

        let mut camera = 3u32.to_le_bytes().to_vec();
        camera.extend(string("Intro"));
        camera.extend(1.3f32.to_le_bytes());
        let (index, data) =
            things_sections(&[thing_record(CAMERA, "camera", 1, [0.0; 3], &camera)]);
        assert!(parse_things("DYNAMIC_THINGS", &index, &data, Context::world(28, false)).is_err());

        // An actor with no components but bit 31 set keeps its state raw.
        let mut actor = [14u32, 0].map(u32::to_le_bytes).concat();
        actor.extend(0u64.to_le_bytes());
        actor.extend([0u32, 1 << 31].map(u32::to_le_bytes).concat());
        let trailer = empty_trailer();
        actor.extend(trailer);
        let (index, data) = things_sections(&[thing_record(ACTOR, "x", 1, [0.0; 3], &actor)]);
        let things =
            parse_things("DYNAMIC_THINGS", &index, &data, Context::world(28, false)).unwrap();
        let Detail::Actor(actor) = &things[0].detail else {
            panic!("{:?}", things[0].detail)
        };
        assert!(matches!(actor.state, State::Raw(_)));
    }

    #[test]
    fn reads_cutscene_mode_after_the_mountain_height_map() {
        let hm = height_section(3, 4);
        for (world_version, flag, want) in [(28u32, &[1][..], Some(true)), (9, &[], None)] {
            let mountain = [&hm[..], flag].concat();
            let bytes = build_container(&[
                ("MAP_HEADER", &map_header(), true),
                ("GWORLD", &world_version.to_le_bytes(), true),
                ("MOUNTAIN_HEIGHT_MAP", &mountain, true),
            ]);
            let mut map = Map::new(io::Cursor::new(bytes)).unwrap();
            let parsed = map.mountain_height_map().unwrap();
            assert_eq!(parsed.cutscene_mode, want);
            assert_eq!(parsed.map.side, 3);
            assert_eq!(
                parsed
                    .to_bytes(Context::world(world_version, false))
                    .unwrap(),
                mountain
            );
        }
    }

    #[test]
    fn writes_strings_back() {
        let text = "[Text]\n{\n\tname_3954 = \"Stettin\"\n\tteam_0 = \"K\u{f6}nigsberg\"\n}\n";
        let bytes = text.to_string().to_bytes(Context::default()).unwrap();
        assert_eq!(bytes.len(), text.chars().count());
        assert!(bytes.contains(&0xf6), "one byte per character");
        let container = build_container(&[
            ("MAP_HEADER", &map_header(), true),
            ("MAPSTRINGS", &bytes, true),
        ]);
        let mut map = Map::new(io::Cursor::new(container)).unwrap();
        assert_eq!(
            map.string("team_0").unwrap().as_deref(),
            Some("K\u{f6}nigsberg")
        );
        assert_eq!(map.strings().unwrap(), text);
        assert_eq!(map.string("name_0").unwrap(), None);
        assert!(
            "\u{2019}".to_string().to_bytes(Context::default()).is_err(),
            "beyond one byte"
        );
    }

    #[test]
    fn reads_used_required_objects() {
        let (index, data) = write_things(&[], Context::default()).unwrap();
        assert_eq!(data, [0, 0, 0, 0, 11, 0, 0, 0]);
        let bytes = build_container(&[
            ("MAP_HEADER", &map_header(), true),
            ("GWORLD", &25u32.to_le_bytes(), true),
            ("USED_REQUIRED_OBJECTS", &data, true),
            ("USED_REQUIRED_OBJECTS_INDEX", &index, true),
        ]);
        let mut map = Map::new(io::Cursor::new(bytes)).unwrap();
        assert_eq!(
            map.used_required_objects().unwrap().map(|t| t.len()),
            Some(0)
        );
    }

    #[test]
    fn rejects_unknown_thing_versions() {
        let mut record = thing_record(2, "tree", 1, [0.0; 3], &[]);
        let at = string("tree").len() + 8;
        record[at] = 3;
        let (index, data) = things_sections(&[record]);
        assert!(parse_things("DYNAMIC_THINGS", &index, &data, Context::world(28, false)).is_err());

        let mut actor = actor_detail(0, &[]);
        actor[0] = 15;
        let (index, data) = things_sections(&[thing_record(ACTOR, "tank", 1, [0.0; 3], &actor)]);
        assert!(
            parse_things("DYNAMIC_THINGS", &index, &data, Context::world(28, false)).is_err(),
            "newer than the game"
        );
    }

    #[test]
    fn writes_sections_back() {
        let hm = height_section(3, 4);
        assert_eq!(
            HeightMap::parse(&hm, Context::default())
                .unwrap()
                .to_bytes(Context::default())
                .unwrap(),
            hm
        );
        let mut short = HeightMap::parse(&hm, Context::default()).unwrap();
        short.layer.pop();
        assert!(short.to_bytes(Context::default()).is_err());
        assert!(
            HeightMap::parse(&[&hm[..], &[0]].concat(), Context::default()).is_err(),
            "trailing byte"
        );
        for (version, tile) in [
            (7, &[1, 0, 2, 0, 3, 9, 0x21, 0x5a][..]),
            (6, &[1, 0x21, 2, 0, 3, 9]),
        ] {
            let terrain = terrain_section(version, &[tile; 4]);
            let parsed = Terrain::parse(&terrain, Context::default()).unwrap();
            assert_eq!(parsed.at(0, 0).padding, 9);
            assert_eq!(parsed.to_bytes(Context::default()).unwrap(), terrain);
        }
        for version in [0, 2] {
            let sun = sun_section(version);
            assert_eq!(
                Sun::parse(&sun, Context::default())
                    .unwrap()
                    .to_bytes(Context::default())
                    .unwrap(),
                sun
            );
        }
    }
}
