//! How the interface looks and behaves, such as its commands and cursors.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{GameData, Id, beside, defs, frames, not_null, scoped, strings::localized, ui_path};

/// Declares the command ids the engine acts on by name, each with the id
/// it is in the data.
macro_rules! command_ids {
    ($($variant:ident = $name:literal,)*) => {
        /// A command's id, as `ActorCommand` and `TeamCommand` blocks and
        /// flares name it, matched ignoring case as any [`Id`] is.
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum CommandId {
            $($variant,)*
            /// One nothing acts on by name, such as a mod's own; never one
            /// of the above.
            Other(Id),
        }

        impl CommandId {
            /// The id as the data has it, e.g. `move`.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $name,)*
                    Self::Other(id) => id.as_str(),
                }
            }
        }

        impl From<Id> for CommandId {
            fn from(id: Id) -> Self {
                $(if id == $name {
                    return Self::$variant;
                })*
                Self::Other(id)
            }
        }
    };
}

command_ids! {
    AirAttack = "air_attack",
    AirRecon = "air_recon",
    Attach = "attach",
    Bombard = "bombard",
    CancelFlare = "cancel_flare",
    Construct = "construct",
    ConstructionCancel = "construction_cancel",
    Detach = "detach",
    Disband = "disband",
    EscortOff = "escort_off",
    EscortOn = "escort_on",
    Explore = "explore",
    GroupBehaviorDisable = "group_behavior_disable",
    GroupBehaviorEnable = "group_behavior_enable",
    Guard = "guard",
    HqAttach = "hq_attach",
    HqDetach = "hq_detach",
    Kill = "kill",
    Move = "move",
    Pack = "pack",
    Recruit = "recruit",
    RecruitLocation = "recruit_location",
    Repair = "repair",
    Research = "research",
    Retreat = "retreat",
    Rout = "rout",
    Sell = "sell",
    SetRallyPoint = "set_rally_point",
    Stop = "stop",
    TeamAttack = "team_attack",
    TeamBuild = "team_build",
    TeamChat = "team_chat",
    TeamDefend = "team_defend",
    TeamExplore = "team_explore",
    TeamGiveActor = "team_give_actor",
    TeamGiveResources = "team_give_resources",
    TeamRequestActor = "team_request_actor",
    TeamRequestResources = "team_request_resources",
    Unpack = "unpack",
}

impl From<&str> for CommandId {
    fn from(id: &str) -> Self {
        Id::from(id).into()
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for CommandId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for CommandId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Id::deserialize(d).map(Self::from)
    }
}

/// An order the player can give, shown as one of the action buttons.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub ids: CommandId,
    pub name: String,
    /// What it does, and why it can't be given when it can't.
    pub tooltip: Option<String>,
    pub disabled: Option<String>,
    /// Archive path of its icon.
    pub icon: Option<String>,
    /// Which button it takes, numbered across then down.
    pub slot: Option<usize>,
    /// Whether, that button taken, it takes the last free one rather than
    /// the first.
    pub high_importance: bool,
    /// The [`CursorLook`] shown while it waits for a place or target.
    pub cursor: Option<Id>,
    /// The one shown instead over a place or target it can't be given.
    pub invalid_cursor: Option<Id>,
    /// The effect marking an order's target, from [`GameData::vfx`].
    pub marker: Option<Id>,
    /// Whether each of a group goes to its own place, keeping its place
    /// relative to the rest, rather than all to the one place.
    pub group_offset: bool,
    /// Whether it's offered only with one thing selected.
    pub alone: bool,
    /// Whether a right click may give it.
    pub hot: Hot,
}

/// What a right click may give a command on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hot {
    pub thing: bool,
    pub place: bool,
}

/// An action button that isn't a command, such as the one opening the
/// team commands, as the layouts describe it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActionButton {
    pub name: Option<String>,
    pub tooltip: Option<String>,
    /// Which button it takes, numbered across then down.
    pub slot: Option<usize>,
    /// Archive path of its icon.
    pub icon: Option<String>,
}

/// The template the layouts' action buttons are written with.
const BUTTON: &str = "ActionButtonInfo";

/// Whether block `b` describes the action button `name`.
fn is_button(b: &tgi::Block, name: &str) -> bool {
    let info = b
        .attr("Template")
        .is_some_and(|t| t.eq_ignore_ascii_case(BUTTON));
    info && b.kind().is_some_and(|k| k.eq_ignore_ascii_case(name))
}

/// A command block as the button it shows; none without an id.
fn command(strings: &crate::Strings, c: defs::ActorCommand) -> Option<Command> {
    let ids = c.ids?;
    Some(Command {
        name: localized(strings, c.name.as_deref()).unwrap_or(ids.to_string()),
        ids: ids.into(),
        tooltip: localized(strings, c.tooltip.as_deref()).filter(|t| !t.is_empty()),
        disabled: localized(strings, c.description_disabled.as_deref()).filter(|t| !t.is_empty()),
        icon: c.icon.as_deref().and_then(ui_path),
        slot: c.preferred_position.and_then(|p| usize::try_from(p).ok()),
        high_importance: c.high_importance,
        cursor: not_null(c.cursor_ids),
        invalid_cursor: not_null(c.cursor_invalid_ids),
        marker: c.command_vfx_ids_actor,
        group_offset: c.apply_group_offset.unwrap_or(true),
        alone: c.non_group_command,
        hot: Hot {
            thing: c.can_hot_command_actor,
            place: c.can_hot_command_location,
        },
    })
}

/// The images the connection dialog draws, by archive path.
#[derive(Debug, Clone, Default)]
pub struct ConnectionLook {
    /// What marks the host's slot.
    pub host_icon: Option<String>,
    /// What marks a player's slot by their status, by the status's name
    /// as the layout has it, e.g. `out_of_sync`.
    pub status_icons: HashMap<String, String>,
}

/// A mouse cursor's frames, which loop.
#[derive(Debug, Clone, PartialEq)]
pub struct CursorLook {
    /// Archive paths, in order.
    pub frames: Vec<String>,
    /// The pixel that points, from the top left.
    pub hotspot: [u16; 2],
    /// Seconds one loop through the frames takes.
    pub period: f32,
}

/// How a formation shows on its button.
#[derive(Debug, Clone, PartialEq)]
pub struct FormationLook {
    /// Its place among the formations, from 0, in the order the data
    /// defines them, which scripts number them by.
    pub number: usize,
    pub name: String,
    /// Archive path of its icon.
    pub icon: Option<String>,
    /// How the properties an organization in it holds show beside the
    /// organization, those that have an icon.
    pub properties: Vec<crate::PropertyLook>,
    /// The game's words for each change its properties make, as its
    /// button's tooltip lists them.
    pub modifiers: Vec<String>,
}

/// The file that says how the minimap marks things.
const MINIMAP_FILE: &str = "minimap/minimap.tgi";

/// Seconds between redraws of each of the minimap's layers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapPeriods {
    pub fog: f32,
    pub supply: f32,
    pub objects: f32,
}

/// How a thing or button flashes as a target: on for `toggle` seconds, off as
/// long, for `toggles` half-periods.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetFlash {
    pub toggle: f32,
    pub toggles: u32,
}

/// The bounds on marks sized to their thing: the least either way, and,
/// for a thing too small either way, the share of the mark's texture size
/// its side takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OvalMarks {
    pub min: f32,
    pub default: f32,
}

impl OvalMarks {
    /// The mark for a thing whose look reaches `size` (twice its reach)
    /// across its facing and along it, for a mark whose texture is
    /// `texture` across: a rectangle round that footprint, across and along.
    pub fn size(&self, size: [f32; 2], texture: f32) -> [f32; 2] {
        let [mut a, mut b] = size;
        match (a < self.min, b < self.min) {
            (true, true) => return [texture * self.default; 2],
            (true, false) => a = b,
            (false, true) => b = a,
            (false, false) => {}
        }
        if a < b {
            [1.5 * a, b + a * a / (2.0 * b)]
        } else {
            [a + b * b / (2.0 * a), 1.5 * b]
        }
    }
}

/// How the supply border is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct SupplyBorder {
    pub colour: [f32; 3],
    /// How wide it is, in world units.
    pub width: f32,
    /// The archive path of the image drawn along it.
    pub texture: Option<String>,
    /// The side, in world units, of the squares the map is cut into,
    /// which decide where each of its loops starts.
    pub block: f32,
}

impl GameData {
    /// The archive path of the image on each organization template's
    /// banner, by template id.
    pub fn banner_icons(&self) -> HashMap<Id, String> {
        self.by_template(|t| ui_path(t.view.as_ref()?.banner_icon.as_deref()?))
    }

    /// The archive path of the image marking each template's objects on
    /// the minimap, by template id.
    pub fn minimap_icons(&self) -> HashMap<Id, String> {
        // Invisible things, such as start locations, are hidden from all.
        self.by_template(|t| match t.flags.iter().any(|f| f.invisible) {
            true => None,
            false => ui_path(t.view.as_ref()?.minimap_icon.as_deref()?),
        })
    }

    /// The templates whose things the minimap can mark at all: none that
    /// are invisible, being hidden from every side.
    pub fn on_radar(&self) -> HashSet<Id> {
        self.templates_where(|t| t.has(|f| f.radar) && !t.flags.iter().any(|f| f.invisible))
    }

    /// What each template's marks on the minimap start their rank from,
    /// where it sets it.
    pub fn radar_factors(&self) -> HashMap<Id, u32> {
        self.by_template(|t| t.view.as_ref()?.radar_factor)
    }

    /// The pixels across and down the in-match minimap widget's picture of
    /// the map, its `minimap_size`.
    pub fn minimap_picture_size(&self) -> Option<[u32; 2]> {
        fn find(widgets: &[crate::widgets::Widget]) -> Option<&crate::widgets::Widget> {
            widgets
                .iter()
                .find_map(|w| match w.fields.value("minimap_size") {
                    Some(_) => Some(w),
                    None => find(&w.children),
                })
        }
        let widgets = self.game_widgets();
        let size = find(&widgets)?.fields.value("minimap_size")?;
        let mut sides = size.split(',').map(|v| v.trim().parse::<f32>().ok());
        let [w, h] = [sides.next()??, sides.next()??];
        (w >= 1.0 && h >= 1.0).then_some([w as u32, h as u32])
    }

    /// The minimap blips each template's things blink as they're made.
    pub fn created_blips(&self) -> HashMap<Id, Vec<Blip>> {
        self.by_template(|t| {
            let blips: Vec<Blip> = (t.view.as_ref()?.when_created.iter())
                .filter(|c| {
                    (c.kind.as_deref()).is_some_and(|k| k.eq_ignore_ascii_case("CREATE_RFX"))
                })
                .filter_map(Blip::of)
                .collect();
            (!blips.is_empty()).then_some(blips)
        })
    }

    /// How the minimap marks things, with its pictures' paths made the
    /// archive's.
    pub fn minimap(&self) -> Option<defs::Minimap> {
        let minimaps = self.read_all(|n| n == MINIMAP_FILE, "Minimap");
        let mut minimap: defs::Minimap = minimaps.into_iter().next()?;
        let folder = &MINIMAP_FILE[..MINIMAP_FILE.rfind('/').map_or(0, |i| i + 1)];
        // Relative to the file's folder, unless from the top of the data.
        for path in [&mut minimap.waypoint_icon, &mut minimap.rallypoint_icon] {
            let from_top = path.as_deref().is_some_and(|p| p.trim().starts_with('/'));
            let within = if from_top { "" } else { folder };
            *path = (path.as_deref())
                .and_then(ui_path)
                .map(|p| format!("{within}{p}"));
        }
        Some(minimap)
    }

    /// The side, in world units, of the square blocks the map is cut
    /// into, `AVars.tgi`'s `TerrainBlockSize`.
    pub fn terrain_block_size(&self) -> f32 {
        self.avar(|v| v.terrain_block_size).unwrap_or(8.0)
    }

    /// How marks sized to their thing are bounded
    /// ([effects](../../../docs/spec/effects.toml#decal-oval)).
    pub fn oval_marks(&self) -> OvalMarks {
        OvalMarks {
            min: (self.avar(|v| v.vfx_projected_texture_size_min)).unwrap_or(0.1),
            default: (self.avar(|v| v.vfx_projected_texture_size_default)).unwrap_or(1.0),
        }
    }

    /// The nearest and furthest the game's camera sees, `AVars.tgi`'s
    /// `CameraNearPlane` and `CameraFarPlane`.
    pub fn camera_planes(&self) -> [f32; 2] {
        [
            self.avar(|v| v.camera_near_plane).unwrap_or(1.0),
            self.avar(|v| v.camera_far_plane).unwrap_or(512.0),
        ]
    }

    /// The lowest and highest the ground can be, `SVars.tgi`'s
    /// `ElevationMin` and `ElevationMax`.
    pub fn elevations(&self) -> [f32; 2] {
        [
            self.svar_or(|v| v.elevation_min, -10.0),
            self.svar_or(|v| v.elevation_max, 14.0),
        ]
    }

    /// How the supply border is drawn; green and thin where the settings
    /// don't say.
    pub fn supply_border(&self) -> SupplyBorder {
        SupplyBorder {
            colour: self
                .avar(|v| v.view_zone_friendly_supply_color)
                .unwrap_or([0.0, 1.0, 0.0]),
            width: self
                .avar(|v| v.view_zone_friendly_supply_width)
                .unwrap_or(0.15),
            texture: self.avar(|v| v.view_zone_friendly_supply_texture.clone()),
            block: self.terrain_block_size(),
        }
    }

    /// Seconds between the minimap's redraws of its fog, supply border
    /// and marks, a second each where the settings don't say.
    pub fn minimap_periods(&self) -> MinimapPeriods {
        let period = |of: fn(&defs::AVars) -> Option<f32>| self.avar(of).unwrap_or(1.0);
        MinimapPeriods {
            fog: period(|v| v.minimap_period_update_fog),
            supply: period(|v| v.minimap_period_update_supply),
            objects: period(|v| v.minimap_period_update_objects),
        }
    }

    /// How things flash as targets.
    pub fn target_flash(&self) -> TargetFlash {
        TargetFlash {
            toggle: (self.avar(|v| v.ui_v_obj_flash_toggle_seconds)).unwrap_or(0.25),
            toggles: (self.avar(|v| v.ui_v_obj_flash_toggles_when_targeted)).unwrap_or(8),
        }
    }

    /// How interface buttons flash as targets.
    pub fn button_flash(&self) -> TargetFlash {
        TargetFlash {
            toggle: (self.avar(|v| v.ui_flash_toggle_seconds)).unwrap_or(0.5),
            toggles: (self.avar(|v| v.ui_flash_toggles_when_targeted)).unwrap_or(16),
        }
    }

    /// Each letterbox bar's share of the screen's height, none where the
    /// settings don't say.
    pub fn letterbox_height_ratio(&self) -> f32 {
        self.avar(|v| v.letterbox_height_ratio).unwrap_or(0.0)
    }

    /// Seconds banner text takes to fade out once its time is up.
    pub fn banner_fade_seconds(&self) -> f32 {
        self.avar(|v| v.banner_fade_duration_ms).unwrap_or(1000.0) / 1000.0
    }

    /// How fast the view scrolls, by `UVars.tgi`.
    pub fn camera_scroll(&self) -> CameraScroll {
        let var = |of: fn(&defs::UVars) -> Option<f32>, or: f32, [lo, hi]: [f32; 2]| {
            self.uvar(of).unwrap_or(or).clamp(lo, hi)
        };
        let or = CameraScroll::BUILT_IN;
        CameraScroll {
            speed: var(|v| v.camera_scroll_speed, or.speed, CameraScroll::SPEEDS),
            acceleration: var(
                |v| v.camera_scroll_acceleration,
                or.acceleration,
                CameraScroll::ACCELERATIONS,
            ),
            top: var(|v| v.camera_scroll_speed_max, or.top, CameraScroll::TOPS),
            scale: self.uvar(|v| v.camera_scale_pan).unwrap_or(or.scale),
        }
    }

    /// How fast the view turns, by `UVars.tgi`.
    pub fn camera_turn(&self) -> CameraTurn {
        CameraTurn {
            per_pixel: self.uvar(|v| v.camera_rotate_speed).unwrap_or(0.5),
            scale: self.uvar(|v| v.camera_scale_yaw).unwrap_or(10.0),
        }
    }

    /// The zoom the view starts at as the options start, the game's
    /// usual one where the data doesn't say.
    pub fn camera_zoom(&self) -> f32 {
        self.uvar(|v| v.camera_scale_zoom).unwrap_or(1.0)
    }

    /// Whether the view may be turned as the options start.
    pub fn turns_camera(&self) -> bool {
        self.uvar(|v| v.camera_rotate).unwrap_or(false)
    }

    /// How far in from the map's edges, all told, the point the view
    /// looks at is kept: half of it from each edge.
    pub fn camera_edge_padding(&self) -> f32 {
        self.uvar(|v| v.camera_scroll_edge_padding)
            .unwrap_or(10.0)
            .max(0.0)
    }

    /// Whether the elapsed game time is shown as the options start.
    pub fn shows_elapsed_game_time(&self) -> bool {
        self.uvar(|v| v.view_show_elapsed_game_time)
            .unwrap_or(false)
    }

    /// Whether tooltips are shown as the options start.
    pub fn shows_tooltips(&self) -> bool {
        self.uvar(|v| v.tooltips_show).unwrap_or(true)
    }

    /// Whether the commands that can't be undone ask first as the options
    /// start.
    pub fn confirms_commands(&self) -> bool {
        self.uvar(|v| v.message_box_confirmation).unwrap_or(true)
    }

    /// Whether damage and heal numbers are shown as the options start.
    pub fn shows_damage(&self) -> bool {
        self.uvar(|v| v.view_show_damage).unwrap_or(false)
    }

    /// Whether names over things are shown as the options start.
    pub fn shows_object_names(&self) -> bool {
        self.uvar(|v| v.view_show_vfx_object_name).unwrap_or(true)
    }

    /// Whether the options offer to show or hide names over things.
    pub fn offers_object_names(&self) -> bool {
        self.avar(|v| v.options_dialog_show_vfx_names_toggle)
            .unwrap_or(false)
    }

    /// Whether the strip of control groups is open as the first match
    /// starts.
    pub fn group_strip_open(&self) -> bool {
        self.uvar(|v| v.ui_group_floater_is_open).unwrap_or(false)
    }

    /// The command, by id, that Alt + right click gives in place of a
    /// plain right click's choice, and whether the two clicks swap.
    pub fn alt_right_click(&self) -> (Option<CommandId>, bool) {
        let command = crate::not_null(self.uvar(|v| v.hotkey_alt_right_click_command.clone()));
        let command = command.map(CommandId::from);
        let swap = self.uvar(|v| v.swap_right_click_with_alt_right_click);
        (command, swap.unwrap_or(false))
    }

    /// What colours a figure or option that's no good, such as a shortfall.
    pub fn invalid_colour(&self) -> Option<[f32; 3]> {
        self.uvar(|v| v.ui_color_option_invalid)
    }

    /// What colours the key for something where its name is shown.
    pub fn highlight_colour(&self) -> Option<[f32; 3]> {
        self.uvar(|v| v.ui_color_highlight)
    }

    /// What tints the icon of a property its holder's side holds, such as
    /// a technology.
    pub fn technology_property_colour(&self) -> Option<[f32; 3]> {
        self.uvar(|v| v.ui_color_property_technology)
    }

    /// What tints the icon of a property a building hands its side.
    pub fn support_property_colour(&self) -> Option<[f32; 3]> {
        self.uvar(|v| v.ui_color_property_support)
    }

    /// What tints the icon of a property an ability gave, when the side
    /// that used it is the holder's or an ally.
    pub fn friendly_property_colour(&self) -> Option<[f32; 3]> {
        self.uvar(|v| v.ui_color_property_temporary_friendly)
    }

    /// What tints the icon of a property an ability gave, when the side
    /// that used it is an enemy of the holder's.
    pub fn enemy_property_colour(&self) -> Option<[f32; 3]> {
        self.uvar(|v| v.ui_color_property_temporary_enemy)
    }

    /// What colours a tooltip's figure that's above, below and at its
    /// plain value, in that order.
    pub fn modifier_colours(&self) -> [Option<[f32; 3]>; 3] {
        [
            self.uvar(|v| v.ui_color_modifier_positive),
            self.uvar(|v| v.ui_color_modifier_negative),
            self.uvar(|v| v.ui_color_modifier_neutral),
        ]
    }

    /// The images this project's own interface draws in place of the
    /// game's, by the game's image's lower-case path from the archive root:
    /// from the `[IconStandIn]` blocks of the `.tgi` files under `Modern/`,
    /// the first for an image winning.
    pub fn icon_stand_ins(&self) -> Arc<HashMap<String, String>> {
        self.kept("icon_stand_ins", || {
            self.modern_textures("IconStandIn", |b: defs::IconStandIn| {
                let image = b.image?.trim().trim_start_matches('/').to_ascii_lowercase();
                Some((image, b.texture?))
            })
        })
    }

    /// The image this project's own interface draws for the game's at
    /// `path`: its stand-in, if it has one, else the game's.
    pub fn modern_icon(&self, path: &str) -> String {
        let key = path.trim_start_matches('/').to_ascii_lowercase();
        (self.icon_stand_ins().get(&key).cloned()).unwrap_or_else(|| path.to_string())
    }

    /// The images this project's own interface draws for properties' icons,
    /// by the property's lower-case id: from the `[IconStandIn]` blocks
    /// that name a property, the first for a property winning.
    pub fn property_icon_stand_ins(&self) -> Arc<HashMap<String, String>> {
        self.kept("property_icon_stand_ins", || {
            self.modern_textures("IconStandIn", |b: defs::IconStandIn| {
                Some((b.property?.trim().to_ascii_lowercase(), b.texture?))
            })
        })
    }

    /// The image this project's own interface draws for the icon at `path`
    /// of the property `property`: the property's stand-in, else as
    /// [`GameData::modern_icon`].
    pub fn modern_property_icon(&self, property: &str, path: &str) -> String {
        let key = property.to_ascii_lowercase();
        let own = self.property_icon_stand_ins().get(&key).cloned();
        own.unwrap_or_else(|| self.modern_icon(path))
    }

    /// How this project's own interface looks for the game: each field
    /// from the first `[ModernInterface]` block, in a `.tgi` file under
    /// `Modern/`, that has it, `null` saying there's none; the rest of the
    /// backdrop from the block its map is from.
    pub fn modern_interface(&self) -> defs::ModernInterface {
        let files = self.modern_files();
        let mut look = defs::ModernInterface::default();
        // Words fields given, `None` within where the block said `null`.
        let (mut title, mut logo, mut backdrop) = (None, None, None);
        let given = |v: Option<String>| {
            let v = v?.trim().to_string();
            Some((!v.eq_ignore_ascii_case("null")).then_some(v))
        };
        for file in scoped(&files) {
            for block in file.read::<defs::ModernInterface>("ModernInterface") {
                title = title.or_else(|| given(block.title));
                logo = logo.or_else(|| {
                    let path = given(block.logo)?;
                    Some(path.map(|p| beside(file.file, &p)))
                });
                backdrop = backdrop.or_else(|| {
                    let map = given(block.backdrop_map)?;
                    let rest = (
                        block.backdrop_focus,
                        block.backdrop_troops,
                        block.backdrop_plane,
                        block.backdrop_regiment,
                    );
                    Some(map.map(|m| (m, rest)))
                });
                look.tint = look.tint.or(block.tint);
                look.light = look.light.or(block.light);
                look.accent = look.accent.or(block.accent);
            }
        }
        look.title = title.flatten();
        look.logo = logo.flatten();
        if let Some((map, (focus, troops, plane, regiment))) = backdrop.flatten() {
            look.backdrop_map = Some(map);
            look.backdrop_focus = focus;
            (look.backdrop_troops, look.backdrop_plane) = (troops, plane);
            look.backdrop_regiment = regiment;
        }
        look
    }

    /// One of the interface's fonts, by its `ids` as a label names it:
    /// `[Font]` in a `.tgi` file in `Fonts/`, whose first `[CharacterSet]`
    /// gives the face.
    ///
    /// A face named rather than given as a file is one of Windows' own,
    /// which the data doesn't hold: it's stood in for by the file a
    /// `[SystemFont]` block of the same `name` gives, `bold_font` where the
    /// set is bold and it has one, else `font`.
    pub fn font(&self, ids: &str) -> Option<FontLook> {
        let files = self.font_files();
        let word = |b: &tgi::Block, key: &str| {
            let value = b.field(key)?.value.as_deref()?;
            Some(value.split_whitespace().next()?.to_string())
        };
        let number = |b: &tgi::Block, key: &str| word(b, key)?.parse::<f32>().ok();
        let blocks = |kind| (files.iter()).flat_map(move |(_, f)| f.root.blocks_of(kind));
        let font =
            blocks("Font").find(|f| word(f, "ids").is_some_and(|i| i.eq_ignore_ascii_case(ids)))?;
        let set = font.blocks_of("CharacterSet").next();
        let flag = |key| {
            set.and_then(|s| word(s, key))
                .is_some_and(|v| tgi::parse_bool(&v) == Some(true))
        };
        let bold = flag("bold");
        let face = |key| -> Option<Typeface> {
            let value = set?.field(key)?.value.as_deref()?;
            // Up to any comment after it.
            let named = value.split(";;").next()?.trim();
            let file = named.trim_start_matches('/');
            if self.exists(file) {
                return Some(Typeface {
                    file: Some(file.to_string()),
                    system: false,
                });
            }
            // A path is the data's, if it's missing; a bare name the system's.
            if named.contains('/') {
                return None;
            }
            let system = blocks("SystemFont").find(|f| {
                f.field("name")
                    .and_then(|n| n.value.as_deref())
                    .is_some_and(|n| n.trim().eq_ignore_ascii_case(named))
            });
            let file = system.and_then(|system| {
                let file = (bold.then(|| system.field("bold_font")).flatten())
                    .or_else(|| system.field("font"))?;
                let file = file.value.as_deref()?.trim().trim_start_matches('/');
                self.exists(file).then(|| file.to_string())
            });
            Some(Typeface { file, system: true })
        };
        let backup = set.and_then(|s| {
            Some(Backup {
                face: face("backup_font"),
                size: number(s, "backup_font_size")?,
                below: number(s, "use_backup_font_when_smaller_than")?,
            })
        });
        Some(FontLook {
            face: face("font"),
            size: number(font, "size").unwrap_or(12.0),
            bold,
            outline: flag("outline"),
            shadow: flag("shadow")
                .then(|| set.and_then(|s| number(s, "shadow_opacity")).unwrap_or(1.0)),
            backup,
        })
    }

    /// The `.tgi` files in `Fonts/` itself.
    fn font_files(&self) -> Vec<(String, Arc<tgi::Parsed>)> {
        let names = self.entry_names(|n| {
            n.strip_prefix("fonts/")
                .is_some_and(|f| f.ends_with(".tgi") && !f.contains('/'))
        });
        self.parse_named(names.iter().map(String::as_str))
    }

    /// The font, by its `ids`, that a tooltip's title is in, where the
    /// settings name one.
    pub fn tooltip_title_font(&self) -> Option<String> {
        self.avar(|v| v.text_font_ids_tool_tip_name.clone())
    }

    /// The images the connection dialog draws, as its layout names them.
    pub fn connection_look(&self) -> ConnectionLook {
        // Not in the load lists.
        let files = self.parse_named(["UI/Game/connection_status_dialog.tgi"]);
        let dialog = (files.iter())
            .flat_map(|(_, f)| f.root.blocks_of("ConnectionStatusDialog"))
            .next();
        let Some(dialog) = dialog else {
            return ConnectionLook::default();
        };
        let status_icons = (dialog.fields())
            .filter_map(|f| {
                let status = f.key.to_ascii_lowercase();
                let status = status.strip_prefix("status_icon_")?.to_string();
                Some((status, crate::ui_path(f.value.as_deref()?)?))
            })
            .collect();
        let host_icon = (dialog.blocks_of("ClientSlotWidget"))
            .flat_map(|slot| slot.blocks_of("HostIcon"))
            .flat_map(|icon| icon.blocks_of("Decal"))
            .find_map(|decal| crate::ui_path(decal.field("texture")?.value.as_deref()?));
        ConnectionLook {
            host_icon,
            status_icons,
        }
    }

    /// What the options dialog calls the player's LAN nickname: the label
    /// its LAN panel shows over the box it's typed in.
    pub fn nickname_label(&self) -> Option<String> {
        // Not in the load lists.
        let files = self.parse_named(["UI/Shared/options_dialog.tgi"]);
        let strings = self.strings();
        let panel = (files.iter())
            .find_map(|(_, f)| descendant(&f.root, &|b| b.kind() == Some("LANOptionsPanel")))?;
        let text = labelled(panel)?;
        localized(&strings, Some(text))
    }

    /// The options dialog's switches for which game events the player is
    /// told of, in its order: each one's name in the dialog, such as
    /// `ToggleEventFilterProduction`, and what it says. Those the dialog
    /// hides are left out.
    pub fn notification_switches(&self) -> Vec<(String, Option<String>)> {
        // Not in the load lists.
        let files = self.parse_named(["UI/Shared/options_dialog.tgi"]);
        let strings = self.strings();
        let mut out = Vec::new();
        for (_, file) in files.iter() {
            switches(&file.root, &mut |b| {
                let name = b.kind().unwrap_or_default().to_string();
                if !out.iter().any(|(n, _)| *n == name) {
                    out.push((name, localized(&strings, labelled(b))));
                }
            });
        }
        out
    }

    /// The interface setting that `of` finds, as the last file to set it
    /// sets it.
    pub(crate) fn uvar<T>(&self, of: impl Fn(&defs::UVars) -> Option<T>) -> Option<T> {
        self.uvars().iter().find_map(of)
    }

    /// The interface's settings, the user's own then the data's last read
    /// first.
    pub(crate) fn uvars(&self) -> Arc<Vec<defs::UVars>> {
        self.kept("uvars", || {
            let user = self.user_settings();
            let user = crate::scoped(&user);
            let mut vars: Vec<defs::UVars> = user.iter().flat_map(|f| f.read("Vars")).collect();
            vars.extend(self.settings::<defs::UVars>("UVars"));
            vars
        })
    }

    /// The orders the player can give, in the order the files list them.
    pub fn commands(&self) -> Vec<Command> {
        let filter =
            |n: &str| n.starts_with("game/actor_commands") || n.starts_with("game/actorcommands/");
        self.read_commands(filter, "ActorCommand")
    }

    /// The requests the player can make of allies, such as `team_attack`,
    /// in the order the files list them.
    pub fn team_commands(&self) -> Vec<Command> {
        self.read_commands(|n| n.starts_with("game/team_commands"), "TeamCommand")
    }

    fn read_commands(&self, filter: impl Fn(&str) -> bool, kind: &str) -> Vec<Command> {
        let strings = self.strings();
        (self
            .read_all::<defs::ActorCommand>(filter, kind)
            .into_iter())
        .filter_map(|c| command(&strings, c))
        .collect()
    }

    /// The action button the in-match layouts describe by `name`, such as
    /// `GoToTeamCommands`, for one that isn't a command.
    pub fn action_button(&self, name: &str) -> Option<ActionButton> {
        let strings = self.strings();
        // The interface's layouts aren't in the load lists.
        let names = self.entry_names(|n| n.starts_with("ui/game/") && n.ends_with(".tgi"));
        let files = self.parse_named(names.iter().map(String::as_str));
        let block = files
            .iter()
            .rev()
            .find_map(|(_, f)| descendant(&f.root, &|b| is_button(b, name)))?;
        let said = |key| localized(&strings, block.value(key)).filter(|t| !t.is_empty());
        Some(ActionButton {
            name: said("name"),
            tooltip: said("tooltip"),
            slot: block.parse_value("index"),
            icon: block.value("texture").and_then(ui_path),
        })
    }

    /// The mouse cursors whose frames are all there, by id.
    pub fn cursors(&self) -> HashMap<Id, CursorLook> {
        let files = self.parse_tgis(|n| n.starts_with("cursors/"));
        let files = scoped(&files);
        let mut out = HashMap::new();
        for scope in &files {
            for c in scope.read::<defs::Cursor>("Cursor") {
                let (Some(ids), Some(pattern)) = (c.ids, c.frame_filename) else {
                    continue;
                };
                let frames = frames(&beside(scope.file, &pattern), |f| self.exists(f));
                if frames.is_empty() {
                    continue;
                }
                let [x, y] = c.hotspot_offset.unwrap_or_default();
                // The only repeats left are those read into a first
                // without a name ([`crate::cut_short`]).
                out.insert(
                    ids,
                    CursorLook {
                        frames,
                        hotspot: [x as u16, y as u16],
                        period: c.loop_length_ms.unwrap_or(1000.0) / 1000.0,
                    },
                );
            }
        }
        out
    }

    /// How each formation shows on its button, by formation id.
    pub fn formation_looks(&self) -> Arc<HashMap<Id, FormationLook>> {
        self.kept("formation_looks", || self.read_formation_looks())
    }

    fn read_formation_looks(&self) -> HashMap<Id, FormationLook> {
        let words = self.property_words();
        let strings = &words.strings;
        let files = self.parse_tgis(|n| n.starts_with("organizations/"));
        let files = scoped(&files);
        let mut out = HashMap::new();
        let mut number = 0;
        for scope in &files {
            for block in scope.root.blocks_of("Formation") {
                let Some(f) = scope.deserialize::<defs::Formation>(block) else {
                    continue;
                };
                let Some(ids) = f.ids else {
                    continue;
                };
                let icon = f.icon.as_deref().map(|i| beside(scope.file, i));
                let icon = icon.filter(|i| self.exists(i));
                let name = localized(strings, f.name.as_deref()).unwrap_or(ids.to_string());
                let held = scope.deserialize::<defs::FormationProperties>(block);
                let held = held.map_or_else(Vec::new, |h| h.property);
                let look = |p| words.look(scope.file, p);
                let modifiers = (held.iter())
                    .flat_map(|p| &p.modifier)
                    .filter_map(|m| words.line(m));
                let look = FormationLook {
                    number,
                    name,
                    icon,
                    modifiers: modifiers.collect(),
                    properties: held.iter().filter_map(look).collect(),
                };
                number += 1;
                out.insert(ids, look);
            }
        }
        out
    }
}

/// The first block under `block`, however deep, that `matches`.
fn descendant<'a>(
    block: &'a tgi::Block,
    matches: &impl Fn(&tgi::Block) -> bool,
) -> Option<&'a tgi::Block> {
    (block.blocks()).find_map(|b| match matches(b) {
        true => Some(b),
        false => descendant(b, matches),
    })
}

/// Calls `found` with each notification switch under `block` that's
/// shown, as is all it's in.
fn switches(block: &tgi::Block, found: &mut impl FnMut(&tgi::Block)) {
    for b in block.blocks() {
        let named = b
            .kind()
            .is_some_and(|k| crate::starts_with_ignore_case(k, "ToggleEventFilter"));
        let hidden = b
            .value("visible")
            .is_some_and(|v| tgi::parse_bool(v.trim()) == Some(false));
        match (hidden, named) {
            (true, _) => {}
            (false, true) => found(b),
            (false, false) => switches(b, found),
        }
    }
}

/// The first text under `block`, however deep.
fn labelled(block: &tgi::Block) -> Option<&str> {
    block
        .value("text")
        .or_else(|| block.blocks().find_map(labelled))
}

/// One of the interface's fonts.
#[derive(Debug, Clone, PartialEq)]
pub struct FontLook {
    /// Its face, where it names one.
    pub face: Option<Typeface>,
    /// Its size as Windows gives it: points of a 96 dots-per-inch screen
    /// for a face the data holds, pixels for one of the system's.
    pub size: f32,
    pub bold: bool,
    /// Whether its glyphs are outlined.
    pub outline: bool,
    /// How opaque the shadow behind its glyphs is, where it has one.
    pub shadow: Option<f32>,
    /// The font it's drawn in instead when it would be drawn too small.
    pub backup: Option<Backup>,
}

/// The face a font's glyphs are drawn in.
#[derive(Debug, Clone, PartialEq)]
pub struct Typeface {
    /// The archive path of its file, or of the one standing in for it,
    /// where there's one.
    pub file: Option<String>,
    /// Whether it's a system face the data names rather than holds.
    pub system: bool,
}

/// What a font is drawn in instead when it's drawn smaller than `below`,
/// in the same units as its size.
#[derive(Debug, Clone, PartialEq)]
pub struct Backup {
    pub face: Option<Typeface>,
    pub size: f32,
    pub below: f32,
}

/// A picture blinked on the minimap, between two colours.
#[derive(Debug, Clone, PartialEq)]
pub struct Blip {
    pub icon: String,
    /// At the middle of the map rather than the thing.
    pub centred: bool,
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub blinks: u32,
}

impl Blip {
    fn of(fxc: &defs::Fxc) -> Option<Blip> {
        Some(Blip {
            icon: ui_path(fxc.radar_icon.as_deref()?)?,
            centred: (fxc.at.as_deref()).is_some_and(|at| at.eq_ignore_ascii_case("MAP_CENTER")),
            from: fxc.src_color.unwrap_or([1.0, 1.0, 0.0]),
            to: fxc.dst_color.unwrap_or([1.0; 3]),
            blinks: fxc.blink_count.unwrap_or(3),
        })
    }
}

/// How fast the view scrolls, by edge or key: `scale` × s map units a
/// second, where s starts at `speed`, grows by `acceleration` each second
/// it keeps scrolling and stops at `top`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraScroll {
    pub speed: f32,
    pub acceleration: f32,
    pub top: f32,
    pub scale: f32,
}

/// How fast the view turns: `per_pixel` degrees clockwise for each pixel
/// the pointer moves right while dragging, and by key `scale` × the
/// scroll's starting speed in degrees a second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraTurn {
    pub per_pixel: f32,
    pub scale: f32,
}

impl CameraScroll {
    /// What `speed`, `acceleration` and `top` are held to, however
    /// they're set.
    pub const SPEEDS: [f32; 2] = [1.0, 20.0];
    pub const ACCELERATIONS: [f32; 2] = [0.0, 20.0];
    pub const TOPS: [f32; 2] = [1.0, 30.0];

    /// How fast it scrolls where the data doesn't say.
    pub const BUILT_IN: CameraScroll = CameraScroll {
        speed: 2.0,
        acceleration: 4.0,
        top: 10.0,
        scale: 10.0,
    };

    /// This scroll with its top speed set to `top`, as the options' slider
    /// sets it, and its starting speed and acceleration scaled with it, so
    /// it takes as long to reach the top. Scaling against these, the
    /// data's, rather than the last setting's keeps changes from
    /// compounding.
    pub fn topping_at(&self, top: f32) -> CameraScroll {
        let [lo, hi] = Self::TOPS;
        let top = top.clamp(lo, hi);
        let by = top / self.top;
        let held = |v: f32, [lo, hi]: [f32; 2]| v.clamp(lo, hi);
        CameraScroll {
            speed: held(self.speed * by, Self::SPEEDS),
            acceleration: held(self.acceleration * by, Self::ACCELERATIONS),
            top,
            scale: self.scale,
        }
    }

    /// Map units a second, `seconds` into scrolling.
    pub fn rate(&self, seconds: f32) -> f32 {
        self.scale * (self.speed + self.acceleration * seconds).min(self.top)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oval_marks_round_a_footprint() {
        let marks = OvalMarks {
            min: 0.1,
            default: 1.0,
        };
        let near =
            |[a, b]: [f32; 2], [x, y]: [f32; 2]| (a - x).abs() < 0.01 && (b - y).abs() < 0.01;
        // The USA battleship's hull bottom, 1.32 across and 7.79 along.
        assert!(near(marks.size([2.64, 15.58], 2.0), [3.96, 15.80]));
        assert!(near(marks.size([15.58, 2.64], 2.0), [15.80, 3.96]));
        // Round is a square half as wide again.
        assert_eq!(marks.size([2.0, 2.0], 2.0), [3.0, 3.0]);
        // Too thin one way takes the other; too small both ways, the texture.
        assert_eq!(marks.size([0.05, 2.0], 2.0), [3.0, 3.0]);
        assert_eq!(marks.size([0.05, 0.0], 2.0), [2.0, 2.0]);
    }

    #[test]
    fn command_ids_are_read_ignoring_case_and_others_kept_as_written() {
        assert_eq!(CommandId::from("Team_Attack"), CommandId::TeamAttack);
        assert_eq!(CommandId::from("kill").as_str(), "kill");
        let other = CommandId::from("Summon");
        assert_eq!(other, CommandId::Other(Id::from("summon")));
        assert_eq!(other.as_str(), "Summon");
    }

    #[test]
    fn the_nickname_is_labelled_by_the_lan_panel_s_first_text() {
        let parsed = tgi::parse(
            r##"
[OptionsDialog]
{
    [GamePlayPage]
    {
        [Child]
        {
            text = "#other"
        }
        [LANOptionsPanel Inherit=OptionsRightColumnPanel]
        {
            [View]
            {
                [Child Template=SharedMediumLeftLabelVE]
                {
                    text = "#nickname"
                }
            }
            [NetworkLanNicknameEditbox]
            {
                text = "#box"
            }
        }
    }
}
"##,
        );
        let panel = descendant(&parsed.root, &|b| b.kind() == Some("LANOptionsPanel")).unwrap();
        assert_eq!(labelled(panel), Some("#nickname"));
        assert!(descendant(&parsed.root, &|b| b.kind() == Some("Elsewhere")).is_none());
    }

    #[test]
    fn a_blip_takes_its_template_s_defaults_where_its_command_leaves_them() {
        let thing: defs::Thing = crate::tests::read(
            "[Template FXC_CreateRFX]\n{\n\ttype = CREATE_RFX\n\tstring radar_icon\n\
             \tstring at = SOURCE_GROUND\n\tPoint3 src_color = 1, 1, 0\n\
             \tPoint3 dst_color = 1, 1, 1\n\tint blink_count = 3\n}\n\
             [Thing]\n{\n\tIDS = marker\n\t[View]\n\t{\n\
             \t\t[WhenCreated Template=FXC_CreateRFX]\n\t\t{\n\
             \t\t\tradar_icon = /Minimap/Icons/IconRadar01.png\n\
             \t\t\tdst_color = 0, 0, 0\n\t\t\tblink_count = 8\n\t\t}\n\t}\n}\n",
            "Thing",
        );
        let created = &thing.view.unwrap().when_created;
        assert_eq!(
            Blip::of(&created[0]),
            Some(Blip {
                icon: "Minimap/Icons/IconRadar01.png".to_string(),
                centred: false,
                from: [1.0, 1.0, 0.0],
                to: [0.0; 3],
                blinks: 8,
            })
        );
    }

    #[test]
    fn a_blip_s_position_and_a_font_s_flags_read_in_any_case_or_as_numbers() {
        let fxc: defs::Fxc = crate::tests::read(
            "[FXC]\n{\n\tradar_icon = Minimap/a.png\n\tat = map_center\n}\n",
            "FXC",
        );
        assert!(Blip::of(&fxc).unwrap().centred);
        let dir = crate::tests::folder(
            "font-flags",
            &[(
                "Fonts/body.tgi",
                "[Font]\n{\n\tids = body\n\t[CharacterSet]\n\t{\n\t\tbold = 1\n\t\toutline = TRUE\n\t\tshadow = 0\n\t}\n}\n",
            )],
        );
        let mut game = crate::tests::empty();
        game.add_depot(&dir).unwrap();
        let font = game.font("body").unwrap();
        assert_eq!((font.bold, font.outline, font.shadow), (true, true, None));
    }

    #[test]
    fn an_action_button_is_found_by_name_among_the_layout_s_blocks() {
        let parsed = tgi::parse(
            "[ActionButtons Inherit=PanelWidget]\n{\n\t[GoToTeamCommands]\n\t{\n\t}\n\
             \t[GoToTeamCommands Template = ActionButtonInfo]\n\t{\n\t\tindex = 8\n\t}\n}\n",
        );
        let block = descendant(&parsed.root, &|b| is_button(b, "gototeamcommands")).unwrap();
        assert_eq!(block.parse_value::<usize>("index"), Some(8));
        assert!(descendant(&parsed.root, &|b| is_button(b, "ActionButtons")).is_none());
    }
}
