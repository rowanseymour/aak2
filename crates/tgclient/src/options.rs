//! The options, a page over the whole screen that the main menu and the
//! menu over a match both open, and what's chosen in them.

use bevy::anti_alias::fxaa::Fxaa;
use bevy::anti_alias::smaa::Smaa;
use bevy::ecs::observer::IntoEntityObserver;
use bevy::ecs::system::NonSendMarker;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::{Activate, SliderValue, ValueChange};
use bevy::window::{
    Monitor, MonitorSelection, OnMonitor, PrimaryMonitor, PrimaryWindow, RawHandleWrapper,
    VideoModeSelection, WindowMode, WindowResized,
};
use bevy::winit::WINIT_WINDOWS;
use raw_window_handle::RawDisplayHandle;
use serde::{Deserialize, Serialize};
use tgdata::{GameData, HotkeyConfiguration, Id, SoundSwitches};
use tgrender::camera::RtsCamera;

use crate::confirm::Confirming;
use crate::effects::{DamageNumbers, ObjectNames};
use crate::fields::{Entered, Field, Focused, field};
use crate::hud::Hud;
use crate::messages::{self, LogSettings, Notification};
use crate::orders::Orders;
use crate::scrolling::{CameraRotation, CameraZoom, ScrollSpeed};
use crate::sound::{Channel, Sounds, Volumes};
use crate::supply::Border;
use crate::times::Elapsed;
use crate::ui::{
    CHECKBOX_PAD, Card, Chosen, Dropdown, Font, Hint, Ink, SpawnButton, Surface, Tooltips, called,
    checkbox, label, layer, slider, slug, text, toggle,
};
use crate::ui_scale::{UI_SCALES, UiScaleSetting};
use crate::{Nickname, NicknameSet, Screen, Sim, menu};
use bevy::ecs::component::Mutable;
use tgsim::Action;

const HOTKEYS: &str = "options_dialog_Child_text_6";
const DAMAGE: &str = "options_dialog_Child_text_14";
const BORDER: &str = "options_dialog_Child_text_15";
const ELAPSED: &str = "options_dialog_Child_text_16";
const NAMES: &str = "options_dialog_Child_text_17";
const ROTATION: &str = "options_dialog_Child_text_7";
const SPEED: &str = "options_dialog_Child_text_5";
const SCROLL: &str = "options_dialog_Child_text_3";
const SLOW: &str = "options_dialog_Child_text_50";
const FAST: &str = "options_dialog_Child_text_51";
const ZOOM: &str = "options_dialog_Child_text_4";
const IN: &str = "options_dialog_Child_text_52";
const OUT: &str = "options_dialog_Child_text_53";
const TOOLTIPS: &str = "options_dialog_Child_text_8";
const CONFIRMATIONS: &str = "options_dialog_Child_text_9";
const UI_TITLE: &str = "options_dialog_GamePlayPage_UITitle_Label_Text";
const RESOLUTION: &str = "options_dialog_Child_text_18";
const GAME_TAB: &str = "options_dialog_ShowGameplayButton_Tooltip";
const VIDEO_TAB: &str = "options_dialog_ShowVideoButton_Tooltip";
const AUDIO_TAB: &str = "options_dialog_ShowAudioButton_Tooltip";
const VOLUME: &str = "options_dialog_AudioPage_VolumeTitle_Label_Text";
const SOUNDS: &str = "options_dialog_AudioPage_SoundsTitle_Label_Text";
const CHAT: &str = "options_dialog_Child_text_31";
const REPLIES: &str = "options_dialog_Child_text_32";
/// What the game calls each of the [`Volumes`], by [`Channel::ALL`].
const VOLUMES: [(&str, &str); 4] = [
    ("options_dialog_Child_text_27", "Main Volume"),
    ("options_dialog_Child_text_28", "FX Volume"),
    ("options_dialog_Child_text_29", "Speech Volume"),
    ("options_dialog_Child_text_30", "Music Volume"),
];
const GAME: &str = "options_dialog_GamePlayPage_GameTitle_Label_Text";
const MESSAGE_LOG: &str = "options_dialog_GamePlayPage_MessageLogTitle_Label_Text";
const FADE: &str = "options_dialog_Child_text";
const LINES: &str = "options_dialog_Child_text_2";
const NOTIFICATIONS: &str = "options_dialog_GamePlayPage_MessagesTitle_Label_Text";
const EXTRAS: &str = "options_dialog_GamePlayPage_MapTitle_Label_Text";
const BASIC: &str = "options_dialog_VideoPage_BasicTitle_Label_Text";
const OK: &str = "options_dialog_OptionsButtonOK_Client_View_text";

/// What the player has chosen, and what there is to choose from.
#[derive(Resource)]
pub struct Options {
    /// The sets of hotkeys the game has, as it lists them.
    configurations: Vec<HotkeyConfiguration>,
    /// The id of the set in use.
    hotkeys: Option<Id>,
    /// What the game calls the choice of hotkeys.
    hotkeys_label: String,
    /// What the game calls what the player goes by.
    nickname_label: String,
    /// What the game calls the choices to show damage numbers, the supply
    /// border and the elapsed game time.
    damage_label: String,
    border_label: String,
    elapsed_label: String,
    /// What the game calls the choice to show names over things, where
    /// it offers one.
    names_label: Option<String>,
    /// What the game calls the choice of how fast a match is played, and
    /// the speeds it may be, as powers of two.
    speed_label: String,
    speeds: std::ops::RangeInclusive<f32>,
    /// What the game calls the choice of how fast the view scrolls, and
    /// the ends of its slider.
    scroll_label: String,
    slow_label: String,
    fast_label: String,
    /// What the game calls the choice of how far out the view is, and
    /// the ends of its slider.
    zoom_label: String,
    in_label: String,
    out_label: String,
    /// What the game calls the choices to let the view turn, to show
    /// tooltips and to be asked before what can't be undone, and the group
    /// they're in.
    rotation_label: String,
    tooltips_label: String,
    confirmations_label: String,
    ui_title: String,
    /// What the game calls the choice of the window's size.
    resolution_label: String,
    /// What the choices of [`Display`], [`AntiAliasing`], the interface's
    /// scale and [`Hud`] are called, which the game has no words for, and
    /// what the last says of when it applies.
    display_label: String,
    anti_aliasing_label: String,
    ui_scale_label: String,
    hud_label: String,
    ui_scale_hint: String,
    /// What the game calls each tab, by [`Tab`], and the groups of options
    /// in them.
    game_tab: String,
    video_tab: String,
    audio_tab: String,
    game_title: String,
    extras_title: String,
    basic_title: String,
    volume_title: String,
    sounds_title: String,
    /// What the game calls the message log's options, and what each of
    /// its two sliders sets.
    message_log_title: String,
    fade_label: String,
    lines_label: String,
    /// What the game calls its switches for which game events the player
    /// is told of, and the switches.
    notifications_title: String,
    notifications: Vec<Notification>,
    /// What the game calls each [`Sound`] switch.
    chat_label: String,
    replies_label: String,
    /// What the game calls each of the [`Volumes`], by [`Channel::ALL`].
    volume_labels: [String; 4],
    /// What the game's button to leave the options says.
    ok: String,
}

impl Options {
    /// The game's own choices.
    pub fn new(game: &GameData, notifications: Vec<Notification>) -> Self {
        let strings = game.strings();
        let configurations = game.hotkey_configurations(&strings);
        let named = game.default_hotkey_configuration();
        let mut options = Options::of(configurations, named, &strings);
        options.notifications = notifications;
        options.speeds = game.game_speeds();
        if !game.offers_object_names() {
            options.names_label = None;
        }
        if let Some(label) = game.nickname_label() {
            options.nickname_label = label;
        }
        options
    }

    /// With `named` the set of hotkeys in use, or the first where there's
    /// no such set.
    pub fn of(
        configurations: Vec<HotkeyConfiguration>,
        named: Option<Id>,
        strings: &tgdata::Strings,
    ) -> Self {
        let known = named.filter(|id| configurations.iter().any(|c| c.id == *id));
        let said = crate::ui::said(strings);
        // The game calls each tab "... Options", which the page's title
        // already says.
        let tab = |key: &str, or: &str| {
            let said = said(key, or);
            said.strip_suffix(" Options").unwrap_or(&said).to_string()
        };
        Options {
            hotkeys: known.or_else(|| configurations.first().map(|c| c.id.clone())),
            configurations,
            hotkeys_label: said(HOTKEYS, "Hotkeys"),
            nickname_label: "Nickname".into(),
            damage_label: said(DAMAGE, "Damage Numbers"),
            border_label: said(BORDER, "Supply Border"),
            elapsed_label: said(ELAPSED, "Elapsed Game Time"),
            names_label: Some(said(NAMES, "Names")),
            rotation_label: said(ROTATION, "Camera Rotation"),
            speed_label: said(SPEED, "Game Speed"),
            speeds: -2.0..=2.0,
            scroll_label: said(SCROLL, "Camera Scroll Speed"),
            slow_label: said(SLOW, "Slow"),
            fast_label: said(FAST, "Fast"),
            zoom_label: said(ZOOM, "Camera Zoom"),
            in_label: said(IN, "In"),
            out_label: said(OUT, "Out"),
            tooltips_label: said(TOOLTIPS, "Tooltips"),
            confirmations_label: said(CONFIRMATIONS, "Confirmation Dialogs"),
            ui_title: said(UI_TITLE, "UI"),
            resolution_label: said(RESOLUTION, "Resolution"),
            display_label: "Window".into(),
            anti_aliasing_label: "Anti-aliasing".into(),
            ui_scale_label: "Interface Scale".into(),
            hud_label: "Interface".into(),
            ui_scale_hint:
                "A match played with the original interface scales with its view instead.".into(),
            game_tab: tab(GAME_TAB, "Gameplay"),
            video_tab: tab(VIDEO_TAB, "Video"),
            audio_tab: tab(AUDIO_TAB, "Audio"),
            game_title: said(GAME, "Game"),
            message_log_title: said(MESSAGE_LOG, "Message Log"),
            fade_label: said(FADE, "Message Log Fade"),
            lines_label: said(LINES, "Maximum Message Lines"),
            notifications_title: said(NOTIFICATIONS, "Notifications"),
            notifications: Vec::new(),
            extras_title: said(EXTRAS, "Auxiliaries"),
            basic_title: said(BASIC, "Basic"),
            volume_title: said(VOLUME, "Volume"),
            sounds_title: said(SOUNDS, "Sounds"),
            chat_label: said(CHAT, "Chat Notification"),
            replies_label: said(REPLIES, "Unit Acknowledgement"),
            volume_labels: VOLUMES.map(|(key, or)| said(key, or)),
            ok: said(OK, "Ok"),
        }
    }

    /// The set of hotkeys in use, if the game has any.
    pub fn hotkeys(&self) -> Option<&HotkeyConfiguration> {
        let chosen = self.hotkeys.as_ref()?;
        self.configurations.iter().find(|c| c.id == *chosen)
    }

    /// Uses the set of hotkeys with the id `id`, if the game has one.
    pub fn choose_hotkeys(&mut self, id: &str) {
        if let Some(c) = self.configurations.iter().find(|c| c.id.as_str() == id) {
            self.hotkeys = Some(c.id.clone());
        }
    }
}

/// Which list of choices is open.
#[derive(Resource, Default, PartialEq, Clone, Copy, Debug)]
enum Open {
    #[default]
    Nothing,
    Hotkeys,
    Display,
    Resolution,
    AntiAliasing,
    UiScale,
    Hud,
}

/// The options shown: those of the game, of how it's drawn, or of how it
/// sounds.
#[derive(Resource, Default, PartialEq, Clone, Copy, Debug)]
enum Tab {
    #[default]
    Game,
    Video,
    Audio,
}

/// The options, over the whole screen.
#[derive(Component)]
pub struct Page;

/// A button showing a [`Tab`]'s options.
#[derive(Component)]
struct TabButton(Tab);

/// Where the shown tab's options go.
#[derive(Component)]
struct Body;

/// Where the choice of hotkeys goes.
#[derive(Component)]
struct Hotkeys;

/// The [`Field`] the player's nickname is typed in, with the nickname from
/// before typing, which stands while what's typed is no name.
#[derive(Component)]
struct NicknameBox(String);

/// A button choosing a set of hotkeys, by its id.
#[derive(Component)]
struct HotkeysChoice(Id);

/// A choice from a fixed list, shown by name.
trait Listed: Copy + PartialEq + Send + Sync + 'static {
    const ALL: &'static [Self];
    /// The list it's chosen from.
    const LIST: Open;
    /// What the list's button is [`called`](crate::ui::called).
    const ID: &'static str;
    fn name(self) -> &'static str;
}

/// A button choosing a [`Listed`].
#[derive(Component)]
struct Pick<T: Listed>(T);

/// Spawns the list to choose a `T` from in `holder`, saying `current`.
fn listed<T: Listed, M>(
    commands: &mut Commands,
    holder: Entity,
    open: Open,
    current: Option<T>,
    choices: impl Iterator<Item = T>,
    choose: impl IntoEntityObserver<M> + Copy,
) {
    commands.entity(holder).despawn_children();
    let list = Dropdown {
        id: T::ID.into(),
        row: holder,
        width: px(LIST_WIDTH),
        label: current.map_or("", T::name).into(),
        open: open == T::LIST,
    };
    let choices = choices.map(|c| (slug(c.name()), (Pick(c), InList), c.name().to_string()));
    list.spawn(
        commands,
        (Opener(T::LIST), InList),
        open_list,
        choices,
        choose,
    );
}

/// How the window takes the screen.
#[derive(PartialEq, Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Display {
    /// With a frame, at the size chosen.
    Windowed,
    /// Without a frame, covering the screen at the size the screen is
    /// already: switching to or from other windows is quick, as nothing
    /// changes the screen's own mode.
    Borderless,
    /// Taking the screen for itself, in the screen's mode.
    Fullscreen,
}

impl Listed for Display {
    const ALL: &'static [Self] = &[Display::Windowed, Display::Borderless, Display::Fullscreen];
    const LIST: Open = Open::Display;
    const ID: &'static str = "options.display";

    fn name(self) -> &'static str {
        match self {
            Display::Windowed => "Windowed",
            Display::Borderless => "Borderless",
            Display::Fullscreen => "Fullscreen",
        }
    }
}

impl Display {
    pub fn of(mode: WindowMode) -> Self {
        match mode {
            WindowMode::Windowed => Display::Windowed,
            WindowMode::BorderlessFullscreen(_) => Display::Borderless,
            WindowMode::Fullscreen(..) => Display::Fullscreen,
        }
    }

    pub fn mode(self) -> WindowMode {
        self.mode_on(MonitorSelection::Current)
    }

    /// As [`mode`](Self::mode), on the screen `on` rather than the one the
    /// window's on.
    pub fn mode_on(self, on: MonitorSelection) -> WindowMode {
        match self {
            Display::Windowed => WindowMode::Windowed,
            Display::Borderless => WindowMode::BorderlessFullscreen(on),
            Display::Fullscreen => WindowMode::Fullscreen(on, VideoModeSelection::Current),
        }
    }
}

/// How the edges of the map's 3D scene are smoothed.
#[derive(Resource, Default, PartialEq, Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AntiAliasing {
    Off,
    /// Four samples to each pixel: the one count every GPU wgpu runs on
    /// takes.
    #[default]
    Msaa,
    Fxaa,
    Smaa,
}

impl Listed for AntiAliasing {
    const ALL: &'static [Self] = &[
        AntiAliasing::Off,
        AntiAliasing::Msaa,
        AntiAliasing::Fxaa,
        AntiAliasing::Smaa,
    ];
    const LIST: Open = Open::AntiAliasing;
    const ID: &'static str = "options.anti-aliasing";

    fn name(self) -> &'static str {
        match self {
            AntiAliasing::Off => "Off",
            AntiAliasing::Msaa => "MSAA",
            AntiAliasing::Fxaa => "FXAA",
            AntiAliasing::Smaa => "SMAA",
        }
    }
}

/// Where the choice of [`AntiAliasing`] goes.
#[derive(Component)]
struct AntiAliasingHolder;

impl Listed for Hud {
    const ALL: &'static [Self] = &[Hud::Modern, Hud::Original];
    const LIST: Open = Open::Hud;
    const ID: &'static str = "options.hud";

    fn name(self) -> &'static str {
        match self {
            Hud::Modern => "Modern",
            Hud::Original => "Original",
        }
    }
}

/// Where the choice of [`Hud`] goes.
#[derive(Component)]
struct HudHolder;

/// Where the choice of the interface's scale goes.
#[derive(Component)]
struct UiScaleHolder;

/// A button choosing the interface's scale.
#[derive(Component)]
struct UiScaleChoice(f32);

/// The interface's scales offered, of [`UI_SCALES`].
const UI_SCALE_CHOICES: [f32; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// A scale as the options show it, e.g. `125%`.
fn percentage(scale: f32) -> String {
    format!("{:.0}%", scale * 100.0)
}

/// Where the choice of [`Display`] goes.
#[derive(Component)]
struct DisplayHolder;

/// The window's size before it last took the whole screen, to go back to.
#[derive(Resource, Default)]
pub struct WindowedSize(pub Option<Vec2>);

/// Where the choice of the window's size goes.
#[derive(Component)]
struct Resolution;

/// A button choosing a size for the window.
#[derive(Component)]
struct ResolutionChoice(UVec2);

/// A button that opens a list of choices, by the list.
#[derive(Component)]
struct Opener(Open);

/// A button of a list of choices: what opens it, or a choice.
#[derive(Component)]
struct InList;

/// A slider setting one of the [`Volumes`].
#[derive(Component)]
struct VolumeSlider(Channel);

/// Says what one of the [`Volumes`] is at, as a percentage.
#[derive(Component)]
struct VolumeLevel(Channel);

/// A sound the options switch on or off.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sound {
    Chat,
    Replies,
}

impl Options {
    fn sound_label(&self, sound: Sound) -> &str {
        match sound {
            Sound::Chat => &self.chat_label,
            Sound::Replies => &self.replies_label,
        }
    }
}

impl Sound {
    fn on(self, switches: &SoundSwitches) -> bool {
        match self {
            Sound::Chat => switches.chat,
            Sound::Replies => switches.replies,
        }
    }

    fn flip(self, switches: &mut SoundSwitches) {
        match self {
            Sound::Chat => switches.chat = !switches.chat,
            Sound::Replies => switches.replies = !switches.replies,
        }
    }
}

/// What a slider of the message log's options sets.
#[derive(Clone, Copy, PartialEq, Debug)]
enum LogSlider {
    Fade,
    Lines,
}

impl LogSlider {
    /// Where along the slider `settings` put its grip, from 0 to 1.
    fn share(self, settings: &LogSettings) -> f32 {
        match self {
            LogSlider::Fade => share(&messages::FADE_MS, settings.fade_ms),
            LogSlider::Lines => share(&lines_range(), settings.lines as f32),
        }
    }

    /// Sets in `settings` what the grip at `share` chooses.
    fn set(self, settings: &mut LogSettings, share: f32) {
        match self {
            LogSlider::Fade => settings.fade_ms = along(&messages::FADE_MS, share).round(),
            LogSlider::Lines => settings.lines = along(&lines_range(), share).round() as usize,
        }
    }

    /// What `settings` has it at, as it's shown beside it.
    fn level(self, settings: &LogSettings) -> String {
        match self {
            LogSlider::Fade if settings.fade_ms < 100.0 => format!("{:.0} ms", settings.fade_ms),
            LogSlider::Fade => format!("{:.1} s", settings.fade_ms / 1000.0),
            LogSlider::Lines => settings.lines.to_string(),
        }
    }
}

fn lines_range() -> std::ops::RangeInclusive<f32> {
    *messages::LINES.start() as f32..=*messages::LINES.end() as f32
}

fn share(range: &std::ops::RangeInclusive<f32>, value: f32) -> f32 {
    ((value - range.start()) / (range.end() - range.start())).clamp(0.0, 1.0)
}

fn along(range: &std::ops::RangeInclusive<f32>, share: f32) -> f32 {
    range.start() + (range.end() - range.start()) * share
}

/// The slider for one of the message log's options, and what it's at.
#[derive(Component)]
struct LogSliderOf(LogSlider);

#[derive(Component)]
struct LogLevel(LogSlider);

/// A notification's [`Switch`], by its place in the options'.
#[derive(Component)]
struct NotificationSwitch(usize);

/// A checkbox for something switched on or off in `R`.
#[derive(Component)]
struct Switch<R: Resource> {
    on: Box<dyn Fn(&R) -> bool + Send + Sync>,
    flip: Box<dyn Fn(&mut R) + Send + Sync>,
}

impl<R: Resource> Switch<R> {
    fn new(
        on: impl Fn(&R) -> bool + Send + Sync + 'static,
        flip: impl Fn(&mut R) + Send + Sync + 'static,
    ) -> Self {
        Switch {
            on: Box::new(on),
            flip: Box::new(flip),
        }
    }
}

/// A setting that's on or off, as the options switch it.
trait Switched: Resource<Mutability = Mutable> {
    fn on(&self) -> bool;
    fn flip(&mut self);
    /// What the options call it.
    fn label(options: &Options) -> &str;
}

impl Switched for CameraRotation {
    fn on(&self) -> bool {
        self.0
    }
    fn flip(&mut self) {
        self.0 = !self.0;
    }
    fn label(options: &Options) -> &str {
        &options.rotation_label
    }
}

impl Switched for Tooltips {
    fn on(&self) -> bool {
        self.0
    }
    fn flip(&mut self) {
        self.0 = !self.0;
    }
    fn label(options: &Options) -> &str {
        &options.tooltips_label
    }
}

impl Switched for Confirming {
    fn on(&self) -> bool {
        self.0
    }
    fn flip(&mut self) {
        self.0 = !self.0;
    }
    fn label(options: &Options) -> &str {
        &options.confirmations_label
    }
}

impl Switched for DamageNumbers {
    fn on(&self) -> bool {
        self.0
    }
    fn flip(&mut self) {
        self.0 = !self.0;
    }
    fn label(options: &Options) -> &str {
        &options.damage_label
    }
}

impl Switched for Border {
    fn on(&self) -> bool {
        self.0
    }
    fn flip(&mut self) {
        self.0 = !self.0;
    }
    fn label(options: &Options) -> &str {
        &options.border_label
    }
}

impl Switched for Elapsed {
    fn on(&self) -> bool {
        self.0
    }
    fn flip(&mut self) {
        self.0 = !self.0;
    }
    fn label(options: &Options) -> &str {
        &options.elapsed_label
    }
}

impl Switched for ObjectNames {
    fn on(&self) -> bool {
        self.0
    }
    fn flip(&mut self) {
        self.0 = !self.0;
    }
    fn label(options: &Options) -> &str {
        options.names_label.as_deref().unwrap_or_default()
    }
}

/// Puts a checkbox switching `T` in `parent`, called `id` for the driver to press it by.
fn switch_button<T: Switched>(
    commands: &mut Commands,
    options: &Options,
    parent: Entity,
    id: &str,
) {
    let switch = Switch::new(T::on, T::flip);
    spawn_switch(commands, parent, T::label(options), 0.0, id, switch);
}

/// The sizes offered for the window, of those the screen has room for
/// with its frame.
const RESOLUTIONS: [(u32, u32); 9] = [
    (1024, 768),
    (1280, 720),
    (1280, 800),
    (1366, 768),
    (1440, 900),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

/// Whether a window is on Wayland, which has no exclusive fullscreen: asked
/// for, it does nothing.
pub fn on_wayland(handle: &RawHandleWrapper) -> bool {
    matches!(handle.get_display_handle(), RawDisplayHandle::Wayland(_))
}

/// A screen's size in logical pixels, as a window's is given.
pub fn room(monitor: &Monitor) -> UVec2 {
    let size = UVec2::new(monitor.physical_width, monitor.physical_height).as_dvec2();
    (size / monitor.scale_factor).as_uvec2()
}

/// The sizes offered for the window, smallest first, of those smaller than
/// a screen with `room`, which leaves room for its frame.
pub fn fitting(room: Option<UVec2>) -> impl Iterator<Item = UVec2> {
    let sizes = RESOLUTIONS.iter().map(|&(w, h)| UVec2::new(w, h));
    sizes.filter(move |s| room.is_none_or(|room| s.cmplt(room).all()))
}

pub struct OptionsPlugin;

impl Plugin for OptionsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Open>()
            .init_resource::<Tab>()
            .init_resource::<AntiAliasing>()
            .init_resource::<WindowedSize>()
            .init_resource::<LogSettings>()
            .init_resource::<CameraRotation>()
            .init_resource::<DamageNumbers>()
            .init_resource::<ScrollSpeed>()
            .init_resource::<CameraZoom>()
            .init_resource::<Tooltips>()
            .init_resource::<Confirming>()
            .add_systems(OnEnter(Screen::Options), screen)
            .add_observer(set_volume)
            .add_observer(set_log)
            .add_observer(set_speed)
            .add_observer(set_scroll_speed)
            .add_observer(set_zoom)
            .add_observer(enter_nickname)
            .add_systems(PreUpdate, follow_window)
            .add_systems(
                Update,
                rename_in_match
                    .run_if(in_state(Screen::Match))
                    .run_if(resource_exists::<crate::orders::Orders>),
            )
            .add_systems(PostUpdate, anti_alias)
            .add_systems(
                Update,
                (
                    close_list,
                    show_body,
                    show_hotkeys,
                    show_display,
                    show_resolution,
                    show_listed::<AntiAliasing, AntiAliasingHolder>,
                    show_ui_scale,
                    show_listed::<Hud, HudHolder>,
                    mark_chosen,
                    (
                        show_switches::<DamageNumbers>,
                        show_switches::<Border>,
                        show_switches::<Elapsed>,
                        show_switches::<ObjectNames>,
                        show_switches::<CameraRotation>,
                        show_switches::<Tooltips>,
                        show_switches::<Confirming>,
                        show_switches::<Sounds>,
                        show_switches::<LogSettings>,
                    ),
                    type_nickname,
                    show_volumes,
                    (show_log_levels, show_speed, show_scroll_speed, show_zoom),
                    usable_notifications,
                )
                    .chain()
                    .run_if(any_with_component::<Page>),
            );
    }
}

fn screen(mut commands: Commands, options: Res<Options>) {
    commands.spawn((Camera2d, DespawnOnExit(Screen::Options)));
    let page = page(&mut commands, &options);
    commands.entity(page).insert(DespawnOnExit(Screen::Options));
}

/// Spawns the options over the whole screen, on top of whatever's there,
/// until their button to leave them is pressed.
pub fn page(commands: &mut Commands, options: &Options) -> Entity {
    commands.insert_resource(Open::Nothing);
    commands.insert_resource(Tab::Game);
    let page = Node {
        position_type: PositionType::Absolute,
        width: percent(100),
        height: percent(100),
        ..default()
    };
    let page = commands
        .spawn((
            Page,
            page,
            Surface::Solid,
            GlobalZIndex(layer::PAGE),
            crate::ui::Covers,
        ))
        .id();
    let main = Node {
        flex_grow: 1.0,
        flex_direction: FlexDirection::Column,
        padding: UiRect::all(px(32)),
        row_gap: px(24),
        ..default()
    };
    let main = commands.spawn((ChildOf(page), main)).id();
    commands.spawn((text("Options", Font::Title), ChildOf(main)));
    let body = Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(24),
        ..default()
    };
    commands.spawn((Body, ChildOf(main), body));
    // The tabs down the right, as the menus have their buttons.
    let side = commands.spawn((ChildOf(page), menu::side())).id();
    for (tab, name) in [
        (Tab::Game, &options.game_tab),
        (Tab::Video, &options.video_tab),
        (Tab::Audio, &options.audio_tab),
    ] {
        commands
            .spawn((
                TabButton(tab),
                toggle(name, Font::Large),
                called(match tab {
                    Tab::Game => "options.tab.game",
                    Tab::Video => "options.tab.video",
                    Tab::Audio => "options.tab.audio",
                }),
                ChildOf(side),
            ))
            .observe(move |_: On<Activate>, mut shown: ResMut<Tab>| {
                shown.set_if_neq(tab);
            });
    }
    commands.spawn((menu::spacer(), ChildOf(side)));
    commands.spawn_button(side, &options.ok, Font::Large, "options.ok", leave);
    page
}

/// Leaves the options: for the main menu from its own screen, else for
/// what they were spawned over.
fn leave(
    _: On<Activate>,
    mut commands: Commands,
    screen: Res<State<Screen>>,
    mut next: ResMut<NextState<Screen>>,
    pages: Query<Entity, With<Page>>,
) {
    match screen.get() {
        Screen::Options => next.set(Screen::MainMenu),
        _ => pages.iter().for_each(|p| commands.entity(p).despawn()),
    }
}

/// How wide the names of options are, the gap after them, and the lists
/// of choices.
const NAME_WIDTH: f32 = 160.0;
const NAME_GAP: f32 = 12.0;
const LIST_WIDTH: f32 = 240.0;

/// Two columns side by side in a [`Body`], for [`section`]s.
fn columns(commands: &mut Commands, body: Entity) -> [Entity; 2] {
    let row = Node {
        flex_wrap: FlexWrap::Wrap,
        column_gap: px(48),
        row_gap: px(24),
        ..default()
    };
    let row = commands.spawn((ChildOf(body), row)).id();
    let column = || Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(24),
        ..default()
    };
    [(); 2].map(|_| commands.spawn((ChildOf(row), column())).id())
}

/// A group of options under a `title`, for a [`Body`].
fn section(commands: &mut Commands, body: Entity, title: &str) -> Entity {
    let section = Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(8),
        ..default()
    };
    let section = commands.spawn((ChildOf(body), section)).id();
    commands.spawn((text(title, Font::Heading), ChildOf(section)));
    section
}

/// An option's `name` in a `section`, beside whatever's put in the place
/// marked `holder` to choose it by.
fn choice(commands: &mut Commands, section: Entity, name: &str, holder: impl Bundle) {
    let row = Node {
        align_items: AlignItems::Center,
        column_gap: px(NAME_GAP),
        ..default()
    };
    let name = (
        Node {
            width: px(NAME_WIDTH),
            ..default()
        },
        children![label(name, Font::Body, Ink::Muted)],
    );
    commands.spawn((
        ChildOf(section),
        row,
        children![name, (holder, Node::default())],
    ));
}

/// Shows the options of the tab chosen.
fn show_body(
    mut commands: Commands,
    options: Res<Options>,
    log: Res<LogSettings>,
    volumes: Res<Volumes>,
    nickname: Res<Nickname>,
    tab: Res<Tab>,
    body: Single<(Entity, Ref<Body>)>,
) {
    let (body, added) = *body;
    if !tab.is_changed() && !added.is_added() {
        return;
    }
    commands.entity(body).despawn_children();
    commands.insert_resource(Open::Nothing);
    match *tab {
        Tab::Game => {
            // Two columns, as there are too many for one to fit a small
            // window; they stack again where both don't fit across.
            let [left, right] = columns(&mut commands, body);
            let game = section(&mut commands, left, &options.game_title);
            let ends = |at: f32| text(percentage(at.exp2()), Font::Body);
            let speeds = &options.speeds;
            let row = Node {
                width: px(LIST_WIDTH),
                align_items: AlignItems::Center,
                column_gap: px(NAME_GAP),
                ..default()
            };
            let holder = children![(
                row.clone(),
                children![
                    ends(*speeds.start()),
                    (
                        SpeedSlider,
                        slider(slid(), 0.5),
                        called("options.game-speed")
                    ),
                    ends(*speeds.end()),
                    (SpeedLevel, text("", Font::Body)),
                ]
            )];
            choice(&mut commands, game, &options.speed_label, holder);
            let holder = children![(
                row.clone(),
                children![
                    text(options.slow_label.as_str(), Font::Body),
                    (
                        ScrollSlider,
                        slider(slid(), 0.0),
                        called("options.camera-scroll-speed")
                    ),
                    text(options.fast_label.as_str(), Font::Body),
                ]
            )];
            choice(&mut commands, game, &options.scroll_label, holder);
            let holder = children![(
                row,
                children![
                    text(options.in_label.as_str(), Font::Body),
                    (
                        ZoomSlider,
                        slider(slid(), 0.0),
                        called("options.camera-zoom")
                    ),
                    text(options.out_label.as_str(), Font::Body),
                ]
            )];
            choice(&mut commands, game, &options.zoom_label, holder);
            choice(&mut commands, game, &options.hotkeys_label, Hotkeys);
            let nickname_box = (
                NicknameBox(nickname.0.clone()),
                field(
                    Field::new(&nickname.0, tghost::NAME_LONGEST),
                    px(LIST_WIDTH),
                ),
                Card,
                called("options.nickname"),
            );
            let name = &options.nickname_label;
            let holder = children![nickname_box];
            choice(&mut commands, game, name, holder);
            let message_log = section(&mut commands, left, &options.message_log_title);
            for (which, name) in [
                (LogSlider::Fade, &options.fade_label),
                (LogSlider::Lines, &options.lines_label),
            ] {
                let id = match which {
                    LogSlider::Fade => "options.message-log.fade",
                    LogSlider::Lines => "options.message-log.lines",
                };
                let holder = leveled(
                    (
                        LogSliderOf(which),
                        slider(slid(), which.share(&log)),
                        called(id),
                    ),
                    LogLevel(which),
                );
                choice(&mut commands, message_log, name, holder);
            }
            let ui = section(&mut commands, left, &options.ui_title);
            let opts = &options;
            let id = "options.camera-rotation";
            switch_button::<CameraRotation>(&mut commands, opts, ui, id);
            switch_button::<Tooltips>(&mut commands, opts, ui, "options.tooltips");
            let id = "options.confirmation-dialogs";
            switch_button::<Confirming>(&mut commands, opts, ui, id);
            if options.names_label.is_some() {
                switch_button::<ObjectNames>(&mut commands, opts, ui, "options.names");
            }
            if !options.notifications.is_empty() {
                let told = section(&mut commands, right, &options.notifications_title);
                for (i, notification) in options.notifications.iter().enumerate() {
                    let indent = if notification.under.is_some() {
                        INDENT
                    } else {
                        0.0
                    };
                    let (on, flip) = (notification.clone(), notification.clone());
                    let switch = Switch::new(
                        move |log: &LogSettings| log.on(&on),
                        move |log: &mut LogSettings| log.flip(&flip),
                    );
                    let id = format!("options.notification.{}", slug(&notification.label));
                    let label = &notification.label;
                    spawn_switch(&mut commands, told, label, indent, id, switch)
                        .insert(NotificationSwitch(i));
                }
            }
            let extras = section(&mut commands, right, &options.extras_title);
            let opts = &options;
            let id = "options.damage-numbers";
            switch_button::<DamageNumbers>(&mut commands, opts, extras, id);
            switch_button::<Border>(&mut commands, opts, extras, "options.supply-border");
            switch_button::<Elapsed>(&mut commands, opts, extras, "options.elapsed-game-time");
        }
        Tab::Video => {
            let basic = section(&mut commands, body, &options.basic_title);
            choice(&mut commands, basic, &options.display_label, DisplayHolder);
            choice(&mut commands, basic, &options.resolution_label, Resolution);
            let aa = &options.anti_aliasing_label;
            choice(&mut commands, basic, aa, AntiAliasingHolder);
            let scale = &options.ui_scale_label;
            let hint = Hint(options.ui_scale_hint.clone());
            choice(
                &mut commands,
                basic,
                scale,
                (UiScaleHolder, hint, Hovered::default()),
            );
            choice(&mut commands, basic, &options.hud_label, HudHolder);
        }
        Tab::Audio => {
            let volume = section(&mut commands, body, &options.volume_title);
            for (channel, name) in Channel::ALL.into_iter().zip(&options.volume_labels) {
                let holder = leveled(
                    (VolumeSlider(channel), slider(slid(), volumes.get(channel))),
                    VolumeLevel(channel),
                );
                choice(&mut commands, volume, name, holder);
            }
            let switches = section(&mut commands, body, &options.sounds_title);
            for sound in [Sound::Chat, Sound::Replies] {
                let id = match sound {
                    Sound::Chat => "options.sound.chat",
                    Sound::Replies => "options.sound.replies",
                };
                let switch = Switch::new(
                    move |s: &Sounds| sound.on(&s.switches),
                    move |s: &mut Sounds| sound.flip(&mut s.switches),
                );
                let name = options.sound_label(sound);
                spawn_switch(&mut commands, switches, name, 0.0, id, switch);
            }
        }
    }
}

/// How far in a switch that matters only while another's on is set.
const INDENT: f32 = 24.0;

/// Spawns a checkbox in `section` for `switch`, named `name` and set
/// `indent` in from the others' left.
fn spawn_switch<'a, R: Resource<Mutability = Mutable>>(
    commands: &'a mut Commands,
    section: Entity,
    name: &str,
    indent: f32,
    id: impl Into<String>,
    switch: Switch<R>,
) -> EntityCommands<'a> {
    // Its box under the options' names, which its hover reaches out past.
    let node = Node {
        margin: UiRect::left(px(indent - CHECKBOX_PAD)),
        ..default()
    };
    let mut spawned = commands.spawn((
        checkbox(node, name, Font::Body),
        switch,
        called(id),
        ChildOf(section),
    ));
    spawned.observe(flip::<R>);
    spawned
}

/// Switches what a [`Switch`] pressed is for.
fn flip<R: Resource<Mutability = Mutable>>(
    activate: On<Activate>,
    switches: Query<&Switch<R>>,
    mut r: ResMut<R>,
) {
    if let Ok(switch) = switches.get(activate.entity) {
        (switch.flip)(&mut *r);
    }
}

/// Ticks each [`Switch`] for what's on in `R`.
fn show_switches<R: Resource>(r: Res<R>, mut switches: Query<(Ref<Switch<R>>, &mut Chosen)>) {
    for (switch, mut chosen) in &mut switches {
        if r.is_changed() || switch.is_added() {
            chosen.set_if_neq(Chosen((switch.on)(&r)));
        }
    }
}

/// How wide a slider is, leaving room in its row for its level.
const SLIDER_WIDTH: f32 = 180.0;

/// A slider's node.
fn slid() -> Node {
    Node {
        width: px(SLIDER_WIDTH),
        ..default()
    }
}

/// What an option's chosen by: a `slider`, and where what it's at is
/// shown, marked `level`.
fn leveled(slider: impl Bundle, level: impl Component) -> impl Bundle {
    let row = Node {
        width: px(LIST_WIDTH),
        align_items: AlignItems::Center,
        column_gap: px(NAME_GAP),
        ..default()
    };
    children![(row, children![slider, (level, text("", Font::Body))])]
}

/// Sets the message log's option a slider's moved to.
fn set_log(
    change: On<ValueChange<f32>>,
    mut commands: Commands,
    sliders: Query<&LogSliderOf>,
    mut log: ResMut<LogSettings>,
) {
    if let Ok(LogSliderOf(which)) = sliders.get(change.source) {
        which.set(&mut log, change.value);
        commands
            .entity(change.source)
            .insert(SliderValue(which.share(&log)));
    }
}

/// The slider for how fast the match's view scrolls at its fastest.
#[derive(Component)]
struct ScrollSlider;

/// How many steps the scroll speed slider moves in for each 1 of speed.
const SCROLL_STEPS: f32 = 10.0;

fn scroll_tops() -> std::ops::RangeInclusive<f32> {
    let [lo, hi] = tgdata::CameraScroll::TOPS;
    lo..=hi
}

/// Keeps the scroll speed slider at the scroll speed.
fn show_scroll_speed(
    mut commands: Commands,
    speed: Res<ScrollSpeed>,
    sliders: Query<(Entity, &SliderValue), With<ScrollSlider>>,
) {
    let at = share(&scroll_tops(), speed.0);
    for (slider, value) in &sliders {
        if value.0 != at {
            commands.entity(slider).insert(SliderValue(at));
        }
    }
}

/// Sets the scroll speed the slider's moved to, to its nearest step.
fn set_scroll_speed(
    change: On<ValueChange<f32>>,
    sliders: Query<(), With<ScrollSlider>>,
    mut speed: ResMut<ScrollSpeed>,
) {
    if !sliders.contains(change.source) {
        return;
    }
    let tops = scroll_tops();
    // Divided last, so a step is the nearest float to it, as saved.
    let top = (along(&tops, change.value) * SCROLL_STEPS).round() / SCROLL_STEPS;
    let top = top.clamp(*tops.start(), *tops.end());
    speed.set_if_neq(ScrollSpeed(top));
}

/// The slider for how far out the match's view is.
#[derive(Component)]
struct ZoomSlider;

/// How many steps the zoom slider moves in for each 1 of zoom.
const ZOOM_STEPS: f32 = 100.0;

/// The zooms the slider runs over: the match's view's limits, which it
/// also has from the main menu, where the next match starts at it.
fn zooms() -> std::ops::RangeInclusive<f32> {
    let (near, far) = tgrender::camera::GAME_ZOOM;
    near..=far
}

/// Keeps the zoom slider at the remembered zoom, as far as it goes.
fn show_zoom(
    mut commands: Commands,
    zoom: Res<CameraZoom>,
    sliders: Query<(Entity, &SliderValue), With<ZoomSlider>>,
) {
    let at = share(&zooms(), zoom.0);
    for (slider, value) in &sliders {
        if value.0 != at {
            commands.entity(slider).insert(SliderValue(at));
        }
    }
}

/// Zooms the view to where the slider's moved, to its nearest step.
fn set_zoom(
    change: On<ValueChange<f32>>,
    sliders: Query<(), With<ZoomSlider>>,
    mut zoom: ResMut<CameraZoom>,
) {
    if !sliders.contains(change.source) {
        return;
    }
    let zooms = zooms();
    let to = (along(&zooms, change.value) * ZOOM_STEPS).round() / ZOOM_STEPS;
    zoom.set_if_neq(CameraZoom(to.clamp(*zooms.start(), *zooms.end())));
}

/// The slider for how fast the match is played, and where what it's at
/// is shown.
#[derive(Component)]
struct SpeedSlider;

#[derive(Component)]
struct SpeedLevel;

/// The match whose speed the slider sets, while this machine may set it.
fn speed_set_by<'a>(
    screen: &State<Screen>,
    orders: Option<&'a Orders>,
    sim: Option<&Sim>,
) -> Option<&'a Orders> {
    let scene = sim.is_some_and(|sim| sim.0.triggers.cutscene);
    let screen = *screen.get() == Screen::Match;
    orders.filter(|o| screen && !scene && o.may(&Action::Speed(1.0)))
}

/// Keeps the speed slider at how fast the match is played, to its
/// nearest step, and lets it be moved only while that's this machine's to
/// set; otherwise it rests at normal.
fn show_speed(
    mut commands: Commands,
    options: Res<Options>,
    screen: Res<State<Screen>>,
    orders: Option<Res<Orders>>,
    sim: Option<Res<Sim>>,
    sliders: Query<(Entity, &SliderValue, Has<bevy::ui::InteractionDisabled>), With<SpeedSlider>>,
    mut levels: Query<&mut Text, With<SpeedLevel>>,
) {
    let set_by = speed_set_by(&screen, orders.as_deref(), sim.as_deref());
    let speeds = &options.speeds;
    let power = crate::clock::stepped(set_by.map_or(0.0, |o| o.speeding().log2()), 0.0, speeds);
    for (slider, value, disabled) in &sliders {
        let at = share(speeds, power);
        if value.0 != at {
            commands.entity(slider).insert(SliderValue(at));
        }
        match (set_by.is_some(), disabled) {
            (true, true) => {
                commands
                    .entity(slider)
                    .remove::<bevy::ui::InteractionDisabled>();
            }
            (false, false) => {
                commands
                    .entity(slider)
                    .insert(bevy::ui::InteractionDisabled);
            }
            _ => {}
        }
    }
    let said = percentage(power.exp2());
    for mut level in &mut levels {
        if level.0 != said {
            level.0 = said.clone();
        }
    }
}

/// Asks for the speed the slider's moved to, to its nearest step.
fn set_speed(
    change: On<ValueChange<f32>>,
    options: Res<Options>,
    screen: Res<State<Screen>>,
    sliders: Query<(), With<SpeedSlider>>,
    mut orders: Option<ResMut<Orders>>,
    sim: Option<Res<Sim>>,
    mut displays: Option<ResMut<crate::displays::Displays>>,
) {
    if !sliders.contains(change.source) {
        return;
    }
    let Some(orders) = orders.as_deref_mut() else {
        return;
    };
    if speed_set_by(&screen, Some(orders), sim.as_deref()).is_none() {
        return;
    }
    let power = crate::clock::stepped(along(&options.speeds, change.value), 0.0, &options.speeds);
    if (orders.speeding().log2() - power).abs() > f32::EPSILON {
        let asked = vec![Action::Speed(power.exp2())];
        crate::clock::ask(orders, displays.as_deref_mut(), asked);
    }
}

/// Says what each of the message log's options is at.
fn show_log_levels(log: Res<LogSettings>, mut levels: Query<(&mut Text, Ref<LogLevel>)>) {
    for (mut text, level) in &mut levels {
        if log.is_changed() || level.is_added() {
            text.0 = level.0.level(&log);
        }
    }
}

/// Lets each notification switch be switched only while what it's under
/// is on.
fn usable_notifications(
    mut commands: Commands,
    options: Res<Options>,
    log: Res<LogSettings>,
    switches: Query<(Entity, Ref<NotificationSwitch>)>,
) {
    for (button, switch) in &switches {
        if !log.is_changed() && !switch.is_added() {
            continue;
        }
        let usable = (options.notifications.get(switch.0))
            .and_then(|n| n.under)
            .and_then(|u| options.notifications.get(u))
            .is_none_or(|over| log.on(over));
        match usable {
            true => commands
                .entity(button)
                .remove::<bevy::ui::InteractionDisabled>(),
            false => commands
                .entity(button)
                .insert(bevy::ui::InteractionDisabled),
        };
    }
}

/// Sets the volume a slider's moved to.
fn set_volume(
    change: On<ValueChange<f32>>,
    mut commands: Commands,
    sliders: Query<&VolumeSlider>,
    mut volumes: ResMut<Volumes>,
) {
    if let Ok(VolumeSlider(channel)) = sliders.get(change.source) {
        volumes.set(*channel, change.value);
        commands
            .entity(change.source)
            .insert(SliderValue(volumes.get(*channel)));
    }
}

/// Says what each volume is at.
fn show_volumes(volumes: Res<Volumes>, mut levels: Query<(&mut Text, Ref<VolumeLevel>)>) {
    for (mut text, level) in &mut levels {
        if volumes.is_changed() || level.is_added() {
            text.0 = format!("{:.0}%", volumes.get(level.0) * 100.0);
        }
    }
}

/// Opens a list of choices, or closes it if it's the one open.
fn open_list(activate: On<Activate>, openers: Query<&Opener>, mut open: ResMut<Open>) {
    if let Ok(Opener(list)) = openers.get(activate.entity) {
        *open = match *open == *list {
            true => Open::Nothing,
            false => *list,
        };
    }
}

/// Shows the hotkeys in use, and the others to choose from while picking.
fn show_hotkeys(
    mut commands: Commands,
    options: Res<Options>,
    open: Res<Open>,
    holder: Single<(Entity, Ref<Hotkeys>)>,
) {
    let (holder, added) = *holder;
    if !options.is_changed() && !open.is_changed() && !added.is_added() {
        return;
    }
    commands.entity(holder).despawn_children();
    let list = Dropdown {
        id: "options.hotkeys".into(),
        row: holder,
        width: px(LIST_WIDTH),
        label: options.hotkeys().map_or("", |c| c.name.as_str()).into(),
        open: *open == Open::Hotkeys,
    };
    let choices = options.configurations.iter();
    let choices = choices.map(|c| {
        let choice = (HotkeysChoice(c.id.clone()), InList);
        (slug(c.id.as_str()), choice, c.name.clone())
    });
    list.spawn(
        &mut commands,
        (Opener(Open::Hotkeys), InList),
        open_list,
        choices,
        choose_hotkeys,
    );
}

fn choose_hotkeys(
    activate: On<Activate>,
    choices: Query<&HotkeysChoice>,
    mut options: ResMut<Options>,
    mut open: ResMut<Open>,
) {
    if let Ok(choice) = choices.get(activate.entity) {
        options.hotkeys = Some(choice.0.clone());
        *open = Open::Nothing;
    }
}

/// Shows how the window takes the screen, and the other ways while
/// picking.
fn show_display(
    mut commands: Commands,
    open: Res<Open>,
    holder: Single<(Entity, Ref<DisplayHolder>)>,
    window: Query<(&Window, Option<&RawHandleWrapper>), With<PrimaryWindow>>,
    mut shown: Local<Option<Display>>,
) {
    let (holder, added) = *holder;
    let window = window.single().ok();
    let display = window.map(|(w, _)| Display::of(w.mode));
    if *shown == display && !open.is_changed() && !added.is_added() {
        return;
    }
    *shown = display;
    // Wayland has no exclusive fullscreen: asked for, it does nothing.
    let wayland = window.and_then(|(_, h)| h).is_some_and(on_wayland);
    let choices = Display::ALL.iter().copied();
    let choices = choices.filter(|d| !(wayland && *d == Display::Fullscreen));
    listed(
        &mut commands,
        holder,
        *open,
        display,
        choices,
        choose_display,
    );
}

fn choose_display(
    activate: On<Activate>,
    choices: Query<&Pick<Display>>,
    mut window: Query<&mut Window, With<PrimaryWindow>>,
    mut windowed: ResMut<WindowedSize>,
    mut open: ResMut<Open>,
) {
    let Ok(choice) = choices.get(activate.entity) else {
        return;
    };
    if let Ok(mut window) = window.single_mut() {
        // Taking the whole screen resizes the window to it, which not every
        // platform undoes on leaving.
        match (Display::of(window.mode), choice.0) {
            (Display::Windowed, Display::Windowed) => {}
            (Display::Windowed, _) => windowed.0 = Some(window.size()),
            (_, Display::Windowed) => {
                if let Some(size) = windowed.0 {
                    window.resolution.set(size.x, size.y);
                }
            }
            _ => {}
        }
        window.mode = choice.0.mode();
    }
    *open = Open::Nothing;
}

/// Keeps the window's mode to what it is when the platform changes it, as
/// on leaving fullscreen by the system's own shortcut, so the options say
/// what it is and choosing the mode it had again isn't taken as no change.
pub fn follow_window(
    mut resized: MessageReader<WindowResized>,
    mut window: Query<(Entity, &mut Window), With<PrimaryWindow>>,
    _winit: NonSendMarker,
) {
    let Ok((entity, mut window)) = window.single_mut() else {
        return;
    };
    if !resized.read().any(|r| r.window == entity) {
        return;
    }
    let full =
        WINIT_WINDOWS.with_borrow(|w| w.get_window(entity).map(|w| w.fullscreen().is_some()));
    let Some(full) = full else {
        return;
    };
    let windowed = Display::of(window.mode) == Display::Windowed;
    if full == windowed {
        let now = if full {
            Display::Borderless
        } else {
            Display::Windowed
        };
        window.mode = now.mode();
    }
}

/// A window's size as the options show it, e.g. `1280x720`.
pub fn size_of(window: &Window) -> UVec2 {
    window.size().round().as_uvec2()
}

/// Shows the window's size, and the others to choose from while picking:
/// those smaller than the screen, which leaves room for its frame.
fn show_resolution(
    mut commands: Commands,
    open: Res<Open>,
    holder: Single<(Entity, Ref<Resolution>)>,
    window: Query<(&Window, Option<&OnMonitor>), With<PrimaryWindow>>,
    monitors: Query<&Monitor>,
    primary: Query<&Monitor, With<PrimaryMonitor>>,
    mut shown: Local<Option<UVec2>>,
) {
    let (holder, added) = *holder;
    let window = window.single().ok();
    let size = window.map(|(w, _)| size_of(w));
    if *shown == size && !open.is_changed() && !added.is_added() {
        return;
    }
    *shown = size;
    commands.entity(holder).despawn_children();
    let list = Dropdown {
        id: "options.resolution".into(),
        row: holder,
        width: px(LIST_WIDTH),
        label: size
            .map_or(String::new(), |s| format!("{}x{}", s.x, s.y))
            .into(),
        open: *open == Open::Resolution,
    };
    // The screen the window's on, which the other modes take too.
    let on = window
        .and_then(|(_, on)| on)
        .and_then(|on| monitors.get(on.0).ok());
    let room = on.or(primary.single().ok()).map(room);
    let choices = fitting(room).map(|s| {
        let size = format!("{}x{}", s.x, s.y);
        (size.clone(), (ResolutionChoice(s), InList), size)
    });
    list.spawn(
        &mut commands,
        (Opener(Open::Resolution), InList),
        open_list,
        choices,
        choose_resolution,
    );
}

fn choose_resolution(
    activate: On<Activate>,
    choices: Query<&ResolutionChoice>,
    mut window: Query<&mut Window, With<PrimaryWindow>>,
    mut open: ResMut<Open>,
) {
    let Ok(choice) = choices.get(activate.entity) else {
        return;
    };
    if let Ok(mut window) = window.single_mut() {
        // Neither a maximised window nor one that fills the screen takes a
        // size.
        window.mode = WindowMode::Windowed;
        window.set_maximized(false);
        let size = choice.0.as_vec2();
        window.resolution.set(size.x, size.y);
    }
    *open = Open::Nothing;
}

/// Shows the `T` chosen in the `H` that holds it, and the others while
/// picking.
fn show_listed<T: Listed + Resource<Mutability = Mutable>, H: Component>(
    mut commands: Commands,
    chosen: Res<T>,
    open: Res<Open>,
    holder: Single<(Entity, Ref<H>)>,
) {
    let (holder, added) = *holder;
    if !chosen.is_changed() && !open.is_changed() && !added.is_added() {
        return;
    }
    let choices = T::ALL.iter().copied();
    let current = Some(*chosen);
    listed(
        &mut commands,
        holder,
        *open,
        current,
        choices,
        choose_listed::<T>,
    );
}

fn choose_listed<T: Listed + Resource<Mutability = Mutable>>(
    activate: On<Activate>,
    choices: Query<&Pick<T>>,
    mut chosen: ResMut<T>,
    mut open: ResMut<Open>,
) {
    if let Ok(choice) = choices.get(activate.entity) {
        chosen.set_if_neq(choice.0);
        *open = Open::Nothing;
    }
}

/// Shows the interface's scale, and the others while picking.
fn show_ui_scale(
    mut commands: Commands,
    setting: Res<UiScaleSetting>,
    open: Res<Open>,
    holder: Single<(Entity, Ref<UiScaleHolder>)>,
) {
    let (holder, added) = *holder;
    if !setting.is_changed() && !open.is_changed() && !added.is_added() {
        return;
    }
    commands.entity(holder).despawn_children();
    let list = Dropdown {
        id: "options.ui-scale".into(),
        row: holder,
        width: px(LIST_WIDTH),
        label: percentage(setting.0).into(),
        open: *open == Open::UiScale,
    };
    let choices = UI_SCALE_CHOICES.iter().filter(|s| UI_SCALES.contains(s));
    let choices = choices.map(|&s| {
        let shown = percentage(s);
        (slug(&shown), (UiScaleChoice(s), InList), shown)
    });
    list.spawn(
        &mut commands,
        (Opener(Open::UiScale), InList),
        open_list,
        choices,
        choose_ui_scale,
    );
}

fn choose_ui_scale(
    activate: On<Activate>,
    choices: Query<&UiScaleChoice>,
    mut setting: ResMut<UiScaleSetting>,
    mut open: ResMut<Open>,
) {
    if let Ok(choice) = choices.get(activate.entity) {
        setting.set_if_neq(UiScaleSetting(choice.0));
        *open = Open::Nothing;
    }
}

/// Gives the map's camera the anti-aliasing chosen, as it's chosen and as
/// each match spawns its own. The post-process kinds go without MSAA,
/// which they'd only add their cost to.
fn anti_alias(
    mut commands: Commands,
    chosen: Res<AntiAliasing>,
    cameras: Query<(Entity, Ref<RtsCamera>)>,
) {
    for (camera, added) in &cameras {
        if !chosen.is_changed() && !added.is_added() {
            continue;
        }
        let mut camera = commands.entity(camera);
        camera.remove::<(Fxaa, Smaa)>();
        match *chosen {
            AntiAliasing::Off => camera.insert(Msaa::Off),
            AntiAliasing::Msaa => camera.insert(Msaa::Sample4),
            AntiAliasing::Fxaa => camera.insert((Msaa::Off, Fxaa::default())),
            AntiAliasing::Smaa => camera.insert((Msaa::Off, Smaa::default())),
        };
    }
}

/// A button and what it chooses.
type Choice<'a> = (
    &'a mut Chosen,
    Option<&'a TabButton>,
    Option<&'a HotkeysChoice>,
    Option<&'a Pick<Display>>,
    Option<&'a ResolutionChoice>,
    Option<&'a Pick<AntiAliasing>>,
    Option<&'a UiScaleChoice>,
    Option<&'a Pick<Hud>>,
);

/// The buttons the options choose with.
type Choosing = Or<(
    With<TabButton>,
    With<HotkeysChoice>,
    With<Pick<Display>>,
    With<ResolutionChoice>,
    With<Pick<AntiAliasing>>,
    With<UiScaleChoice>,
    With<Pick<Hud>>,
)>;

fn mark_chosen(
    options: Res<Options>,
    tab: Res<Tab>,
    anti_aliasing: Res<AntiAliasing>,
    ui_scale: Res<UiScaleSetting>,
    hud: Res<Hud>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut buttons: Query<Choice, Choosing>,
) {
    let window = window.single().ok();
    let size = window.map(size_of);
    let display = window.map(|w| Display::of(w.mode));
    for (mut chosen, shown, hotkeys, mode, resolution, aa, scale, interface) in &mut buttons {
        let now = shown.is_some_and(|t| t.0 == *tab)
            || hotkeys.is_some_and(|h| options.hotkeys.as_ref() == Some(&h.0))
            || mode.is_some_and(|m| display == Some(m.0))
            || resolution.is_some_and(|r| size == Some(r.0))
            || aa.is_some_and(|a| *anti_aliasing == a.0)
            || scale.is_some_and(|s| ui_scale.0 == s.0)
            || interface.is_some_and(|h| *hud == h.0);
        chosen.set_if_neq(Chosen(now));
    }
}

/// Closes whichever list is open on a press anywhere but on it.
fn close_list(
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    mut open: ResMut<Open>,
    list: Query<&Hovered, With<InList>>,
) {
    let pressed = mouse.is_some_and(|m| m.just_pressed(MouseButton::Left));
    if pressed && !list.iter().any(|h| h.get()) {
        open.set_if_neq(Open::Nothing);
    }
}

/// Has the player go by what's typed in the [`NicknameBox`] whenever that
/// makes a name.
fn type_nickname(
    boxes: Query<(&Field, &NicknameBox), Changed<Field>>,
    mut nickname: ResMut<Nickname>,
    mut set: ResMut<NicknameSet>,
) {
    for (field, NicknameBox(before)) in &boxes {
        let typed = tghost::name(&field.text);
        // Not just for being put up with the name it has.
        if typed.is_some() && field.text != *before {
            set.set_if_neq(NicknameSet(true));
        }
        nickname.set_if_neq(Nickname(typed.unwrap_or_else(|| before.clone())));
    }
}

/// Has the person go by their nickname in the match once the options
/// over it are left, as what else is changed in them applies.
fn rename_in_match(
    pages: Query<(), With<Page>>,
    nickname: Res<Nickname>,
    mut orders: ResMut<crate::orders::Orders>,
) {
    if pages.is_empty() {
        orders.go_by(&nickname.0);
    }
}

/// Enter in the [`NicknameBox`] gives the keyboard back, and shows the name
/// what was typed made.
fn enter_nickname(
    entered: On<Entered>,
    mut boxes: Query<(&mut Field, &mut NicknameBox)>,
    nickname: Res<Nickname>,
    mut focused: ResMut<Focused>,
) {
    if let Ok((mut field, mut before)) = boxes.get_mut(entered.entity) {
        field.text = nickname.0.clone();
        before.0 = nickname.0.clone();
        focused.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use bevy::state::app::StatesPlugin;

    use super::*;

    fn configuration(id: &str, name: &str) -> HotkeyConfiguration {
        HotkeyConfiguration {
            id: id.into(),
            name: name.into(),
            file: None,
        }
    }

    fn options(named: Option<&str>) -> Options {
        let configurations = vec![
            configuration("classic", "Standard"),
            configuration("visual", "Visual"),
        ];
        Options::of(
            configurations,
            named.map(Id::from),
            &tgdata::Strings::default(),
        )
    }

    fn app() -> App {
        app_on(Screen::Options)
    }

    /// As [`app`], with the options over `screen`.
    fn app_on(screen: Screen) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            StatesPlugin,
            bevy::input::InputPlugin,
            OptionsPlugin,
            crate::fields::FieldsPlugin,
        ))
        .insert_state(screen)
        .insert_resource(options(Some("classic")))
        .insert_resource(Nickname("Player".into()))
        .init_resource::<NicknameSet>()
        .insert_resource(Volumes::from(tgdata::Volumes {
            main: 0.8,
            fx: 0.8,
            speech: 0.95,
            music: 0.7,
        }))
        .insert_resource(Sounds::of(Default::default(), &[]))
        .init_resource::<Border>()
        .insert_resource(Elapsed(false))
        .insert_resource(ObjectNames(true))
        .insert_resource(UiScaleSetting(1.0))
        .init_resource::<Hud>()
        .add_message::<WindowResized>();
        if screen != Screen::Options {
            let over = |mut commands: Commands, options: Res<Options>| {
                page(&mut commands, &options);
            };
            app.world_mut().run_system_cached(over).unwrap();
        }
        app.update();
        app
    }

    fn activate<C: Component>(app: &mut App, which: impl Fn(&C) -> bool) {
        let world = app.world_mut();
        let mut buttons = world.query::<(Entity, &C)>();
        let found = buttons.iter(world).find(|(_, c)| which(c));
        let (entity, _) = found.expect("no such button");
        world.trigger(Activate { entity });
        app.update();
    }

    fn choices(app: &mut App) -> usize {
        let world = app.world_mut();
        world.query::<&HotkeysChoice>().iter(world).count()
    }

    fn press(app: &mut App, chord: &str) {
        let keys = crate::drive::press(app.world_mut(), chord).unwrap();
        app.update();
        crate::drive::release(app.world_mut(), &keys);
        app.update();
    }

    fn nickname(app: &App) -> &str {
        &app.world().resource::<Nickname>().0
    }

    fn shown_nickname(app: &mut App) -> String {
        let world = app.world_mut();
        let mut boxes = world.query_filtered::<&Children, With<NicknameBox>>();
        let child = boxes.single(world).unwrap()[0];
        world.get::<Text>(child).unwrap().0.clone()
    }

    #[test]
    fn the_nickname_is_what_is_typed_trimmed_and_no_longer_than_a_name() {
        let mut app = app();
        assert_eq!(shown_nickname(&mut app), "Player");
        // Shown, it isn't yet set.
        assert!(!app.world().resource::<NicknameSet>().0);
        // Keys go nowhere until the box is pressed.
        press(&mut app, "a");
        assert_eq!(nickname(&app), "Player");
        activate::<NicknameBox>(&mut app, |_| true);
        for _ in 0.."Player".len() {
            press(&mut app, "backspace");
        }
        // Nothing left is no name, so the last stands.
        assert_eq!(shown_nickname(&mut app), "_");
        assert_eq!(nickname(&app), "Player");
        for key in ["space", "b", "o", "b", "space"] {
            press(&mut app, key);
        }
        assert_eq!(shown_nickname(&mut app), " bob _");
        assert_eq!(nickname(&app), "bob");
        assert!(app.world().resource::<NicknameSet>().0);
        for _ in 0..30 {
            press(&mut app, "x");
        }
        assert_eq!(nickname(&app), format!(" bob {}", "x".repeat(13)).trim());
        press(&mut app, "enter");
        assert_eq!(shown_nickname(&mut app), nickname(&app));
        press(&mut app, "x");
        assert_eq!(nickname(&app).len(), 17);
    }

    #[test]
    fn starts_on_the_set_named_or_the_first() {
        let chosen = |named| options(named).hotkeys().map(|c| c.name.clone());
        assert_eq!(chosen(Some("visual")).as_deref(), Some("Visual"));
        assert_eq!(chosen(Some("missing")).as_deref(), Some("Standard"));
        assert_eq!(chosen(None).as_deref(), Some("Standard"));
        let none = Options::of(
            Vec::new(),
            Some("classic".into()),
            &tgdata::Strings::default(),
        );
        assert!(none.hotkeys().is_none());
    }

    #[test]
    fn the_list_opens_and_a_choice_from_it_is_kept() {
        let mut app = app();
        assert_eq!(choices(&mut app), 0);
        activate::<Opener>(&mut app, |o| o.0 == Open::Hotkeys);
        assert_eq!(choices(&mut app), 2);
        activate::<HotkeysChoice>(&mut app, |c| c.0.as_str() == "visual");
        assert_eq!(choices(&mut app), 0);
        let options = app.world().resource::<Options>();
        assert_eq!(options.hotkeys().map(|c| c.id.as_str()), Some("visual"));
    }

    #[test]
    fn a_resolution_chosen_sizes_the_window() {
        let mut app = app();
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Video);
        activate::<Opener>(&mut app, |o| o.0 == Open::Resolution);
        activate::<ResolutionChoice>(&mut app, |r| r.0 == UVec2::new(1600, 900));
        let world = app.world_mut();
        let window = world.query::<&Window>().single(world).unwrap();
        assert_eq!(window.size(), Vec2::new(1600.0, 900.0));
        assert_eq!(*world.resource::<Open>(), Open::Nothing);
    }

    #[test]
    fn a_display_chosen_sets_the_window_mode_and_a_resolution_unsets_it() {
        let mut app = app();
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Video);
        activate::<Opener>(&mut app, |o| o.0 == Open::Display);
        activate::<Pick<Display>>(&mut app, |d| d.0 == Display::Borderless);
        let mode = |app: &mut App| {
            let world = app.world_mut();
            Display::of(world.query::<&Window>().single(world).unwrap().mode)
        };
        assert_eq!(mode(&mut app), Display::Borderless);
        activate::<Opener>(&mut app, |o| o.0 == Open::Resolution);
        activate::<ResolutionChoice>(&mut app, |r| r.0 == UVec2::new(1600, 900));
        assert_eq!(mode(&mut app), Display::Windowed);
    }

    #[test]
    fn each_display_is_the_mode_it_sets() {
        for &display in Display::ALL {
            assert_eq!(Display::of(display.mode()), display);
        }
    }

    #[test]
    fn the_display_and_anti_aliasing_chosen_are_marked() {
        let mut app = app();
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Video);
        activate::<Opener>(&mut app, |o| o.0 == Open::Display);
        activate::<Pick<Display>>(&mut app, |d| d.0 == Display::Fullscreen);
        activate::<Opener>(&mut app, |o| o.0 == Open::Display);
        app.update();
        assert_eq!(marked::<Display>(&mut app), vec![Display::Fullscreen]);
        activate::<Opener>(&mut app, |o| o.0 == Open::AntiAliasing);
        activate::<Pick<AntiAliasing>>(&mut app, |a| a.0 == AntiAliasing::Fxaa);
        activate::<Opener>(&mut app, |o| o.0 == Open::AntiAliasing);
        app.update();
        assert_eq!(marked::<AntiAliasing>(&mut app), vec![AntiAliasing::Fxaa]);
    }

    #[test]
    fn an_interface_chosen_is_set_and_marked() {
        let mut app = app();
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Video);
        activate::<Opener>(&mut app, |o| o.0 == Open::Hud);
        activate::<Pick<Hud>>(&mut app, |h| h.0 == Hud::Original);
        assert_eq!(*app.world().resource::<Hud>(), Hud::Original);
        activate::<Opener>(&mut app, |o| o.0 == Open::Hud);
        app.update();
        let world = app.world_mut();
        let mut choices = world.query::<(&Pick<Hud>, &Chosen)>();
        let marked: Vec<_> = (choices.iter(world).filter(|(_, c)| c.0))
            .map(|(h, _)| h.0)
            .collect();
        assert_eq!(marked, vec![Hud::Original]);
    }

    #[test]
    fn a_ui_scale_chosen_is_set_and_marked() {
        let mut app = app();
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Video);
        activate::<Opener>(&mut app, |o| o.0 == Open::UiScale);
        activate::<UiScaleChoice>(&mut app, |s| s.0 == 1.5);
        assert_eq!(app.world().resource::<UiScaleSetting>().0, 1.5);
        assert_eq!(*app.world().resource::<Open>(), Open::Nothing);
        activate::<Opener>(&mut app, |o| o.0 == Open::UiScale);
        app.update();
        let world = app.world_mut();
        let mut choices = world.query::<(&UiScaleChoice, &Chosen)>();
        let marked: Vec<_> = choices
            .iter(world)
            .filter(|(_, c)| c.0)
            .map(|(s, _)| s.0)
            .collect();
        assert_eq!(marked, vec![1.5]);
    }

    fn marked<T: Listed>(app: &mut App) -> Vec<T> {
        let world = app.world_mut();
        let mut picks = world.query::<(&Pick<T>, &Chosen)>();
        picks
            .iter(world)
            .filter(|(_, c)| c.0)
            .map(|(p, _)| p.0)
            .collect()
    }

    #[test]
    fn anti_aliasing_chosen_reaches_cameras_now_and_later() {
        let mut app = app();
        let camera = || (Camera3d::default(), RtsCamera::new(Vec3::ZERO));
        let first = app.world_mut().spawn(camera()).id();
        app.update();
        assert_eq!(app.world().get::<Msaa>(first), Some(&Msaa::Sample4));
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Video);
        activate::<Opener>(&mut app, |o| o.0 == Open::AntiAliasing);
        activate::<Pick<AntiAliasing>>(&mut app, |a| a.0 == AntiAliasing::Smaa);
        let world = app.world();
        assert_eq!(world.get::<Msaa>(first), Some(&Msaa::Off));
        assert!(world.get::<Smaa>(first).is_some());
        activate::<Opener>(&mut app, |o| o.0 == Open::AntiAliasing);
        activate::<Pick<AntiAliasing>>(&mut app, |a| a.0 == AntiAliasing::Fxaa);
        let later = app.world_mut().spawn(camera()).id();
        app.update();
        for camera in [first, later] {
            let world = app.world();
            assert!(world.get::<Smaa>(camera).is_none());
            assert!(world.get::<Fxaa>(camera).is_some());
        }
    }

    #[test]
    fn a_volume_slider_moved_sets_its_volume_and_says_it() {
        let mut app = app();
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Audio);
        let world = app.world_mut();
        let mut sliders = world.query::<(Entity, &VolumeSlider, &SliderValue)>();
        let found = sliders.iter(world).find(|(_, s, _)| s.0 == Channel::Music);
        let (source, _, value) = found.expect("no music slider");
        assert_eq!(value.0, 0.7);
        world.trigger(ValueChange {
            source,
            value: 0.25f32,
            is_final: true,
        });
        app.update();
        let world = app.world_mut();
        assert_eq!(world.resource::<Volumes>().get(Channel::Music), 0.25);
        assert_eq!(world.get::<SliderValue>(source), Some(&SliderValue(0.25)));
        let mut levels = world.query::<(&VolumeLevel, &Text)>();
        let said: Vec<_> = levels
            .iter(world)
            .map(|(l, t)| (l.0, t.0.clone()))
            .collect();
        assert!(said.contains(&(Channel::Music, "25%".into())));
        assert!(said.contains(&(Channel::Speech, "95%".into())));
    }

    /// Presses the button called `id`.
    fn press_id(app: &mut App, id: &str) {
        let world = app.world_mut();
        let mut buttons = world.query::<(Entity, &crate::ui::ButtonId)>();
        let found = buttons.iter(world).find(|(_, b)| b.0 == id);
        let (entity, _) = found.expect("no such button");
        world.trigger(Activate { entity });
        app.update();
    }

    /// Whether the switch called `id` is ticked.
    fn ticked(app: &mut App, id: &str) -> bool {
        let world = app.world_mut();
        let mut buttons = world.query::<(&crate::ui::ButtonId, &Chosen)>();
        let found = buttons.iter(world).find(|(b, _)| b.0 == id);
        found.expect("no such switch").1.0
    }

    #[test]
    fn a_sound_switch_turns_its_sound_off_and_is_unticked() {
        let mut app = app();
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Audio);
        assert!(ticked(&mut app, "options.sound.replies"));
        press_id(&mut app, "options.sound.replies");
        assert!(!ticked(&mut app, "options.sound.replies"));
        assert!(ticked(&mut app, "options.sound.chat"));
        let switches = app.world().resource::<Sounds>().switches;
        assert!(!switches.replies && switches.chat);
    }

    #[test]
    fn the_border_switch_is_ticked_while_it_shows() {
        let mut app = app();
        let before = app.world().resource::<Border>().0;
        assert_eq!(ticked(&mut app, "options.supply-border"), before);
        press_id(&mut app, "options.supply-border");
        assert_eq!(app.world().resource::<Border>().0, !before);
        assert_eq!(ticked(&mut app, "options.supply-border"), !before);
    }

    #[test]
    fn the_elapsed_time_switch_switches_it() {
        let mut app = app();
        press_id(&mut app, "options.elapsed-game-time");
        assert!(app.world().resource::<Elapsed>().0);
    }

    #[test]
    fn a_notification_switch_can_be_pressed_only_while_what_its_under_is_on() {
        let mut app = app();
        let named = [("ToggleEngage", None), ("ToggleEngageAudioOnly", None)];
        let named = named.map(|(n, l)| (n.to_string(), l)).to_vec();
        app.world_mut().resource_mut::<Options>().notifications = Notification::all(named);
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Audio);
        activate::<TabButton>(&mut app, |t| t.0 == Tab::Game);
        let usable = |app: &mut App| {
            let world = app.world_mut();
            let mut buttons =
                world.query::<(&crate::ui::ButtonId, Has<bevy::ui::InteractionDisabled>)>();
            let found = buttons
                .iter(world)
                .find(|(b, _)| b.0.ends_with("engageaudioonly"));
            !found.expect("no audio-only switch").1
        };
        let engage = "options.notification.toggleengage";
        let on = ticked(&mut app, engage);
        assert_eq!(usable(&mut app), on);
        press_id(&mut app, engage);
        assert_eq!(usable(&mut app), !on);
    }

    #[test]
    fn the_names_switch_hides_names_over_things() {
        let mut app = app();
        press_id(&mut app, "options.names");
        assert!(!app.world().resource::<ObjectNames>().0);
    }

    #[test]
    fn the_camera_rotation_switch_lets_the_view_turn() {
        let mut app = app();
        assert!(!app.world().resource::<CameraRotation>().0);
        press_id(&mut app, "options.camera-rotation");
        assert!(app.world().resource::<CameraRotation>().0);
    }

    #[test]
    fn the_damage_numbers_switch_shows_them() {
        let mut app = app();
        assert!(!app.world().resource::<DamageNumbers>().0);
        press_id(&mut app, "options.damage-numbers");
        assert!(app.world().resource::<DamageNumbers>().0);
    }

    #[test]
    fn the_tooltips_and_confirmation_switches_turn_them_off() {
        let mut app = app();
        press_id(&mut app, "options.tooltips");
        assert!(!app.world().resource::<Tooltips>().0);
        press_id(&mut app, "options.confirmation-dialogs");
        assert!(!app.world().resource::<Confirming>().0);
    }

    /// The speed slider, where it's at, whether it's greyed and what it
    /// says the speed is.
    fn speed_slider(app: &mut App) -> (Entity, f32, bool, String) {
        let world = app.world_mut();
        let mut sliders = world.query_filtered::<
            (Entity, &SliderValue, Has<bevy::ui::InteractionDisabled>),
            With<SpeedSlider>,
        >();
        let (slider, value, greyed) = sliders.single(world).unwrap();
        let (value, greyed) = (value.0, greyed);
        let mut levels = world.query_filtered::<&Text, With<SpeedLevel>>();
        let said = levels.single(world).unwrap().0.clone();
        (slider, value, greyed, said)
    }

    #[test]
    fn the_game_speed_rests_greyed_at_normal_outside_a_match() {
        let mut app = app();
        app.update();
        let (_, at, greyed, said) = speed_slider(&mut app);
        assert_eq!((at, greyed, said.as_str()), (0.5, true, "100%"));
    }

    #[test]
    fn the_scroll_speed_slider_sets_the_top_speed_to_its_nearest_tenth() {
        let mut app = app_on(Screen::Options);
        app.update();
        let world = app.world_mut();
        let mut sliders = world.query_filtered::<(Entity, &SliderValue), With<ScrollSlider>>();
        let (source, at) = sliders.single(world).unwrap();
        assert!((at.0 - 9.0 / 29.0).abs() < 1e-6, "the built-in 10");
        world.trigger(ValueChange {
            source,
            value: 0.5f32,
            is_final: true,
        });
        app.update();
        // Halfway from 1 to 30 is 15.5.
        assert_eq!(app.world().resource::<ScrollSpeed>().0, 15.5);
        let world = app.world_mut();
        world.trigger(ValueChange {
            source,
            value: 0.123f32,
            is_final: true,
        });
        assert_eq!(app.world().resource::<ScrollSpeed>().0, 4.6);
    }

    #[test]
    fn the_zoom_slider_shows_and_sets_the_remembered_zoom() {
        let mut app = app_on(Screen::Options);
        app.insert_resource(CameraZoom(0.5));
        app.update();
        let world = app.world_mut();
        let mut sliders = world.query_filtered::<(Entity, &SliderValue), With<ZoomSlider>>();
        let (source, at) = sliders.single(world).unwrap();
        assert_eq!(at.0, 0.0, "past its nearest, at In");
        world.trigger(ValueChange {
            source,
            value: 0.5f32,
            is_final: true,
        });
        assert_eq!(app.world().resource::<CameraZoom>().0, 1.05);
    }

    #[test]
    fn the_game_speed_slider_sets_the_speed_to_its_nearest_step() {
        let mut app = app_on(Screen::Match);
        app.insert_resource(Orders::default());
        app.update();
        let (source, at, greyed, said) = speed_slider(&mut app);
        assert_eq!((at, greyed, said.as_str()), (0.5, false, "100%"));
        // 1.2 of the way from -2 to 2 is nearest 1, twice as fast.
        let world = app.world_mut();
        world.trigger(ValueChange {
            source,
            value: 0.8f32,
            is_final: true,
        });
        app.update();
        assert_eq!(app.world().resource::<Orders>().speeding(), 2.0);
        let (_, at, _, said) = speed_slider(&mut app);
        assert_eq!((at, said.as_str()), (0.75, "200%"));
    }
}
