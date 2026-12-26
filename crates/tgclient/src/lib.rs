//! Plays the matches of a game on TimeGate's engine, set up in a custom
//! game's lobby or on a map given on the command line, or hosted elsewhere
//! and joined. Everything comes from the game's data but what a [`Program`]
//! gives: each game's own program is a [`run`] with its own.
//!
//! You play one of the map's sides, or watch, and the computer plays the rest. Click one of your units or its
//! banner to select its organization, Shift+click to add an organization to the
//! selection or take it out, or drag a box over several, with Shift to add
//! them, up to six at once. Click one of your buildings to select it
//! instead; the [`object_display`] along the bottom shows what's selected. The selection
//! passes from a truck to the building it unpacks into, and back as the
//! building packs up. Right-click the ground to send the selection there, keeping its
//! organizations' places relative to each other and stopping to fight enemies on
//! the way. Alt with a number key picks the selection's formation, in the order each organization's
//! layout lists them, as the [`formations`] buttons beside the display do, and the buttons in the corner give the selection the
//! orders in [`actions`]. Clicking the minimap moves the camera there, or
//! gives an aimed order there. Units and buildings make their sounds as they're
//! selected, ordered, move, fire and die, and show their [`effects`] as they
//! fire, are hurt, die, and pack or unpack. Escape opens a menu that holds
//! the match still while it's up. [`supply`] is drawn on the map. The game's
//! own hotkeys work what they're bound to, by way of [`keys`], so the
//! arrows, not letters, move the camera.

/// Has `$words` default to what its `of` makes of no strings at all, the
/// words it falls back on where the game lacks them.
macro_rules! words_default {
    ($words:ty) => {
        impl Default for $words {
            fn default() -> Self {
                <$words>::of(&tgdata::Strings::default())
            }
        }
    };
}

mod actions;
mod backdrop;
mod banner;
mod banners;
mod button_flashes;
mod campaigns;
mod chat;
mod cheats;
mod cli;
mod clock;
mod commanding;
mod confirm;
mod connection;
mod control_groups;
mod curtains;
mod deliveries;
mod displays;
mod drawn;
mod drive;
mod effects;
mod emblem;
mod facing;
mod fields;
mod flares;
mod fog;
mod formations;
mod ghost;
mod handover;
mod heard;
mod hud;
mod idle;
mod intent;
mod keys;
mod lan;
mod last_launch;
mod leaving;
mod loading;
mod lobby;
mod marks;
mod menu;
mod messages;
mod minimap;
mod music;
mod naming;
mod object_display;
mod objectives;
mod options;
mod orders;
mod outcome;
mod pause;
mod paused;
mod perf;
mod placing;
mod pointing;
mod politics;
mod random;
mod random_map;
mod returning;
mod ticking;
mod transfer;
mod ui_scale;
mod views;
use tghost::presets;
mod resource_bar;
mod saved;
mod saves;
mod scenario;
mod scripted_camera;
mod scrolling;
mod selection;
mod sound;
mod special_ops;
mod speech;
mod staging;
mod subtitles;
mod sunlight;
mod supply;
mod technologies;
mod times;
mod ui;
mod video;
mod watch;
mod waypoints;
mod weather;
mod world_war;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use bevy::ecs::component::Mutable;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use cli::{Options, usage};
use clock::keep_time;
use commanding::{choose_formation, keep_selection, select, selection_sounds};
use loading::{
    LoadingScreen, Pending, StageWords, join, load, open_screen, own_game, ready, stop_awaiting,
};
use marks::{TINTS, setup_overlays, show_focus, show_health, show_model_marks};
use orders::Orders;
use pointing::focus;
use selection::Selection;
use tgdata::GameData;
use tgmap::{Map, Recruits};
use tgrender::camera;
use tgrender::models::Models;
use tgrender::shot::{self, ShotPlugin};
use tgrender::{Edge, MapRenderPlugin};
use tgsim::{TICK, World};
use ticking::{HoldFirstTick, InTouch, LateTicks, Telling, Ticks, carry_out, step};
use ui_scale::{UiScaleSetting, fit_ui, target_map};
use views::{
    clear_scenery, setup, show_buildings, show_packing, show_trailers, show_units, show_wrecks,
    spawn_views,
};

/// What a game's program says of it that its data doesn't.
#[derive(Clone)]
pub struct Program {
    /// The program's name, for its usage, errors and the folder its
    /// options are kept in.
    pub name: &'static str,
    /// What the game's data calls the game, as [`GameData::is_of`] takes
    /// it: the program plays only data of its own game.
    pub tag: &'static str,
    /// A map of the game's to name in the usage.
    pub example_map: &'static str,
    /// The program's version, shown on the main menu.
    pub version: &'static str,
    /// The words the game's players give its cheats by, each with the long
    /// name of the cheat, as [`cheats::Cheats`] has them.
    pub cheats: &'static [(&'static str, &'static str)],
}

/// How our interface looks for the game, from this project's own data
/// ([`GameData::modern_interface`]) and the [`Program`].
#[derive(Resource, Clone)]
pub(crate) struct Look {
    /// What the game is called on its window, and on the main menu
    /// without a logo: the program's name where the data doesn't say.
    pub(crate) title: String,
    /// The path in the data of the image crowning the main menu.
    pub(crate) logo: Option<String>,
    /// What the main menu stands over, if anything.
    pub(crate) backdrop: Option<backdrop::View>,
    pub(crate) version: &'static str,
}

impl Look {
    fn new(program: &Program, look: &tgdata::defs::ModernInterface) -> Look {
        let backdrop = look.backdrop_map.clone().and_then(|map| {
            let Some(focus) = look.backdrop_focus else {
                warn!("no backdrop_focus for the backdrop {map}");
                return None;
            };
            Some(backdrop::View {
                map,
                focus,
                troops: look.backdrop_troops.clone(),
                plane: look.backdrop_plane.clone(),
                regiment: look.backdrop_regiment.clone(),
            })
        });
        Look {
            title: (look.title.clone()).unwrap_or_else(|| program.name.to_string()),
            logo: look.logo.clone(),
            backdrop,
            version: program.version,
        }
    }
}

#[derive(States, Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Screen {
    MainMenu,
    Options,
    Lan,
    Lobby,
    Loading,
    Match,
    Debriefing,
    Campaign,
    WorldWar,
    WorldMap,
}

/// Adding resources that last a match.
trait PerMatch {
    /// Adds the resource `R`, made anew as each match starts so none of the
    /// last one's lingers.
    fn init_per_match<R: Resource<Mutability = Mutable> + Default>(&mut self) -> &mut Self;
}

impl PerMatch for App {
    fn init_per_match<R: Resource<Mutability = Mutable> + Default>(&mut self) -> &mut Self {
        self.init_resource::<R>()
            .add_systems(OnEnter(Screen::Match), |mut r: ResMut<R>| {
                *r = R::default();
            })
    }
}

/// The game's data, which a match shares as it's loaded and played.
#[derive(Resource)]
struct Data(Arc<GameData>);

#[derive(Resource)]
struct Loaded {
    game: Arc<GameData>,
    map: Map,
}

#[derive(Resource)]
struct Sim(World);

impl Sim {
    /// The game time a fraction `t` of a step past the last step played.
    pub(crate) fn time_at(&self, t: f32) -> f32 {
        self.0.time + t * self.0.step()
    }
}

/// The models objects are drawn with, for drawing more mid-match.
#[derive(Resource)]
struct Drawn(Models);

impl std::ops::Deref for Drawn {
    type Target = Models;

    fn deref(&self) -> &Models {
        &self.0
    }
}

impl std::ops::DerefMut for Drawn {
    fn deref_mut(&mut self) -> &mut Models {
        &mut self.0
    }
}

/// Which of the map's sides to play, counting from 1, as asked on the command
/// line.
#[derive(Resource, Clone, Copy)]
struct Side(Option<usize>);

/// What the person playing goes by.
#[derive(Resource, Clone, PartialEq)]
pub(crate) struct Nickname(pub(crate) String);

/// Whether the person playing has ever said what they go by, rather than
/// going by the default.
#[derive(Resource, Clone, Copy, PartialEq, Default)]
pub(crate) struct NicknameSet(pub(crate) bool);

/// Whether the hotkeys for developing the game, and the driver's cheats,
/// may run, as asked on the command line.
#[derive(Resource, Clone, Copy, Default)]
pub(crate) struct Dev(pub(crate) bool);

/// What the hotkeys name toggling the game's `DevMode` setting, which
/// [`Dev`] stands in for: script-commands#devmode-locked.
pub(crate) const TOGGLE_DEV_MODE: &str = "ToggleUVar DevMode";

/// What's logged when the game's `DevMode` setting is asked to change,
/// which stays off, `--dev` standing in for it:
/// script-commands#devmode-locked.
const DEV_MODE_OFF: &str = "DevMode = false";

/// Says the `DevMode` setting stays off when asked to toggle it, as the
/// retail games do.
fn toggle_dev_mode(mut intents: MessageReader<intent::Intent>) {
    if intent::asked(&mut intents, TOGGLE_DEV_MODE) {
        info!("{DEV_MODE_OFF}");
    }
}

/// What matches' chances are drawn from, as asked on the command line.
#[derive(Resource, Clone, Copy)]
struct Seed(Option<u64>);

impl Seed {
    /// The one asked for, else one no match has had.
    fn get(self) -> u64 {
        self.0.unwrap_or_else(tghost::fresh_seed)
    }
}

/// The faction that leads each side, by player id, none for sides without a
/// nation; the sides the person here plays, with what they go by; and
/// whether it's a campaign mission, whose sides keep the map's names.
#[derive(Resource, Default)]
struct Leaders(
    HashMap<u32, tgdata::Faction>,
    Option<(Vec<u32>, String)>,
    bool,
);

impl Leaders {
    /// The banner, by id, the faction leading `player`'s side flies.
    fn banner(&self, player: u32) -> Option<&tgdata::Id> {
        self.0.get(&player)?.banner.as_ref()
    }

    /// What a side is called, as its things' owner and in lines: a
    /// person's side, or one a computer player took over from a person,
    /// by the name `sides` has for it, or the person here's by theirs
    /// until the match gives it, the computer's after the computer player
    /// of its faction, such as `Kesselring AI`, and the rest by the name
    /// the map gives them. In a campaign mission every side goes by the
    /// map's name.
    fn owner(&self, player: &tgmap::Player, sides: &tgsim::Sides, map: &tgdata::Strings) -> String {
        let by_map = || {
            map.get(&player.name)
                .cloned()
                .unwrap_or_else(|| player.name.clone())
        };
        if self.2 {
            return by_map();
        }
        let named = sides.names.get(&player.id);
        if let Some(name) = named.or_else(|| sides.computers.get(&player.id)) {
            return name.clone();
        }
        if let Some((_, name)) = (self.1.as_ref()).filter(|(own, _)| own.contains(&player.id)) {
            return name.clone();
        }
        let faction = self.0.get(&player.id);
        if let Some(name) = faction.and_then(|g| g.computer_name.clone()) {
            return name;
        }
        by_map()
    }
}

/// The player orders come from; none where the map has nobody to play.
#[derive(Resource)]
struct Local(Option<u32>);

/// What raising organizations and commissioning things takes, read from the
/// game's data as the match starts.
#[derive(Resource)]
struct Raising(Recruits);

/// What the cursor is over.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Focus {
    #[default]
    Nothing,
    Organization(usize),
    Building(usize),
    /// A flare, by its id.
    Flare(u32),
}

impl Focus {
    /// The organization or building focused, if it's either.
    fn piece(self) -> Option<tgsim::Piece> {
        match self {
            Focus::Nothing | Focus::Flare(_) => None,
            Focus::Organization(r) => Some(tgsim::Piece::Organization(r)),
            Focus::Building(b) => Some(tgsim::Piece::Building(b)),
        }
    }

    fn thing(self) -> Option<selection::Thing> {
        match self {
            Focus::Nothing => None,
            Focus::Organization(r) => Some(selection::Thing::Organization(r)),
            Focus::Building(b) => Some(selection::Thing::Building(b)),
            Focus::Flare(id) => Some(selection::Thing::Flare(id)),
        }
    }
}

/// Seconds of a match to play before its capture.
#[derive(Resource)]
struct ShotAfter(f64);

/// When the match started.
#[derive(Resource)]
struct MatchStarted(f64);

fn note_start(mut commands: Commands, time: Res<Time>) {
    commands.insert_resource(MatchStarted(time.elapsed_secs_f64()));
}

fn shot_due(after: Res<ShotAfter>, started: Option<Res<MatchStarted>>, time: Res<Time>) -> bool {
    started.is_some_and(|s| time.elapsed_secs_f64() - s.0 >= after.0)
}

/// The folders of this project's own data for the game tagged `tag`, in the
/// order they're looked in after the game's: `<tag>` where there's one,
/// then `common`, both in the first folder named `data` at or above the
/// program's that has `common`, as an install of the program or the
/// checkout it was built in does.
fn own_data(tag: &str) -> Result<Vec<PathBuf>, String> {
    const COMMON: &str = "common";
    let program = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("can't find where the program is: {e}"))?;
    let root = (program.ancestors().skip(1))
        .map(|dir| dir.join("data"))
        .find(|data| data.join(COMMON).is_dir())
        .ok_or_else(|| format!("no data/{COMMON} beside {} or above it", program.display()))?;
    let own = root.join(tag);
    let own = own.is_dir().then_some(own);
    Ok(own.into_iter().chain([root.join(COMMON)]).collect())
}

/// The name and random map of the setup `asked` for, at `size` metres or
/// the setup's first size, its settings as the Random Map dialog first
/// offers them, those it doesn't offer drawn from `seed`.
fn random_map(
    game: &GameData,
    asked: &str,
    size: Option<f32>,
    seed: Option<u64>,
) -> Result<(String, tgmap::RandomMap), String> {
    let setups = game.random_map_setups();
    let setup = (setups.iter()).find(|s| s.id == asked).ok_or_else(|| {
        let ids: Vec<&str> = setups
            .iter()
            .filter(|s| s.listed)
            .map(|s| s.id.as_str())
            .collect();
        format!("no random map type {asked:?}; there's {}", ids.join(", "))
    })?;
    let mut numbers = tgmap::generator::Numbers::seeded(Seed(seed).get() as u32);
    let mut random = tgmap::RandomMap::first(setup, || numbers.fraction());
    if let Some(size) = size {
        let sized = setup.sizes.iter().find(|s| s.width == size);
        let sizes: Vec<String> = setup.sizes.iter().map(|s| s.width.to_string()).collect();
        let sized = sized
            .ok_or_else(|| format!("{asked} comes in sizes {}, not {size}", sizes.join(", ")))?;
        random.size = [sized.width, sized.height];
    }
    Ok((setup.name.clone(), random))
}

/// Plays the game `program` is of, as its command line asks.
pub fn run(program: Program) -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--mcp-tools") {
        let tools = serde_json::to_string(&drive::tools()).expect("tools serialize");
        println!("{tools}");
        return ExitCode::SUCCESS;
    }
    let Some(Options {
        side,
        mcp: mcp_asked,
        mcp_log,
        screenshot,
        shot_after,
        headless,
        dev,
        saved,
        fog,
        seed,
        log,
        perf,
        quit_at_end,
        join: joining,
        name,
        random,
        load: saved_game,
        settings,
    }) = cli::parse(&mut args)
    else {
        eprintln!("{}", usage(&program));
        return ExitCode::from(2);
    };
    let log = match tgrender::log::plugin(log.as_deref()) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{}: {e}", program.name);
            return ExitCode::from(2);
        }
    };
    let mut remote = None;
    if let Some(asked) = mcp_asked {
        let (taking, client) = drive::Remote::new();
        remote = Some(taking);
        let game = match drive::Game::new(program.name, client, mcp_log) {
            Ok(game) => game,
            Err(e) => {
                eprintln!("{}: {e}", program.name);
                return ExitCode::from(2);
            }
        };
        let served = match asked {
            cli::Mcp::Stdio => {
                drive::serve_stdio(Arc::new(drive::Scripts(game)));
                Ok(())
            }
            cli::Mcp::Http(port) => {
                let scripts = Arc::new(drive::Scripts(game.clone()));
                let playtester = Arc::new(drive::Playtester(game));
                drive::serve_http(port, vec![("/mcp", scripts), ("/playtest", playtester)])
                    .map(|_| ())
            }
        };
        if let Err(e) = served {
            eprintln!("{}: {e}", program.name);
            return ExitCode::FAILURE;
        }
    }
    let perf = match perf.as_deref().map(perf::Recording::create).transpose() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}: {e}", program.name);
            return ExitCode::FAILURE;
        }
    };
    let once = screenshot.is_some();
    let windowless = once || headless;
    let (dir, map) = match args.as_slice() {
        [dir] => (dir, None),
        [dir, map] if joining.is_none() && random.is_none() && saved_game.is_none() => {
            (dir, Some(map))
        }
        _ => {
            eprintln!("{}", usage(&program));
            return ExitCode::from(2);
        }
    };
    let opened = GameData::open(&PathBuf::from(dir)).and_then(|mut game| {
        own_game(&game, program.tag).map_err(|e| format!("{dir}: {e}"))?;
        game.give_user_settings(&settings);
        for depot in own_data(program.tag)? {
            game.add_depot(&depot)?;
        }
        let faces = ui::Faces::read(&game)?;
        if let Some((setup, size)) = &random {
            let (name, random) = random_map(&game, setup, *size, seed)?;
            return Ok((game, Some(name), Some(random), faces, None));
        }
        if let Some(path) = &saved_game {
            let brief = tgmap::Brief::load_saved(&game, path)?;
            let name = path.display().to_string();
            return Ok((game, Some(name), None, faces, Some(brief)));
        }
        let Some(map) = map else {
            return Ok((game, None, None, faces, None));
        };
        let name = game
            .find_map(map)
            .ok_or_else(|| format!("no map named {map:?}; run without one to pick from a menu"))?;
        // Only for its title: a map whose brief won't read still plays.
        let brief = tgmap::Brief::load(&game, &name).ok();
        Ok((game, Some(name), None, faces, brief))
    });
    let (game, map, random, faces, brief) = match opened {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{}: {e}", program.name);
            return ExitCode::FAILURE;
        }
    };
    // What's kept is the player's own, which a run for testing, without a
    // window or driven, neither takes nor changes: unless
    // given somewhere else to keep it, it keeps things in a folder of its
    // own for the run, so saving and loading still work.
    let testing = windowless || remote.is_some();
    let scratch = (saved.is_none() && testing).then(|| saved::Scratch::new(program.name));
    let options: Option<std::path::PathBuf> = match (saved, &scratch) {
        (Some(path), _) => Some(path.into()),
        (None, Some(scratch)) => Some(scratch.options()),
        (None, None) => saved::default_path(program.name),
    };
    let saved = options
        .clone()
        .map_or_else(saved::Saved::none, saved::Saved::read);
    let ui_scale = saved.ui_scale().unwrap_or(1.0);
    // Without a window, the resolution chosen sizes the picture instead.
    let screenshot = windowless.then(|| ShotPlugin {
        path: screenshot.map(Into::into),
        size: saved.resolution().map_or(shot::SIZE, UVec2::from),
    });
    // Before there's a window, so that a host that isn't there or won't
    // let the game in is said where the game was asked for.
    let set = NicknameSet(name.is_some() || saved.nickname().is_some());
    let name = name
        .or_else(|| saved.nickname())
        .unwrap_or_else(|| tghost::default_name(&game.strings()));
    let joining = joining.map(|(at, players)| join(at, players, name.clone(), game.install()));
    let joined = match joining.transpose() {
        Ok(j) => j.map(|(link, welcome, at, reachable)| ((link, welcome, at), reachable)),
        Err(e) => {
            eprintln!("{}: {e}", program.name);
            return ExitCode::FAILURE;
        }
    };

    let modern = game.modern_interface();
    let look = Look::new(&program, &modern);
    let mut app = App::new();
    let mut window = shot::window(look.title.clone(), screenshot.is_some());
    // Its size, and whether it fills the screen, are chosen in the options.
    if let Some(window) = &mut window.primary_window {
        window.resizable = false;
        window.enabled_buttons.maximize = false;
        saved.shape(window);
    }
    let plugins = DefaultPlugins.set(window).set(log);
    match windowless {
        // Muted, it has no use for the machine's audio device, only for
        // somewhere its systems can keep the audio they'd read.
        true => app
            .add_plugins(plugins.disable::<bevy::audio::AudioPlugin>())
            .init_asset::<AudioSource>(),
        false => app.add_plugins(plugins),
    };
    if let Some(s) = screenshot {
        app.add_plugins(s);
        let frame = std::time::Duration::from_secs_f64(1.0 / 60.0);
        // A match hosted elsewhere is played at its host's pace, which
        // only frames that take the time they stand for keep to.
        match once && joined.is_none() {
            // Every frame takes the same time, so a shot some way into a
            // match catches the same moment however fast the machine draws.
            true => _ = app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(frame)),
            // Nothing else holds a run without a window to the speed one is
            // drawn at, and so the match to the speed it's played at. A
            // request cuts the wait short, as the match's time keeps to the
            // clock whatever the frames take, so a script driving it isn't
            // held a frame for each request.
            false => {
                _ = app.add_systems(
                    Last,
                    move |mut drawn: bevy::ecs::system::Local<Option<Instant>>,
                          remote: Option<Res<drive::Remote>>,
                          driver: Option<Res<drive::Driver>>| {
                        let left = drawn.and_then(|at| frame.checked_sub(at.elapsed()));
                        let left = left.unwrap_or_default();
                        match remote {
                            _ if driver.is_some_and(|d| d.busy()) => {}
                            Some(remote) => remote.wait(left),
                            None => std::thread::sleep(left),
                        }
                        *drawn = Some(Instant::now());
                    },
                )
            }
        }
        app.configure_sets(
            Update,
            shot::Capture.run_if(drive::idle).run_if(backdrop::settled),
        );
        // Of the match, not the loading screen before it.
        if once && (map.is_some() || joined.is_some()) {
            app.insert_resource(ShotAfter(shot_after))
                .add_systems(OnEnter(Screen::Match), note_start)
                .configure_sets(
                    Update,
                    shot::Capture
                        .run_if(in_state(Screen::Match))
                        .run_if(displays::loaded)
                        .run_if(shot_due),
                );
        }
    }
    app.insert_resource(UiScaleSetting(ui_scale))
        .insert_resource(ui::Theme::of(&modern))
        .insert_resource(look)
        .insert_resource(Side(side))
        .insert_resource(Nickname(name))
        .insert_resource(set)
        .insert_resource(Seed(seed))
        .insert_resource(Dev(dev))
        .insert_resource(cheats::Cheats {
            words: program.cheats,
            allowed: game.allow_cheats(),
        });
    plays(&mut app);
    if let Some(remote) = remote {
        app.insert_resource(remote).add_plugins(drive::DrivePlugin);
    }
    if let Some(perf) = perf {
        app.insert_resource(perf);
    }
    if quit_at_end {
        app.add_plugins(outcome::QuitAtEnd);
    }
    let strings = game.strings();
    let subtitles_given = (settings.iter())
        .any(|(n, _)| n.eq_ignore_ascii_case(subtitles::SETTING))
        .then(|| game.interface_vars().flag(subtitles::SETTING, true));
    // Nobody is at a run without a window to hear it.
    let volumes = sound::Volumes::from(game.volumes()).muted(windowless);
    let notifications = messages::Notification::all(game.notification_switches());
    app.insert_resource(lobby::Nations(game.nations()))
        .insert_resource(lobby::Handicaps::new(game.handicaps()))
        .insert_resource(lobby::Sais(game.sais()))
        .insert_resource(lobby::Leaving::of(&strings))
        .insert_resource(lobby::TeamLabels::of(&strings))
        .insert_resource(confirm::Words::of(&strings))
        .insert_resource(confirm::Keys::of(&game.hotkeys(None)))
        .insert_resource(outcome::Words::of(&strings))
        .insert_resource(connection::Words::of(&strings))
        .insert_resource(pause::Words::of(&strings))
        .insert_resource(chat::Words::of(&strings))
        .insert_resource(lan::Words::of(&strings))
        .insert_resource(naming::Words::of(&strings))
        .insert_resource(staging::Words::of(&strings))
        .insert_resource(random_map::Words::of(&strings))
        .insert_resource(StageWords::of(&strings))
        .insert_resource(messages::LogSettings::of(
            &game.interface_vars(),
            &notifications,
        ))
        .insert_resource(options::Options::new(&game, notifications))
        .insert_resource(times::Elapsed(game.shows_elapsed_game_time()))
        .insert_resource(effects::ObjectNames(game.shows_object_names()))
        .insert_resource(effects::DamageNumbers(game.shows_damage()))
        .insert_resource(ui::Tooltips(game.shows_tooltips()))
        .insert_resource(scrolling::CameraRotation(game.turns_camera()))
        .insert_resource(scrolling::ScrollSpeed(game.camera_scroll().top))
        .insert_resource(scrolling::CameraZoom(game.camera_zoom()))
        .insert_resource(confirm::Confirming(game.confirms_commands()))
        .insert_resource(sound::Sounds::new(&game, &ui::CLICKS))
        .insert_resource(music::Music::new(&game))
        .insert_resource(volumes)
        .insert_resource(campaigns::Campaigns::of(&game))
        .insert_resource(Data(Arc::new(game)))
        .insert_resource(faces);
    saved.apply(app.world_mut());
    // One given on the command line stands over the options kept.
    if let Some(on) = subtitles_given {
        app.insert_resource(subtitles::Subtitles(Some(on)));
    }
    // Beside where the options belong, whether or not they could be read.
    let progress = {
        let campaigns = app.world().resource::<campaigns::Campaigns>();
        let levels = campaigns.difficulties.iter().map(|(id, _)| id.clone());
        let folder = campaigns.folder.as_ref().map(|f| f.folder.as_str());
        let levels = levels.collect();
        campaigns::Progress::beside(options.as_deref(), folder, levels, &campaigns.default)
    };
    app.insert_resource(progress)
        .insert_resource(saved)
        .insert_resource(saves::game_menu::UserFolder(
            (options.as_deref().and_then(std::path::Path::parent)).map(Into::into),
        ));
    let (joined, reachable) = joined.unzip();
    if let Some(reachable) = reachable {
        app.insert_resource(reachable);
    }
    let setup = match &joined {
        Some((_, welcome, _)) => Some(welcome.setup.clone()),
        None => map.map(|name| tghost::Setup {
            map: name,
            random,
            saved: saved_game,
            seed: Seed(seed).get(),
            rules: (fog.map(|f| (tgdata::Id::from(tgdata::FOG_OF_WAR), f.id().to_string())))
                .into_iter()
                .collect(),
            ..Default::default()
        }),
    };
    match setup {
        Some(setup) => {
            app.insert_resource(Pending {
                title: match &brief {
                    Some(brief) => brief.name.clone(),
                    None => tgdata::map_title(&setup.map).to_string(),
                },
                description: (brief.map(|b| b.description)).unwrap_or_default(),
                pictures: None,
                person: None,
                from_menu: false,
                mission: false,
                back: None,
                setup,
                joined,
            })
            .insert_state(Screen::Loading);
        }
        None => {
            app.insert_state(Screen::MainMenu);
        }
    }
    hud::add_states(&mut app);
    match app.run() {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(code) => ExitCode::from(code.get()),
    }
}

/// Adds what plays the game, menus to match: this crate's plugins and
/// systems, but not the engine's own plugins, the game's data, what the
/// command line chooses or the screens' states.
fn plays(app: &mut App) {
    let render = MapRenderPlugin {
        edge: Edge::Fade,
        pickable: false,
    };
    app.add_plugins(render)
        .add_plugins(cheats::CheatsPlugin)
        .add_plugins(watch::WatchPlugin)
        .add_plugins(sound::SoundPlugin)
        .add_plugins(special_ops::SpecialOpsPlugin)
        .add_plugins(hud::HudPlugin)
        .add_plugins(music::MusicPlugin)
        .add_plugins(effects::EffectsPlugin)
        .add_plugins(curtains::CurtainsPlugin)
        .add_plugins(speech::SpeechPlugin)
        .add_plugins(subtitles::SubtitlesPlugin)
        .add_plugins(weather::WeatherPlugin)
        .add_plugins(banner::BannerPlugin)
        .init_resource::<hud::Hud>()
        // The menu's backdrop has a camera too, which stays put.
        .configure_sets(
            Update,
            camera::Controls
                .run_if(in_state(Screen::Match))
                .run_if(takes_input),
        )
        .insert_resource(Time::<Fixed>::from_seconds(TICK.into()))
        .add_message::<intent::Intent>()
        .add_observer(intent::send)
        .add_observer(formations::on_press)
        .add_observer(formations::on_activate)
        .add_observer(actions::hold_card_button)
        .add_observer(actions::press_card_button)
        .add_observer(control_groups::press)
        .add_message::<messages::Refused>()
        .add_message::<messages::Failed>()
        .init_per_match::<Selection>()
        .init_resource::<control_groups::ControlGroups>()
        .init_resource::<control_groups::Strip>()
        .add_systems(OnEnter(Screen::Match), control_groups::open_strip)
        .add_systems(
            Update,
            (control_groups::picture, control_groups::tips)
                .chain()
                .run_if(in_state(Screen::Match)),
        )
        .init_per_match::<Focus>()
        .init_per_match::<pointing::Boxed>()
        .init_per_match::<ghost::Ghost>()
        .init_per_match::<placing::Anchor>()
        .init_per_match::<facing::Dragging>()
        .init_per_match::<ghost::Landing>()
        .init_per_match::<deliveries::Flights>()
        .init_per_match::<flares::Flares>()
        .init_resource::<supply::Border>()
        .init_resource::<idle::Shown>()
        .init_resource::<clock::PauseState>()
        .init_resource::<supply::Outline>()
        .init_per_match::<actions::Page>()
        .init_per_match::<actions::AimedFor>()
        .init_per_match::<formations::Formations>()
        .add_plugins((
            ui::UiPlugin,
            confirm::ConfirmPlugin,
            menu::MenuPlugin,
            backdrop::BackdropPlugin,
            options::OptionsPlugin,
            lobby::LobbyPlugin,
            scenario::ScenarioPlugin,
            pause::PausePlugin,
            paused::PausedPlugin,
            displays::DisplaysPlugin,
            technologies::TechnologyPlugin,
            objectives::ObjectivesPlugin,
            outcome::OutcomePlugin,
            connection::ConnectionPlugin,
            chat::ChatPlugin,
        ))
        .add_plugins((
            random_map::RandomMapPlugin,
            fields::FieldsPlugin,
            lan::LanPlugin,
            staging::StagingPlugin,
            leaving::LeavingPlugin,
            returning::ReturningPlugin,
            times::TimesPlugin,
            politics::PoliticsPlugin,
            campaigns::CampaignsPlugin,
            world_war::WorldWarPlugin,
            heard::HeardPlugin,
            video::VideoPlugin,
        ))
        .add_systems(
            OnEnter(Screen::Loading),
            (leaving::note_kept, (open_screen, messages::start)).chain(),
        )
        .add_systems(Update, load.run_if(in_state(Screen::Loading)))
        .add_systems(
            OnEnter(Screen::Match),
            (
                setup,
                title_window,
                fog::setup,
                setup_overlays,
                keys::load,
                banners::setup_banners,
                (
                    minimap::setup,
                    button_flashes::setup,
                    actions::setup,
                    object_display::setup,
                    resource_bar::setup,
                    supply::setup,
                ),
                messages::spawn,
                waypoints::load,
                ready,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (
                keys::load.run_if(resource_changed::<options::Options>),
                keys::mark.run_if(resource_exists_and_changed::<keys::Bindings>),
            )
                .chain()
                .run_if(in_state(Screen::Match)),
        )
        .add_plugins((HoldFirstTick, LateTicks, InTouch, perf::Perf))
        .configure_sets(Update, Telling.after(carry_out).before(messages::show))
        .add_systems(Update, messages::keep_to.before(messages::tell))
        .add_systems(
            FixedUpdate,
            step.in_set(Ticks).run_if(in_state(Screen::Match)),
        )
        .add_systems(
            Update,
            (
                (
                    fog::look,
                    (fog::shade_ground, fog::hide_scenery),
                    // So new models' clocks are set before they first play.
                    spawn_views.before(tgrender::models::pace),
                    (show_units, show_trailers, show_buildings, show_packing)
                        .before(tgrender::Animate),
                    show_wrecks,
                    deliveries::show,
                    flares::show,
                    fog::hide_buildings,
                    views::follow_owners,
                    tgrender::models::recolour::<Drawn>,
                )
                    .chain(),
                keep_selection,
                clear_scenery,
                sunlight::follow,
                selection_sounds,
                (marks::flash, show_focus, show_model_marks).chain(),
                supply::show_border,
                idle::refresh,
                (
                    clock::follow.run_if(resource_exists::<Orders>),
                    clock::disable_buttons,
                )
                    .chain(),
                (
                    show_health,
                    banners::add_banners,
                    banners::badge_banners,
                    banners::add_hq_banners,
                    (banners::show_banners, banners::show_hq_banners),
                    target_map,
                )
                    .chain()
                    .after(camera::Controls)
                    .after(scripted_camera::follow),
                scripted_camera::follow.after(camera::Controls),
            )
                .run_if(in_state(Screen::Match)),
        )
        .add_systems(
            Update,
            (
                minimap::steer
                    .before(camera::Controls)
                    .before(actions::aim)
                    .run_if(takes_input),
                minimap::update.after(camera::Controls).after(fog::look),
                scrolling::edges.before(camera::Controls),
                scrolling::turning.before(camera::Controls),
                scrolling::scroll_speed.before(camera::Controls),
                scrolling::zooming.before(camera::Controls),
                scrolling::grab.before(camera::Controls),
                scrolling::pause.run_if(not(takes_input)),
                (
                    actions::act.after(keys::send).before(carry_out),
                    actions::back_out,
                    actions::fill_slots,
                    actions::name_slots,
                    button_flashes::follow,
                    actions::sound_slots,
                    actions::hover,
                    actions::tell,
                )
                    .chain(),
                (actions::let_go_card_buttons, actions::show_card_buttons)
                    .after(object_display::Refresh),
                (
                    object_display::choose,
                    (
                        (
                            object_display::fill_bars,
                            object_display::tell,
                            object_display::defend,
                            object_display::arm,
                            object_display::state,
                        )
                            .in_set(object_display::Refresh),
                        object_display::portray,
                        object_display::hide_remembered,
                    ),
                )
                    .chain(),
                (
                    formations::let_go,
                    formations::light,
                    formations::press.after(keys::send).before(carry_out),
                    formations::show,
                    formations::name,
                )
                    .chain(),
                resource_bar::show.after(actions::hover),
                (messages::tell, messages::refuse, messages::show).chain(),
                messages::list.after(messages::tell).after(displays::Keys),
                chat::keys
                    .after(keys::send)
                    .run_if(takes_input)
                    .run_if(connection::closed)
                    .run_if(resource_exists::<Orders>)
                    .before(carry_out),
                (ghost::show, ghost::land, ghost::redden).chain(),
                waypoints::cursor,
                waypoints::mark.after(carry_out),
                waypoints::rally,
            )
                .run_if(in_state(Screen::Match)),
        )
        .add_systems(
            Update,
            (
                (
                    focus,
                    (
                        select,
                        actions::right_click
                            .run_if(minimap::pointer_away)
                            .run_if(ui::pointer_away),
                    )
                        .run_if(not(actions::aiming))
                        .run_if(not(special_ops::armed)),
                    actions::aim.run_if(ui::pointer_away),
                    facing::let_go,
                    placing::place.run_if(ui::pointer_away),
                    special_ops::give,
                )
                    .chain(),
                control_groups::recall.after(keys::send),
                control_groups::toggle_strip,
                choose_formation.run_if(keys_free),
            )
                .run_if(in_state(Screen::Match))
                .run_if(takes_input)
                .before(carry_out),
        )
        .add_systems(
            Update,
            (
                keys::send
                    .run_if(keys_free)
                    .run_if(keys_heard)
                    .run_if(curtains::input_free),
                (
                    special_ops::act,
                    idle::cycle,
                    messages::cycle,
                    supply::toggle_border,
                    toggle_dev_mode,
                    fog::cheat,
                    clock::keys,
                )
                    .after(keys::send),
            )
                .run_if(in_state(Screen::Match))
                .run_if(resource_exists::<Orders>)
                // What they work on is all there once the match has loaded.
                .run_if(displays::loaded)
                .before(carry_out),
        )
        .add_systems(
            Update,
            pointing::unbox
                .run_if(in_state(Screen::Match))
                .before(select),
        )
        .add_systems(
            Update,
            // After the step, which may start the scene, and before
            // anything draws what's focused.
            pointing::unfocus
                .run_if(in_state(Screen::Match))
                .run_if(not(curtains::input_free))
                .after(carry_out)
                .before(marks::flash)
                .before(banners::show_banners)
                .before(banners::show_hq_banners),
        )
        .add_systems(
            Update,
            (carry_out, stop_awaiting, keep_time)
                .chain()
                .after(drive::run)
                .run_if(in_state(Screen::Match)),
        )
        // So that a pause asked for by a key holds the match from this
        // frame, not the next.
        .configure_sets(Update, (pause::Toggle, displays::Keys).before(carry_out))
        .init_resource::<ui::Gem>()
        .add_systems(
            Startup,
            (ui::load_gem, connection::load, ui::ImageCache::setup),
        )
        .add_systems(
            OnExit(Screen::Match),
            (ui::ImageCache::forget, |mut commands: Commands| {
                commands.remove_resource::<tgrender::screen::Blocks>()
            }),
        )
        .add_plugins((saved::SavedPlugin, saves::SavesPlugin))
        // Before what's placed over the map in Update, once the screen and
        // the interface have changed, and again once a menu has opened or
        // closed, so the scale changes with them rather than a frame late.
        .add_systems(
            bevy::state::state::StateTransition,
            fit_ui.after(bevy::state::state::StateTransitionSystems::EnterSchedules),
        )
        .add_systems(
            PostUpdate,
            fit_ui
                .before(hud::original::fit_view)
                .before(bevy::ui::UiSystems::Prepare),
        )
        .add_systems(Last, orders::leave_on_exit);
}

/// Whether neither the pause menu nor the loading screen is up, so the
/// match takes the keyboard and mouse. The chat bar takes only
/// the keyboard, so what reads keys checks it as well.
fn takes_input(
    menu: Res<pause::PauseMenu>,
    displays: Res<displays::Displays>,
    loading: Query<(), With<LoadingScreen>>,
    sim: Option<Res<Sim>>,
    fixed: Res<Time<Fixed>>,
) -> bool {
    keys_heard(menu)
        && displays::closed(Some(displays))
        && loading.is_empty()
        && curtains::input_free(sim, fixed)
}

/// Whether keys reach the match's hotkeys: the pause menu isn't up. Which
/// of them are heard is [`keys::send`]'s to say.
pub(crate) fn keys_heard(menu: Res<pause::PauseMenu>) -> bool {
    pause::closed(menu)
}

/// Whether the match has the keyboard: neither the chat bar, the
/// connection dialog nor a field to type in, such as the amount Give
/// Resources asks for, has it.
pub fn keys_free(
    chat: Option<Res<chat::Chat>>,
    dialog: Option<Res<connection::Dialog>>,
    typing: Typing,
) -> bool {
    chat::closed(chat) && dialog.is_none_or(connection::closed) && !typing.is_typing()
}

/// Whether Escape is the game menu's: as [`keys_free`], but the chat bar can
/// be open so long as it has lost the keyboard.
pub(crate) fn escape_free(
    chat: Option<Res<chat::Chat>>,
    dialog: Option<Res<connection::Dialog>>,
    typing: Typing,
) -> bool {
    chat.is_none_or(|c| !c.holds_escape())
        && dialog.is_none_or(connection::closed)
        && !typing.is_typing()
}

/// Whether a field to type in has the keyboard.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Typing<'w, 's> {
    focused: Option<Res<'w, fields::Focused>>,
    fields: Query<'w, 's, (), With<fields::Field>>,
}

impl Typing<'_, '_> {
    fn is_typing(&self) -> bool {
        let focused = self.focused.as_ref().and_then(|f| f.0);
        focused.is_some_and(|f| self.fields.contains(f))
    }
}

/// Names the match's map in the window's title.
fn title_window(
    loaded: Res<Loaded>,
    look: Res<Look>,
    mut window: Option<Single<&mut Window, With<PrimaryWindow>>>,
) {
    if let Some(window) = &mut window {
        window.title = format!("{} - {}", loaded.map.title, look.title);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_system_can_start() {
        // The engine's plugins as a run draws them, but with no window,
        // sound or graphics card.
        let render = bevy::render::RenderPlugin {
            render_creation: bevy::render::settings::WgpuSettings {
                backends: None,
                ..default()
            }
            .into(),
            ..default()
        };
        let window = WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            ..default()
        };
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(render)
                .set(window)
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::audio::AudioPlugin>(),
        )
        .init_asset::<AudioSource>();
        plays(&mut app);
        app.add_plugins(drive::DrivePlugin);
        // Each system panics as it starts if what it asks of the world
        // clashes, as two queries both reaching one component mutably do.
        let world = app.world_mut();
        let labels: Vec<_> = (world.resource::<Schedules>().iter())
            .map(|(_, schedule)| schedule.label())
            .collect();
        for label in labels {
            let started = world.schedule_scope(label, |world, schedule| schedule.initialize(world));
            if let Err(e) = started {
                panic!("{label:?}: {e}");
            }
        }
    }

    /// A side a person may play, on no team.
    pub(crate) fn player(id: u32) -> tgmap::Player {
        tgmap::Player {
            id,
            name: format!("kingdom_{id}"),
            color: "blue".into(),
            rgb: [1.0; 3],
            team: None,
            independent: false,
            playable: true,
            required: false,
            ai_profile: None,
            default_defeat: true,
            outcome: Default::default(),
            won_by_cities: false,
            resigned: false,
            nation: None,
            faction: None,
            relations: Vec::new(),
            team_relations: Vec::new(),
            stockpile: 0.0,
            default_stockpile: false,
            stockpile_bonus: 0.0,
            technologies: Vec::new(),
            handicap: None,
            barred: Vec::new(),
        }
    }

    #[test]
    fn sides_are_called_by_their_person_their_computer_player_or_the_map() {
        let faction = |id: &str, computer: Option<&str>| tgdata::Faction {
            id: id.into(),
            name: format!("General {id}"),
            short_name: id.into(),
            operations: Vec::new(),
            experience_max: None,
            public: true,
            portrait: None,
            computer_name: computer.map(Into::into),
            banner: None,
        };
        let mut leaders = Leaders(
            HashMap::from([
                (1, faction("patton", Some("Patton AI"))),
                (2, faction("rommel", Some("Rommel AI"))),
                // No computer player plays as this one.
                (3, faction("patton_tutorial", None)),
            ]),
            None,
            false,
        );
        let map: tgdata::Strings = [("kingdom_4".into(), "Civilian (Aggressive)".into())]
            .into_iter()
            .collect();
        let sides = tgsim::Sides {
            names: [(1, "Bob".to_string())].into(),
            ..Default::default()
        };
        // A person's side goes by their name.
        assert_eq!(leaders.owner(&player(1), &sides, &map), "Bob");
        // Never the faction's own name.
        assert_eq!(leaders.owner(&player(2), &sides, &map), "Rommel AI");
        // Without a computer player's name, a side goes by the map's name
        // for it, if any.
        assert_eq!(leaders.owner(&player(3), &sides, &map), "kingdom_3");
        assert_eq!(
            leaders.owner(&player(4), &sides, &map),
            "Civilian (Aggressive)"
        );
        // The person here's sides go by their name until the match names
        // them, and then by the match's.
        leaders.1 = Some((vec![1, 2], "Ann".into()));
        assert_eq!(leaders.owner(&player(2), &sides, &map), "Ann");
        assert_eq!(leaders.owner(&player(1), &sides, &map), "Bob");
        // A campaign mission's sides keep the map's names.
        leaders.2 = true;
        assert_eq!(leaders.owner(&player(1), &sides, &map), "kingdom_1");
        assert_eq!(
            leaders.owner(&player(4), &sides, &map),
            "Civilian (Aggressive)"
        );
    }
}
