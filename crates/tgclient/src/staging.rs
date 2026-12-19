//! What the lobby has for a game between machines on top of what it has
//! for one played alone: the game's name and how full it is, Ready for
//! those who joined and Launch for its host, the log of what's said and
//! told, and launching when the host's countdown runs out.

use bevy::prelude::*;
use bevy::ui_widgets::Activate;
use std::path::Path;
use std::sync::Arc;

use tghost::{Choice, Holding, NotJoined, Refusal, Told};

use crate::fields::{Entered, Field, Focused, field};
use crate::lan::{Hosting, Notice, Staged};
use crate::loading::{HostedAt, Pending};
use crate::lobby::Lobby;
use crate::messages::filled;
use crate::saves::game_menu::UserFolder;
use crate::ui::{
    self, Chosen, Font, Ink, SpawnButton, Surface, called, label, panel, text, toggle,
};
use crate::{Data, Screen, confirm};

/// The most lines the log keeps.
const KEPT: usize = 200;

/// The most characters a line of chat takes, as the lobby's edit box.
const SAID_LONGEST: usize = 512;

pub struct StagingPlugin;

impl Plugin for StagingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Log>()
            .init_resource::<Reported>()
            .init_resource::<Chatting>()
            .add_systems(OnEnter(Screen::Lobby), open_log)
            .add_systems(
                Update,
                // Each checks for itself, since what runs between them, the
                // driver's clicks among it, can leave the game.
                (launch_hosted, follow, show_controls, show_log, show_people)
                    .chain()
                    .distributive_run_if(in_state(Screen::Lobby))
                    .distributive_run_if(resource_exists::<Staged>),
            )
            // On any screen, as one taken back to from a match runs while
            // its host is still looking at the scoring screen.
            .add_systems(
                Update,
                crate::handover::hand_lobby_over
                    .before(follow)
                    .run_if(resource_exists::<crate::handover::LobbyHandover>)
                    .run_if(resource_exists::<crate::handover::Reachable>),
            );
    }
}

/// What the lobby says, as the game's data has it.
#[derive(Resource)]
pub struct Words {
    joined: String,
    renamed: String,
    quit: String,
    kicked: String,
    asked_host: String,
    asked: String,
    counting: String,
    aborted: String,
    counting_refused: String,
    name_refused: String,
    password_refused: String,
    most_refused: String,
    observers_refused: String,
    refused: String,
    side_refused: String,
    ready_refused: String,
    said: String,
    team_said: String,
    whispered: String,
    whispering: String,
    unsent: String,
    players: String,
    exit: String,
    lost: String,
    new_host: String,
    not_public: String,
    asked_waiting: String,
    asked_cannot: String,
    not_sent: String,
    overwrite: String,
    overwrite_ok: String,
    overwrite_leave: String,
    receiving: String,
    receiving_hint: String,
}

impl Words {
    pub fn of(strings: &tgdata::Strings) -> Self {
        let said = ui::said(strings);
        Words {
            joined: said("networking_player_joined|s", "%s has joined the game"),
            renamed: said("networking_player_changed_name|ss", "%s changed name to %s"),
            quit: said("networking_player_quit|s", "Player %s quit the game"),
            kicked: said(
                "networking_player_kicked|s",
                "Player %s was kicked from the game",
            ),
            asked_host: said(
                "host_requested_players_ready",
                "Requesting that all players become ready.",
            ),
            asked: said(
                "host_requested_players_ready_client_is_ready",
                "Host has requested that all players become ready.",
            ),
            counting: said("launch_countdown_begin", "Beginning Launch Countdown"),
            aborted: said("launch_countdown_abort", "Launch Countdown Aborted"),
            counting_refused: said(
                "session_order_rejected_currently_counting_down",
                "Cannot issue command while launch is counting down",
            ),
            refused: said("session_order_failed", "Session Order Failed"),
            side_refused: said("set_player_side_failed", "Set Player Side Failed"),
            ready_refused: said("set_player_ready_failed", "Set Player Ready Failed"),
            name_refused: said("set_game_name_failed", "Set Game Name Failed"),
            password_refused: said("set_game_password_failed", "Set Game Password Failed"),
            most_refused: said("set_max_players_failed", "Set Max Players Failed"),
            observers_refused: said("set_allow_observers_failed", "Set Allow Observers Failed"),
            said: said("public_chat|ss", "%s: %s"),
            team_said: said("team_chat|ss", "%s: %s"),
            whispered: said("private_chat|ss", "%s: %s"),
            whispering: said("ui_lobby_whispering_to|ss", "Whispering to %s: %s"),
            unsent: said(
                "ui_lobby_whisper_msg_unsent_format|s",
                "Message unsent.  Please select players to whisper to: %s",
            ),
            players: said("staging_players_label|dd", "%d/%d Players"),
            exit: said("ui_staging_confirm_exit", "Exit Staging?"),
            lost: said("ui_lobby_connect_failed", "Connection to game failed"),
            new_host: said("networking_new_host|s", "%s has taken over as host."),
            not_public: said(
                "staging_not_original_host",
                "Since the original host has left, the game is no longer public.  Please host a new game to enable players to join.",
            ),
            asked_waiting: said(
                "host_requested_players_ready_client_does_not_have_map",
                "Host has requested that all players become ready. You must wait until the file transfer is complete.",
            ),
            asked_cannot: said(
                "host_requested_players_ready_client_cannot_download_map",
                "Host has requested that all players become ready. You do not have the file and cannot select ready.",
            ),
            not_sent: said(
                "map_will_not_transfer_host|ss",
                "%s does not have %s. File cannot be transferred.",
            ),
            overwrite: said(
                "overwrite_map_confirm",
                "A different version of this map exists - overwrite it?",
            ),
            overwrite_ok: said("overwrite_map_ok", "Overwrite"),
            overwrite_leave: said("overwrite_map_cancel", "Leave Game"),
            receiving: said("staging_percent_downloaded|d", "%d%%"),
            receiving_hint: said(
                "staging_WorldParamsPanel_Slots_ItemPanel_PlayerSlot_Progress_ToolTip",
                "File Transfer Progress",
            ),
        }
    }
}

words_default!(Words);

/// The lines the lobby has shown, oldest first.
#[derive(Resource, Default)]
struct Log(Vec<String>);

/// Where the lobby's multiplayer controls go, and its log.
#[derive(Component)]
pub(crate) struct Controls;
/// Where the log's latest lines are listed, in the lobby and in the
/// connection dialog over it.
#[derive(Component)]
pub(crate) struct LogLines;
/// The box lines are typed in to say.
#[derive(Component)]
pub(crate) struct ChatBox;
#[derive(Component)]
struct People;

/// Who what's typed goes to: everyone, the person's team, or those picked
/// from the list of people, by what the host knows each as.
#[derive(Resource, Default, Clone, PartialEq)]
pub(crate) struct Chatting {
    to: Talk,
    picked: std::collections::BTreeSet<u32>,
}

#[derive(Component, Clone, Copy, Default, PartialEq, Debug)]
enum Talk {
    #[default]
    All,
    Whisper,
    Team,
}

impl Talk {
    const ALL: [Talk; 3] = [Talk::All, Talk::Whisper, Talk::Team];

    fn name(self) -> &'static str {
        match self {
            Talk::All => "All",
            Talk::Whisper => "Whisper",
            Talk::Team => "Team",
        }
    }
}

/// A button in the list of people, picking the person at this client to
/// whisper to or not.
#[derive(Component)]
struct Pick(u32);

/// The host of a match launched here, waiting for the game's own end to
/// hear that it has been.
#[derive(Resource)]
pub(crate) struct Launched(pub(crate) Box<tghost::Host<crate::orders::Line>>);

/// The map this machine last told the lobby about, the host's sum it
/// checked its own copy against, and what it had.
#[derive(Resource, Default)]
struct Reported(Option<(String, Option<u64>, Holding)>);

/// Starts the lobby's log afresh, or, come back from a match, carrying on
/// from the match's history ([multiplayer#lobby-on-return]).
///
/// [multiplayer#lobby-on-return]: ../../../docs/spec/multiplayer.toml
fn open_log(
    mut moves: MessageReader<StateTransitionEvent<Screen>>,
    history: Option<Res<crate::messages::MessageLog>>,
    mut log: ResMut<Log>,
    mut reported: ResMut<Reported>,
    mut chatting: ResMut<Chatting>,
) {
    let left = moves.read().last().and_then(|m| m.exited);
    let from_match = matches!(left, Some(Screen::Loading | Screen::Debriefing));
    log.0 = match history.filter(|_| from_match) {
        Some(history) => history.lines.iter().map(|l| l.text.clone()).collect(),
        None => Vec::new(),
    };
    reported.0 = None;
    *chatting = Chatting::default();
}

/// Lays out the log and the box to chat in, in `panel`.
pub(crate) fn spawn_log(commands: &mut Commands, parent: Entity) {
    let log = commands
        .spawn((
            ChildOf(parent),
            panel(
                Surface::Panel,
                Node {
                    height: px(220),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(px(12)),
                    row_gap: px(6),
                    ..default()
                },
            ),
        ))
        .id();
    // The log and the box to chat in, with the people beside them.
    commands.entity(log).entry::<Node>().and_modify(|mut node| {
        node.flex_direction = FlexDirection::Row;
        node.column_gap = px(12);
    });
    let side = |grow: f32| Node {
        flex_grow: grow,
        flex_direction: FlexDirection::Column,
        row_gap: px(6),
        ..default()
    };
    let panel = log;
    let log = commands.spawn((ChildOf(panel), side(1.0))).id();
    let people = commands.spawn((ChildOf(panel), side(0.0))).id();
    let talk = commands
        .spawn((
            ChildOf(people),
            Node {
                column_gap: px(4),
                ..default()
            },
        ))
        .id();
    for to in Talk::ALL {
        commands
            .spawn((
                ChildOf(talk),
                toggle(to.name(), Font::Body),
                called(format!("lobby.chat.{}", to.name().to_lowercase())),
                to,
            ))
            .observe(move |_: On<Activate>, mut chatting: ResMut<Chatting>| {
                chatting.to = to;
            });
    }
    commands.spawn((
        ChildOf(people),
        People,
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            overflow: Overflow::clip(),
            ..default()
        },
    ));
    commands.spawn((
        ChildOf(log),
        LogLines,
        Node {
            flex_grow: 1.0,
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::End,
            overflow: Overflow::clip(),
            ..default()
        },
    ));
    let row = commands
        .spawn((
            ChildOf(log),
            Node {
                column_gap: px(8),
                ..default()
            },
        ))
        .id();
    commands
        .spawn((
            ChildOf(row),
            ChatBox,
            field(Field::new("", SAID_LONGEST), percent(100)),
            called("lobby.chat"),
        ))
        .observe(send_entered);
    commands.spawn_button(row, "Send", Font::Body, "lobby.send", send_pressed);
}

/// What saying something needs besides the box it's typed in.
#[derive(bevy::ecs::system::SystemParam)]
struct Saying<'w> {
    staged: ResMut<'w, Staged>,
    chatting: Res<'w, Chatting>,
    log: ResMut<'w, Log>,
    words: Res<'w, Words>,
}

fn send_entered(entered: On<Entered>, mut boxes: Query<&mut Field, With<ChatBox>>, saying: Saying) {
    if let Ok(mut field) = boxes.get_mut(entered.entity) {
        say(&mut field, saying);
    }
}

fn send_pressed(_: On<Activate>, mut boxes: Query<&mut Field, With<ChatBox>>, saying: Saying) {
    if let Some(mut field) = boxes.iter_mut().next() {
        say(&mut field, saying);
    }
}

/// Sends what's typed to those [`Chatting`] has it for. A whisper is shown
/// here as it's sent, or, with nobody to whisper to, not sent.
fn say(field: &mut Field, mut saying: Saying) {
    let words = std::mem::take(&mut field.text);
    if words.trim().is_empty() {
        return;
    }
    let staging = saying.staged.entry.staging();
    let me = saying.staged.entry.me();
    let (to, line) = match addressed(&saying.chatting, &staging.guests, me, &words, &saying.words) {
        Ok(addressed) => addressed,
        Err(unsent) => {
            saying.log.0.push(unsent);
            return;
        }
    };
    saying.log.0.extend(line);
    // A host that's gone is found so as the lobby next hears from it.
    let _ = saying.staged.entry.say_to(to, words);
}

/// Who `words` typed by the person at `me` go to, as `chatting` has it,
/// with the line shown here as they're sent, if any; or the line saying
/// they weren't, a whisper with none of `guests` picked to hear it.
fn addressed(
    chatting: &Chatting,
    guests: &[tghost::Guest],
    me: u32,
    words: &str,
    said: &Words,
) -> Result<(tghost::Hearers, Option<String>), String> {
    let picked: Vec<&tghost::Guest> = (guests.iter())
        .filter(|g| g.client != me && chatting.picked.contains(&g.client))
        .collect();
    match chatting.to {
        Talk::All => Ok((tghost::Hearers::All, None)),
        Talk::Team => Ok((tghost::Hearers::Team, None)),
        Talk::Whisper if picked.is_empty() => Err(filled(&said.unsent, &[words])),
        Talk::Whisper => {
            let names: Vec<&str> = picked.iter().map(|g| g.name.as_str()).collect();
            let line = filled(&said.whispering, &[&names.join(", "), words]);
            let clients = picked.iter().map(|g| g.client).collect();
            Ok((tghost::Hearers::People(clients), Some(line)))
        }
    }
}

/// A button having the next line typed go to the person at this client
/// alone.
#[derive(Component)]
pub(crate) struct WhisperTo(pub(crate) u32);

/// Has the next line typed go to the person a [`WhisperTo`] names, ready
/// to type it.
pub(crate) fn whisper_to(
    activate: On<Activate>,
    buttons: Query<&WhisperTo>,
    mut chatting: ResMut<Chatting>,
    boxes: Query<Entity, With<ChatBox>>,
    mut focused: ResMut<Focused>,
) {
    if let Ok(WhisperTo(client)) = buttons.get(activate.entity) {
        chatting.to = Talk::Whisper;
        chatting.picked = [*client].into();
        focused.0 = boxes.iter().next();
    }
}

/// Whether the person at `me`, on side `side`, hears `said`, as the
/// lobby's team setup puts the sides in teams.
fn hears(lobby: &Lobby, said: &tghost::protocol::Said, me: u32, side: Option<u32>) -> bool {
    match &said.to {
        tghost::Hearers::All => true,
        tghost::Hearers::Team => lobby.hears_team(said.from, side),
        tghost::Hearers::People(people) => people.contains(&me),
    }
}

/// The list the people are in, which each visit to the lobby makes anew,
/// the people listed, by name and client, and who what's typed goes to.
type PeopleShown = (Entity, Vec<(String, u32)>, Chatting);

/// Lists the people in the game but the one here, by name, each to pick
/// to whisper to, and marks who what's typed goes to.
fn show_people(
    mut commands: Commands,
    staged: Res<Staged>,
    chatting: Res<Chatting>,
    list: Single<Entity, With<People>>,
    mut talks: Query<(&Talk, &mut Chosen)>,
    mut shown: Local<Option<PeopleShown>>,
) {
    let me = staged.entry.me();
    let mut people: Vec<(String, u32)> = (staged.entry.staging().guests.iter())
        .filter(|g| g.client != me)
        .map(|g| (g.name.clone(), g.client))
        .collect();
    people.sort();
    for (to, mut chosen) in &mut talks {
        chosen.set_if_neq(Chosen(*to == chatting.to));
    }
    let list = *list;
    let now = Some((list, people, chatting.clone()));
    if *shown == now {
        return;
    }
    *shown = now;
    commands.entity(list).despawn_children();
    let Some((_, people, _)) = shown.as_ref() else {
        return;
    };
    for (name, client) in people {
        commands
            .spawn((
                ChildOf(list),
                toggle(name.clone(), Font::Body),
                called(format!("lobby.chat.person.{}", ui::slug(name))),
                Pick(*client),
            ))
            .insert(Chosen(chatting.picked.contains(client)))
            .observe(pick);
    }
}

/// Picks a person to whisper to, or unpicks them.
fn pick(activate: On<Activate>, picks: Query<&Pick>, mut chatting: ResMut<Chatting>) {
    if let Ok(Pick(client)) = picks.get(activate.entity)
        && !chatting.picked.remove(client)
    {
        chatting.picked.insert(*client);
    }
}

/// Hears from the game's host: what it has come to, what's said and told,
/// and once it launches, the match to load; or that the game is gone.
#[allow(clippy::too_many_arguments)]
fn follow(
    mut commands: Commands,
    mut staged: ResMut<Staged>,
    mut lobby: ResMut<Lobby>,
    mut log: ResMut<Log>,
    launched: Option<Res<Launched>>,
    mut data: ResMut<Data>,
    words: Res<Words>,
    lan: Res<crate::lan::Words>,
    mut next: ResMut<NextState<Screen>>,
    mut reported: ResMut<Reported>,
    (reachable, user, handover): (
        Option<Res<crate::handover::Reachable>>,
        Res<UserFolder>,
        Option<Res<crate::handover::LobbyHandover>>,
    ),
) {
    let user = user.0.as_deref();
    let before = staged.entry.staged();
    let heard = staged.entry.listen();
    let received = staged.entry.take_received();
    if let Some((name, bytes)) = &received {
        match staged.entry.staging().saved {
            true => take_saved(user, name, bytes),
            false => take_map(&mut data, name, bytes),
        }
        lobby.reread();
        reported.0 = None;
    }
    // Also the first staging, which may have been heard before the lobby.
    let unreported = reported.0.is_none() && staged.entry.staged() > 0;
    if (staged.entry.staged() != before || received.is_some() || unreported)
        && restaged(&mut staged, &mut lobby, (&data, user), &mut reported)
    {
        let staging = staged.entry.staging();
        ask_overwrite(&mut commands, &words, staging.map.clone(), staging.sum);
    }
    log_heard(&mut staged, &lobby, &mut log, &words);
    match heard {
        // Someone left holds the game for a host that was lost.
        Ok(None) if staged.entry.host_lost() => {
            if !crate::handover::take_charge(
                &mut commands,
                &mut staged,
                reachable.as_deref(),
                &data,
                handover.as_deref(),
            ) {
                back_to_lan(&mut commands, &mut next, words.lost.clone());
            }
        }
        Ok(None) => {}
        // Launched by a host here that was never made.
        Ok(Some(_)) if staged.at.is_none() && launched.is_none() => {
            back_to_lan(&mut commands, &mut next, words.lost.clone());
        }
        Ok(Some(welcome)) => enter_match(&mut commands, &lobby, welcome),
        Err(NotJoined::Refused(Refusal::Kicked)) => {
            back_to_lan(&mut commands, &mut next, lan.kicked.clone());
        }
        // Someone left takes over from a host that's gone.
        Err(NotJoined::Lost)
            if crate::handover::take_charge(
                &mut commands,
                &mut staged,
                reachable.as_deref(),
                &data,
                handover.as_deref(),
            ) => {}
        Err(_) => back_to_lan(&mut commands, &mut next, words.lost.clone()),
    }
}

/// Has the lobby show what the game has come to, and tells the host what
/// this machine has of its map once the map or the host's copy is new to
/// it, or once the host has it otherwise: a map changed away from and
/// back again between two looks here. Whether it was just found to have
/// a different copy from the host's, which it may give up for the host's.
fn restaged(
    staged: &mut Staged,
    lobby: &mut Lobby,
    (data, user): (&Data, Option<&Path>),
    reported: &mut Reported,
) -> bool {
    let staging = staged.entry.staging();
    let me = staged.entry.me();
    lobby.follow(data, staging, me, user);
    let (map, sum) = (staging.map.clone(), staging.sum);
    let host_has = staging.guest(me).map(|g| g.holds);
    let stale = reported.0.as_ref().is_none_or(|(was, was_sum, holding)| {
        let holds = *holding == Holding::Same;
        *was != map || *was_sum != sum || host_has.is_some_and(|h| h != holds)
    });
    if !stale {
        return false;
    }
    let holding = match staging.saved {
        true => saved_holding(user, &map, sum),
        false => holding(data, &map, staging.random.as_ref(), sum),
    };
    staged.choose(Choice::Holds(map.clone(), holding));
    let asked = reported
        .0
        .as_ref()
        .is_some_and(|(was, was_sum, _)| *was == map && *was_sum == sum);
    reported.0 = Some((map.clone(), sum, holding));
    holding == Holding::Different && tghost::sendable(&map) && !asked
}

/// What this machine has of `map`, or the random map played in its place,
/// against the host's copy, whose sum is `sum` where it has one to send.
fn holding(data: &Data, map: &str, random: Option<&tgmap::RandomMap>, sum: Option<u64>) -> Holding {
    match (sum, random) {
        (Some(sum), None) => match data.0.read(map) {
            None => Holding::Missing,
            Some(bytes) if tghost::sum(&bytes) == sum => Holding::Same,
            Some(_) => Holding::Different,
        },
        _ if crate::lobby::has_map(data, map, random) => Holding::Same,
        _ => Holding::Missing,
    }
}

/// How the host here reads what's chosen to send it: a map from the
/// game's data, a saved game from the `user` folder.
pub(crate) fn files(
    data: &Data,
    user: Option<std::path::PathBuf>,
) -> impl Fn(&str, bool) -> Option<Vec<u8>> + Send + Sync + 'static {
    let game = data.0.clone();
    move |name, saved| match saved {
        true => std::fs::read(user.as_ref()?.join(name)).ok(),
        false => game.read(name),
    }
}

/// What this machine has of the saved game at `name` in the `user`
/// folder, against the host's copy, whose sum is `sum`.
fn saved_holding(user: Option<&Path>, name: &str, sum: Option<u64>) -> Holding {
    let bytes = user
        .filter(|_| tghost::sendable(name))
        .and_then(|u| std::fs::read(u.join(name)).ok());
    match (bytes, sum) {
        (None, _) => Holding::Missing,
        (Some(bytes), Some(sum)) if tghost::sum(&bytes) != sum => Holding::Different,
        (Some(_), _) => Holding::Same,
    }
}

/// Puts the saved game the host sent at `name` in the `user` folder.
fn take_saved(user: Option<&Path>, name: &str, bytes: &[u8]) {
    let Some(path) = user
        .filter(|_| tghost::sendable(name))
        .map(|u| u.join(name))
    else {
        return warn!("{name}: nowhere to put it");
    };
    if let Err(e) = crate::saved::write_whole(&path, bytes) {
        warn!("{}: {e}", path.display());
    }
}

/// Puts the map the host sent, `name` in the game's data, where this
/// machine keeps what it's given, and reads the game's data afresh to take
/// it in.
fn take_map(data: &mut Data, name: &str, bytes: &[u8]) {
    let Some(path) = data.0.work_path(name) else {
        return warn!("{name}: nowhere to put it");
    };
    if let Err(e) = crate::saved::write_whole(&path, bytes) {
        return warn!("{}: {e}", path.display());
    }
    match data.0.reopen() {
        Ok(game) => data.0 = Arc::new(game),
        Err(e) => warn!("reading the game's data again: {e}"),
    }
}

/// Asks whether to give up this machine's copy of `map` for the host's,
/// whose sum is `sum`, or leave the game.
fn ask_overwrite(commands: &mut Commands, words: &Words, map: String, sum: Option<u64>) {
    let asked = confirm::ask(commands, Screen::Lobby, words.overwrite.clone());
    let ok = words.overwrite_ok.clone();
    let overwrite = move |_: On<Activate>,
                          staged: Option<ResMut<Staged>>,
                          data: Res<Data>,
                          user: Res<UserFolder>,
                          mut reported: ResMut<Reported>| {
        let Some(mut staged) = staged else {
            return;
        };
        // Answered too late, for a map since changed.
        let staging = staged.entry.staging();
        if staging.map != map || staging.sum != sum {
            return;
        }
        // One in an archive stays, under the host's once that comes.
        let path = match staging.saved {
            true => (user.0.as_ref())
                .filter(|_| tghost::sendable(&map))
                .map(|u| u.join(&map)),
            false => data.0.work_path(&map),
        };
        if let Some(path) = path.filter(|p| p.is_file())
            && let Err(e) = std::fs::remove_file(&path)
        {
            warn!("{}: {e}", path.display());
        }
        staged.choose(Choice::Holds(map.clone(), Holding::Missing));
        reported.0 = Some((map.clone(), sum, Holding::Missing));
    };
    confirm::offer(commands, asked, ok, "lobby.overwrite", overwrite);
    let leave_game = words.overwrite_leave.clone();
    confirm::offer(commands, asked, leave_game, "lobby.overwrite.leave", leave);
}

/// Logs what the host has told, what's been said for this person to hear
/// and who has gone, keeping the newest [`KEPT`] lines.
fn log_heard(staged: &mut Staged, lobby: &Lobby, log: &mut Log, words: &Words) {
    let host = staged.hosting();
    for client in staged.entry.take_succeeded() {
        let guest = staged.entry.staging().guest(client);
        let name = guest.map(|g| g.name.clone()).unwrap_or_default();
        log.0.push(filled(&words.new_host, &[&name]));
    }
    // That the game's no longer public follows the old host quitting.
    let (warned, told): (Vec<_>, Vec<_>) =
        (staged.entry.take_told().into_iter()).partition(|t| *t == Told::NotPublic);
    let me = staged.entry.me();
    for told in told {
        match told {
            Told::AskedReady => log.0.extend(asked_lines(staged.entry.staging(), me, words)),
            told => log.0.push(told_line(told, host, words)),
        }
    }
    let side = staged.entry.staging().guest(me).and_then(|g| g.side);
    for said in staged.entry.take_said() {
        if hears(lobby, &said, me, side) {
            log.0.push(said_line(&said, words));
        }
    }
    for gone in staged.entry.take_left() {
        let format = match gone.kicked {
            true => &words.kicked,
            false => &words.quit,
        };
        log.0.push(filled(format, &[&gone.name]));
    }
    for told in warned {
        log.0.push(told_line(told, host, words));
    }
    let kept = log.0.len().saturating_sub(KEPT);
    log.0.drain(..kept);
}

/// The line shown for what the host told, to whoever runs it or not.
fn told_line(told: Told, host: bool, words: &Words) -> String {
    match told {
        Told::Joined(name) => filled(&words.joined, &[&name]),
        Told::Renamed(was, now) => filled(&words.renamed, &[&was, &now]),
        Told::AskedReady if host => words.asked_host.clone(),
        Told::AskedReady => words.asked.clone(),
        Told::Counting => words.counting.clone(),
        Told::Count(n) => n.to_string(),
        Told::Aborted => words.aborted.clone(),
        Told::NotPublic => words.not_public.clone(),
        Told::Refused { counting: true, .. } => words.counting_refused.clone(),
        Told::Refused { choice, .. } => match choice {
            Choice::Side(_) | Choice::Shift(..) => words.side_refused.clone(),
            Choice::Ready(_) => words.ready_refused.clone(),
            Choice::GameName(_) => words.name_refused.clone(),
            Choice::Password(_) => words.password_refused.clone(),
            Choice::Most(_) => words.most_refused.clone(),
            Choice::Observers(_) => words.observers_refused.clone(),
            _ => words.refused.clone(),
        },
    }
}

/// The lines shown as the host asks everyone to become ready, to the
/// person at `me`: whoever runs the host is told who lacks the map, and
/// the rest, watching or not, whether they're waiting for it or can't
/// have it.
fn asked_lines(staging: &tghost::Staging, me: u32, words: &Words) -> Vec<String> {
    let Some(mine) = staging.guest(me) else {
        return Vec::new();
    };
    if mine.host {
        let title = tgdata::map_title(&staging.map);
        let lacking = (staging.guests.iter()).filter(|g| !g.holds);
        let lacking = lacking.map(|g| filled(&words.not_sent, &[&g.name, title]));
        return std::iter::once(words.asked_host.clone())
            .chain(lacking)
            .collect();
    }
    let line = if mine.holds {
        &words.asked
    } else if mine.receiving.is_some() {
        &words.asked_waiting
    } else {
        &words.asked_cannot
    };
    vec![line.clone()]
}

/// The line shown for what someone said, as who it was for has it shown.
fn said_line(said: &tghost::protocol::Said, words: &Words) -> String {
    let format = match said.to {
        tghost::Hearers::All => &words.said,
        tghost::Hearers::Team => &words.team_said,
        tghost::Hearers::People(_) => &words.whispered,
    };
    filled(format, &[&said.name, &said.words])
}

/// Leaves the game for the LAN screen, saying `words` there.
fn back_to_lan(commands: &mut Commands, next: &mut NextState<Screen>, words: String) {
    commands.remove_resource::<Staged>();
    commands.remove_resource::<Hosting>();
    commands.remove_resource::<Launched>();
    crate::handover::forget(commands);
    commands.insert_resource(Notice(words));
    next.set(Screen::Lan);
}

/// Loads the match the host launched, titled as the lobby has it.
fn enter_match(commands: &mut Commands, lobby: &Lobby, welcome: tghost::protocol::Welcome) {
    let (title, description) = (lobby.setup(welcome.setup.seed)).map_or_else(
        || {
            (
                tgdata::map_title(&welcome.setup.map).to_string(),
                String::new(),
            )
        },
        |(_, title, description)| (title, description),
    );
    let mut setup = welcome.setup.clone();
    // The saved game is this machine's copy of the host's, where it has
    // somewhere to keep one.
    if let Some(saved) = lobby.saved().filter(|_| setup.saved.is_some()) {
        setup.saved = Some(saved.into());
    }
    commands.queue(move |world: &mut World| {
        let Some(Staged { entry, at }) = world.remove_resource::<Staged>() else {
            return;
        };
        // Its choices were the game's, not the custom game's.
        world.remove_resource::<Lobby>();
        world.insert_resource(crate::returning::LaunchedFrom {
            staging: entry.staging().clone(),
            me: entry.me(),
        });
        let at = match at {
            Some(at) => HostedAt::Elsewhere(at),
            None => match world.remove_resource::<Launched>() {
                Some(Launched(host)) => HostedAt::Here(host),
                None => return,
            },
        };
        world.insert_resource(Pending {
            title,
            description,
            pictures: None,
            person: welcome.players.first().copied(),
            from_menu: false,
            mission: false,
            back: Some(Screen::Lan),
            setup,
            joined: Some((entry.into_link(), welcome, at)),
        });
        world
            .resource_mut::<NextState<Screen>>()
            .set(Screen::Loading);
    });
}

/// Launches the game hosted here once its countdown has run out: what's
/// played is as the lobby has it, its chances drawn afresh.
fn launch_hosted(
    mut commands: Commands,
    hosting: Option<ResMut<Hosting>>,
    lobby: Res<Lobby>,
    mut launches: ResMut<crate::last_launch::Launches>,
) {
    let Some(mut hosting) = hosting.filter(|h| h.launch && h.lobby.is_some()) else {
        return;
    };
    let Some((setup, _, _)) = lobby.setup(tghost::fresh_seed()) else {
        // Nothing to play: it doesn't launch after all.
        hosting.launch = false;
        if let Some(lobby_host) = hosting.lobby.as_mut() {
            lobby_host.stop();
        }
        return;
    };
    launches.launched(&lobby, true);
    let mut lobby_host = hosting.lobby.take().expect("a lobby to launch");
    let host = lobby_host.launch(setup, lobby.sides());
    hosting.launched = Some(lobby_host);
    commands.insert_resource(Launched(Box::new(host)));
}

/// What the controls were drawn for, to draw them again only once it
/// changes.
#[derive(PartialEq)]
struct ControlsShown {
    name: String,
    people: usize,
    most: usize,
    locked: bool,
    countdown: Option<u32>,
    ready: bool,
    host: bool,
    watching: bool,
}

/// Fills the lobby's right-hand controls: the game's name and how full it
/// is, Launch or Abort for its host and Ready for the rest, and Exit.
fn show_controls(
    mut commands: Commands,
    // Gone once the game has launched.
    staged: Option<Res<Staged>>,
    words: Res<Words>,
    controls: Single<Entity, With<Controls>>,
    mut shown: Local<Option<ControlsShown>>,
) {
    let Some(staged) = staged else {
        return;
    };
    let staging = staged.entry.staging();
    let me = staging.guest(staged.entry.me());
    let host = me.is_some_and(|g| g.host);
    let ready = me.is_some_and(|g| g.ready);
    let watching = me.is_none_or(|g| g.side.is_none());
    let now = ControlsShown {
        name: staging.name.clone(),
        people: staging.guests.len(),
        most: staging.most,
        locked: staging.locked,
        countdown: staging.countdown,
        ready,
        host,
        watching,
    };
    if shown.as_ref() == Some(&now) && !staged.is_added() {
        return;
    }
    *shown = Some(now);
    let controls = *controls;
    commands.entity(controls).despawn_children();
    let lock = match staging.locked {
        true => " (password)",
        false => "",
    };
    // Clicking the game's name and how full it is opens its settings, though
    // nothing shows it can be.
    let bar = commands
        .spawn((
            ChildOf(controls),
            bevy::ui_widgets::Button,
            called("lobby.settings.bar"),
            Node {
                flex_direction: FlexDirection::Column,
                ..default()
            },
        ))
        .observe(crate::lan::open_settings)
        .id();
    commands.spawn((
        ChildOf(bar),
        text(format!("{}{lock}", staging.name), Font::Large),
    ));
    let players = filled(
        &words.players,
        &[&staging.guests.len().to_string(), &staging.most.to_string()],
    );
    commands.spawn((ChildOf(bar), label(players, Font::Body, Ink::Muted)));
    match host {
        true => {
            _ = commands.spawn_button(
                controls,
                "Game Settings",
                Font::Large,
                "lobby.settings",
                crate::lan::open_settings,
            )
        }
        false => {
            _ = commands.spawn((
                ChildOf(controls),
                ui::disabled("Game Settings", Font::Large),
            ))
        }
    }
    match host {
        true if staging.countdown.is_some() => {
            commands.spawn_button(
                controls,
                "Abort",
                Font::Large,
                "lobby.abort",
                |_: On<Activate>, mut staged: ResMut<Staged>| {
                    staged.choose(Choice::Launch(false));
                },
            );
        }
        true => {
            commands.spawn_button(
                controls,
                "Launch",
                Font::Large,
                "lobby.launch",
                |_: On<Activate>, mut staged: ResMut<Staged>| {
                    staged.choose(Choice::Launch(true));
                },
            );
        }
        false if watching => {
            commands.spawn((ChildOf(controls), ui::disabled("Ready", Font::Large)));
            return_exit(&mut commands, controls);
            return;
        }
        false => {
            commands
                .spawn((
                    ChildOf(controls),
                    ui::toggle("Ready", Font::Large),
                    called("lobby.ready"),
                ))
                .insert(ui::Chosen(ready))
                .observe(move |_: On<Activate>, mut staged: ResMut<Staged>| {
                    staged.choose(Choice::Ready(!ready));
                });
        }
    }
    return_exit(&mut commands, controls);
}

fn return_exit(commands: &mut Commands, controls: Entity) {
    commands.spawn_button(controls, "Exit", Font::Large, "lobby.exit", ask_exit);
}

fn ask_exit(
    _: On<Activate>,
    mut commands: Commands,
    words: Res<Words>,
    confirm: Res<confirm::Words>,
) {
    confirm::confirm(
        &mut commands,
        &confirm,
        Screen::Lobby,
        words.exit.clone(),
        leave,
    );
}

/// Leaves the game for the LAN screen; a host leaving ends it for
/// everyone.
fn leave(_: On<Activate>, mut commands: Commands, mut next: ResMut<NextState<Screen>>) {
    commands.queue(|world: &mut World| {
        if let Some(Staged { entry, .. }) = world.remove_resource::<Staged>() {
            entry.leave();
        }
        world.remove_resource::<Hosting>();
        world.remove_resource::<crate::handover::LobbyHandover>();
        world.remove_resource::<crate::handover::Reachable>();
    });
    next.set(Screen::Lan);
}

/// Shows the log's lines.
fn show_log(mut commands: Commands, log: Res<Log>, lists: Query<(Entity, Ref<LogLines>)>) {
    for (lines, list) in &lists {
        if !log.is_changed() && !list.is_added() {
            continue;
        }
        commands.entity(lines).despawn_children();
        let shown = log.0.len().saturating_sub(10);
        for line in &log.0[shown..] {
            commands.spawn((ChildOf(lines), label(line.clone(), Font::Body, Ink::Body)));
        }
    }
}

/// Marks a person's slot in `row`: the host's mark on whoever runs the
/// host, a ready mark on the others with a side, how fast their link is,
/// and Kick for the host on anyone else's.
pub(crate) fn marks(
    commands: &mut Commands,
    row: Entity,
    guest: &tghost::Guest,
    hosting: bool,
    look: &crate::connection::Look,
    words: &Words,
) {
    let middle = Node {
        align_self: AlignSelf::Center,
        ..default()
    };
    // The share of the map sent so far stands in for the ready mark.
    if let Some(percent) = guest.receiving.filter(|_| !guest.host) {
        let shown = filled(&words.receiving, &[&percent.to_string()]);
        let hint = ui::Hint(words.receiving_hint.clone());
        commands.spawn((
            ChildOf(row),
            label(shown, Font::Body, Ink::Muted),
            middle.clone(),
            hint,
        ));
    } else {
        let mark = match (guest.host, guest.side, guest.ready) {
            (true, _, _) => "Game Host",
            (false, None, _) => "",
            (false, Some(_), true) => "Ready",
            (false, Some(_), false) => "Not Ready",
        };
        let mark = label(mark, Font::Body, Ink::Muted);
        commands.spawn((ChildOf(row), mark, middle.clone()));
    }
    // The host's own measure, so its own slot is always quick.
    let ping = guest.ping.unwrap_or(0);
    if let Some(glyph) = look.ping_glyph(ping) {
        commands.spawn((
            ChildOf(row),
            ImageNode::new(glyph),
            middle,
            ui::Hint(format!("Ping: {ping}")),
        ));
    }
    if hosting && !guest.host {
        let client = guest.client;
        commands.spawn_button(
            row,
            "Kick",
            Font::Body,
            format!("lobby.kick.{}", ui::slug(&guest.name)),
            move |_: On<Activate>, mut staged: ResMut<Staged>| {
                staged.choose(Choice::Kick(client));
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest(client: u32, name: &str) -> tghost::Guest {
        tghost::Guest {
            client,
            name: name.into(),
            side: None,
            ready: false,
            host: false,
            holds: false,
            receiving: None,
            ping: None,
        }
    }

    #[test]
    fn the_lobby_log_carries_on_from_a_match_and_starts_empty_otherwise() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(Screen::Lan)
            .init_resource::<Log>()
            .init_resource::<Reported>()
            .init_resource::<Chatting>()
            .add_systems(OnEnter(Screen::Lobby), open_log);
        let mut history = crate::messages::testing::log();
        history.post("GENERIC_ERROR", "Ann: gg".to_string(), None, 0.0);
        history.post("GENERIC_ERROR", "Bob: gg".to_string(), None, 1.0);
        app.insert_resource(history);
        let go = |app: &mut App, to| {
            app.world_mut().resource_mut::<NextState<Screen>>().set(to);
            app.update();
            app.world().resource::<Log>().0.clone()
        };
        // Hosting or joining starts it empty, whatever a last match left.
        assert!(go(&mut app, Screen::Lobby).is_empty());
        app.world_mut()
            .resource_mut::<Log>()
            .0
            .push("Cy has joined the game".into());
        go(&mut app, Screen::Loading);
        go(&mut app, Screen::Match);
        go(&mut app, Screen::Debriefing);
        // What was said before the launch has gone with it.
        assert_eq!(go(&mut app, Screen::Lobby), ["Ann: gg", "Bob: gg"]);
        // As after a match that never began.
        go(&mut app, Screen::Loading);
        assert_eq!(go(&mut app, Screen::Lobby), ["Ann: gg", "Bob: gg"]);
        go(&mut app, Screen::Lan);
        assert!(go(&mut app, Screen::Lobby).is_empty());
    }

    #[test]
    fn a_whisper_goes_to_those_picked_still_here_or_not_at_all() {
        let words = Words::default();
        let guests = [guest(1, "Ann"), guest(2, "Bob"), guest(3, "Cy")];
        let whisper = |picked: &[u32]| Chatting {
            to: Talk::Whisper,
            picked: picked.iter().copied().collect(),
        };
        // Not to the one typing, nor to one who has gone.
        let (to, line) = addressed(&whisper(&[1, 2, 3, 9]), &guests, 1, "hi", &words).unwrap();
        assert_eq!(to, tghost::Hearers::People(vec![2, 3]));
        assert_eq!(line.as_deref(), Some("Whispering to Bob, Cy: hi"));
        let unsent = addressed(&whisper(&[1]), &guests, 1, "hi", &words);
        assert_eq!(
            unsent,
            Err("Message unsent.  Please select players to whisper to: hi".into())
        );
        let team = Chatting {
            to: Talk::Team,
            ..whisper(&[])
        };
        assert_eq!(
            addressed(&team, &guests, 1, "hi", &words),
            Ok((tghost::Hearers::Team, None))
        );
    }

    #[test]
    fn what_the_host_tells_reads_as_its_line() {
        let words = Words::default();
        let joined = told_line(Told::Joined("Ann".into()), false, &words);
        assert_eq!(joined, "Ann has joined the game");
        // Whoever runs the host is told it asked, the rest that it was asked.
        assert_eq!(
            told_line(Told::AskedReady, true, &words),
            "Requesting that all players become ready."
        );
        assert_eq!(
            told_line(Told::AskedReady, false, &words),
            "Host has requested that all players become ready."
        );
        // Counting down outweighs what was refused.
        let refused = |counting| Told::Refused {
            choice: Choice::Ready(true),
            counting,
        };
        assert_eq!(
            told_line(refused(true), false, &words),
            "Cannot issue command while launch is counting down"
        );
        assert_eq!(
            told_line(refused(false), false, &words),
            "Set Player Ready Failed"
        );
    }

    #[test]
    fn asked_to_become_ready_the_host_hears_who_lacks_the_map_and_the_rest_their_own_lot() {
        let words = Words::default();
        let mut staging = tghost::Staging {
            map: "Maps/(2v2)Berlin.rmp".into(),
            ..Default::default()
        };
        let host = tghost::Guest {
            host: true,
            holds: true,
            ..guest(1, "Ann")
        };
        let has = tghost::Guest {
            side: Some(1),
            holds: true,
            ..guest(2, "Bob")
        };
        let waits = tghost::Guest {
            side: Some(2),
            receiving: Some(40),
            ..guest(3, "Cy")
        };
        let cannot = tghost::Guest {
            side: Some(3),
            ..guest(4, "Di")
        };
        let watches = guest(5, "Ed");
        staging.guests = vec![host, has, waits, cannot, watches];
        assert_eq!(
            asked_lines(&staging, 1, &words),
            [
                "Requesting that all players become ready.",
                "Cy does not have (2v2)Berlin. File cannot be transferred.",
                "Di does not have (2v2)Berlin. File cannot be transferred.",
                "Ed does not have (2v2)Berlin. File cannot be transferred.",
            ]
        );
        let asked = |me| asked_lines(&staging, me, &words).concat();
        assert_eq!(asked(2), words.asked);
        assert!(asked(3).ends_with("You must wait until the file transfer is complete."));
        assert!(asked(4).ends_with("You do not have the file and cannot select ready."));
        // Watching without the file is no different.
        assert!(asked(5).ends_with("You do not have the file and cannot select ready."));
        assert_eq!(asked(9), "");
    }

    #[test]
    fn a_map_is_checked_against_the_hosts_and_one_sent_is_taken_in_over_the_data_s() {
        let dir = std::env::temp_dir().join(format!("staging-maps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in [
            ("Data.rwd", ""),
            (
                "startup/autoexec.txt",
                "adddepot data/\nadddepot Userdata/ 1\n",
            ),
            ("data/Maps/A.rmp", "a"),
        ] {
            std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
            std::fs::write(dir.join(path), text).unwrap();
        }
        let mut data = Data(Arc::new(tgdata::GameData::open(&dir).unwrap()));
        let has =
            |data: &Data, map, bytes: &[u8]| holding(data, map, None, Some(tghost::sum(bytes)));
        assert_eq!(has(&data, "Maps/A.rmp", b"a"), Holding::Same);
        assert_eq!(has(&data, "maps/a.RMP", b"b"), Holding::Different);
        assert_eq!(has(&data, "Maps/B.rmp", b"b"), Holding::Missing);
        take_map(&mut data, "Maps/B.rmp", b"b");
        take_map(&mut data, "Maps/A.rmp", b"x");
        assert_eq!(has(&data, "Maps/B.rmp", b"b"), Holding::Same);
        assert_eq!(has(&data, "Maps/A.rmp", b"x"), Holding::Same);
        assert_eq!(
            std::fs::read(dir.join("Userdata/Maps/B.rmp")).unwrap(),
            b"b"
        );
        assert_eq!(std::fs::read(dir.join("data/Maps/A.rmp")).unwrap(), b"a");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_is_said_reads_as_its_line() {
        let words = Words::default();
        let said = tghost::protocol::Said {
            from: Some(0),
            name: "Ann".into(),
            words: "hi".into(),
            to: tghost::Hearers::People(vec![2]),
        };
        assert_eq!(said_line(&said, &words), "Ann: hi");
    }
}
