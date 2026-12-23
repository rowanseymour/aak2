//! Loading a match: reading its map and setting up the sim while the
//! loading screen shows how far it's got, joining a host elsewhere, and
//! waiting for everyone to be ready.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::prelude::*;
use tgdata::GameData;
use tghost::protocol::Welcome;
use tgmap::Recruits;
use tgsim::World;

use crate::orders::Orders;
use crate::{
    Data, Leaders, Loaded, Local, Nickname, Raising, Screen, Side, Sim, control_groups, effects,
    lan, lobby, orders, sunlight, ui,
};

/// The map to play, which [`load`] sets up off the main thread.
#[derive(Resource)]
pub(crate) struct Pending {
    pub(crate) setup: tghost::Setup,
    /// What the loading screen calls it.
    pub(crate) title: String,
    /// What the loading screen says of it.
    pub(crate) description: String,
    /// The pictures side by side behind the loading screen, by archive path.
    pub(crate) pictures: Option<[String; 2]>,
    /// The player the person plays, or none to watch, when launched from
    /// the lobby.
    pub(crate) person: Option<u32>,
    /// Whether it was launched from the lobby, which failing to load it goes
    /// back to and which waits for the person to continue once it's loaded,
    /// rather than given on the command line, which it exits or starts.
    pub(crate) from_menu: bool,
    /// Whether it's a campaign mission, played from the campaign screen.
    pub(crate) mission: bool,
    /// The screen a failed load goes back to; none to exit.
    pub(crate) back: Option<Screen>,
    /// The link to its host, what the host let the game in with, and
    /// where the host is, where the match is between machines.
    pub(crate) joined: Option<(orders::Line, Welcome, HostedAt)>,
}

/// Where the host of a match between machines is.
pub(crate) enum HostedAt {
    /// Elsewhere, at this address.
    Elsewhere(String),
    /// Here, in the game, to be given its copy of the match once it's set
    /// up.
    Here(Box<tghost::Host<orders::Line>>),
}

/// The loading screen, which stays over the match while it's set up.
#[derive(Component)]
pub(crate) struct LoadingScreen;

/// Where the loading screen puts its pictures.
#[derive(Component)]
struct LoadingPictures;

/// The space beside the loading screen's pictures, left (0) or right (1),
/// on a window wider than they are, which takes a dark shade of the
/// picture it's beside.
#[derive(Component)]
struct PictureFill(usize);

/// The height of the layout the loading screen's laid out in, and of the
/// bars above and below its pictures.
const SCREEN_HEIGHT: f32 = 768.0;
const BAR: f32 = 128.0;

/// What the loading screen says it's doing.
#[derive(Component)]
pub(crate) struct LoadingStatus;

/// How far loading a match has got, which the loading screen says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stage {
    Data,
    Objects,
    Resources,
    Finished,
    /// Set up, and waiting on the match's host to begin it.
    Waiting,
}

/// What the loading screen says for each [`Stage`], in the game's words.
#[derive(Resource)]
pub(crate) struct StageWords(pub(crate) [String; 5]);

impl StageWords {
    pub(crate) fn of(strings: &tgdata::Strings) -> Self {
        let said = ui::said(strings);
        StageWords([
            said("app_status_loading_data", "Loading Data"),
            said("app_status_loading_objects", "Loading Objects"),
            said("app_status_loading_resources", "Loading Resources"),
            said("app_status_finished", "Finished Loading"),
            said(
                "app_status_waiting_on_other_players",
                "Waiting on Other Players",
            ),
        ])
    }

    fn of_stage(&self, stage: Stage) -> &str {
        &self.0[stage as usize]
    }
}

/// A match set up behind the loading screen; whether it waits there for the
/// person to continue.
#[derive(Resource)]
pub(crate) struct Readying {
    wait: bool,
}

/// A loading screen left up over a match that's started, until its first
/// tick has been played. Its map's triggers first run then, and may change
/// how it looks from the start (its sun, say), so nothing before that is
/// shown. A host elsewhere may hold that tick until every copy is set up.
/// It also waits for the pipelines models are drawn with to compile, which
/// can hold up a frame.
#[derive(Component)]
pub(crate) struct AwaitingPlay;

/// Takes down a loading screen that's [`AwaitingPlay`] once the match's
/// first tick has been played and nothing is left warming, or its host has
/// gone.
pub(crate) fn stop_awaiting(
    mut commands: Commands,
    sim: Res<Sim>,
    orders: Res<Orders>,
    awaiting: Query<Entity, With<AwaitingPlay>>,
    warming: Query<(), With<tgrender::warm::Warming>>,
) {
    if (sim.0.steps > 0 && warming.is_empty()) || orders.gone() {
        awaiting.iter().for_each(|e| commands.entity(e).despawn());
    }
}

/// Where the loading screen puts its Continue button.
#[derive(Component)]
pub(crate) struct ContinueSlot;

/// A match being set up off the main thread, which would otherwise stop the
/// window responding. A thread of its own rather than a task pool's, which
/// would hold up quitting mid-load until it finished.
#[derive(Resource)]
pub(crate) struct Preparing {
    thread: std::thread::JoinHandle<Result<Prepared, String>>,
    /// Where the thread has got to.
    stage: Arc<Mutex<Stage>>,
    /// The pictures for the loading screen, once the thread knows them.
    pictures: Arc<Mutex<Option<[String; 2]>>>,
    /// What the loading screen last said.
    shown: Stage,
    from_menu: bool,
    back: Option<Screen>,
}

/// What [`prepare`] tells the loading screen as it goes.
pub(crate) struct Progress {
    stage: Arc<Mutex<Stage>>,
    pictures: Arc<Mutex<Option<[String; 2]>>>,
}

/// What [`prepare`] sets a match up with.
pub(crate) struct Prepared {
    loaded: Loaded,
    /// Those of a match hosted here; a match hosted elsewhere has had its
    /// own since it began loading.
    orders: Option<Orders>,
    sim: World,
    raising: Recruits,
    person: Option<u32>,
    leaders: Leaders,
    computers: lobby::Computers,
    /// What the computer players a host here runs play by.
    profiles: tghost::Profiles,
    effects: effects::Effects,
}

/// How long the host of a match is waited on to say whether the game is
/// let in.
const ANSWERED: Duration = Duration::from_secs(10);

/// Asks the host at `at` to let the game in to its match to give the
/// orders of `players`, for a person going by `name` on a machine with
/// `install`: the link to it, and what it let the game in with.
pub(crate) fn join(
    at: SocketAddr,
    players: Vec<u32>,
    name: String,
    install: tgdata::Install,
) -> Result<(orders::Line, Welcome, HostedAt, crate::handover::Reachable), String> {
    // From where it listens for the others, should the host go.
    let reachable = crate::handover::Reachable::listen()?;
    let mut link = reachable.dial_host(at).wait(ANSWERED)?;
    let welcome = tghost::enter(&mut link, players, name, install, ANSWERED)
        .map_err(|e| format!("{at}: not let in: {e:?}"))?;
    let at = HostedAt::Elsewhere(at.to_string());
    Ok((Box::new(link), welcome, at, reachable))
}

/// Whether `game` is the data of the game tagged `tag`.
pub(crate) fn own_game(game: &GameData, tag: &str) -> Result<(), String> {
    match game.tag() {
        _ if game.is_of(tag) => Ok(()),
        Some(t) => Err(format!("the data of {t}, not {tag}")),
        None => Err(format!("no game named in the data, not {tag}")),
    }
}

/// Loads a map and sets up the sim and recruits for a match on it, given
/// the players the game was let in to give the orders of and the name it
/// was let in by, where it's `joined` a match hosted elsewhere.
pub(crate) fn prepare(
    game: Arc<GameData>,
    pending: Pending,
    joined: Option<(Vec<u32>, String)>,
    side: Side,
    name: String,
    progress: &Progress,
) -> Result<Prepared, String> {
    let reached = |s| *progress.stage.lock().unwrap_or_else(|e| e.into_inner()) = s;
    let Pending {
        mut setup,
        mut person,
        from_menu,
        mission,
        pictures,
        ..
    } = pending;
    let elsewhere = joined.is_some();
    // A map played straight from the command line, with no lobby to say
    // who plays which side.
    if !from_menu && !elsewhere {
        let brief = match (&setup.random, &setup.saved) {
            (_, Some(path)) => tgmap::Brief::load_saved(&game, path),
            (Some(random), None) => tgmap::Brief::random(&game, &random.setup),
            (None, None) => tgmap::Brief::load(&game, &setup.map),
        };
        match brief {
            Ok(mut brief) => {
                if let Some(random) = &setup.random {
                    setup.open = few_sides(&game, random, &mut brief.players);
                }
                person = match (&setup.saved, side.0) {
                    (Some(_), None) => lobby::saved_person(&brief, &name),
                    _ => lobby::default_person(&brief.players, side),
                };
                setup.computers = lobby::computer_sides(&brief.players, person);
            }
            Err(e) => warn!("{e}: no computer players"),
        }
    }
    info!("seed {}", setup.seed);
    let tghost::Started {
        map,
        raising,
        world: sim,
        factions,
        computers,
        profiles,
    } = tghost::start(
        &game,
        &setup,
        |settled| {
            // A mission's own pictures are up already.
            if pictures.is_some() {
                return;
            }
            let playing = match &joined {
                Some((players, _)) => players.first().copied(),
                None => person,
            };
            // A side left to chance shows the loading screen's own, whatever
            // nation it's drawn.
            let nation = playing.and_then(|p| settled.get(&p));
            let pictures = (nation.and_then(|n| n.loading_pictures.clone()))
                .or_else(|| game.loading_pictures());
            *progress.pictures.lock().unwrap_or_else(|e| e.into_inner()) = pictures;
        },
        || reached(Stage::Objects),
    )?;
    let person = match (&joined, from_menu) {
        // Its host says who the game plays.
        (Some((players, _)), _) => players.first().copied(),
        (None, true) => person,
        // Where the brief couldn't say.
        (None, false) => person.or_else(|| lobby::default_person(&map.players, side)),
    };
    let own = match joined {
        Some(own) => own,
        None => (person.into_iter().collect(), name.clone()),
    };
    let leaders = Leaders(factions, Some(own), mission);
    // Side 0 is nobody's.
    if !from_menu && side.0.is_some_and(|n| n > 0) && person.is_none() {
        warn!("{}: no such side to play", map.title);
    }
    let effects = effects::Effects::new(&game, &map);
    // Built here, off the main thread, and kept for the interface to read
    // as the match starts.
    game.strings();
    game.listings();
    game.technologies();
    game.property_looks();
    Ok(Prepared {
        loaded: Loaded { game, map },
        // The host's copy, made here to keep it off the window's thread.
        // A host elsewhere is heard from while the match is set up.
        orders: (!elsewhere).then(|| {
            let mut orders = Orders::hosting(setup, sim.clone(), person, &name);
            orders.computers_from(profiles.clone());
            orders
        }),
        sim,
        raising,
        person,
        leaders,
        computers: lobby::Computers(computers),
        profiles,
        effects,
    })
}

/// Puts a [`prepare`]d match in place.
pub(crate) fn begin(world: &mut bevy::ecs::world::World, prepared: Prepared) {
    let Prepared {
        loaded,
        orders,
        sim,
        raising,
        person,
        leaders,
        computers,
        effects,
        profiles: _,
    } = prepared;
    let lineup = lobby::Lineup::new(&loaded.map.players, person);
    for &(id, control) in &lineup.0 {
        if let Some(p) = sim.sides.player(id) {
            let team = p
                .team
                .map_or("no team".into(), |t| format!("team {}", t + 1));
            let nation = p.nation.as_deref().unwrap_or("no nation");
            let faction = leaders.0.get(&id).map_or("no faction", |g| g.id.as_str());
            let sai = computers
                .0
                .get(&id)
                .map_or(String::new(), |s| format!(" ({s})"));
            info!(
                "{} ({}, {team}, {nation}, {faction}): {control:?}{sai}",
                p.name, p.color
            );
        }
    }
    world.insert_resource(Local(lineup.person()));
    world.insert_resource(leaders);
    world.insert_resource(lineup);
    world.insert_resource(computers);
    if let Some(orders) = orders {
        world.insert_resource(orders);
    }
    // Ticks fall due as often as the game's data has them.
    let step = Duration::from_secs_f32(sim.step());
    (world.resource_mut::<Time<Fixed>>()).set_timestep(step);
    world.insert_resource(Sim(sim));
    world.insert_resource(control_groups::ControlGroups::default());
    world.insert_resource(Raising(raising));
    world.insert_resource(effects);
    world.insert_resource(sunlight::Sunlight::new(&loaded.game));
    world.insert_resource(loaded);
}

/// Shows the map being loaded, as the game does: its name over the
/// pictures, what it's about over the left one, and how loading goes.
pub(crate) fn open_screen(mut commands: Commands, pending: Res<Pending>, words: Res<StageWords>) {
    use ui::{Edge, Font, Ink, Surface, label, text};
    // After the map's camera, which is set up behind the screen and draws
    // to a texture of its own.
    let camera = Camera {
        order: 1,
        ..default()
    };
    commands.spawn((Camera2d, camera, DespawnOnExit(Screen::Loading)));
    let root = commands
        .spawn((
            LoadingScreen,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(Color::BLACK),
            GlobalZIndex(ui::layer::PAGE),
        ))
        .id();
    // The pictures' band takes the middle of the height, as at 1024x768,
    // the bars above and below the rest.
    let bar = |justify| Node {
        height: percent(100.0 * BAR / SCREEN_HEIGHT),
        padding: UiRect::axes(px(40), px(16)),
        align_items: justify,
        justify_content: JustifyContent::SpaceBetween,
        ..default()
    };
    commands.spawn((
        ChildOf(root),
        bar(AlignItems::End),
        children![text(pending.title.clone(), Font::Title)],
    ));
    let band = commands
        .spawn((
            ChildOf(root),
            Node {
                height: percent(100.0 * (SCREEN_HEIGHT - 2.0 * BAR) / SCREEN_HEIGHT),
                ..default()
            },
        ))
        .id();
    let fill = |side| {
        (
            ChildOf(band),
            PictureFill(side),
            Node {
                flex_grow: 1.0,
                ..default()
            },
            BackgroundColor(Color::BLACK),
        )
    };
    commands.spawn(fill(0));
    // The pictures at their own shape, two squares, whatever the window's.
    let pictures = commands
        .spawn((
            ChildOf(band),
            LoadingPictures,
            Node {
                height: percent(100),
                aspect_ratio: Some(2.0),
                flex_shrink: 0.0,
                ..default()
            },
        ))
        .id();
    commands.spawn(fill(1));
    if let Some(paths) = pending.pictures.clone() {
        commands.queue(move |world: &mut bevy::ecs::world::World| show_pictures(world, &paths));
    }
    if !pending.description.is_empty() {
        // Over the left picture, where the game has it at 1024x768.
        let of = |x: f32, whole: f32| percent(100.0 * x / whole);
        commands.spawn((
            ChildOf(pictures),
            Node {
                position_type: PositionType::Absolute,
                left: of(21.0, 1024.0),
                top: of(12.0, 512.0),
                width: of(481.0, 1024.0),
                height: of(313.0, 512.0),
                padding: UiRect::all(px(16)),
                border: UiRect::all(px(2)),
                ..default()
            },
            ZIndex(1),
            Surface::Popup,
            Edge::Accent,
            children![text(pending.description.clone(), Font::Body)],
        ));
    }
    commands.spawn((
        ChildOf(root),
        bar(AlignItems::Center),
        children![
            (
                LoadingStatus,
                label(words.of_stage(Stage::Data), Font::Body, Ink::Help)
            ),
            (
                ContinueSlot,
                Node {
                    width: px(240),
                    justify_content: JustifyContent::End,
                    ..default()
                },
            ),
        ],
    ));
}

/// Starts [`prepare`]ing the pending map, then once it's ready starts the
/// match on it behind the loading screen, or goes back to the lobby or exits
/// if it can't be loaded.
pub(crate) fn load(world: &mut bevy::ecs::world::World) {
    if let Some(mut pending) = world.remove_resource::<Pending>() {
        let Some(game) = world.get_resource::<Data>().map(|d| d.0.clone()) else {
            return;
        };
        let side = *world.resource::<Side>();
        let name = world.resource::<Nickname>().0.clone();
        let (from_menu, back) = (pending.from_menu, pending.back);
        world.insert_resource(crate::leaving::Mission {
            title: pending.title.clone(),
        });
        // Heard from all the while the match is set up, as its host hears
        // from the game.
        let joined = pending.joined.take().map(|(link, welcome, at)| {
            let own = (welcome.players.clone(), welcome.name.clone());
            let reach = world.remove_resource::<crate::handover::Reachable>();
            let mut orders = match at {
                HostedAt::Elsewhere(at) => Orders::joined(link, welcome, at),
                HostedAt::Here(host) => Orders::sharing(*host, link, welcome),
            };
            // So the match carries on should its host go.
            if let Some(reach) = reach.filter(|_| !orders.hosts()) {
                orders.reach(
                    reach,
                    tghost::Naming::of(&game.strings(), &Default::default()),
                );
            }
            world.insert_resource(orders);
            own
        });
        let stage = Arc::new(Mutex::new(Stage::Data));
        let pictures = Arc::new(Mutex::new(None));
        let progress = Progress {
            stage: stage.clone(),
            pictures: pictures.clone(),
        };
        let thread =
            std::thread::spawn(move || prepare(game, pending, joined, side, name, &progress));
        world.insert_resource(Preparing {
            thread,
            stage,
            pictures,
            shown: Stage::Data,
            from_menu,
            back,
        });
        return;
    }
    let Some(preparing) = world.get_resource::<Preparing>() else {
        return;
    };
    let pictures = (preparing.pictures.lock().unwrap_or_else(|e| e.into_inner())).take();
    if let Some(pictures) = pictures {
        show_pictures(world, &pictures);
    }
    let Some(mut preparing) = world.get_resource_mut::<Preparing>() else {
        return;
    };
    if !preparing.thread.is_finished() {
        let stage = *preparing.stage.lock().unwrap_or_else(|e| e.into_inner());
        if stage != preparing.shown {
            preparing.shown = stage;
            show_stage(world, stage);
        }
        return;
    }
    let Some(Preparing {
        thread,
        from_menu,
        back,
        ..
    }) = world.remove_resource::<Preparing>()
    else {
        return;
    };
    let prepared = thread
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    match prepared {
        Ok(prepared) => {
            if let Some(mut orders) = world.get_resource_mut::<Orders>() {
                orders.build(prepared.sim.clone());
                orders.computers_from(prepared.profiles.clone());
            }
            // Shown this frame, before the match is set up on the next.
            show_stage(world, Stage::Resources);
            begin(world, prepared);
            world.insert_resource(Readying { wait: from_menu });
            world.resource_mut::<NextState<Screen>>().set(Screen::Match);
        }
        // A match between machines begins nowhere, but the game waits on
        // the loading screen, as it stood, for every other to say how it
        // went before they all go back to the lobby
        // ([multiplayer#load-failure]).
        Err(e) if let Some(mut orders) = world.get_resource_mut::<Orders>() => {
            error!("{e}");
            orders.fail();
        }
        Err(e) if let Some(back) = back => {
            error!("{e}");
            let mut screens = world.query_filtered::<Entity, With<LoadingScreen>>();
            for screen in screens.iter(world).collect::<Vec<_>>() {
                world.despawn(screen);
            }
            // Leaving any match between machines it was to be.
            world.remove_resource::<Orders>();
            world.resource_mut::<NextState<Screen>>().set(back);
            if back == Screen::Lan {
                let failed = world.resource::<lan::Words>().failed.clone();
                world.insert_resource(lan::Notice(failed));
            }
        }
        Err(e) => {
            error!("{e}");
            world.write_message(AppExit::error());
        }
    }
}

/// Says on the loading screen how far loading has got.
fn show_stage(world: &mut bevy::ecs::world::World, stage: Stage) {
    let said = world.resource::<StageWords>().of_stage(stage).to_string();
    let mut status = world.query_filtered::<&mut Text, With<LoadingStatus>>();
    for mut text in status.iter_mut(world) {
        text.0.clone_from(&said);
    }
}

/// Puts the pictures at `paths` on the loading screen, unless it has some.
fn show_pictures(world: &mut bevy::ecs::world::World, paths: &[String; 2]) {
    let mut places = world.query_filtered::<Entity, With<LoadingPictures>>();
    let Some(place) = places.iter(world).next() else {
        return;
    };
    let mut shown = world.query_filtered::<&ChildOf, With<ImageNode>>();
    if shown.iter(world).any(|c| c.parent() == place) {
        return;
    }
    let game = world.resource::<Data>().0.clone();
    let formats = world
        .resource::<bevy::image::CompressedImageFormatSupport>()
        .0;
    let [left, right] = paths.each_ref().map(|p| {
        let image = ui::read_image(&game, p, formats);
        if image.is_none() {
            warn!("{p}: can't read the loading picture");
        }
        image
    });
    let (Some(left), Some(right)) = (left, right) else {
        return;
    };
    let shades = [&left, &right].map(dark_shade);
    let mut fills = world.query::<(&PictureFill, &mut BackgroundColor)>();
    for (fill, mut colour) in fills.iter_mut(world) {
        colour.0 = shades[fill.0];
    }
    for image in [left, right] {
        let image = world.resource_mut::<Assets<Image>>().add(image);
        world.spawn((
            ChildOf(place),
            ImageNode::new(image),
            Node {
                width: percent(50),
                height: percent(100),
                ..default()
            },
        ));
    }
}

/// A very dark shade of a picture's overall hue.
fn dark_shade(image: &Image) -> Color {
    let (w, h) = (image.width(), image.height());
    // A grid of samples is enough for an average.
    const SAMPLES: u32 = 16;
    let mut sum = LinearRgba::NONE;
    let mut count = 0.0;
    for y in 0..SAMPLES {
        for x in 0..SAMPLES {
            let at = (x * w / SAMPLES, y * h / SAMPLES);
            if let Ok(c) = image.get_color_at(at.0, at.1) {
                let c = c.to_linear();
                sum = LinearRgba::rgb(sum.red + c.red, sum.green + c.green, sum.blue + c.blue);
                count += 1.0;
            }
        }
    }
    if count == 0.0 {
        return Color::BLACK;
    }
    let average = Color::from(LinearRgba::rgb(
        sum.red / count,
        sum.green / count,
        sum.blue / count,
    ));
    let hsl = Hsla::from(average);
    Color::from(
        hsl.with_lightness(0.07)
            .with_saturation(hsl.saturation.min(0.5)),
    )
}

/// Once the match is set up, says so and holds it until the person
/// continues, or starts it straight away: which, for a match hosted
/// elsewhere, is to tell its host and wait for it to begin.
#[allow(clippy::too_many_arguments)]
pub(crate) fn ready(
    mut commands: Commands,
    mut orders: ResMut<Orders>,
    readying: Option<Res<Readying>>,
    mut time: ResMut<Time<Virtual>>,
    mut status: Query<&mut Text, With<LoadingStatus>>,
    words: Res<StageWords>,
    slot: Query<Entity, With<ContinueSlot>>,
    screen: Query<Entity, With<LoadingScreen>>,
) {
    let Some(readying) = readying else {
        return;
    };
    commands.remove_resource::<Readying>();
    if !readying.wait {
        orders.ready();
        for screen in &screen {
            commands.entity(screen).insert(AwaitingPlay);
        }
        if orders.waiting() {
            for mut text in &mut status {
                text.0 = words.of_stage(Stage::Waiting).into();
            }
        }
        return;
    }
    time.pause();
    for mut text in &mut status {
        text.0 = words.of_stage(Stage::Finished).into();
    }
    for slot in &slot {
        commands
            .spawn((
                ChildOf(slot),
                ui::button("Continue", ui::Font::Large),
                ui::called("loading.continue"),
            ))
            .observe(start);
    }
}

/// Starts the match, leaving the loading screen to go once it's played its
/// first tick.
pub(crate) fn start(
    continued: On<bevy::ui_widgets::Activate>,
    mut commands: Commands,
    mut orders: ResMut<Orders>,
    mut time: ResMut<Time<Virtual>>,
    mut status: Query<&mut Text, With<LoadingStatus>>,
    words: Res<StageWords>,
    screen: Query<Entity, With<LoadingScreen>>,
) {
    orders.ready();
    if orders.waiting() {
        for mut text in &mut status {
            text.0 = words.of_stage(Stage::Waiting).into();
        }
    }
    commands.entity(continued.event_target()).despawn();
    for screen in &screen {
        commands.entity(screen).insert(AwaitingPlay);
    }
    time.unpause();
}

/// The sides a random map played straight from the command line leaves
/// open, taken out of `players`: all but as few as its size suits.
fn few_sides(
    game: &GameData,
    random: &tgmap::RandomMap,
    players: &mut Vec<tgmap::Player>,
) -> BTreeSet<u32> {
    let setups = game.random_map_setups();
    let sized = (setups.iter())
        .find(|s| s.id == random.setup)
        .and_then(|s| s.sizes.iter().find(|z| [z.width, z.height] == random.size));
    let wanted = sized.map_or(2, |z| z.recommended.0.max(1)) as usize;
    let open: BTreeSet<u32> = (tgmap::sides(players).filter(|p| p.playable))
        .skip(wanted)
        .map(|p| p.id)
        .collect();
    players.retain(|p| !open.contains(&p.id));
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loading_screen_stays_up_until_the_first_tick_has_been_played() {
        let pathing = tgmap::Pathing::uniform(4, tgmap::Domain::Land);
        let sim = World::from_organizations(Default::default(), pathing, &[]);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Sim(sim))
            .init_resource::<Orders>()
            .add_systems(Update, stop_awaiting);
        let screen = app.world_mut().spawn((LoadingScreen, AwaitingPlay)).id();
        app.update();
        assert!(app.world().get_entity(screen).is_ok());
        app.world_mut().resource_mut::<Sim>().0.tick();
        app.update();
        assert!(app.world().get_entity(screen).is_err());
    }

    #[test]
    fn the_loading_screen_stays_up_while_pipelines_warm() {
        let pathing = tgmap::Pathing::uniform(4, tgmap::Domain::Land);
        let sim = World::from_organizations(Default::default(), pathing, &[]);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Sim(sim))
            .init_resource::<Orders>()
            .add_systems(Update, stop_awaiting);
        let screen = app.world_mut().spawn((LoadingScreen, AwaitingPlay)).id();
        let warming = app
            .world_mut()
            .spawn(tgrender::warm::Warming::default())
            .id();
        app.world_mut().resource_mut::<Sim>().0.tick();
        app.update();
        assert!(app.world().get_entity(screen).is_ok());
        app.world_mut().despawn(warming);
        app.update();
        assert!(app.world().get_entity(screen).is_err());
    }

    #[test]
    fn the_loading_screen_comes_down_if_the_host_goes_before_the_first_tick() {
        let (host, orders, sim) = orders::testing::joined(&[1]);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Sim(sim))
            .insert_resource(orders)
            .add_systems(Update, stop_awaiting);
        let screen = app.world_mut().spawn((LoadingScreen, AwaitingPlay)).id();
        app.update();
        assert!(app.world().get_entity(screen).is_ok());
        drop(host);
        let world = app.world_mut();
        world.resource_scope(|world, mut orders: Mut<Orders>| {
            orders.step(&mut world.resource_mut::<Sim>().0);
        });
        assert_eq!(app.world().resource::<Sim>().0.steps, 0);
        app.update();
        assert!(app.world().get_entity(screen).is_err());
    }
}
